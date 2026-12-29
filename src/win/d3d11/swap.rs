pub(super) mod flight;
use super::*;
use crate::win::dxgi::present;
use crate::win::xinput::BlackPad;
use dxgi::jobs::{Backend, Job};

#[repr(C)]
pub(super) struct Presenter {
    pub(super) create: unsafe extern "C" fn(*mut c_void, u32, u32, u32) -> i32,
    pub(super) flip: unsafe extern "C" fn(*mut c_void, *mut BlackPad, *mut i32) -> i32,
    pub(super) drain: unsafe extern "C" fn(*mut c_void, *mut f64, *mut i32) -> i32,
    resize: unsafe extern "C" fn(*mut c_void, u32, u32, u32) -> i32,
}

unsafe extern "C" {
    pub(super) static black_swap: *const Presenter;
    fn black_gpu_pending11(raw: *mut c_void) -> i32;
}

#[derive(Default)]
pub(super) struct Chain {
    pub(super) meter: present::Meter,
    pub(super) buffers: u32,
    count: u64,
    pub(super) info: [u32; 12],
    hwnd: u64,
    mode: [u32; 5],
    latency: u32,
    wait: Option<sync::FrameWait>,
    presenter: Option<&'static Presenter>,
    #[cfg(not(feature = "apk"))]
    capture: Option<Box<crate::win::capture::Capture>>,
}

/// How many images take the place of the buffers of a chain. The first two
/// effects copy one buffer to the screen, and nothing may count on what it
/// holds afterwards.
fn buffers(effect: u32, count: u32) -> Option<u32> {
    match (effect, count) {
        (0, 1..=16) => Some(count.clamp(2, 3)),
        (3 | 4, 2..=3) => Some(count),
        _ => None,
    }
}

impl Graphics {
    /// A frame was shown, by the dispatcher or by the thread that has the device.
    fn presented11(&mut self) {
        self.material.invalidate_target_reads();
        // The program no longer has the buffer, unless it was copied.
        let copied = self.chain.info[9] == 0 && self.draw.render_target;
        self.draw.render_target = self.material.offscreen_bound() || copied;
        self.chain.count += 1;
        crate::trial::frame();
        crate::dxil_spirv::frame();
    }

    pub(in crate::win) fn chain_flags(&self) -> u32 {
        self.chain.info[11]
    }
}

