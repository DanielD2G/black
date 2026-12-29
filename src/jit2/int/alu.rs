use super::*;

#[derive(Clone, Copy)]
pub(super) enum Source {
    Reg(u32),
    Imm(u64),
}

impl Source {
    pub(super) fn reg(self, e: &mut Emit) -> u32 {
        match self {
            Self::Reg(r) => r,
            Self::Imm(0) => ZR,
            Self::Imm(n) => {
                e.imm(B, n);
                B
            }
        }
    }
}

// Encode rotated runs of ones, including replicated byte/halfword masks.
fn logical_imm(mut n: u64, mut bits: u32) -> Option<u32> {
    n &= mask(bits);
    if n == 0 || n == mask(bits) {
        return None;
    }
    while bits > 2 && n >> (bits / 2) == n & mask(bits / 2) {
        bits /= 2;
        n &= mask(bits);
    }
    let start = n & !((n << 1) | (n >> (bits - 1)));
    if !start.is_power_of_two() {
        return None;
    }
    let r = start.trailing_zeros().wrapping_neg() & (bits - 1);
    let s = ((bits * 2).wrapping_neg() & 63) | (n.count_ones() - 1);
    Some(u32::from(bits == 64) << 22 | r << 16 | s << 10)
}

fn immediate(n: u64) -> Option<u32> {
    if n < 4096 {
        Some((n as u32) << 10)
    } else if n < 1 << 24 && n & 4095 == 0 {
        Some(1 << 22 | (n as u32 >> 2))
    } else {
        None
    }
}

// Cpu::flags reads PF from the low byte, AF from bit 4 XOR bit 36.
pub(super) fn parity(e: &mut Emit, result: u32, aux: u32, live: u32) {
    if live & PA != 0 {
        e.mov(PAR, result);
        if live & F::AF != 0 {
            e.emit(insert(PAR, aux, 32, 32));
        }
    }
}

// A W result already has a zero high half. ORR duplicates its low
// bits for the parity/auxiliary encoding without a MOV followed by BFI.
pub(in crate::jit2) fn logical_result(e: &mut Emit, bits: u32, result: u32, live: u32) {
    if bits <= 32 && live & F::AF != 0 {
        e.emit(rr(0xaa000000 | 32 << 10, PAR, result, result));
        logical_flags(e, bits, result, live & !PA);
    } else {
        logical_flags(e, bits, result, live);
    }
}

pub(super) fn logical_flags(e: &mut Emit, bits: u32, result: u32, live: u32) {
    if live & NZCV != 0 {
        let mut r = result;
        if bits < 32 {
            e.emit(lsl(4, result, 32 - bits, 32));
            r = 4;
        }
        // CMP #0 sets C and clears V, exactly the inverted x86 logical flags.
        e.emit(sf(bits) | 0x7100001f | r << 5);
    }
    parity(e, result, result, live);
}

fn logical(e: &mut Emit, m: M, bits: u32, d: u32, a: u32, src: Source, live: u32) {
    let and = matches!(m, M::And | M::Test);
    let flags = live & NZCV;
    let enc = match src {
        Source::Imm(n) => logical_imm(n, bits.max(32)),
        _ => None,
    };
    // A low contiguous mask gives a nonnegative result, with AF's
    // auxiliary bit already clear in both halves of x29.
    if m == M::Test
        && let Source::Imm(n @ 1..=15) = src
        && let Some(imm) = logical_imm(n, 32)
    {
        let op = if flags != 0 && flags & F::CF == 0 {
            0x72000000
        } else {
            0x12000000
        };
        e.emit(op | imm | a << 5 | PAR);
        if flags & F::CF != 0 {
            e.emit(0x7100001f | PAR << 5);
        }
        return;
    }
    let narrow_ok = bits >= 32 || enc.is_some() && flags & F::SF == 0;
    let set = and && flags != 0 && flags & F::CF == 0 && narrow_ok;
    let d = if set && m == M::Test && live & PA == 0 {
        ZR
    } else {
        d
    };
    let opc = match m {
        M::Or => 1,
        M::Xor => 2,
        _ if set => 3,
        _ => 0,
    };
    let code = sf(bits) | opc << 29;
    if let Some(imm) = enc {
        e.emit(code | 0x12000000 | imm | a << 5 | d);
    } else {
        let b = src.reg(e);
        if m == M::Test && a == b && !set {
            logical_flags(e, bits, a, live);
            return;
        }
        e.emit(rr(code | 0x0a000000, d, a, b));
    }
    logical_result(e, bits, d, if set { live & PA } else { live });
}

