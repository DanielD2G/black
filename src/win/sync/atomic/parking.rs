use super::{Outcome, Waiters};
use std::sync::{
    Mutex,
    atomic::{AtomicU32, Ordering::*},
};

// While parked the CPU is still registered as executing native code. Both
// unlock and the VM safepoint can change the same word before waking it.
use super::super::parker::{PARKED, sleep, wake};

pub(crate) fn interrupt(word: &AtomicU32) {
    if word.swap(1, AcqRel) == PARKED {
        wake(word);
    }
}

struct Entry {
    addr: u64,
    reader: bool,
    word: usize,
}

#[derive(Default)]
pub(super) struct Bucket {
    pub(super) state: AtomicU32,
    sleepers: AtomicU32,
    queue: Mutex<Vec<Entry>>,
}

impl Bucket {
    fn signal(&self, addr: u64) {
        let mut queue = self.queue.lock().unwrap();
        let mut parked = Vec::new();
        let mut i = 0;
        while i < queue.len() {
            if queue[i].addr != addr {
                i += 1;
                continue;
            }
            if !parked.is_empty() && !queue[i].reader {
                break;
            }
            let entry = queue.remove(i);
            self.sleepers.fetch_sub(1, Relaxed);
            // The waiting invocation is pinned until it unlinks under this
            // same mutex, including on interruption or a spurious wake.
            let word = unsafe { &*(entry.word as *const AtomicU32) };
            if word.compare_exchange(PARKED, 0, AcqRel, Acquire).is_ok() {
                parked.push(std::ptr::from_ref(word));
                if !entry.reader {
                    break;
                }
            }
        }
        // A woken thread takes this mutex first to unlink itself.
        drop(queue);
        for word in parked {
            wake(word);
        }
    }
}

impl Waiters {
    pub(crate) fn notify_native(&self, addr: u64) {
        // Dispatcher releases do not hold an Unlock guard, so always check
        // the queue under its mutex (registration rechecks the guest word).
        self.bucket(addr).signal(addr);
    }

    pub(crate) fn notify_guarded(&self, addr: u64) {
        let bucket = self.bucket(addr);
        if bucket.sleepers.load(Relaxed) != 0 {
            bucket.signal(addr);
        }
    }

    pub(crate) fn park_lock(
        &self,
        addr: u64,
        reader: bool,
        word: &AtomicU32,
        attempt: impl Fn() -> Outcome,
    ) -> Option<Outcome> {
        let bucket = self.bucket(addr);
        let id = word as *const _ as usize;
        loop {
            {
                let _gate = self.unlock(addr, true)?;
                let mut queue = bucket.queue.lock().unwrap();
                let outcome = attempt();
                if !matches!(outcome, Outcome::Busy) {
                    return Some(outcome);
                }
                word.compare_exchange(0, PARKED, AcqRel, Acquire).ok()?;
                queue.push(Entry {
                    addr,
                    reader,
                    word: id,
                });
                bucket.sleepers.fetch_add(1, Relaxed);
            }
            sleep(word, None);
            {
                let mut q = bucket.queue.lock().unwrap();
                if let Some(i) = q.iter().position(|entry| entry.word == id) {
                    q.remove(i);
                    bucket.sleepers.fetch_sub(1, Relaxed);
                }
            }
            let _ = word.compare_exchange(PARKED, 0, AcqRel, Acquire);
            if word.load(Acquire) != 0 {
                bucket.signal(addr);
                return None;
            }
            let outcome = attempt();
            if !matches!(outcome, Outcome::Busy) {
                return Some(outcome);
            }
        }
    }
}

#[test]
fn interrupt_before_or_during_parking_never_requires_the_dispatcher() {
    for before in [true, false] {
        let waiters = Waiters::default();
        let word = AtomicU32::new(0);
        if before {
            interrupt(&word);
        }
        std::thread::scope(|s| {
            let worker = s.spawn(|| {
                waiters
                    .park_lock(8, false, &word, || Outcome::Busy)
                    .is_none()
            });
            if !before {
                while word.load(Acquire) != PARKED {
                    std::thread::yield_now();
                }
                interrupt(&word);
            }
            assert!(worker.join().unwrap());
        });
        assert_eq!(word.load(Acquire), 1);
        assert!(waiters.bucket(8).queue.lock().unwrap().is_empty());
    }
}
