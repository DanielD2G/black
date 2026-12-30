//! Programmable WGL calls on 64-bit guests. The driver only sees host slices
//! for the duration of a call. Client arrays stay as guest addresses until draw.
use super::{
    Cpu, Image,
    gl::{Gl, INVALID_ENUM, INVALID_OPERATION, INVALID_VALUE, OUT_OF_MEMORY},
    pixels::{MAX_READ, floats, stack},
};
use crate::win::byte_string;
use std::ffi::{c_char, c_void};
use std::ptr::null;

mod arrays;
mod targets;

#[derive(Default)]
pub(super) struct Program {
    arrays: arrays::Arrays,
    pub(super) current: u32,
}

pub(super) fn extension(op: &str) -> bool {
    !crate::wow::enabled()
        && (arrays::extension(op)
            || targets::extension(op)
            || matches!(
                op,
                "glActiveTexture"
                    | "glBlendEquationSeparate"
                    | "glBlendFuncSeparate"
                    | "glCreateProgram"
                    | "glCreateShader"
                    | "glDeleteProgram"
                    | "glDeleteShader"
                    | "glShaderSource"
                    | "glCompileShader"
                    | "glAttachShader"
                    | "glDetachShader"
                    | "glLinkProgram"
                    | "glUseProgram"
                    | "glGetProgramiv"
                    | "glGetShaderiv"
                    | "glGetProgramInfoLog"
                    | "glGetShaderInfoLog"
                    | "glGetUniformLocation"
                    | "glGetAttribLocation"
                    | "glBindAttribLocation"
                    | "glUniform1i"
                    | "glUniform1f"
                    | "glUniform2f"
                    | "glUniform3f"
                    | "glUniform4f"
                    | "glUniformMatrix4fv"
            ))
}

unsafe extern "C" {
    fn glActiveTexture(unit: u32);
    fn glBlendEquationSeparate(rgb: u32, a: u32);
    fn glBlendFuncSeparate(src: u32, dst: u32, sa: u32, da: u32);
    fn glCreateProgram() -> u32;
    fn glCreateShader(ty: u32) -> u32;
    fn glDeleteProgram(program: u32);
    fn glDeleteShader(shader: u32);
    fn glShaderSource(shader: u32, count: i32, strings: *const *const c_char, lengths: *const i32);
    fn glCompileShader(shader: u32);
    fn glAttachShader(program: u32, shader: u32);
    fn glDetachShader(program: u32, shader: u32);
    fn glLinkProgram(program: u32);
    fn glUseProgram(program: u32);
    fn glGetProgramiv(program: u32, key: u32, out: *mut i32);
    fn glGetShaderiv(shader: u32, key: u32, out: *mut i32);
    fn glGetProgramInfoLog(id: u32, size: i32, len: *mut i32, buf: *mut c_char);
    fn glGetShaderInfoLog(id: u32, size: i32, len: *mut i32, buf: *mut c_char);
    fn glGetUniformLocation(program: u32, name: *const c_char) -> i32;
    fn glGetAttribLocation(program: u32, name: *const c_char) -> i32;
    fn glBindAttribLocation(program: u32, index: u32, name: *const c_char);
    fn glUniform1i(location: i32, x: i32);
    fn glUniform1f(location: i32, x: f32);
    fn glUniform2f(location: i32, x: f32, y: f32);
    fn glUniform3f(location: i32, x: f32, y: f32, z: f32);
    fn glUniform4f(location: i32, x: f32, y: f32, z: f32, w: f32);
    fn glUniformMatrix4fv(location: i32, count: i32, transpose: u8, data: *const f32);
}

const MAX_SOURCE: usize = 4 << 20;
fn source(img: &Image, count: i32, ptr: u64, lengths: u64) -> Gl<Vec<u8>> {
    if !(0..=4096).contains(&count) {
        return Err(INVALID_VALUE);
    }
    let mut text = Vec::new();
    for i in 0..count as u64 {
        let at = ptr.checked_add(i * 8).ok_or(INVALID_OPERATION)?;
        let p = img.read64(at).map_err(|_| INVALID_OPERATION)?;
        let n = if lengths == 0 {
            -1
        } else {
            img.read32(lengths.checked_add(i * 4).ok_or(INVALID_OPERATION)?)
                .map_err(|_| INVALID_OPERATION)? as i32
        };
        let room = MAX_SOURCE - text.len();
        if n < 0 {
            text.extend_from_slice(
                byte_string(img, p, room + 1, None).map_err(|_| INVALID_OPERATION)?,
            );
        } else if n != 0 {
            let len = n as usize;
            if len > room {
                return Err(OUT_OF_MEMORY);
            }
            let off = img.offset(p, len).map_err(|_| INVALID_OPERATION)?;
            text.extend_from_slice(&img.mem[off..off + len]);
        }
    }
    Ok(text)
}

