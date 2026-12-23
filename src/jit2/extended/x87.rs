//! Native double-precision path. The physical stack remains in its 80-bit
//! representation at every instruction boundary (including MMX aliases).
//! Reject unsupported control modes, exceptional values and lost precision
//! before any architectural write. Tier one can resume at the exact opcode.
use super::*;
use crate::arm::x87::State;

const BASE: usize = offset_of!(Cpu, x87);
const STATUS: u32 = ((BASE + offset_of!(State, status)) / 2) as u32;
const USED: u32 = (BASE + offset_of!(State, used)) as u32;
const STACK: u32 = (BASE + offset_of!(State, stack)) as u32;
const OPCODE: u32 = ((BASE + offset_of!(State, opcode)) / 2) as u32;
const IP: u32 = ((BASE + offset_of!(State, ip)) / 8) as u32;
const OPERAND: u32 = ((BASE + offset_of!(State, operand)) / 8) as u32;

pub(super) fn status(e: &mut Emit) {
    e.emit(0x79400381 | STATUS << 10);
    guard(e, 0x36380001); // tbz w1,#7: no pending unmasked exception
}

pub(super) fn mmx(e: &mut Emit, i: &Instruction) {
    let d = i.op0_register();
    let s = i.op1_register();
    status(e);
    if matches!(i.mnemonic(), M::Emms | M::Femms) {
        e.emit(0x3900039f | USED << 10);
        return;
    }
    let width = if i.mnemonic() == M::Movd { 4 } else { 8 };
    let slot = |r: R| (STACK + 10 * r.number() as u32) << 10;
    if s.is_mm() {
        e.emit(0x91000382 | slot(s));
        e.emit(0xf9400043);
    } else if s.is_gpr() {
        if width == 4 {
            e.emit(0x2a0003e3 | gpr(s) << 16);
        } else {
            e.mov(3, gpr(s));
        }
    } else {
        e.addr(i, 0);
        mem(e, width, 3, 0, false);
    }
    if d.is_mm() {
        e.emit(0x91000382 | slot(d));
        e.emit(0xf9000043);
        e.imm(3, 65535);
        e.emit(0x79001043);
    } else if d.is_gpr() {
        write(e, d, 3);
    } else {
        e.addr(i, 0);
        mem(e, width, 3, 0, true);
    }
    e.emit(0x33150be1); // bfi w1,wzr,#11,#3
    e.emit(0x79000381 | STATUS << 10);
    e.imm(2, 255);
    e.emit(0x39000382 | USED << 10);
}

fn ubfx(d: u32, s: u32, start: u32, width: u32) -> u32 {
    0xd3400000 | start << 16 | (start + width - 1) << 10 | s << 5 | d
}
fn bfi(d: u32, s: u32, start: u32, width: u32) -> u32 {
    0xb3400000 | ((64 - start) & 63) << 16 | (width - 1) << 10 | s << 5 | d
}
fn patch(e: &mut Emit, at: usize) {
    let span = (e.words.len() - at) as u32;
    if e.words[at] == 0x14000000 {
        e.words[at] |= span;
    } else {
        e.words[at] |= span << 5;
    }
}

// x0 guest VA, w1 status, w2 tags, w3 selected bit, x4 slot address,
// x5 significand, w6 exponent/sign, x7/x16/x17 temporaries.
fn slot(e: &mut Emit, relative: u32, occupied: Option<bool>) {
    e.emit(ubfx(16, 1, 11, 3));
    if relative != 0 {
        e.add_const(16, 16, i64::from(relative), false);
        e.emit(ubfx(16, 16, 0, 3));
    }
    if let Some(used) = occupied {
        e.imm(3, 1);
        e.emit(rr(0x1ac02000, 3, 3, 16));
        e.emit(rr(0x0a000000, 17, 2, 3));
        guard(e, if used { 0x35000011 } else { 0x34000011 });
    }
    e.emit(0x8b100a04); // add x4,x16,x16,lsl #2
    e.emit(0x8b040784); // add x4,x28,x4,lsl #1
    e.emit(0x91000084 | STACK << 10);
}

fn read(e: &mut Emit) {
    e.emit(0xf9400085);
    e.emit(0x79401086);
}
fn store(e: &mut Emit) {
    e.emit(0xf9000085);
    e.emit(0x79001086);
}

