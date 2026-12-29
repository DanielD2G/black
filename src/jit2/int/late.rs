//! Flags of an instruction that ran without them.
use super::{
    alu::{Source, compute, logical_result},
    *,
};

/// `i` directly precedes, so its operands and its result are still where `emit`
/// had them. One flag of NZCV replaces all of them.
pub(in crate::jit2) fn rebuild(e: &mut Emit, i: &Instruction, live: u32) {
    let m = i.mnemonic();
    let bits = width(i, 0);
    let place = |k: u32, scratch: u32| match i.op_kind(k) {
        Op::Register if high(i.op_register(k)) == 0 => gpr(i.op_register(k)),
        _ => scratch,
    };
    let d = place(0, A);
    let src = match i.try_immediate(1) {
        _ if i.op_count() == 1 => Source::Imm(1),
        Ok(n) => Source::Imm(n & mask(bits)),
        Err(_) => Source::Reg(place(1, B)),
    };
    let back = match m {
        M::Bt => {
            let n = u32::from(i.immediate8()) & (bits - 1);
            let n = if d == A { n & 7 } else { n };
            return super::atomic::tested(e, d, n);
        }
        M::Cmp | M::Test => return compute(e, m, bits, PAR, d, src, live),
        M::Add => M::Sub,
        M::Sub => M::Add,
        M::Inc => M::Dec,
        M::Dec => M::Inc,
        _ => return logical_result(e, bits, d, live),
    };
    compute(e, back, bits, d, d, src, 0);
    compute(e, m, bits, d, d, src, live);
}
