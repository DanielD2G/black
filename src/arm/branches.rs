//! How often each side of a conditional jump ran in tier one. Tier two follows
//! the side the program uses, instead of guessing it from the direction.
//!
//! One table serves all threads and has no tags or locks. A count that is lost,
//! or two jumps that share an entry, only make a guess worse.
use super::Emit;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

const BITS: u32 = 17;
/// Jumps taken in the low half, not taken in the high half.
static COUNTS: [AtomicU32; 1 << BITS] = [const { AtomicU32::new(0) }; 1 << BITS];
const TAKEN: u32 = 1;
const PASSED: u32 = 1 << 16;
/// Enough samples of either side. Threads stop writing the line then.
const FULL: u32 = 0x100 * (TAKEN | PASSED);
/// Less than this says nothing.
const SAMPLES: u32 = 4;

fn entry(pc: u64) -> &'static AtomicU32 {
    &COUNTS[(pc.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> (64 - BITS)) as usize]
}

// The tests of one process share the table, and they expect the same code on
// every run.
#[cfg(test)]
thread_local! {
    #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
    pub(crate) static ENABLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn enabled() -> bool {
    #[cfg(test)]
    return ENABLED.get();
    #[cfg(not(test))]
    true
}

/// The side that the jump at `pc` takes most of the time, if it is known.
pub(crate) fn taken(pc: u64) -> Option<bool> {
    if !enabled() {
        return None;
    }
    let n = entry(pc).load(Relaxed);
    let (taken, passed) = (n % PASSED, n / PASSED);
    (taken + passed >= SAMPLES && taken != passed).then_some(taken > passed)
}

/// Another program may have been at this address. Let new samples count.
fn age(pc: u64) {
    let _ = entry(pc).try_update(Relaxed, Relaxed, |n| {
        (n & FULL != 0).then_some((n / 2) & !(PASSED / 2))
    });
}

impl Emit {
    /// Count the side of the jump at `pc` that this code belongs to.
    /// Uses x10, x11 and NZCV.
    pub(super) fn count_side(&mut self, pc: u64, taken: bool) {
        if enabled() {
            let add = if taken { 0x1100054a } else { 0x1140414a };
            self.count(pc, add); // add w10,w10,#1 or #16,lsl #12
        }
    }

    /// The same where a CSEL selects the side. NZCV still holds the condition.
    /// Uses x9 as well.
    pub(super) fn count_choice(&mut self, pc: u64, cc: u32) {
        if enabled() {
            self.emit(0x52a00029); // mov w9,#0x10000
            self.emit(0x1a9f0529 | (cc ^ 1) << 12); // csinc w9,w9,wzr,not taken
            self.count(pc, 0x0b09014a); // add w10,w10,w9
        }
    }

    fn count(&mut self, pc: u64, add: u32) {
        const { assert!(FULL == 0x0100_0100) }
        age(pc);
        self.imm(11, std::ptr::from_ref(entry(pc)) as u64);
        self.emit(0xb940016a); // ldr w10,[x11]
        self.emit(0x7208815f); // tst w10,#0x01000100
        self.emit(0x54000061); // b.ne +12
        self.emit(add);
        self.emit(0xb900016a); // str w10,[x11]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{Dispatch, Pages};
    use crate::tests::vm;

    #[test]
    fn tier_one_counts_both_sides_of_a_jump() {
        ENABLED.set(true);
        for jump in [
            &[0x74, 0x20][..],                     // je forward
            &[0x0f, 0x84, 0x00, 0x20, 0x00, 0x00], // je far
            &[0x74, 0xe0],                         // je backward
        ] {
            let bytes = [&[0x85, 0xc0], jump].concat(); // test eax,eax
            let mut v = vm(&bytes);
            let ip = v.image.entry;
            let (jcc, next) = (ip + 2, ip + bytes.len() as u64);
            let target = match jump {
                [_, d] => next.wrapping_add_signed(i64::from(d.cast_signed())),
                _ => next + 0x2000,
            };
            let mut run = |zero: bool, times| {
                let mut pages = Pages::new();
                let mut table = Dispatch::new();
                let blocks = &Default::default();
                let block =
                    crate::arm::translate(ip, &bytes, false, &mut pages, &mut table, blocks)
                        .unwrap()
                        .next()
                        .unwrap()
                        .1;
                for _ in 0..times {
                    v.cpu.gpr[0] = u64::from(!zero);
                    v.cpu.remaining = 1;
                    let to = block.code.run(&mut v.cpu, &mut v.image, &table);
                    assert_eq!((to, v.cpu.trap), (if zero { target } else { next }, 0));
                }
            };
            entry(jcc).store(0, Relaxed);
            run(true, 3);
            assert_eq!(taken(jcc), None, "too few");
            run(false, 1);
            assert_eq!(taken(jcc), Some(true));
            run(false, 2);
            assert_eq!(taken(jcc), None, "a tie");
            run(false, 1000);
            assert_eq!(entry(jcc).load(Relaxed), 256 * PASSED + 3 * TAKEN);
            assert_eq!(taken(jcc), Some(false));
            // A new translation makes room for the program that is there now.
            run(true, 1000);
            assert_eq!(entry(jcc).load(Relaxed), 128 * PASSED + 256 * TAKEN);
            assert_eq!(taken(jcc), Some(true));
        }
    }
}
