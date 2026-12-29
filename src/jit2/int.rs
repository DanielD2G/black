//! Integer instruction selection. Guest registers are never scratch registers.
//! In particular, every faulting store precedes the register and flag commit.
use super::{Emit, gpr};
use iced_x86::{
    ConditionCode as Cond, Instruction, Mnemonic as M, OpKind as Op, Register as R, RflagsBits as F,
};

mod alu;
pub(super) use alu::logical_result;
mod atomic;
mod bits;
mod late;
pub(super) use late::rebuild;
mod product;
mod shift;

const A: u32 = 0;
const B: u32 = 1;
const OUT: u32 = 2;
const VA: u32 = 6;
const BASE: u32 = 27;
const PAR: u32 = 29;
const ZR: u32 = 31;
const MRS: u32 = 0xd53b4200;
const MSR: u32 = 0xd51b4200;
const NZCV: u32 = F::SF | F::ZF | F::CF | F::OF;
const PA: u32 = F::PF | F::AF;

fn sf(bits: u32) -> u32 {
    u32::from(bits == 64) << 31
}

fn rr(op: u32, d: u32, a: u32, b: u32) -> u32 {
    op | b << 16 | a << 5 | d
}

fn high(r: R) -> u32 {
    if matches!(r, R::AH | R::BH | R::CH | R::DH) {
        8
    } else {
        0
    }
}

fn width(i: &Instruction, k: u32) -> u32 {
    let n = match i.op_kind(k) {
        Op::Register => i.op_register(k).size(),
        Op::Memory => i.memory_size().size(),
        _ => 0,
    };
    n as u32 * 8
}

fn mask(bits: u32) -> u64 {
    u64::MAX >> (64 - bits)
}

pub(super) fn extract(d: u32, s: u32, pos: u32, bits: u32, signed: bool) -> u32 {
    let op = if signed { 0x93400000 } else { 0xd3400000 };
    op | pos << 16 | (pos + bits - 1) << 10 | s << 5 | d
}

fn insert(d: u32, s: u32, pos: u32, bits: u32) -> u32 {
    0xb3400000 | (pos.wrapping_neg() & 63) << 16 | (bits - 1) << 10 | s << 5 | d
}

fn lsl(d: u32, s: u32, n: u32, bits: u32) -> u32 {
    let op = if bits == 64 { 0xd3400000 } else { 0x53000000 };
    op | ((bits - n) % bits) << 16 | (bits - n - 1) << 10 | s << 5 | d
}

fn cset(d: u32, cc: u32) -> u32 {
    0x1a9f07e0 | (cc ^ 1) << 12 | d
}

fn patch(e: &mut Emit, at: usize) {
    e.words[at] |= ((e.words.len() - at) as u32) << 5;
}

fn write(e: &mut Emit, r: R, s: u32) {
    let d = gpr(r);
    match r.size() {
        8 => e.mov(d, s),
        4 => e.emit(rr(0x2a000000, d, ZR, s)),
        n => e.emit(insert(d, s, high(r), n as u32 * 8)),
    }
}

// Use the assigned guest register when the instruction itself zero-extends Wd.
fn destination(i: &Instruction) -> u32 {
    if i.op0_kind() == Op::Register && i.op0_register().size() >= 4 {
        gpr(i.op0_register())
    } else {
        OUT
    }
}

fn size(bits: u32) -> u32 {
    (bits.trailing_zeros() - 3) << 30
}

fn addr(e: &mut Emit, i: &Instruction) -> u32 {
    if i.memory_base().is_gpr64()
        && i.memory_index() == R::None
        && i.memory_displacement64() == 0
        && !matches!(i.segment_prefix(), R::FS | R::GS)
    {
        return gpr(i.memory_base());
    }
    e.addr(i, VA);
    VA
}

// Use the relocated stack base while it is valid. ARM can fold either
// an unsigned scaled displacement or a naturally scaled index into LDR/STR.
// Every access retains its own fault site and its original retirement order.
fn stack_word(e: &Emit, i: &Instruction, bits: u32, opc: u32, r: u32) -> Option<u32> {
    if i.mnemonic() == M::Mov
        && let Some(address) = e.vector_address
    {
        return Some(0x39000000 | size(bits) | opc << 22 | address | r);
    }
    if !e.host_stack
        || (e.stable_stack != 0 && !e.stack_access)
        || i.memory_base() != R::RSP
        || matches!(i.segment_prefix(), R::FS | R::GS)
    {
        return None;
    }
    let offset = i.memory_displacement64() as i64;
    let scale = bits / 8;
    let index = i.memory_index();
    let base = size(bits) | opc << 22 | 7 << 5 | r;
    if index == R::None {
        if offset >= 0 && offset % i64::from(scale) == 0 && offset < 4096 * i64::from(scale) {
            return Some(base | 0x39000000 | (offset as u32 / scale) << 10);
        }
        if (-256..256).contains(&offset) {
            return Some(base | 0x38000000 | (offset as u32 & 511) << 12);
        }
    } else if index.is_gpr64() && offset == 0 {
        let scaled = i.memory_index_scale() == scale;
        if scaled || i.memory_index_scale() == 1 {
            return Some(base | 0x38206800 | u32::from(scaled) << 12 | gpr(index) << 16);
        }
    }
    None
}

