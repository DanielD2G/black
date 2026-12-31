use super::{Cpu, Image, System, cgl, gl, set_error};
use crate::win::{SYMBOLS, byte_string, windows::Windows};
use std::collections::BTreeMap;
use std::rc::Rc;

const INVALID_HANDLE: u32 = 6;
const NO_MEMORY: u32 = 8;
const INVALID_PARAMETER: u32 = 87;
const BUSY: u32 = 170;
const INVALID_FORMAT: u32 = 2000;
const MAX_PIXELS: usize = 16 << 20;
const FORMAT: [u8; 40] = {
    let mut p = [0; 40];
    p[0] = 40;
    p[2] = 1;
    p[4] = 0x25; // PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER
    p[5] = 4; // PFD_SWAP_COPY
    p[9] = 32;
    p[10] = 8;
    p[11] = 16;
    p[12] = 8;
    p[13] = 8;
    p[14] = 8;
    p[16] = 8;
    p[17] = 24;
    p[23] = 24;
    p[24] = 8;
    p
};

#[derive(Clone, Copy)]
struct Binding {
    rc: u64,
    dc: u64,
    window: u64,
}

#[derive(Default)]
pub(in crate::win) struct State {
    manager: Option<Rc<cgl::Context>>,
    drawables: BTreeMap<u64, Option<cgl::Frame>>,
    contexts: BTreeMap<u64, gl::Context>,
    current: BTreeMap<u32, Binding>,
    next: u32,
    buffers: super::program::Pool,
    strings: BTreeMap<u32, u64>,
    #[cfg(target_os = "android")]
    screen: cgl::Screen,
    staging: Vec<u32>,
    readback: Vec<u8>,
}

pub(in crate::win) fn exports(op: &str) -> bool {
    matches!(
        op,
        "wglCreateContext"
            | "wglCreateLayerContext"
            | "wglDeleteContext"
            | "wglGetCurrentContext"
            | "wglGetCurrentDC"
            | "wglMakeCurrent"
            | "wglGetProcAddress"
            | "wglChoosePixelFormat"
            | "wglDescribePixelFormat"
            | "wglGetPixelFormat"
            | "wglSetPixelFormat"
            | "wglSwapBuffers"
            | "wglSwapLayerBuffers"
    ) || gl::exports(op)
}

/// What only `wglGetProcAddress` gives.
pub(in crate::win) const EXTENSIONS: [&str; 5] = [
    "glBlendColorEXT",
    "glBlendEquationEXT",
    "glBlendFuncSeparateEXT",
    "wglGetExtensionsStringARB",
    "wglGetExtensionsStringEXT",
];

fn choose(img: &Image, ptr: u64) -> Result<u64, u32> {
    let start = img.offset(ptr, 40).map_err(|_| INVALID_PARAMETER)?;
    let p = &img.mem[start..start + 40];
    if p[..4] != FORMAT[..4] {
        return Err(INVALID_PARAMETER);
    }
    let flags = u32::from_le_bytes(p[4..8].try_into().unwrap());
    if p[8] != 0
        || p[26] != 0
        || flags & (8 | 16) != 0
        || (flags & 2 != 0 && flags & 0x8000_0000 == 0)
    {
        return Err(INVALID_FORMAT);
    }
    Ok(1)
}

impl State {
    fn create(&mut self) -> Result<u64, u32> {
        if self.contexts.len() >= 64 {
            return Err(NO_MEMORY);
        }
        if self.manager.is_none() {
            self.manager = Some(Rc::new(cgl::Context::create(None).ok_or(50u32)?));
        }
        let native = cgl::Context::create(self.manager.as_deref()).ok_or(NO_MEMORY)?;
        self.next = self.next.checked_add(1).ok_or(NO_MEMORY)?;
        let handle = 0x4700_0000 + u64::from(self.next);
        self.contexts
            .insert(handle, gl::Context::new(native, self.buffers.clone()));
        Ok(handle)
    }