fn flip_c(e: &mut Emit) {
    if std::arch::is_aarch64_feature_detected!("flagm") {
        e.emit(0xd500401f); // CFINV
    } else {
        e.emit(MRS | 7);
        e.emit(0xd26300e7); // EOR x7,x7,#1<<29
        e.emit(MSR | 7);
    }
}

pub(super) fn compute(e: &mut Emit, m: M, bits: u32, d: u32, a: u32, src: Source, live: u32) {
    if matches!(m, M::And | M::Test | M::Xor | M::Or) {
        logical(e, m, bits, d, a, src, live);
        return;
    }
    if m == M::Not {
        e.emit(rr(sf(bits) | 0x2a200000, d, ZR, a));
        return;
    }
    let inc = matches!(m, M::Inc | M::Dec);
    let add = matches!(m, M::Add | M::Adc | M::Inc | M::Xadd);
    let carry = matches!(m, M::Adc | M::Sbb);
    let set = live & (if inc { NZCV & !F::CF } else { NZCV }) != 0;
    let shift = if set { 32u32.saturating_sub(bits) } else { 0 };
    let dst = if m == M::Cmp && live & PA == 0 { ZR } else { d };
    let (a, src) = if m == M::Neg {
        (ZR, Source::Reg(a))
    } else {
        (a, src)
    };
    let imm = match src {
        Source::Imm(n) if !carry && shift == 0 => immediate(n),
        _ => None,
    };
    let b = if imm.is_none() { src.reg(e) } else { ZR };
    let aux = if live & F::AF == 0 {
        ZR
    } else if let Source::Imm(n) = src {
        if n & 16 == 0 {
            a
        } else {
            e.emit(rr(0x2a200000, 3, ZR, a));
            3
        }
    } else if a == ZR {
        b
    } else {
        e.emit(rr(0x4a000000, 3, a, b));
        3
    };
    // Preserve operand bits needed for AF if the destination aliases them.
    let aux = if aux == dst && aux != ZR {
        e.mov(3, aux);
        3
    } else {
        aux
    };
    if set && inc {
        e.emit(cset(7, 2));
    }
    let op = sf(bits) | u32::from(!add) << 30 | u32::from(set) << 29;
    if let Some(imm) = imm {
        e.emit(op | 0x11000000 | imm | a << 5 | dst);
    } else if carry && add && !set {
        // NGC = -b-CF. Neither instruction modifies NZCV before a faulting store.
        e.emit(rr(sf(bits) | 0x5a000000, 4, ZR, b));
        e.emit(rr(sf(bits) | 0x4b000000, dst, a, 4));
    } else {
        let mut lhs = a;
        if shift != 0 && a != ZR {
            e.emit(lsl(4, a, shift, 32));
            lhs = 4;
        }
        if carry {
            if add {
                flip_c(e);
            }
            let mut rhs = b;
            if shift != 0 {
                // Fill the low gap with -carry so the aligned result has
                // zeros below the narrow field (including when testing ZF).
                e.emit(lsl(5, b, shift, 32));
                e.emit(if add { 0x5a9f33f0 } else { 0x5a9f23f0 }); // CSETM CS/CC
                e.emit(rr(0x2a400000 | bits << 10, 5, 5, 16));
                rhs = 5;
            }
            e.emit(rr(op | 0x1a000000, dst, lhs, rhs));
        } else {
            e.emit(rr(op | 0x0b000000 | shift << 10, dst, lhs, b));
        }
        if shift != 0 && dst != ZR {
            e.emit(extract(dst, dst, shift, bits, false));
        }
    }
    if set && inc {
        if std::arch::is_aarch64_feature_detected!("flagm") {
            e.emit(0xba1f84e2); // rmif x7,#63,#2: restore only C
        } else {
            e.emit(MRS | 4);
            e.emit(insert(4, 7, 29, 1));
            e.emit(MSR | 4);
        }
    } else if add && live & F::CF != 0 {
        flip_c(e);
    }
    if bits <= 32 && live & F::AF != 0 && dst != PAR {
        // Wd has a clean upper half. Pack the precomputed auxiliary
        // bit and the low result byte together in one instruction.
        e.emit(rr(0xaa000000 | 32 << 10, PAR, dst, aux));
    } else {
        parity(e, dst, aux, live);
    }
}

