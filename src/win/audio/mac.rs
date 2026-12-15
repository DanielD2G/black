use super::{Endpoint, ring::Ring};
use std::{ffi::c_void, ptr, sync::Arc};

type Unit = *mut c_void;
#[repr(C)]
struct Format {
    rate: f64,
    code: u32,
    flags: u32,
    packet: u32,
    frames: u32,
    stride: u32,
    channels: u32,
    bits: u32,
    reserved: u32,
}
#[repr(C)]
struct Buffers {
    count: u32,
    first: Buffer,
}
#[repr(C)]
struct Buffer {
    channels: u32,
    size: u32,
    data: *mut f32,
}
#[repr(C)]
struct Callback {
    function:
        unsafe extern "C" fn(*const Ring, *mut u32, *const c_void, u32, u32, *mut Buffers) -> i32,
    context: *const Ring,
}
#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn AudioComponentFindNext(prev: Unit, desc: *const u32) -> Unit;
    fn AudioComponentInstanceNew(component: Unit, out: *mut Unit) -> i32;
    fn AudioComponentInstanceDispose(unit: Unit) -> i32;
    fn AudioUnitSetProperty(
        unit: Unit,
        id: u32,
        scope: u32,
        bus: u32,
        data: *const c_void,
        size: u32,
    ) -> i32;
    fn AudioUnitInitialize(unit: Unit) -> i32;
    fn AudioUnitUninitialize(unit: Unit) -> i32;
    fn AudioOutputUnitStart(unit: Unit) -> i32;
    fn AudioOutputUnitStop(unit: Unit) -> i32;
}

unsafe extern "C" fn render(
    ctx: *const Ring,
    _flags: *mut u32,
    _stamp: *const c_void,
    _bus: u32,
    frames: u32,
    out: *mut Buffers,
) -> i32 {
    let ring = unsafe { &*ctx };
    if out.is_null() {
        return -50;
    }
    let list = unsafe { &*out };
    let buffer = &list.first;
    let count = frames as usize * ring.channels;
    if list.count != 1
        || buffer.channels as usize != ring.channels
        || buffer.data.is_null()
        || (buffer.size as usize) < count * 4
    {
        return -50;
    }
    ring.fill(unsafe { std::slice::from_raw_parts_mut(buffer.data.cast(), count) });
    0
}

pub(super) struct Output {
    unit: Unit,
    pub(super) ring: Arc<Ring>,
}
impl Output {
    pub(super) fn open(ep: Endpoint, ring: Arc<Ring>) -> Option<Self> {
        let desc = [
            u32::from_be_bytes(*b"auou"),
            u32::from_be_bytes(*b"def "),
            u32::from_be_bytes(*b"appl"),
            0,
            0,
        ];
        let mut unit = ptr::null_mut();
        let component = unsafe { AudioComponentFindNext(ptr::null_mut(), desc.as_ptr()) };
        if component.is_null() || unsafe { AudioComponentInstanceNew(component, &mut unit) } != 0 {
            return None;
        }
        let out = Self { unit, ring };
        let channels = u32::from(ep.channels);
        let format = Format {
            rate: f64::from(ep.rate),
            code: u32::from_be_bytes(*b"lpcm"),
            flags: 9,
            packet: 4 * channels,
            frames: 1,
            stride: 4 * channels,
            channels,
            bits: 32,
            reserved: 0,
        };
        let cb = Callback {
            function: render,
            context: Arc::as_ptr(&out.ring),
        };
        unsafe {
            if AudioUnitSetProperty(
                unit,
                8,
                1,
                0,
                ptr::from_ref(&format).cast(),
                size_of::<Format>() as u32,
            ) != 0
                || AudioUnitSetProperty(
                    unit,
                    23,
                    1,
                    0,
                    ptr::from_ref(&cb).cast(),
                    size_of::<Callback>() as u32,
                ) != 0
                || AudioUnitInitialize(unit) != 0
            {
                return None;
            }
        }
        Some(out)
    }
    pub(super) fn start(&self) -> bool {
        unsafe { AudioOutputUnitStart(self.unit) == 0 }
    }
    pub(super) fn stop(&self) -> bool {
        unsafe { AudioOutputUnitStop(self.unit) == 0 }
    }
}
impl Drop for Output {
    fn drop(&mut self) {
        unsafe {
            AudioOutputUnitStop(self.unit);
            AudioUnitUninitialize(self.unit);
            if AudioComponentInstanceDispose(self.unit) != 0 {
                std::mem::forget(self.ring.clone());
            }
        }
    }
}
