//! The thread that makes the Vulkan calls that the device writes down, see
//! native/driver12.h.
use super::Graphics;
use std::ffi::c_void;

unsafe extern "C" {
    fn black_hire_driver12(raw: *mut c_void) -> *mut c_void;
    fn black_dismiss_driver12(raw: *mut c_void);
    fn black_drive12(driver: *mut c_void) -> i32;
}

struct Ring(*mut c_void);
// One thread reads the ring and the device writes to it.
unsafe impl Send for Ring {}

impl Ring {
    fn drive(&self) -> bool {
        // The device keeps the ring until this thread has ended.
        unsafe { black_drive12(self.0) != 0 }
    }
}

#[derive(Default)]
pub(super) struct Driver(Option<std::thread::JoinHandle<()>>);

impl Graphics {
    /// Before the device records anything.
    pub(super) fn hire_driver(&mut self) {
        let ring = Ring(unsafe { black_hire_driver12(self.raw) });
        if ring.0.is_null() {
            return;
        }
        let thread = std::thread::Builder::new()
            .name("black-driver".into())
            .stack_size(4 << 20)
            .spawn(move || {
                #[cfg(target_os = "android")]
                let mut place = crate::native::affinity::Helper::new();
                while ring.drive() {
                    #[cfg(target_os = "android")]
                    place.sample();
                }
            });
        self.driver.0 = Some(thread.expect("a thread for the driver"));
    }

    /// Only the end of the device may follow.
    pub(super) fn dismiss_driver(&mut self) {
        if let Some(thread) = self.driver.0.take() {
            unsafe { black_dismiss_driver12(self.raw) };
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    /// The C sources of the device, by name.
    fn sources() -> Vec<(String, String)> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut all = Vec::new();
        for folder in ["native", "android"] {
            for entry in std::fs::read_dir(root.join(folder)).unwrap() {
                let path = entry.unwrap().path();
                if path.extension().is_some_and(|e| e == "h" || e == "c") {
                    let name = path.strip_prefix(root).unwrap().display().to_string();
                    all.push((name, std::fs::read_to_string(path).unwrap()));
                }
            }
        }
        all.sort();
        all
    }

    fn word(text: &str) -> &str {
        let end = text.find(|c: char| !c.is_ascii_alphanumeric() && c != '_');
        &text[..end.unwrap_or(text.len())]
    }

    /// Commands that the device only knows by their address go through the
    /// wrappers of driver12.h, also those that only some drivers need.
    #[test]
    fn commands_known_by_address_have_wrappers() {
        let sources = sources();
        let mut names = Vec::new();
        for (_, text) in &sources {
            for field in text.split("PFN_vkCmd").skip(1) {
                let name = field[word(field).len()..].trim_start();
                if name[word(name).len()..].starts_with(';') {
                    names.push(word(name));
                }
            }
        }
        for known in ["begin", "draw_count12", "stencil_op", "color_mask"] {
            assert!(names.contains(&known), "{known}");
        }
        let mut direct = Vec::new();
        for (file, text) in &sources {
            if file == "native/driver12.h" {
                continue;
            }
            for (i, line) in text.lines().enumerate() {
                for name in &names {
                    for call in [format!("->{name}("), format!(".{name}(")] {
                        if line.contains(&call) {
                            direct.push(format!("{file}:{} {name}", i + 1));
                        }
                    }
                }
            }
        }
        assert!(direct.is_empty(), "{direct:#?}");
    }

    /// A command that the driver gets by itself would find a buffer it never made.
    #[test]
    fn every_recorded_command_is_written_down() {
        let sources = sources();
        let own = &sources
            .iter()
            .find(|(file, _)| file == "native/driver12.h")
            .unwrap()
            .1;
        let mut missing = Vec::new();
        for (file, text) in &sources {
            for call in text.split("vkCmd").skip(1) {
                let name = word(call);
                let define = format!("#define vkCmd{name} dictate_{name}\n");
                if call[name.len()..].starts_with('(') && !own.contains(&define) {
                    missing.push(format!("{file} vkCmd{name}"));
                }
            }
        }
        assert!(missing.is_empty(), "{missing:#?}");
    }

    /// The driver does not know a fence or a pool that is still in the ring, so
    /// nobody asks for them past it.
    #[test]
    fn submissions_and_fences_go_by_the_ring() {
        let mut direct = Vec::new();
        for (file, text) in sources() {
            for (name, allowed) in [
                ("vkQueueSubmit", &["native/driver12.h"][..]),
                ("vkGetFenceStatus", &["native/driver12.h"]),
                (
                    "vkWaitForFences",
                    &["native/driver12.h", "android/present_sync.h"],
                ),
            ] {
                let calls = text.matches(&format!("{name}(")).count();
                if calls != 0 && !allowed.contains(&file.as_str()) {
                    direct.push(format!("{file} {name} {calls}"));
                }
            }
        }
        assert!(direct.is_empty(), "{direct:#?}");
    }
}
