#[path = "gl/texture.rs"]
mod texture;
const UNPACK_ALIGNMENT: u32 = 0xcf5;
use super::pixels::{MAX_READ, floats as read_floats, read_pixels, stack};
// Fixed-function drawing on an ES 2 context. Keep immediate-mode state in
// the guest GL context across dispatcher returns and pthread switches.
use super::{Cpu, Image, cgl};
use std::{
    ffi::{c_char, c_void},
    ptr::null,
};

pub(super) const INVALID_ENUM: u32 = 0x500;
pub(super) const INVALID_VALUE: u32 = 0x501;
pub(super) const INVALID_OPERATION: u32 = 0x502;
pub(super) const OUT_OF_MEMORY: u32 = 0x505;
pub(super) type Gl<T = ()> = Result<T, u32>;

unsafe extern "C" {
    fn glHint(target: u32, mode: u32);
    fn glColorMask(r: u8, g: u8, b: u8, a: u8);
    fn glBindTexture(target: u32, texture: u32);
    fn glTexParameteri(target: u32, key: u32, value: i32);
    fn glTexParameterf(target: u32, key: u32, value: f32);
    fn glViewport(x: i32, y: i32, w: i32, h: i32);
    fn glScissor(x: i32, y: i32, w: i32, h: i32);
    fn glClearColor(r: f32, g: f32, b: f32, a: f32);
    fn glClearDepthf(z: f32);
    fn glClearStencil(s: i32);
    fn glClear(bits: u32);
    fn glEnable(cap: u32);
    fn glDisable(cap: u32);
    fn glIsEnabled(cap: u32) -> u8;
    fn glDepthFunc(f: u32);
    fn glDepthMask(mask: u8);
    fn glBlendColor(r: f32, g: f32, b: f32, a: f32);
    fn glBlendEquation(mode: u32);
    fn glBlendFunc(src: u32, dst: u32);
    fn glBlendFuncSeparate(src: u32, dst: u32, sa: u32, da: u32);
    fn glFlush();
    fn glFinish();
    fn glGetIntegerv(k: u32, p: *mut i32);
    fn glGetFloatv(k: u32, p: *mut f32);
    fn glCreateShader(ty: u32) -> u32;
    fn glShaderSource(shader: u32, n: i32, p: *const *const c_char, length: *const i32);
    fn glCompileShader(shader: u32);
    fn glDeleteShader(shader: u32);
    fn glCreateProgram() -> u32;
    fn glAttachShader(program: u32, shader: u32);
    fn glBindAttribLocation(program: u32, i: u32, name: *const c_char);
    fn glLinkProgram(program: u32);
    fn glGetProgramiv(program: u32, pname: u32, value: *mut i32);
    fn glUseProgram(program: u32);
    fn glDeleteProgram(program: u32);
    fn glEnableVertexAttribArray(i: u32);
    fn glDisableVertexAttribArray(i: u32);
    fn glVertexAttribPointer(
        i: u32,
        n: i32,
        ty: u32,
        normalized: u8,
        stride: i32,
        data: *const c_void,
    );
    fn glDrawArrays(mode: u32, first: i32, count: i32);
}

pub(super) fn exports(op: &str) -> bool {
    if texture::exports(op) {
        return true;
    }
    matches!(
        op,
        "glBindTexture"
            | "glHint"
            | "glColorMask"
            | "glTexParameterf"
            | "glTexParameteri"
            | "glViewport"
            | "glScissor"
            | "glClearColor"
            | "glClearDepth"
            | "glClearStencil"
            | "glClear"
            | "glDepthFunc"
            | "glDepthMask"
            | "glEnable"
            | "glDisable"
            | "glIsEnabled"
            | "glGetError"
            | "glGetString"
            | "glBlendFunc"
            | "glGetIntegerv"
            | "glGetFloatv"
            | "glPixelStorei"
            | "glReadPixels"
            | "glBegin"
            | "glEnd"
            | "glColor3f"
            | "glColor4f"
            | "glColor3ub"
            | "glColor4ub"
            | "glColor3fv"
            | "glColor4fv"
            | "glVertex2i"
            | "glVertex3i"
            | "glVertex4i"
            | "glVertex2f"
            | "glVertex3f"
            | "glVertex4f"
            | "glVertex2fv"
            | "glVertex3fv"
            | "glVertex4fv"
            | "glMatrixMode"
            | "glOrtho"
            | "glPushMatrix"
            | "glPopMatrix"
            | "glLoadIdentity"
            | "glLoadMatrixf"
            | "glMultMatrixf"
            | "glTranslatef"
            | "glScalef"
            | "glFinish"
            | "glFlush"
    )
}

