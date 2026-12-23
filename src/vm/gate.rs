//! Keeps the program's memory in place while a thread of Black's own reads it.
//! Threads that run translated code stop for the same changes, see `stop`.
use crate::vm::fast::Context;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

#[derive(Default)]
pub(crate) struct Gate {
    closed: AtomicBool,
    inside: AtomicU32,
    ended: AtomicBool,
    guest: Mutex<Context>,
    opened: Condvar,
}

/// The memory map stays as it is while this lives.
pub(crate) struct Inside<'a>(&'a Gate);

impl Drop for Inside<'_> {
    fn drop(&mut self) {
        self.0.inside.fetch_sub(1, Ordering::Release);
    }
}

impl Gate {
    fn guest(&self) -> MutexGuard<'_, Context> {
        self.guest.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Only the holder of the world lock closes the gate, and `open` follows
    /// before the lock changes hands.
    pub(crate) fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        while self.inside.load(Ordering::SeqCst) != 0 {
            std::thread::yield_now();
        }
    }

    pub(crate) fn open(&self, view: impl FnOnce() -> Context) {
        if self.closed.load(Ordering::Relaxed) {
            self.show(view());
        }
    }

    /// Replaces the view of memory, which must not be in use.
    pub(crate) fn show(&self, view: Context) {
        let mut guest = self.guest();
        *guest = view;
        self.closed.store(false, Ordering::SeqCst);
        self.opened.notify_all();
    }

    pub(crate) fn ended(&self) -> bool {
        self.ended.load(Ordering::Acquire)
    }

    /// Another run of the program starts.
    pub(crate) fn begin(&self) {
        self.ended.store(false, Ordering::Release);
    }

    /// Someone wants to change the memory map, so leave soon.
    #[inline]
    pub(crate) fn closing(&self) -> bool {
        self.closed.load(Ordering::Relaxed)
    }

    /// Waits until the memory map is settled. None once the program ended.
    pub(crate) fn enter(&self) -> Option<(Inside<'_>, Context)> {
        loop {
            if self.ended.load(Ordering::Acquire) {
                return None;
            }
            self.inside.fetch_add(1, Ordering::SeqCst);
            let inside = Inside(self);
            if !self.closed.load(Ordering::SeqCst) {
                let view = self.guest().clone();
                return Some((inside, view));
            }
            drop(inside);
            let guest = self.guest();
            let _guest = self
                .opened
                .wait_while(guest, |_| {
                    self.closed.load(Ordering::SeqCst) && !self.ended.load(Ordering::Acquire)
                })
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    pub(crate) fn end(&self) {
        let _guest = self.guest();
        self.ended.store(true, Ordering::Release);
        self.opened.notify_all();
    }
}

#[test]
fn a_closed_gate_waits_for_the_reader_and_holds_the_next_one() {
    use std::time::Duration;
    let (gate, step) = (Gate::default(), AtomicU32::new(0));
    std::thread::scope(|scope| {
        let (inside, _) = gate.enter().unwrap();
        scope.spawn(|| {
            while !gate.closing() {
                std::thread::yield_now();
            }
            assert_eq!(step.swap(1, Ordering::SeqCst), 0);
            drop(inside);
            assert!(gate.enter().is_some());
            assert_eq!(step.load(Ordering::SeqCst), 2);
            drop(gate.enter());
        });
        gate.close();
        assert_eq!(step.load(Ordering::SeqCst), 1);
        std::thread::sleep(Duration::from_millis(5));
        step.store(2, Ordering::SeqCst);
        gate.open(Context::default);
    });
    gate.close();
    std::thread::scope(|scope| {
        scope.spawn(|| assert!(gate.enter().is_none()));
        gate.end();
    });
}

#[test]
fn a_closed_gate_waits_for_every_reader() {
    let gate = Gate::default();
    let (first, _) = gate.enter().unwrap();
    let (second, _) = gate.enter().unwrap();
    drop(first);
    std::thread::scope(|scope| {
        let close = scope.spawn(|| gate.close());
        while !gate.closing() {
            std::thread::yield_now();
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
        assert!(!close.is_finished());
        drop(second);
    });
}
