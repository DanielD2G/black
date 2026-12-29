//! Reuse repeated packed memory operands in straight-line SSE runs. Hoist a
//! loop-invariant input with a retry at entry, otherwise retain its first fault
//! site. Check intervening stores for overlap, including shared mappings.
use super::{M, Node, Op, R};
use crate::jit2::{Emit, ExitKind, gpr, memory};
use iced_x86::EncodingKind;
mod invariant;

#[derive(Clone, Copy, Debug)]
struct Range {
    base: R,
    lo: i64,
    hi: i64,
}

impl Range {
    fn include(&mut self, other: Self) -> bool {
        if self.base != other.base {
            return false;
        }
        self.lo = self.lo.min(other.lo);
        self.hi = self.hi.max(other.hi);
        self.hi - self.lo <= 1024
    }
}

#[derive(Default, Debug)]
pub(in crate::jit2) struct Operands {
    loads: Vec<(i64, u32)>,
    begin: usize,
    end: usize,
    guard: Option<(Range, Range)>,
    finite: bool,
}

fn packed(n: &Node) -> bool {
    let i = &n.inst;
    !n.skip
        && i.encoding() == EncodingKind::Legacy
        && matches!(
            i.mnemonic(),
            M::Movaps
                | M::Movups
                | M::Movdqa
                | M::Movdqu
                | M::Movapd
                | M::Movupd
                | M::Mulps
                | M::Mulpd
                | M::Addps
                | M::Addpd
                | M::Subps
                | M::Subpd
                | M::Divps
                | M::Divpd
                | M::Shufps
                | M::Shufpd
                | M::Andps
                | M::Orps
                | M::Xorps
                | M::Pxor
                | M::Pand
                | M::Por
        )
        && (i.op0_register().is_xmm() || i.op1_register().is_xmm())
        && (i.op0_kind() != Op::Memory && i.op1_kind() != Op::Memory
            || i.memory_size().size() == 16
                && i.memory_base().is_gpr64()
                && i.memory_index() == R::None
                && !matches!(i.segment_prefix(), R::FS | R::GS))
}

fn operand(n: &Node) -> bool {
    n.inst.op1_kind() == Op::Memory
        && matches!(
            n.inst.mnemonic(),
            M::Mulps
                | M::Mulpd
                | M::Addps
                | M::Addpd
                | M::Subps
                | M::Subpd
                | M::Divps
                | M::Divpd
                | M::Andps
                | M::Orps
                | M::Xorps
                | M::Pxor
                | M::Pand
                | M::Por
        )
}

impl Operands {
    pub(in crate::jit2) fn plan(e: &mut Emit, region: &super::Region) -> Self {
        let mut plan = Self::default();
        if !memory::stable_mapping() {
            return plan;
        }
        let nodes = &region.nodes;
        let start = nodes
            .iter()
            .position(|n| n.inst.mnemonic() == M::Call)
            .map_or(0, |k| k + 1);
        let len = nodes[start..].iter().take_while(|n| packed(n)).count();
        if len < 2 {
            return plan;
        }
        let run = &nodes[start..start + len];
        plan.collect(e, region, start, run);
        plan
    }
    fn collect(&mut self, e: &mut Emit, region: &super::Region, start: usize, run: &[Node]) {
        let mut read: Option<Range> = None;
        let mut write: Option<Range> = None;
        let mut repeated = 0;
        for n in run {
            let i = &n.inst;
            let lo = i.memory_displacement64() as i64;
            let slot = if i.op0_kind() == Op::Memory {
                &mut write
            } else if operand(n) {
                if self.loads.iter().any(|&(off, _)| off == lo) {
                    repeated += 1;
                } else if self.loads.len() < 6 {
                    self.loads.push((lo, 0));
                } else {
                    return;
                }
                &mut read
            } else {
                continue;
            };
            let range = Range {
                base: i.memory_base(),
                lo,
                hi: lo + 16,
            };
            if !slot.get_or_insert(range).include(range) {
                return;
            }
        }
        let Some(read) = read else { return };
        if repeated == 0 {
            return;
        }
        self.begin = start;
        self.end = start + run.len();
        if region.end == region.nodes[0].inst.ip()
            && e.exits.is_empty()
            && let Some((read, stores)) =
                invariant::prove(&region.nodes, start, self.end, read, write)
        {
            e.ip = region.nodes[0].inst.ip();
            for w in stores {
                Self::guard(e, read, w);
            }
            // A fault during an entry load retries at the trace head. No
            // architectural register or guest memory has been changed.
            for (k, (offset, slot)) in self.loads.iter_mut().enumerate() {
                *slot = 8 + k as u32;
                e.add_const(0, gpr(read.base), *offset, true);
                e.fault(0x3ce06b60 | *slot);
            }
            // Indexed FMUL must put the scalar on the right, reversing
            // SSE operand order. Two NaNs could then choose the wrong
            // payload. Guard the invariant input once, before the loop.
            if run
                .windows(2)
                .filter(|pair| {
                    pair[0].inst.mnemonic() == M::Shufps
                        && pair[1].inst.mnemonic() == M::Mulps
                        && operand(&pair[1])
                })
                .count()
                >= 4
            {
                e.imm(0, 0x7f800000);
                e.emit(0x4e040c03); // dup v3.4s,w0
                for (k, &(_, v)) in self.loads.iter().enumerate() {
                    let mask = if k == 0 { 1 } else { 2 };
                    e.emit(0x6ea0ec60 | v << 16 | mask); // facgt mask,v3,v
                    if k != 0 {
                        e.emit(0x4e221c21); // and v1,v1,v2
                    }
                }
                e.emit(0x6e31a821); // uminv b1,v1.16b
                e.emit(0x0e013c20); // umov w0,v1.b[0]
                e.emit(0x35000040); // cbnz w0,+8
                e.exit(ExitKind::Bail(e.ip), None);
                self.finite = true;
            }
            e.stable_stack = e.words.len();
        } else if let Some(w) = write {
            if repeated < 7 {
                self.end = 0;
                return;
            }
            self.guard = Some((read, w));
        }
    }

