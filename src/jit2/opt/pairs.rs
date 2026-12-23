//! A stack proof permits loading both neighbors with LDP. Keep the second
//! value in a non-architectural register until its original use. Never cross
//! a store, side exit, scalar lane operation, or unproven memory access.
use super::{M, Node, Op, R, Slot};
use crate::jit2::Emit;
use iced_x86::EncodingKind;

#[derive(Default, Debug)]
pub(in crate::jit2) struct Pairs(Vec<(usize, usize, Option<u32>)>);

fn consecutive(prior: &[Node], index: R) -> bool {
    let mut defs = prior.iter().rev().filter(|n| {
        !n.skip
            && n.defs
                .iter()
                .any(|d| d.slot == Slot::Gpr(index.number() as u8))
    });
    let Some(shift) = defs.next().map(|n| &n.inst) else {
        return false;
    };
    if shift.mnemonic() != M::Shl
        || shift.op1_kind() != Op::Immediate8
        || !shift.op0_register().is_gpr32()
    {
        return false;
    }
    let bits = shift.immediate8() & 31;
    bits > 4
        || (bits == 4
            && defs.next().is_some_and(|n| {
                let i = &n.inst;
                i.mnemonic() == M::And
                    && i.op0_register().is_gpr32()
                    && i.try_immediate(1).is_ok_and(|v| v & 1 == 0)
            }))
}

fn load(n: &Node) -> bool {
    let i = &n.inst;
    !n.skip
        && !n.may_fault
        && i.op1_kind() == Op::Memory
        && i.memory_base() == R::RSP
        && i.memory_index().is_gpr64()
        && i.memory_index_scale() == 1
        && !matches!(i.segment_prefix(), R::FS | R::GS)
        && matches!(
            i.mnemonic(),
            M::Movaps | M::Movups | M::Movdqa | M::Movdqu | M::Mulps | M::Addps | M::Subps
        )
}

impl Pairs {
    pub(in crate::jit2) fn plan(nodes: &[Node]) -> Self {
        let mut pairs = Self::default();
        for (k, n) in nodes.iter().enumerate() {
            let i = &n.inst;
            if !load(n)
                || !matches!(i.mnemonic(), M::Movaps | M::Movups | M::Movdqa | M::Movdqu)
                || !consecutive(&nodes[..k], i.memory_index())
            {
                continue;
            }
            let mut advanced = false;
            for (j, n) in nodes.iter().enumerate().skip(k + 1).take(12) {
                let next = &n.inst;
                if n.skip
                    || n.may_fault
                    || next.encoding() != EncodingKind::Legacy
                    || next.op0_kind() == Op::Memory
                {
                    break;
                }
                if !advanced
                    && next.mnemonic() == M::Or
                    && next.op0_register() == i.memory_index().full_register32()
                    && next.try_immediate(1).ok() == Some(16)
                {
                    advanced = true;
                } else if advanced
                    && load(n)
                    && next.memory_index() == i.memory_index()
                    && next.memory_displacement64() == i.memory_displacement64()
                {
                    if !pairs.0.iter().any(|&(_, b, _)| b == j) {
                        pairs.0.push((k, j, None));
                    }
                    break;
                } else if !matches!(
                    next.mnemonic(),
                    M::Mulps | M::Addps | M::Subps | M::Movaps | M::Movups | M::Movdqa | M::Movdqu
                ) {
                    break;
                }
            }
            if pairs.0.len() == 4 {
                break;
            }
        }
        pairs
    }
    // Only after emitting the actual LDP do we know that a second
    // address will never be formed. In the guarded vector run, require
    // every use to be such a lane and a full overwrite before any exit.
    pub(in crate::jit2) fn dead_index(&self, at: usize, nodes: &[Node]) -> bool {
        let i = &nodes[0].inst;
        let d = i.op0_register();
        if i.mnemonic() != M::Or
            || !d.is_gpr32()
            || nodes[0].live != 0
            || i.try_immediate(1).ok() != Some(16)
        {
            return false;
        }
        let mut paired = false;
        for (k, n) in nodes.iter().enumerate().skip(1).filter(|(_, n)| !n.skip) {
            let j = &n.inst;
            if n.may_fault || j.flow_control() != iced_x86::FlowControl::Next {
                return false;
            }
            if j.memory_base() == d.full_register() || j.memory_index() == d.full_register() {
                if self.source(at + k).is_none() {
                    return false;
                }
                paired = true;
            }
            if j.op0_register().is_gpr() || j.op1_register().is_gpr() {
                return paired
                    && matches!(j.mnemonic(), M::Mov | M::Movsx | M::Movzx | M::Movsxd)
                    && j.op0_register() == d
                    && j.op1_kind() == Op::Memory;
            }
            if !j.op0_register().is_xmm() && !j.op1_register().is_xmm() {
                return false;
            }
        }
        false
    }

