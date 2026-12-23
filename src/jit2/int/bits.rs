use super::*;

pub(super) fn scan(e: &mut Emit, i: &Instruction, live: u32) {
    let m = i.mnemonic();
    let bits = width(i, 0);
    let mut a = read(e, i, 1, A);
    if bits == 16 {
        e.emit(extract(A, a, 0, 16, false));
        a = A;
    }
    let d = destination(i);
    if m == M::Popcnt {
        let fmov = if bits == 64 { 0x9e670000 } else { 0x1e270000 };
        e.emit(fmov | a << 5);
        e.emit(0x0e205800); // CNT V0.8B,V0.8B
        e.emit(0x0e31b800); // ADDV B0,V0.8B
        e.emit(0x1e260000 | d);
        if live & NZCV != 0 {
            e.emit(0x7100001f | d << 5);
        }
        if live & PA != 0 {
            e.imm(PAR, 1);
        }
    } else {
        let scan = matches!(m, M::Bsf | M::Bsr);
        let zero = if scan {
            e.emit(sf(bits) | 0x7100001f | a << 5);
            let at = e.words.len();
            e.emit(0x54000000);
            Some(at)
        } else {
            None
        };
        if matches!(m, M::Bsf | M::Tzcnt) {
            if bits == 16 && !scan {
                e.emit(0x32100000 | a << 5 | a);
            }
            e.emit(sf(bits) | 0x5ac00000 | a << 5 | A); // RBIT
            a = A;
        }
        e.emit(sf(bits) | 0x5ac01000 | a << 5 | d);
        if m == M::Bsr {
            e.emit(0x52000000 | (bits.max(32).trailing_zeros() - 1) << 10 | d << 5 | d);
        } else if bits == 16 && m == M::Lzcnt {
            e.emit(0x51004000 | d << 5 | d);
        }
        if let Some(at) = zero {
            if d == OUT {
                write(e, i.op0_register(), d);
            }
            patch(e, at);
            return;
        }
        if live & (F::CF | F::ZF) != 0 {
            // The count equals the operand width exactly for an all-zero input.
            e.emit(0x7100001f | bits << 10 | d << 5);
            e.emit(cset(3, 1));
            e.emit(0x7100001f | d << 5);
            e.emit(cset(4, 0));
            e.emit(rr(0x2a000400, 3, 3, 4));
            e.emit(lsl(3, 3, 29, 32));
            e.emit(MSR | 3);
        }
    }
    if d == OUT {
        write(e, i.op0_register(), d);
    }
}

fn shuffle(e: &mut Emit, bits: u32, a: u32, b: u32, deposit: bool) {
    // Enumerate set positions, one low bit at a time. Keep all guest flags.
    let w = sf(bits);
    e.emit(MRS | 7);
    e.emit(rr(w | 0x2a000000, B, ZR, b));
    e.imm(OUT, 0);
    e.imm(3, 1);
    let end = e.words.len();
    e.emit(0xb4000000 | B);
    let top = e.words.len();
    e.emit(rr(w | 0x4b000000, 4, ZR, B));
    e.emit(rr(w | 0x0a000000, 4, 4, B));
    let (from, to) = if deposit { (3, 4) } else { (4, 3) };
    e.emit(rr(w | 0x6a000000, ZR, a, from));
    e.emit(rr(w | 0x2a000000, 5, OUT, to));
    e.emit(rr(w | 0x1a801000, OUT, 5, OUT));
    e.emit(rr(w | 0x4a000000, B, B, 4));
    e.emit(lsl(3, 3, 1, bits));
    e.emit(0xb5000000 | B | ((top.wrapping_sub(e.words.len()) as u32 & 0x7ffff) << 5));
    patch(e, end);
    e.emit(MSR | 7);
}

