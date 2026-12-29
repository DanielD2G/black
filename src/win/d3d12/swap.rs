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
    resize: unsafe extern "C" fn(*mut c_void, u32, u32, u32) -> i32,
}

/// The most buffers that DXGI gives a chain.
const BUFFERS: usize = 16;

/// How many images are behind a chain. The program only draws on the current
/// buffer, so the images take turns on their own, and a display has its number.
fn images(buffers: u32) -> u32 {
    buffers.min(3)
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
    buffers: [Object; BUFFERS],
    current: usize,
    pub(super) frames: u32,
    // The frames that the device was told to show.
    pub(super) reached: u32,
    output: Output,
    // A list drew on the back buffer since the last frame.
    drawn: bool,
    // The program draws again after a list that left the image ready to show.
    // Its frames go out when it presents them.
    late: bool,
    latency: u32,
    wait: Option<sync::FrameWait>,
    pub(super) turn: Option<sync::Turn>,
    background: [u32; 4],
    fullscreen: [u32; 5],
    windowed_rect: Option<[i32; 4]>,
    // Only in what stays at the dispatcher while the queue has the chain.
    covers: Option<bool>,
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
        true
    }
    /// Whether it covers the display, or None without a chain. Only the dispatcher
    /// changes that, and for that it takes the chain back.
    fn covers(&self) -> Option<bool> {
        self.covers
            .or((self.api.is_some()).then_some(self.fullscreen[4] == 0))
    }
    pub(super) fn stand_in(&self) -> Self {
        Self {
            covers: self.covers(),
            ..Self::default()
        }
    }
    pub(super) fn index_now(&self) -> u64 {
        self.current as u64
    }
    pub(super) fn valid_present(&self, interval: u32, flags: u32) -> bool {
        let mut allowed = self.desc[11];
        if self.fullscreen[4] == 0 {
            allowed &= !present::ALLOW_TEARING;
        }
        self.api.is_some() && present::valid(interval, flags, allowed)
    }
    pub(super) fn advance(&mut self) {
        self.current = (self.current + 1) % self.desc[7] as usize;
        self.frames = self.frames.wrapping_add(1);
    }
    /// Feedback may be coalesced. Return each turn here on the presenting thread.
    pub(super) fn shown(&mut self, reached: u32) -> bool {
        self.drawn = false;
        let frames = reached.wrapping_sub(self.reached);
        self.reached = reached;
        self.turn.as_ref().is_some_and(|turn| turn.release(frames))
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
    pub(super) fn queue(&self) -> u64 {
        self.queue
    }
    fn open(&self) -> &[Object] {
        &self.buffers[..self.desc[7] as usize]
    }
    pub(super) fn references(&self, index: usize) -> u64 {
        self.buffers[index].refs.into()
    }
    pub fn index(&self, ptr: u64) -> Option<usize> {
        if self.api.is_none() || ptr == 0 {
            return None;
        }
        self.open()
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
            return remote.start(width, height, images(count));
        }
        vk(
            unsafe { (api.create)(raw, width, height, images(count)) },
            "D3D12 swap chain",
        )?;
        #[cfg(not(feature = "apk"))]
        {
            self.output.capture = capture::Capture::open("D3D12", raw, width, height);
        }
        Ok(None)
    }
    /// Images of another size, with nothing in them. The device has to be idle.
    /// Returns false when the display only takes the first size.
    fn resize(&mut self, raw: *mut c_void, width: u32, height: u32, count: u32) -> Result<bool> {
        #[cfg(feature = "lab")]
        if self.remote.is_some() {
            return Ok(false);
        }
        let api = self.api.ok_or("Missing D3D12 swap chain")?;
        match unsafe { (api.resize)(raw, width, height, images(count)) } {
            -8 => return Ok(false), // VK_ERROR_FEATURE_NOT_PRESENT
            status => vk(status, "D3D12 swap chain resize")?,
        }
        self.output.submitted = None;
        self.drawn = false;
        #[cfg(not(feature = "apk"))]
        if self.output.capture.take().is_some() {
            self.output.capture = capture::Capture::open("D3D12", raw, width, height);
        }
        Ok(true)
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
        crate::trial::frame();
        crate::dxil_spirv::frame();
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
        let caller_id = delivery::current_call();
        Ok(Some(lane.start(true, move || {
            let _origin = delivery::resume(caller_id);
            delivery::event(Mark::PresentJob, frame.into(), 0, 0);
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
        #[cfg(black_steam)]
        let _screenshot = crate::win::screenshot::present(raw);
        #[cfg(not(black_steam))]
        let _screenshot = false;
        #[cfg(not(feature = "apk"))]
        if let Some(capture) = &mut self.capture
            && !_screenshot
        {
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
    pub(in crate::win) fn covers12(&self) -> Option<bool> {
        self.swap.covers()
    }
    pub(in crate::win) fn swap_supports12(&self, id: u128) -> bool {
        self.presenting12() && matches!(id, SUBOBJECT | SWAP1 | SWAP2 | SWAP3 | SWAP4)
    }
    /// Whether a list that leaves the back buffer in this state ends the frame.
    pub(super) fn hands_over(&self, rendering: bool) -> bool {
        rendering && self.presenting12() && self.state == PRESENT && !self.swap.late
    }

    /// Notes that a list draws on the back buffer. A program may do it again
    /// after a list that left the image ready to show, as long as it has not
    /// presented it. The frame that already went out comes back then.
    pub(super) fn draw_back_buffer(&mut self) -> Result<()> {
        self.swap.drawn = true;
        if !self.swap.queued() || !self.local_lists() {
            return Ok(());
        }
        let frame = self.swap.reached.wrapping_add(1);
        #[cfg(not(feature = "apk"))]
        if let Some(capture) = &mut self.swap.output.capture {
            capture.withdraw(frame);
        }
        // Its fence is exported again with the whole frame.
        if self.pending {
            self.complete(true)?;
        }
        self.swap.output.submitted = None;
        self.swap.late = true;
        eprintln!("compat D3D12 draws again on a finished back buffer frame={frame}");
        Ok(())
    }

    pub(super) fn finish_back_buffer(&mut self, image: &dyn Guest) -> Result<()> {
        if self.swap.queued() {
            return Ok(());
        }
        static NOTE: std::sync::Once = std::sync::Once::new();
        NOTE.call_once(|| eprintln!("compat D3D12 finishing back buffer state={:#x}", self.state));
        let ready = self.state == PRESENT;
        self.prepare_frame()?;
        let ranges = self.pipeline.take_ranges();
        let result = if ready && self.swap.drawn {
            self.execute_batch(image, &[Command::GlobalUav])
        } else if ready {
            self.execute_batch(
                image,
                &[
                    Command::Barrier {
                        before: PRESENT,
                        after: RENDER_TARGET,
                    },
                    Command::Clear([0., 0., 0., 1.]),
                    Command::Barrier {
                        before: RENDER_TARGET,
                        after: PRESENT,
                    },
                ],
            )
        } else {
            // A state change alone records no Vulkan command. Start a batch
            // even if the list that drew the image was already submitted.
            self.execute_batch(
                image,
                &[
                    Command::GlobalUav,
                    Command::Barrier {
                        before: self.state,
                        after: PRESENT,
                    },
                ],
            )
        };
        self.pipeline.put_ranges(ranges);
        result?;
        self.buffer_only = false;
        self.submit(jobs::Submit::Swap, None)?;
        Ok(())
    }

    /// Every back buffer that a list can name.
    pub(super) fn targets(&self) -> Vec<u64> {
        let buffers = self.swap.open().iter();
        buffers.map(|buffer| buffer.address).collect()
    }
    pub(super) fn target(&self) -> Object {
        if self.presenting12() {
            self.swap.buffers[self.swap.current]
        } else {
            self.objects[Target as usize]
        }
    }
    #[cold]
    pub(super) fn check_back_buffer(&self, address: u64) -> Result<()> {
        if let Some(index) = self.swap.index(address)
            && index != self.swap.current
        {
            return Err(format!(
                "D3D12 list names back buffer {index}, current {}",
                self.swap.current
            ));
        }
        Ok(())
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
        self.close_buffers12(img)?;
        let swap = &mut self.gpu12.swap;
        if let Some(rect) = swap.windowed_rect.take()
            && self.windows.window_rect(swap.hwnd).is_some()
        {
            self.windows.position(img, swap.hwnd, rect, 0x14)?;
        }
        swap.queue = 0;
        Ok(())
    }

    fn close_buffers12(&mut self, img: &mut Image) -> Result<()> {
        let mut call = Cpu::default();
        for at in 0..self.gpu12.swap.desc[7] as usize {
            call.gpr[1] = self.gpu12.swap.buffers[at].address;
            self.d3d12("Release", &call, img)?;
        }
        Ok(())
    }

    /// Gives the chain its buffers. The objects that an earlier one had serve again.
    fn open_buffers12(&mut self, img: &mut Image, count: u32) -> Result<()> {
        for at in 0..count as usize {
            if self.gpu12.swap.buffers[at].address == 0 {
                self.gpu12.swap.buffers[at] = self.object12(img, Target)?;
            } else {
                retain(&mut self.gpu12.swap.buffers[at])?;
            }
            retain(&mut self.gpu12.objects[Device as usize])?;
        }
        let g = &mut self.gpu12;
        g.swap.desc[7] = count;
        g.swap.current = 0;
        g.state = PRESENT;
        g.announce();
        Ok(())
    }

    /// Makes the images of a chain fit. Those of the right size stay, unless one
    /// has a frame that nobody will show.
    fn fit_images12(&mut self, width: u32, height: u32, count: u32) -> Result<bool> {
        let g = &mut self.gpu12;
        g.complete(true)?;
        let old = &g.texture;
        if [old.width, old.height] == [width, height] && !g.swap.queued() {
            return Ok(true);
        }
        if !g.swap.resize(g.raw, width, height, count)? {
            return Ok(false);
        }
        (g.texture.width, g.texture.height) = (width, height);
        Ok(true)
    }

    /// Buffers of another size, number or format for the same chain. The program has
    /// to let go of the old ones first, and they do not keep their contents.
    fn swap_resize12(&mut self, method: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let sp = cpu.gpr[4];
        let swap = &self.gpu12.swap;
        let old = swap.desc;
        let or = |value: u64, old: u32| if value as u32 == 0 { old } else { value as u32 };
        let count = or(cpu.gpr[2], old[7]);
        let format = or(img.read64(sp + 40)?, old[2]);
        let flags = img.read64(sp + 48)? as u32;
        // A held frame would go to the images of the next size.
        if swap.open().iter().any(|b| b.refs != 1)
            || self.gpu12.held.frames()
            || (flags ^ old[11]) & (0x40 | present::ALLOW_TEARING) != 0
        {
            return Ok(INVALID_CALL);
        }
        let Some((client_width, client_height)) = self.windows.surface(swap.hwnd) else {
            return Ok(INVALID_CALL);
        };
        let width = or(cpu.gpr[8], client_width);
        let height = or(cpu.gpr[9], client_height);
        if !(2..=BUFFERS as u32).contains(&count) {
            return Ok(INVALID_CALL);
        }
        if !(1..=4096).contains(&width)
            || !(1..=4096).contains(&height)
            || !matches!(format, RGBA8 | BGRA8)
            || flags & !(2 | 0x40 | present::ALLOW_TEARING) != 0
        {
            return Ok(dxgi::UNSUPPORTED);
        }
        let mut queue = swap.queue;
        if method == "ResizeBuffers1" {
            let masks = img.read64(sp + 56)?;
            let queues = img.read64(sp + 64)?;
            if masks == 0 || queues == 0 {
                return Ok(INVALID_CALL);
            }
            queue = img.read64(queues)?;
            if !self.gpu12.queue12(queue) {
                return Ok(INVALID_CALL);
            }
            for index in 0..u64::from(count) {
                if words::<1>(img, masks + index * 4)?[0] > 1
                    || img.read64(queues + index * 8)? != queue
                {
                    return Ok(INVALID_CALL);
                }
            }
        }
        if !self.fit_images12(width, height, count)? {
            return Ok(dxgi::UNSUPPORTED);
        }
        self.close_buffers12(img)?;
        self.open_buffers12(img, count)?;
        if queue != self.gpu12.swap.queue {
            let mut call = Cpu::default();
            call.gpr[1] = queue;
            self.d3d12("AddRef", &call, img)?;
            call.gpr[1] = std::mem::replace(&mut self.gpu12.swap.queue, queue);
            self.d3d12("Release", &call, img)?;
        }
        let desc = &mut self.gpu12.swap.desc;
        [desc[0], desc[1], desc[2]] = [width, height, format];
        desc[11] = flags;
        Ok(0)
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
            count @ 2..=16,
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
            let swap = &self.gpu12.swap;
            if swap.queue != 0
                || swap.open().iter().any(|o| o.refs != 0)
                || self.gpu12.held.frames()
            {
                return Ok(false);
            }
            if !self.fit_images12(width, height, count)? {
                return Ok(false);
            }
            let object = &mut self.gpu12.queues.get_mut(&queue);
            retain(&mut object.as_mut().ok_or("missing swap queue")?.0)?;
            self.open_buffers12(img, count)?;
            let swap = &mut self.gpu12.swap;
            swap.queue = queue;
            swap.hwnd = hwnd;
            swap.desc = desc;
            swap.fullscreen = fullscreen;
            swap.windowed_rect = None;
            swap.background = [0; 4];
            swap.frames = 0;
            swap.reached = 0;
            swap.wait = None;
            swap.turn = None;
            swap.latency = 1;
            return Ok(true);
        }
        let g = &mut self.gpu12;
        let mut chain = Chain {
            queue,
            fullscreen,
            latency: 1,
            hwnd,
            desc,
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
        g.texture = Texture {
            width,
            height,
            render_target: true,
        };
        g.swap = chain;
        self.open_buffers12(img, count)?;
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
        let _call = delivery::dispatcher(
            method,
            img.tid,
            || img.read64(cpu.gpr[4]).unwrap_or(0),
            &cpu.gpr,
        );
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
                let refs = retain(buffer)?;
                let address = buffer.address;
                img.put64(d, address)?;
                g.publish_references(address, refs);
            }
            "GetDevice" => return g.owner(img, b, c),
            "GetHwnd" if b != 0 => img.put64(b, swap.hwnd)?,
            "GetFullscreenDesc" if b != 0 => write(img, b, &swap.fullscreen)?,
            "SetFullscreenState" => {
                let full = b as u32 != 0;
                if !full && c != 0 {
                    return Ok(INVALID_CALL);
                }
                let Some(before) = self.windows.window_rect(swap.hwnd) else {
                    return Ok(INVALID_CALL);
                };
                if full == (swap.fullscreen[4] == 0) {
                    return Ok(0);
                }
                let rect = if full {
                    let [w, h, ..] = swap.desc;
                    [0, 0, w as i32, h as i32]
                } else {
                    swap.windowed_rect.unwrap_or(before)
                };
                if self.windows.position(img, swap.hwnd, rect, 0x14)? == 0 {
                    return Ok(INVALID_CALL);
                }
                swap.windowed_rect = full.then_some(before);
                swap.fullscreen[4] = u32::from(!full);
            }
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
                    let handle =
                        sync::FrameWait::open(&mut swap.wait, &mut self.sync, swap.latency);
                    swap.turn = swap.wait.as_ref().and_then(sync::FrameWait::turn);
                    handle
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
                let [width, height, ..] = words::<7>(img, b)?.map(|n| n as i32);
                let hwnd = swap.hwnd;
                // SWP_NOMOVE, SWP_NOZORDER and SWP_NOACTIVATE
                self.windows
                    .position(img, hwnd, [0, 0, width, height], 0x16)?;
            }
            "ResizeBuffers" | "ResizeBuffers1" => return self.swap_resize12(method, cpu, img),
            "GetDesc1" if b != 0 => write(img, b, &swap.desc)?,
            "GetDesc" if b != 0 => {
                let mut desc = [0; 18];
                desc[..2].copy_from_slice(&swap.desc[..2]);
                desc[2..4].copy_from_slice(&swap.fullscreen[..2]);
                desc[4] = swap.desc[2];
                desc[5..7].copy_from_slice(&swap.fullscreen[2..4]);
                desc[7..11].copy_from_slice(&swap.desc[4..8]);
                desc[14] = swap.fullscreen[4];
                desc[15] = swap.desc[9];
                desc[16] = swap.desc[11];
                write(img, b, &desc)?;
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
                if !swap.valid_present(b as u32, c as u32) {
                    return Ok(INVALID_CALL);
                }
                if method == "Present1" && !flight::present_parameters(img, d) {
                    return Ok(INVALID_CALL);
                }
                if g.removed {
                    return Ok(dxgi::DEVICE_REMOVED);
                }
                if c as u32 == 1 {
                    return Ok(0);
                }
                if g.hold_present(b as u32, c as u32) {
                    return Ok(0);
                }
                #[cfg(feature = "lab")]
                if g.swap.remote.is_some() && !g.swap.queued() {
                    return Ok(INVALID_CALL);
                }
                g.finish_back_buffer(img)?;
                let swap = &mut g.swap;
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
        if !g.swap.valid_present(interval, flags)
            || g.state != PRESENT
            || !g.swap.queued()
            || !g.held.is_empty()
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
        self.sync.wake |= self.gpu12.swap.shown(self.gpu12.swap.frames);
        self.gpu12.queue.report_frame(self.gpu12.swap.frames);
        self.present_feedback12(pad);
    }
    pub(super) fn present_feedback12(&mut self, pad: Option<BlackPad>) {
        let swap = &mut self.gpu12.swap;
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

#[cfg(test)]
impl Chain {
    pub(super) fn show(&mut self, full: bool) {
        self.api = unsafe { black_swap12.as_ref() };
        self.fullscreen[4] = u32::from(!full);
    }
}

#[test]
fn a_list_names_a_different_back_buffer() {
    let mut g = Graphics::default();
    g.swap.api = unsafe { black_swap12.as_ref() };
    g.swap.desc[7] = 2;
    g.swap.buffers[1] = Object {
        address: 0x40000,
        refs: 1,
    };
    let barrier = |g: &mut Graphics, id| {
        let error = g.barrier(0, id, [0, PRESENT, RENDER_TARGET]).unwrap_err();
        String::from(error)
    };
    assert!(barrier(&mut g, 0x40000).contains("back buffer 1, current 0"));
    assert!(!barrier(&mut g, 0x50000).contains("back buffer"));
}

#[test]
fn tearing_requires_a_windowed_chain() -> Result<()> {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    let swap = &mut sys.gpu12.swap;
    swap.api = unsafe { black_swap12.as_ref() };
    swap.desc[7] = 2;
    swap.desc[11] = present::ALLOW_TEARING;
    swap.frames = 5;
    swap.current = 1;
    let mut cpu = Cpu::default();
    cpu.gpr[8] = 0x200;
    assert!(!swap.valid_present(0, 0x200));
    assert!(swap.valid_present(1, 0));
    assert_eq!(sys.swap_call12("Present", &cpu, &mut img)?, INVALID_CALL);
    let swap = &mut sys.gpu12.swap;
    assert_eq!((swap.frames, swap.current), (5, 1));
    swap.fullscreen[4] = 1;
    assert!(swap.valid_present(0, 0x200));
    Ok(())
}

#[test]
fn a_resolve_names_a_different_back_buffer() {
    let mut g = Graphics::default();
    g.swap.api = unsafe { black_swap12.as_ref() };
    g.swap.desc[7] = 2;
    g.swap.buffers[1] = Object {
        address: 0x40000,
        refs: 1,
    };
    let mut src = surfaces::test_texture(0, RESOLVE_SOURCE);
    src.desc[8] = RGBA8;
    src.desc[9] = 4;
    g.surfaces.insert(src.key.handle, src);
    let region = surfaces::Region {
        src: 1,
        src_subresource: 0,
        dst: 0x40000,
        subresource: 0,
        format: RGBA8,
        mode: 3,
        rect: None,
        at: None,
    };
    let error = String::from(g.resolve_region(region, false).err().unwrap());
    assert!(error.contains("back buffer 1, current 0"), "{error}");
}

#[test]
fn a_queued_present_can_wake_the_dispatcher_without_a_fence() -> Result<()> {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    sys.gpu12.swap.desc[11] = 0x40;
    sys.gpu12.swap.latency = 1;
    let cpu = Cpu::default();
    let handle = sys.swap_call12("GetFrameLatencyWaitableObject", &cpu, &mut img)?;
    let _pending = sys.sync.pool_wait(handle, None)?;
    let g = &mut sys.gpu12;
    assert!(!g.expecting());
    g.queue.presents = 1;
    assert!(g.expecting());
    g.queue.presents = 0;
    g.swap.reached = u32::MAX;
    g.scan |= g.swap.shown(0);
    assert!(g.arrive());
    assert!(!g.arrive() && !g.expecting());
    Ok(())
}
