// The lock of the shared state. A thread that is awake takes it as soon as it is
// free. Giving it to one that sleeps leaves it idle until that thread wakes up,
// which takes many times longer than a turn. That only happens now and then, and
// it bounds how long a thread can wait.
use super::Parker;
use std::collections::VecDeque;
use std::mem::ManuallyDrop;
use std::ops::{Deref, DerefMut};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How long a thread watches the lock before it sleeps. Most turns are shorter.
const WATCH: Duration = Duration::from_micros(20);
/// How often the lock goes straight to the thread that has waited the longest.
const DIRECT: Duration = Duration::from_millis(1);
/// More threads awake would only take processors from the one that works.
const WATCHERS: usize = 2;

#[derive(Default)]
struct Queue {
    waiting: VecDeque<Arc<Parker>>,
    /// A waiter is awake and about to ask again, so waking another gains nothing.
    roused: bool,
    direct: Option<Instant>,
}

pub(super) struct Fair<T> {
    strict: bool,
    busy: AtomicBool,
    watchers: AtomicUsize,
    /// The waiter that received the lock while it slept.
    granted: AtomicPtr<Parker>,
    queue: Mutex<Queue>,
    data: Mutex<T>,
}

pub(super) struct Turn<'a, T> {
    lock: &'a Fair<T>,
    data: ManuallyDrop<MutexGuard<'a, T>>,
}

impl<T> Fair<T> {
    pub(super) fn new(value: T) -> Self {
        Self::with_order(value, *crate::vm::fast::options::FIFO)
    }

    /// `strict` serves in order of arrival, however long each one takes to wake up.
    fn with_order(value: T, strict: bool) -> Self {
        Self {
            strict,
            busy: AtomicBool::new(false),
            watchers: AtomicUsize::new(0),
            granted: AtomicPtr::new(ptr::null_mut()),
            queue: Mutex::default(),
            data: Mutex::new(value),
        }
    }

    pub(super) fn lock(&self, waiter: &Arc<Parker>) -> Turn<'_, T> {
        if self.strict || !(self.take() || self.watch()) {
            self.wait(waiter);
        }
        Turn {
            lock: self,
            data: ManuallyDrop::new(self.data.lock().unwrap_or_else(|e| e.into_inner())),
        }
    }

    fn take(&self) -> bool {
        !self.busy.load(Ordering::Relaxed) && !self.busy.swap(true, Ordering::Acquire)
    }

    fn watch(&self) -> bool {
        if !*crate::vm::fast::options::SPIN {
            return false;
        }
        let mut taken = false;
        if self.watchers.fetch_add(1, Ordering::Relaxed) < WATCHERS {
            let end = Instant::now() + WATCH;
            while !taken {
                taken = (0..32).any(|_| {
                    std::hint::spin_loop();
                    self.take()
                });
                if !taken && Instant::now() >= end {
                    break;
                }
            }
        }
        self.watchers.fetch_sub(1, Ordering::Relaxed);
        taken
    }

    fn wait(&self, waiter: &Arc<Parker>) {
        let mut roused = false;
        loop {
            {
                let mut q = self.queue.lock().unwrap();
                q.roused &= !roused;
                // Whoever leaves the lock looks at the queue afterwards, under
                // the same mutex, so it cannot miss a waiter.
                if (!self.strict || q.waiting.is_empty()) && self.take() {
                    return;
                }
                if roused {
                    q.waiting.push_front(waiter.clone());
                } else {
                    if q.waiting.is_empty() {
                        q.direct = Some(Instant::now() + DIRECT);
                    }
                    q.waiting.push_back(waiter.clone());
                }
            }
            waiter.park(None);
            let own = Arc::as_ptr(waiter).cast_mut();
            if self
                .granted
                .compare_exchange(own, ptr::null_mut(), Ordering::Acquire, Ordering::Relaxed)
                .is_ok()
            {
                return;
            }
            roused = true;
            if self.take() || self.watch() {
                self.queue.lock().unwrap().roused = false;
                return;
            }
        }
    }

    fn release(&self) {
        let next = {
            let mut q = self.queue.lock().unwrap();
            let direct = !q.waiting.is_empty()
                && (self.strict || q.direct.is_some_and(|at| Instant::now() >= at));
            if direct {
                q.direct = Some(Instant::now() + DIRECT);
                let next = q.waiting.pop_front().unwrap();
                self.granted
                    .store(Arc::as_ptr(&next).cast_mut(), Ordering::Release);
                Some(next)
            } else {
                self.busy.store(false, Ordering::Release);
                let next = if q.roused {
                    None
                } else {
                    q.waiting.pop_front()
                };
                q.roused |= next.is_some();
                next
            }
        };
        if let Some(waiter) = next {
            waiter.notify();
        }
    }

    pub(super) fn into_inner(self) -> T {
        self.data.into_inner().unwrap_or_else(|e| e.into_inner())
    }
}