// A plain [base + disp] operand can fold its displacement into LDAPUR or
// STLUR once ordering needs the address in a register anyway.
pub(super) fn displaced(e: &mut Emit, i: &Instruction, bits: u32, opc: u32, r: u32) -> bool {
    if (crate::tso::mode() != 1 || opc != 0 && e.chained)
        && let Some(address) = super::order::operand(i, bits / 8)
    {
        e.fault((0x39000000 | size(bits) | opc << 22 | r) ^ address);
        return true;
    }
    i.memory_base().is_gpr64()
        && i.memory_index() == R::None
        && !matches!(i.segment_prefix(), R::FS | R::GS)
        && super::order::displaced(
            e,
            gpr(i.memory_base()),
            i.memory_displacement64() as i64,
            size(bits) >> 30,
            opc,
            r,
        )
}

pub(super) fn memory(e: &mut Emit, v: u32, bits: u32, r: u32, load: bool) {
    e.fault(rr(
        0x38206800 | size(bits) | u32::from(load) << 22,
        r,
        BASE,
        v,
    ));
}

// Where an instruction found its memory operand, to write the result there.
#[derive(Clone, Copy)]
enum Place {
    Stack(u32),
    Displaced,
    At(u32),
}

fn load(e: &mut Emit, i: &Instruction, bits: u32, r: u32) -> Place {
    if let Some(word) = stack_word(e, i, bits, 0, 0) {
        e.fault(word | 1 << 22 | r);
        return Place::Stack(word);
    }
    if displaced(e, i, bits, 1, r) {
        return Place::Displaced;
    }
    let v = addr(e, i);
    memory(e, v, bits, r, true);
    Place::At(v)
}

fn store(e: &mut Emit, i: &Instruction, bits: u32, r: u32, place: Place) {
    let v = match place {
        Place::Stack(word) => return e.fault(word | r),
        Place::Displaced if displaced(e, i, bits, 0, r) => return,
        // Another thread has just reported this site as unaligned.
        Place::Displaced => addr(e, i),
        Place::At(v) => v,
    };
    memory(e, v, bits, r, false);
}

// The low operand bits are valid. Upper bits of a register source are unspecified.
pub(super) fn read(e: &mut Emit, i: &Instruction, k: u32, tmp: u32) -> u32 {
    match i.op_kind(k) {
        Op::Register => {
            let r = i.op_register(k);
            if high(r) == 0 {
                return gpr(r);
            }
            e.emit(extract(tmp, gpr(r), 8, 8, false));
        }
        Op::Memory => {
            if let Some(word) = stack_word(e, i, width(i, k), 1, tmp) {
                e.fault(word);
            } else if !displaced(e, i, width(i, k), 1, tmp) {
                let v = addr(e, i);
                memory(e, v, width(i, k), tmp, true);
            }
        }
        _ => {
            let value = i.immediate(k);
            if value == 0 {
                return ZR;
            }
            e.imm(tmp, value);
        }
    }
    tmp
}

fn mov(e: &mut Emit, i: &Instruction) {
    let d = destination(i);
    let bits = width(i, 0);
    if i.op0_kind() == Op::Memory {
        let s = read(e, i, 1, A);
        if let Some(word) = stack_word(e, i, bits, 0, s) {
            e.fault(word);
        } else if !displaced(e, i, bits, 0, s) {
            let v = addr(e, i);
            memory(e, v, bits, s, false);
        }
        return;
    }
    let signed = matches!(i.mnemonic(), M::Movsx | M::Movsxd);
    match i.op1_kind() {
        Op::Memory => {
            let src = width(i, 1);
            let opc = if !signed || src == bits {
                1
            } else if bits == 64 {
                2
            } else {
                3
            };
            if let Some(word) = stack_word(e, i, src, opc, d) {
                e.fault(word);
            } else if !displaced(e, i, src, opc, d) {
                let v = addr(e, i);
                e.fault(rr(0x38206800 | size(src) | opc << 22, d, BASE, v));
            }
        }
        Op::Register => {
            let r = i.op1_register();
            if i.mnemonic() == M::Mov || width(i, 1) == bits {
                let s = read(e, i, 1, A);
                write(e, i.op0_register(), s);
                return;
            }
            let mut op = extract(d, gpr(r), high(r), width(i, 1), signed);
            if bits != 64 {
                op &= !0x80400000;
            }
            e.emit(op);
        }
        _ => e.imm(d, i.immediate(1) & mask(bits)),
    }
    if d == OUT {
        write(e, i.op0_register(), d);
    }
}

