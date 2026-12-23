use crate::native::Cpu;
use std::mem::offset_of;

/// Stack slot with the shared native import transfer.
pub(super) const LANE: u32 = 640;

// Physical assignment at the host boundary. RBX/RSP/RBP/RSI/RDI live
// in x19/x20/x21/x22/x29, R8..R11 in x11..x14 and PF/AF in x15.
// XMM6..13 use q8..q15. AAPCS64 only requires preserving their low
// halves for the host. Guest high halves remain live across imports.
// x0 returns the guest PC. x30 carries the dispatch budget or the
// import count when the dispatcher does not impose a deadline.
// The emitter may destroy all other caller-saved temporaries. [sp] and [sp+8]
// are state and leave. A null state denotes an unlinked test run.
pub(super) unsafe fn enter(
    cpu: &mut Cpu,
    base: *mut u8,
    pc: usize,
    state: *mut (),
    unbounded: bool,
) -> u64 {
    let mut counter = if unbounded {
        cpu.jit.calls
    } else {
        cpu.remaining
    };
    let next;
    let vectors_in_cpu: *mut u8;
    unsafe {
        std::arch::asm!(
            "sub sp, sp, #656",
            "stp x19, x20, [sp, #16]",
            "stp x21, x22, [sp, #32]",
            "stp x23, x24, [sp, #48]",
            "stp x25, x26, [sp, #64]",
            "stp x27, x28, [sp, #80]",
            "stp x29, x30, [sp, #96]",
            // [sp,#176] points to the first-use stub until the first FP
            // operation or host call. Pure integer flights skip the entire
            // D-register save and leave both host FP registers untouched.
            "adr x5, 9f",
            "str x5, [sp, #176]",
            "stp x6, xzr, [sp, #208]",
            "adr x4, 30f",
            "str x4, [sp, #{lane}]",
            "adr x4, 2f",
            "stp x3, x4, [sp]",
            "mov x28, x0",
            "mov x27, x1",
            "ldp x8, x9, [x28]",
            "ldp x10, x19, [x28, #16]",
            "ldp x20, x21, [x28, #32]",
            "ldp x22, x29, [x28, #48]",
            "ldp x11, x12, [x28, #64]",
            "ldp x13, x14, [x28, #80]",
            "ldp x23, x24, [x28, #96]",
            "ldp x25, x26, [x28, #112]",
            "ldp x5, x15, [x28, #{flags}]",
            "msr nzcv, x5",
            // Every linked entry reloads the vectors on first use. A short
            // integer continuation between host calls can leave them in Cpu.
            "cbz x3, 7f",
            "str x28, [x28, #{lazy}]",
            "8:",
            "mov x30, x7",
            "br x2",
            // Standalone test publications enter without a linked prologue.
            "7:",
            "adr x17, 21f",
            "9:",
            // Called with x17 as the link, preserving NZCV, x30, the guest
            // register file and x0..x3 (including the QPC origin in x3).
            "stp d8, d9, [sp, #112]",
            "stp d10, d11, [sp, #128]",
            "stp d12, d13, [sp, #144]",
            "stp d14, d15, [sp, #160]",
            "mrs x5, fpcr",
            "mrs x6, fpsr",
            "stp w5, w6, [sp, #184]",
            "str xzr, [sp, #176]",
            // Reverse MXCSR.RC into FPCR.RMode. FTZ or DAZ selects FZ.
            "ldr w4, [x28, #{mxcsr}]",
            "mov w16, w5",
            "rbit w6, w4",
            "ubfx w6, w6, #17, #2",
            "bfi w5, w6, #22, #2",
            "orr w4, w4, w4, lsr #9",
            "ubfx w4, w4, #6, #1",
            "bfi w5, w4, #24, #1",
            "eor w16, w16, w5",
            "cbz w16, 22f",
            "msr fpcr, x5",
            "22:",
            "br x17",
            "21:",
            "ldr q16, [x28, #{ymm}]",
            "ldr q17, [x28, #{ymm}+32]",
            "ldr q18, [x28, #{ymm}+64]",
            "ldr q19, [x28, #{ymm}+96]",
            "ldr q20, [x28, #{ymm}+128]",
            "ldr q21, [x28, #{ymm}+160]",
            "ldr q8, [x28, #{ymm}+192]",
            "ldr q9, [x28, #{ymm}+224]",
            "ldr q10, [x28, #{ymm}+256]",
            "ldr q11, [x28, #{ymm}+288]",
            "ldr q12, [x28, #{ymm}+320]",
            "ldr q13, [x28, #{ymm}+352]",
            "ldr q14, [x28, #{ymm}+384]",
            "ldr q15, [x28, #{ymm}+416]",
            "ldr q30, [x28, #{ymm}+448]",
            "ldr q31, [x28, #{ymm}+480]",
            "b 8b",
            // Native import reached by an indirect call or an IAT thunk. x0 is
            // the import token and the guest return address is on its stack.
            // A call arrives one word early with the budget in x17.
            "mov x30, x17",
            "30:",
            "cbz x30, 2f",
            "lsr x2, x0, #48",
            "mov w3, #0xffff",
            "sub x2, x2, x3",
            "cbnz x2, 2f",
            "stp x8, x9, [x28]",
            "stp x10, x19, [x28, #16]",
            "stp x20, x21, [x28, #32]",
            "stp x22, x29, [x28, #48]",
            "stp x11, x12, [x28, #64]",
            "stp x13, x14, [x28, #80]",
            "stp x23, x24, [x28, #96]",
            "stp x25, x26, [x28, #112]",
            "mrs x5, nzcv",
            "stp x5, x15, [x28, #{flags}]",
            "str x30, [x28, #{remaining}]",
            "ldr x2, [x28, #{lazy}]",
            "cbnz x2, 31f",
            "str q16, [x28, #{ymm}]",
            "str q17, [x28, #{ymm}+32]",
            "str q18, [x28, #{ymm}+64]",
            "str q19, [x28, #{ymm}+96]",
            "str q20, [x28, #{ymm}+128]",
            "str q21, [x28, #{ymm}+160]",
            "str q8, [x28, #{ymm}+192]",
            "str q9, [x28, #{ymm}+224]",
            "str q10, [x28, #{ymm}+256]",
            "str q11, [x28, #{ymm}+288]",
            "str q12, [x28, #{ymm}+320]",
            "str q13, [x28, #{ymm}+352]",
            "str q14, [x28, #{ymm}+384]",
            "str q15, [x28, #{ymm}+416]",
            "str q30, [x28, #{ymm}+448]",
            "str q31, [x28, #{ymm}+480]",
            "str x28, [x28, #{lazy}]",
            "31:",
            "ldr x16, [sp, #176]",
            "cbz x16, 32f",
            "adr x17, 32f",
            "br x16",
            "32:",
            "mov x1, x0",
            "mov x0, x28",
            "dmb ish",
            "bl {lane_import}",
            "dmb ish",
            "ldp x8, x9, [x28]",
            "ldp x10, x19, [x28, #16]",
            "ldp x20, x21, [x28, #32]",
            "ldp x22, x29, [x28, #48]",
            "ldp x11, x12, [x28, #64]",
            "ldp x13, x14, [x28, #80]",
            "ldp x23, x24, [x28, #96]",
            "ldp x25, x26, [x28, #112]",
            "ldp x5, x15, [x28, #{flags}]",
            "msr nzcv, x5",
            "ldr x30, [x28, #{remaining}]",
            "mov x2, x0",
            "mov x0, x1",
            "cbnz x2, 2f",
            // Same transfer as a guest RET: the frame, then the table.
            "ldr x16, [sp]",
            "sub x2, x20, #8",
            "ubfx x2, x2, #4, #{frames}",
            "add x2, x16, x2, lsl #4",
            "ldp x2, x3, [x2]",
            "eor x2, x2, x0",
            "cbnz x2, 33f",
            "ret x3",
            "33:",
            "eor x1, x0, x0, lsr #12",
            "ubfx x1, x1, #0, #13",
            "add x1, x16, x1, lsl #5",
            "add x1, x1, #{ring}, lsl #12",
            "ldp x2, x3, [x1, #48]",
            "eor x2, x2, x0",
            "cbz x2, 34f",
            "ldp x2, x3, [x1, #64]",
            "eor x2, x2, x0",
            "cbnz x2, 2f",
            "34:",
            "cbz x3, 2f",
            "br x3",
            "2:",
            "mov x7, x30",
            // A fault inside a register-file fragment already has a
            // complete snapshot, including any retired gather elements.
            "ldr x5, [sp, #216]",
            "ldr x1, [x28, #{lazy}]",
            "str xzr, [x28, #{lazy}]",
            "cbnz x5, 6f",
            "stp x8, x9, [x28]",
            "stp x10, x19, [x28, #16]",
            "stp x20, x21, [x28, #32]",
            "stp x22, x29, [x28, #48]",
            "stp x11, x12, [x28, #64]",
            "stp x13, x14, [x28, #80]",
            "stp x23, x24, [x28, #96]",
            "stp x25, x26, [x28, #112]",
            "mrs x5, nzcv",
            "stp x5, x15, [x28, #{flags}]",
            // Imports may have already spilled the guest vectors. A
            // scalar-only suffix leaves the copy in Cpu authoritative.
            "cbnz x1, 6f",
            "str q16, [x28, #{ymm}]",
            "str q17, [x28, #{ymm}+32]",
            "str q18, [x28, #{ymm}+64]",
            "str q19, [x28, #{ymm}+96]",
            "str q20, [x28, #{ymm}+128]",
            "str q21, [x28, #{ymm}+160]",
            "str q8, [x28, #{ymm}+192]",
            "str q9, [x28, #{ymm}+224]",
            "str q10, [x28, #{ymm}+256]",
            "str q11, [x28, #{ymm}+288]",
            "str q12, [x28, #{ymm}+320]",
            "str q13, [x28, #{ymm}+352]",
            "str q14, [x28, #{ymm}+384]",
            "str q15, [x28, #{ymm}+416]",
            "str q30, [x28, #{ymm}+448]",
            "str q31, [x28, #{ymm}+480]",
            "6:",
            "ldr x4, [sp, #176]",
            "cbnz x4, 12f",
            // LDMXCSR and C helpers can change FP state independently
            // of vector ownership. Compare the actual registers at exit.
            "ldp w5, w6, [sp, #184]",
            "mrs x2, fpcr",
            "mrs x3, fpsr",
            "eor w2, w2, w5",
            "eor w3, w3, w6",
            "cbz w2, 23f",
            "msr fpcr, x5",
            "23:",
            "cbz w3, 24f",
            "msr fpsr, x6",
            "24:",
            "ldp d8, d9, [sp, #112]",
            "ldp d10, d11, [sp, #128]",
            "ldp d12, d13, [sp, #144]",
            "ldp d14, d15, [sp, #160]",
            "12:",
            "ldp x19, x20, [sp, #16]",
            "ldp x21, x22, [sp, #32]",
            "ldp x23, x24, [sp, #48]",
            "ldp x25, x26, [sp, #64]",
            "ldp x27, x28, [sp, #80]",
            "ldp x29, x30, [sp, #96]",
            "add sp, sp, #656",
            lane = const LANE,
            lane_import = sym crate::vm::fast::jit::lane_import,
            remaining = const offset_of!(Cpu, remaining),
            mxcsr = const offset_of!(Cpu, mxcsr),
            lazy = const crate::jit2::import::LAZY,
            frames = const super::link::RING.trailing_zeros(),
            ring = const super::link::RING / 256,
            flags = const offset_of!(Cpu, nzcv),
            ymm = const offset_of!(Cpu, ymm),
            inout("x0") std::ptr::from_mut(cpu) => next,
            inlateout("x1") base => vectors_in_cpu,
            in("x2") pc,
            in("x3") state,
            in("x6") crate::arm::x87::assist as *const (),
            inout("x7") counter,
            clobber_abi("C"),
        );
    }
    if vectors_in_cpu.is_null() {
        crate::vm::transitions::vectors();
    }
    if unbounded {
        cpu.jit.calls = counter;
    } else {
        cpu.remaining = counter;
    }
    next
}

#[cfg(test)]
mod tests;
