//! Legacy SSE on the region register file. v16..v31 are live XMMs, so
//! destructive scalar FP operations must merge their low lane explicitly.
//! v0 holds a memory operand. All other vector temporaries start at v1.
use super::{Emit, gpr, order};
use iced_x86::{EncodingKind, Instruction, Mnemonic as M, OpKind, Register, RflagsBits};

mod chain;
pub(super) use chain::{Lanes, Zeros};
mod float;
pub(super) use float::flags;
mod packed;
#[cfg(test)]
mod tests;

fn rr(op: u32, d: u32, a: u32, b: u32) -> u32 {
    op | b << 16 | a << 5 | d
}

fn copy(e: &mut Emit, d: u32, s: u32) {
    if d != s {
        e.emit(rr(0x4ea01c00, d, s, s)); // ORR
    }
}

fn insert(e: &mut Emit, bytes: u32, d: u32, dst: u32, s: u32, src: u32) {
    let imm5 = (2 * dst + 1) * bytes;
    e.emit(0x6e000400 | imm5 << 16 | (src * bytes) << 11 | s << 5 | d);
}

fn xmm(r: Register) -> u32 {
    debug_assert!(r.is_xmm() && r.number() < 16);
    16 + r.number() as u32
}

fn addr(e: &mut Emit, i: &Instruction) -> u32 {
    if i.memory_base().is_gpr64()
        && i.memory_index() == Register::None
        && i.memory_displacement64() == 0
        && !matches!(i.segment_prefix(), Register::FS | Register::GS)
    {
        return gpr(i.memory_base());
    }
    e.addr(i, 0);
    0
}

// Use a single fault site even for a 128-bit access. A faulting LDR leaves
// its destination untouched. No flags or guest registers change before it.
fn memory(e: &mut Emit, i: &Instruction, v: u32, store: bool) {
    let bytes = i.memory_size().size() as u32;
    let op = match bytes {
        1 => 0x3c206800,
        2 => 0x7c206800,
        4 => 0xbc206800,
        8 => 0xfc206800,
        16 => 0x3ca06800,
        _ => unreachable!(),
    };
    let op = op | u32::from(!store) << 22;
    if let Some(address) = e.vector_address.or_else(|| order::operand(i, bytes)) {
        // The same opcode with an unsigned offset.
        e.access((op ^ 0x01206800 | v) ^ address);
        return;
    }
    let (base, va) = if let Some(index) = e.stack_index(i) {
        (7, index)
    } else {
        (27, addr(e, i))
    };
    e.fault(rr(op, v, base, va));
}

fn source(e: &mut Emit, i: &Instruction) -> u32 {
    if i.op1_kind() == OpKind::Memory {
        if let Some(v) = e.vector_source {
            return v;
        }
        let v = e.vector_load.unwrap_or(0);
        memory(e, i, v, false);
        v
    } else {
        xmm(i.op1_register())
    }
}

