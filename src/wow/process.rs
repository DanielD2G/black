//! The 32-bit thread and process blocks. They live in the same pages as the
//! 64-bit ones, which the rest of Windows keeps using.
use crate::pe::{Image, Result};

/// From the 64-bit thread block to the 32-bit one, as the program sees it.
const TEB: u64 = 0x7000;
const TLS: u64 = 0x6800;
const TLS_SLOTS: u64 = (TEB - TLS) / 4;
// From the block of the main thread.
const PEB: u64 = 0x2800;
const PARAMETERS: u64 = 0x2c80;

/// The base of FS on the main thread.
pub(crate) fn fs(image: &Image) -> u64 {
    if super::enabled() { image.teb + TEB } else { 0 }
}

pub(crate) fn prepare_process(image: &mut Image) -> Result<()> {
    let peb = image.gs + PEB;
    for (offset, value) in [
        (8, image.base),
        (0x10, image.gs + PARAMETERS),
        (0x18, image.process_heap()),
        (0x1c, image.peb_lock()),
        (0xa4, 10),
        (0xac, 19045),
        (0xb0, 2),
    ] {
        image.put32(peb + offset, value as u32)?;
    }
    let gs = image.gs;
    attach_thread(image, gs)?;
    Ok(())
}

/// Fill the block of a thread from its 64-bit one. Returns the base of FS.
pub(crate) fn attach_thread(image: &mut Image, gs: u64) -> Result<u64> {
    if !super::enabled() {
        return Ok(0);
    }
    let teb = gs + TEB;
    let [top, limit, process, id] = [8, 16, 0x40, 0x48].map(|at| image.read64(gs + at));
    for (offset, value) in [
        (0, 0xffff_ffff), // no exception handler
        (4, top?),
        (8, limit?),
        (0x18, teb),
        (0x20, process?),
        (0x24, id?),
        (0x2c, gs + TLS),
        (0x30, image.gs + PEB),
    ] {
        image.put32(teb + offset, value as u32)?;
    }
    set_module_tls(image, gs, 0, gs + 0x8000)?;
    Ok(teb)
}

/// Where a thread keeps its chain of exception handlers.
pub(crate) fn handlers(teb: u64) -> u64 {
    teb + if super::enabled() { TEB } else { 0 }
}

/// Bring the 32-bit block up to the fiber that the 64-bit one has: the bounds
/// of its stack and its data, which the program reads from there.
pub(crate) fn follow_fiber(image: &mut Image) -> Result<()> {
    if super::enabled() {
        let teb = image.teb;
        for (from, to) in [(8, 4), (16, 8), (0x20, 0x10)] {
            let value = image.read64(teb + from)?;
            image.put32(teb + TEB + to, value as u32)?;
        }
    }
    Ok(())
}

pub(crate) fn set_module_tls(image: &mut Image, gs: u64, index: u32, data: u64) -> Result<()> {
    if u64::from(index) >= TLS_SLOTS {
        return Err("too many DLLs with thread storage".into());
    }
    image.put32(gs + TLS + u64::from(index) * 4, data as u32)
}
