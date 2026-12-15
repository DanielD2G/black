use super::*;
use crate::win::xinput::BlackPad;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

#[cfg(not(feature = "apk"))]
use crate::win::capture;

const INVALID_CALL: u64 = 0x887a0001;
const NO_INTERFACE: u64 = 0x80004002;
const POINTER: u64 = 0x80004003;
const UNKNOWN: u128 = 0x46000000000000c00000000000000000;
const OBJECT: u128 = 0xb8c356cb31f4949f4e957966c4fec28f;
const CHILD: u128 = 0x57a39eca642bf59d4140a00c905db94b;
const PAGEABLE: u128 = 0xd6f062ce08f0da864835126863ee58fb;
const SUBOBJECT: u128 = 0xa6f19229d6186cbb4d58f9de3d3e0379;
const SWAP1: u128 = 0xaaf4e6cf550a3a9848760d42790a45f7;
const SWAP2: u128 = 0xe78db99f597931b34946199fa8be2ac4;
const SWAP4: u128 = 0xfb2f45b6bc3df4b1489ebd4a3d585d5a;
const SWAP3: u128 = 0xb1da0e17a07d36b24ab0f1f894d99bdb;

#[repr(C)]
struct Presenter {
    create: unsafe extern "C" fn(*mut c_void, u32, u32, u32) -> i32,
    submit: unsafe extern "C" fn(*mut c_void, *mut i32) -> i32,
    publish: unsafe extern "C" fn(*mut c_void, i32, *mut BlackPad, *mut i32) -> i32,
    wait: unsafe extern "C" fn(*mut c_void) -> i32,
    drain: unsafe extern "C" fn(*mut c_void, *mut f64, *mut i32) -> i32,
}

unsafe extern "C" {
    static black_swap12: *const Presenter;
}

struct Submitted {
    // An exported sync file may be -1 if execution has already completed.
    fence: Option<OwnedFd>,
}

#[derive(Default)]
pub(super) struct Chain {
    api: Option<&'static Presenter>,
    queue: u64,
    hwnd: u64,
    desc: [u32; 12],
    buffers: [Object; 3],
    names: [Option<String>; 3],
    current: usize,
    frames: u32,
    submitted: Option<Submitted>,
    #[cfg(not(feature = "apk"))]
    capture: Option<Box<capture::Capture>>,
    #[cfg(feature = "lab")]
    pub(super) remote: Option<Box<lab::Client>>,
    #[cfg(feature = "lab")]
    next_feedback: Option<std::time::Instant>,
}

#[cfg(feature = "lab")]
impl Chain {
    fn poll_feedback(&mut self, now: std::time::Instant) -> bool {
        if self.next_feedback.is_some_and(|next| now < next) {
            return false;
        }
        self.next_feedback = Some(now + std::time::Duration::from_micros(64));
        true
    }
}

#[cfg(all(test, feature = "lab"))]
#[test]
fn consecutive_present_polls_resume_at_the_deadline_or_after_wake() {
    use std::time::{Duration, Instant};
    let mut chain = Chain::default();
    let start = Instant::now();
    assert!(chain.poll_feedback(start));
    for us in 0..64 {
        assert!(!chain.poll_feedback(start + Duration::from_micros(us)));
    }
    assert!(chain.poll_feedback(start + Duration::from_micros(64)));
    chain.next_feedback = None;
    assert!(chain.poll_feedback(start + Duration::from_micros(65)));
}

