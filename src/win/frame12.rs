//! The host side of a D3D12 frame recording. BLACK_FRAME12 names a directory
//! with frame12.dll, a guest library that wraps the COM tables of the device
//! and writes what the program asks of it. The library cannot write large
//! files by itself, so this gives it a channel into that directory.
//! docs/frame12.md
use super::*;
use std::fs::File;
use std::io::Write;
use std::path::PathBuf;

pub(super) const LIBRARY: &str = "frame12.dll";
// The last one is the image that a repetition gives back.
const FILES: [&str; 6] = [
    "blobs.bin",
    "events.bin",
    "data.bin",
    "frame.bin",
    "report.bin",
    "again.bin",
];

fn named(variable: &str) -> Option<PathBuf> {
    std::env::var_os(variable)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

pub(super) fn folder() -> Option<&'static PathBuf> {
    static DIR: std::sync::LazyLock<Option<PathBuf>> =
        std::sync::LazyLock::new(|| named("BLACK_FRAME12"));
    DIR.as_ref()
}

/// Where the channel writes. A repetition records nothing, so it names its
/// folder with another variable.
fn output() -> Option<&'static PathBuf> {
    static DIR: std::sync::LazyLock<Option<PathBuf>> =
        std::sync::LazyLock::new(|| named("BLACK_FRAME12").or_else(|| named("BLACK_FRAME12_OUT")));
    DIR.as_ref()
}

#[derive(Default)]
pub(super) struct Channel {
    files: [Option<(File, u64)>; FILES.len()],
    presents: u64,
}

impl Channel {
    /// Which present starts a recording: a number, `all`, or none to wait for
    /// a file called `go`.
    fn schedule() -> u64 {
        match std::env::var("BLACK_FRAME12_AT").as_deref() {
            Ok("all") => u64::MAX,
            Ok(n) => n.parse().unwrap_or(0),
            Err(_) => 0,
        }
    }

    fn due(&mut self) -> bool {
        self.presents += 1;
        match Self::schedule() {
            0 => folder().is_some_and(|dir| std::fs::remove_file(dir.join("go")).is_ok()),
            at => at == self.presents,
        }
    }

    fn append(&mut self, index: usize, bytes: &[u8]) -> Result<u64> {
        let dir = output().ok_or("no D3D12 frame directory")?;
        let slot = self.files.get_mut(index).ok_or("D3D12 frame file")?;
        if slot.is_none() {
            let file = File::create(dir.join(FILES[index]))
                .map_err(|e| format!("D3D12 frame file {}: {e}", FILES[index]))?;
            *slot = Some((file, 0));
        }
        let (file, len) = slot.as_mut().unwrap();
        file.write_all(bytes)
            .map_err(|e| format!("D3D12 frame write: {e}"))?;
        let start = *len;
        *len += bytes.len() as u64;
        Ok(start)
    }
}

impl System {
    pub(super) fn frame_call12(&mut self, cpu: &Cpu, image: &Image) -> Result<u64> {
        let [op, a, b, c] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        Ok(match op {
            _ if output().is_none() => u64::MAX,
            0 => u64::from(self.frame12.due()),
            1 => {
                let start = image.offset(b, c as usize)?;
                self.frame12
                    .append(a as usize, &image.mem[start..start + c as usize])?
            }
            2 => Channel::schedule(),
            // A recording that is complete can be moved away while the program runs.
            3 => {
                self.frame12.files[1..].fill_with(|| None);
                0
            }
            _ => u64::MAX,
        })
    }

    /// Sends the creation of the device through the library that records it.
    pub(super) fn wrap_device12(
        &mut self,
        image: &mut Image,
        ret: u64,
        trace: bool,
    ) -> Result<bool> {
        if folder().is_none()
            || self
                .libraries
                .at(ret)
                .is_some_and(|lib| lib.name == LIBRARY)
        {
            return Ok(false);
        }
        if self.guest_import(image, LIBRARY, "D3D12CreateDevice", trace)? {
            return Ok(true);
        }
        Err(format!("{LIBRARY} is missing from BLACK_FRAME12"))
    }
}
