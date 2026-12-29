//! Calls of a 32-bit program from optimized code. Only eight integer and
//! eight vector registers belong to it, and that is all this saves. The
//! shortest calls save nothing: they only use temporaries, never the flags,
//! and leave everything unusual to the common way.
use super::link::{place, slot};
use crate::native::Cpu;
use crate::vm::fast::jit::Landing;
use crate::vm::fast::{Context, Leaves, jit};
use crate::wow::Leaf;
use std::mem::offset_of;

/// Where the host frame has the offset in `Cpu` of what x30 counts.
pub(super) const COUNTER: u32 = 648;

/// Runs the import at the gate in x0, whose return address is on the guest
/// stack. A call arrives at the first word with x30 in x17, and a jump at the
/// second, like in any region.
pub(super) fn lane() -> usize {
    enter as *const () as usize + 4
}

pub(super) fn counter(unbounded: bool) -> usize {
    if unbounded {
        offset_of!(Cpu, jit) + offset_of!(jit::Flight, calls)
    } else {
        offset_of!(Cpu, remaining)
    }
}

/// Added to the gate when only the waiters are left to do. No address of the
/// program has this bit.
const RELEASED: u64 = 1 << 32;

/// `state` is the table of this thread. The next call finds the assembly for
/// this gate there, like any optimized code.
extern "C" fn run(cpu: &mut Cpu, gate: u64, state: *mut [u64; 2], section: u64) -> Landing {
    crate::arm::x87::region::settle(cpu);
    if gate & RELEASED != 0 {
        crate::vm::fast::released(cpu, section);
        let ret = cpu.fast.read(cpu.gpr[4], 4).unwrap().cast::<u32>();
        cpu.gpr[4] += 8;
        return Landing::new(false, unsafe { ret.read_unaligned() }.into());
    }
    if !state.is_null()
        && let Some(leaf) = crate::wow::assembly(cpu, gate)
        && std::arch::is_aarch64_feature_detected!("lse")
    {
        let code: unsafe extern "C" fn() = match leaf {
            Leaf::Enter => enter_section,
            Leaf::Leave => leave_section,
            Leaf::Tls => tls,
            Leaf::Fls => fls,
            Leaf::Error => error,
            Leaf::SetError => set_error,
            Leaf::Thread => thread,
        };
        let entry = code as *const () as usize + 4;
        // The whole table belongs to the thread that runs this.
        unsafe { place(&mut *state.add(slot(gate)).cast(), gate, entry) };
    }
    crate::wow::enter(cpu, gate)
}

// Leaving goes through [sp,#8] with the next address in x0. See `abi`.
#[unsafe(naked)]
unsafe extern "C" fn enter() {
    std::arch::naked_asm!(
        "mov x30, x17",
        // Everything without a translation comes here, not only gates.
        "ubfx x2, x0, #28, #4",
        "sub x2, x2, #15",
        "cbnz x2, 6f",
        "stp x8, x9, [x28]",
        "stp x10, x19, [x28, #16]",
        "stp x20, x21, [x28, #32]",
        "stp x22, x29, [x28, #48]",
        "mrs x5, nzcv",
        "stp x5, x15, [x28, #{flags}]",
        "ldr x24, [sp, #{counter}]",
        "str x30, [x28, x24]",
        "ldr x2, [x28, #{lazy}]",
        "cbnz x2, 2f",
        "add x2, x28, #{ymm}",
        "str q16, [x2]",
        "str q17, [x2, #32]",
        "str q18, [x2, #64]",
        "str q19, [x2, #96]",
        "str q20, [x2, #128]",
        "str q21, [x2, #160]",
        "str q8, [x2, #192]",
        "str q9, [x2, #224]",
        "str x28, [x28, #{lazy}]",
        "2:",
        // The first use of the host's vector registers.
        "ldr x16, [sp, #176]",
        "cbz x16, 3f",
        "adr x17, 3f",
        "br x16",
        "3:",
        "mov x23, x20",
        "mov x1, x0",
        "mov x0, x28",
        "ldr x2, [sp]",
        "mov x3, x25",
        "dmb ish",
        "bl {run}",
        "dmb ish",
        "ldp x8, x9, [x28]",
        "ldp x10, x19, [x28, #16]",
        "ldp x20, x21, [x28, #32]",
        "ldp x22, x29, [x28, #48]",
        "ldp x5, x15, [x28, #{flags}]",
        "msr nzcv, x5",
        "ldr x30, [x28, x24]",
        "mov x2, x0",
        "mov x0, x1",
        "cbnz x2, 6f",
        "ubfx x2, x23, #4, #{frames}",
        "b {transfer}",
        "6:",
        "ldr x1, [sp, #8]",
        "br x1",
        counter = const COUNTER,
        lazy = const crate::jit2::import::LAZY,
        frames = const super::link::RING.trailing_zeros(),
        flags = const offset_of!(Cpu, nzcv),
        ymm = const offset_of!(Cpu, ymm),
        run = sym run,
        transfer = sym transfer,
    )
}