pub(super) fn bmi(e: &mut Emit, i: &Instruction, live: u32) {
    let m = i.mnemonic();
    let bits = width(i, 0);
    let w = sf(bits);
    let d = destination(i);
    let a = read(e, i, 1, A);
    let b = if i.op_count() == 3 && m != M::Rorx {
        read(e, i, 2, B)
    } else {
        ZR
    };
    let mut carry = false;
    match m {
        M::Pdep | M::Pext => {
            shuffle(e, bits, a, b, m == M::Pdep);
            e.mov(d, OUT);
            return;
        }
        M::Mulx => {
            let dx = gpr(R::RDX);
            if bits == 64 {
                e.emit(rr(0x9b007c00, OUT, dx, b));
                e.emit(rr(0x9bc07c00, d, dx, b));
            } else {
                e.emit(rr(0x9ba07c00, OUT, dx, b));
                e.emit(extract(d, OUT, 32, 32, false));
            }
            if d != a {
                write(e, i.op1_register(), OUT);
            }
            return;
        }
        M::Sarx | M::Shlx | M::Shrx => {
            let op = match m {
                M::Shlx => 0x1ac02000,
                M::Shrx => 0x1ac02400,
                _ => 0x1ac02800,
            };
            e.emit(rr(w | op, d, a, b));
            return;
        }
        M::Rorx => {
            let n = u32::from(i.immediate8()) & (bits - 1);
            let op = if bits == 64 { 0x93c00000 } else { 0x13800000 };
            e.emit(rr(op | n << 10, d, a, a));
            return;
        }
        M::Andn => e.emit(rr(w | 0x0a200000, d, b, a)),
        M::Blsi | M::Blsmsk | M::Blsr => {
            if live & F::CF != 0 {
                e.emit(w | 0x7100001f | a << 5);
                e.emit(cset(5, u32::from(m != M::Blsi)));
                carry = true;
            }
            if m == M::Blsi {
                e.emit(rr(w | 0x4b000000, 3, ZR, a));
            } else {
                e.emit(w | 0x51000400 | a << 5 | 3);
            }
            let op = if m == M::Blsmsk {
                0x4a000000
            } else {
                0x0a000000
            };
            e.emit(rr(w | op, d, a, 3));
        }
        M::Bzhi | M::Bextr => {
            e.emit(extract(3, b, 0, 8, false));
            let mut src = a;
            if m == M::Bextr {
                e.emit(0x7100007f | bits << 10);
                e.emit(rr(w | 0x1ac02400, A, a, 3));
                e.emit(rr(w | 0x1a803000, A, A, ZR)); // start outside width yields zero
                e.emit(extract(3, b, 8, 8, false));
                src = A;
            }
            e.imm(4, !0);
            e.emit(rr(w | 0x1ac02000, 4, 4, 3));
            e.emit(rr(w | 0x0a200000, 4, src, 4));
            e.emit(0x7100007f | bits << 10);
            e.emit(rr(w | 0x1a803000, d, 4, src));
            if m == M::Bzhi && live & F::CF != 0 {
                e.emit(cset(5, 3));
                carry = true;
            }
        }
        _ => unreachable!(),
    }
    if live & NZCV != 0 {
        e.emit(w | 0x7100001f | d << 5);
        if carry {
            e.emit(MRS | 4);
            e.emit(insert(4, 5, 29, 1));
            e.emit(MSR | 4);
        }
    }
}

pub(super) fn reverse(e: &mut Emit, i: &Instruction) {
    let d = destination(i);
    let bits = width(i, 0);
    let a = read(e, i, u32::from(i.mnemonic() == M::Movbe), A);
    let op = match bits {
        16 => 0x5ac00400,
        32 => 0x5ac00800,
        _ => 0xdac00c00,
    };
    if bits == 16 && i.mnemonic() == M::Bswap {
        e.mov(OUT, ZR);
    } else {
        e.emit(op | a << 5 | d);
    }
    if i.op0_kind() == Op::Memory {
        let v = addr(e, i);
        memory(e, v, bits, d, false);
    } else if d == OUT {
        write(e, i.op0_register(), d);
    }
}