fn pop(e: &mut Emit) {
    e.emit(ubfx(16, 1, 11, 3));
    e.imm(3, 1);
    e.emit(rr(0x1ac02000, 3, 3, 16));
    e.emit(rr(0x0a200000, 2, 2, 3));
    e.add_const(16, 16, 1, false);
    e.emit(bfi(1, 16, 11, 3));
}

// Convert a binary64 in x5 to an exact finite extended value. Subnormals,
// infinities and NaNs need the software path for exponent/exception rules.
fn unpack(e: &mut Emit) {
    e.emit(ubfx(6, 5, 52, 11));
    e.emit(ubfx(7, 5, 63, 1));
    let zero = e.words.len();
    e.emit(0x34000006);
    e.add_const(16, 6, -2047, false);
    guard(e, 0x35000010);
    e.imm(16, 15360);
    e.emit(rr(0x0b000000, 6, 6, 16));
    e.emit(0xd375cca5); // lsl x5,x5,#11
    e.emit(0xb24100a5); // orr x5,x5,#1<<63
    let join = e.words.len();
    e.emit(0x14000000);
    patch(e, zero);
    e.emit(ubfx(5, 5, 0, 52));
    guard(e, 0xb4000005);
    patch(e, join);
    e.emit(bfi(6, 7, 15, 1));
}

// Reverse only if the 80-bit value is exactly representable as a normal
// double or signed zero. This includes checking the explicit integer bit.
fn pack(e: &mut Emit, v: u32) {
    e.emit(ubfx(7, 6, 0, 15));
    let zero = e.words.len();
    e.emit(0x34000007);
    guard(e, 0xb7f80005); // tbnz x5,#63
    e.emit(ubfx(16, 5, 0, 11));
    guard(e, 0xb4000010);
    e.imm(16, 15360);
    e.emit(rr(0x4b000000, 7, 7, 16));
    e.add_const(16, 7, -1, false);
    e.emit(ubfx(16, 16, 11, 21));
    guard(e, 0x34000010);
    e.add_const(16, 7, -2047, false);
    guard(e, 0x35000010);
    e.emit(ubfx(5, 5, 11, 52));
    e.emit(bfi(5, 7, 52, 11));
    let join = e.words.len();
    e.emit(0x14000000);
    patch(e, zero);
    guard(e, 0xb4000005);
    patch(e, join);
    e.emit(ubfx(7, 6, 15, 1));
    e.emit(bfi(5, 7, 63, 1));
    e.emit(0x9e6700a0 | v); // fmov dV,x5
}

fn integer(e: &mut Emit, size: usize) {
    if size != 8 {
        e.emit(0x934000a5 | ((size * 8 - 1) as u32) << 10);
    }
    e.emit(0x937ffca6); // asr x6,x5,#63
    e.emit(rr(0xca000000, 5, 5, 6));
    e.emit(rr(0xcb000000, 5, 5, 6));
    e.emit(ubfx(6, 6, 0, 1));
    let zero = e.words.len();
    e.emit(0xb4000005);
    e.emit(0xdac010a7); // clz x7,x5
    e.emit(rr(0x9ac02000, 5, 5, 7));
    e.imm(16, 16383 + 63);
    e.emit(rr(0x4b000000, 7, 16, 7));
    e.emit(bfi(7, 6, 15, 1));
    e.mov(6, 7);
    patch(e, zero);
}

// Isolate FP exceptions from the surrounding SSE code. Retry any operation
// that would need x87 status or exponent semantics beyond the exact result.
fn start_fp(e: &mut Emit) {
    e.emit(0xd53b4431); // mrs x17,fpsr
    e.emit(0xd51b443f); // msr fpsr,xzr
}
fn exact(e: &mut Emit) {
    e.emit(0xd53b4430);
    e.emit(0xd51b4431);
    guard(e, 0xb4000010);
}

