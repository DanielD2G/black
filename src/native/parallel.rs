use super::{Cpu, Dispatch, Native};
use crate::{arm::Block, pe::Image};
use iced_x86::{Decoder, DecoderOptions, Mnemonic as M, OpKind};
use std::time::Instant;

pub(crate) struct Lane<'a> {
    pub ip: u64,
    pub cpu: &'a mut Cpu,
    pub block: &'a Block,
}

fn read_loop(ip: u64, code: &[u8], cpu: &Cpu) -> Option<u64> {
    let mut hint = None;
    let mut d = Decoder::with_ip(64, code, ip, DecoderOptions::NONE);
    while d.can_decode() {
        let i = d.decode();
        if i.has_lock_prefix() || i.is_invalid() {
            return None;
        }
        if !d.can_decode() {
            if !i.is_jcc_short_or_near() || i.near_branch_target() != ip {
                return None;
            }
            // A countdown only sizes the batch. It never replaces an exit check.
            return Some(if i.mnemonic() == M::Jne {
                hint.unwrap_or(u64::MAX)
            } else {
                u64::MAX
            });
        }
        let r = i.op0_register();
        hint = if r.is_gpr32() || r.is_gpr64() {
            let value = cpu.gpr[r.full_register().number()];
            let narrow = |v| if r.is_gpr32() { u64::from(v as u32) } else { v };
            let imm = matches!(
                i.op1_kind(),
                OpKind::Immediate8to32
                    | OpKind::Immediate8to64
                    | OpKind::Immediate32
                    | OpKind::Immediate32to64
            );
            match i.mnemonic() {
                M::Dec => Some(narrow(value.wrapping_sub(1))),
                M::Sub if imm && i.immediate(1) == 1 => Some(narrow(value.wrapping_sub(1))),
                M::Cmp if imm => Some(
                    narrow(value)
                        .abs_diff(narrow(i.immediate(1)))
                        .saturating_sub(1),
                ),
                _ => None,
            }
        } else {
            None
        };
        // Only register destinations and explicit sources. Exclude implicit writes,
        // stack operations, string forms, clocks, exceptions and host calls.
        if i.op0_kind() != OpKind::Register
            || !(1..=4).contains(&i.op_count())
            || !matches!(
                i.mnemonic(),
                M::Mov
                    | M::Movsx
                    | M::Movsxd
                    | M::Movzx
                    | M::Lea
                    | M::Bswap
                    | M::Add
                    | M::Adc
                    | M::Sub
                    | M::Sbb
                    | M::Cmp
                    | M::Test
                    | M::Imul
                    | M::Inc
                    | M::Dec
                    | M::Neg
                    | M::Not
                    | M::And
                    | M::Or
                    | M::Xor
                    | M::Shl
                    | M::Shr
                    | M::Sar
                    | M::Rol
                    | M::Ror
                    | M::Shld
                    | M::Shrd
                    | M::Bsf
                    | M::Bsr
                    | M::Tzcnt
                    | M::Lzcnt
                    | M::Popcnt
                    | M::Crc32
                    | M::Movd
                    | M::Movq
                    | M::Movaps
                    | M::Movups
                    | M::Movss
                    | M::Movsd
                    | M::Movapd
                    | M::Movupd
                    | M::Xorps
                    | M::Xorpd
                    | M::Andps
                    | M::Andpd
                    | M::Orps
                    | M::Orpd
                    | M::Shufps
                    | M::Shufpd
                    | M::Movdqa
                    | M::Movdqu
                    | M::Addps
                    | M::Mulps
                    | M::Subps
                    | M::Addss
                    | M::Mulss
                    | M::Subss
                    | M::Addpd
                    | M::Mulpd
                    | M::Subpd
                    | M::Addsd
                    | M::Mulsd
                    | M::Subsd
                    | M::Paddd
                    | M::Paddq
                    | M::Psubd
                    | M::Psubq
                    | M::Pxor
                    | M::Pand
                    | M::Por
                    | M::Pshufd
                    | M::Pshufb
                    | M::Pmulld
                    | M::Psrlq
                    | M::Psllq
            )
        {
            return None;
        }
    }
    None
}

