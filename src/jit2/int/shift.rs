use super::*;

fn rotate(bits: u32, d: u32, hi: u32, lo: u32, right: u32) -> u32 {
    let op = if bits == 64 { 0x93c00000 } else { 0x13800000 };
    rr(op | right << 10, d, hi, lo)
}

pub(super) fn simple(e: &mut Emit, m: M, bits: u32, d: u32, a: u32, count: Option<u32>) {
    let w = bits.max(32);
    let left = matches!(m, M::Shl | M::Sal | M::Rol);
    if let Some(n) = count {
        let op = match m {
            M::Shl | M::Sal => lsl(d, a, n, w),
            M::Sar | M::Shr => {
                let op = extract(d, a, n, w - n, m == M::Sar);
                if w == 32 { op & !0x80400000 } else { op }
            }
            _ => rotate(w, d, a, a, if left { w - n } else { n }),
        };
        e.emit(op);
    } else {
        variable(e, m, w, d, a, B);
    }
}

// Both sides take the count modulo the width.
fn variable(e: &mut Emit, m: M, w: u32, d: u32, a: u32, mut c: u32) {
    let op = match m {
        M::Shl | M::Sal => 0x1ac02000,
        M::Shr => 0x1ac02400,
        M::Sar => 0x1ac02800,
        _ => 0x1ac02c00,
    };
    if m == M::Rol {
        e.emit(rr(0x4b000000, 4, ZR, c));
        c = 4;
    }
    e.emit(rr(sf(w) | op, d, a, c));
}

fn double(e: &mut Emit, bits: u32, left: bool, a: u32, b: u32, count: Option<u32>) {
    let (hi, lo) = if left { (a, b) } else { (b, a) };
    if bits == 16 {
        e.emit(lsl(OUT, hi, 16, 32));
        e.emit(insert(OUT, lo, 0, 16));
        simple(e, if left { M::Rol } else { M::Ror }, 32, OUT, OUT, count);
        // Save the last outgoing bit before dropping the other half.
        e.emit(extract(3, OUT, if left { 0 } else { 31 }, 1, false));
        if left {
            e.emit(extract(OUT, OUT, 16, 16, false));
        }
    } else if let Some(n) = count {
        e.emit(rotate(bits, OUT, hi, lo, if left { bits - n } else { n }));
    } else {
        let l = sf(bits) | 0x1ac02000;
        let r = sf(bits) | 0x1ac02400;
        e.emit(rr(0x4b000000, 4, ZR, B));
        e.emit(rr(if left { r } else { l }, 5, b, 4));
        e.emit(rr(if left { l } else { r }, OUT, a, B));
        e.emit(rr(sf(bits) | 0x2a000000, OUT, OUT, 5));
    }
}

// Rotate the (bits+1)-bit ring without modifying NZCV. x3 is its extra bit.
// The one-bit case is straight-line. Longer rotates use the masked count.
fn through_carry(e: &mut Emit, bits: u32, left: bool, a: u32, count: Option<u32>) {
    e.emit(cset(3, 3));
    e.mov(OUT, a);
    if count != Some(1) {
        e.mov(5, B);
    }
    let top = e.words.len();
    e.emit(extract(4, OUT, if left { bits - 1 } else { 0 }, 1, false));
    if left {
        e.emit(rr(0xaa000400, OUT, 3, OUT));
    } else {
        e.emit(extract(OUT, OUT, 1, bits - 1, false));
        e.emit(insert(OUT, 3, bits - 1, 1));
    }
    e.mov(3, 4);
    if count != Some(1) {
        e.emit(0x510004a5);
        e.emit(0x35000005 | ((top.wrapping_sub(e.words.len()) as u32 & 0x7ffff) << 5));
    }
}

