// Bionic's emulated Rust TLS may allocate and lock. Use it only on normal
// entry. The signal path needs pthread_self and lock-free loads only.
use super::{Frame, Stack};
use std::cell::OnceCell;
use std::ptr;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicPtr, AtomicU32, AtomicUsize, Ordering::*};

pub(super) struct Slot {
    owner: AtomicUsize,
    pub active: AtomicPtr<Frame>,
    pub tid: AtomicU32,
    #[cfg(any(test, all(target_os = "android", feature = "apk")))]
    pub observed: AtomicUsize,
}

// Slabs never move or disappear under a reader. Reuse slots on pthread exit.
// Only a normal entry may allocate another slab.
struct Slab {
    slots: [Slot; 128],
    next: OnceLock<Box<Slab>>,
}

impl Slab {
    const fn new() -> Self {
        Self {
            slots: [const {
                Slot {
                    owner: AtomicUsize::new(0),
                    active: AtomicPtr::new(ptr::null_mut()),
                    tid: AtomicU32::new(0),
                    #[cfg(any(test, all(target_os = "android", feature = "apk")))]
                    observed: AtomicUsize::new(0),
                }
            }; 128],
            next: OnceLock::new(),
        }
    }

    fn find(&'static self, owner: usize, claim: bool) -> Option<&'static Slot> {
        let start = (owner >> 12 ^ owner >> 20) % self.slots.len();
        let mut slab = self;
        loop {
            let slots = &slab.slots;
            if let Some(slot) = slots[start..].iter().chain(&slots[..start]).find(|s| {
                if claim {
                    s.owner.compare_exchange(0, owner, AcqRel, Relaxed).is_ok()
                } else {
                    s.owner.load(Acquire) == owner
                }
            }) {
                return Some(slot);
            }
            slab = if claim {
                slab.next.get_or_init(|| Box::new(Self::new()))
            } else {
                slab.next.get()?
            };
        }
    }
}

static SLOTS: Slab = Slab::new();

struct Thread {
    slot: &'static Slot,
    _stack: Option<Stack>,
}

thread_local! {
    static THREAD: OnceCell<Thread> = const { OnceCell::new() };
}

pub(super) fn interrupted() -> Option<&'static Slot> {
    let owner = unsafe { libc::pthread_self() } as usize;
    SLOTS.find(owner, false)
}

pub(super) fn current() -> &'static Slot {
    THREAD.with(|thread| {
        thread
            .get_or_init(|| {
                let stack = Stack::install();
                let owner = unsafe { libc::pthread_self() } as usize;
                let slot = SLOTS.find(owner, true).unwrap();
                Thread {
                    slot,
                    _stack: stack,
                }
            })
            .slot
    })
}

impl Drop for Thread {
    fn drop(&mut self) {
        self.slot.active.store(ptr::null_mut(), Release);
        self.slot.tid.store(0, Relaxed);
        self.slot.owner.store(0, Release);
    }
}
