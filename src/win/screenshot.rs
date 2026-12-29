//! The screenshots that a game asks Steam for. There is no overlay to take them, so Black copies
//! the next frame that the game presents and writes it as a PNG. Until a game asks, a present
//! costs one load.
#![cfg_attr(not(black_steam), allow(dead_code))]
use std::ffi::{c_int, c_ulong, c_void};
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};

const IDLE: u8 = 0;
const WANTED: u8 = 1;
const COPIED: u8 = 2;
/// Presents to wait for a frame that can be copied and for its copy.
const PATIENCE: u32 = 120;

static STATE: AtomicU8 = AtomicU8::new(IDLE);
static ORDER: Mutex<Order> = Mutex::new(Order::new());
static READY: AtomicBool = AtomicBool::new(false);
static DONE: Mutex<Vec<Shot>> = Mutex::new(Vec::new());

struct Order {
    app: u32,
    size: [u32; 2],
    presents: u32,
}

impl Order {
    const fn new() -> Self {
        Self {
            app: 0,
            size: [0; 2],
            presents: 0,
        }
    }
}

/// A finished screenshot. Without `rgb` the frame could not be read.
pub(super) struct Shot {
    pub(super) size: [u32; 2],
    pub(super) rgb: Vec<u8>,
    pub(super) file: Option<PathBuf>,
}

unsafe extern "C" {
    fn black_gpu_capture_staging(gpu: *mut c_void, width: *mut u32, height: *mut u32) -> i32;
    fn black_gpu_capture_request(gpu: *mut c_void) -> i32;
    fn black_gpu_frame12(gpu: *mut c_void, w: u32, h: u32, bgra: *mut i32) -> *const u8;
}

#[link(name = "z")]
unsafe extern "C" {
    fn compressBound(size: c_ulong) -> c_ulong;
    fn compress2(
        out: *mut u8,
        out_size: *mut c_ulong,
        data: *const u8,
        size: c_ulong,
        level: c_int,
    ) -> c_int;
    fn crc32(crc: c_ulong, data: *const u8, size: u32) -> c_ulong;
}

/// Take the next frame. While one is on its way, another request is part of it.
pub(super) fn request(app: u32) {
    let mut order = ORDER.lock().unwrap_or_else(|e| e.into_inner());
    if STATE.load(Relaxed) == IDLE {
        *order = Order {
            app,
            ..Order::new()
        };
        STATE.store(WANTED, Relaxed);
    }
}

/// Called before each frame is submitted. True while a screenshot owns the readback buffer.
pub(super) fn present(gpu: *mut c_void) -> bool {
    STATE.load(Relaxed) != IDLE && advance(gpu)
}

#[cold]
fn advance(gpu: *mut c_void) -> bool {
    let mut order = ORDER.lock().unwrap_or_else(|e| e.into_inner());
    let [mut width, mut height] = order.size;
    order.presents += 1;
    if STATE.load(Relaxed) == WANTED {
        // Both calls fail without harm on a frame where the game drew nothing.
        let ready = unsafe {
            black_gpu_capture_staging(gpu, &mut width, &mut height) == 0
                && black_gpu_capture_request(gpu) == 0
        };
        if ready {
            order.size = [width, height];
            STATE.store(COPIED, Relaxed);
            return true;
        }
    } else {
        let mut bgra = 0;
        let pixels = unsafe { black_gpu_frame12(gpu, width, height, &mut bgra) };
        if !pixels.is_null() {
            let len = width as usize * height as usize * 4;
            // The GPU may write there again after this present.
            let pixels = unsafe { std::slice::from_raw_parts(pixels, len) }.to_vec();
            let (app, size) = (order.app, order.size);
            STATE.store(IDLE, Relaxed);
            let work = move || finish(save(app, size, &pixels, bgra != 0));
            if let Err(error) = std::thread::Builder::new().spawn(work) {
                eprintln!("screenshot not saved: {:?}", error.kind());
                finish(failed(size));
            }
            return false;
        }
    }
    if order.presents >= PATIENCE {
        eprintln!("screenshot not saved: the frame cannot be read");
        STATE.store(IDLE, Relaxed);
        finish(failed(order.size));
    }
    STATE.load(Relaxed) == COPIED
}

fn failed(size: [u32; 2]) -> Shot {
    Shot {
        size,
        rgb: Vec::new(),
        file: None,
    }
}

fn finish(shot: Shot) {
    let mut done = DONE.lock().unwrap_or_else(|e| e.into_inner());
    // A game that never asks for the events of Steam does not collect them.
    if done.len() == 4 {
        done.remove(0);
    }
    done.push(shot);
    READY.store(true, Relaxed);
}

/// The screenshots finished since the last call.
pub(super) fn take() -> Vec<Shot> {
    if !READY.load(Relaxed) {
        return Vec::new();
    }
    let mut done = DONE.lock().unwrap_or_else(|e| e.into_inner());
    READY.store(false, Relaxed);
    std::mem::take(&mut done)
}

fn folder() -> Option<PathBuf> {
    let path = |name| std::env::var_os(name).filter(|v| !v.is_empty());
    match path("BLACK_SCREENSHOT_DIR") {
        Some(folder) => Some(folder.into()),
        None => Some(PathBuf::from(path("BLACK_SAVE_DIR")?).join("screenshots")),
    }
}