// Precision is sticky in the x87 status word, while C1 describes only
// the current operation. Handle ordinary inexact results in hardware. A
// signaled overflow, denormal or invalid result still retries in tier one.
fn rounding(e: &mut Emit, op: M) {
    e.emit(0xd53b4430); // mrs x16,fpsr
    e.emit(0xd51b4431); // msr fpsr,x17
    let precise = e.words.len();
    e.emit(0xb4000010);
    e.add_const(16, 16, -16, true); // IXC alone
    guard(e, 0xb4000010);
    e.imm(6, 32);
    e.emit(rr(0x2a000000, 1, 1, 6));
    match op {
        M::Fmul | M::Fmulp | M::Fadd | M::Faddp => {
            // Compute rounded minus exact. FMSUB supplies the product
            // residual with one rounding. TwoSum recovers both add tails.
            start_fp(e);
            if matches!(op, M::Fmul | M::Fmulp) {
                e.emit(0x1f418803); // fmsub d3,d0,d1,d2
            } else {
                e.emit(rr(0x1e603800, 3, 2, 0));
                e.emit(rr(0x1e603800, 4, 2, 3));
                e.emit(rr(0x1e603800, 4, 4, 0));
                e.emit(rr(0x1e603800, 3, 3, 1));
                e.emit(rr(0x1e602800, 3, 3, 4));
            }
            exact(e);
            e.emit(0x9e660046);
            e.emit(0x9e660067);
            e.emit(rr(0xca200000, 6, 6, 7)); // EON, equal signs increased magnitude
            e.emit(ubfx(6, 6, 63, 1));
        }
        _ => {
            if matches!(op, M::Fist | M::Fistp | M::Fisttp) {
                e.emit(0x9e6200a1); // scvtf d1,x5
            } else {
                e.emit(0x1e22c021); // fcvt d1,s1
            }
            e.emit(0x7ee0ec22); // facgt d2,d1,d0
            e.emit(0x9e660046);
        }
    }
    e.emit(bfi(1, 6, 9, 1));
    patch(e, precise);
}

fn real(e: &mut Emit, size: usize, v: u32) {
    mem(e, size, 5, 0, false);
    let (bits, exp) = if size == 4 { (23, 8) } else { (52, 11) };
    e.emit(ubfx(6, 5, bits, exp));
    e.add_const(16, 6, -((1 << exp) - 1), false);
    guard(e, 0x35000010);
    let normal = e.words.len();
    e.emit(0x35000006);
    e.emit(ubfx(16, 5, 0, bits));
    guard(e, 0xb4000010);
    patch(e, normal);
    e.emit(0x9e6700a0 | v);
    if size == 4 {
        e.emit(0x1e22c000 | v << 5 | v);
    }
}

fn numeric(e: &mut Emit, i: &Instruction) {
    let m = i.mnemonic();
    let memory = i.op0_kind() == Op::Memory;
    let size = i.memory_size().size();
    let index = |r: R| {
        if (R::ST0..=R::ST7).contains(&r) {
            r.number() as u32
        } else {
            0
        }
    };
    let dst = index(i.op0_register());
    let other = dst | index(i.op1_register());
    status(e);
    e.emit(0x39400382 | USED << 10);
    e.emit(bfi(1, 31, 9, 1)); // clear C1
    if memory {
        e.addr(i, 0);
    }
    match m {
        M::Fld | M::Fild | M::Fld1 | M::Fldz => {
            match m {
                M::Fld1 => {
                    e.imm(5, 1 << 63);
                    e.imm(6, 16383);
                }
                M::Fldz => {
                    e.imm(5, 0);
                    e.imm(6, 0);
                }
                M::Fild => {
                    mem(e, size, 5, 0, false);
                    integer(e, size);
                }
                _ if memory && size == 10 => {
                    mem(e, 8, 5, 0, false);
                    e.add_const(7, 0, 8, true);
                    mem(e, 2, 6, 7, false);
                }
                _ if memory => {
                    if size == 4 {
                        real(e, size, 0);
                        e.emit(0x9e660005);
                    } else {
                        mem(e, size, 5, 0, false);
                    }
                    unpack(e);
                }
                _ => {
                    slot(e, other, Some(true));
                    read(e);
                }
            }
            slot(e, 7, Some(false));
            e.emit(bfi(1, 16, 11, 3));
            e.emit(rr(0x2a000000, 2, 2, 3));
            store(e);
        }
        M::Fst | M::Fstp | M::Fist | M::Fistp | M::Fisttp => {
            slot(e, 0, Some(true));
            read(e);
            if !memory {
                slot(e, dst, None);
                store(e);
                e.imm(3, 1);
                e.emit(rr(0x1ac02000, 3, 3, 16));
                e.emit(rr(0x2a000000, 2, 2, 3));
            } else if size == 10 {
                e.add_const(7, 0, 9, true);
                same_page(e, 0, 7);
                mem(e, 8, 5, 0, true);
                e.add_const(7, 0, 8, true);
                mem(e, 2, 6, 7, true);
            } else {
                pack(e, 0);
                if matches!(m, M::Fist | M::Fistp | M::Fisttp) {
                    start_fp(e);
                    e.emit(if m == M::Fisttp {
                        0x9e780005
                    } else {
                        0x9e600005
                    });
                    rounding(e, m);
                    if size != 8 {
                        e.emit(0x934000a6 | ((size * 8 - 1) as u32) << 10);
                        e.emit(rr(0xca000000, 6, 6, 5));
                        guard(e, 0xb4000006);
                    }
                } else if size == 4 {
                    start_fp(e);
                    e.emit(0x1e624001);
                    e.emit(0x1e260025);
                    rounding(e, m);
                }
                mem(e, size, 5, 0, true);
            }
            if !matches!(m, M::Fst | M::Fist) {
                pop(e);
            }
        }
        _ => {
            slot(e, 0, Some(true));
            read(e);
            pack(e, 0);
            if memory {
                real(e, size, 1);
            } else {
                slot(e, other, Some(true));
                read(e);
                pack(e, 1);
            }
            let op = match m {
                M::Fadd | M::Faddp => 0x1e602800,
                M::Fmul | M::Fmulp => 0x1e600800,
                M::Fsub | M::Fsubp | M::Fsubr | M::Fsubrp => 0x1e603800,
                _ => 0x1e601800,
            };
            let reverse = matches!(m, M::Fsubr | M::Fsubrp | M::Fdivr | M::Fdivrp);
            let x = u32::from((dst != 0) ^ reverse);
            start_fp(e);
            e.emit(rr(op, 2, x, x ^ 1));
            if matches!(m, M::Fmul | M::Fmulp | M::Fadd | M::Faddp) {
                rounding(e, m);
            } else {
                exact(e);
            }
            e.emit(0x9e660045);
            unpack(e);
            slot(e, dst, None);
            store(e);
            if matches!(
                m,
                M::Faddp | M::Fmulp | M::Fsubp | M::Fsubrp | M::Fdivp | M::Fdivrp
            ) {
                pop(e);
            }
        }
    }
    e.emit(0x79000381 | STATUS << 10);
    e.emit(0x39000382 | USED << 10);
    e.imm(5, e.x87_opcode.into());
    e.emit(0x79000385 | OPCODE << 10);
    e.imm(5, i.ip());
    e.emit(0xf9000385 | IP << 10);
    if memory {
        e.emit(0xf9000380 | OPERAND << 10);
    }
}

