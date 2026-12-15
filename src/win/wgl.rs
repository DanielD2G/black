use super::{Cpu, Image, System, set_error};

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod bridge;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod cgl;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
mod gl;
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub(super) use bridge::{State, exports};
#[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
mod tests;

#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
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
#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
pub(super) use unavailable::{State, exports};