// Both languages use attribute/varying and texture2D. A desktop version
// directive is not valid ES, and the fragment language needs a default precision.
#[cfg(any(target_os = "android", test))]
fn for_es(text: &[u8]) -> Vec<u8> {
    let mut out = b"#version 100\n".to_vec();
    let mut body = text;
    if let Some(first) = text.iter().position(|c| !c.is_ascii_whitespace())
        && text[first..].starts_with(b"#version")
    {
        let end = text[first..]
            .iter()
            .position(|&c| c == b'\n')
            .map_or(text.len(), |n| first + n);
        let version = std::str::from_utf8(&text[first..end])
            .unwrap_or("")
            .split_whitespace()
            .nth(1);
        if !matches!(version, Some("110" | "120" | "100")) {
            return text.to_vec();
        }
        body = &text[(end + 1).min(text.len())..];
    }
    out.extend_from_slice(b"precision highp float;\nprecision highp int;\n#line 1\n");
    out.extend_from_slice(body);
    out
}

fn log(img: &mut Image, shader: bool, id: u32, cap: i32, length: u64, out: u64) -> Gl {
    if !(0..=1 << 20).contains(&cap) {
        return Err(INVALID_VALUE);
    }
    let mut bytes = vec![0u8; cap.max(1) as usize];
    let mut n = 0;
    let get = if shader {
        glGetShaderInfoLog
    } else {
        glGetProgramInfoLog
    };
    unsafe { get(id, cap, &mut n, bytes.as_mut_ptr().cast()) };
    if cap > 0 {
        let len = (n.max(0) as usize + 1).min(cap as usize);
        let p = img.writable(out, len).map_err(|_| INVALID_OPERATION)?;
        img.mem[p..p + len].copy_from_slice(&bytes[..len]);
    }
    if length != 0 {
        img.put32(length, n as u32).map_err(|_| INVALID_OPERATION)?;
    }
    Ok(())
}

