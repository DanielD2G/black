use super::{Cpu, Image, System, set_error};

#[cfg(all(
    any(target_os = "macos", target_os = "android"),
    target_arch = "aarch64"
))]
mod bridge;
#[cfg(all(
    any(target_os = "macos", target_os = "android"),
    target_arch = "aarch64"
))]
#[cfg_attr(target_os = "android", path = "wgl/egl.rs")]
mod cgl;
#[cfg(target_os = "android")]
pub(in crate::win) use cgl::Front;
#[cfg(all(
    any(target_os = "macos", target_os = "android"),
    target_arch = "aarch64"
))]
#[cfg_attr(target_os = "android", path = "wgl/gles.rs")]
mod gl;
#[cfg(any(test, target_os = "android"))]
mod levels;
#[cfg(all(
    any(target_os = "macos", target_os = "android"),
    target_arch = "aarch64"
))]
mod pixels;
#[cfg(all(
    any(target_os = "macos", target_os = "android"),
    target_arch = "aarch64"
))]
mod program;
#[cfg(all(
    any(target_os = "macos", target_os = "android"),
    target_arch = "aarch64"
))]
#[cfg_attr(not(test), allow(unused_imports))]
pub(super) use bridge::{EXTENSIONS, State, exports};
#[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
mod tests;

#[cfg(not(all(
    any(target_os = "macos", target_os = "android"),
    target_arch = "aarch64"
)))]
mod unavailable {
    use super::*;

    #[derive(Default)]
    pub(in crate::win) struct State;

    pub(in crate::win) fn exports(_: &str) -> bool {
        false
    }

    impl System {
        pub(in crate::win) fn wgl_call(&mut self, _: &str, _: &Cpu, image: &mut Image) -> u64 {
            let _ = &self.wgl;
            let _ = set_error(image, 50);
            0
        }
    }
}
#[cfg(not(all(
    any(target_os = "macos", target_os = "android"),
    target_arch = "aarch64"
)))]
pub(super) use unavailable::{State, exports};
