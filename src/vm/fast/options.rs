//! Select fast paths once, before binding import handlers. All workers in a
//! process must agree on the site hash used by emitted code and by the binder.
use std::sync::LazyLock;

fn enabled(key: &str) -> bool {
    std::env::var_os(key).is_none_or(|value| value != "0")
}

pub(crate) static CV: LazyLock<bool> = LazyLock::new(|| enabled("BLACK_FAST_CV"));
pub(crate) static WAITS: LazyLock<bool> = LazyLock::new(|| enabled("BLACK_FAST_WAITS"));
pub(crate) static ALIGNED: LazyLock<bool> = LazyLock::new(|| enabled("BLACK_FAST_ALIGNED"));
pub(crate) static AUDIO: LazyLock<bool> = LazyLock::new(|| enabled("BLACK_AUDIO_DIRECT"));
pub(crate) static ALARM: LazyLock<bool> = LazyLock::new(|| enabled("BLACK_AUDIO_ALARM"));
pub(crate) static MATH: LazyLock<bool> = LazyLock::new(|| enabled("BLACK_FAST_MATH"));
pub(crate) static SITES: LazyLock<bool> = LazyLock::new(|| enabled("BLACK_FAST_SITES"));
pub(crate) static FIFO: LazyLock<bool> =
    LazyLock::new(|| std::env::var_os("BLACK_WORLD_FIFO").is_some_and(|value| value == "1"));
pub(crate) static SPIN: LazyLock<bool> = LazyLock::new(|| enabled("BLACK_WORLD_SPIN"));
pub(crate) static REGISTRY: LazyLock<bool> = LazyLock::new(|| enabled("BLACK_FAST_REGISTRY"));
pub(crate) static STRSTR: LazyLock<bool> = LazyLock::new(|| enabled("BLACK_FAST_STRSTR"));
pub(crate) static SETJMP: LazyLock<bool> = LazyLock::new(|| enabled("BLACK_FAST_SETJMP"));
pub(crate) static SITE_PAIRS: LazyLock<bool> = LazyLock::new(|| enabled("BLACK_FAST_SITE_PAIRS"));
pub(crate) static CURSOR: LazyLock<bool> = LazyLock::new(|| enabled("BLACK_FAST_CURSOR"));
pub(crate) static PARSE: LazyLock<bool> = LazyLock::new(|| enabled("BLACK_FAST_PARSE"));
pub(crate) static OBJECTS: LazyLock<bool> = LazyLock::new(|| enabled("BLACK_FAST_OBJECTS"));
pub(crate) static GLANCES: LazyLock<bool> = LazyLock::new(|| enabled("BLACK_FAST_GLANCES"));
pub(crate) static POLL: LazyLock<bool> = LazyLock::new(|| enabled("BLACK_FAST_POLL"));
pub(crate) static ADDRESS: LazyLock<bool> = LazyLock::new(|| enabled("BLACK_FAST_ADDRESS"));
pub(crate) static BACKTRACE: LazyLock<bool> = LazyLock::new(|| enabled("BLACK_FAST_BACKTRACE"));
pub(crate) static SHARED_FILES: LazyLock<bool> =
    LazyLock::new(|| enabled("BLACK_FAST_SHARED_FILES"));
pub(crate) static ATTRIBUTES: LazyLock<bool> = LazyLock::new(|| enabled("BLACK_FAST_ATTRIBUTES"));