impl Program {
    pub(super) fn call(
        &mut self,
        op: &str,
        cpu: &Cpu,
        img: &mut Image,
        default_fb: u32,
    ) -> Gl<u64> {
        let (a, b, c, d) = (cpu.gpr[1] as u32, cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]);
        let (x, y, z) = (b as u32, c as u32, d as u32);
        let loc = a as i32;
        let f = |i: usize| f32::from_bits(cpu.ymm[i][0] as u32);
        // All pointer parameters below refer to bounded temporaries. Native
        // object names and enums are validated by the current GL context.
        unsafe {
            match op {
                "glActiveTexture" => glActiveTexture(a),
                "glBlendEquationSeparate" => glBlendEquationSeparate(a, x),
                "glBlendFuncSeparate" => glBlendFuncSeparate(a, x, y, z),
                "glCreateProgram" => return Ok(glCreateProgram().into()),
                "glCreateShader" => return Ok(glCreateShader(a).into()),
                "glDeleteProgram" => glDeleteProgram(a),
                "glDeleteShader" => glDeleteShader(a),
                "glCompileShader" => glCompileShader(a),
                "glAttachShader" => glAttachShader(a, x),
                "glDetachShader" => glDetachShader(a, x),
                "glLinkProgram" => glLinkProgram(a),
                "glUseProgram" => {
                    glUseProgram(a);
                    self.current = a;
                }
                "glShaderSource" => {
                    let text = source(img, x as i32, c, d)?;
                    #[cfg(target_os = "android")]
                    let text = for_es(&text);
                    glShaderSource(a, 1, &text.as_ptr().cast(), &(text.len() as i32));
                }
                "glGetProgramiv" | "glGetShaderiv" => {
                    let mut n = 0;
                    if op == "glGetProgramiv" {
                        if !matches!(x, 0x8b80 | 0x8b82..=0x8b87 | 0x8b89 | 0x8b8a) {
                            return Err(INVALID_ENUM);
                        }
                        glGetProgramiv(a, x, &mut n);
                    } else {
                        if !matches!(x, 0x8b4f | 0x8b80 | 0x8b81 | 0x8b84 | 0x8b88) {
                            return Err(INVALID_ENUM);
                        }
                        glGetShaderiv(a, x, &mut n);
                    }
                    img.put32(c, n as u32).map_err(|_| INVALID_OPERATION)?;
                }
                "glGetProgramInfoLog" | "glGetShaderInfoLog" => {
                    log(img, op == "glGetShaderInfoLog", a, x as i32, c, d)?
                }
                "glGetUniformLocation" | "glGetAttribLocation" | "glBindAttribLocation" => {
                    let bind = op == "glBindAttribLocation";
                    let bytes = byte_string(img, if bind { c } else { b }, 4096, None)
                        .map_err(|_| INVALID_OPERATION)?;
                    let name = std::ffi::CString::new(bytes).map_err(|_| INVALID_VALUE)?;
                    if bind {
                        glBindAttribLocation(a, x, name.as_ptr());
                    } else {
                        let index = if op == "glGetUniformLocation" {
                            glGetUniformLocation(a, name.as_ptr())
                        } else {
                            glGetAttribLocation(a, name.as_ptr())
                        };
                        return Ok(index as u32 as u64);
                    }
                }
                "glUniform1i" => glUniform1i(loc, x as i32),
                "glUniform1f" => glUniform1f(loc, f(1)),
                "glUniform2f" => glUniform2f(loc, f(1), f(2)),
                "glUniform3f" => glUniform3f(loc, f(1), f(2), f(3)),
                "glUniform4f" => glUniform4f(
                    loc,
                    f(1),
                    f(2),
                    f(3),
                    f32::from_bits(stack(cpu, img, 5)? as u32),
                ),
                "glUniformMatrix4fv" => {
                    if x > 4096 {
                        return Err(INVALID_VALUE);
                    }
                    if x == 0 || loc == -1 {
                        return Ok(0);
                    }
                    let read = |i: u32| -> Gl<[f32; 16]> {
                        let mut m = floats::<16>(
                            img,
                            d.checked_add(i as u64 * 64).ok_or(INVALID_OPERATION)?,
                        )?;
                        if y as u8 != 0 {
                            m = std::array::from_fn(|j| m[j % 4 * 4 + j / 4]);
                        }
                        Ok(m)
                    };
                    if x == 1 {
                        glUniformMatrix4fv(loc, 1, 0, read(0)?.as_ptr());
                    } else {
                        let m = (0..x).map(read).collect::<Gl<Vec<_>>>()?;
                        glUniformMatrix4fv(loc, x as i32, 0, m.as_ptr().cast());
                    }
                }
                _ if targets::extension(op) => return targets::call(op, cpu, img, default_fb),
                _ => self.arrays.call(op, cpu, img)?,
            }
        }
        Ok(0)
    }
}

#[test]
fn source_fragments_use_explicit_lengths_or_a_nul_and_a_bounded_pointer_table() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let p = img.stack - 1024;
    img.put64(p, p + 64).unwrap();
    img.put64(p + 8, p + 72).unwrap();
    img.put32(p + 16, 3).unwrap();
    img.put32(p + 20, u32::MAX).unwrap();
    img.put64(p + 64, u64::from_le_bytes(*b"abc12345")).unwrap();
    img.put64(p + 72, u64::from_le_bytes(*b"def\0xxxx"))
        .unwrap();
    assert_eq!(source(&img, 2, p, p + 16).unwrap(), b"abcdef");
    assert!(source(&img, 2, u64::MAX, p + 16).is_err());
    img.put32(p + 16, (MAX_SOURCE + 1) as u32).unwrap();
    assert_eq!(source(&img, 2, p, p + 16), Err(OUT_OF_MEMORY));
    let es = for_es(b" \n#version 120\nvoid main() {}");
    assert!(es.starts_with(b"#version 100\nprecision highp float;"));
    assert!(es.ends_with(b"void main() {}"));
    assert_eq!(for_es(b"#version 330 core\n"), b"#version 330 core\n");
}