// Same as a guest RET to x0, whose frame has the index in x2: first the frame,
// then the table.
#[unsafe(naked)]
unsafe extern "C" fn transfer() {
    std::arch::naked_asm!(
        "ldr x16, [sp]",
        "add x2, x16, x2, lsl #4",
        "ldp x2, x3, [x2]",
        "eor x2, x2, x0",
        "cbnz x2, 4f",
        "ret x3",
        "4:",
        "eor x1, x0, x0, lsr #12",
        "ubfx x1, x1, #0, #13",
        "add x1, x16, x1, lsl #5",
        "add x1, x1, #{ring}, lsl #12",
        "ldp x2, x3, [x1, #48]",
        "eor x2, x2, x0",
        "cbz x2, 5f",
        "ldp x2, x3, [x1, #64]",
        "eor x2, x2, x0",
        "cbnz x2, 6f",
        "5:",
        "cbz x3, 6f",
        "br x3",
        "6:",
        "ldr x1, [sp, #8]",
        "br x1",
        ring = const super::link::RING / 256,
    )
}

const FAST: usize = offset_of!(Cpu, fast);
const LEAVES: usize = FAST + offset_of!(Context, leaves);

// All of these arrive with the gate in x0. ESP is x20 and the memory of the
// program starts at x27. x1..x7, x16 and x17 are free, and so are x23..x26,
// which only a 64-bit program uses. Until the first store any of them can go
// back to the common way.
macro_rules! leaf {
    ($name:ident, $pop:literal, [$($body:tt)*] $($operands:tt)*) => {
        #[unsafe(naked)]
        unsafe extern "C" fn $name() {
            std::arch::naked_asm!(
                ".arch_extension lse",
                "mov x30, x17",
                $($body)*
                // The end of the call.
                "8:",
                "ldr w0, [x27, w20, uxtw]",
                "ubfx x2, x20, #4, #{frames}",
                concat!("add w20, w20, #", $pop),
                "b {transfer}",
                "9:",
                "mov x17, x30",
                "b {enter}",
                frames = const super::link::RING.trailing_zeros(),
                transfer = sym transfer,
                enter = sym enter,
                $($operands)*
            )
        }
    };
}

// The only parameter, in w1. The page of the return address is mapped, and the
// next one might not be.
macro_rules! argument {
    () => {
        "add w1, w20, #4\n and w2, w1, #0xffc\n cbz w2, 9f\n ldr w1, [x27, x1]"
    };
}

// The host address of the 64-bit section in x2 and its guest address in x25,
// as `wow::calls::twin` finds it. The count is at x7.
macro_rules! section {
    () => {
        "ldr x16, [x28, #{twins}]\n cbz x16, 9f\n \
         ldr x3, [x28, #{pages}]\n lsr w2, w1, #12\n ldrb w2, [x3, x2]\n \
         lsr w2, w2, #1\n cbz w2, 9f\n \
         and w2, w1, #3\n cbnz w2, 9f\n \
         ldr w25, [x27, x1]\n \
         sub x3, x25, x16\n and x3, x3, #0xffffffffffc0003f\n cbnz x3, 9f\n \
         add x2, x27, x25\n ldr x3, [x2, #40]\n eor x3, x3, x1\n cbnz x3, 9f\n \
         ldr x4, [x28, #{tid}]\n add x7, x2, #8"
    };
}

leaf!(enter_section, 8, [
    argument!(),
    section!(),
    // As in `win::sync::atomic::claim`.
    "mov w5, #-1",
    "mov x3, x5",
    "mov x6, #0x100000000",
    "casal x3, x6, [x7]",
    "eor x5, x5, x3",
    "cbnz x5, 3f",
    "str x4, [x2, #16]",
    "b 8f",
    "3:",
    "ldr x5, [x2, #16]",
    "eor x5, x5, x4",
    "cbnz x5, 9f",
    "lsr x6, x3, #32",
    "cbz x6, 9f",
    // One more of both counts.
    "mov x5, #1",
    "movk x5, #1, lsl #32",
    "ldaddal x5, x5, [x7]",
]
    twins = const LEAVES + offset_of!(Leaves, twins),
    tid = const LEAVES + offset_of!(Leaves, tid),
    pages = const FAST + jit::PERMISSIONS,
);