    pub(in crate::jit2) fn source(&self, k: usize) -> Option<u32> {
        self.0.iter().find(|(_, b, _)| *b == k)?.2
    }
    pub(in crate::jit2) fn load(&mut self, e: &mut Emit, address: u32) {
        if address >> 10 < 64
            && let Some((n, (_, _, v))) = self
                .0
                .iter_mut()
                .enumerate()
                .find(|(_, (a, _, _))| *a == e.count)
        {
            *v = Some(n as u32 + 4);
            e.vector_load = *v;
        }
    }
}

#[test]
fn pair_matches_independent_loads_and_requires_clear_index_bit() {
    use crate::jit2::{Cpu, compile, flow, memory};
    // AND EAX,mask; SHL EAX,4; two MOVAPS; OR EAX,16;
    // MULPS XMM0,[RSP+RAX]; MOVAPS XMM1,[RSP+RAX+512].
    let mut bytes=*b"\x83\xe0\x1e\xc1\xe0\x04\x0f\x28\x04\x04\x0f\x28\x8c\x04\0\x02\0\0\x83\xc8\x10\x0f\x59\x04\x04\x0f\x28\x8c\x04\0\x02\0\0";
    for mask in [30, 31] {
        bytes[2] = mask;
        let make =
            || compile(0, |p| Some(bytes.get(p as usize..)?.to_vec()), |_, _| false).unwrap();
        let fast = memory::with_bounds((0, 2048), make);
        assert_eq!(
            fast.words
                .iter()
                .filter(|&&w| w & 0xffc00000 == 0xad400000)
                .count(),
            if mask == 30 { 2 } else { 0 }
        );
        let code = flow::publish_once(&fast);
        let plain = flow::publish_once(&memory::with_bounds((0, 0), make));
        let mut data = std::array::from_fn::<_, 256, _>(|k| k as f32 - 127.);
        for i in 0..32 {
            let mut cpu = Cpu::default();
            cpu.gpr[0] = i;
            let mut reference = cpu.clone();
            let a = unsafe { code.run(&mut cpu, data.as_mut_ptr().cast()) };
            let b = unsafe { plain.run(&mut reference, data.as_mut_ptr().cast()) };
            assert_eq!(a, b);
            assert_eq!(cpu, reference, "index {i}, mask {mask}");
        }
    }
}

#[test]
fn only_paired_upper_lanes_can_discard_a_dead_index() {
    use crate::jit2::{Cpu, compile, flow, memory};
    for extra in [false, true] {
        // Two aligned tables. The third load, when present, still needs
        // OR EAX,16 even though the next scalar move overwrites EAX.
        let mut bytes = b"\x83\xe0\x1e\xc1\xe0\x04\x0f\x28\x04\x04\x0f\x28\x94\x04\0\x02\0\0\x83\xc8\x10\x0f\x28\x0c\x04\x0f\x28\x9c\x04\0\x02\0\0".to_vec();
        if extra {
            bytes.extend(b"\x0f\x28\xa4\x04\0\x04\0\0");
        }
        bytes.extend(b"\xf3\x0f\x5b\xc0\xf3\x0f\x5b\xc9\x8b\x04\x24\x85\xc9");
        bytes.extend([0x75, 0u8.wrapping_sub(bytes.len() as u8 + 2)]);
        let make = || {
            compile(
                0,
                |ip| Some(bytes.get(ip as usize..)?.to_vec()),
                |_, _| true,
            )
            .unwrap()
        };
        let fast = memory::with_bounds((0, 2048), make);
        assert!(fast.bounded_conversion);
        assert_eq!(fast.words.contains(&0x321c0108), extra);
        let code = flow::publish_once(&fast);
        let reference = flow::publish_once(&memory::with_bounds((0, 0), make));
        let mut data = std::array::from_fn::<_, 512, _>(|n| n as f32 - 256.);
        for x in 0..32 {
            let mut a = Cpu::default();
            a.gpr[0] = x;
            let mut b = a.clone();
            assert_eq!(
                unsafe { code.run(&mut a, data.as_mut_ptr().cast()) },
                unsafe { reference.run(&mut b, data.as_mut_ptr().cast()) }
            );
            assert_eq!(a, b);
        }
    }
}