    fn guard(e: &mut Emit, read: Range, w: Range) {
        // Every host mapping starts at a page-aligned file offset. Two
        // different VAs aliasing the same byte must agree modulo 4096.
        // Reject the entire circular interval where either range overlaps
        // the other, preserving NZCV and the pre-run register file.
        e.emit(0xcb000000 | gpr(read.base) << 16 | gpr(w.base) << 5);
        e.add_const(0, 0, w.hi - 1 - read.lo, true);
        e.emit(0x92402c00); // and x0,x0,#4095
        e.add_const(0, 0, -(w.hi - w.lo + read.hi - read.lo - 1), true);
        e.emit(0xb6f80040); // tbz x0,#63,+8
        e.exit(ExitKind::Bail(e.ip), None);
    }

    pub(in crate::jit2) fn prepare(&mut self, e: &mut Emit, n: &Node) {
        e.vector_source = None;
        e.finite_operand = false;
        e.vector_load = None;
        if e.count == self.begin
            && let Some((read, w)) = self.guard
        {
            e.ip = n.inst.ip();
            Self::guard(e, read, w);
        }
        if e.count < self.begin || e.count >= self.end || !operand(n) {
            return;
        }
        let disp = n.inst.memory_displacement64() as i64;
        let Some((k, (_, slot))) = self
            .loads
            .iter_mut()
            .enumerate()
            .find(|(_, (off, _))| *off == disp)
        else {
            return;
        };
        if *slot == 0 {
            *slot = 8 + k as u32;
            e.vector_load = Some(*slot);
        } else {
            e.vector_source = Some(*slot);
            e.finite_operand = self.finite;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jit2::{Cpu, compile, flow};

    #[test]
    fn repeated_reads_preserve_store_order_and_reject_shared_aliases() {
        // padd-like XOR operands, one store between every pair of reads.
        let mut bytes = vec![];
        for n in 0..8u8 {
            bytes.extend([0x0f, 0x57, 0x02, 0x0f, 0x11, 0x41, n * 16]); // xorps xmm0,[rdx]; movups [rcx+n],xmm0
        }
        let make =
            || compile(0, |p| Some(bytes.get(p as usize..)?.to_vec()), |_, _| false).unwrap();
        let e = memory::with_bounds((0, 1), make);
        assert_eq!(e.sites.len(), 9);
        let code = flow::publish_once(&e);
        let slow = flow::publish_once(&make());
        for delta in -129i64..=18 {
            let mut a = Cpu::default();
            a.gpr[2] = 256;
            a.gpr[1] = 256u64.wrapping_add_signed(delta);
            a.set_flags(0x8d5);
            let mut b = a.clone();
            let mut data = [123u8; 512];
            let mut other = data;
            let ip = unsafe { code.run(&mut a, data.as_mut_ptr()) };
            if (-127..16).contains(&delta) {
                assert_eq!(ip, 0);
                assert_eq!(a, b);
                assert_eq!(data, other);
            } else {
                assert_eq!(ip, bytes.len() as u64);
                unsafe { slow.run(&mut b, other.as_mut_ptr()) };
                assert_eq!(a.ymm, b.ymm);
                assert_eq!(a.flags(), b.flags());
                assert_eq!(data, other);
            }
        }
        let mut image = crate::pe::Image::parse(&crate::tests::pe(&[0xc3])).unwrap();
        let va = 0x6_0000_0000;
        image.test_shared_views(&[(va, 65536, 65536, 4), (va + 0x20000, 0, 131072, 4)]);
        let mut cpu = Cpu::default();
        cpu.gpr[1] = va;
        cpu.gpr[2] = va + 0x30000;
        image.put64(va, 42).unwrap();
        assert_eq!(image.read64(cpu.gpr[2]).unwrap(), 42);
        assert_eq!(unsafe { code.run(&mut cpu, image.jit_base()) }, 0);
        assert_eq!(image.read64(va).unwrap(), 42);
        assert_eq!(cpu.steps, 0);
    }
}