leaf!(leave_section, 8, [
    argument!(),
    section!(),
    "ldr x5, [x2, #16]",
    "eor x5, x5, x4",
    "cbnz x5, 9f",
    "ldr x3, [x7]",
    "lsr x5, x3, #32",
    "cbz x5, 9f",
    "sub x5, x5, #1",
    "cbz x5, 3f",
    "mov x5, #1",
    "movk x5, #1, lsl #32",
    "neg x5, x5",
    "ldaddal x5, x5, [x7]",
    "b 8f",
    "3:",
    // Somebody who waits in the dispatcher needs the common way.
    "ldr x16, [x28, #{waiters}]",
    "ldar x6, [x16]",
    "cbnz x6, 9f",
    "str xzr, [x2, #16]",
    "mov x6, #0x100000000",
    "mov x3, x6",
    "mov w5, #-1",
    "casal x3, x5, [x7]",
    "eor x3, x3, x6",
    "cbnz x3, 4f",
    // As in `release_once`: either this sees the waiter, or the waiter sees
    // the section free.
    "ldar x6, [x16]",
    "cbz x6, 8f",
    "orr x0, x0, #{released}",
    "b 9f",
    "4:",
    // A waiter in native code. It cannot take the section in between, since
    // that only depends on the count.
    "str x4, [x2, #16]",
    "b 9f",
]
    twins = const LEAVES + offset_of!(Leaves, twins),
    tid = const LEAVES + offset_of!(Leaves, tid),
    released = const RELEASED,
    waiters = const LEAVES + offset_of!(Leaves, waiters),
    pages = const FAST + jit::PERMISSIONS,
);

// The value of the index in w1 is in x2, if the word at x3 says it is in use.
// Both functions clear the last error. Values that need a gate do not fit.
macro_rules! value {
    ($used:literal, $values:literal) => {
        concat!(
            "cbz w1, 9f\n lsr w2, w1, #6\n cbnz w2, 9f\n ldr x3, [x28, #{",
            $used,
            "}]\n cbz x3, 9f\n ldar x3, [x3]\n lsr x3, x3, x1\n tbz x3, #0, 9f\n ldr x3, [x28, #{",
            $values,
            "}]\n ldr x2, [x3, x1, lsl #3]\n \
             lsr x3, x2, #28\n sub x3, x3, #15\n tbz x3, #63, 9f\n \
             ldr x3, [x28, #{error}]\n str wzr, [x3]\n mov x8, x2"
        )
    };
}

leaf!(tls, 8, [argument!(), value!("used", "values"),]
    used = const LEAVES + offset_of!(Leaves, tls_used),
    values = const LEAVES + offset_of!(Leaves, tls),
    error = const LEAVES + offset_of!(Leaves, error),
);

leaf!(fls, 8, [argument!(), value!("used", "values"),]
    used = const LEAVES + offset_of!(Leaves, fls_used),
    values = const LEAVES + offset_of!(Leaves, fls),
    error = const LEAVES + offset_of!(Leaves, error),
);

leaf!(error, 4, [
    "ldr x3, [x28, #{error}]",
    "cbz x3, 9f",
    "ldr w8, [x3]",
]
    error = const LEAVES + offset_of!(Leaves, error),
);

leaf!(set_error, 8, [
    argument!(),
    "ldr x3, [x28, #{error}]",
    "cbz x3, 9f",
    "str w1, [x3]",
]
    error = const LEAVES + offset_of!(Leaves, error),
);

leaf!(thread, 4, [
    "ldr x3, [x28, #{tid}]",
    "cbz x3, 9f",
    "mov x8, x3",
]
    tid = const LEAVES + offset_of!(Leaves, tid),
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arm::x87::region::unsettle;

    // No handler reads the stack today, so nothing else would notice.
    #[test]
    fn a_handler_finds_the_x87_number_a_region_left() {
        const GATE: u64 = 0xf000_0020;
        let mut cpu = Cpu::default();
        cpu.x87.stack[0] = [0, 0, 0, 0, 0, 0, 0, 0xc0, 0xff, 0x3f];
        cpu.x87.used = 1;
        let before = cpu.x87.clone();
        for wide in [false, true] {
            unsettle(&mut cpu, 0);
            assert_eq!(cpu.x87.used, 0);
            let landing = if wide {
                jit::lane_import(&mut cpu, GATE)
            } else {
                run(&mut cpu, GATE, std::ptr::null_mut(), 0)
            };
            assert_eq!(landing.split(), (true, GATE));
            assert_eq!(cpu.x87, before);
        }
    }
}
