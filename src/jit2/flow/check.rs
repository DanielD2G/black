//! BLACK_CHECK=N runs every new region of tier two N times next to tier one,
//! with the state and the memory the program has at that moment. Tier one
//! decides what the program sees, so a wrong region is reported and does no
//! harm. Regions with code that cannot run twice are not checked.
use super::{Published, publish_once};
use crate::arm;
use crate::jit2::Emit;
use crate::native::{Cpu, Dispatch, Pages};
use crate::pe::Image;
use iced_x86::{DecoderOptions, Instruction, InstructionInfoFactory, Mnemonic as M, OpAccess};
use std::fmt::Write;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

static RUNS: LazyLock<u32> = LazyLock::new(|| {
    let value = std::env::var("BLACK_CHECK").ok();
    value.and_then(|v| v.parse().ok()).unwrap_or(0)
});
/// Reports of one region.
const REPORTS: u32 = 3;

pub(crate) fn enabled() -> bool {
    *RUNS != 0
}

/// BLACK_DUMP=FILE writes the x86 and the ARM code of every region.
pub(super) fn dump(ip: u64, source: &[(u64, Vec<u8>)], words: &[u32]) {
    use std::io::Write;
    static FILE: LazyLock<Option<std::sync::Mutex<std::fs::File>>> = LazyLock::new(|| {
        let path = std::env::var_os("BLACK_DUMP")?;
        std::fs::File::create(path).ok().map(std::sync::Mutex::new)
    });
    let Some(file) = &*FILE else { return };
    let mut line = format!("{ip:x} ");
    for (at, bytes) in source {
        line += &format!("{at:x}:{},", hex(bytes));
    }
    line.push(' ');
    for word in words {
        line += &format!("{word:08x}");
    }
    line.push('\n');
    let _ = file.lock().unwrap().write_all(line.as_bytes());
}

struct Step {
    inst: Instruction,
    bytes: Vec<u8>,
    block: arm::Block,
}

type Source = Vec<(u64, Vec<u8>)>;

pub(super) struct Checked {
    pub(super) emit: Emit,
    pub(super) source: Source,
    code: Published,
    steps: Vec<Step>,
    left: u32,
    wrong: u32,
    traps: u32,
}

pub(super) enum Outcome {
    /// Continue here.
    Next(u64),
    /// The program faults here. Tier one has to do it again.
    Fault,
    /// An ordered access crosses 16 bytes at the first address. Continue at
    /// the second one.
    Unaligned(u64, u64),
    /// Never use it.
    Failed(u64),
}

struct Access {
    va: u64,
    old: Vec<u8>,
    write: bool,
}

// Runs twice without anybody noticing.
fn repeatable(i: &Instruction) -> bool {
    !i.has_lock_prefix()
        && !i.is_string_instruction()
        && !i.is_privileged()
        && !(i.mnemonic() == M::Xchg && i.op0_kind() == iced_x86::OpKind::Memory)
        && !matches!(
            i.mnemonic(),
            M::Rdtsc
                | M::Rdtscp
                | M::Cpuid
                | M::Pause
                | M::Int
                | M::Int3
                | M::Syscall
                | M::Xgetbv
                | M::Rdrand
                | M::Rdseed
                | M::Emms
        )
}

fn bytes(image: &Image, va: u64, n: usize) -> Option<Vec<u8>> {
    let p = image.offset(va, n).ok()?;
    image.mem.get(p..p + n).map(<[u8]>::to_vec)
}

// The page can hold code and be protected.
fn write(image: &mut Image, va: u64, data: &[u8]) {
    if let Ok(p) = image.writable(va, data.len()) {
        image.mem[p..p + data.len()].copy_from_slice(data);
    }
}

fn put(to: &mut Cpu, from: &Cpu) {
    to.gpr = from.gpr;
    to.nzcv = from.nzcv;
    to.parity = from.parity;
    to.ymm = from.ymm;
    to.mxcsr = from.mxcsr;
    to.x87_control = from.x87_control;
    to.x87 = from.x87.clone();
    to.user_flags = from.user_flags;
    to.fault = from.fault;
    to.trap = from.trap;
    to.completed = from.completed;
    to.remaining = from.remaining;
    to.steps = from.steps;
}

