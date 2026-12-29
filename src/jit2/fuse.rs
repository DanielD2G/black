//! AArch64 shifted-register ALU instructions consume a shifted copy without
//! allocating a register. The SSA versions ensure no intervening use escapes.
use super::{
    Emit, M, OpKind, gpr,
    ir::{Node, Slot},
};

// A private shift immediately consumed by a commutative logical operation
// needs no MOV at all. Preserve the final flags even before a faulting store.
pub(super) fn in_place(e: &mut Emit, nodes: &[Node]) -> bool {
    let [a, b, ..] = nodes else {
        return false;
    };
    let (shift, op) = (&a.inst, &b.inst);
    let dst = shift.op0_register();
    if a.skip
        || b.skip
        || a.live != 0
        || !(dst.is_gpr32() || dst.is_gpr64())
        || shift.op1_kind() != OpKind::Immediate8
        || op.op0_register() != dst
        || op.op1_kind() != OpKind::Register
        || op.op1_register() == dst
    {
        return false;
    }
    let Some(word) = combined(shift, op, gpr(dst), b.live) else {
        return false;
    };
    e.emit(word);
    if b.live != 0 {
        super::int::logical_result(e, dst.size() as u32 * 8, gpr(dst), b.live);
    }
    true
}

pub(super) fn shifted(e: &mut Emit, nodes: &[Node]) -> bool {
    let [a, b, c, ..] = nodes else {
        return false;
    };
    let (mov, shift, op) = (&a.inst, &b.inst, &c.inst);
    let dst = mov.op0_register();
    if mov.mnemonic() != M::Mov
        || a.skip
        || b.skip
        || c.skip
        || b.live != 0
        || !(dst.is_gpr32() || dst.is_gpr64())
        || mov.op1_kind() != OpKind::Register
        || !mov.op1_register().is_gpr()
        || shift.op0_register() != dst
        || shift.op1_kind() != OpKind::Immediate8
        || op.op0_register() != dst
        || op.op1_kind() != OpKind::Register
        || op.op1_register() == dst
    {
        return false;
    }
    let slot = Slot::Gpr(dst.full_register().number() as u8);
    if !a.defs.iter().any(|v| v.slot == slot && b.uses.contains(v))
        || !b.defs.iter().any(|v| v.slot == slot && c.uses.contains(v))
    {
        return false;
    }
    let Some(word) = combined(shift, op, gpr(mov.op1_register()), c.live) else {
        return false;
    };
    e.emit(word);
    if c.live != 0 {
        super::int::logical_result(e, dst.size() as u32 * 8, gpr(dst), c.live);
    }
    true
}

fn combined(
    shift: &super::Instruction,
    op: &super::Instruction,
    src: u32,
    live: u32,
) -> Option<u32> {
    let dst = op.op0_register();
    let kind = match shift.mnemonic() {
        M::Shl | M::Sal => 0,
        M::Shr => 1,
        M::Sar => 2,
        M::Ror | M::Rol => 3,
        _ => return None,
    };
    let opcode = match op.mnemonic() {
        M::Xor => 0x4a000000,
        M::Or => 0x2a000000,
        M::And => 0x0a000000,
        M::Add if kind != 3 && live == 0 => 0x0b000000,
        _ => return None,
    };
    let mut amount = u32::from(shift.immediate8());
    if shift.mnemonic() == M::Rol {
        amount = amount.wrapping_neg();
    }
    amount &= dst.size() as u32 * 8 - 1;
    Some(
        opcode
            | u32::from(dst.is_gpr64()) << 31
            | kind << 22
            | src << 16
            | amount << 10
            | gpr(op.op1_register()) << 5
            | gpr(dst),
    )
}

#[test]
fn shifted_copy_needs_no_move_and_does_not_hide_inputs() {
    use super::{Cpu, compile, flow};
    let bytes = b"\x89\xc2\xc1\xe2\x0d\x31\xc2\x85\xc9";
    let e = compile(
        0,
        |ip| Some(bytes.get(ip as usize..)?.to_vec()),
        |_, _| false,
    )
    .unwrap();
    assert_eq!(e.words[0], 0x4a08350a);
    let p = flow::publish_once(&e);
    let mut c = Cpu::default();
    c.gpr[0] = 0xffff_ffff_1234_5678;
    assert_eq!(
        unsafe { p.run(&mut c, std::ptr::null_mut()) },
        bytes.len() as u64
    );
    assert_eq!(c.gpr[2], u64::from(0x12345678u32 ^ (0x12345678u32 << 13)));
}