impl Chain {
    pub(super) fn format(&self) -> u32 {
        if self.api.is_some() {
            self.desc[2]
        } else {
            RGBA8
        }
    }
    pub fn queued(&self) -> bool {
        #[cfg(feature = "lab")]
        if let Some(remote) = &self.remote {
            return remote.queued();
        }
        self.submitted.is_some()
    }
    pub fn index(&self, ptr: u64) -> Option<usize> {
        if self.api.is_none() || ptr == 0 {
            return None;
        }
        self.buffers
            .iter()
            .position(|b| b.refs != 0 && b.address == ptr)
    }
    pub fn complete(
        &mut self,
        raw: *mut c_void,
        wait: bool,
        _memory: &mut memory::Memory,
    ) -> Result<i32> {
        #[cfg(feature = "lab")]
        if let Some(remote) = &mut self.remote {
            return remote.complete(wait, _memory);
        }
        let status = match self.api {
            Some(api) if wait => unsafe { (api.wait)(raw) },
            _ => unsafe { black_gpu_complete(raw, i32::from(wait)) },
        };
        #[cfg(not(feature = "apk"))]
        if status == 0
            && let Some(capture) = &mut self.capture
        {
            capture.completed(raw);
        }
        Ok(status)
    }
    pub fn start(
        &mut self,
        raw: *mut c_void,
        width: u32,
        height: u32,
        count: u32,
    ) -> Result<Option<BlackPad>> {
        let api = unsafe { black_swap12.as_ref() }.ok_or("missing D3D12 presenter")?;
        self.api = Some(api);
        #[cfg(feature = "lab")]
        if let Some(remote) = &mut self.remote {
            return remote.start(width, height, count);
        }
        vk(
            unsafe { (api.create)(raw, width, height, count) },
            "D3D12 swap chain",
        )?;
        #[cfg(not(feature = "apk"))]
        {
            self.capture = capture::Capture::open("D3D12", raw, width, height);
        }
        Ok(None)
    }
    pub fn publish(
        &mut self,
        raw: *mut c_void,
        _memory: &mut memory::Memory,
    ) -> Result<Option<BlackPad>> {
        #[cfg(feature = "lab")]
        if let Some(remote) = &mut self.remote {
            return remote.present(_memory);
        }
        let acquire = self.submitted.take().ok_or("missing D3D12 submission")?;
        let fd = acquire.fence.as_ref().map_or(-1, AsRawFd::as_raw_fd);
        let api = self.api.ok_or("Missing D3D12 swap chain")?;
        let mut pad = BlackPad::default();
        let mut connected = 0;
        vk(
            unsafe { (api.publish)(raw, fd, &mut pad, &mut connected) },
            "D3D12 present",
        )?;
        Ok((connected != 0).then_some(pad))
    }
    #[cfg(feature = "apk")]
    pub fn drain(&self, raw: *mut c_void) -> Result<(f64, i32)> {
        let api = self.api.ok_or("Missing D3D12 swap chain")?;
        let (mut fps, mut queued) = (0., 0);
        vk(
            unsafe { (api.drain)(raw, &mut fps, &mut queued) },
            "D3D12 presentation drain",
        )?;
        Ok((fps, queued))
    }
    #[cfg(not(feature = "apk"))]
    pub(super) fn record_capture(&mut self, commands: &[Command]) {
        let Some(counts) = self
            .capture
            .as_mut()
            .and_then(|c| c.record(self.frames.wrapping_add(1)))
        else {
            return;
        };
        for cmd in commands {
            match cmd {
                Command::Draw(_) => counts.draws += 1,
                Command::Clear(_) => counts.clears += 1,
                Command::Dispatch(_) => counts.dispatches += 1,
                Command::Surface(op) if matches!(op.action, surfaces::Action::Draw(_)) => {
                    counts.surface_draws += 1;
                }
                _ => {}
            }
        }
    }
    pub fn submit(&mut self, raw: *mut c_void) -> Result<()> {
        let api = self.api.ok_or("Missing D3D12 presenter")?;
        #[cfg(not(feature = "apk"))]
        if let Some(capture) = &mut self.capture {
            vk(
                capture.submit(raw, self.frames.wrapping_add(1)),
                "frame capture copy",
            )?;
        }
        let mut fd = -1;
        vk(unsafe { (api.submit)(raw, &mut fd) }, "submit and export")?;
        self.submitted = Some(Submitted {
            fence: (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd) }),
        });
        Ok(())
    }
}