pub(super) fn emit(e: &mut Emit, i: &Instruction) -> bool {
    if i.op0_kind() == Op::Memory && !matches!(i.memory_size().size(), 2 | 4 | 8 | 10) {
        return false;
    }
    if i.memory_size().size() == 10 || matches!(i.mnemonic(), M::Fild | M::Fld1 | M::Fldz) {
        numeric(e, i);
        return true;
    }
    // The fast path uses 53-bit precision and default rounding. Keep guest
    // flags intact on every guard, including a pending exception.
    e.emit(0xf9400385 | ((offset_of!(Cpu, x87_control) / 8) as u32) << 10);
    e.add_const(5, 5, -0x27f, true);
    guard(e, 0xb4000005);
    e.emit(0xd53b4405);
    e.emit(ubfx(5, 5, 22, 3));
    guard(e, 0xb4000005);
    numeric(e, i);
    true
}

pub(super) fn stack_op(e: &mut Emit, i: &Instruction) {
    status(e);
    match i.mnemonic() {
        M::Fincstp | M::Fdecstp => {
            e.emit(ubfx(16, 1, 11, 3));
            e.add_const(
                16,
                16,
                if i.mnemonic() == M::Fincstp { 1 } else { -1 },
                false,
            );
            e.emit(bfi(1, 16, 11, 3));
            e.emit(bfi(1, 31, 9, 1));
            e.emit(0x79000381 | STATUS << 10);
        }
        M::Ffree => {
            e.emit(0x39400382 | USED << 10);
            e.emit(ubfx(16, 1, 11, 3));
            e.add_const(16, 16, i.op0_register().number() as i64, false);
            e.emit(ubfx(16, 16, 0, 3));
            e.imm(3, 1);
            e.emit(rr(0x1ac02000, 3, 3, 16));
            e.emit(rr(0x0a200000, 2, 2, 3));
            e.emit(0x39000382 | USED << 10);
        }
        _ => {}
    }
    e.imm(5, e.x87_opcode.into());
    e.emit(0x79000385 | OPCODE << 10);
    e.imm(5, i.ip());
    e.emit(0xf9000385 | IP << 10);
}