// EOR of a register with itself still waits for it. MOV with zero does not.
fn zero(e: &mut Emit, r: R, live: u32) {
    if r.size() >= 4 {
        e.imm(gpr(r), 0);
    } else {
        write(e, r, ZR);
    }
    if live & NZCV != 0 {
        e.emit(0x6b1f03ff); // cmp wzr,wzr
    }
    if live & PA != 0 {
        e.mov(PAR, ZR);
    }
}

pub(super) fn alu(e: &mut Emit, i: &Instruction, live: u32) -> bool {
    let m = i.mnemonic();
    let bits = width(i, 0);
    let mem = i.op0_kind() == Op::Memory;
    let compare = matches!(m, M::Test | M::Cmp);
    if matches!(m, M::Xor | M::Sub) && !mem && i.op1_register() == i.op0_register() {
        zero(e, i.op0_register(), live);
        return true;
    }
    let src = match m {
        M::Inc | M::Dec => Source::Imm(1),
        M::Neg | M::Not => Source::Imm(0),
        _ => match i.try_immediate(1) {
            Ok(n) => Source::Imm(n & mask(bits)),
            Err(_) => Source::Reg(read(e, i, 1, B)),
        },
    };
    let lock = i.has_lock_prefix();
    let mut place = None;
    let a = if lock {
        let v = addr(e, i);
        if !atomic::locked(e, m, bits, v, src) {
            return false;
        }
        A
    } else if mem {
        place = Some(load(e, i, bits, A));
        A
    } else {
        read(e, i, 0, A)
    };
    if compare && live == 0 {
        return true;
    }
    // An unsigned CMOV/SET observes only carry and equality. Zero extension
    // preserves both, so a short immediate fits CMP without shifting either
    // operand to the sign bit. Loads and high-byte extracts already extend.
    if m == M::Cmp
        && bits < 32
        && live & !(F::CF | F::ZF) == 0
        && let Source::Imm(value) = src
        && let Some(imm) = immediate(value)
    {
        let lhs = if mem || high(i.op0_register()) != 0 {
            a
        } else {
            e.emit(extract(A, a, 0, bits, false));
            A
        };
        e.emit(0x7100001f | imm | lhs << 5);
        return true;
    }
    let d = if compare { PAR } else { destination(i) };
    if mem && !compare {
        if let Some(place) = place {
            compute(e, m, bits, OUT, a, src, 0);
            store(e, i, bits, OUT, place);
        }
        if live != 0 {
            if !lock && matches!(m, M::Xor | M::Or | M::And) {
                logical_result(e, bits, OUT, live);
            } else {
                compute(e, m, bits, OUT, a, src, live);
            }
        }
    } else {
        compute(e, m, bits, d, a, src, live);
        if d == OUT && !compare {
            write(e, i.op0_register(), d);
        }
    }
    true
}

pub(super) fn adx(e: &mut Emit, i: &Instruction) {
    let b = read(e, i, 1, B);
    let d = destination(i);
    let cf = i.mnemonic() == M::Adcx;
    e.emit(MRS | 3);
    e.emit(if cf {
        rr(0x2a200000, 4, ZR, 3)
    } else {
        lsl(4, 3, 1, 32)
    });
    e.emit(MSR | 4);
    e.emit(rr(sf(width(i, 0)) | 0x3a000000, d, d, b));
    e.emit(cset(4, if cf { 3 } else { 2 }));
    e.emit(insert(3, 4, if cf { 29 } else { 28 }, 1));
    e.emit(MSR | 3);
}

pub(super) fn carry(e: &mut Emit, m: M) {
    if m == M::Cmc {
        flip_c(e);
        return;
    }
    e.emit(MRS | 3);
    e.emit(if m == M::Clc { 0xb2630063 } else { 0x9262f863 });
    e.emit(MSR | 3);
}