impl System {
    pub(in crate::win) fn swap_supports11(&self, id: u128) -> bool {
        self.gpu.chain.buffers != 0
            && matches!(
                id,
                0xa6f19229d6186cbb4d58f9de3d3e0379
                    | 0xaaf4e6cf550a3a9848760d42790a45f7
                    | 0xe78db99f597931b34946199fa8be2ac4
            )
    }
    pub(in crate::win) fn swap_owner11(
        &mut self,
        image: &mut Image,
        id: u128,
        out: u64,
    ) -> Result<u64> {
        image.put64(out, 0)?;
        let ptr = match id {
            DEVICE | dxgi::IUNKNOWN => self.gpu.device,
            DXGI_DEVICE | dxgi::OBJECT => self.dxgi_interface11(image)?,
            _ => return Ok(0x80004002),
        };
        self.gpu.add_ref(false)?;
        image.put64(out, ptr)?;
        Ok(0)
    }
    pub(in crate::win) fn swap_create(
        &mut self,
        image: &Image,
        cpu: &Cpu,
        modern: bool,
    ) -> Result<bool> {
        let device = cpu.gpr[2];
        let desc = cpu.gpr[if modern { 9 } else { 8 }];
        let g = &mut self.gpu;
        if std::env::var_os("BLACK_LOG").is_some() {
            let valid = device != 0 && device == g.device;
            let busy = g.target != 0 || g.chain.buffers != 0;
            if modern {
                let info = words::<12>(image, desc)?;
                let fullscreen = image.read64(cpu.gpr[4] + 40)?;
                let output = image.read64(cpu.gpr[4] + 48)? != 0;
                let mode = (fullscreen != 0)
                    .then(|| words::<5>(image, fullscreen))
                    .transpose()?;
                eprintln!(
                    "compat DXGI D3D11 chain1 {info:x?} mode={mode:x?} output={output} valid={valid} busy={busy}"
                );
            } else {
                let info = words::<11>(image, desc)?;
                let mode = words::<3>(image, desc + 56)?;
                eprintln!(
                    "compat DXGI D3D11 chain {info:x?} mode={mode:x?} valid={valid} busy={busy}"
                );
            }
        }
        if device == 0 || device != g.device || g.target != 0 || g.chain.buffers != 0 {
            return Ok(false);
        }
        let mut mode = [0, 0, 0, 0, 1];
        let (hwnd, mut info) = if modern {
            let fullscreen = image.read64(cpu.gpr[4] + 40)?;
            if image.read64(cpu.gpr[4] + 48)? != 0 {
                return Ok(false);
            }
            if fullscreen != 0 {
                mode = words(image, fullscreen)?;
                if !matches!(mode, [_, _, 0, 0, 1]) {
                    return Ok(false);
                }
            }
            (cpu.gpr[8], words::<12>(image, desc)?)
        } else {
            let [
                width,
                height,
                numerator,
                denominator,
                format,
                0,
                0,
                1,
                0,
                usage,
                count,
            ] = words(image, desc)?
            else {
                return Ok(false);
            };
            let [1, effect, flags] = words(image, desc + 56)? else {
                return Ok(false);
            };
            mode[0] = numerator;
            mode[1] = denominator;
            (
                image.read64(desc + 48)?,
                [
                    width, height, format, 0, 1, 0, usage, count, 0, effect, 0, flags,
                ],
            )
        };
        let [
            width,
            height,
            format @ (28 | 87),
            0,
            1,
            0,
            0x20 | 0x30,
            count,
            0 | 1,
            effect,
            0 | 3,
            flags,
        ] = info
        else {
            return Ok(false);
        };
        let Some(buffers) = buffers(effect, count) else {
            return Ok(false);
        };
        if flags & !(0x42 | present::ALLOW_TEARING) != 0
            || flags & present::ALLOW_TEARING != 0 && !present::local()
        {
            return Ok(false);
        }
        let Some((client_width, client_height)) = self.windows.surface(hwnd) else {
            return Ok(false);
        };
        let width = if width == 0 { client_width } else { width };
        let height = if height == 0 { client_height } else { height };
        if !(1..=4096).contains(&width) || !(1..=4096).contains(&height) {
            return Ok(false);
        }
        info[0] = width;
        info[1] = height;
        g.chain.mode = mode;
        g.chain.latency = 1;
        g.chain.info = info;
        g.chain.hwnd = hwnd;
        g.format = format;
        #[cfg(feature = "lab")]
        if let Some(client) = g.draw.remote.as_mut() {
            // The Android presentation queue is independent of the guest DXGI buffer count.
            let buffered = std::env::var("BLACK_LAB_BUFFERED11").as_deref() == Ok("1");
            let slots = if buffered { 3 } else { buffers };
            client.target(width, height, slots)?;
            if self.guest_debug {
                eprintln!(
                    "compat display11 buffers={count} slots={slots} width={width} height={height} format={format}"
                );
            }
            g.width = width;
            g.height = height;
            g.chain.buffers = buffers;
            return Ok(true);
        }
        #[cfg(not(feature = "apk"))]
        if !present::local()
            && std::env::var_os("BLACK_OFFSCREEN").as_deref() != Some(std::ffi::OsStr::new("1"))
        {
            return Ok(false);
        }
        let Some(api) = (unsafe { black_swap.as_ref() }) else {
            return Ok(false);
        };
        check(
            unsafe { (api.create)(g.raw, width, height, buffers) },
            "swap chain",
        )?;
        g.width = width;
        g.height = height;
        g.chain.buffers = buffers;
        g.chain.presenter = Some(api);
        g.chain.meter.enable(self.load.is_some());
        #[cfg(not(feature = "apk"))]
        {
            g.chain.capture = crate::win::capture::Capture::open("D3D11", g.raw, width, height);
        }
        Ok(true)
    }
    /// Buffers of another size for the same chain. As in Windows, the guest has to
    /// let go of the old ones first, and they do not keep their contents.
    pub(in crate::win) fn swap_resize11(&mut self, cpu: &Cpu, image: &Image) -> Result<u64> {
        let g = &mut self.gpu;
        if g.chain.buffers == 0 {
            return Ok(0x887a0001);
        }
        let old = g.chain.info;
        let sp = cpu.gpr[4];
        let or = |value: u64, old: u32| if value as u32 == 0 { old } else { value as u32 };
        let count = or(cpu.gpr[2], old[7]);
        let format = or(image.read64(sp + 40)?, old[2]);
        let flags = image.read64(sp + 48)? as u32;
        if g.target != 0 || (flags ^ old[11]) & (0x40 | present::ALLOW_TEARING) != 0 {
            return Ok(dxgi::INVALID_CALL);
        }
        let Some((client_width, client_height)) = self.windows.surface(g.chain.hwnd) else {
            return Ok(dxgi::INVALID_CALL);
        };
        let width = or(cpu.gpr[8], client_width);
        let height = or(cpu.gpr[9], client_height);
        #[cfg(feature = "lab")]
        if g.draw.remote.is_some() {
            return Ok(dxgi::UNSUPPORTED);
        }
        let Some(api) = g.chain.presenter else {
            return Ok(dxgi::UNSUPPORTED);
        };
        let Some(buffers) = buffers(old[9], count) else {
            return Ok(dxgi::UNSUPPORTED);
        };
        if !(1..=4096).contains(&width)
            || !(1..=4096).contains(&height)
            || !matches!(format, 28 | 87)
            || flags & !(0x42 | present::ALLOW_TEARING) != 0
        {
            return Ok(dxgi::UNSUPPORTED);
        }
        match unsafe { (api.resize)(g.raw, width, height, buffers) } {
            -8 => return Ok(dxgi::UNSUPPORTED), // The display only takes one size.
            status => check(status, "swap chain resize")?,
        }
        g.submitted = false;
        g.format = format;
        g.width = width;
        g.height = height;
        g.chain.buffers = buffers;
        [g.chain.info[0], g.chain.info[1], g.chain.info[2]] = [width, height, format];
        [g.chain.info[7], g.chain.info[11]] = [count, flags];
        #[cfg(not(feature = "apk"))]
        if g.chain.capture.take().is_some() {
            g.chain.capture = crate::win::capture::Capture::open("D3D11", g.raw, width, height);
        }
        self.gpu.material.invalidate_target_reads();
        Ok(0)
    }
    pub(in crate::win) fn swap_info11(
        &mut self,
        image: &mut Image,
        method: &str,
        b: u64,
        c: u64,
    ) -> Result<u64> {
        let chain = &mut self.gpu.chain;
        if chain.buffers == 0 {
            return Ok(0x887a0001);
        }
        let [w, h, format, _, _, _, usage, count, _, effect, _, flags] = chain.info;
        let put = |img: &mut Image, addr: u64, data: &[u32]| -> Result<()> {
            let p = img.writable(addr, data.len() * 4)?;
            for (out, v) in img.mem[p..p + data.len() * 4]
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(data)
            {
                *out = v.to_le_bytes();
            }
            Ok(())
        };
        match method {
            "GetDesc1" if b != 0 => put(image, b, &chain.info)?,
            "GetFullscreenDesc" if b != 0 => put(image, b, &chain.mode)?,
            "GetFrameLatencyWaitableObject" => {
                return Ok(if flags & 0x40 == 0 {
                    0
                } else {
                    sync::FrameWait::open(&mut chain.wait, &mut self.sync, chain.latency)
                });
            }
            "SetMaximumFrameLatency" | "GetMaximumFrameLatency" if flags & 0x40 == 0 => {
                return Ok(dxgi::INVALID_CALL);
            }
            "SetMaximumFrameLatency" if (1..=16).contains(&(b as u32)) => {
                chain.latency = b as u32;
                if let Some(wait) = &chain.wait {
                    wait.update(&mut self.sync, Some(chain.latency));
                }
            }
            "GetMaximumFrameLatency" if b != 0 => put(image, b, &[chain.latency])?,
            "GetDesc" if b != 0 => {
                put(
                    image,
                    b,
                    &[
                        w,
                        h,
                        chain.mode[0],
                        chain.mode[1],
                        format,
                        0,
                        0,
                        1,
                        0,
                        usage,
                        count,
                        0,
                        0,
                        0,
                        1,
                        effect,
                        flags,
                        0,
                    ],
                )?;
                image.put64(b + 48, chain.hwnd)?;
            }
            "GetHwnd" if b != 0 => image.put64(b, chain.hwnd)?,
            "GetLastPresentCount" if b != 0 => put(image, b, &[chain.count as u32])?,
            "GetFullscreenState" => {
                if b != 0 {
                    put(image, b, &[0])?;
                }
                if c != 0 {
                    image.put64(c, 0)?;
                }
            }
            "GetSourceSize" if b != 0 && c != 0 => {
                put(image, b, &[w])?;
                put(image, c, &[h])?;
            }
            _ => return Ok(dxgi::INVALID_ARG),
        }
        Ok(0)
    }
    pub(in crate::win) fn swap_buffer(&mut self, image: &mut Image, out: u64) -> Result<u64> {
        if self.gpu.target == 0 {
            self.init_target11(image)?;
        } else {
            self.gpu.target_refs.retain(false)?;
        }
        image.put64(out, self.gpu.target)?;
        Ok(0)
    }
    fn prepare_present11(&mut self) -> Result<()> {
        if self.gpu.material.extra_bound() && !self.gpu.material.offscreen_bound() {
            self.gpu.set_attachment11(0)?;
        }
        Ok(())
    }

