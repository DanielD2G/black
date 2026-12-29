use std::sync::atomic::{
    AtomicU32,
    Ordering::{AcqRel, Acquire},
};
use std::time::{Duration, Instant};

pub(super) const PARKED: u32 = 2;

#[cfg(target_os = "macos")]
pub(super) fn sleep(word: &AtomicU32, timeout: Option<Duration>) {
    unsafe {
        if let Some(span) = timeout {
            libc::os_sync_wait_on_address_with_timeout(
                word.as_ptr().cast(),
                PARKED.into(),
                4,
                0,
                libc::OS_CLOCK_MACH_ABSOLUTE_TIME,
                span.as_nanos().try_into().unwrap_or(u64::MAX),
            );
        } else {
            libc::os_sync_wait_on_address(word.as_ptr().cast(), PARKED.into(), 4, 0);
        }
    }
}
// Only the address matters here. The sleeper may already have returned and
// released the word, so a wake can be spurious but never touches memory.
#[cfg(target_os = "macos")]
pub(super) fn wake(word: *const AtomicU32) {
    unsafe {
        libc::os_sync_wake_by_address_any(word.cast_mut().cast(), 4, 0);
    }
}
#[cfg(target_os = "android")]
pub(super) fn sleep(word: &AtomicU32, timeout: Option<Duration>) {
    let ts = timeout.map(|span| libc::timespec {
        tv_sec: span.as_secs().try_into().unwrap_or(libc::time_t::MAX),
        tv_nsec: span.subsec_nanos().into(),
    });
    unsafe {
        libc::syscall(
            libc::SYS_futex,
            word.as_ptr(),
            libc::FUTEX_WAIT | libc::FUTEX_PRIVATE_FLAG,
            PARKED,
            ts.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
        );
    }
}
#[cfg(target_os = "android")]
pub(super) fn wake(word: *const AtomicU32) {
    unsafe {
        libc::syscall(
            libc::SYS_futex,
            word,
            libc::FUTEX_WAKE | libc::FUTEX_PRIVATE_FLAG,
            1,
        );
    }
}

// Each pthread owns one wait word. A producer leaves a token even when
// notification races the gap between registration and entering the kernel.
const NOTIFIED: u32 = 1;

#[derive(Default)]
pub(crate) struct Parker {
    token: AtomicU32,
}

impl Parker {
    pub(crate) fn park(&self, deadline: Option<Instant>) {
        if self.token.swap(PARKED, AcqRel) != NOTIFIED {
            while self.token.load(Acquire) == PARKED {
                let remaining = deadline.map(|end| end.saturating_duration_since(Instant::now()));
                if remaining == Some(Duration::ZERO) {
                    break;
                }
                sleep(&self.token, remaining);
            }
        }
        // Notifications coalesce until the waiter consumes the token. The
        // scheduler rechecks its predicate even when the deadline won.
        self.token.swap(0, AcqRel);
    }

    /// Watches for a notification without sleeping and consumes it if one came.
    #[cfg(test)]
    pub(crate) fn poll(&self, span: Duration) -> bool {
        let end = Instant::now() + span;
        loop {
            for _ in 0..32 {
                if self.token.load(Acquire) == NOTIFIED {
                    self.token.swap(0, AcqRel);
                    return true;
                }
                std::hint::spin_loop();
            }
            if Instant::now() >= end {
                return false;
            }
        }
    }

    pub(crate) fn notify(&self) {
        if self.token.swap(NOTIFIED, AcqRel) == PARKED {
            wake(&self.token);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::Duration;

    #[test]
    fn early_notifications_coalesce_and_timeout_leaves_no_token() {
        let parker = Parker::default();
        parker.notify();
        parker.notify();
        parker.park(None);
        let deadline = Instant::now() + Duration::from_millis(2);
        parker.park(Some(deadline));
        assert!(Instant::now() >= deadline);
        assert_eq!(parker.token.load(Acquire), 0);
        assert!(!parker.poll(Duration::from_micros(5)));
        parker.notify();
        assert!(parker.poll(Duration::from_micros(5)) && parker.token.load(Acquire) == 0);
    }

    #[test]
    fn consecutive_handoffs_recheck_the_token_on_both_threads() {
        let request = Arc::new(Parker::default());
        let reply = Arc::new(Parker::default());
        let deadline = Instant::now() + Duration::from_secs(5);
        let worker = {
            let request = request.clone();
            let reply = reply.clone();
            std::thread::spawn(move || {
                for _ in 0..256 {
                    request.park(Some(deadline));
                    assert!(Instant::now() < deadline);
                    reply.notify();
                }
            })
        };
        for _ in 0..256 {
            request.notify();
            reply.park(Some(deadline));
            assert!(Instant::now() < deadline);
        }
        worker.join().unwrap();
    }
}
