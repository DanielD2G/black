// Each host has a dedicated admission word, separate from guest waits.
// Ownership passes directly to the head of the queue. A returning JIT
// flight cannot barge in between the wake and the selected worker running.
use super::Parker;
use std::collections::VecDeque;
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

const TURN: Duration = Duration::from_micros(20);

#[derive(Default)]
struct Queue {
    busy: bool,
    waiting: VecDeque<Arc<Parker>>,
}

pub(super) struct Fair<T> {
    queue: Option<Mutex<Queue>>,
    data: Mutex<T>,
}

pub(super) struct Turn<'a, T> {
    queue: Option<&'a Mutex<Queue>>,
    data: MutexGuard<'a, T>,
}

impl<T> Fair<T> {
    pub(super) fn new(value: T) -> Self {
        Self::with_fifo(value, *crate::vm::fast::options::FIFO)
    }

    fn with_fifo(value: T, fifo: bool) -> Self {
        Self {
            queue: fifo.then(Mutex::default),
            data: Mutex::new(value),
        }
    }

    pub(super) fn lock(&self, waiter: &Arc<Parker>) -> Turn<'_, T> {
        let queued = self.queue.as_ref().and_then(|queue| {
            let mut q = queue.lock().unwrap();
            if q.busy {
                let first = q.waiting.is_empty();
                q.waiting.push_back(waiter.clone());
                Some(first)
            } else {
                q.busy = true;
                None
            }
        });
        // Turns usually last a few microseconds, less than it takes to sleep and
        // wake up. Only the next in line stays awake for its turn.
        if let Some(first) = queued
            && !(first && *crate::vm::fast::options::SPIN && waiter.poll(TURN))
        {
            waiter.park(None);
        }
        Turn {
            queue: self.queue.as_ref(),
            data: self.data.lock().unwrap_or_else(|e| e.into_inner()),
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
        let next = {
            let Some(queue) = self.queue else { return };
            let mut q = queue.lock().unwrap();
            let next = q.waiting.pop_front();
            q.busy = next.is_some();
            next
        };
        if let Some(waiter) = next {
            waiter.notify();
        }
    }
}

#[test]
fn queued_workers_precede_an_immediate_reacquisition() {
    let lock = Fair::with_fifo(Vec::new(), true);
    let owner = Arc::default();
    std::thread::scope(|scope| {
        let guard = lock.lock(&owner);
        for id in 1..=4 {
            let lock = &lock;
            scope.spawn(move || lock.lock(&Arc::default()).push(id));
            while lock.queue.as_ref().unwrap().lock().unwrap().waiting.len() < id {
                std::thread::yield_now();
            }
        }
        drop(guard);
        lock.lock(&owner).push(0);
    });
    assert_eq!(lock.into_inner(), [1, 2, 3, 4, 0]);
}