pub(crate) fn emit(e: &mut Emit, i: &Instruction, live: u32) -> bool {
    let (a, b) = (i.op0_register(), i.op1_register());
    let m = i.mnemonic();
    // Memory-to-GPR conversions have no explicit XMM operand. All other
    // forms require one, excluding MMX and the MOVSD/CMPSD string opcodes.
    // Only the keys of AESENC128KL and the like have more than 16 bytes.
    if i.encoding() != EncodingKind::Legacy
        || i.memory_size().size() > 16
        || !(a.is_xmm()
            || b.is_xmm()
            || matches!(m, M::Cvttss2si | M::Cvttsd2si | M::Cvtss2si | M::Cvtsd2si))
    {
        return false;
    }
    match m {
        M::Psrldq | M::Pslldq if b == Register::None && a.is_xmm() => {
            let n = u32::from(i.immediate8());
            let d = xmm(a);
            if n >= 16 {
                e.emit(0x4f00e400 | d);
            } else if n != 0 {
                e.emit(0x4f00e401);
                let (lo, hi, shift) = if m == M::Psrldq {
                    (d, 1, n)
                } else {
                    (1, d, 16 - n)
                };
                e.emit(rr(0x6e000000 | shift << 11, d, lo, hi));
            }
        }
        M::Psllw | M::Pslld | M::Psllq | M::Psrlw | M::Psrld | M::Psrlq | M::Psraw | M::Psrad
            if a.is_xmm() && i.op1_kind() == OpKind::Immediate8 =>
        {
            let width = match m {
                M::Psllw | M::Psrlw | M::Psraw => 16,
                M::Psllq | M::Psrlq => 64,
                _ => 32,
            };
            let n = u32::from(i.immediate8());
            let d = xmm(a);
            if n == 0 {
                return true;
            }
            if n >= width && !matches!(m, M::Psraw | M::Psrad) {
                e.emit(0x4f00e400 | d);
            } else {
                let (op, imm) = match m {
                    M::Psllw | M::Pslld | M::Psllq => (0x4f005400, width + n),
                    M::Psraw | M::Psrad => (0x4f000400, 2 * width - n.min(width)),
                    _ => (0x6f000400, 2 * width - n),
                };
                e.emit(op | imm << 16 | d << 5 | d);
            }
        }
        M::Movaps
        | M::Movups
        | M::Movapd
        | M::Movupd
        | M::Movdqa
        | M::Movdqu
        | M::Lddqu
        | M::Movntdqa
        | M::Movntss
        | M::Movntsd
        | M::Movss
        | M::Movsd
        | M::Movd
        | M::Movq => {
            if i.op0_kind() == OpKind::Memory {
                memory(e, i, xmm(b), true);
            } else if i.op1_kind() == OpKind::Memory {
                // LDR S/D zeroes all remaining lanes, unlike register MOVSS/SD.
                if let Some(s) = e.vector_source {
                    copy(e, xmm(a), s);
                } else if let (Some(next), Some(address)) = (e.vector_load, e.vector_address) {
                    // Only the guarded stack pair planner assigns a second
                    // destination to a MOV. The higher Q stays temporary.
                    e.access(
                        0xad400000
                            | (address >> 10) << 15
                            | next << 10
                            | (address & 0x3e0)
                            | xmm(a),
                    );
                } else {
                    memory(e, i, xmm(a), false);
                }
            } else if a.is_gpr() {
                let op = if a.is_gpr64() { 0x9e660000 } else { 0x1e260000 };
                e.emit(op | xmm(b) << 5 | gpr(a));
            } else if b.is_gpr() {
                let op = if b.is_gpr64() { 0x9e670000 } else { 0x1e270000 };
                e.emit(op | gpr(b) << 5 | xmm(a));
            } else {
                let (d, s) = (xmm(a), xmm(b));
                match m {
                    M::Movss => insert(e, 4, d, 0, s, 0),
                    M::Movsd => insert(e, 8, d, 0, s, 0),
                    M::Movq => e.emit(0x1e604000 | s << 5 | d),
                    _ => copy(e, d, s),
                }
            }
        }
        M::Movlhps | M::Movhlps | M::Movhps | M::Movhpd | M::Movlps | M::Movlpd => {
            let hi = u32::from(matches!(m, M::Movlhps | M::Movhps | M::Movhpd));
            if i.op0_kind() == OpKind::Memory {
                let mut s = xmm(b);
                if hi != 0 {
                    e.emit(0x5e180400 | s << 5); // MOV d0, vS.d[1]
                    s = 0;
                }
                memory(e, i, s, true);
            } else {
                let s = source(e, i);
                insert(e, 8, xmm(a), hi, s, u32::from(m == M::Movhlps));
            }
        }
        M::Cvtsi2ss | M::Cvtsi2sd => {
            let double = m == M::Cvtsi2sd;
            let (src, wide) = if i.op1_kind() == OpKind::Memory {
                let wide = i.memory_size().size() == 8;
                // x5 to x7 may hold addresses of the vector code around.
                if !super::int::displaced(e, i, if wide { 64 } else { 32 }, 1, 0) {
                    let va = addr(e, i);
                    e.fault(rr(0xb8606800 | u32::from(wide) << 30, 0, 27, va));
                }
                (0, wide)
            } else {
                (gpr(b), b.is_gpr64())
            };
            let op = 0x1e220000 | u32::from(wide) << 31 | u32::from(double) << 22 | src << 5;
            let d = xmm(a);
            let width = if double { 8 } else { 4 };
            // XORPS/PXOR followed by a register conversion is a full XMM
            // definition. SCVTF already clears the remaining lanes. A memory
            // source has an intervening fault site and must retain the zero.
            if let Some(prev) = e.words.last_mut()
                && *prev == rr(0x6e201c00, d, d, d)
            {
                *prev = op | d;
            } else if e.zeros.above(width, d) {
                e.emit(op | d);
            } else {
                e.emit(op | 1);
                insert(e, width, d, 0, 1, 0);
            }
        }
        M::Cvttss2si | M::Cvttsd2si | M::Cvtss2si | M::Cvtsd2si => {
            let s = source(e, i);
            to_int(e, m, s, a);
        }
        _ if a.is_xmm() && (b.is_xmm() || i.op1_kind() == OpKind::Memory) => {
            let d = xmm(a);
            let s = source(e, i);
            return binary(e, i, d, s, live);
        }
        _ => return false,
    }
    true
}

pub(super) fn binary(e: &mut Emit, i: &Instruction, d: u32, s: u32, live: u32) -> bool {
    float::emit(e, i, d, s, live) || packed::emit(e, i, d, s, live)
}

pub(super) fn to_int(e: &mut Emit, m: M, s: u32, r: Register) {
    float::to_int(e, m, s, r);
}
