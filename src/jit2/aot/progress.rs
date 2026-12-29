//! The coordinator reports batches off the guest thread. The UI can enqueue
//! these events without knowing about the cache path or executable names.
use std::{
    cell::Cell,
    sync::{LazyLock, RwLock},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AotProgress {
    Started {
        module: u64,
    },
    /// Additional continuation addresses can increase the total.
    Compiling {
        module: u64,
        processed: usize,
        total: usize,
        emitted: usize,
    },
    Ready {
        module: u64,
        regions: usize,
        cached: bool,
    },
    Failed {
        module: u64,
    },
}

type Callback = fn(AotProgress);
static CALLBACK: RwLock<Option<Callback>> = RwLock::new(None);
static LOG: LazyLock<bool> =
    LazyLock::new(|| std::env::var("BLACK_AOT_PROGRESS").as_deref() == Ok("1"));

/// Set the application progress callback. Notifications can arrive on any
/// thread. A callback must not block on the guest or on precompilation.
pub fn set_aot_progress(callback: Option<fn(AotProgress)>) {
    *CALLBACK.write().unwrap() = callback;
}

pub(super) fn report(event: AotProgress) {
    if *LOG {
        eprintln!("aot {event:?}");
    }
    let callback = *CALLBACK.read().unwrap();
    if let Some(f) = callback {
        f(event);
    }
}

// Count compiler entries on the CLI's guest thread, independently from
// publications, cache lookups and worker compilations. No emitted probes.
thread_local! {
    // Android expands const TLS into a lazy initialization shim.
    #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
    static GUEST: Cell<Option<(u64, u64)>> = const { Cell::new(None) };
}

pub(crate) fn measure_guest<T>(run: impl FnOnce() -> T) -> T {
    if !*LOG {
        return run();
    }
    let previous = GUEST.replace(Some((0, 0)));
    let result = run();
    let (n1, n2) = GUEST.replace(previous).unwrap();
    eprintln!("aot guest_n1={n1} guest_n2={n2}");
    result
}

pub(crate) fn guest_baseline() {
    if let Some((n1, n2)) = GUEST.get() {
        GUEST.set(Some((n1 + 1, n2)));
    }
}

pub(crate) fn guest_region() {
    if let Some((n1, n2)) = GUEST.get() {
        GUEST.set(Some((n1, n2 + 1)));
    }
}