// A copy consumed by an adjacent two-operand x86 operation becomes
// the independent Rn of an ARM instruction. There is no intervening exit.
pub(super) fn moved(e: &mut Emit, pair: &[super::ir::Node]) -> bool {
    let [a, b, ..] = pair else { return false };
    let i = &a.inst;
    let dest = i.op0_register();
    let op = &b.inst;
    if a.skip
        || b.skip
        || !(dest.is_gpr32() || dest.is_gpr64())
        || op.op0_kind() != Op::Register
        || op.op0_register() != dest
    {
        return false;
    }
    let bits = dest.size() as u32 * 8;
    let dst = gpr(dest);
    let m = op.mnemonic();
    let src = match i.mnemonic() {
        M::Mov
            if matches!(m, M::And | M::Or | M::Xor)
                && let Ok(a) = i.try_immediate(1)
                && let Ok(rhs) = op.try_immediate(1) =>
        {
            let value = match m {
                M::And => a & rhs,
                M::Or => a | rhs,
                _ => a ^ rhs,
            };
            e.imm(dst, value & mask(bits));
            alu::logical_result(e, bits, dst, b.live);
            return true;
        }
        M::Mov if i.op1_kind() == Op::Register && i.op1_register().is_gpr() => {
            gpr(i.op1_register())
        }
        M::Lea
            if i.memory_base().is_gpr()
                && i.memory_index() == R::None
                && (bits == 32 || i.memory_base().is_gpr64()) =>
        {
            let delta = i.memory_displacement64();
            if delta != 0 {
                // Reassociation changes carry and signed overflow. Only fold
                // nonzero displacements when those flags are dead.
                if b.live != 0 {
                    return false;
                }
                let adjustment = match m {
                    M::Inc => 1,
                    M::Dec => u64::MAX,
                    M::Add | M::Sub => {
                        let Ok(n) = op.try_immediate(1) else {
                            return false;
                        };
                        if m == M::Sub { n.wrapping_neg() } else { n }
                    }
                    _ => return false,
                };
                let sum = delta.wrapping_add(adjustment);
                let sum = if bits == 32 {
                    sum as i32 as i64
                } else {
                    sum as i64
                };
                if sum.unsigned_abs() > 4095 {
                    return false;
                }
                e.add_const(dst, gpr(i.memory_base()), sum, bits == 64);
                return true;
            }
            gpr(i.memory_base())
        }
        _ => return false,
    };
    match m {
        M::Inc | M::Dec | M::Neg | M::Not => {
            alu::compute(e, m, bits, dst, src, alu::Source::Imm(1), b.live);
        }
        M::And | M::Or | M::Xor | M::Sub | M::Add => {
            let rhs = if let Ok(n) = op.try_immediate(1) {
                alu::Source::Imm(n & mask(bits))
            } else if op.op1_kind() == Op::Register && op.op1_register().is_gpr() {
                alu::Source::Reg(if op.op1_register() == dest {
                    src
                } else {
                    gpr(op.op1_register())
                })
            } else {
                return false;
            };
            alu::compute(e, m, bits, dst, src, rhs, b.live);
        }
        M::Shr | M::Sar | M::Shl | M::Sal | M::Ror | M::Rol
            if b.live == 0 && op.op1_kind() == Op::Immediate8 =>
        {
            let amount = u32::from(op.immediate8()) & (bits - 1);
            if amount == 0 {
                return false;
            }
            shift::simple(e, m, bits, dst, src, Some(amount));
        }
        _ => return false,
    }
    true
}