    fn resize(&mut self, key: u64, size: [i32; 2], windows: &Windows) -> Result<(), u32> {
        let slot = self.drawables.get(&key).ok_or(INVALID_FORMAT)?;
        if slot.as_ref().is_some_and(|f| f.size == size) {
            return Ok(());
        }
        if !size.iter().all(|&v| (1..=16384).contains(&v)) {
            return Err(INVALID_PARAMETER);
        }
        self.drawables.retain(|&hwnd, _| windows.is_window(hwnd));
        let pixels = |[w, h]: [i32; 2]| w as usize * h as usize;
        let used: usize = self
            .drawables
            .iter()
            .filter(|&(&hwnd, _)| hwnd != key)
            .filter_map(|(_, slot)| slot.as_ref())
            .map(|f| pixels(f.size))
            .sum();
        if used + pixels(size) > MAX_PIXELS {
            return Err(NO_MEMORY);
        }
        let manager = self.manager.as_ref().ok_or(INVALID_HANDLE)?;
        let frame = cgl::Frame::new(manager, size).ok_or(NO_MEMORY)?;
        self.drawables.insert(key, Some(frame));
        Ok(())
    }

    fn flush(&self, binding: Binding) -> Result<(), u32> {
        let context = &self.contexts[&binding.rc];
        if context.drawing {
            return Err(BUSY);
        }
        #[cfg(target_os = "macos")]
        context.native.enter().ok_or(INVALID_HANDLE)?.flush();
        #[cfg(target_os = "android")]
        if let Some(Some(frame)) = self.drawables.get(&binding.window) {
            context.native.bind(frame).ok_or(INVALID_HANDLE)?.flush();
        }
        Ok(())
    }

    fn make_current(&mut self, windows: &Windows, tid: u32, dc: u64, rc: u64) -> Result<u64, u32> {
        let old = self.current.get(&tid).copied();
        if rc == 0 {
            if let Some(binding) = old {
                self.flush(binding)?;
                self.current.remove(&tid);
            } else if dc == 0 {
                return Err(INVALID_HANDLE);
            }
            return Ok(1);
        }
        if !self.contexts.contains_key(&rc) {
            return Err(INVALID_HANDLE);
        }
        if self.current.iter().any(|(&t, b)| t != tid && b.rc == rc) {
            return Err(BUSY);
        }
        let (window, size) = windows.gl_window(dc).ok_or(INVALID_HANDLE)?;
        if let Some(binding) = old {
            self.flush(binding)?;
        }
        self.resize(window, size, windows)?;
        let frame = self.drawables[&window].as_ref().unwrap();
        let context = self.contexts.get_mut(&rc).unwrap();
        context.bind(frame)?;
        self.current.insert(tid, Binding { rc, dc, window });
        Ok(1)
    }

    fn delete(&mut self, tid: u32, rc: u64) -> Result<u64, u32> {
        if self.current.iter().any(|(&t, b)| t != tid && b.rc == rc) {
            return Err(BUSY);
        }
        if let Some(&binding) = self.current.get(&tid)
            && binding.rc == rc
        {
            self.flush(binding)?;
            self.current.remove(&tid);
        }
        self.contexts.remove(&rc).ok_or(INVALID_HANDLE)?;
        Ok(1)
    }

