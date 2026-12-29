use std::ffi::c_void;
use std::ptr::null_mut;
use std::rc::Rc;

type Handle = *mut c_void;
const FRAMEBUFFER: u32 = 0x8d40;
const RENDERBUFFER: u32 = 0x8d41;
const COLOR: u32 = 0x8ce0;
const DEPTH: u32 = 0x8d00;
const STENCIL: u32 = 0x8d20;

#[link(name = "OpenGL", kind = "framework")]
unsafe extern "C" {
    fn CGLChoosePixelFormat(attrs: *const i32, format: *mut Handle, count: *mut i32) -> i32;
    fn CGLDestroyPixelFormat(format: Handle) -> i32;
    fn CGLCreateContext(format: Handle, share: Handle, out: *mut Handle) -> i32;
    fn CGLDestroyContext(ctx: Handle) -> i32;
    fn CGLGetCurrentContext() -> Handle;
    fn CGLSetCurrentContext(ctx: Handle) -> i32;
    fn glGenFramebuffersEXT(n: i32, names: *mut u32);
    fn glGenRenderbuffersEXT(n: i32, names: *mut u32);
    fn glDeleteFramebuffersEXT(n: i32, names: *const u32);
    fn glDeleteRenderbuffersEXT(n: i32, names: *const u32);
    fn glBindFramebufferEXT(target: u32, framebuffer: u32);
    fn glBindRenderbufferEXT(target: u32, renderbuffer: u32);
    fn glRenderbufferStorageEXT(target: u32, format: u32, w: i32, h: i32);
    fn glFramebufferRenderbufferEXT(target: u32, point: u32, ty: u32, rb: u32);
    fn glCheckFramebufferStatusEXT(target: u32) -> u32;
    fn glPixelStorei(key: u32, value: i32);
    fn glViewport(x: i32, y: i32, w: i32, h: i32);
    fn glScissor(x: i32, y: i32, w: i32, h: i32);
    fn glGetError() -> u32;
    fn glFlush();
    fn glReadPixels(x: i32, y: i32, w: i32, h: i32, format: u32, ty: u32, data: *mut c_void);
}

pub(super) struct Context(Handle);
pub(super) struct Current<'a> {
    previous: Handle,
    context: &'a Context,
}

impl Context {
    pub fn create(share: Option<&Self>) -> Option<Self> {
        let mut format = null_mut();
        let mut count = 0;
        let mut raw = null_mut();
        unsafe {
            // kCGLPFAAccelerated with the legacy profile for immediate-mode drawing.
            if CGLChoosePixelFormat([73, 0].as_ptr(), &mut format, &mut count) != 0
                || format.is_null()
            {
                return None;
            }
            let error = CGLCreateContext(format, share.map_or(null_mut(), |s| s.0), &mut raw);
            CGLDestroyPixelFormat(format);
            if error != 0 || raw.is_null() {
                return None;
            }
            let context = Self(raw);
            {
                let _current = context.enter()?;
                glPixelStorei(0x0d05, 1);
            }
            Some(context)
        }
    }

    pub fn enter(&self) -> Option<Current<'_>> {
        unsafe {
            let previous = CGLGetCurrentContext();
            if previous != self.0 && CGLSetCurrentContext(self.0) != 0 {
                return None;
            }
            Some(Current {
                previous,
                context: self,
            })
        }
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        unsafe {
            CGLDestroyContext(self.0);
        }
    }
}

impl Drop for Current<'_> {
    fn drop(&mut self) {
        if self.previous != self.context.0 {
            unsafe {
                CGLSetCurrentContext(self.previous);
            }
        }
    }
}

pub(super) fn pixel_bytes(format: u32, ty: u32) -> Option<usize> {
    match (format, ty) {
        (0x1908 | 0x80e1, 0x1401) | (0x1902, 0x1406) => Some(4),
        (0x1907 | 0x80e0, 0x1401) => Some(3),
        (0x1901, 0x1401) => Some(1),
        _ => None,
    }
}

impl Current<'_> {
    pub fn bind(&self, frame: &Frame, first: bool) -> bool {
        unsafe {
            glBindFramebufferEXT(FRAMEBUFFER, frame.id);
            if glCheckFramebufferStatusEXT(FRAMEBUFFER) != 0x8cd5 {
                return false;
            }
            if first {
                let [w, h] = frame.size;
                glViewport(0, 0, w, h);
                glScissor(0, 0, w, h);
            }
        }
        true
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
        unsafe {
            glReadPixels(x, y, w, h, format, ty, data.as_mut_ptr().cast());
            glGetError()
        }
    }
}

pub(super) struct Frame {
    pub id: u32,
    pub size: [i32; 2],
    owner: Rc<Context>,
    buffers: [u32; 2],
}

impl Frame {
    pub fn new(owner: &Rc<Context>, size: [i32; 2]) -> Option<Self> {
        let [w, h] = size;
        let _current = owner.enter()?;
        let mut frame = Self {
            id: 0,
            size,
            owner: owner.clone(),
            buffers: [0; 2],
        };
        unsafe {
            glGenFramebuffersEXT(1, &mut frame.id);
            glBindFramebufferEXT(FRAMEBUFFER, frame.id);
            glGenRenderbuffersEXT(2, frame.buffers.as_mut_ptr());
            let [color, depth] = frame.buffers;
            glBindRenderbufferEXT(RENDERBUFFER, color);
            glRenderbufferStorageEXT(RENDERBUFFER, 0x8058, w, h);
            glFramebufferRenderbufferEXT(FRAMEBUFFER, COLOR, RENDERBUFFER, color);
            glBindRenderbufferEXT(RENDERBUFFER, depth);
            glRenderbufferStorageEXT(RENDERBUFFER, 0x88f0, w, h);
            for point in [DEPTH, STENCIL] {
                glFramebufferRenderbufferEXT(FRAMEBUFFER, point, RENDERBUFFER, depth);
            }
            if glGetError() != 0 || glCheckFramebufferStatusEXT(FRAMEBUFFER) != 0x8cd5 {
                return None;
            }
            glFlush();
        }
        Some(frame)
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
        let current = active.unwrap_or(&self.owner).enter()?;
        let pending = current.error();
        staging.resize(dest.len(), 0);
        unsafe {
            if active.is_none() {
                glBindFramebufferEXT(FRAMEBUFFER, self.id);
            }
            glReadPixels(0, 0, w, h, 0x1908, 0x1401, staging.as_mut_ptr().cast());
            if glGetError() != 0 {
                return None;
            }
        }
        // The low three bytes of RGBA8 already match COLORREF, but GL rows start at the bottom.
        for (out, row) in dest
            .chunks_exact_mut(w as usize)
            .zip(staging.rchunks_exact(w as usize))
        {
            out.copy_from_slice(row);
        }
        Some(pending)
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        if let Some(_current) = self.owner.enter() {
            unsafe {
                glDeleteFramebuffersEXT(1, &self.id);
                glDeleteRenderbuffersEXT(2, self.buffers.as_ptr());
            }
        }
    }
}