type Matrix = [f32; 16];
const IDENTITY: Matrix = [
    1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
];
fn transform(m: &Matrix, v: [f32; 4]) -> [f32; 4] {
    std::array::from_fn(|r| (0..4).map(|i| m[4 * i + r] * v[i]).sum())
}
fn multiply(m: &mut Matrix, b: Matrix) {
    let a = *m;
    for (col, v) in m
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(b.as_chunks::<4>().0)
    {
        col.copy_from_slice(&transform(&a, *v));
    }
}

pub(super) struct Context {
    pub native: cgl::Context,
    pub drawing: bool,
    error: u32,
    pack: usize,
    unpack: usize,
    initialized: bool,
    mode: u32,
    color: [f32; 4],
    vertices: Vec<[[f32; 4]; 2]>,
    matrices: [Vec<Matrix>; 2],
    matrix: usize,
    program: u32,
    guest: super::program::Program,
}
impl Context {
    pub fn new(native: cgl::Context, pool: super::program::Pool) -> Self {
        let mut guest = super::program::Program::default();
        guest.unpack.pool = pool;
        Self {
            native,
            drawing: false,
            error: 0,
            pack: 4,
            unpack: 4,
            initialized: false,
            mode: 0,
            color: [1.; 4],
            vertices: vec![],
            matrices: [vec![IDENTITY], vec![IDENTITY]],
            matrix: 0,
            program: 0,
            guest,
        }
    }
    pub fn record(&mut self, error: u32) {
        if self.error == 0 {
            self.error = error;
        }
    }
    pub fn bind(&mut self, frame: &cgl::Frame) -> Result<(), u32> {
        let _current = self.native.bind(frame).ok_or(6u32)?;
        if !self.initialized {
            let [w, h] = frame.size;
            unsafe {
                glViewport(0, 0, w, h);
                glScissor(0, 0, w, h);
            }
            self.initialized = true;
        }
        Ok(())
    }

    fn program() -> Gl<u32> {
        unsafe {
            let p = glCreateProgram();
            if p == 0 {
                return Err(OUT_OF_MEMORY);
            }
            for (ty,source) in [
                (0x8b31,c"attribute vec4 position; attribute vec4 color; varying highp vec4 v; void main(){gl_Position=position; gl_PointSize=1.; v=color;}"),
                (0x8b30,c"varying highp vec4 v; void main(){gl_FragColor=v;}")
            ] {
                let s=glCreateShader(ty);
                glShaderSource(s,1,&source.as_ptr(),null());
                glCompileShader(s);
                glAttachShader(p,s);
                glDeleteShader(s);
            }
            glBindAttribLocation(p, 0, c"position".as_ptr());
            glBindAttribLocation(p, 1, c"color".as_ptr());
            glLinkProgram(p);
            let mut linked = 0;
            glGetProgramiv(p, 0x8b82, &mut linked);
            if linked == 0 {
                glDeleteProgram(p);
                return Err(INVALID_OPERATION);
            }
            Ok(p)
        }
    }

