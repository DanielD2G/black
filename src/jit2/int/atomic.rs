//! LSE returns the original value in A. Compute flags from that value after
//! the access, so neither a fault nor a CAS retry needs register rollback.
use super::*;
use alu::{Source, compute};

fn pointer(e: &mut Emit, v: u32, bits: u32) {
    e.emit(rr(0x8b000000, VA, BASE, v));
    if bits > 8 {
        // A split access goes to tier one with the original NZCV intact.
        e.emit(0x92400000 | (bits.trailing_zeros() - 4) << 10 | VA << 5 | 17);
        e.emit(0xb4000051); // CBZ x17,+8
        e.bail_if(14);
    }
}

fn lse(e: &mut Emit, bits: u32, op: u32, src: u32) {
    e.access(rr(0x38e00000 | size(bits) | op << 12, A, VA, src));
}

pub(super) fn locked(e: &mut Emit, m: M, bits: u32, v: u32, src: Source) -> bool {
    pointer(e, v, bits);
    let mut b = src.reg(e);
    let op = match m {
        M::Add | M::Inc | M::Xadd => 0,
        M::Sub | M::Dec | M::Sbb | M::Adc => {
            let op = if matches!(m, M::Sbb | M::Adc) {
                0xda000000
            } else {
                0xcb000000
            };
            e.emit(rr(op, 3, ZR, b));
            if m == M::Adc {
                e.emit(rr(0xcb000000, 3, ZR, 3));
            }
            b = 3;
            0
        }
        M::And => {
            e.emit(rr(0xaa200000, 3, ZR, b));
            b = 3;
            1
        }
        M::Not => {
            e.imm(3, u64::MAX);
            b = 3;
            2
        }
        M::Xor => 2,
        M::Or => 3,
        M::Neg => {
            // Retry CASAL with the observed value, without altering flags.
            crate::jit2::order::aligned(e, 0x39400000 | size(bits) | VA << 5 | A);
            let retry = e.words.len();
            e.mov(3, A);
            e.emit(rr(0xcb000000, OUT, ZR, A));
            e.access(rr(0x08e0fc00 | size(bits), OUT, VA, A));
            e.emit(rr(0xca000000, 3, A, 3));
            e.emit(0xb5000003 | ((retry.wrapping_sub(e.words.len()) as u32 & 0x7ffff) << 5));
            return true;
        }
        _ => return false,
    };
    lse(e, bits, op, b);
    true
}

pub(super) fn exchange(e: &mut Emit, i: &Instruction, live: u32) -> bool {
    let m = i.mnemonic();
    let bits = width(i, 0);
    let mem = i.op0_kind() == Op::Memory;
    let b = read(e, i, 1, B);
    let acc = gpr(R::RAX);
    if mem {
        let v = addr(e, i);
        match m {
            M::Xchg => {
                pointer(e, v, bits);
                lse(e, bits, 8, b);
            }
            M::Cmpxchg if i.has_lock_prefix() => {
                pointer(e, v, bits);
                e.mov(A, acc);
                e.access(rr(0x08e0fc00 | size(bits), b, VA, A));
            }
            M::Xadd if i.has_lock_prefix() => {
                if !locked(e, m, bits, v, Source::Reg(b)) {
                    return false;
                }
            }
            _ => {
                memory(e, v, bits, A, true);
                if m == M::Cmpxchg {
                    // Failed CMPXCHG still writes back the original value.
                    e.emit(extract(3, acc, 0, bits, false));
                    e.emit(rr(0xca000000, 3, A, 3));
                    e.mov(OUT, A);
                    e.emit(0xb5000043); // CBNZ x3,+8
                    e.mov(OUT, b);
                } else {
                    e.emit(rr(0x8b000000, OUT, A, b));
                }
                memory(e, v, bits, OUT, false);
            }
        }
    } else {
        let a = read(e, i, 0, A);
        e.mov(A, a);
    }
    match m {
        M::Xchg => {
            if !mem {
                write(e, i.op0_register(), b);
            }
            write(e, i.op1_register(), A);
        }
        M::Xadd => {
            compute(e, m, bits, OUT, A, Source::Reg(b), live);
            write(e, i.op1_register(), A);
            if !mem {
                write(e, i.op0_register(), OUT);
            }
        }
        _ => {
            compute(e, M::Cmp, bits, OUT, acc, Source::Reg(A), live | F::ZF);
            let equal = e.words.len();
            e.emit(0x54000000);
            write(
                e,
                match bits {
                    8 => R::AL,
                    16 => R::AX,
                    32 => R::EAX,
                    _ => R::RAX,
                },
                A,
            );
            patch(e, equal);
            if !mem {
                // Preserve all bits of the register that isn't written.
                let fail = e.words.len();
                e.emit(0x54000001);
                write(e, i.op0_register(), b);
                patch(e, fail);
            }
        }
    }
    true
}

