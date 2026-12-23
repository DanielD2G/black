//! Synchronous guest services leave with the trapping IP and a compact
//! descriptor. The dispatcher handles them once, even at the slice boundary.
//! They never replay the operation as a baseline block.
use super::*;
use crate::vm::{far_transfer, instruction_exception};
use iced_x86::EncodingKind;

// Low byte is disjoint from every baseline trap. High word holds the
// exception status. The signed IP adjustment fits in the fourth byte.
pub(crate) const TAG: u64 = 0xfe;
pub(crate) const CLOCK: u64 = 1;
pub(crate) const CLOCK_AUX: u64 = 2;
pub(crate) const FAR: u64 = 3;
pub(crate) const DEBUG: u64 = 4;

fn unavailable(i: &Instruction) -> bool {
    // CPUID.7 advertises no AVX-512 state.
    i.encoding() == EncodingKind::EVEX || matches!(i.mnemonic(), M::Kxnorw | M::Kmovq | M::Ktestq)
}

pub(super) fn terminal(i: &Instruction) -> bool {
    matches!(i.mnemonic(), M::Rdtsc | M::Rdtscp)
        || instruction_exception(i).is_some()
        || far_transfer(i)
        || unavailable(i)
}

fn leave(e: &mut Emit, i: &Instruction, kind: u64, status: u32, pc: u64) {
    let adjustment = pc.wrapping_sub(i.ip()) & 255;
    let descriptor =
        TAG | kind << 8 | (i.len() as u64) << 16 | adjustment << 24 | u64::from(status) << 32;
    e.imm(1, descriptor);
    e.emit(0xf9000381 | ((offset_of!(Cpu, trap) / 8) as u32) << 10);
    e.imm(0, i.ip());
    e.emit(0xf94007e1);
    e.emit(0xd61f0020);
}

pub(super) fn emit(e: &mut Emit, i: &Instruction) {
    if let Some((status, pc)) = instruction_exception(i) {
        let debug = i.mnemonic() == M::Int && i.immediate8() == 0x2d;
        leave(e, i, if debug { DEBUG } else { 0 }, status, pc);
    } else if unavailable(i) {
        leave(e, i, 0, 0xc000001d, i.ip());
    } else if far_transfer(i) {
        leave(e, i, FAR, 0, i.ip());
    } else {
        leave(
            e,
            i,
            if i.mnemonic() == M::Rdtscp {
                CLOCK_AUX
            } else {
                CLOCK
            },
            0,
            i.next_ip(),
        );
    }
}

pub(super) fn xgetbv(e: &mut Emit, i: &Instruction) {
    e.emit(0x39400380 | (offset_of!(Cpu, avx) as u32) << 10);
    let enabled = e.words.len();
    e.emit(0x35000000);
    leave(e, i, 0, 0xc000001d, i.ip());
    let delta = e.words.len() - enabled;
    e.words[enabled] |= (delta as u32) << 5;
    let zero = e.words.len();
    e.emit(0x34000009);
    leave(e, i, 0, 0xc0000096, i.ip());
    let delta = e.words.len() - zero;
    e.words[zero] |= (delta as u32) << 5;
    e.imm(8, 7);
    e.imm(10, 0);
}