pub(super) fn shift(e: &mut Emit, i: &Instruction, live: u32) {
    let m = i.mnemonic();
    let bits = width(i, 0);
    let left = matches!(m, M::Rol | M::Rcl | M::Shl | M::Sal | M::Shld);
    let ring = matches!(m, M::Rcl | M::Rcr);
    let rot = ring || matches!(m, M::Rol | M::Ror);
    let dbl = matches!(m, M::Shld | M::Shrd);
    let place = (i.op0_kind() == Op::Memory).then(|| load(e, i, bits, A));
    let mut a = if place.is_some() { A } else { read(e, i, 0, A) };
    let mut count = i
        .try_immediate(i.op_count() - 1)
        .ok()
        .map(|c| c as u32 & (bits.max(32) - 1));
    if ring && bits < 32 {
        count = count.map(|c| c % (bits + 1));
    }
    if count == Some(0) {
        if let Some(place) = place {
            store(e, i, bits, a, place);
        } else if bits == 32 {
            write(e, i.op0_register(), a);
        }
        return;
    }
    if bits >= 32 && live == 0 && !ring && !dbl {
        let d = destination(i);
        if count.is_none() {
            variable(e, m, bits, d, a, gpr(R::CL));
        } else {
            simple(e, m, bits, d, a, count);
        }
        if let Some(place) = place {
            store(e, i, bits, d, place);
        }
        return;
    }
    if bits < 32 {
        e.emit(extract(A, a, 0, bits, m == M::Sar));
        a = A;
        if rot && !ring {
            if bits == 8 {
                e.emit(rr(0x2a002000, A, A, A));
            }
            e.emit(rr(0x2a004000, A, A, A));
        }
    }
    let zero = if let Some(n) = count {
        if ring && n != 1 {
            e.imm(B, n.into());
        }
        None
    } else {
        e.emit(extract(
            B,
            gpr(R::CL),
            0,
            if bits == 64 { 6 } else { 5 },
            false,
        ));
        if ring && bits < 32 {
            e.imm(4, (bits + 1).into());
            e.emit(rr(0x1ac00800, 5, B, 4));
            e.emit(rr(0x1b008000 | B << 10, B, 5, 4));
        }
        e.mov(OUT, a);
        let at = e.words.len();
        e.emit(0x34000000 | B);
        Some(at)
    };
    if dbl {
        double(e, bits, left, a, gpr(i.op1_register()), count);
    } else if ring {
        through_carry(e, bits, left, a, count);
    } else {
        simple(e, m, bits, OUT, a, count);
    }
    if let Some(at) = zero {
        patch(e, at);
    }
    if let Some(place) = place {
        store(e, i, bits, OUT, place);
    }
    if live != 0 {
        let skip = e.words.len();
        if zero.is_some() {
            e.emit(0x34000000 | B);
        }
        if !rot {
            alu::logical_flags(e, bits, OUT, live);
        }
        if live & (F::CF | F::OF) != 0 {
            if rot && !ring {
                e.emit(extract(3, OUT, if left { 0 } else { bits - 1 }, 1, false));
            } else if !(rot || dbl && bits == 16) {
                if let Some(n) = count {
                    let pos = if left {
                        bits.wrapping_sub(n) & 63
                    } else {
                        n - 1
                    };
                    e.emit(extract(3, a, pos, 1, false));
                } else {
                    if left {
                        e.imm(4, bits.into());
                        e.emit(rr(0x4b000000, 4, 4, B));
                    } else {
                        e.emit(0x51000400 | B << 5 | 4);
                    }
                    e.emit(rr(0x9ac02400, 3, a, 4));
                }
            }
            e.emit(MRS | 7);
            if live & F::OF != 0 {
                if rot {
                    e.emit(extract(4, OUT, bits - 1, 1, false));
                    if left {
                        e.emit(rr(0x4a000000, 4, 4, 3));
                    } else {
                        e.emit(rr(0xca400000 | (bits - 2) << 10, 4, 4, OUT));
                    }
                } else {
                    e.emit(rr(0xca000000, 4, a, OUT));
                    e.emit(extract(4, 4, bits - 1, 1, false));
                }
                e.emit(insert(7, 4, 28, 1));
            }
            if live & F::CF != 0 {
                e.emit(rr(0x2a200000, 3, ZR, 3));
                e.emit(insert(7, 3, 29, 1));
            }
            e.emit(MSR | 7);
        }
        if zero.is_some() {
            patch(e, skip);
        }
    }
    if place.is_none() {
        write(e, i.op0_register(), OUT);
    }
}
