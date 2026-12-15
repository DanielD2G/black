use super::{Cpu, Image, cgl};

pub(super) const INVALID_ENUM: u32 = 0x500;
const INVALID_VALUE: u32 = 0x501;
pub(super) const INVALID_OPERATION: u32 = 0x502;
pub(super) const OUT_OF_MEMORY: u32 = 0x505;
const PACK_ALIGNMENT: u32 = 0x0d05;
const UNPACK_ALIGNMENT: u32 = 0x0cf5;
const MAX_READ: usize = 64 << 20;
type Gl<T = ()> = Result<T, u32>;

fn stack(cpu: &Cpu, img: &Image, slot: u64) -> Gl<u64> {
    let addr = cpu.gpr[4].checked_add(8 * slot).ok_or(INVALID_OPERATION)?;
    img.read64(addr).map_err(|_| INVALID_OPERATION)
}

// Win64 picks the register by argument position, including mixed integer and XMM arguments.
macro_rules! argument {
    ($cpu:ident, $slot:literal, f32) => {
        f32::from_bits($cpu.ymm[$slot][0] as u32)
    };
    ($cpu:ident, $slot:literal, f64) => {
        f64::from_bits($cpu.ymm[$slot][0])
    };
    ($cpu:ident, $slot:literal, $ty:ident) => {
        $cpu.gpr[[1, 2, 8, 9][$slot]] as $ty
    };
}

macro_rules! scalar_calls {
    ($($name:ident($($arg:ident: $ty:ident @ $slot:literal),*);)*) => {
        unsafe extern "C" {
            $(fn $name($($arg: $ty),*);)*
        }
        fn scalar_export(op:&str) -> bool {
            matches!(op, $(stringify!($name))|*)
        }
        fn scalar(op:&str, cpu:&Cpu) -> Gl {
            match op {
                $(stringify!($name) => unsafe { $name($(argument!(cpu,$slot,$ty)),*) },)*
                _ => return Err(INVALID_OPERATION),
            }
            Ok(())
        }
    };
}

scalar_calls! {
    glViewport(x:i32@0,y:i32@1,w:i32@2,h:i32@3);
    glScissor(x:i32@0,y:i32@1,w:i32@2,h:i32@3);
    glClearColor(r:f32@0,g:f32@1,b:f32@2,a:f32@3);
    glClearDepth(z:f64@0);
    glClearStencil(v:i32@0);
    glClear(mask:u32@0);
    glColorMask(r:u8@0,g:u8@1,b:u8@2,a:u8@3);
    glDepthMask(on:u8@0);
    glDepthFunc(f:u32@0);
    glDepthRange(z0:f64@0,z1:f64@1);
    glStencilMask(mask:u32@0);
    glStencilOp(fail:u32@0,zfail:u32@1,pass:u32@2);
    glStencilFunc(f:u32@0,value:i32@1,mask:u32@2);
    glAlphaFunc(f:u32@0,value:f32@1);
    glBlendFunc(src:u32@0,dst:u32@1);
    glCullFace(face:u32@0);
    glFrontFace(mode:u32@0);
    glPolygonMode(face:u32@0,mode:u32@1);
    glPolygonOffset(factor:f32@0,units:f32@1);
    glEnable(cap:u32@0);
    glDisable(cap:u32@0);
    glHint(target:u32@0,mode:u32@1);
    glShadeModel(mode:u32@0);
    glPointSize(size:f32@0);
    glLineWidth(width:f32@0);
    glColor3ub(r:u8@0,g:u8@1,b:u8@2);
    glColor4ub(r:u8@0,g:u8@1,b:u8@2,a:u8@3);
    glColor3f(r:f32@0,g:f32@1,b:f32@2);
    glColor4f(r:f32@0,g:f32@1,b:f32@2,a:f32@3);
    glColor3d(r:f64@0,g:f64@1,b:f64@2);
    glColor4d(r:f64@0,g:f64@1,b:f64@2,a:f64@3);
    glVertex2f(x:f32@0,y:f32@1);
    glVertex3f(x:f32@0,y:f32@1,z:f32@2);
    glVertex4f(x:f32@0,y:f32@1,z:f32@2,w:f32@3);
    glVertex2d(x:f64@0,y:f64@1);
    glVertex3d(x:f64@0,y:f64@1,z:f64@2);
    glVertex4d(x:f64@0,y:f64@1,z:f64@2,w:f64@3);
    glVertex2i(x:i32@0,y:i32@1);
    glVertex3i(x:i32@0,y:i32@1,z:i32@2);
    glVertex4i(x:i32@0,y:i32@1,z:i32@2,w:i32@3);
    glRectf(x:f32@0,y:f32@1,x2:f32@2,y2:f32@3);
    glRectd(x:f64@0,y:f64@1,x2:f64@2,y2:f64@3);
    glRecti(x:i32@0,y:i32@1,x2:i32@2,y2:i32@3);
    glMatrixMode(mode:u32@0);
    glLoadIdentity();
    glPushMatrix();
    glPopMatrix();
    glTranslatef(x:f32@0,y:f32@1,z:f32@2);
    glTranslated(x:f64@0,y:f64@1,z:f64@2);
    glScalef(x:f32@0,y:f32@1,z:f32@2);
    glScaled(x:f64@0,y:f64@1,z:f64@2);
    glRotatef(angle:f32@0,x:f32@1,y:f32@2,z:f32@3);
    glRotated(angle:f64@0,x:f64@1,y:f64@2,z:f64@3);
    glFinish();
    glFlush();
}