    pub(in crate::win) fn present_job11(
        &mut self,
        interval: u32,
        flags: u32,
    ) -> Result<Option<Job>> {
        let started = self.load.as_ref().map(|_| load::frame::Stamp::now());
        self.prepare_present11()?;
        let lane = &mut self.dxgi.devices[0];
        #[cfg(feature = "lab")]
        if let Some(mut remote) = self.gpu.draw.remote.take() {
            return Ok(Some(lane.start(true, move || {
                let mut times = Vec::new();
                let pad = remote.present(|ptr, id, ticks| {
                    times.push((ptr, id, ticks));
                    Ok(())
                });
                move |sys: &mut System| {
                    sys.gpu.draw.remote = Some(remote);
                    let pad = pad?;
                    for (ptr, id, ticks) in times {
                        sys.gpu.queries.cache(ptr, id, ticks)?;
                    }
                    sys.update_pad(0, pad);
                    sys.finish_present11(started);
                    Ok(())
                }
            })));
        }
        let mut flip = Flip::take(&mut self.gpu)?;
        Ok(Some(lane.start(true, move || {
            let pad = flip.run(interval, flags);
            move |sys: &mut System| {
                flip.restore(&mut sys.gpu);
                sys.update_pad(0, pad?);
                sys.finish_present11(started);
                Ok(())
            }
        })))
    }

