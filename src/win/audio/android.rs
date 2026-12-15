use super::{Endpoint, ring::Ring};
use std::{
    ffi::c_void,
    ptr,
    sync::{Arc, atomic::Ordering::Release},
};

type Handle = *mut c_void;
#[link(name = "aaudio")]
unsafe extern "C" {
    fn AAudio_createStreamBuilder(out: *mut Handle) -> i32;
    fn AAudioStreamBuilder_delete(builder: Handle) -> i32;
    fn AAudioStreamBuilder_setChannelCount(builder: Handle, count: i32);
    fn AAudioStreamBuilder_setFormat(builder: Handle, format: i32);
    fn AAudioStreamBuilder_setPerformanceMode(builder: Handle, mode: i32);
    fn AAudioStreamBuilder_setDeviceId(builder: Handle, id: i32);
    fn AAudioStreamBuilder_setDataCallback(
        builder: Handle,
        callback: unsafe extern "C" fn(Handle, *const c_void, *mut c_void, i32) -> i32,
        user: *const c_void,
    );
    fn AAudioStreamBuilder_setErrorCallback(
        builder: Handle,
        callback: unsafe extern "C" fn(Handle, *const c_void, i32),
        user: *const c_void,
    );
    fn AAudioStreamBuilder_openStream(builder: Handle, out: *mut Handle) -> i32;
    fn AAudioStream_getDeviceId(stream: Handle) -> i32;
    fn AAudioStream_getSampleRate(stream: Handle) -> i32;
    fn AAudioStream_getChannelCount(stream: Handle) -> i32;
    fn AAudioStream_getFormat(stream: Handle) -> i32;
    fn AAudioStream_requestStart(stream: Handle) -> i32;
    fn AAudioStream_requestPause(stream: Handle) -> i32;
    fn AAudioStream_waitForStateChange(
        stream: Handle,
        state: i32,
        next: *mut i32,
        timeout: i64,
    ) -> i32;
    fn AAudioStream_getState(stream: Handle) -> i32;
    fn AAudioStream_close(stream: Handle) -> i32;
}
unsafe extern "C" fn render(
    _stream: Handle,
    user: *const c_void,
    data: *mut c_void,
    frames: i32,
) -> i32 {
    if data.is_null() || frames < 0 {
        return 1;
    }
    let ring = unsafe { &*user.cast::<Ring>() };
    let n = frames as usize * ring.channels;
    ring.fill(unsafe { std::slice::from_raw_parts_mut(data.cast(), n) });
    0
}
unsafe extern "C" fn fail(_stream: Handle, user: *const c_void, _error: i32) {
    let ring = unsafe { &*user.cast::<Ring>() };
    ring.lost.store(true, Release);
    ring.request.store(true, Release);
}
const FLOAT: i32 = 2;
struct HandleOwner {
    raw: Handle,
    callback: Option<Arc<Ring>>,
}
impl HandleOwner {
    fn open(setup: Option<(Endpoint, &Arc<Ring>)>) -> Option<Self> {
        let mut builder = ptr::null_mut();
        let mut stream = ptr::null_mut();
        unsafe {
            if AAudio_createStreamBuilder(&mut builder) != 0 {
                return None;
            }
            AAudioStreamBuilder_setChannelCount(builder, 2);
            AAudioStreamBuilder_setFormat(builder, FLOAT);
            AAudioStreamBuilder_setPerformanceMode(builder, 12);
            if let Some((ep, ring)) = setup {
                AAudioStreamBuilder_setDeviceId(builder, ep.id as i32);
                AAudioStreamBuilder_setDataCallback(builder, render, Arc::as_ptr(ring).cast());
                AAudioStreamBuilder_setErrorCallback(builder, fail, Arc::as_ptr(ring).cast());
            }
            let status = AAudioStreamBuilder_openStream(builder, &mut stream);
            AAudioStreamBuilder_delete(builder);
            (status == 0).then(|| Self {
                raw: stream,
                callback: setup.map(|(_, ring)| ring.clone()),
            })
        }
    }
    fn endpoint(&self) -> Option<Endpoint> {
        unsafe {
            let id = AAudioStream_getDeviceId(self.raw);
            if id <= 0 || AAudioStream_getFormat(self.raw) != FLOAT {
                return None;
            }
            Endpoint::new(
                id as u32,
                AAudioStream_getSampleRate(self.raw) as u32,
                AAudioStream_getChannelCount(self.raw) as u32,
                "AAudio default output",
            )
        }
    }
}
impl Drop for HandleOwner {
    fn drop(&mut self) {
        // Never release a callback context while the stream could still use it.
        if unsafe { AAudioStream_close(self.raw) } != 0 {
            std::mem::forget(self.callback.take());
        }
    }
}
pub(super) fn output() -> Option<Endpoint> {
    HandleOwner::open(None)?.endpoint()
}

pub(super) struct Output {
    handle: HandleOwner,
    pub(super) ring: Arc<Ring>,
}
impl Output {
    pub(super) fn open(ep: Endpoint, ring: Arc<Ring>) -> Option<Self> {
        let handle = HandleOwner::open(Some((ep, &ring)))?;
        if handle.endpoint() != Some(ep) {
            return None;
        }
        Some(Self { handle, ring })
    }
    fn wait(&self, goal: i32) -> bool {
        let h = self.handle.raw;
        let mut state = unsafe { AAudioStream_getState(h) };
        for _ in 0..4 {
            if self.ring.lost.load(std::sync::atomic::Ordering::Acquire) {
                return false;
            }
            if state == goal {
                return true;
            }
            if unsafe { AAudioStream_waitForStateChange(h, state, &mut state, 100_000_000) } != 0 {
                return false;
            }
        }
        state == goal
    }
    pub(super) fn start(&self) -> bool {
        unsafe { AAudioStream_requestStart(self.handle.raw) == 0 && self.wait(4) }
    }
    pub(super) fn stop(&self) -> bool {
        unsafe { AAudioStream_requestPause(self.handle.raw) == 0 && self.wait(6) }
    }
}
