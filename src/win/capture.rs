use std::ffi::c_void;
use std::{fs::OpenOptions, io::Write, os::unix::fs::OpenOptionsExt, path::PathBuf};

const WIDTH: usize = 320;
const HEIGHT: usize = 180;

unsafe extern "C" {
    fn black_gpu_capture_staging(gpu: *mut c_void, width: *mut u32, height: *mut u32) -> i32;
    fn black_gpu_capture_request(gpu: *mut c_void) -> i32;
    fn black_gpu_frame12(gpu: *mut c_void, w: u32, h: u32, bgra: *mut i32) -> *const u8;
}

fn selected(frame: u32) -> bool {
    matches!(
        frame,
        1 | 2
            | 4
            | 8
            | 16
            | 32
            | 64
            | 512
            | 2048
            | 4096
            | 6144
            | 6912
            | 7168
            | 8192
            | 10240
            | 12288
            | 16384
            | 20480
            | 24576
            | 28672
            | 32768
            | 49152
            | 65536
    )
}

#[derive(Default)]
pub(super) struct Counts {
    pub(super) draws: usize,
    pub(super) clears: usize,
    pub(super) surface_draws: usize,
    pub(super) dispatches: usize,
}

pub(super) struct Capture {
    api: &'static str,
    full: bool,
    dir: PathBuf,
    width: u32,
    height: u32,
    counts: Counts,
    pending: Option<(u32, Counts)>,
    rgb: Vec<u8>,
}

impl Capture {
    pub(super) fn open(
        api: &'static str,
        raw: *mut c_void,
        mut width: u32,
        mut height: u32,
    ) -> Option<Box<Self>> {
        let full = std::env::var_os("BLACK_LAB_CAPTURE").is_some();
        let path = std::env::var_os(if full {
            "BLACK_LAB_CAPTURE"
        } else {
            "BLACK_FRAME_DIR"
        })
        .filter(|s| !s.is_empty())?;
        let dir = PathBuf::from(path);
        if !dir.is_dir() || unsafe { black_gpu_capture_staging(raw, &mut width, &mut height) } != 0
        {
            eprintln!("compat {api} capture unavailable");
            return None;
        }
        Some(Box::new(Self {
            api,
            full,
            dir,
            width,
            height,
            counts: Counts::default(),
            pending: None,
            rgb: vec![0; WIDTH * HEIGHT * 3],
        }))
    }

    pub(super) fn record(&mut self, frame: u32) -> Option<&mut Counts> {
        selected(frame).then_some(&mut self.counts)
    }

    pub(super) fn submit(&mut self, raw: *mut c_void, frame: u32) -> i32 {
        if self.full || selected(frame) {
            let status = unsafe { black_gpu_capture_request(raw) };
            if status != 0 {
                return status;
            }
            self.pending = Some((frame, std::mem::take(&mut self.counts)));
        }
        0
    }

    /// This frame was submitted, but more is drawn on it before it is shown.
    pub(super) fn withdraw(&mut self, frame: u32) {
        if let Some((_, counts)) = self.pending.take() {
            self.counts = counts;
        } else if self.full {
            // Its first image was already saved.
            let _ = std::fs::remove_file(self.dir.join(format!("frame-{frame}.rgba")));
        }
    }

    pub(super) fn completed(&mut self, raw: *mut c_void) {
        // The existing queue fence can complete on either side of Present.
        let Some((frame, counts)) = self.pending.take() else {
            return;
        };
        let api = self.api;
        let mut bgra = 0;
        let ptr = unsafe { black_gpu_frame12(raw, self.width, self.height, &mut bgra) };
        if ptr.is_null() {
            eprintln!("compat {api} capture frame={frame} unavailable");
            return;
        }
        // The submission fence is complete. Borrow the checked mapping only
        // until sampling finishes, before the next image can be submitted.
        let w = self.width as usize;
        let h = self.height as usize;
        let pixels = unsafe { std::slice::from_raw_parts(ptr, w * h * 4) };
        if self.full {
            let path = self.dir.join(format!("frame-{frame}.rgba"));
            let result = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(path)
                .and_then(|mut file| {
                    if bgra == 0 {
                        return file.write_all(pixels);
                    }
                    self.rgb.clear();
                    for &[b, g, r, a] in pixels.as_chunks::<4>().0 {
                        self.rgb.extend_from_slice(&[r, g, b, a]);
                    }
                    file.write_all(&self.rgb)
                });
            if let Err(e) = result {
                eprintln!("compat {api} capture frame={frame} error={:?}", e.kind());
            }
            return;
        }
        thumbnail(pixels, w, h, bgra != 0, &mut self.rgb);
        let pixels = self.rgb.as_chunks::<3>().0;
        let nonblack = pixels.iter().filter(|&&p| p != [0; 3]).count();
        let varied = pixels.iter().any(|&p| p != pixels[0]);
        if api == "D3D12" {
            eprintln!(
                "compat {api} capture frame={frame} draws={} clears={} surface_draws={} dispatches={} nonblack={nonblack} varied={varied}",
                counts.draws, counts.clears, counts.surface_draws, counts.dispatches
            );
        } else {
            eprintln!("compat {api} capture frame={frame} nonblack={nonblack} varied={varied}");
        }
        let path = self.dir.join(format!("frame-{frame}.rgb"));
        if let Err(e) = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .and_then(|mut f| f.write_all(&self.rgb))
        {
            eprintln!("compat {api} capture frame={frame} error={:?}", e.kind());
        }
    }
}

fn thumbnail(pixels: &[u8], w: usize, h: usize, bgra: bool, rgb: &mut [u8]) {
    let red = usize::from(bgra) * 2;
    let columns: [usize; WIDTH] = std::array::from_fn(|x| ((2 * x + 1) * w / (2 * WIDTH)) * 4);
    for (y, row) in rgb
        .as_chunks_mut::<{ WIDTH * 3 }>()
        .0
        .iter_mut()
        .enumerate()
    {
        let src = ((2 * y + 1) * h / (2 * HEIGHT)) * w * 4;
        for (px, &col) in row.as_chunks_mut::<3>().0.iter_mut().zip(&columns) {
            let p = &pixels[src + col..][..4];
            *px = [p[red], p[1], p[2 - red]];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_and_pixel_centers() {
        assert_eq!(
            (0..=65537).filter(|&n| selected(n)).collect::<Vec<_>>(),
            [
                1, 2, 4, 8, 16, 32, 64, 512, 2048, 4096, 6144, 6912, 7168, 8192, 10240, 12288,
                16384, 20480, 24576, 28672, 32768, 49152, 65536
            ]
        );
        let mut rgb = vec![0; WIDTH * HEIGHT * 3];
        let mut rgba = vec![0; WIDTH * HEIGHT * 16];
        for (i, px) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            *px = [(i % (WIDTH * 2)) as u8, (i / (WIDTH * 2)) as u8, 17, 255];
        }
        thumbnail(&rgba, WIDTH * 2, HEIGHT * 2, false, &mut rgb);
        assert_eq!(&rgb[..6], &[1, 1, 17, 3, 1, 17]);
        assert_eq!(&rgb[rgb.len() - 3..], &[127, 103, 17]);
        thumbnail(&[1, 2, 3, 4], 1, 1, true, &mut rgb);
        assert!(rgb.as_chunks::<3>().0.iter().all(|p| *p == [3, 2, 1]));
    }
}
