// Guest drawables use an EGL window when the presenter supports it and a
// pbuffer otherwise. Bind only for the duration of a
// Windows GL call: another guest pthread may own the context on its next use.
use super::levels::TextureLevels;
use std::{cell::RefCell, ffi::c_void, ptr::null_mut, rc::Rc};
type Handle = *mut c_void;
const NONE: i32 = 0x3038;
#[link(name = "EGL")]
unsafe extern "C" {
    fn eglGetDisplay(native: Handle) -> Handle;
    fn eglInitialize(d: Handle, major: *mut i32, minor: *mut i32) -> u32;
    fn eglTerminate(d: Handle) -> u32;
    fn eglChooseConfig(d: Handle, attrs: *const i32, c: *mut Handle, cap: i32, n: *mut i32) -> u32;
    fn eglCreateContext(d: Handle, c: Handle, share: Handle, attrs: *const i32) -> Handle;
    fn eglDestroyContext(d: Handle, ctx: Handle) -> u32;
    fn eglCreatePbufferSurface(d: Handle, c: Handle, attrs: *const i32) -> Handle;
    fn eglDestroySurface(d: Handle, surface: Handle) -> u32;
    fn eglMakeCurrent(d: Handle, draw: Handle, read: Handle, ctx: Handle) -> u32;
    fn eglGetCurrentDisplay() -> Handle;
    fn eglGetCurrentSurface(which: i32) -> Handle;
    fn eglGetCurrentContext() -> Handle;
}
#[link(name = "GLESv2")]
unsafe extern "C" {
    fn glReadPixels(x: i32, y: i32, w: i32, h: i32, format: u32, ty: u32, p: *mut c_void);
    fn glGetError() -> u32;
    fn glFlush();
}

struct Display {
    levels: RefCell<TextureLevels>,
    d: Handle,
    config: Handle,
}
impl Drop for Display {
    fn drop(&mut self) {
        unsafe {
            eglTerminate(self.d);
        }
    }
}
pub(super) struct Context {
    display: Rc<Display>,
    ctx: Handle,
}
pub(super) struct Current<'a> {
    context: &'a Context,
    previous: [Handle; 4],
}
pub(super) struct Frame {
    pub size: [i32; 2],
    surface: Handle,
    window: Handle,
    owner: Rc<Context>,
}
impl Context {
    pub fn create(share: Option<&Self>) -> Option<Self> {
        let display = if let Some(parent) = share {
            parent.display.clone()
        } else {
            unsafe {
                let d = eglGetDisplay(null_mut());
                if d.is_null() || eglInitialize(d, null_mut(), null_mut()) == 0 {
                    return None;
                }
                let mut display = Display {
                    levels: RefCell::default(),
                    d,
                    config: null_mut(),
                };
                let mut n = 0;
                // Prefer a config that can also render into an Android window.
                let attrs = [
                    0x3033, 5, 0x3040, 4, 0x3024, 8, 0x3023, 8, 0x3022, 8, 0x3021, 8, 0x3025, 24,
                    0x3026, 8, 0x3031, 0, NONE,
                ];
                if eglChooseConfig(d, attrs.as_ptr(), &mut display.config, 1, &mut n) == 0 || n != 1
                {
                    let mut fallback = attrs;
                    fallback[1] = 1;
                    if eglChooseConfig(d, fallback.as_ptr(), &mut display.config, 1, &mut n) == 0
                        || n != 1
                    {
                        return None;
                    }
                }
                Rc::new(display)
            }
        };
        let ctx = unsafe {
            eglCreateContext(
                display.d,
                display.config,
                share.map_or(null_mut(), |p| p.ctx),
                [0x3098, 2, NONE].as_ptr(),
            )
        };
        if ctx.is_null() {
            return None;
        }
        Some(Self { display, ctx })
    }
    pub fn bind(&self, frame: &Frame) -> Option<Current<'_>> {
        unsafe {
            let previous = [
                eglGetCurrentDisplay(),
                eglGetCurrentSurface(0x3059),
                eglGetCurrentSurface(0x305a),
                eglGetCurrentContext(),
            ];
            if eglMakeCurrent(self.display.d, frame.surface, frame.surface, self.ctx) == 0 {
                return None;
            }
            Some(Current {
                context: self,
                previous,
            })
        }
    }
}
impl Drop for Context {
    fn drop(&mut self) {
        unsafe {
            eglDestroyContext(self.display.d, self.ctx);
        }
    }
}
impl Drop for Current<'_> {
    fn drop(&mut self) {
        let [d, draw, read, ctx] = self.previous;
        unsafe {
            eglMakeCurrent(
                if d.is_null() {
                    self.context.display.d
                } else {
                    d
                },
                draw,
                read,
                ctx,
            );
        }
    }
}