impl<T> Deref for Turn<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.data
    }
}
impl<T> DerefMut for Turn<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.data
    }
}

impl<T> Drop for Turn<'_, T> {
    fn drop(&mut self) {
        // The next thread must not find the data still closed.
        unsafe { ManuallyDrop::drop(&mut self.data) };
        self.lock.release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_order_puts_queued_workers_before_an_immediate_reacquisition() {
        let lock = Fair::with_order(Vec::new(), true);
        let owner = Arc::default();
        std::thread::scope(|scope| {
            let guard = lock.lock(&owner);
            for id in 1..=4 {
                let lock = &lock;
                scope.spawn(move || lock.lock(&Arc::default()).push(id));
                while lock.queue.lock().unwrap().waiting.len() < id {
                    std::thread::yield_now();
                }
            }
            drop(guard);
            lock.lock(&owner).push(0);
        });
        assert_eq!(lock.into_inner(), [1, 2, 3, 4, 0]);
    }

    #[test]
    fn an_awake_thread_takes_the_lock_while_the_one_it_roused_wakes_up() {
        let lock = Fair::with_order(0, false);
        let sleeper = Arc::new(Parker::default());
        let guard = lock.lock(&Arc::default());
        lock.queue
            .lock()
            .unwrap()
            .waiting
            .push_back(sleeper.clone());
        drop(guard);
        assert!(sleeper.poll(Duration::ZERO));
        assert!(lock.granted.load(Ordering::Relaxed).is_null());
        let guard = lock.lock(&Arc::default());
        // A second waiter stays asleep until the first one has asked again.
        lock.queue
            .lock()
            .unwrap()
            .waiting
            .push_back(sleeper.clone());
        drop(guard);
        assert!(!sleeper.poll(Duration::ZERO));
    }

    #[test]
    fn a_waiter_receives_the_lock_once_it_has_slept_long_enough() {
        let lock = Fair::with_order(0, false);
        let sleeper = Arc::new(Parker::default());
        let guard = lock.lock(&Arc::default());
        {
            let mut q = lock.queue.lock().unwrap();
            q.waiting.push_back(sleeper.clone());
            q.direct = Some(Instant::now());
        }
        drop(guard);
        assert!(sleeper.poll(Duration::ZERO));
        assert_eq!(
            lock.granted.load(Ordering::Relaxed),
            Arc::as_ptr(&sleeper).cast_mut()
        );
        assert!(!lock.take());
    }

    #[test]
    fn every_turn_is_exclusive_and_no_waiter_is_forgotten() {
        for strict in [false, true] {
            let lock = Fair::with_order(0u64, strict);
            std::thread::scope(|scope| {
                for _ in 0..12 {
                    scope.spawn(|| {
                        let waiter = Arc::default();
                        for i in 0..2000 {
                            *lock.lock(&waiter) += 1;
                            if i % 64 == 0 {
                                std::thread::yield_now();
                            }
                        }
                    });
                }
            });
            assert_eq!(lock.into_inner(), 24_000);
        }
    }
}
