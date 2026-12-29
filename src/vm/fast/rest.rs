//! A thread that waits for others in a loop, without ever going to sleep, keeps a
//! core at full speed and heats the ones that do its work. Once it has asked the
//! same for a while, each question rests until an event or the next tick of the
//! event stream of the counter, some 100 us at most.
use std::cell::Cell;
use std::sync::LazyLock;

/// Whoever comes back later than this did something else meanwhile.
const APART: u64 = 10_000;
/// A short wait ends before the core rests.
const AWAKE: u64 = 50_000;

static ENABLED: LazyLock<bool> = LazyLock::new(|| {
    std::env::var_os("BLACK_IDLE_REST").is_none_or(|v| v != "0") && wakes()
});

/// Without an event stream only another core could end the rest.
fn wakes() -> bool {
    #[cfg(target_os = "android")]
    return unsafe { libc::getauxval(libc::AT_HWCAP) } & 1 << 2 != 0;
    #[cfg(not(target_os = "android"))]
    false
}

/// When the thread began to ask, and when it had its last answer.
#[derive(Clone, Copy, Default)]
struct Asking {
    since: u64,
    last: u64,
}

impl Asking {
    /// Whether the thread has asked long enough to rest.
    fn again(&mut self, now: u64) -> bool {
        if now.saturating_sub(self.last) > APART {
            self.since = now;
        }
        self.last = now;
        now - self.since > AWAKE
    }
}

/// The thread found nothing, and will ask again at once.
pub(super) fn rest() {
    thread_local! {
        #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
        static ASKING: Cell<Asking> = const { Cell::new(Asking { since: 0, last: 0 }) };
    }
    if !*ENABLED || !crate::trial::on(crate::trial::REST) {
        return;
    }
    let mut asking = ASKING.get();
    if asking.again(super::jit::elapsed(&0)) {
        #[cfg(target_arch = "aarch64")]
        unsafe {
            std::arch::asm!("wfe", options(nomem, nostack, preserves_flags));
        }
        let end = super::jit::elapsed(&0);
        crate::recorder::poll_wait(end.saturating_sub(asking.last));
        asking.last = end;
    }
    ASKING.set(asking);
}

#[test]
fn only_a_thread_that_asks_without_a_pause_rests() {
    let mut asking = Asking::default();
    assert!(!asking.again(1_000_000));
    assert!((1..=10).all(|i| !asking.again(1_000_000 + 5_000 * i)));
    assert!(asking.again(1_055_000));
    // The rest itself is not work.
    asking.last = 1_150_000;
    assert!(asking.again(1_152_000));
    // A job was.
    assert!(!asking.again(1_162_001));
    assert!(!asking.again(1_170_000));
}