fn lea(e: &mut Emit, i: &Instruction) {
    let d = destination(i);
    let b = i.memory_base();
    let x = i.memory_index();
    let disp = i.memory_displacement64() as i64;
    let wide = i.op0_register().is_gpr64() && !b.is_gpr32() && !x.is_gpr32();
    let sz = u32::from(wide) << 31;
    if (b.is_gpr() || b == R::None) && x.is_gpr() && disp == 0 {
        let shift = i.memory_index_scale().trailing_zeros();
        let base = if b == R::None { ZR } else { gpr(b) };
        e.emit(rr(sz | 0x0b000000 | shift << 10, d, base, gpr(x)));
    } else if b.is_gpr() && x == R::None && disp.unsigned_abs() < 4096 {
        let op = if disp < 0 { 0x51000000 } else { 0x11000000 };
        e.emit(sz | op | (disp.unsigned_abs() as u32) << 10 | gpr(b) << 5 | d);
    } else {
        // Emit::addr already ignores FS/GS for LEA.
        if i.op0_register().is_gpr64() {
            e.addr(i, d);
            return;
        }
        e.addr(i, VA);
        write(e, i.op0_register(), VA);
        return;
    }
    if d == OUT {
        write(e, i.op0_register(), d);
    }
}

fn stack(e: &mut Emit, i: &Instruction) -> bool {
    let sp = gpr(R::RSP);
    let n = i.stack_pointer_increment().unsigned_abs();
    if !matches!(n, 2 | 4 | 8) {
        return false;
    }
    if i.mnemonic() == M::Push {
        let s = read(e, i, 0, A);
        // RSP moves after the store: a fault finds it as it was.
        if super::order::displaced(e, sp, -i64::from(n), n.trailing_zeros(), 0, s) {
            e.emit(0xd1000000 | n << 10 | sp << 5 | sp);
        } else {
            e.emit(0xd1000000 | n << 10 | sp << 5 | VA);
            memory(e, VA, n * 8, s, false);
            e.mov(sp, VA);
        }
    } else {
        // A faulting LDR leaves its destination unchanged. A full register
        // POP has no second access, so the load can commit directly.
        let direct = i.op0_kind() == Op::Register && n >= 4;
        let dst = if direct { gpr(i.op0_register()) } else { A };
        memory(e, sp, n * 8, dst, true);
        if i.op0_kind() == Op::Memory {
            // POP computes its destination with the incremented stack pointer.
            let mut dst = *i;
            if matches!(i.memory_base(), R::RSP | R::ESP) {
                dst.set_memory_displacement64(i.memory_displacement64().wrapping_add(n.into()));
                dst.set_memory_displ_size(i.memory_base().size() as u32);
            }
            let v = addr(e, &dst);
            memory(e, v, n * 8, A, false);
        }
        if !matches!(i.op0_register(), R::RSP | R::ESP) {
            e.emit(0x91000000 | n << 10 | sp << 5 | sp);
        }
        if i.op0_kind() == Op::Register && !direct {
            write(e, i.op0_register(), A);
        }
    }
    true
}

fn select(e: &mut Emit, i: &Instruction) -> bool {
    let set = i.op_count() == 1;
    let s = if set { ZR } else { read(e, i, 1, A) };
    let parity = matches!(i.condition_code(), Cond::p | Cond::np);
    if parity {
        e.emit(MRS | 5);
    }
    let Some(cc) = e.cond(i.condition_code()) else {
        return false;
    };
    if set {
        e.emit(cset(OUT, cc));
    } else {
        let d = destination(i);
        e.emit(rr(
            sf(width(i, 0)) | 0x1a800000 | cc << 12,
            d,
            s,
            gpr(i.op0_register()),
        ));
    }
    if parity {
        e.emit(MSR | 5);
    }
    if i.op0_kind() == Op::Memory {
        if !displaced(e, i, 8, 0, OUT) {
            let v = addr(e, i);
            memory(e, v, 8, OUT, false);
        }
    } else if destination(i) == OUT {
        write(e, i.op0_register(), OUT);
    }
    true
}

