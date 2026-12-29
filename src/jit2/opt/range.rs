//! Prove that every packed conversion in a loop fits in i32. Entry checks
//! bound the *actual* floating-point inputs, not the result of a sample run.
//! Work with powers of two, so a rounding step cannot exceed its bound.
use super::{M, Node, Op, R, Slot};
use crate::jit2::{Emit, ExitKind, stack};
use iced_x86::{EncodingKind, FlowControl};

const EXP: u8 = 14; // 2^14 * 2^14 + 2^14 * 2^14 still fits.

#[derive(Default)]
struct Inputs {
    regs: u16,
    reads: Option<(i64, i64)>,
    writes: Option<(i64, i64)>,
}

fn include(span: &mut Option<(i64, i64)>, lo: i64, hi: i64) {
    let (a, b) = span.get_or_insert((lo, hi));
    *a = (*a).min(lo);
    *b = (*b).max(hi);
}

fn prove(nodes: &[Node]) -> Option<Inputs> {
    let mut inputs = Inputs::default();
    let mut max = [u64::MAX; 16];
    let mut aligned = [false; 16];
    let mut bound = [None::<u8>; 16];
    let mut defined = 0u16;
    let mut conversions = 0;
    for n in nodes.iter().filter(|n| !n.skip) {
        let i = &n.inst;
        if n.may_fault
            || i.encoding() != EncodingKind::Legacy
            || i.is_string_instruction()
            || !(i.flow_control() == FlowControl::Next || i.is_jcc_short_or_near())
        {
            return None;
        }
        let (d, s) = (i.op0_register(), i.op1_register());
        let store = n.defs.iter().any(|v| v.slot == Slot::Mem);
        let load = d.is_xmm() && i.op1_kind() == Op::Memory;
        if store || load {
            if i.memory_base() != R::RSP
                || matches!(i.segment_prefix(), R::FS | R::GS)
                || (store && i.op0_kind() != Op::Memory)
            {
                return None;
            }
            let index = stack::max_index(i, &max);
            let lo = i.memory_displacement64() as i64;
            if index > 4096 || lo.unsigned_abs() > 65536 {
                return None;
            }
            let hi = lo + index as i64 + i.memory_size().size() as i64;
            if store {
                include(&mut inputs.writes, lo, hi);
            } else {
                // A bound on the last possible byte alone is insufficient:
                // an unaligned load could assemble a NaN from two small floats.
                if i.memory_size().size() != 16
                    || lo & 15 != 0
                    || hi & 15 != 0
                    || i.memory_index() != R::None
                        && i.memory_index_scale() < 4
                        && !aligned[i.memory_index().number()]
                {
                    return None;
                }
                include(&mut inputs.reads, lo, hi);
            }
        }
        let mut value = None;
        if d.is_xmm() {
            let lhs = bound[d.number()];
            let rhs = if load {
                Some(EXP)
            } else if s.is_xmm() && !(s == d && matches!(i.mnemonic(), M::Xorps | M::Pxor)) {
                if defined & (1 << s.number()) == 0 {
                    inputs.regs |= 1 << s.number();
                    Some(EXP)
                } else {
                    bound[s.number()]
                }
            } else {
                None
            };
            value = match i.mnemonic() {
                M::Xorps | M::Pxor if s == d => Some(0),
                M::Cvtsi2ss if s.is_gpr32() && max[s.number()] <= 1 << EXP => Some(lhs?.max(EXP)),
                M::Movaps | M::Movups | M::Movdqa | M::Movdqu => rhs,
                M::Shufps => Some(lhs?.max(rhs?)),
                M::Mulps => Some(lhs?.checked_add(rhs?)?),
                M::Addps | M::Subps => Some(lhs?.max(rhs?).checked_add(1)?),
                M::Cvttps2dq | M::Cvtps2dq if rhs? < 31 => {
                    conversions += 1;
                    None
                }
                M::Packssdw => None,
                _ => return None,
            };
        }
        if value.is_some_and(|exp| exp > 126) {
            return None;
        }
        let bound_gpr = stack::result(i, &max);
        for def in &n.defs {
            match def.slot {
                Slot::Xmm(r) if d.is_xmm() && r as usize == d.number() => {
                    bound[r as usize] = value;
                    defined |= 1 << r;
                }
                Slot::Xmm(_) | Slot::Gpr(4) => return None,
                Slot::Gpr(r) if d.is_gpr() && d.full_register().number() == r as usize => {
                    let k = r as usize;
                    aligned[k] = (d.is_gpr32() || d.is_gpr64())
                        && match i.mnemonic() {
                            M::Shl | M::Sal if i.op1_kind() == Op::Immediate8 => {
                                i.immediate8() & 31 >= 2
                            }
                            M::And => i.try_immediate(1).is_ok_and(|n| n & 3 == 0),
                            M::Or | M::Add => {
                                aligned[k] && i.try_immediate(1).is_ok_and(|n| n & 3 == 0)
                            }
                            _ => bound_gpr == 0,
                        };
                    max[k] = bound_gpr
                }
                Slot::Gpr(_) => return None,
                _ => {}
            }
        }
    }
    if conversions < 2 || inputs.regs & defined != 0 {
        return None;
    }
    let (lo, hi) = inputs.reads?;
    if hi - lo > 2048 {
        return None;
    }
    if let Some((a, b)) = inputs.writes
        && ((lo < b && a < hi) || hi.max(b) - lo.min(a) > 4096)
    {
        return None;
    }
    Some(inputs)
}