fn retain(obj: &mut Object) -> Result<u64> {
    obj.refs = obj.refs.checked_add(1).ok_or("D3D12 reference overflow")?;
    Ok(obj.refs as u64)
}
fn release(obj: &mut Object) -> Result<u64> {
    obj.refs = obj.refs.checked_sub(1).ok_or("D3D12 reference underflow")?;
    Ok(obj.refs as u64)
}
fn iid(img: &Image, addr: u64) -> Result<u128> {
    let at = img.offset(addr, 16)?;
    Ok(u128::from_le_bytes(
        img.mem[at..at + 16].try_into().unwrap(),
    ))
}
fn supports_buffer(id: u128) -> bool {
    matches!(id, UNKNOWN | OBJECT | CHILD | PAGEABLE) || id == Target.iid()
}
pub(super) fn write(img: &mut Image, dst: u64, values: &[u32]) -> Result<()> {
    let at = img.writable(dst, values.len() * 4)?;
    for (i, v) in values.iter().enumerate() {
        img.mem[at + i * 4..at + i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    Ok(())
}

impl Graphics {
    pub(in crate::win) fn queue12(&self, ptr: u64) -> bool {
        self.is(Queue, ptr) && self.queues[&ptr].1[0] == 0
    }
    pub(in crate::win) fn presenting12(&self) -> bool {
        self.swap.api.is_some()
    }
    pub(in crate::win) fn swap_supports12(&self, id: u128) -> bool {
        self.presenting12() && matches!(id, SUBOBJECT | SWAP1 | SWAP2 | SWAP3 | SWAP4)
    }
    pub(super) fn target(&self) -> Object {
        if self.presenting12() {
            self.swap.buffers[self.swap.current]
        } else {
            self.objects[Target as usize]
        }
    }
    pub(super) fn allowed_state(&self, state: u32) -> bool {
        matches!(
            state,
            RENDER_TARGET | COPY_SOURCE | COPY_DEST | RESOLVE_DEST
        ) || state == PRESENT && self.presenting12()
    }
    pub(in crate::win) fn release_swap12(&mut self) -> Result<()> {
        let queue = &mut self
            .queues
            .get_mut(&self.swap.queue)
            .ok_or("missing swap queue")?
            .0;
        release(queue)?;
        for buffer in &mut self.swap.buffers[..self.swap.desc[7] as usize] {
            if release(buffer)? == 0 {
                release(&mut self.objects[Device as usize])?;
            }
        }
        Ok(())
    }
    fn owner(&mut self, img: &mut Image, id: u64, out: u64) -> Result<u64> {
        if id == 0 || out == 0 {
            return Ok(POINTER);
        }
        img.put64(out, 0)?;
        let id = iid(img, id)?;
        if !Device.supports(id) {
            return Ok(NO_INTERFACE);
        }
        let obj = &mut self.objects[Device as usize];
        retain(obj)?;
        img.put64(out, obj.address)?;
        Ok(0)
    }
    pub(super) fn buffer_call12(
        &mut self,
        index: usize,
        method: &str,
        cpu: &Cpu,
        img: &mut Image,
    ) -> Result<u64> {
        let [b, c] = [cpu.gpr[2], cpu.gpr[8]];
        let obj = &mut self.swap.buffers[index];
        match method {
            "AddRef" => retain(obj),
            "Release" => {
                let refs = release(obj)?;
                if refs == 0 {
                    release(&mut self.objects[Device as usize])?;
                }
                Ok(refs)
            }
            "QueryInterface" => {
                if b == 0 || c == 0 {
                    return Ok(POINTER);
                }
                img.put64(c, 0)?;
                if !supports_buffer(iid(img, b)?) {
                    return Ok(NO_INTERFACE);
                }
                retain(obj)?;
                img.put64(c, obj.address)?;
                Ok(0)
            }
            "GetDevice" => self.owner(img, b, c),
            "SetName" => {
                self.swap.names[index] = if b == 0 {
                    None
                } else {
                    Some(string(img, b, true)?)
                };
                Ok(0)
            }
            "GetDesc" => {
                let t = self.texture;
                write(
                    img,
                    b,
                    &[
                        3,
                        0,
                        0,
                        0,
                        t.width,
                        0,
                        t.height,
                        0x10001,
                        self.swap.desc[2],
                        1,
                        0,
                        0,
                        1,
                        0,
                    ],
                )?;
                Ok(b)
            }
            "Map" => Ok(dxgi::INVALID_ARG),
            "GetGPUVirtualAddress" => Ok(0),
            _ => Err(format!("Unsupported D3D12 back buffer call {method}")),
        }
    }
}

impl System {
    pub(in crate::win) fn swap_create12(
        &mut self,
        img: &mut Image,
        cpu: &Cpu,
        modern: bool,
    ) -> Result<bool> {
        let [c, d, sp] = [cpu.gpr[8], cpu.gpr[9], cpu.gpr[4]];
        #[cfg(not(feature = "apk"))]
        if !(cfg!(feature = "lab") && std::env::var_os("BLACK_LAB_DIR").is_some())
            && std::env::var_os("BLACK_OFFSCREEN").as_deref() != Some(std::ffi::OsStr::new("1"))
        {
            return Ok(false);
        }
        if unsafe { black_swap12.is_null() } {
            return Ok(false);
        }
        if self.gpu12.presenting12() || self.gpu12.objects[Target as usize].address != 0 {
            return Ok(false);
        }
        let (hwnd, mut desc) = if modern {
            if d == 0 || img.read64(sp + 40)? != 0 || img.read64(sp + 48)? != 0 {
                return Ok(false);
            }
            (c, words::<12>(img, d)?)
        } else {
            if c == 0 {
                return Ok(false);
            }
            let [
                w,
                h,
                _,
                _,
                format @ (RGBA8 | BGRA8),
                0,
                0,
                1,
                0,
                0x20,
                count,
            ] = words(img, c)?
            else {
                return Ok(false);
            };
            let [1, 4, flags] = words::<3>(img, c + 56)? else {
                return Ok(false);
            };
            (
                img.read64(c + 48)?,
                [w, h, format, 0, 1, 0, 0x20, count, 0, 4, 0, flags],
            )
        };
        let [
            w,
            h,
            RGBA8 | BGRA8,
            0,
            1,
            0,
            0x20,
            count @ 2..=3,
            0 | 1,
            4,
            0 | 3,
            0 | 2,
        ] = desc
        else {
            return Ok(false);
        };
        let Some((client_width, client_height)) = self.windows.surface(hwnd) else {
            return Ok(false);
        };
        let width = if w == 0 { client_width } else { w };
        let height = if h == 0 { client_height } else { h };
        if !(1..=4096).contains(&width) || !(1..=4096).contains(&height) {
            return Ok(false);
        }
        desc[0] = width;
        desc[1] = height;
        let mut buffers = [Object::default(); 3];
        for obj in &mut buffers[..count as usize] {
            *obj = self.object12(img, Target)?;
        }
        let g = &mut self.gpu12;
        let queue = cpu.gpr[2];
        let mut chain = Chain {
            queue,
            hwnd,
            desc,
            buffers,
            ..Default::default()
        };
        #[cfg(feature = "lab")]
        if let Some(folder) = std::env::var_os("BLACK_LAB_DIR") {
            if g.capabilities.index != 0 {
                return Ok(false);
            }
            chain.remote = Some(lab::Client::open(&folder)?);
        }
        #[cfg(not(feature = "apk"))]
        {
            let mode = if cfg!(feature = "lab") && std::env::var_os("BLACK_LAB_DIR").is_some() {
                "lab"
            } else {
                "offscreen"
            };
            eprintln!("compat DXGI Vulkan {mode} {width}x{height} buffers={count}");
        }
        let initial_pad = chain.start(g.raw, width, height, count)?;
        retain(&mut g.queues.get_mut(&queue).ok_or("missing swap queue")?.0)?;
        for _ in 0..count {
            retain(&mut g.objects[Device as usize])?;
        }
        g.texture = Texture {
            width,
            height,
            render_target: true,
        };
        g.state = PRESENT;
        g.swap = chain;
        if initial_pad.is_some() {
            self.update_pad(0, initial_pad);
        }
        Ok(true)
    }

    pub(in crate::win) fn swap_call12(
        &mut self,
        method: &str,
        cpu: &Cpu,
        img: &mut Image,
    ) -> Result<u64> {
        let [b, c, d] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let g = &mut self.gpu12;
        let swap = &mut g.swap;
        match method {
            "GetBuffer" => {
                if d == 0 {
                    return Ok(INVALID_CALL);
                }
                img.put64(d, 0)?;
                if b as u32 >= swap.desc[7] || c == 0 {
                    return Ok(INVALID_CALL);
                }
                if !supports_buffer(iid(img, c)?) {
                    return Ok(NO_INTERFACE);
                }
                let buffer = &mut swap.buffers[b as u32 as usize];
                retain(buffer)?;
                img.put64(d, buffer.address)?;
            }
            "GetDevice" => return g.owner(img, b, c),
            "GetHwnd" if b != 0 => img.put64(b, swap.hwnd)?,
            "GetFullscreenState" => {
                if b != 0 {
                    put32(img, b, 0)?;
                }
                if c != 0 {
                    img.put64(c, 0)?;
                }
            }
            "GetDesc1" if b != 0 => write(img, b, &swap.desc)?,
            "GetDesc" if b != 0 => {
                let [w, h, _, _, _, _, _, n, ..] = swap.desc;
                write(
                    img,
                    b,
                    &[
                        w,
                        h,
                        0,
                        0,
                        swap.desc[2],
                        0,
                        0,
                        1,
                        0,
                        0x20,
                        n,
                        0,
                        0,
                        0,
                        1,
                        4,
                        swap.desc[11],
                        0,
                    ],
                )?;
                img.put64(b + 48, swap.hwnd)?;
            }
            "CheckColorSpaceSupport" if c != 0 => put32(img, c, u32::from(b as u32 == 0))?,
            "SetColorSpace1" if b as u32 == 0 => {}
            "SetHDRMetaData" if b as u32 == 0 && c as u32 == 0 => {}
            "GetSourceSize" if b != 0 && c != 0 => {
                put32(img, b, swap.desc[0])?;
                put32(img, c, swap.desc[1])?;
            }
            "GetLastPresentCount" if b != 0 => put32(img, b, swap.frames)?,
            "GetCurrentBackBufferIndex" => return Ok(swap.current as u64),
            "Present" | "Present1" => {
                if b as u32 > 1 || c as u32 > 1 {
                    return Ok(INVALID_CALL);
                }
                if method == "Present1"
                    && (d == 0
                        || words::<1>(img, d)? != [0]
                        || img.read64(d + 16)? != 0
                        || img.read64(d + 24)? != 0)
                {
                    return Ok(INVALID_CALL);
                }
                if c as u32 == 1 {
                    return Ok(0);
                }
                if g.state != PRESENT {
                    return Ok(INVALID_CALL);
                }
                if !swap.queued() {
                    return Ok(INVALID_CALL);
                }
                let start = self.load.as_ref().map(|_| load::frame::Stamp::now());
                #[cfg(feature = "lab")]
                if g.pending
                    && let Some(remote) = &mut swap.remote
                    && remote.defer_present()?
                {
                    swap.next_feedback = None;
                    if let (Some(load), Some(start)) = (&mut self.load, start) {
                        let elapsed = load.frame12.publish(start);
                        load.present12(elapsed);
                    }
                    return Ok(self.sync.park_present12());
                }
                let pad = swap.publish(g.raw, &mut g.memory)?;
                if let (Some(load), Some(start)) = (&mut self.load, start) {
                    let elapsed = load.frame12.publish(start);
                    load.present12(elapsed);
                }
                self.accept_present12(pad);
            }
            _ => return Ok(INVALID_CALL),
        }
        Ok(0)
    }

    fn accept_present12(&mut self, pad: Option<BlackPad>) {
        let swap = &mut self.gpu12.swap;
        swap.current = (swap.current + 1) % swap.desc[7] as usize;
        swap.frames = swap.frames.wrapping_add(1);
        if self.guest_debug && swap.frames.is_power_of_two() {
            eprintln!("compat present d3d12 count={}", swap.frames);
        }
        self.update_pad(0, pad);
    }

    #[cfg(feature = "lab")]
    pub(crate) fn resume_present12(&mut self, wait: bool) -> Result<Option<u64>> {
        let g = &mut self.gpu12;
        if g.pending && !wait && !g.swap.poll_feedback(std::time::Instant::now()) {
            return Ok(None);
        }
        g.complete(wait)?;
        if g.pending {
            return Ok(None);
        }
        let pad = g
            .swap
            .remote
            .as_mut()
            .ok_or("missing D3D12 display")?
            .take_present()?;
        self.accept_present12(pad);
        Ok(Some(0))
    }

    #[cfg(feature = "lab")]
    pub(crate) fn wait_present12(&mut self, delay: std::time::Duration) -> Result<bool> {
        self.gpu12.swap.next_feedback = None;
        match self.gpu12.swap.remote.as_ref() {
            Some(remote) => remote.wait_present(delay),
            None => Ok(false),
        }
    }

    #[cfg(any(feature = "apk", feature = "lab"))]
    pub(crate) fn frame_report12(&mut self) -> Result<Option<String>> {
        let g = &mut self.gpu12;
        #[cfg(feature = "lab")]
        if let Some(mut remote) = g.swap.remote.take() {
            return remote.finish(&mut g.memory).map(Some);
        }
        #[cfg(not(feature = "apk"))]
        return Ok(None);
        #[cfg(feature = "apk")]
        {
            if g.swap.api.is_none() {
                return Ok(None);
            }
            if g.swap.queued() || g.swap.frames == 0 {
                return Err("D3D12 swap chain ended without Present".into());
            }
            g.complete(true)?;
            let (fps, queued) = g.swap.drain(g.raw)?;
            let mode = if queued != 0 { 'B' } else { 'A' };
            Ok(Some(format!(
                "Direct3D 12 · {mode} · {} cuadros a {fps:.1} FPS",
                g.swap.frames
            )))
        }
    }
}