// A split induction variable often has a copy updated on each side of
// an addition. In modulo arithmetic (a + b) + k == (a + k) + b. Keep
// both architectural destinations and require all intermediate flags dead.
pub(super) fn induction(e: &mut Emit, nodes: &[Node]) -> bool {
    let [copy, step, op, adjust, ..] = nodes else {
        return false;
    };
    let mov = &copy.inst;
    let dst = mov.op0_register();
    let src = mov.op1_register();
    let rhs = op.inst.op1_register();
    if mov.mnemonic() != M::Mov
        || !(dst.is_gpr32() || dst.is_gpr64())
        || mov.op1_kind() != OpKind::Register
        || !src.is_gpr()
        || src.size() != dst.size()
        || dst == src
        || !matches!(step.inst.mnemonic(), M::Inc | M::Dec)
        || step.inst.op0_register() != src
        || op.inst.mnemonic() != M::Add
        || op.inst.op0_register() != dst
        || op.inst.op1_kind() != OpKind::Register
        || rhs == dst
        || adjust.inst.mnemonic() != step.inst.mnemonic()
        || adjust.inst.op0_register() != dst
        || nodes[..4]
            .iter()
            .any(|n| n.skip || n.may_fault || n.live != 0)
    {
        return false;
    }
    let delta = if step.inst.mnemonic() == M::Inc {
        1
    } else {
        -1
    };
    e.add_const(gpr(src), gpr(src), delta, src.is_gpr64());
    e.emit(
        0x0b000000 | u32::from(dst.is_gpr64()) << 31 | gpr(rhs) << 16 | gpr(src) << 5 | gpr(dst),
    );
    true
}

// SHR followed by a low mask extracts a bit field. Independent integer
// operations may separate the two, but a fault must see the unmasked shift.
pub(super) fn field(e: &mut Emit, nodes: &[Node]) -> usize {
    let shift = &nodes[0];
    let i = &shift.inst;
    let dst = i.op0_register();
    if i.mnemonic() != M::Shr
        || shift.skip
        || shift.live != 0
        || !(dst.is_gpr32() || dst.is_gpr64())
        || i.op1_kind() != OpKind::Immediate8
    {
        return 0;
    }
    let bits = dst.size() as u32 * 8;
    let pos = u32::from(i.immediate8()) & (bits - 1);
    if pos == 0 {
        return 0;
    }
    let reg = dst.full_register();
    for (k, n) in nodes.iter().enumerate().take(6).skip(1) {
        let op = &n.inst;
        let d = op.op0_register();
        if n.skip || n.may_fault || !(d.is_gpr32() || d.is_gpr64()) {
            break;
        }
        if d.full_register() == reg {
            let Ok(mask) = op.try_immediate(1) else {
                break;
            };
            let width = mask.trailing_ones();
            if op.mnemonic() != M::And || width == 0 || width != mask.count_ones() {
                break;
            }
            let r = gpr(reg);
            e.emit(super::int::extract(r, r, pos, width.min(bits - pos), false));
            for other in &nodes[1..k] {
                assert!(super::int::emit(e, &other.inst, 0));
            }
            super::int::logical_result(e, d.size() as u32 * 8, r, n.live);
            return k + 1;
        }
        let independent = match op.mnemonic() {
            M::Inc | M::Dec => true,
            M::Shr | M::Shl | M::Sar | M::And | M::Or | M::Xor | M::Add | M::Sub => {
                op.try_immediate(1).is_ok()
            }
            M::Lea => {
                op.memory_base().full_register() != reg && op.memory_index().full_register() != reg
            }
            _ => false,
        };
        if !independent || n.live != 0 {
            break;
        }
    }
    0
}

// A pair of LEAs can share one scaled index. Fold the intervening
// shift and mask into UBFX, then restore any low zeroes in the ADD.
pub(super) fn scaled_field(e: &mut Emit, nodes: &[Node]) -> bool {
    let [first, copy, shift, mask, last, ..] = nodes else {
        return false;
    };
    let (base, add) = (&first.inst, &last.inst);
    let (v, d) = (base.op0_register(), add.op0_register());
    let x = base.memory_index();
    let a = copy.inst.op1_register();
    if base.mnemonic() != M::Lea
        || add.mnemonic() != M::Lea
        || !v.is_gpr32()
        || !d.is_gpr32()
        || v == d
        || !x.is_gpr64()
        || x.full_register32() == d
        || x.full_register32() == v
        || base.memory_base() != super::R::None
        || base.memory_displacement64() != 0
        || add.memory_index() != x
        || add.memory_base() != d.full_register()
        || add.memory_index_scale() != base.memory_index_scale()
        || add.memory_displacement64() != 0
        || copy.inst.mnemonic() != M::Mov
        || !a.is_gpr32()
        || shift.inst.mnemonic() != M::Shr
        || shift.inst.op1_kind() != OpKind::Immediate8
        || mask.inst.mnemonic() != M::And
        || nodes[1..4].iter().any(|n| n.inst.op0_register() != d)
        || nodes[..5]
            .iter()
            .any(|n| n.skip || n.may_fault || n.live != 0)
    {
        return false;
    }
    let Ok(bits) = mask.inst.try_immediate(1) else {
        return false;
    };
    let bits = bits as u32;
    let low = bits.trailing_zeros();
    let start = low + u32::from(shift.inst.immediate8() & 31);
    let end = start + bits.count_ones();
    if bits == 0 || end > 32 || bits.count_ones() + low + bits.leading_zeros() != 32 {
        return false;
    }
    let scale = base.memory_index_scale().trailing_zeros();
    e.emit(0x0b0003e0 | gpr(x) << 16 | scale << 10 | gpr(v));
    e.emit(0x53000000 | start << 16 | (end - 1) << 10 | gpr(a) << 5 | gpr(d));
    e.emit(0x0b000000 | gpr(d) << 16 | low << 10 | gpr(v) << 5 | gpr(d));
    true
}

