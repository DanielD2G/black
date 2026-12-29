//! MMX and the x87 instructions that work on the whole unit. The region has
//! written its stack back to `State` before any of these, see `fpu`.
use super::*;
use crate::arm::x87::State;

const BASE: usize = offset_of!(Cpu, x87);
const STATUS: u32 = ((BASE + offset_of!(State, status)) / 2) as u32;
const USED: u32 = (BASE + offset_of!(State, used)) as u32;
const STACK: u32 = (BASE + offset_of!(State, stack)) as u32;
const OPCODE: u32 = ((BASE + offset_of!(State, opcode)) / 2) as u32;
const IP: u32 = ((BASE + offset_of!(State, ip)) / 8) as u32;

/// Works on `State` itself, with all of it there.
pub(super) fn whole(i: &Instruction) -> bool {
    (0..i.op_count()).any(|n| i.op_kind(n) == Op::Register && i.op_register(n).is_mm())
        || matches!(
            i.mnemonic(),
            M::Emms
                | M::Femms
                | M::Fnclex
                | M::Fxsave
                | M::Fxsave64
                | M::Fnstenv
                | M::Fsincos
                | M::Fptan
                | M::Fxtract
        )
}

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

// The unit itself runs these. The guest memory accesses stay in the region's
// fault map on either side of the helper.
pub(super) fn precise(e: &mut Emit, i: &Instruction) -> bool {
    let m = i.mnemonic();
    let cw = (offset_of!(Cpu, x87_control) / 2) as u32;
    let save = matches!(m, M::Fxsave | M::Fxsave64);
    match m {
        M::Fnstcw => {
            e.emit(0x79400381 | cw << 10);
            e.addr(i, 0);
            mem(e, 2, 1, 0, true);
            return true;
        }
        M::Fnclex => {
            e.emit(0x79400381 | STATUS << 10);
            e.imm(2, 0x80ff);
            e.emit(0x0a220021);
            e.emit(0x79000381 | STATUS << 10);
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
            // A pending unmasked exception needs the precise VM trap path.
            e.emit(0x79400381 | cw << 10);
            e.emit(0xd3401421); // ubfx x1,x1,#0,#6
            e.add_const(1, 1, -63, true);
            guard(e, 0xb4000001);
            e.imm(5, e.x87_opcode.into());
            e.emit(0x79000385 | OPCODE << 10);
            e.imm(5, i.ip());
            e.emit(0xf9000385 | IP << 10);
        }
    }
    let code = match m {
        M::Fxsave => 5,
        M::Fxsave64 => 6,
        M::Fnstenv => 20 + u32::from(i.memory_size().size() == 28),
        _ => m as u32,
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
