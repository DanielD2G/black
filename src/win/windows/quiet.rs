//! Threads that look for messages in a loop find none most of the time. They
//! say so by themselves until something may have given them one.
use super::*;
use std::cell::Cell;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

/// How long a thread goes on without the dispatcher. Nothing is known to need
/// this limit. It bounds the delay if somebody forgets to stir the queues.
const LASTS: Duration = Duration::from_millis(1);

/// Counts what may give a thread a message: one that is posted, a timer or a
/// window to paint. A window that goes counts too, as asking for its messages
/// is an error from then on.
#[derive(Default)]
pub(super) struct Stirred(Arc<AtomicU64>);

impl Stirred {
    /// Belongs before the change, under the same turn of the world lock.
    pub(super) fn stir(&self) {
        self.0.fetch_add(1, Ordering::Release);
    }
}

/// What a thread knows about its own queue.
#[derive(Default)]
pub(crate) struct Quiet {
    count: Arc<AtomicU64>,
    /// Whether the thread has ever looked for messages. Most do not.
    asks: Cell<bool>,
    /// The count when the thread left the dispatcher without a message.
    since: Option<u64>,
    due: Option<Instant>,
    until: Cell<Option<Instant>>,
}

impl Quiet {
    /// For the thread that is about to leave the dispatcher.
    pub(crate) fn prepare(&mut self, windows: &Windows, tid: u32) {
        if !self.asks.get() {
            return;
        }
        self.until.set(None);
        if !Arc::ptr_eq(&self.count, &windows.stirred.0) {
            self.count = windows.stirred.0.clone();
            self.since = None;
        }
        let count = Some(self.count.load(Ordering::Relaxed));
        if self.since == count && self.due.is_none() {
            return;
        }
        let (idle, due) = windows.idle(tid);
        self.since = count.filter(|_| idle);
        self.due = due;
    }

    /// Whether the thread still has no message, of whatever kind.
    pub(crate) fn holds(&self) -> bool {
        self.asks.set(true);
        if self.since != Some(self.count.load(Ordering::Acquire)) {
            return false;
        }
        let now = Instant::now();
        if self.until.get().is_none() {
            self.until.set(Some(now + LASTS));
        }
        [self.until.get(), self.due]
            .iter()
            .flatten()
            .all(|end| now < *end)
    }
}
