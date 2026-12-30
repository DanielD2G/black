//! Keeps the program's memory in place while a thread of Black's own reads it.
//! Threads that run translated code stop for the same changes, see `stop`.
use crate::vm::fast::Context;
#[cfg(target_os = "macos")]
use crate::win::sync::Parker;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(crate) struct Gate {
    closed: AtomicBool,
    inside: AtomicU32,
    #[cfg(target_os = "macos")]
    drained: Parker,
    ended: AtomicBool,
    evictions: AtomicU32,
    // Who waits for a turn, and who has one and does not know it yet.
    claims: AtomicU32,
    granted: AtomicU32,
    guest: Mutex<Context>,
    opened: Condvar,
}

/// The memory map stays as it is while this lives.
pub(crate) struct Inside<'a>(&'a Gate);

impl Drop for Inside<'_> {
    fn drop(&mut self) {
        #[cfg(not(target_os = "macos"))]
        self.0.inside.fetch_sub(1, Ordering::Release);

        // Pair with close's store then load. Either it sees the final
        // decrement or this reader sees the closure and leaves a token.
        #[cfg(target_os = "macos")]
        if self.0.inside.fetch_sub(1, Ordering::SeqCst) == 1 && self.0.closed.load(Ordering::SeqCst)
        {
            self.0.drained.notify();
        }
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
        #[cfg(not(target_os = "macos"))]
        while self.inside.load(Ordering::SeqCst) != 0 {
            std::thread::yield_now();
        }
        #[cfg(target_os = "macos")]
        if self.inside.load(Ordering::SeqCst) != 0 {
            self.wait_for_readers();
        }
    }

    #[cfg(target_os = "macos")]
    #[cold]
    fn wait_for_readers(&self) {
        // A reader may already be leaving. Avoid a kernel round trip then.
        for _ in 0..384 {
            std::hint::spin_loop();
            if self.inside.load(Ordering::SeqCst) == 0 {
                return;
            }
        }
        // The sole closer holds the world lock. A token can be left over
        // from an earlier close, so only the reader count permits progress.
        while self.inside.load(Ordering::SeqCst) != 0 {
            self.drained.park(None);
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
        let turns = self.claims.swap(0, Ordering::Relaxed);
        self.granted.fetch_add(turns, Ordering::Relaxed);
        self.inside.fetch_add(turns, Ordering::SeqCst);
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

    /// Like `enter`, for those with much to do in small pieces. `enter` misses the
    /// moments that the gate is open if others close it again and again. Here they
    /// wait until this one has been inside.
    pub(crate) fn take_turn(&self) -> Option<(Inside<'_>, Context)> {
        loop {
            if self.ended.load(Ordering::Acquire) {
                return None;
            }
            self.inside.fetch_add(1, Ordering::SeqCst);
            let inside = Inside(self);
            let guest = self.guest();
            if !self.closed.load(Ordering::SeqCst) {
                return Some((inside, guest.clone()));
            }
            drop(inside);
            // It only opens with the lock on `guest`.
            self.claims.fetch_add(1, Ordering::Relaxed);
            drop(guest);
            let waiting =
                || self.granted.load(Ordering::Relaxed) == 0 && !self.ended.load(Ordering::Acquire);
            // Whoever closes the gate next waits for this thread, so it is better not
            // asleep when its turn comes.
            let since = Instant::now();
            while waiting() && since.elapsed() < Duration::from_micros(100) {
                std::hint::spin_loop();
            }
            let guest = self
                .opened
                .wait_while(self.guest(), |_| waiting())
                .unwrap_or_else(PoisonError::into_inner);
            if self.granted.load(Ordering::Relaxed) != 0 {
                self.granted.fetch_sub(1, Ordering::Relaxed);
                return Some((Inside(self), guest.clone()));
            }
            self.claims.fetch_sub(1, Ordering::Relaxed);
        }
    }

    /// A thread of the program was ended from outside. A job that it had under way
    /// may not go on with memory that belongs to others from now on.
    pub(crate) fn evict(&self) {
        self.evictions.fetch_add(1, Ordering::SeqCst);
        self.close();
    }

    pub(crate) fn evictions(&self) -> u32 {
        self.evictions.load(Ordering::SeqCst)
    }

    pub(crate) fn end(&self) {
        let _guest = self.guest();
        self.ended.store(true, Ordering::Release);
        self.opened.notify_all();
    }
}

#[test]
fn a_closed_gate_waits_for_the_reader_and_holds_the_next_one() {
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
fn a_reader_that_waited_has_its_turn_before_the_gate_closes_again() {
    let (gate, turns) = (Gate::default(), AtomicU32::new(0));
    std::thread::scope(|scope| {
        gate.close();
        let reader = scope.spawn(|| {
            while let Some(_inside) = gate.take_turn() {
                turns.fetch_add(1, Ordering::SeqCst);
            }
        });
        for turn in 1..100 {
            while gate.claims.load(Ordering::SeqCst) == 0 {
                std::thread::yield_now();
            }
            let before = turns.load(Ordering::SeqCst);
            gate.open(Context::default);
            gate.close();
            assert!(turns.load(Ordering::SeqCst) > before, "{turn}");
        }
        gate.end();
        reader.join().unwrap();
        assert_eq!(gate.claims.load(Ordering::SeqCst), 0);
        assert_eq!(gate.granted.load(Ordering::SeqCst), 0);
        assert_eq!(gate.inside.load(Ordering::SeqCst), 0);
    });
}

#[test]
fn a_closed_gate_waits_for_every_reader() {
    let gate = Gate::default();
    let (first, _) = gate.enter().unwrap();
    let (second, _) = gate.enter().unwrap();
    drop(first);
    // A delayed signal from the previous close must not release this one.
    #[cfg(target_os = "macos")]
    gate.drained.notify();
    std::thread::scope(|scope| {
        let close = scope.spawn(|| gate.close());
        while !gate.closing() {
            std::thread::yield_now();
        }
        std::thread::sleep(Duration::from_millis(2));
        assert!(!close.is_finished());
        drop(second);
    });
}