    fn window_call(
        &mut self,
        windows: &mut Windows,
        op: &str,
        cpu: &Cpu,
        img: &mut Image,
    ) -> Result<u64, u32> {
        let [dc, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let (window, size) = windows.gl_window(dc).ok_or(INVALID_HANDLE)?;
        match op {
            "ChoosePixelFormat" => choose(img, b),
            "DescribePixelFormat" => {
                if d != 0 {
                    if b as u32 != 1 {
                        return Err(INVALID_FORMAT);
                    }
                    if (c as u32) < 40 {
                        return Err(INVALID_PARAMETER);
                    }
                    let pos = img.writable(d, 40).map_err(|_| INVALID_PARAMETER)?;
                    img.mem[pos..pos + 40].copy_from_slice(&FORMAT);
                }
                Ok(1)
            }
            "SetPixelFormat" => {
                if b as u32 != 1 {
                    return Err(INVALID_FORMAT);
                }
                self.drawables.retain(|&key, _| windows.is_window(key));
                self.drawables.entry(window).or_default();
                Ok(1)
            }
            "GetPixelFormat" => Ok(self.drawables.contains_key(&window) as u64),
            "CreateContext" | "CreateLayerContext" => {
                if !self.drawables.contains_key(&window)
                    || op == "CreateLayerContext" && b as i32 != 0
                {
                    return Err(INVALID_FORMAT);
                }
                self.create()
            }
            "SwapBuffers" | "SwapLayerBuffers" => {
                if op == "SwapLayerBuffers" && b as u32 != 1 {
                    return Err(INVALID_PARAMETER);
                }
                let rc = self
                    .current
                    .get(&img.tid)
                    .filter(|b| b.window == window)
                    .map(|b| b.rc);
                if rc.is_some_and(|rc| self.contexts[&rc].drawing) {
                    return Err(BUSY);
                }
                self.resize(window, size, windows)?;
                let frame = self.drawables[&window].as_ref().unwrap();
                #[cfg(target_os = "android")]
                let show = windows.gl_visible(window) && crate::win::dxgi::present::local();
                #[cfg(target_os = "android")]
                if !windows.sync_front(Some(window)) {
                    return Err(INVALID_HANDLE);
                }
                let dest = windows.gl_pixels(dc).ok_or(NO_MEMORY)?;
                #[cfg(target_os = "android")]
                if show && let Some(ctx) = rc.and_then(|rc| self.contexts.get_mut(&rc)) {
                    let (pending, front) = self
                        .screen
                        .blit(frame, &ctx.native)
                        .map_err(|_| INVALID_HANDLE)?;
                    ctx.record(pending);
                    if front.is_some() {
                        windows.set_front(window, front);
                        return Ok(1);
                    }
                }
                #[cfg(target_os = "android")]
                let active = rc.and_then(|rc| self.contexts.get_mut(&rc));
                #[cfg(target_os = "macos")]
                let active = rc
                    .and_then(|rc| self.contexts.get_mut(&rc))
                    .filter(|ctx| ctx.bound == frame.id);
                let pending = frame
                    .present(
                        active.as_ref().map(|ctx| &ctx.native),
                        &mut self.staging,
                        dest,
                    )
                    .ok_or(INVALID_HANDLE)?;
                if let Some(ctx) = active {
                    ctx.record(pending);
                }
                #[cfg(target_os = "android")]
                if show {
                    self.screen.present(frame.size, dest).map_err(|rc| {
                        eprintln!("compat bitmap presentation failed: {rc}");
                        INVALID_HANDLE
                    })?;
                }
                #[cfg(target_os = "android")]
                windows.set_front(window, None);
                Ok(1)
            }
            _ => Err(50),
        }
    }
}

impl System {
    fn wgl_proc(&mut self, img: &Image, ptr: u64) -> Option<u64> {
        self.wgl.current.get(&img.tid)?;
        let name = std::str::from_utf8(byte_string(img, ptr, 128, None).ok()?).ok()?;
        if !EXTENSIONS.contains(&name) && !super::program::extension(name) {
            return None;
        }
        // Extension thunks must not become opengl32.dll exports.
        let symbol = format!("opengl32.dll!{name}");
        if let Some((&addr, _)) = self.functions.iter().find(|(_, s)| s.as_ref() == symbol) {
            return Some(addr);
        }
        if self.functions.len() >= 4096 {
            return None;
        }
        let addr = SYMBOLS + self.functions.len() as u64 * 16;
        self.functions.insert(addr, symbol.into());
        Some(addr)
    }

