use super::{AtomicU32, AtomicU64, Image, Outcome, Result, WAITING, section, word};
use std::cell::Cell;
use std::sync::atomic::Ordering::*;

pub(crate) fn set_spin(image: &mut Image, addr: u64, spins: u32) -> Result<u64> {
    let slot = word(image, addr.checked_add(32).ok_or("invalid section")?)?;
    Ok(slot.swap(spins.into(), Relaxed) & u32::MAX as u64)
}

// The VM pins the mapping until the native flight returns. Bound each
// wait because SuspendThread and mapping changes interrupt a different
// word and must never have to run the guest owner to reach a safepoint.
const SLICE_NS: u64 = 200_000;

#[cfg(target_os = "macos")]
fn park(counts: &AtomicU64, expected: u64) -> bool {
    unsafe {
        libc::os_sync_wait_on_address_with_timeout(
            counts.as_ptr().cast(),
            expected,
            8,
            0,
            libc::OS_CLOCK_MACH_ABSOLUTE_TIME,
            SLICE_NS,
        ) > 0
    }
}

#[cfg(target_os = "android")]
fn park(counts: &AtomicU64, expected: u64) -> bool {
    let timeout = libc::timespec {
        tv_sec: 0,
        tv_nsec: SLICE_NS as _,
    };
    // Android ARM64 is little endian. FUTEX_WAIT compares LockCount.
    unsafe {
        libc::syscall(
            libc::SYS_futex,
            counts.as_ptr(),
            libc::FUTEX_WAIT | libc::FUTEX_PRIVATE_FLAG,
            expected as u32,
            &timeout,
        ) == 0
    }
}

#[cold]
pub(super) fn wake(counts: &AtomicU64) {
    unsafe {
        #[cfg(target_os = "macos")]
        libc::os_sync_wake_by_address_any(counts.as_ptr().cast(), 8, 0);
        #[cfg(target_os = "android")]
        libc::syscall(
            libc::SYS_futex,
            counts.as_ptr(),
            libc::FUTEX_WAKE | libc::FUTEX_PRIVATE_FLAG,
            1,
        );
    }
}

pub(crate) fn enter_contended(
    counts: &AtomicU64,
    owner: &AtomicU64,
    tid: u64,
    stop: &AtomicU32,
    spins: &Cell<u32>,
    limit: u32,
) -> Option<Outcome> {
    let budget = spins.get().max(4).min(limit);
    for _ in 0..budget {
        if stop.load(Acquire) != 0 {
            return None;
        }
        std::hint::spin_loop();
        if counts.load(Relaxed) >> 32 == 0 {
            let result = section(counts, owner, tid, false);
            if !matches!(result, Outcome::Busy) {
                spins.set((budget + 4).min(48));
                return Some(result);
            }
        }
    }
    spins.set(budget / 2);
    let mut relay = false;
    loop {
        if stop.load(Acquire) != 0 {
            if relay {
                wake(counts);
            }
            return None;
        }
        let old = counts.load(Relaxed);
        if old >> 32 == 0 {
            let result = section(counts, owner, tid, false);
            if !matches!(result, Outcome::Busy) {
                if relay {
                    counts.fetch_or(WAITING, Relaxed);
                }
                return Some(result);
            }
            continue;
        }
        let marked = old | WAITING;
        if old == marked
            || counts
                .compare_exchange(old, marked, Relaxed, Relaxed)
                .is_ok()
        {
            relay = park(counts, marked);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claim_is_visible_before_publishing_or_after_clearing_the_owner() {
        // Pause the owner after claim but before the TID store, or
        // immediately before release. Neither gap permits another claim.
        let counts = AtomicU64::new(1 << 32);
        let owner = AtomicU64::new(0);
        assert!(matches!(section(&counts, &owner, 9, false), Outcome::Busy));
        assert_eq!(owner.load(Relaxed), 0);
        super::super::release_once(&counts, &owner);
        assert!(matches!(section(&counts, &owner, 9, false), Outcome::Held));
        assert_eq!(owner.load(Relaxed), 9);
        assert_eq!(counts.load(Relaxed), 1 << 32);
    }

    #[test]
    fn interrupted_wait_needs_no_progress_from_the_owner() {
        let counts = AtomicU64::new(1 << 32);
        let owner = AtomicU64::new(7);
        let stop = AtomicU32::new(0);
        std::thread::scope(|s| {
            let waiter = s.spawn(|| {
                let spins = Cell::new(32);
                assert!(enter_contended(&counts, &owner, 9, &stop, &spins, 0).is_none());
                assert_eq!(spins.get(), 0);
            });
            while counts.load(Acquire) & WAITING == 0 {
                std::thread::yield_now();
            }
            assert!(matches!(section(&counts, &owner, 7, false), Outcome::Held));
            assert_eq!(counts.load(Relaxed), (2 << 32) | WAITING | 1);
            super::super::interrupt(&stop);
            waiter.join().unwrap();
        });
        assert_eq!(owner.load(Relaxed), 7);
        assert!(matches!(section(&counts, &owner, 7, true), Outcome::Held));
        assert!(matches!(
            section(&counts, &owner, 7, true),
            Outcome::Released
        ));
        assert_eq!(counts.load(Relaxed), u32::MAX as u64);
        assert_eq!(owner.load(Relaxed), 0);
    }

    #[test]
    fn spin_limit_is_a_ceiling_and_an_early_stop_does_not_mark_the_lock() {
        let counts = AtomicU64::new(1 << 32);
        let owner = AtomicU64::new(7);
        let stop = AtomicU32::new(1);
        let spins = Cell::new(40);
        assert!(enter_contended(&counts, &owner, 9, &stop, &spins, 1).is_none());
        assert_eq!(counts.load(Relaxed), 1 << 32);
        let mut img = crate::tests::vm(&[0xc3]).image;
        let addr = img.stack - 256;
        img.put64(addr + 32, 12).unwrap();
        assert_eq!(set_spin(&mut img, addr, 1), Ok(12));
        assert_eq!(img.read64(addr + 32), Ok(1));
    }
}