unsafe extern "C" {
    fn glBegin(mode: u32);
    fn glEnd();
    fn glIsEnabled(cap: u32) -> u8;
    fn glGetIntegerv(key: u32, out: *mut i32);
    fn glGetFloatv(key: u32, out: *mut f32);
    fn glLoadMatrixf(data: *const f32);
    fn glMultMatrixf(data: *const f32);
    fn glOrtho(l: f64, r: f64, b: f64, t: f64, n: f64, f: f64);
    fn glFrustum(l: f64, r: f64, b: f64, t: f64, n: f64, f: f64);
    fn glBlendColor(r: f32, g: f32, b: f32, a: f32);
    fn glBlendEquation(mode: u32);
    fn glBlendFuncSeparate(s: u32, d: u32, sa: u32, da: u32);
}

pub(super) fn exports(op: &str) -> bool {
    scalar_export(op)
        || matches!(
            op,
            "glBegin"
                | "glEnd"
                | "glGetString"
                | "glGetError"
                | "glGetIntegerv"
                | "glGetFloatv"
                | "glIsEnabled"
                | "glPixelStorei"
                | "glReadPixels"
                | "glOrtho"
                | "glFrustum"
                | "glVertex2fv"
                | "glVertex3fv"
                | "glVertex4fv"
                | "glColor3fv"
                | "glColor4fv"
                | "glColor3ubv"
                | "glColor4ubv"
                | "glLoadMatrixf"
                | "glMultMatrixf"
        )
}

pub(super) struct Context {
    pub native: cgl::Context,
    pub drawing: bool,
    pub bound: u32,
    error: u32,
    pack: usize,
    unpack: usize,
}

fn floats<const N: usize>(img: &Image, ptr: u64) -> Gl<[f32; N]> {
    let start = img.offset(ptr, N * 4).map_err(|_| INVALID_OPERATION)?;
    let b = &img.mem[start..start + N * 4];
    Ok(std::array::from_fn(|i| {
        f32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap())
    }))
}

impl Context {
    pub fn new(native: cgl::Context) -> Self {
        Self {
            native,
            drawing: false,
            bound: 0,
            error: 0,
            pack: 4,
            unpack: 4,
        }
    }

    pub fn bind(&mut self, frame: &cgl::Frame) -> Result<(), u32> {
        let current = self.native.enter().ok_or(6u32)?;
        if self.drawing || !current.bind(frame, self.bound == 0) {
            return Err(6);
        }
        self.bound = frame.id;
        Ok(())
    }

    pub fn record(&mut self, error: u32) {
        if self.error == 0 {
            self.error = error;
        }
    }

