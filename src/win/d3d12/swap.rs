use super::*;
use crate::win::dxgi::present;
use crate::win::xinput::BlackPad;
use dxgi::jobs::{Backend, Job, Lane};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

#[cfg(not(feature = "apk"))]
use crate::win::capture;

const INVALID_CALL: u64 = 0x887a0001;
const NO_INTERFACE: u64 = 0x80004002;
const POINTER: u64 = 0x80004003;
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
struct Output {
    submitted: Option<Submitted>,
    #[cfg(not(feature = "apk"))]
    capture: Option<Box<capture::Capture>>,
}

#[derive(Default)]
pub(super) struct Chain {
    pub(super) meter: present::Meter,
    api: Option<&'static Presenter>,
    queue: u64,
    hwnd: u64,
    desc: [u32; 12],
    buffers: [Object; 3],
    current: usize,
    pub(super) frames: u32,
    // The frames that the device was told to show.
    pub(super) reached: u32,
    output: Output,
    latency: u32,
    wait: Option<sync::FrameWait>,
    background: [u32; 4],
    fullscreen: [u32; 5],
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
    pub(super) fn local_flight(&self) -> bool {
        #[cfg(feature = "lab")]
        if self.remote.is_some() {
            return false;
        }
        self.wait.is_none()
    }
    pub(super) fn index_now(&self) -> u64 {
        self.current as u64
    }
    pub(super) fn valid_present(&self, interval: u32, flags: u32) -> bool {
        self.api.is_some() && present::valid(interval, flags, self.desc[11])
    }
    pub(super) fn advance(&mut self) {
        self.current = (self.current + 1) % self.desc[7] as usize;
        self.frames = self.frames.wrapping_add(1);
    }
    /// Every frame up to the current one is with the device.
    pub(super) fn arrive(&mut self) {
        self.reached = self.frames;
    }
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
        self.output.submitted.is_some()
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
        Ok(self.output.complete(self.api, raw, wait))
    }
    pub(super) fn wait_job(&mut self, raw: *mut c_void, lane: &mut Lane) -> Result<Option<Job>> {
        #[cfg(feature = "lab")]
        if let Some(remote) = self.remote.as_mut() {
            return remote.wait_job(lane);
        }
        let gpu = Backend(raw);
        let api = self.api;
        let mut output = std::mem::take(&mut self.output);
        Ok(Some(lane.start(false, move || {
            let status = output.complete(api, gpu.raw(), true);
            move |sys: &mut System| {
                sys.gpu12.swap.output = output;
                vk(status, "fence")?;
                sys.gpu12.retire_submission();
                Ok(())
            }
        })))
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
            self.output.capture = capture::Capture::open("D3D12", raw, width, height);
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
        Self::publish_native(self.api, self.output.submitted.take(), raw)
    }
    fn publish_native(
        api: Option<&'static Presenter>,
        submitted: Option<Submitted>,
        raw: *mut c_void,
    ) -> Result<Option<BlackPad>> {
        let acquire = submitted.ok_or("missing D3D12 submission")?;
        let fd = acquire.fence.as_ref().map_or(-1, AsRawFd::as_raw_fd);
        let api = api.ok_or("Missing D3D12 swap chain")?;
        let mut pad = BlackPad::default();
        let mut connected = 0;
        vk(
            unsafe { (api.publish)(raw, fd, &mut pad, &mut connected) },
            "D3D12 present",
        )?;
        Ok((connected != 0).then_some(pad))
    }
    #[cfg(any(feature = "apk", feature = "lab"))]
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
            .output
            .capture
            .as_mut()
            .and_then(|c| c.record(self.reached.wrapping_add(1)))
        else {
            return;
        };
        for cmd in commands {
            match cmd {
                Command::Draw(call) => counts.draws += call.count(),
                Command::Clear(_) => counts.clears += 1,
                Command::Dispatch(_) => counts.dispatches += 1,
                Command::Surface(op) if matches!(op.action, surfaces::Action::Draw(_)) => {
                    counts.surface_draws += 1;
                }
                _ => {}
            }
        }
    }
    pub fn submit(&mut self, raw: *mut c_void, lane: Option<&mut Lane>) -> Result<Option<Job>> {
        let api = self.api.ok_or("Missing D3D12 presenter")?;
        let frame = self.reached.wrapping_add(1);
        let Some(lane) = lane else {
            self.output.submit(api, raw, frame)?;
            return Ok(None);
        };
        let gpu = Backend(raw);
        let mut output = std::mem::take(&mut self.output);
        Ok(Some(lane.start(true, move || {
            let result = output.submit(api, gpu.raw(), frame);
            move |sys: &mut System| {
                sys.gpu12.swap.output = output;
                result
            }
        })))
    }
}
impl Output {
    fn complete(&mut self, api: Option<&'static Presenter>, raw: *mut c_void, wait: bool) -> i32 {
        let status = match api {
            Some(api) if wait => unsafe { (api.wait)(raw) },
            _ => unsafe { black_gpu_complete(raw, i32::from(wait)) },
        };
        #[cfg(not(feature = "apk"))]
        if status == 0
            && let Some(capture) = &mut self.capture
        {
            capture.completed(raw);
        }
        status
    }
    fn submit(&mut self, api: &'static Presenter, raw: *mut c_void, _frame: u32) -> Result<()> {
        #[cfg(not(feature = "apk"))]
        if let Some(capture) = &mut self.capture {
            vk(capture.submit(raw, _frame), "frame capture copy")?;
        }
        let mut fd = -1;
        crate::timeline::note("submit-frame", 0, 0);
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
    Target.supports(id)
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
    /// Every back buffer that a list can name.
    pub(super) fn targets(&self) -> Vec<u64> {
        let all = self.swap.buffers.iter().chain([&self.objects[Target as usize]]);
        all.map(|object| object.address).filter(|&a| a != 0).collect()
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
            "GetDesc" | "GetHeapProperties" | "Map" | "Unmap" => {
                self.target_info12(method, cpu, img)
            }
            "GetGPUVirtualAddress" => Ok(0),
            _ => Err(format!("Unsupported D3D12 back buffer call {method}")),
        }
    }
}