pub(in crate::jit2) fn guard(e: &mut Emit, nodes: &[Node]) {
    if e.stable_stack == 0 {
        return;
    }
    let Some(inputs) = prove(nodes) else { return };
    let (lo, hi) = inputs.reads.unwrap();
    e.ip = nodes[0].inst.ip();
    // Treat sign-cleared floats as unsigned integers: infinities and NaNs
    // (including signaling NaNs) are larger than every finite magnitude.
    e.emit(0x4f00e401); // movi v1.16b,#0
    for k in 0..16 {
        if inputs.regs & (1 << k) != 0 {
            e.emit(0x4ea0f802 | (16 + k) << 5); // fabs v2.4s,vN.4s
            e.emit(0x6ea26421); // umax v1.4s,v1.4s,v2.4s
        }
    }
    e.emit(0x8b0c0360);
    e.add_const(0, 0, lo, true);
    e.imm(1, (hi - lo) as u64);
    e.emit(0xd1004021); // sub x1,x1,#16
    e.access(0x3ce16802); // ldr q2,[x0,x1] (inside the already probed span)
    e.emit(0x4ea0f842);
    e.emit(0x6ea26421);
    e.emit(0xb5ffff81); // cbnz x1,-16
    e.emit(0x6eb0a821); // umaxv s1,v1.4s
    e.emit(0x1e260020); // fmov w0,s1
    e.imm(1, u64::from(127 + EXP) << 23);
    e.emit(0xcb000020); // sub x0,x1,x0
    e.emit(0xb6f80040);
    e.exit(ExitKind::Bail(e.ip), None);
    e.stable_stack = e.words.len();
    e.bounded_conversion = true;
}

// A self-broadcast can stay in its source lane until a destructive MULPS
// consumes it. Only the range-checked run can commute its floating operands.
// Stop at all observable boundaries, even an intervening conditional exit.
pub(in crate::jit2) fn broadcast(e: &mut Emit, nodes: &[Node]) {
    let i = &nodes[0].inst;
    let reg = i.op0_register();
    if !e.bounded_conversion
        || e.broadcast_lane.is_some()
        || nodes[0].skip
        || i.mnemonic() != M::Shufps
        || i.op1_register() != reg
        || !matches!(i.immediate8(), 0 | 0x55 | 0xaa | 0xff)
    {
        return;
    }
    let slot = Slot::Xmm(reg.number() as u8);
    for n in nodes[1..].iter().filter(|n| !n.skip) {
        let op = &n.inst;
        if n.may_fault || op.flow_control() != FlowControl::Next {
            return;
        }
        if n.uses.iter().chain(&n.defs).any(|v| v.slot == slot) {
            if op.mnemonic() != M::Mulps || op.op0_register() == op.op1_register() {
                return;
            }
            if op.op0_register() == reg {
                e.broadcast_lane = Some((16 + reg.number() as u32, u32::from(i.immediate8() & 3)));
                return;
            }
        }
    }
}