    fn query(&self, img: &mut Image, key: u32, ptr: u64, float: bool) -> Gl {
        let count = match key {
            0x0ba6..=0x0ba8 => 16,
            0x0ba2 | 0x0b00 | 0x0c10 | 0x0c22 | 0x0c23 | 0x8005 => 4,
            0x0b70 | 0x0d3a | 0x0b12 | 0x0b22 => 2,
            0x0ba0
            | 0x0ba3..=0x0ba5
            | 0x0c32
            | 0x0c33
            | 0x0c01
            | 0x0c02
            | 0x0d50..=0x0d5b
            | 0x0b71..=0x0b74
            | 0x0b90..=0x0b98
            | 0x0b11
            | 0x0b21
            | 0x0b44..=0x0b46
            | 0x0be0..=0x0be2
            | 0x0c11
            | 0x0b54
            | 0x0b50
            | 0x8009
            | 0x80c8..=0x80cb
            | PACK_ALIGNMENT
            | UNPACK_ALIGNMENT => 1,
            _ => return Err(INVALID_ENUM),
        };
        let start = img
            .writable(ptr, count * 4)
            .map_err(|_| INVALID_OPERATION)?;
        let mut data = [0i32; 16];
        let value = match key {
            PACK_ALIGNMENT => Some(self.pack as i32),
            UNPACK_ALIGNMENT => Some(self.unpack as i32),
            0x0c32 => Some(1),
            0x0c01 | 0x0c02 => Some(0x0405),
            _ => None,
        };
        if let Some(v) = value {
            data[0] = if float {
                (v as f32).to_bits() as i32
            } else {
                v
            };
        } else if float {
            unsafe { glGetFloatv(key, data.as_mut_ptr().cast()) }
        } else {
            unsafe { glGetIntegerv(key, data.as_mut_ptr()) }
        }
        for (out, i) in img.mem[start..start + count * 4]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(data)
        {
            out.copy_from_slice(&i.to_le_bytes());
        }
        Ok(())
    }

    pub fn call(
        &mut self,
        frame: &cgl::Frame,
        op: &str,
        cpu: &Cpu,
        img: &mut Image,
        scratch: &mut Vec<u8>,
    ) -> Gl<u64> {
        let current = self.native.enter().ok_or(INVALID_OPERATION)?;
        if self.bound != frame.id && !self.drawing {
            if !current.bind(frame, false) {
                return Err(INVALID_OPERATION);
            }
            self.bound = frame.id;
        }
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let key = a as u32;
        let vertex = op.starts_with("glVertex");
        let color = op.starts_with("glColor") && op != "glColorMask";
        if !color && self.drawing != (vertex || op == "glEnd") {
            return Err(INVALID_OPERATION);
        }
        match op {
            "glGetError" => {
                return Ok(if self.error == 0 {
                    current.error()
                } else {
                    std::mem::take(&mut self.error)
                } as u64);
            }
            "glIsEnabled" => return Ok(unsafe { glIsEnabled(key) } as u64),
            "glBegin" => {
                if key > 9 {
                    return Err(INVALID_ENUM);
                }
                unsafe { glBegin(key) };
                self.drawing = true;
            }
            "glEnd" => {
                unsafe { glEnd() };
                self.drawing = false;
            }
            "glGetIntegerv" | "glGetFloatv" => self.query(img, key, b, op == "glGetFloatv")?,
            "glPixelStorei" => {
                let slot = match key {
                    PACK_ALIGNMENT => &mut self.pack,
                    UNPACK_ALIGNMENT => &mut self.unpack,
                    _ => return Err(INVALID_ENUM),
                };
                if !matches!(b as i32, 1 | 2 | 4 | 8) {
                    return Err(INVALID_VALUE);
                }
                *slot = b as u32 as usize;
            }
            "glReadPixels" => {
                let existing = current.error();
                if self.error == 0 {
                    self.error = existing
                }
                read_pixels(&current, frame.size, cpu, img, self.pack, scratch)?;
            }
            "glColor3ubv" | "glColor4ubv" => {
                let n = if op == "glColor3ubv" { 3 } else { 4 };
                let start = img.offset(a, n).map_err(|_| INVALID_OPERATION)?;
                let v = &img.mem[start..start + n];
                unsafe { glColor4ub(v[0], v[1], v[2], v.get(3).copied().unwrap_or(255)) };
            }
            "glVertex2fv" => {
                let [x, y] = floats(img, a)?;
                unsafe { glVertex2f(x, y) };
            }
            "glVertex3fv" | "glColor3fv" => {
                let [x, y, z] = floats(img, a)?;
                unsafe {
                    if vertex {
                        glVertex3f(x, y, z)
                    } else {
                        glColor3f(x, y, z)
                    }
                };
            }
            "glVertex4fv" | "glColor4fv" => {
                let [x, y, z, w] = floats(img, a)?;
                unsafe {
                    if vertex {
                        glVertex4f(x, y, z, w)
                    } else {
                        glColor4f(x, y, z, w)
                    }
                };
            }
            "glLoadMatrixf" | "glMultMatrixf" => {
                let data = floats::<16>(img, a)?;
                unsafe {
                    if op == "glLoadMatrixf" {
                        glLoadMatrixf(data.as_ptr())
                    } else {
                        glMultMatrixf(data.as_ptr())
                    }
                };
            }
            "glOrtho" | "glFrustum" => {
                let [l, r, b, t] = std::array::from_fn(|i| f64::from_bits(cpu.ymm[i][0]));
                let n = f64::from_bits(stack(cpu, img, 5)?);
                let f = f64::from_bits(stack(cpu, img, 6)?);
                unsafe {
                    if op == "glOrtho" {
                        glOrtho(l, r, b, t, n, f)
                    } else {
                        glFrustum(l, r, b, t, n, f)
                    }
                };
            }
            "glBlendColorEXT" => {
                let [r, g, b, a] = std::array::from_fn(|i| f32::from_bits(cpu.ymm[i][0] as u32));
                unsafe { glBlendColor(r, g, b, a) };
            }
            "glBlendEquationEXT" => unsafe { glBlendEquation(key) },
            "glBlendFuncSeparateEXT" => unsafe {
                glBlendFuncSeparate(key, b as u32, c as u32, d as u32)
            },
            _ => scalar(op, cpu)?,
        }
        Ok(0)
    }
}