impl Checked {
    pub(super) fn new(
        ip: u64,
        emit: Emit,
        source: Source,
        image: &Image,
        pages: &mut Pages,
        table: &mut Dispatch,
    ) -> Result<Self, Box<(Emit, Source)>> {
        let mut steps = Vec::with_capacity(emit.path.len());
        for &ip in &emit.path {
            let step = image.code(ip).ok().and_then(|b| {
                let inst = crate::wow::Decoder::with_ip(64, b, ip, DecoderOptions::NONE).decode();
                if inst.is_invalid() || !repeatable(&inst) {
                    return None;
                }
                let b = &b[..inst.len()];
                let blocks = arm::translate(ip, b, false, pages, table, &Default::default());
                let (_, block) = blocks.ok()?.next()?;
                (block.count == 1).then(|| Step {
                    inst,
                    bytes: b.to_vec(),
                    block,
                })
            });
            match step {
                Some(step) => steps.push(step),
                None => return Err(Box::new((emit, source))),
            }
        }
        if steps.is_empty() || emit.path[0] != ip {
            return Err(Box::new((emit, source)));
        }
        Ok(Self {
            code: publish_once(&emit),
            emit,
            source,
            steps,
            left: *RUNS,
            wrong: 0,
            traps: 0,
        })
    }

    pub(super) fn valid(&self, image: &Image) -> bool {
        let same = |(p, b): &(u64, Vec<u8>)| image.code(*p).is_ok_and(|s| s.starts_with(b));
        self.source.iter().all(same)
    }

    pub(super) fn run(&mut self, image: &mut Image, cpu: &mut Cpu, table: &Dispatch) -> Outcome {
        static TOTAL: AtomicU64 = AtomicU64::new(0);
        let pending = cpu.interrupt.swap(0, Relaxed);
        let first = self.steps[0].inst.ip();
        let before = cpu.clone();
        let mut factory = InstructionInfoFactory::new();
        let mut log: Vec<Access> = Vec::new();
        let mut ip = first;
        let mut count = 0;
        for step in &self.steps {
            if step.inst.ip() != ip {
                break;
            }
            for m in factory.info(&step.inst).used_memory() {
                let size = m.memory_size().size();
                let value = |r: iced_x86::Register, _, _| {
                    Some(if r.is_segment_register() {
                        cpu.segment_base(r)
                    } else if r.is_gpr32() {
                        cpu.gpr[r.number()] & 0xffff_ffff
                    } else {
                        cpu.gpr[r.number()]
                    })
                };
                let written = !matches!(m.access(), OpAccess::Read | OpAccess::CondRead);
                if size != 0
                    && m.access() != OpAccess::NoMemAccess
                    && let Some(va) = m.virtual_address(0, value)
                    && let Some(old) = bytes(image, va, size)
                {
                    log.push(Access {
                        va,
                        old,
                        write: written,
                    });
                }
            }
            cpu.remaining = 1;
            ip = unsafe { step.block.code.prepare(cpu, image, table).run() };
            if cpu.trap != 0 {
                break;
            }
            count += 1;
        }
        let trap = cpu.trap != 0;
        let after: Vec<_> = log
            .iter()
            .map(|a| bytes(image, a.va, a.old.len()))
            .collect();
        for a in log.iter().rev().filter(|a| a.write) {
            write(image, a.va, &a.old);
        }
        if trap {
            put(cpu, &before);
            cpu.interrupt.fetch_or(pending, Relaxed);
            return Outcome::Fault;
        }
        // Look for writes nobody announced around the stack.
        let around = (before.gpr[4] & !0xfff).saturating_sub(0x1000);
        let stack = bytes(image, around, 0x2000);
        let mut other = before.clone();
        other.jit.unaligned = false;
        // A loop inside the region leaves after one pass, like tier one.
        *other.interrupt.get_mut() = 1;
        if self.left & 1 != 0 {
            crate::arm::x87::region::unsettle(&mut other, 0);
        }
        let base = image.jit_base();
        #[cfg(target_os = "macos")]
        let next = {
            let to = &raw mut other;
            let code = &self.code;
            crate::native::faults::run(
                to,
                std::ptr::null(),
                base,
                image.store_map(),
                image.tid,
                move || unsafe { code.run(&mut *to, base) },
            )
        };
        #[cfg(not(target_os = "macos"))]
        let next = {
            crate::native::faults::set_guest_tid(image.tid);
            unsafe { self.code.run(&mut other, base) }
        };
        let total = TOTAL.fetch_add(1, Relaxed) + 1;
        if total.is_multiple_of(100_000) {
            eprintln!("check runs={total}");
        }
        let mut differences = String::new();
        let left = other.trap != 0;
        if !left {
            compare(cpu, &other, ip, next, &mut differences);
        }
        for (a, new) in log.iter().zip(&after).filter(|(a, _)| a.write) {
            let Some(new) = new else { continue };
            if !left {
                let found = bytes(image, a.va, new.len()).unwrap_or_default();
                if found != *new {
                    let _ = write!(
                        differences,
                        " [{:#x}]={} instead of {}",
                        a.va,
                        hex(&found),
                        hex(new)
                    );
                }
            }
        }
        // Undo it all before tier one's results go back in their order.
        if let (Some(old), Some(new)) = (stack, bytes(image, around, 0x2000)) {
            for n in 0..old.len() {
                let va = around + n as u64;
                let known = |a: &Access| a.write && (a.va..a.va + a.old.len() as u64).contains(&va);
                if old[n] != new[n] && !log.iter().any(known) {
                    let _ = write!(
                        differences,
                        " extra[{va:#x}]={:02x} instead of {:02x}",
                        new[n], old[n]
                    );
                }
            }
        }
        for a in log.iter().rev().filter(|a| a.write) {
            write(image, a.va, &a.old);
        }
        for (a, new) in log.iter().zip(&after).filter(|(a, _)| a.write) {
            if let Some(new) = new {
                write(image, a.va, new);
            }
        }
        cpu.remaining = before.remaining;
        cpu.steps = before.steps;
        cpu.completed = before.completed;
        cpu.interrupt.fetch_or(pending, Relaxed);
        if left && other.jit.unaligned {
            return Outcome::Unaligned(next, ip);
        }
        if left {
            // Tier one had no fault here. The program does not notice, it
            // costs time, and where the address can be read it is a wrong
            // value.
            self.traps += 1;
            let _ = write!(
                differences,
                " trap={} at {next:#x} fault={:#x}, tier one has none",
                other.trap, other.fault
            );
        }
        if !differences.is_empty() {
            self.wrong += 1;
            self.report(&before, &log, count, &differences);
            if self.wrong >= REPORTS {
                return Outcome::Failed(ip);
            }
            return Outcome::Next(ip);
        }
        self.left -= 1;
        if self.left == 0 && self.wrong != 0 {
            return Outcome::Failed(ip);
        }
        Outcome::Next(ip)
    }