    fn gl_string(&mut self, img: &mut Image, key: u32) -> Result<u64, u32> {
        if let Some(&addr) = self.wgl.strings.get(&key) {
            return Ok(addr);
        }
        let data: &[u8] = match key {
            0x1f00 => b"Black\0",
            #[cfg(target_os = "android")]
            0x1f01 => b"Black EGL / GLES2\0",
            #[cfg(target_os = "macos")]
            0x1f01 => b"Black CGL\0",
            #[cfg(target_os = "android")]
            0x1f02 => b"2.0 Black (GLES2 subset)\0",
            #[cfg(target_os = "macos")]
            0x1f02 => b"1.1 Black (fixed-function subset)\0",
            0x8b8c => b"1.20 Black (subset)\0",
            0x1f03 => b"GL_EXT_blend_color GL_EXT_blend_minmax GL_EXT_blend_subtract GL_EXT_blend_func_separate\0",
            0 => b"WGL_ARB_extensions_string WGL_EXT_extensions_string\0",
            _ => return Err(gl::INVALID_ENUM),
        };
        let addr = self
            .alloc(img, data.len() as u64)
            .map_err(|_| gl::OUT_OF_MEMORY)?;
        let p = img
            .writable(addr, data.len())
            .map_err(|_| gl::OUT_OF_MEMORY)?;
        img.mem[p..p + data.len()].copy_from_slice(data);
        self.wgl.strings.insert(key, addr);
        Ok(addr)
    }

    fn gl_dispatch(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> u64 {
        let Some(&binding) = self.wgl.current.get(&img.tid) else {
            return 0;
        };
        let rc = binding.rc;
        let result = if op == "glGetString" && !self.wgl.contexts[&rc].drawing {
            let key = cpu.gpr[1] as u32;
            if key == 0 {
                Err(gl::INVALID_ENUM)
            } else {
                self.gl_string(img, key)
            }
        } else {
            if matches!(
                op,
                "glBegin"
                    | "glClear"
                    | "glReadPixels"
                    | "glRectf"
                    | "glRectd"
                    | "glRecti"
                    | "glViewport"
            ) && !self.wgl.contexts[&rc].drawing
            {
                let ok = self
                    .windows
                    .gl_window(binding.dc)
                    .is_some_and(|(hwnd, size)| {
                        hwnd == binding.window && self.wgl.resize(hwnd, size, &self.windows).is_ok()
                    });
                if !ok {
                    self.wgl
                        .contexts
                        .get_mut(&rc)
                        .unwrap()
                        .record(gl::INVALID_OPERATION);
                    return 0;
                }
            }
            let Some(frame) = self
                .wgl
                .drawables
                .get(&binding.window)
                .and_then(Option::as_ref)
            else {
                return 0;
            };
            let context = self.wgl.contexts.get_mut(&rc).unwrap();
            context.call(frame, op, cpu, img, &mut self.wgl.readback)
        };
        result.unwrap_or_else(|err| {
            self.wgl.contexts.get_mut(&rc).unwrap().record(err);
            0
        })
    }

    pub(in crate::win) fn wgl_call(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> u64 {
        let tid = img.tid;
        let [a, b] = [cpu.gpr[1], cpu.gpr[2]];
        if op.starts_with("gl") {
            return self.gl_dispatch(op, cpu, img);
        }
        if matches!(op, "wglMakeCurrent" | "wglDeleteContext") {
            self.wgl
                .current
                .retain(|&t, _| t == tid || self.sync.has_live_thread(t));
        }
        let result = match op {
            "wglGetCurrentContext" => return self.wgl.current.get(&tid).map_or(0, |b| b.rc),
            "wglGetCurrentDC" => return self.wgl.current.get(&tid).map_or(0, |b| b.dc),
            "wglGetProcAddress" => return self.wgl_proc(img, a).unwrap_or(0),
            "wglGetExtensionsStringARB" | "wglGetExtensionsStringEXT" => {
                if !self.wgl.current.contains_key(&tid)
                    || op.ends_with("ARB") && self.windows.gl_window(a).is_none()
                {
                    return 0;
                }
                return self.gl_string(img, 0).unwrap_or(0);
            }
            "wglMakeCurrent" => self.wgl.make_current(&self.windows, tid, a, b),
            "wglDeleteContext" => self.wgl.delete(tid, a),
            _ => self.wgl.window_call(
                &mut self.windows,
                op.strip_prefix("wgl").unwrap_or(op),
                cpu,
                img,
            ),
        };
        result.unwrap_or_else(|err| {
            let _ = set_error(img, err);
            0
        })
    }
}