pub(super) fn pair(e: &mut Emit, i: &Instruction) {
    let wide = i.mnemonic() == M::Cmpxchg16b;
    let v = addr(e, i);
    pointer(e, v, if wide { 128 } else { 64 });
    let a = gpr(R::RAX);
    let d = gpr(R::RDX);
    e.mov(A, a);
    e.mov(B, d);
    e.mov(OUT, gpr(R::RBX));
    e.mov(3, gpr(R::RCX));
    e.access(0x0860fc02 | u32::from(wide) << 30 | VA << 5); // CASPAL
    e.emit(rr(0xca000000, 4, A, a));
    e.emit(rr(0xca000000, 5, B, d));
    e.emit(rr(0x2a000000 | u32::from(wide) << 31, 4, 4, 5));
    e.emit(MRS | 5);
    e.emit(0xf100009f); // CMP x4,#0
    e.emit(cset(4, 0));
    e.emit(insert(5, 4, 30, 1));
    e.emit(0x54000060); // B.EQ +12
    e.mov(a, A);
    e.mov(d, B);
    e.emit(MSR | 5);
}

// x3 has the bit at the bottom. Only C changes, which is CF inverted.
fn bit_to_carry(e: &mut Emit) {
    e.emit(rr(0xaa200000, 3, ZR, 3));
    if std::arch::is_aarch64_feature_detected!("flagm") {
        e.emit(0xba1f8462); // rmif x3,#63,#2
    } else {
        e.emit(MRS | 4);
        e.emit(insert(4, 3, 29, 1));
        e.emit(MSR | 4);
    }
}

/// CF of a BT with a constant, from the register or the byte in A.
pub(super) fn tested(e: &mut Emit, value: u32, bit: u32) {
    e.emit(extract(3, value, bit, 1, false));
    bit_to_carry(e);
}

// The shift takes its count modulo the width, just as the index of a bit.
fn bit_of_register(e: &mut Emit, i: &Instruction, bits: u32) {
    let d = gpr(i.op0_register());
    let op = match i.mnemonic() {
        M::Bts => 0x2a000000,
        M::Btr => 0x0a200000,
        M::Btc => 0x4a000000,
        _ => return,
    };
    let count = if i.op1_kind() == Op::Register {
        gpr(i.op1_register())
    } else {
        e.imm(4, u64::from(i.immediate8()) & u64::from(bits - 1));
        4
    };
    e.imm(3, 1);
    e.emit(rr(sf(bits) | 0x1ac02000, 3, 3, count));
    e.emit(rr(sf(bits) | op, d, d, 3));
}

pub(super) fn bit(e: &mut Emit, i: &Instruction, live: u32) -> bool {
    let bits = width(i, 0);
    let m = i.mnemonic();
    let mem = i.op0_kind() == Op::Memory;
    let carry = live & F::CF != 0;
    if !mem && !carry && bits >= 32 {
        bit_of_register(e, i, bits);
        return true;
    }
    let used = carry || m != M::Bt;
    let mut v = VA;
    let idx = if i.op1_kind() == Op::Register {
        let s = gpr(i.op1_register());
        if mem {
            // Signed bit-string offset, with address-size wrap before FS/GS.
            let mut flat = *i;
            flat.set_segment_prefix(R::None);
            e.addr(&flat, VA);
            e.emit(extract(3, s, 3, bits - 3, true));
            let narrow = i.memory_base().is_gpr32()
                || i.memory_index().is_gpr32()
                || i.memory_base() == R::EIP
                || (i.memory_base() == R::None
                    && i.memory_index() == R::None
                    && i.memory_displ_size() == 4);
            e.emit(rr(0x0b000000 | u32::from(!narrow) << 31, VA, VA, 3));
            if matches!(i.segment_prefix(), R::FS | R::GS) {
                let off = if i.segment_prefix() == R::FS {
                    std::mem::offset_of!(crate::native::Cpu, fs)
                } else {
                    std::mem::offset_of!(crate::native::Cpu, gs)
                };
                e.emit(0xf9400391 | (off as u32 / 8) << 10);
                e.emit(rr(0x8b000000, VA, VA, 17));
            }
        }
        if used {
            let n = if mem { 3 } else { bits.trailing_zeros() };
            e.emit(extract(B, s, 0, n, false));
        }
        B
    } else {
        let n = u32::from(i.immediate8()) & (bits - 1);
        if mem {
            v = addr(e, i);
            if n >= 8 {
                e.emit(0x91000000 | (n >> 3) << 10 | v << 5 | VA);
                v = VA;
            }
        }
        if used {
            e.imm(B, u64::from(if mem { n & 7 } else { n }));
        }
        B
    };
    if m != M::Bt {
        e.imm(3, 1);
        e.emit(rr(0x9ac02000, 3, 3, idx));
    }
    if i.has_lock_prefix() {
        pointer(e, v, 8);
        lse(
            e,
            8,
            match m {
                M::Bts => 3,
                M::Btr => 1,
                M::Btc => 2,
                _ => return false,
            },
            3,
        );
    } else {
        if mem {
            memory(e, v, 8, A, true);
        } else {
            e.mov(A, gpr(i.op0_register()));
        }
        if m != M::Bt {
            let op = match m {
                M::Bts => 0xaa000000,
                M::Btr => 0x8a200000,
                _ => 0xca000000,
            };
            e.emit(rr(op, OUT, A, 3));
            if mem {
                memory(e, v, 8, OUT, false);
            } else {
                write(e, i.op0_register(), OUT);
            }
        }
    }
    if carry {
        e.emit(rr(0x9ac02400, 3, A, idx));
        bit_to_carry(e);
    }
    true
}
