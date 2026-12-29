use super::*;

fn halves(e: &mut Emit, bits: u32, low: u32, high: u32) {
    match bits {
        8 => {
            write(e, R::AL, low);
            write(e, R::AH, high);
        }
        16 => {
            write(e, R::AX, low);
            write(e, R::DX, high);
        }
        32 => {
            write(e, R::EAX, low);
            write(e, R::EDX, high);
        }
        _ => {
            write(e, R::RAX, low);
            write(e, R::RDX, high);
        }
    }
}

pub(super) fn multiply(e: &mut Emit, i: &Instruction, live: u32) {
    let bits = width(i, 0);
    let signed = i.mnemonic() == M::Imul;
    let implicit = i.op_count() == 1;
    let (a, b) = match i.op_count() {
        1 => (gpr(R::RAX), read(e, i, 0, B)),
        2 => (gpr(i.op0_register()), read(e, i, 1, B)),
        _ => (read(e, i, 1, A), read(e, i, 2, B)),
    };
    let flags = live & (F::OF | F::CF) != 0;
    if !implicit && !flags {
        let d = destination(i);
        e.emit(rr(sf(bits) | 0x1b007c00, d, a, b));
        if d == OUT {
            write(e, i.op0_register(), d);
        }
        return;
    }
    match bits {
        64 => {
            e.emit(rr(0x9b007c00, OUT, a, b));
            e.emit(rr(if signed { 0x9b407c00 } else { 0x9bc07c00 }, 3, a, b));
        }
        32 => e.emit(rr(if signed { 0x9b207c00 } else { 0x9ba07c00 }, OUT, a, b)),
        _ => {
            e.emit(extract(A, a, 0, bits, signed));
            e.emit(extract(B, b, 0, bits, signed));
            e.emit(rr(0x9b007c00, OUT, A, B));
        }
    }
    let signed_word = signed && bits == 32 && !implicit;
    if bits < 64 && !signed_word {
        e.emit(extract(3, OUT, bits, bits, signed));
    }
    if flags {
        if signed_word {
            e.emit(0xeb22c05f); // cmp x2,w2,sxtw
        } else {
            let expected = if signed {
                e.emit(extract(4, OUT, bits - 1, 1, true));
                4
            } else {
                ZR
            };
            e.emit(rr(0xeb000000, ZR, 3, expected));
        }
        // Inverted carry and overflow form the two-bit value 1 + EQ.
        e.emit(cset(4, 0));
        e.add_const(4, 4, 1, false);
        e.emit(lsl(4, 4, 28, 32));
        e.emit(MSR | 4);
    }
    if implicit {
        halves(e, bits, OUT, 3);
    } else {
        write(e, i.op0_register(), OUT);
    }
}

fn apply_sign(e: &mut Emit, d: u32, sign: u32) {
    e.emit(rr(0xca000000, d, d, sign));
    e.emit(rr(0xcb000000, d, d, sign));
}

// On entry A:OUT are the low and high halves. On return A is the quotient
// and OUT the remainder. A nonzero high magnitude requires long division.
fn wide(e: &mut Emit, signed: bool) {
    e.emit(MRS | 7);
    if signed {
        e.emit(extract(4, OUT, 63, 1, true));
        e.emit(extract(5, B, 63, 1, true));
        apply_sign(e, B, 5);
        e.emit(rr(0xca000000, A, A, 4));
        e.emit(rr(0xca000000, OUT, OUT, 4));
        e.emit(rr(0xeb000000, A, A, 4));
        e.emit(rr(0xda000000, OUT, OUT, 4));
        e.emit(rr(0xca000000, 5, 5, 4)); // quotient sign
    }
    // high >= divisor also covers division by zero.
    e.emit(rr(0xeb000000, ZR, OUT, B));
    e.emit(0x54000063); // B.LO +12
    e.emit(MSR | 7);
    e.bail_if(14);
    let fast = e.words.len();
    e.emit(0xb4000000 | OUT);
    e.imm(3, 64);
    let top = e.words.len();
    e.emit(rr(0xab000000, A, A, A));
    e.emit(rr(0xba000000, OUT, OUT, OUT));
    e.emit(0x54000062); // carry out means a 65-bit remainder
    e.emit(rr(0xeb000000, ZR, OUT, B));
    e.emit(0x54000063);
    e.emit(rr(0xcb000000, OUT, OUT, B));
    e.emit(0x91000400); // quotient bit
    e.emit(0x51000463);
    e.emit(0x35000003 | ((top.wrapping_sub(e.words.len()) as u32 & 0x7ffff) << 5));
    e.emit(0x14000004);
    patch(e, fast);
    e.emit(rr(0x9ac00800, 3, A, B));
    e.emit(rr(0x9b008000 | A << 10, OUT, 3, B));
    e.mov(A, 3);
    if signed {
        // A positive quotient fits through INT64_MAX, a negative one through
        // magnitude 2^63. The sign mask is either zero or -1.
        e.imm(3, i64::MAX as u64);
        e.emit(rr(0xcb000000, 3, 3, 5));
        e.emit(rr(0xeb000000, ZR, A, 3));
        e.emit(0x54000069); // B.LS +12
        e.emit(MSR | 7);
        e.bail_if(14);
        apply_sign(e, A, 5);
        apply_sign(e, OUT, 4);
    }
    e.emit(MSR | 7);
}

pub(super) fn divide(e: &mut Emit, i: &Instruction) {
    let bits = width(i, 0);
    let signed = i.mnemonic() == M::Idiv;
    let divisor = read(e, i, 0, B);
    if bits == 64 {
        e.mov(B, divisor);
        e.mov(A, gpr(R::RAX));
        e.mov(OUT, gpr(R::RDX));
        wide(e, signed);
        halves(e, bits, A, OUT);
        return;
    }
    e.emit(extract(B, divisor, 0, bits, signed));
    e.emit(0xb5000041); // CBNZ x1,+8
    e.bail_if(14);
    if bits == 8 {
        e.emit(extract(A, gpr(R::RAX), 0, 16, signed));
    } else {
        e.emit(extract(A, gpr(R::RDX), 0, bits, signed));
        e.emit(lsl(A, A, bits, 64));
        e.emit(insert(A, gpr(R::RAX), 0, bits));
    }
    e.emit(rr(if signed { 0x9ac00c00 } else { 0x9ac00800 }, OUT, A, B));
    e.emit(extract(3, OUT, 0, bits, signed));
    e.emit(rr(0xca000000, 3, 3, OUT));
    e.emit(0xb4000043); // CBZ x3,+8
    e.bail_if(14);
    e.emit(rr(0x9b008000 | A << 10, 3, OUT, B));
    halves(e, bits, OUT, 3);
}