impl System {
    pub(in crate::win) fn release_swap12(&mut self, img: &mut Image) -> Result<()> {
        let mut call = Cpu::default();
        call.gpr[1] = self.gpu12.swap.queue;
        self.d3d12("Release", &call, img)?;
        for buffer in self.gpu12.swap.buffers {
            if buffer.address != 0 {
                call.gpr[1] = buffer.address;
                self.d3d12("Release", &call, img)?;
            }
        }
        self.gpu12.swap.queue = 0;
        Ok(())
    }

    pub(in crate::win) fn swap_create12(
        &mut self,
        img: &mut Image,
        cpu: &Cpu,
        modern: bool,
    ) -> Result<bool> {
        let [c, d, sp] = [cpu.gpr[8], cpu.gpr[9], cpu.gpr[4]];
        #[cfg(not(feature = "apk"))]
        if !(cfg!(feature = "lab") && std::env::var_os("BLACK_LAB_DIR").is_some())
            && !present::local()
            && std::env::var_os("BLACK_OFFSCREEN").as_deref() != Some(std::ffi::OsStr::new("1"))
        {
            return Ok(false);
        }
        if unsafe { black_swap12.is_null() } {
            return Ok(false);
        }
        if self.gpu12.objects[Target as usize].address != 0 {
            return Ok(false);
        }
        let mut fullscreen = [0, 0, 0, 0, 1];
        let (hwnd, mut desc) = if modern {
            if d == 0 || img.read64(sp + 48)? != 0 {
                return Ok(false);
            }
            let mode = img.read64(sp + 40)?;
            if mode != 0 {
                fullscreen = words(img, mode)?;
                if fullscreen[4] == 0 {
                    return Ok(false);
                }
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
            fullscreen[..2].copy_from_slice(&words::<2>(img, c + 8)?);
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
            flags,
        ] = desc
        else {
            return Ok(false);
        };
        if flags & !(2 | 0x40 | present::ALLOW_TEARING) != 0
            || flags & present::ALLOW_TEARING != 0 && !present::local()
        {
            return Ok(false);
        }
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
        let queue = cpu.gpr[2];
        if self.gpu12.presenting12() {
            let g = &mut self.gpu12;
            let swap = &mut g.swap;
            if swap.queue != 0
                || swap.queued()
                || swap.buffers.iter().any(|o| o.refs != 0)
                || [swap.desc[0], swap.desc[1], swap.desc[7]] != [width, height, count]
            {
                return Ok(false);
            }
            retain(&mut g.queues.get_mut(&queue).ok_or("missing swap queue")?.0)?;
            for obj in &mut swap.buffers[..count as usize] {
                retain(obj)?;
                retain(&mut g.objects[Device as usize])?;
            }
            swap.queue = queue;
            swap.hwnd = hwnd;
            swap.desc = desc;
            swap.fullscreen = fullscreen;
            swap.background = [0; 4];
            swap.frames = 0;
            swap.reached = 0;
            swap.wait = None;
            swap.latency = 1;
            return Ok(true);
        }
        let mut buffers = [Object::default(); 3];
        for obj in &mut buffers[..count as usize] {
            *obj = self.object12(img, Target)?;
        }
        let g = &mut self.gpu12;
        let mut chain = Chain {
            queue,
            fullscreen,
            latency: 1,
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
            } else if present::local() {
                "local"
            } else {
                "offscreen"
            };
            eprintln!("compat DXGI Vulkan {mode} {width}x{height} buffers={count}");
        }
        let initial_pad = chain.start(g.raw, width, height, count)?;
        chain.meter.enable(self.load.is_some() && present::local());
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
        g.announce();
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
            "GetFullscreenDesc" if b != 0 => write(img, b, &swap.fullscreen)?,
            "SetFullscreenState" if b as u32 == 0 && c == 0 => {}
            "SetFullscreenState" => return Ok(0x887a0022),
            "GetRestrictToOutput" if b != 0 => img.put64(b, 0)?,
            "GetCoreWindow" => return device::reject(img, c, NO_INTERFACE),
            "IsTemporaryMonoSupported" => return Ok(0),
            "GetBackgroundColor" if b != 0 => write(img, b, &swap.background)?,
            "SetBackgroundColor" if b != 0 => swap.background = words(img, b)?,
            "GetRotation" if b != 0 => put32(img, b, 1)?,
            "SetRotation" if b as u32 == 1 => {}
            "SetMatrixTransform" | "GetMatrixTransform" => return Ok(INVALID_CALL),
            "SetSourceSize" if b as u32 == swap.desc[0] && c as u32 == swap.desc[1] => {}
            "GetFrameLatencyWaitableObject" => {
                return Ok(if swap.desc[11] & 0x40 != 0 {
                    sync::FrameWait::open(&mut swap.wait, &mut self.sync, swap.latency)
                } else {
                    0
                });
            }
            "GetMaximumFrameLatency" | "SetMaximumFrameLatency" if swap.desc[11] & 0x40 == 0 => {
                return Ok(INVALID_CALL);
            }
            "GetMaximumFrameLatency" if b != 0 => put32(img, b, swap.latency)?,
            "SetMaximumFrameLatency" if (1..=16).contains(&(b as u32)) => {
                swap.latency = b as u32;
                if let Some(wait) = &swap.wait {
                    wait.update(&mut self.sync, Some(swap.latency));
                }
            }
            "ResizeTarget" if b != 0 => {
                let [width, height, _, _, format, _, _] = words(img, b)?;
                if [width, height] != [swap.desc[0], swap.desc[1]]
                    || format != 0 && format != swap.desc[2]
                {
                    return Ok(0x887a0004);
                }
            }
            "ResizeBuffers" | "ResizeBuffers1" => {
                let sp = cpu.gpr[4];
                let n = swap.desc[7];
                if swap.queued() || swap.buffers[..n as usize].iter().any(|b| b.refs != 1) {
                    return Ok(INVALID_CALL);
                }
                let format = img.read64(sp + 40)? as u32;
                let flags = img.read64(sp + 48)? as u32;
                let Some((w, h)) = self.windows.surface(swap.hwnd) else {
                    return Ok(INVALID_CALL);
                };
                let width = if c as u32 == 0 { w } else { c as u32 };
                let height = if d as u32 == 0 { h } else { d as u32 };
                if (b as u32 != 0 && b as u32 != n)
                    || [width, height] != [swap.desc[0], swap.desc[1]]
                    || (format != 0 && format != swap.desc[2])
                    || flags != swap.desc[11]
                {
                    // The presenter owns a fixed set of native images for this device.
                    return Ok(0x887a0004);
                }
                if method == "ResizeBuffers1" {
                    let masks = img.read64(sp + 56)?;
                    let queues = img.read64(sp + 64)?;
                    if masks == 0 || queues == 0 {
                        return Ok(INVALID_CALL);
                    }
                    for index in 0..u64::from(n) {
                        if words::<1>(img, masks + index * 4)?[0] > 1
                            || img.read64(queues + index * 8)? != swap.queue
                        {
                            return Ok(INVALID_CALL);
                        }
                    }
                }
                g.complete(true)?;
            }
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
                        swap.fullscreen[0],
                        swap.fullscreen[1],
                        swap.desc[2],
                        swap.fullscreen[2],
                        swap.fullscreen[3],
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
                if !present::valid(b as u32, c as u32, swap.desc[11]) {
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
                if !self.dxgi.parallel
                    && g.pending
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
                present::policy(g.raw, b as u32, c as u32);
                let pad = swap.publish(g.raw, &mut g.memory)?;
                self.finish_present12(start, pad);
            }
            _ => return Ok(INVALID_CALL),
        }
        Ok(0)
    }

    pub(in crate::win) fn present_job12(
        &mut self,
        interval: u32,
        flags: u32,
    ) -> Result<Option<Job>> {
        let g = &mut self.gpu12;
        if !present::valid(interval, flags, g.swap.desc[11])
            || g.state != PRESENT
            || !g.swap.queued()
        {
            return Ok(None);
        }
        let start = self.load.as_ref().map(|_| load::frame::Stamp::now());
        let lane = &mut self.dxgi.devices[1];
        #[cfg(feature = "lab")]
        if let Some(remote) = g.swap.remote.as_mut() {
            return remote.present_job(lane, start);
        }
        let gpu = Backend(g.raw);
        let api = g.swap.api;
        let submitted = g.swap.output.submitted.take();
        Ok(Some(lane.start(true, move || {
            present::policy(gpu.raw(), interval, flags);
            let pad = Chain::publish_native(api, submitted, gpu.raw());
            move |sys: &mut System| {
                sys.finish_present12(start, pad?);
                Ok(())
            }
        })))
    }

    pub(super) fn finish_present12(
        &mut self,
        start: Option<load::frame::Stamp>,
        pad: Option<BlackPad>,
    ) {
        if let (Some(load), Some(start)) = (&mut self.load, start) {
            self.gpu12
                .swap
                .meter
                .publish(&mut load.frame12, start, self.gpu12.raw);
            let elapsed = load.frame12.publish(start);
            load.present12(elapsed);
        }
        self.accept_present12(pad);
    }

    fn accept_present12(&mut self, pad: Option<BlackPad>) {
        self.gpu12.swap.advance();
        self.gpu12.swap.arrive();
        self.present_feedback12(pad);
    }
    pub(super) fn present_feedback12(&mut self, pad: Option<BlackPad>) {
        let swap = &mut self.gpu12.swap;
        if let Some(wait) = &swap.wait {
            wait.update(&mut self.sync, None);
        }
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
        if !cfg!(feature = "apk") && !present::local() {
            return Ok(None);
        }
        {
            if g.swap.api.is_none() {
                return Ok(None);
            }
            if g.swap.queued() || g.swap.frames == 0 {
                return Err("D3D12 swap chain ended without Present".into());
            }
            g.complete(true)?;
            let (fps, queued) = g.swap.drain(g.raw)?;
            if present::local() {
                return Ok(Some(format!("local frames={} api=12", g.swap.frames)));
            }
            let mode = if queued != 0 { 'B' } else { 'A' };
            Ok(Some(format!(
                "Direct3D 12 · {mode} · {} frames at {fps:.1} FPS",
                g.swap.frames
            )))
        }
    }
}