    pub(in crate::win) fn swap_present(&mut self, interval: u32, flags: u32) -> Result<u64> {
        let started = self.load.as_ref().map(|_| load::frame::Stamp::now());
        self.prepare_present11()?;
        #[cfg(feature = "lab")]
        if let Some(remote) = self.gpu.draw.remote.as_mut() {
            let queries = &mut self.gpu.queries;
            let state = remote.present(|ptr, id, ticks| queries.cache(ptr, id, ticks))?;
            self.update_pad(0, state);
            self.finish_present11(started);
            return Ok(0);
        }
        let mut flip = Flip::take(&mut self.gpu)?;
        let pad = flip.run(interval, flags);
        flip.restore(&mut self.gpu);
        self.update_pad(0, pad?);
        self.finish_present11(started);
        Ok(0)
    }

    fn finish_present11(&mut self, started: Option<crate::win::load::frame::Stamp>) {
        self.gpu.presented11();
        if let (Some(load), Some(start)) = (&mut self.load, started) {
            self.gpu
                .chain
                .meter
                .publish(&mut load.frame11, start, self.gpu.raw);
            let elapsed = load.frame11.publish(start);
            load.present11(self.gpu.chain.count, elapsed);
        }
        if self.guest_debug && self.gpu.chain.count.is_power_of_two() {
            eprintln!("compat present d3d11 count={}", self.gpu.chain.count);
        }
        if let Some(wait) = &self.gpu.chain.wait {
            wait.update(&mut self.sync, None);
        }
    }
    #[cfg(any(feature = "lab", feature = "apk"))]
    pub(crate) fn frame_report(&mut self) -> Result<Option<String>> {
        self.reclaim11()?;
        #[cfg(feature = "lab")]
        if let Some(mut remote) = self.gpu.draw.remote.take() {
            return remote.finish().map(Some);
        }
        let stats = &self.gpu.chain;
        let Some(api) = stats.presenter else {
            return Ok(None);
        };
        let (mut fps, mut queued) = (0., 0);
        check(
            unsafe { (api.drain)(self.gpu.raw, &mut fps, &mut queued) },
            "final presentation",
        )?;
        if present::local() {
            return Ok(Some(format!("local frames={} api=11", stats.count)));
        }
        let mode = if queued != 0 { 'B' } else { 'A' };
        Ok(Some(format!(
            "Direct3D 11 · {mode} · {} frames at {fps:.1} FPS",
            stats.count
        )))
    }
}