fn read_pixels(
    current: &cgl::Current<'_>,
    size: [i32; 2],
    cpu: &Cpu,
    img: &mut Image,
    alignment: usize,
    scratch: &mut Vec<u8>,
) -> Gl {
    let rect = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]].map(|v| v as i32);
    let [x, y, w, h] = rect;
    if w < 0 || h < 0 || x.checked_add(w).is_none() || y.checked_add(h).is_none() {
        return Err(INVALID_VALUE);
    }
    let format = stack(cpu, img, 5)? as u32;
    let ty = stack(cpu, img, 6)? as u32;
    let ptr = stack(cpu, img, 7)?;
    let bytes = cgl::pixel_bytes(format, ty).ok_or(INVALID_ENUM)?;
    if w == 0 || h == 0 {
        return Ok(());
    }
    let row = w as usize * bytes;
    let stride = row.next_multiple_of(alignment);
    let len = stride
        .checked_mul(h as usize - 1)
        .and_then(|v| v.checked_add(row))
        .filter(|&n| n <= MAX_READ)
        .ok_or(OUT_OF_MEMORY)?;
    let start = img.writable(ptr, len).map_err(|_| INVALID_OPERATION)?;
    let left = x.max(0);
    let bottom = y.max(0);
    let right = (x + w).min(size[0]);
    let top = (y + h).min(size[1]);
    if right <= left || top <= bottom {
        return Ok(());
    }
    let width = right - left;
    let height = top - bottom;
    let span = width as usize * bytes;
    scratch.resize(span * height as usize, 0);
    let error = current.read([left, bottom, width, height], format, ty, scratch);
    if error != 0 {
        return Err(error);
    }
    let skip = (bottom - y) as usize * stride + (left - x) as usize * bytes;
    let out = &mut img.mem[start + skip..start + len];
    if stride == span {
        out[..scratch.len()].copy_from_slice(scratch);
    } else {
        for (dest, src) in out.chunks_mut(stride).zip(scratch.chunks_exact(span)) {
            dest[..span].copy_from_slice(src);
        }
    }
    Ok(())
}
