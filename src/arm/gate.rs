//! Where the baseline of a 32-bit program finds an import: a link like the
//! ones between blocks, to code that makes the call and goes on behind it.
use crate::native::Cpu;
use std::mem::offset_of;

// x7 has the gate, x0 and x4 the CPU and the links. x20 is the budget. The
// host frame keeps x0, x4 and the way out, as in `Invocation::run`.
#[unsafe(naked)]
pub(crate) unsafe extern "C" fn enter() {
    std::arch::naked_asm!(
        "str x20, [x0, #{remaining}]",
        "mov x1, x7",
        "dmb ish",
        "bl {enter}",
        "dmb ish",
        "mov x9, x0",
        "mov x7, x1",
        "ldp x0, x4, [sp]",
        "ldr x30, [sp, #16]",
        "ldr x20, [x0, #{remaining}]",
        "cbnz x9, 4f",
        "cbz x20, 4f",
        "ldr w16, [x0, #{interrupt}]",
        "cbnz w16, 4f",
        "ubfiz x9, x7, #4, #12",
        "add x9, x4, x9",
        "ldp x10, x11, [x9]",
        "cmp x10, x7",
        "b.eq 3f",
        "eor x9, x7, x7, lsr #12",
        "ubfiz x9, x9, #4, #12",
        "add x9, x4, x9",
        "add x9, x9, #16, lsl #12",
        "ldp x10, x11, [x9]",
        "cmp x10, x7",
        "b.ne 4f",
        "3:",
        "cbz x11, 4f",
        "br x11",
        "4:",
        "mov x0, x7",
        "ret",
        remaining = const offset_of!(Cpu, remaining),
        interrupt = const offset_of!(Cpu, interrupt),
        enter = sym crate::wow::enter,
    )
}