fn save(app: u32, size: [u32; 2], pixels: &[u8], bgra: bool) -> Shot {
    let mut rgb = Vec::with_capacity(pixels.len() / 4 * 3);
    for &[a, g, b, _] in pixels.as_chunks::<4>().0 {
        rgb.extend_from_slice(&if bgra { [b, g, a] } else { [a, g, b] });
    }
    let file = folder().and_then(|folder| match store(&folder, app, size, &rgb) {
        Ok(file) => Some(file),
        Err(error) => {
            eprintln!("screenshot not saved: {:?}", error.kind());
            None
        }
    });
    Shot { size, rgb, file }
}

fn store(folder: &Path, app: u32, size: [u32; 2], rgb: &[u8]) -> io::Result<PathBuf> {
    std::fs::create_dir_all(folder)?;
    let mut time = unsafe { std::mem::zeroed::<libc::tm>() };
    unsafe { libc::localtime_r(&libc::time(std::ptr::null_mut()), &mut time) };
    let stamp = format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        time.tm_year + 1900,
        time.tm_mon + 1,
        time.tm_mday,
        time.tm_hour,
        time.tm_min,
        time.tm_sec
    );
    let data = png(size, rgb).ok_or(io::ErrorKind::InvalidData)?;
    let mut number = 1;
    loop {
        let path = folder.join(format!("{app}_{stamp}_{number}.png"));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                if let Err(error) = file.write_all(&data) {
                    let _ = std::fs::remove_file(&path);
                    return Err(error);
                }
                eprintln!("screenshot saved {app}_{stamp}_{number}.png");
                return Ok(path);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists && number < 100 => {
                number += 1;
            }
            Err(error) => return Err(error),
        }
    }
}

fn png([width, height]: [u32; 2], rgb: &[u8]) -> Option<Vec<u8>> {
    let stride = width as usize * 3;
    if stride == 0 || height == 0 || rgb.len() != stride * height as usize {
        return None;
    }
    // Each row starts with its filter. Sub stores the difference with the pixel at the left.
    let mut rows = Vec::with_capacity(rgb.len() + height as usize);
    for row in rgb.chunks_exact(stride) {
        rows.push(1);
        rows.extend_from_slice(&row[..3]);
        rows.extend(
            row[3..]
                .iter()
                .zip(row)
                .map(|(now, left)| now.wrapping_sub(*left)),
        );
    }
    let mut size = unsafe { compressBound(rows.len() as c_ulong) };
    let mut packed = vec![0; size as usize];
    let status = unsafe {
        compress2(
            packed.as_mut_ptr(),
            &mut size,
            rows.as_ptr(),
            rows.len() as c_ulong,
            4,
        )
    };
    if status != 0 {
        return None;
    }
    packed.truncate(size as usize);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = [width.to_be_bytes(), height.to_be_bytes()].concat();
    header.extend_from_slice(&[8, 2, 0, 0, 0]);
    for (kind, data) in [(b"IHDR", &header), (b"IDAT", &packed), (b"IEND", &vec![])] {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        let check = unsafe { crc32(0, out[start..].as_ptr(), (out.len() - start) as u32) };
        out.extend_from_slice(&(check as u32).to_be_bytes());
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" {
        fn uncompress(out: *mut u8, size: *mut c_ulong, data: *const u8, len: c_ulong) -> c_int;
    }

    #[test]
    fn a_frame_becomes_a_png_with_its_pixels() {
        let folder = std::env::temp_dir().join(format!("black-shot-{}", std::process::id()));
        let bgra = [3, 2, 1, 0, 6, 5, 4, 9, 30, 20, 10, 255, 60, 50, 40, 255];
        let mut rgb = Vec::new();
        for [b, g, r, _] in bgra.as_chunks::<4>().0 {
            rgb.extend_from_slice(&[*r, *g, *b]);
        }
        let first = store(&folder, 480, [2, 2], &rgb).unwrap();
        let second = store(&folder, 480, [2, 2], &rgb).unwrap();
        assert_ne!(first, second);
        let data = std::fs::read(&first).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(&data[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(&data[12..29], b"IHDR\0\0\0\x02\0\0\0\x02\x08\x02\0\0\0");
        let len = u32::from_be_bytes(data[33..37].try_into().unwrap()) as usize;
        assert_eq!(&data[37..41], b"IDAT");
        let (mut rows, mut size) = ([0; 14], 14);
        let packed = &data[41..41 + len];
        let status = unsafe {
            uncompress(
                rows.as_mut_ptr(),
                &mut size,
                packed.as_ptr(),
                len as c_ulong,
            )
        };
        assert_eq!((status, size), (0, 14));
        assert_eq!(rows, [1, 1, 2, 3, 3, 3, 3, 1, 10, 20, 30, 30, 30, 30]);
        assert_eq!(&data[data.len() - 8..], b"IEND\xae\x42\x60\x82");
        assert!(png([2, 2], &rgb[1..]).is_none());
    }

    #[test]
    fn the_colors_of_both_formats_reach_the_picture() {
        let shot = |bgra| save(480, [1, 1], &[1, 2, 3, 4], bgra).rgb;
        assert_eq!(shot(false), [1, 2, 3]);
        assert_eq!(shot(true), [3, 2, 1]);
    }
}