    /// Good enough to be used from now on.
    pub(super) fn passed(&self) -> bool {
        self.left == 0
    }

    fn report(&self, before: &Cpu, log: &[Access], count: usize, differences: &str) {
        let first = self.steps[0].inst.ip();
        let mut out = format!(
            "check WRONG region={first:#x} good={} traps={} ran={count}/{}:{differences}\n",
            RUNS.saturating_sub(self.left),
            self.traps,
            self.steps.len(),
        );
        let _ = writeln!(
            out,
            "check state region={first:#x} gpr={:x?} flags={:#x} mxcsr={:#x} control={:#x} status={:#x} used={:#x} st={} xmm={}",
            &before.gpr[..8],
            before.flags(),
            before.mxcsr,
            before.x87_control,
            before.x87.status,
            before.x87.used,
            before
                .x87
                .stack
                .iter()
                .map(|s| hex(s) + ",")
                .collect::<String>(),
            before.ymm[..8]
                .iter()
                .map(|v| format!("{:x}:{:x},", v[1], v[0]))
                .collect::<String>(),
        );
        out += &format!("check memory region={first:#x}");
        for a in log {
            let _ = write!(
                out,
                " {}{:#x}={}",
                if a.write { "w" } else { "r" },
                a.va,
                hex(&a.old)
            );
        }
        out += "\n";
        if self.wrong == 1 {
            for (n, s) in self.steps.iter().enumerate() {
                let _ = writeln!(
                    out,
                    "check code region={first:#x} {n} {:#x} {} {}",
                    s.inst.ip(),
                    hex(&s.bytes),
                    s.inst
                );
            }
        }
        eprint!("{out}");
    }
}

fn hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect()
}

