use super::*;
use crate::win::xinput::BlackPad;

#[repr(C)]
pub(super) struct Presenter {
    pub(super) create: unsafe extern "C" fn(*mut c_void, u32, u32, u32) -> i32,
    pub(super) flip: unsafe extern "C" fn(*mut c_void, *mut BlackPad, *mut i32) -> i32,
    pub(super) drain: unsafe extern "C" fn(*mut c_void, *mut f64, *mut i32) -> i32,
}

unsafe extern "C" {
    pub(super) static black_swap: *const Presenter;
}

#[derive(Default)]
pub(super) struct Chain {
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
            count @ 2..=3,
            0 | 1,
            3 | 4,
            0 | 3,
            0 | 2 | 0x40 | 0x42,
        ] = info
        else {
            return Ok(false);
        };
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
            let slots = if buffered { 3 } else { count };
            client.target(width, height, slots)?;
            if self.guest_debug {
                eprintln!(
                    "compat display11 buffers={count} slots={slots} width={width} height={height} format={format}"
                );
            }
            g.width = width;
            g.height = height;
            g.chain.buffers = count;
            return Ok(true);
        }
        #[cfg(not(feature = "apk"))]
        if std::env::var_os("BLACK_OFFSCREEN").as_deref() != Some(std::ffi::OsStr::new("1")) {
            return Ok(false);
        }
        let Some(api) = (unsafe { black_swap.as_ref() }) else {
            return Ok(false);
        };
        check(
            unsafe { (api.create)(g.raw, width, height, count) },
            "swap chain",
        )?;
        g.width = width;
        g.height = height;
        g.chain.buffers = count;
        g.chain.presenter = Some(api);
        #[cfg(not(feature = "apk"))]
        {
            g.chain.capture = crate::win::capture::Capture::open("D3D11", g.raw, width, height);
        }
        Ok(true)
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
    pub(in crate::win) fn swap_present(&mut self) -> Result<u64> {
        let started = self
            .load
            .as_ref()
            .map(|_| crate::win::load::frame::Stamp::now());
        if self.gpu.material.extra_bound() && !self.gpu.material.offscreen_bound() {
            self.set_attachment11(0)?;
        }
        let mut pad = BlackPad::default();
        let mut connected = 0;
        #[cfg(feature = "lab")]
        if let Some(remote) = self.gpu.draw.remote.as_mut() {
            let state = remote.present(&mut self.gpu.queries)?;
            self.update_pad(0, state);
            self.finish_present11(started);
            return Ok(0);
        }
        if self.gpu.submitted {
            self.gpu.resume(true)?;
        }
        let api = self.gpu.chain.presenter.ok_or("missing presenter")?;
        #[cfg(not(feature = "apk"))]
        if let Some(capture) = &mut self.gpu.chain.capture {
            let frame = self.gpu.chain.count.wrapping_add(1) as u32;
            check(capture.submit(self.gpu.raw, frame), "frame capture copy")?;
        }
        check(
            unsafe { (api.flip)(self.gpu.raw, &mut pad, &mut connected) },
            "present",
        )?;
        #[cfg(not(feature = "apk"))]
        if let Some(capture) = &mut self.gpu.chain.capture {
            capture.completed(self.gpu.raw);
        }
        self.update_pad(0, (connected != 0).then_some(pad));
        self.finish_present11(started);
        Ok(0)
    }

    fn finish_present11(&mut self, started: Option<crate::win::load::frame::Stamp>) {
        self.gpu.material.invalidate_target_reads();
        self.gpu.draw.render_target = self.gpu.material.offscreen_bound();
        self.gpu.chain.count += 1;
        if let (Some(load), Some(start)) = (&mut self.load, started) {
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
        let mode = if queued != 0 { 'B' } else { 'A' };
        Ok(Some(format!(
            "Direct3D 11 · {mode} · {} cuadros a {fps:.1} FPS",
            stats.count
        )))
    }
}
