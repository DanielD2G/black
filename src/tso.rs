//! Memory order is a property of compiled code. Carry it into every compiler
//! job explicitly, including jobs running after the creating VM changed mode.
use std::{cell::Cell, sync::LazyLock};

static FORCED: LazyLock<Option<u8>> =
    LazyLock::new(|| match std::env::var("BLACK_TSO").as_deref() {
        Ok("0") => Some(0),
        Ok("1") => Some(1),
        Ok("full") => Some(2),
        _ => None,
    });

pub(crate) fn for_threads(multi: bool) -> u8 {
    FORCED.unwrap_or(u8::from(multi))
}

thread_local! {
    static MODE: Cell<u8> = Cell::new(for_threads(false));
}

// Ordered mode covers general-purpose scalar accesses. Vector/FP
// transfers and string copies retain their native ordering unless full
// diagnostic barriers were explicitly requested.
pub(crate) fn order_bulk() -> bool {
    mode() == 2
}

pub(crate) fn mode() -> u8 {
    MODE.get()
}

pub(crate) fn with_mode<T>(mode: u8, f: impl FnOnce() -> T) -> T {
    struct Reset(u8);
    impl Drop for Reset {
        fn drop(&mut self) {
            MODE.set(self.0);
        }
    }
    let _reset = Reset(MODE.replace(mode));
    f()
}
