//! Optional one-shot cancellation for hosts embedding a serial VM. Pin a
//! running flight's interrupt word only until it returns to the dispatcher.
use super::Vm;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct State {
    requested: AtomicBool,
    running: Mutex<usize>,
}

#[derive(Clone)]
pub struct Cancellation(Arc<State>);

impl Vm<'_> {
    /// Requesting this handle enables cancellation on serial native flights.
    /// No per-iteration work is added to a translated loop.
    pub fn cancellation(&mut self) -> Cancellation {
        self.cancel
            .get_or_insert_with(|| Cancellation(Arc::default()))
            .clone()
    }
}

impl Cancellation {
    pub fn request(&self) {
        let running = self.0.running.lock().unwrap();
        self.0.requested.store(true, Ordering::Release);
        if *running != 0 {
            // SAFETY: the dispatch thread cannot retire the pinned CPU
            // before unregistering it under this same lock.
            unsafe { &*(*running as *const AtomicU32) }.store(1, Ordering::Release);
        }
    }

    pub(super) fn requested(&self) -> bool {
        self.0.requested.load(Ordering::Acquire)
    }

    /// The CPU owning word stays pinned until the returned guard drops.
    pub(super) unsafe fn register(&self, word: *mut AtomicU32) -> Flight<'_> {
        let mut running = self.0.running.lock().unwrap();
        *running = word as usize;
        // A request could have arrived between dispatch and registration.
        if self.requested() {
            unsafe { &*word }.store(1, Ordering::Release);
        }
        Flight(self)
    }
}

pub(super) struct Flight<'a>(&'a Cancellation);
impl Drop for Flight<'_> {
    fn drop(&mut self) {
        *self.0.0.running.lock().unwrap() = 0;
    }
}

#[test]
fn interrupt_serial_guest_and_retire_handle() {
    let mut v = crate::tests::vm(&[0xeb, 0xfe]);
    v.limit = u64::MAX;
    v.tier2 = Some(Box::new(crate::jit2::flow::Flow::new(0)));
    let stop = v.cancellation();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let start = std::time::Instant::now();
            while *stop.0.running.lock().unwrap() == 0 && start.elapsed().as_secs() < 5 {
                std::thread::yield_now();
            }
            stop.request();
        });
        assert_eq!(v.run().unwrap_err(), "guest cancelled");
    });
    assert_eq!(*stop.0.running.lock().unwrap(), 0);
    drop(v);
    stop.request();
}