pub(crate) fn emit(e: &mut Emit, i: &Instruction, live: u32) -> bool {
    if (0..i.op_count()).any(|k| i.op_kind(k) == Op::Register && !i.op_register(k).is_gpr()) {
        return false;
    }
    let m = i.mnemonic();
    if (i.has_lock_prefix()
        || matches!(m, M::Cmpxchg8b | M::Cmpxchg16b)
        || m == M::Xchg && i.op0_kind() == Op::Memory)
        && !std::arch::is_aarch64_feature_detected!("lse")
    {
        return false;
    }
    match m {
        M::Mul | M::Imul => product::multiply(e, i, live),
        M::Div | M::Idiv => product::divide(e, i),
        M::Shl
        | M::Sal
        | M::Shr
        | M::Sar
        | M::Shld
        | M::Shrd
        | M::Rol
        | M::Ror
        | M::Rcl
        | M::Rcr => shift::shift(e, i, live),
        M::Add
        | M::Adc
        | M::Sub
        | M::Sbb
        | M::And
        | M::Or
        | M::Xor
        | M::Inc
        | M::Dec
        | M::Neg
        | M::Not
        | M::Cmp
        | M::Test => return alu::alu(e, i, live),
        M::Adcx | M::Adox => alu::adx(e, i),
        M::Stc | M::Clc | M::Cmc => alu::carry(e, m),
        M::Xchg | M::Xadd | M::Cmpxchg => return atomic::exchange(e, i, live),
        M::Cmpxchg8b | M::Cmpxchg16b => atomic::pair(e, i),
        M::Bt | M::Bts | M::Btr | M::Btc => return atomic::bit(e, i, live),
        M::Mov | M::Movnti | M::Movzx | M::Movsx | M::Movsxd => mov(e, i),
        M::Lea => lea(e, i),
        M::Push | M::Pop => return stack(e, i),
        M::Cbw => {
            e.emit(extract(A, gpr(R::RAX), 0, 8, true));
            write(e, R::AX, A);
        }
        M::Cwde => e.emit(0x13003c00 | gpr(R::AX) << 5 | gpr(R::EAX)),
        M::Cdqe => e.emit(extract(gpr(R::RAX), gpr(R::EAX), 0, 32, true)),
        M::Cwd | M::Cdq | M::Cqo => {
            let (bits, r) = match i.mnemonic() {
                M::Cwd => (16, R::DX),
                M::Cdq => (32, R::EDX),
                _ => (64, R::RDX),
            };
            e.emit(extract(A, gpr(R::RAX), bits - 1, 1, true));
            write(e, r, A);
        }
        M::Bswap | M::Movbe => bits::reverse(e, i),
        M::Bsf | M::Bsr | M::Lzcnt | M::Tzcnt | M::Popcnt => bits::scan(e, i, live),
        M::Andn
        | M::Bextr
        | M::Blsi
        | M::Blsmsk
        | M::Blsr
        | M::Bzhi
        | M::Mulx
        | M::Pdep
        | M::Pext
        | M::Sarx
        | M::Shlx
        | M::Shrx
        | M::Rorx => bits::bmi(e, i, live),
        M::Crc32 if std::arch::is_aarch64_feature_detected!("crc") => {
            let b = read(e, i, 1, B);
            let d = destination(i);
            let n = width(i, 1);
            e.emit(rr(
                0x1ac05000 | sf(n) | (n.trailing_zeros() - 3) << 10,
                d,
                d,
                b,
            ));
        }
        M::Seto
        | M::Setno
        | M::Setb
        | M::Setae
        | M::Sete
        | M::Setne
        | M::Setbe
        | M::Seta
        | M::Sets
        | M::Setns
        | M::Setp
        | M::Setnp
        | M::Setl
        | M::Setge
        | M::Setle
        | M::Setg
        | M::Cmovo
        | M::Cmovno
        | M::Cmovb
        | M::Cmovae
        | M::Cmove
        | M::Cmovne
        | M::Cmovbe
        | M::Cmova
        | M::Cmovs
        | M::Cmovns
        | M::Cmovp
        | M::Cmovnp
        | M::Cmovl
        | M::Cmovge
        | M::Cmovle
        | M::Cmovg => return select(e, i),
        _ => return false,
    }
    true
}

// A preceding mask can prove the shifted value fits below the sign bit.
// Then the last shifted-out bit, input sign and result sign are all zero.
// CMP #0 gives exactly C=1 (inverted CF), V=0 and the required N/Z.
pub(super) fn bounded_shift(
    e: &mut Emit,
    before: &Instruction,
    i: &Instruction,
    live: u32,
) -> bool {
    let dst = i.op0_register();
    if !matches!(i.mnemonic(), M::Shl | M::Sal)
        || i.op1_kind() != Op::Immediate8
        || !(dst.is_gpr32() || dst.is_gpr64())
        || dst != before.op0_register()
        || before.op0_kind() != Op::Register
        || live == 0
    {
        return false;
    }
    let bits = dst.size() as u32 * 8;
    let n = u32::from(i.immediate8()) & (bits - 1);
    if n == 0 {
        return false;
    }
    let max = match before.mnemonic() {
        M::And => {
            let Ok(v) = before.try_immediate(1) else {
                return false;
            };
            v & mask(bits)
        }
        M::Movzx => mask(width(before, 1)),
        _ => return false,
    };
    if max >> (bits - 1 - n) != 0 {
        return false;
    }
    let d = gpr(dst);
    e.emit(lsl(d, d, n, bits));
    alu::logical_result(e, bits, d, live);
    true
}

#[cfg(test)]
mod tests;