// Keep the exact extended-precision remainder and comparison semantics of
// the x87 unit, including partial reductions and C0..C3. The guest memory
// accesses stay in the region's fault map on either side of the helper.
pub(super) fn precise(e: &mut Emit, i: &Instruction) -> bool {
    let m = i.mnemonic();
    let cw = (offset_of!(Cpu, x87_control) / 2) as u32;
    let save = matches!(m, M::Fxsave | M::Fxsave64);
    let memory = i.op0_kind() == Op::Memory;
    match m {
        M::Fnstcw | M::Fnstsw => {
            e.emit(0x79400381 | if m == M::Fnstcw { cw } else { STATUS } << 10);
            if memory {
                e.addr(i, 0);
                mem(e, 2, 1, 0, true);
            } else {
                write(e, i.op0_register(), 1);
            }
            return true;
        }
        M::Fnclex => {
            e.emit(0x79400381 | STATUS << 10);
            e.imm(2, 0x80ff);
            e.emit(0x0a220021);
            e.emit(0x79000381 | STATUS << 10);
            return true;
        }
        M::Wait => {
            status(e);
            return true;
        }
        M::Fnstenv => {
            e.addr(i, 0);
            e.add_const(1, 0, i.memory_size().size() as i64 - 1, true);
            same_page(e, 0, 1);
        }
        M::Fxsave | M::Fxsave64 => {
            e.addr(i, 0);
            e.emit(0x92400c01);
            guard(e, 0xb4000001);
            e.add_const(1, 0, 511, true);
            same_page(e, 0, 1);
        }
        _ => {
            status(e);
            if m != M::Fldcw {
                // A pending unmasked exception needs the precise VM trap path.
                e.emit(0x79400381 | cw << 10);
                e.emit(ubfx(1, 1, 0, 6));
                e.add_const(1, 1, -63, true);
                guard(e, 0xb4000001);
            }
            if memory {
                e.addr(i, 0);
                mem(e, i.memory_size().size(), 1, 0, false);
            }
            if m != M::Fldcw {
                e.imm(5, e.x87_opcode.into());
                e.emit(0x79000385 | OPCODE << 10);
                e.imm(5, i.ip());
                e.emit(0xf9000385 | IP << 10);
                if memory {
                    e.emit(0xf9000380 | OPERAND << 10);
                }
            }
        }
    }
    let code = match m {
        M::Fprem => 2,
        M::Fxsave => 5,
        M::Fxsave64 => 6,
        M::Fldcw => 9,
        M::Fnstenv => 20 + u32::from(i.memory_size().size() == 28),
        _ => {
            let size = if memory {
                i.memory_size().size() as u32
            } else {
                0
            };
            let index = [i.op0_register(), i.op1_register()]
                .into_iter()
                .filter(|r| r.is_st())
                .map(|r| r.number() as u32)
                .max()
                .unwrap_or(0);
            m as u32 | size << 9 | index << 13
        }
    };
    cold::snapshot(e, false);
    e.mov(0, 28);
    e.imm(2, code.into());
    e.emit(0x910383e3); // add x3,sp,#224
    e.emit(0xf9006ffe);
    e.emit(0xf9406bf0);
    e.emit(0xd63f0200);
    e.emit(0xf9406ffe);
    e.emit(0xf9006fff);
    cold::snapshot(e, true);
    if m == M::Fnstenv {
        e.addr(i, 0);
        e.emit(0x8b000360); // add x0,x27,x0
        // Two overlapping transfers cover exactly 14 or 28 bytes.
        let (load, store, tail) = if code == 21 {
            (0x3cc003e0, 0x3c800000, 12)
        } else {
            (0xf84003e1, 0xf8000001, 6)
        };
        for offset in [0, tail] {
            e.emit(load | (224 + offset) << 12);
            e.fault(store | offset << 12);
        }
        e.emit(0x79400381 | cw << 10);
        e.imm(2, 0x3f);
        e.emit(0x2a020021);
        e.emit(0x79000381 | cw << 10);
        e.emit(0x79400381 | STATUS << 10);
        e.imm(2, 0x8080);
        e.emit(0x0a220021);
        e.emit(0x79000381 | STATUS << 10);
    }
    if save {
        e.addr(i, 0);
        e.emit(0x8b000360);
        for n in 0..26 {
            e.emit(0x3dc003e0 | (14 + n) << 10);
            e.fault(0x3d800000 | n << 10);
        }
    }
    true
}