struct Worker {
    entry: usize,
    cpu: Cpu,
    next: u64,
    ns: u64,
}

fn cpu_ns() -> Option<u64> {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let ok = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
    (ok == 0).then(|| ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64)
}

#[derive(Default)]
pub(crate) struct Batch {
    isolated: Option<Box<Dispatch>>,
    pub committed: u64,
    pub blocks: u64,
    pub rejected: u64,
    pub peak: usize,
    pub cpu_ns: u64,
    pub wall_ns: u64,
}

impl Batch {
    fn plan(image: &Image, lanes: &[Lane<'_>]) -> Option<u64> {
        let mut estimate = u64::MAX;
        for lane in lanes.iter() {
            let bytes = &lane.block.bytes;
            if lane.cpu.trap != 0
                || lane.cpu.dirty != 0
                || !image.code(lane.ip).is_ok_and(|b| b.starts_with(bytes))
            {
                return None;
            }
            estimate = estimate.min(read_loop(lane.ip, bytes, lane.cpu)?);
        }
        Some(estimate)
    }

    pub fn run(
        &mut self,
        image: &Image,
        lanes: &mut [Lane<'_>],
        slice: u64,
        ceiling: u64,
    ) -> Option<u64> {
        let hint = Self::plan(image, lanes)?;
        let cap = if hint == u64::MAX { 32 * slice } else { hint };
        let budget = (cap.min(ceiling) / slice) * slice;
        if budget < 8 * slice {
            return None;
        }
        let start = Instant::now();
        // No link can leave a checked block. Only the owner updates the mappings
        // or publishes JIT code, and all workers join before either can change.
        let table = self.isolated.get_or_insert_with(Dispatch::new);
        table.sync(image);
        let links = std::ptr::from_ref(&**table) as usize;
        let memory: &[u8] = &image.mem;
        let (len, base) = (image.main_len, image.base);
        assert!((512..=memory.len()).contains(&len));
        let mut work: Vec<_> = lanes
            .iter()
            .map(|lane| {
                let mut cpu = lane.cpu.clone();
                cpu.remaining = budget;
                cpu.steps = 0;
                table.set_permissions(&mut cpu, image);
                Worker {
                    entry: lane.block.code.ptr.as_ptr() as usize,
                    cpu,
                    next: 0,
                    ns: 0,
                }
            })
            .collect();
        let exec = |w: &mut Worker| {
            let t = cpu_ns();
            w.next = Native::enter(
                w.entry,
                &mut w.cpu,
                memory.as_ptr(),
                len,
                base,
                links as *const Dispatch,
            );
            if let (Some(a), Some(b)) = (t, cpu_ns()) {
                w.ns = b.saturating_sub(a);
            }
        };
        let launched = std::thread::scope(|s| {
            let (first, others) = work.split_first_mut().unwrap();
            for w in others {
                if std::thread::Builder::new()
                    .spawn_scoped(s, move || exec(w))
                    .is_err()
                {
                    return false;
                }
            }
            exec(first);
            true
        });
        if !launched
            || work.iter().zip(lanes.iter()).any(|(w, l)| {
                w.next != l.ip
                    || w.cpu.remaining != 0
                    || w.cpu.trap != 0
                    || w.cpu.dirty != 0
                    || w.cpu.steps != budget * l.block.count
            })
        {
            self.rejected += 1;
            return None;
        }
        self.wall_ns += start.elapsed().as_nanos() as u64;
        self.peak = self.peak.max(work.len());
        self.committed += 1;
        self.blocks += budget * work.len() as u64;
        for (lane, w) in lanes.iter_mut().zip(work) {
            self.cpu_ns += w.ns;
            *lane.cpu = w.cpu;
        }
        Some(budget)
    }
}