#[test]
fn scaled_field_preserves_both_addresses_and_truncated_bits() {
    use super::{Cpu, compile, flow};
    // lea r11d,[r10*8]; mov esi,r9d; shr esi,3; and esi,14; lea esi,[rsi+r10*8]
    let mut bytes = *b"\x46\x8d\x1c\xd5\x00\x00\x00\x00\x44\x89\xce\xc1\xee\x03\x83\xe6\x0e\x42\x8d\x34\xd6\x85\xc0";
    for mask in [0xe, 7, 0xb] {
        bytes[16] = mask;
        let e = compile(
            0,
            |ip| Some(bytes.get(ip as usize..)?.to_vec()),
            |_, _| false,
        )
        .unwrap();
        if mask != 0xb {
            assert_eq!(e.words[1] & 0xffc00000, 0x53000000);
            assert_eq!(e.words[2] & 0xffe00000, 0x0b000000);
        }
        let p = flow::publish_once(&e);
        for a in [0, 7, 16, 63, 512, u64::MAX] {
            for x in [0, 0xff, 0x8000_0000, u64::MAX] {
                let mut c = Cpu::default();
                c.gpr[9] = a;
                c.gpr[10] = x;
                assert_eq!(
                    unsafe { p.run(&mut c, std::ptr::null_mut()) },
                    bytes.len() as u64
                );
                let base = (x as u32).wrapping_mul(8);
                assert_eq!(c.gpr[11], u64::from(base));
                assert_eq!(
                    c.gpr[6],
                    u64::from(base.wrapping_add(a as u32 >> 3 & u32::from(mask)))
                );
            }
        }
    }
}

#[test]
fn field_masks_shift_counts_and_preserves_and_flags() {
    use super::{Cpu, compile, flow};
    // shr rax,imm8; and ecx,7; lea rdx,[rcx+1]; and eax,31
    let mut bytes = *b"\x48\xc1\xe8\x05\x83\xe1\x07\x48\x8d\x51\x01\x83\xe0\x1f";
    for amount in [5, 29, 63, 69] {
        bytes[3] = amount;
        for wide in [false, true] {
            let code = &bytes[usize::from(!wide)..];
            let e = compile(
                0,
                |ip| Some(code.get(ip as usize..)?.to_vec()),
                |_, _| false,
            )
            .unwrap();
            let bits = if wide { 64 } else { 32 };
            let pos = u32::from(amount) % bits;
            assert_eq!(
                e.words[0],
                super::int::extract(8, 8, pos, 5.min(bits - pos), false)
            );
            let p = flow::publish_once(&e);
            for x in [0, 32, 96, 0xbfff_ffff_0000_0000, u64::MAX] {
                let mut c = Cpu::default();
                c.gpr[0] = x;
                c.gpr[1] = 11;
                c.set_flags(0x8d5);
                assert_eq!(
                    unsafe { p.run(&mut c, std::ptr::null_mut()) },
                    code.len() as u64
                );
                let val = (if wide { x } else { x as u32 as u64 }) >> pos & 31;
                assert_eq!(&c.gpr[..3], &[val, 3, 4]);
                let flags = if val == 0 {
                    0x44
                } else if val.count_ones() % 2 == 0 {
                    4
                } else {
                    0
                };
                assert_eq!(c.flags() & 0x8c5, flags);
            }
        }
    }
}

#[test]
fn field_keeps_observable_intermediate_values() {
    use super::compile;
    for middle in [
        &b"\x89\x11"[..], // store can fault
        b"\x8d\x48\x01",  // lea ecx,[rax+1]
        b"\x8d\x0c\x42",  // lea ecx,[rdx+rax*2]
        b"\x89\xc1",      // mov ecx,eax
        b"\x83\xc0\x01",  // add eax,1
        b"\x0f\x92\xc1",  // setc cl
    ] {
        let bytes = [&b"\x48\xc1\xe8\x05"[..], middle, b"\x83\xe0\x1f"].concat();
        let e = compile(
            0,
            |ip| Some(bytes.get(ip as usize..)?.to_vec()),
            |_, _| false,
        )
        .unwrap();
        assert_ne!(e.words[0], super::int::extract(8, 8, 5, 5, false));
    }
}