    fn draw(program: &mut u32, mode: u32, vertices: &[[[f32; 4]; 2]]) -> Gl {
        if vertices.is_empty() {
            return Ok(());
        }
        if *program == 0 {
            *program = Self::program()?;
        }
        unsafe {
            glUseProgram(*program);
            for i in 0..2 {
                glVertexAttribPointer(i, 4, 0x1406, 0, 32, vertices[0][i as usize].as_ptr().cast());
                glEnableVertexAttribArray(i);
            }
            glDrawArrays(mode, 0, vertices.len() as i32);
            for i in 0..2 {
                glDisableVertexAttribArray(i);
                glVertexAttribPointer(i, 4, 0x1406, 0, 0, null());
            }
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
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let k = a as u32;
        let ints = [a, b, c, d].map(|v| v as i32);
        let [x, y, z, w] = ints;
        let floats = std::array::from_fn::<_, 4, _>(|i| f32::from_bits(cpu.ymm[i][0] as u32));
        let [r, g, blue, alpha] = floats;
        if !self.drawing
            && (super::program::extension(op) || matches!(op, "glDrawArrays" | "glDrawElements"))
        {
            if matches!(op, "glDrawArrays" | "glDrawElements") && self.guest.current == 0 {
                return Err(INVALID_OPERATION);
            }
            let _current = self.native.bind(frame).ok_or(INVALID_OPERATION)?;
            return self.guest.call(op, cpu, img, 0);
        }
        let vertex = op.starts_with("glVertex");
        let color = op.starts_with("glColor") && op != "glColorMask";
        if !color && self.drawing != (vertex || op == "glEnd") {
            return Err(INVALID_OPERATION);
        }
        // Immediate-mode attributes live in this guest context. Only glEnd
        // submits the accumulated vertices, possibly from a different pthread.
        if vertex || color {
            if !exports(op) {
                return Err(INVALID_OPERATION);
            }
            let n = (op.as_bytes()[if color { 7 } else { 8 }] - b'0') as usize;
            let mut data = if op.ends_with("fv") {
                let mut data = [0., 0., 0., 1.];
                match n {
                    2 => data[..2].copy_from_slice(&read_floats::<2>(img, a)?),
                    3 => data[..3].copy_from_slice(&read_floats::<3>(img, a)?),
                    _ => data = read_floats(img, a)?,
                }
                data
            } else if op.ends_with("ub") {
                ints.map(|i| i as u8 as f32 / 255.)
            } else if op.ends_with('i') {
                ints.map(|i| i as f32)
            } else {
                floats
            };
            if n < 4 {
                data[3] = 1.;
            }
            if n == 2 {
                data[2] = 0.;
            }
            if color {
                self.color = data;
            } else {
                if self.vertices.len() >= 1 << 20 {
                    return Err(OUT_OF_MEMORY);
                }
                let v = transform(self.matrices[0].last().unwrap(), data);
                let pos = transform(self.matrices[1].last().unwrap(), v);
                self.vertices.push([pos, self.color]);
            }
            return Ok(0);
        }
        let current = self.native.bind(frame).ok_or(INVALID_OPERATION)?;
        let matrix = self.matrices[self.matrix].last_mut().unwrap();
        match op {
            "glGetError" => {
                return Ok(if self.error == 0 {
                    current.error()
                } else {
                    std::mem::take(&mut self.error)
                } as u64);
            }
            "glHint" => unsafe { glHint(k, b as u32) },
            "glColorMask" => unsafe { glColorMask(k as u8, b as u8, c as u8, d as u8) },
            "glBindTexture" => unsafe { glBindTexture(k, b as u32) },
            "glTexParameteri" => unsafe { glTexParameteri(k, b as u32, z) },
            "glTexParameterf" => unsafe { glTexParameterf(k, b as u32, blue) },
            _ if texture::exports(op) => {
                texture::call(op, cpu, img, self.unpack, &self.guest.unpack, &current)?
            }
            "glViewport" => unsafe { glViewport(x, y, z, w) },
            "glScissor" => unsafe { glScissor(x, y, z, w) },
            "glClearColor" => unsafe { glClearColor(r, g, blue, alpha) },
            "glClearDepth" => unsafe { glClearDepthf(f64::from_bits(cpu.ymm[0][0]) as f32) },
            "glClearStencil" => unsafe { glClearStencil(x) },
            "glClear" => unsafe { glClear(k) },
            "glEnable" => unsafe { glEnable(k) },
            "glDisable" => unsafe { glDisable(k) },
            "glDepthFunc" => unsafe { glDepthFunc(k) },
            "glDepthMask" => unsafe { glDepthMask(k as u8) },
            "glIsEnabled" => return Ok(unsafe { glIsEnabled(k) } as u64),
            "glBlendFunc" => unsafe { glBlendFunc(k, b as u32) },
            "glBlendColorEXT" => unsafe { glBlendColor(r, g, blue, alpha) },
            "glBlendEquationEXT" => unsafe { glBlendEquation(k) },
            "glBlendFuncSeparateEXT" => unsafe {
                glBlendFuncSeparate(k, b as u32, c as u32, d as u32)
            },
            "glFlush" => unsafe { glFlush() },
            "glFinish" => unsafe { glFinish() },
            "glMatrixMode" => {
                self.matrix = match k {
                    0x1700 => 0,
                    0x1701 => 1,
                    _ => return Err(INVALID_ENUM),
                }
            }
            "glLoadIdentity" => *matrix = IDENTITY,
            "glPushMatrix" => {
                let top = *matrix;
                if self.matrices[self.matrix].len() >= 32 {
                    return Err(0x503);
                }
                self.matrices[self.matrix].push(top);
            }
            "glPopMatrix" => {
                if self.matrices[self.matrix].len() == 1 {
                    return Err(0x504);
                }
                self.matrices[self.matrix].pop();
            }
            "glTranslatef" | "glScalef" => {
                let mut m = IDENTITY;
                if op == "glTranslatef" {
                    m[12..15].copy_from_slice(&floats[..3]);
                } else {
                    m[0] = r;
                    m[5] = g;
                    m[10] = blue;
                }
                multiply(matrix, m);
            }
            "glOrtho" => {
                let [l, r, b, t] = std::array::from_fn(|i| f64::from_bits(cpu.ymm[i][0]) as f32);
                let n = f64::from_bits(stack(cpu, img, 5)?) as f32;
                let f = f64::from_bits(stack(cpu, img, 6)?) as f32;
                if l == r || b == t || n == f {
                    return Err(INVALID_VALUE);
                }
                multiply(
                    matrix,
                    [
                        2. / (r - l),
                        0.,
                        0.,
                        0.,
                        0.,
                        2. / (t - b),
                        0.,
                        0.,
                        0.,
                        0.,
                        -2. / (f - n),
                        0.,
                        -(r + l) / (r - l),
                        -(t + b) / (t - b),
                        -(f + n) / (f - n),
                        1.,
                    ],
                );
            }
            "glLoadMatrixf" | "glMultMatrixf" => {
                let values = read_floats(img, a)?;
                if op == "glLoadMatrixf" {
                    *matrix = values
                } else {
                    multiply(matrix, values)
                }
            }
            "glBegin" => {
                if k > 6 {
                    return Err(INVALID_ENUM);
                }
                self.mode = k;
                self.drawing = true;
                self.vertices.clear();
            }
            "glEnd" => {
                self.drawing = false;
                Self::draw(&mut self.program, self.mode, &self.vertices)?;
                unsafe { glUseProgram(self.guest.current) };
            }
            "glPixelStorei" if k == 0xcf2 => self.guest.unpack.set_row(b as i32)?,
            "glPixelStorei" => {
                if !matches!(k, 0xd05 | 0xcf5) {
                    return Err(INVALID_ENUM);
                }
                if !matches!(b, 1 | 2 | 4 | 8) {
                    return Err(INVALID_VALUE);
                }
                if k == 0xd05 {
                    self.pack = b as usize
                } else {
                    self.unpack = b as usize;
                }
            }
            "glReadPixels" => read_pixels(&current, frame.size, cpu, img, self.pack, scratch)?,
            "glGetFloatv" | "glGetIntegerv" => {
                let n = match k {
                    0xba2 | 0x8005 | 0xc10 | 0xc22 => 4,
                    0x0d3a => 2,
                    0x0d33
                    | 0x0d50..=0x0d57
                    | 0x84e0
                    | 0x84e8
                    | 0x8869
                    | 0x8872
                    | 0x8b4c
                    | 0x8b4d
                    | 0x8b8d
                    | 0x8ca6
                    | 0x8ca7
                    | 0x8dfb..=0x8dfd
                    | 0x0c11 => 1,
                    0xcf2 | 0x88ef | 0xd05 | UNPACK_ALIGNMENT | 0x8069 | 0xb71 | 0xb74 | 0xbe2 => 1,
                    _ => return Err(INVALID_ENUM),
                };
                let p = img.writable(b, n * 4).map_err(|_| INVALID_OPERATION)?;
                let mut values = [0i32; 4];
                let float = op == "glGetFloatv";
                if matches!(k, 0xd05 | UNPACK_ALIGNMENT | 0xcf2 | 0x88ef) {
                    let alignment = match k {
                        0xd05 => self.pack,
                        0xcf2 => self.guest.unpack.row,
                        0x88ef => self.guest.unpack.id() as usize,
                        _ => self.unpack,
                    };
                    values[0] = if float {
                        (alignment as f32).to_bits() as i32
                    } else {
                        alignment as i32
                    };
                } else if float {
                    unsafe { glGetFloatv(k, values.as_mut_ptr().cast()) }
                } else {
                    unsafe { glGetIntegerv(k, values.as_mut_ptr()) }
                }
                for (dest, v) in img.mem[p..p + 4 * n]
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(values)
                {
                    dest.copy_from_slice(&v.to_le_bytes());
                }
            }
            _ => return Err(INVALID_OPERATION),
        }
        Ok(0)
    }
}