/// `a` is right.
fn compare(a: &Cpu, b: &Cpu, ip: u64, next: u64, out: &mut String) {
    if ip != next {
        let _ = write!(out, " ip={next:#x} instead of {ip:#x}");
    }
    for n in 0..16 {
        if a.gpr[n] != b.gpr[n] {
            let _ = write!(out, " gpr{n}={:#x} instead of {:#x}", b.gpr[n], a.gpr[n]);
        }
        if a.ymm[n][..2] != b.ymm[n][..2] {
            let _ = write!(
                out,
                " xmm{n}={:x?} instead of {:x?}",
                &b.ymm[n][..2],
                &a.ymm[n][..2]
            );
        }
    }
    // The rounding direction and the precision flag say nothing about a value.
    const MINOR: u16 = 1 << 9 | 1 << 5;
    if (a.x87.status ^ b.x87.status) & !MINOR != 0 {
        let _ = write!(
            out,
            " status={:#x} instead of {:#x}",
            b.x87.status, a.x87.status
        );
    }
    if a.x87.used != b.x87.used {
        let _ = write!(out, " used={:#x} instead of {:#x}", b.x87.used, a.x87.used);
    }
    if a.x87_control != b.x87_control {
        let _ = write!(
            out,
            " control={:#x} instead of {:#x}",
            b.x87_control, a.x87_control
        );
    }
    for n in (0..8).filter(|n| a.x87.used & b.x87.used >> n & 1 != 0) {
        if a.x87.stack[n] != b.x87.stack[n] {
            let _ = write!(
                out,
                " r{n}={} instead of {}",
                hex(&b.x87.stack[n]),
                hex(&a.x87.stack[n])
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jit2::{compile, with_unbounded};

    const IP: u64 = 0x140001000;
    // add eax,1; cmp eax,ecx; jb IP
    const LOOP: &[u8] = b"\x83\xc0\x01\x39\xc8\x72\xf9";
    const ADD: u32 = 0x11000508; // add w8,w8,#1

    // Three passes of the loop with the code of tier two that `edit` leaves.
    fn passes(unbounded: bool, edit: impl Fn(&mut u32)) -> (Vec<(Outcome, u64)>, Checked) {
        let mut image = Image::parse(&crate::tests::pe(LOOP)).unwrap();
        let (mut pages, mut table) = (Pages::new(), Dispatch::new());
        let code = |ip: u64| Some(LOOP.get(ip.checked_sub(IP)? as usize..)?.to_vec());
        let mut e = with_unbounded(unbounded, || compile(IP, code, |_, _| true).unwrap());
        e.path = vec![IP, IP + 3, IP + 5];
        assert_eq!(e.words.iter().filter(|w| **w == ADD).count(), 1);
        e.words.iter_mut().filter(|w| **w == ADD).for_each(edit);
        let source = vec![(IP, LOOP.to_vec())];
        let checked = Checked::new(IP, e, source, &image, &mut pages, &mut table);
        let mut checked = checked.unwrap_or_else(|_| panic!());
        checked.left = 3;
        let mut cpu = Cpu::default();
        cpu.gpr[1] = 100;
        let mut run = || (checked.run(&mut image, &mut cpu, &table), cpu.gpr[0]);
        (vec![run(), run(), run()], checked)
    }

    #[test]
    fn a_loop_runs_one_pass_like_tier_one() {
        for unbounded in [false, true] {
            let (passes, checked) = passes(unbounded, |_| ());
            for (n, (outcome, eax)) in passes.iter().enumerate() {
                assert!(matches!(outcome, Outcome::Next(IP)));
                assert_eq!(*eax, n as u64 + 1);
            }
            assert!(checked.passed());
            assert_eq!(checked.wrong, 0);
        }
    }

    #[test]
    fn a_wrong_region_is_reported_and_does_no_harm() {
        for unbounded in [false, true] {
            // add w8,w8,#2
            let (passes, checked) = passes(unbounded, |w| *w = 0x11000908);
            let eax: Vec<_> = passes.iter().map(|p| p.1).collect();
            assert_eq!(eax, [1, 2, 3]);
            assert!(matches!(passes[1].0, Outcome::Next(IP)));
            assert!(matches!(passes[2].0, Outcome::Failed(IP)));
            assert_eq!(checked.wrong, 3);
        }
    }
}