#[test]
fn bounded_conversions_require_immutable_aligned_inputs() {
    use crate::jit2::{Cpu, compile, flow, memory};
    // movaps xmm0,[rsp]; movaps xmm1,[rsp+16]; mulps xmm0,xmm2; addps xmm1,xmm0;
    // cvttps2dq xmm0,xmm0; cvttps2dq xmm1,xmm1; packssdw; movups [rsp+32],xmm0.
    let mut bytes = b"\x0f\x28\x04\x24\x0f\x28\x4c\x24\x10\x0f\x59\xc2\x0f\x58\xc8\xf3\x0f\x5b\xc0\xf3\x0f\x5b\xc9\x66\x0f\x6b\xc1\x0f\x11\x44\x24\x20".to_vec();
    let make = |body: &[u8], end| {
        let mut code = body.to_vec();
        code.extend([0x75, 0u8.wrapping_sub(body.len() as u8 + 2)]);
        memory::with_bounds((0, end), || {
            compile(0, |ip| Some(code.get(ip as usize..)?.to_vec()), |_, _| true)
        })
        .unwrap()
    };
    let fast = make(&bytes, 4096);
    assert!(fast.bounded_conversion);
    let block = flow::publish_once(&fast);
    let original = flow::publish_once(&make(&bytes, 0));
    for x in [
        -16384.,
        -0.,
        1.25,
        16384.,
        16385.,
        f32::NAN,
        f32::NEG_INFINITY,
        f32::MAX,
    ] {
        for reg in [false, true] {
            let mut cpu = Cpu::default();
            cpu.set_flags(64);
            let scale = if reg { x } else { 16384. };
            cpu.ymm[2][..2].fill(u64::from(scale.to_bits()) * 0x100000001);
            let mut data = [
                1f32,
                -1.,
                2.,
                if reg { -2. } else { x },
                1.,
                -1.,
                0.,
                1.,
                0.,
                0.,
                0.,
                0.,
            ];
            let mut reference = cpu.clone();
            let mut other = data;
            let ip = unsafe { block.run(&mut cpu, data.as_mut_ptr().cast()) };
            if x.abs() > 16384. || !x.is_finite() {
                assert_eq!(ip, 0);
                assert_eq!(cpu, reference);
                assert_eq!(data.map(f32::to_bits), other.map(f32::to_bits));
            } else {
                assert_eq!(ip, unsafe {
                    original.run(&mut reference, other.as_mut_ptr().cast())
                });
                assert_eq!(cpu, reference);
                assert_eq!(data.map(f32::to_bits), other.map(f32::to_bits));
            }
        }
    }
    for mask in [0, 0x55, 0xaa, 0xff] {
        // Reuse a broadcast twice, the second time as a destructive input.
        let mut body = bytes[..9].to_vec();
        body.extend([
            0x0f, 0xc6, 0xc9, mask, 0x0f, 0x59, 0xc1, 0x0f, 0x59, 0x0c, 0x24,
        ]);
        body.extend_from_slice(&bytes[15..]);
        let fast = make(&body, 4096);
        assert!(fast.bounded_conversion);
        assert_eq!(
            fast.words
                .iter()
                .filter(|&&w| w & 0xffc0f400 == 0x4f809000)
                .count(),
            2
        );
        let mut a = Cpu::default();
        a.set_flags(64);
        let mut b = a.clone();
        let mut data = [2f32, 3., -2., 5., 7., 8., -3., 0., 0., 0., 0., 0.];
        let mut other = data;
        let ip = unsafe { flow::publish_once(&fast).run(&mut a, data.as_mut_ptr().cast()) };
        assert_eq!(ip, unsafe {
            flow::publish_once(&make(&body, 0)).run(&mut b, other.as_mut_ptr().cast())
        });
        assert_eq!(a, b);
        assert_eq!(data.map(f32::to_bits), other.map(f32::to_bits));
    }
    *bytes.last_mut().unwrap() = 16;
    assert!(!make(&bytes, 4096).bounded_conversion); // output aliases input
    *bytes.last_mut().unwrap() = 64;
    let mut indexed = b"\x83\xe0\x10\x83\xc8\x01\x83\xe0\x0f\x83\xc0\x01\x0f\x10\x04\x04".to_vec();
    indexed.extend_from_slice(&bytes[4..]);
    assert!(!make(&indexed, 4096).bounded_conversion); // EAX <= 16, low bits unknown
    bytes.extend([0x0f, 0x28, 0xd0]);
    assert!(!make(&bytes, 4096).bounded_conversion); // scale changes on the backedge
}