struct Flip {
    gpu: Backend,
    api: &'static Presenter,
    submitted: bool,
    #[cfg(not(feature = "apk"))]
    capture: Option<Box<crate::win::capture::Capture>>,
    #[cfg(not(feature = "apk"))]
    frame: u32,
}

impl Flip {
    fn take(g: &mut Graphics) -> Result<Self> {
        Ok(Self {
            gpu: Backend(g.raw),
            api: g.chain.presenter.ok_or("missing presenter")?,
            submitted: g.submitted,
            #[cfg(not(feature = "apk"))]
            capture: g.chain.capture.take(),
            #[cfg(not(feature = "apk"))]
            frame: g.chain.count.wrapping_add(1) as u32,
        })
    }
    fn run(&mut self, interval: u32, flags: u32) -> Result<Option<BlackPad>> {
        let raw = self.gpu.raw();
        if self.submitted {
            check(unsafe { black_gpu_resume11(raw, 1) }, "resume")?;
            self.submitted = false;
        }
        present::policy(raw, interval, flags);
        #[cfg(black_steam)]
        let _screenshot = crate::win::screenshot::present(raw);
        #[cfg(not(black_steam))]
        let _screenshot = false;
        #[cfg(not(feature = "apk"))]
        if let Some(capture) = &mut self.capture
            && !_screenshot
        {
            check(capture.submit(raw, self.frame), "frame capture copy")?;
        }
        let mut pad = BlackPad::default();
        let mut connected = 0;
        check(
            unsafe { (self.api.flip)(raw, &mut pad, &mut connected) },
            "present",
        )?;
        #[cfg(not(feature = "apk"))]
        if let Some(capture) = &mut self.capture {
            capture.completed(raw);
        }
        self.submitted = unsafe { black_gpu_pending11(raw) != 0 };
        Ok((connected != 0).then_some(pad))
    }
    fn restore(self, g: &mut Graphics) {
        g.submitted = self.submitted;
        #[cfg(not(feature = "apk"))]
        {
            g.chain.capture = self.capture;
        }
    }
}

impl System {
    pub(in crate::win) fn command_job11(&mut self, method: &str, cpu: &Cpu) -> Result<Option<Job>> {
        let g = &mut self.gpu;
        if cpu.gpr[1] == 0 || cpu.gpr[1] != g.context || g.raw.is_null() {
            return Ok(None);
        }
        let lane = &mut self.dxgi.devices[0];
        let gpu = Backend(g.raw);
        if method == "Flush" {
            #[cfg(feature = "lab")]
            if let Some(mut remote) = g.draw.remote.take() {
                return Ok(Some(lane.start(true, move || {
                    let result = remote.flush();
                    move |sys: &mut System| {
                        sys.gpu.draw.remote = Some(remote);
                        result
                    }
                })));
            }
            return Ok(Some(lane.start(true, move || {
                let mut pending = 0;
                let status = unsafe { black_gpu_flush11(gpu.raw(), &mut pending) };
                move |sys: &mut System| {
                    check(status, "flush")?;
                    sys.gpu.submitted = pending != 0;
                    Ok(())
                }
            })));
        }
        if g.submitted
            && matches!(
                method,
                "Draw"
                    | "DrawInstanced"
                    | "DrawIndexed"
                    | "DrawIndexedInstanced"
                    | "ClearDepthStencilView"
                    | "ClearRenderTargetView"
                    | "Dispatch"
                    | "UpdateSubresource"
            )
        {
            return Ok(Some(lane.start(false, move || {
                let status = unsafe { black_gpu_resume11(gpu.raw(), 0) };
                move |sys: &mut System| {
                    check(status, "resume")?;
                    sys.gpu.submitted = false;
                    Ok(())
                }
            })));
        }
        Ok(None)
    }
}