pub(super) fn pixel_bytes(format: u32, ty: u32) -> Option<usize> {
    match (format, ty) {
        (0x1908 | 0x80e1, 0x1401) => Some(4),
        (0x1907 | 0x80e0, 0x1401) => Some(3),
        _ => None,
    }
}
impl Current<'_> {
    pub fn forget(&self, ids: &[u32]) {
        self.context.display.levels.borrow_mut().forget(ids);
    }
    pub fn texture(&self, key: (u32, i32), data: Option<[i32; 3]>) -> [i32; 3] {
        self.context.display.levels.borrow_mut().texture(key, data)
    }
    pub fn flush(&self) {
        unsafe { glFlush() }
    }
    pub fn error(&self) -> u32 {
        unsafe { glGetError() }
    }
    pub fn read(&self, rect: [i32; 4], format: u32, ty: u32, data: &mut [u8]) -> u32 {
        let [x, y, w, h] = rect;
        let Some(stride) = pixel_bytes(format, ty) else {
            return 0x500;
        };
        if w < 0 || h < 0 || data.len() != w as usize * h as usize * stride {
            return 0x501;
        }
        let mut rgba = Vec::new();
        let pixels = if stride == 4 {
            &mut *data
        } else {
            rgba.resize(w as usize * h as usize * 4, 0);
            &mut rgba[..]
        };
        unsafe { glReadPixels(x, y, w, h, 0x1908, 0x1401, pixels.as_mut_ptr().cast()) }
        if matches!(format, 0x80e0 | 0x80e1) {
            for pixel in pixels.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2)
            }
        }
        if stride == 3 {
            for (dest, src) in data
                .as_chunks_mut::<3>()
                .0
                .iter_mut()
                .zip(rgba.as_chunks::<4>().0)
            {
                dest.copy_from_slice(&src[..3]);
            }
        }
        self.error()
    }
}
impl Frame {
    pub fn new(owner: &Rc<Context>, size: [i32; 2]) -> Option<Self> {
        let attrs = [0x3057, size[0], 0x3056, size[1], NONE];
        let mut surface = null_mut();
        let window = unsafe {
            black_window_new(
                owner.display.d,
                owner.display.config,
                size[0],
                size[1],
                &mut surface,
            )
        };
        if window.is_null() {
            surface = unsafe {
                eglCreatePbufferSurface(owner.display.d, owner.display.config, attrs.as_ptr())
            };
        }
        if surface.is_null() {
            return None;
        }
        Some(Self {
            surface,
            window,
            size,
            owner: owner.clone(),
        })
    }
    pub fn present(
        &self,
        active: Option<&Context>,
        staging: &mut Vec<u32>,
        dest: &mut [u32],
    ) -> Option<u32> {
        let [w, h] = self.size;
        if dest.len() != w as usize * h as usize {
            return None;
        }
        let current = active.unwrap_or(&self.owner).bind(self)?;
        let pending = current.error();
        staging.resize(dest.len(), 0);
        unsafe { glReadPixels(0, 0, w, h, 0x1908, 0x1401, staging.as_mut_ptr().cast()) }
        if current.error() != 0 {
            return None;
        }
        for (out, row) in dest
            .chunks_exact_mut(w as usize)
            .zip(staging.rchunks_exact(w as usize))
        {
            out.copy_from_slice(row)
        }
        Some(pending)
    }
}
impl Drop for Frame {
    fn drop(&mut self) {
        unsafe {
            eglDestroySurface(self.owner.display.d, self.surface);
            black_window_drop(self.window);
        }
    }
}

// The display belongs to the process, not a guest thread or GL context.
#[derive(Default)]
pub(super) struct Screen(Handle);

unsafe extern "C" {
    fn black_window_new(
        display: Handle,
        config: Handle,
        width: i32,
        height: i32,
        surface: *mut Handle,
    ) -> Handle;
    fn black_window_drop(window: Handle);
    fn black_window_present(
        window: Handle,
        screen: *mut Handle,
        surface: Handle,
        front: *mut Handle,
        fence: *mut i32,
    ) -> i32;
    fn black_bitmap_present(screen: *mut Handle, rgba: *const u32, w: u32, h: u32) -> i32;
    fn black_bitmap_close(screen: Handle);
    fn black_bitmap_front(screen: Handle) -> Handle;
    fn black_bitmap_read(image: Handle, dest: *mut u32, w: u32, h: u32, fence: i32) -> i32;
    fn AHardwareBuffer_release(image: Handle);
}

pub(in crate::win) struct Front(Handle, i32);

impl Front {
    pub(in crate::win) fn read(&self, pixels: &mut [u32], w: usize, h: usize) -> bool {
        w.checked_mul(h) == Some(pixels.len())
            && unsafe {
                black_bitmap_read(self.0, pixels.as_mut_ptr(), w as u32, h as u32, self.1) == 0
            }
    }
}

impl Drop for Front {
    fn drop(&mut self) {
        unsafe {
            if self.1 >= 0 {
                libc::close(self.1);
            }
            AHardwareBuffer_release(self.0)
        }
    }
}

impl Screen {
    pub fn blit(&mut self, frame: &Frame, ctx: &Context) -> Result<(u32, Option<Front>), i32> {
        let current = ctx.bind(frame).ok_or(-22)?;
        let pending = current.error();
        let [w, h] = frame.size;
        if !frame.window.is_null() {
            let mut image = null_mut();
            let mut fence = -1;
            match unsafe {
                black_window_present(
                    frame.window,
                    &mut self.0,
                    frame.surface,
                    &mut image,
                    &mut fence,
                )
            } {
                0 => return Ok((pending, Some(Front(image, fence)))),
                1 => (),
                rc => return Err(rc),
            }
        }
        match unsafe { black_bitmap_present(&mut self.0, std::ptr::null(), w as u32, h as u32) } {
            0 => Ok((
                pending,
                Some(Front(unsafe { black_bitmap_front(self.0) }, -1)),
            )),
            1 => Ok((pending, None)),
            rc => Err(rc),
        }
    }

    pub fn present(&mut self, [w, h]: [i32; 2], pixels: &[u32]) -> Result<(), i32> {
        if w <= 0 || h <= 0 || pixels.len() != w as usize * h as usize {
            return Err(-22);
        }
        // Copies exactly w*h pixels before returning. The native state owns
        // the display connection and all outstanding buffers and fences.
        let rc = unsafe { black_bitmap_present(&mut self.0, pixels.as_ptr(), w as u32, h as u32) };
        if rc == 0 { Ok(()) } else { Err(rc) }
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        unsafe { black_bitmap_close(self.0) }
    }
}
