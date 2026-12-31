use super::*;

unsafe extern "C" {
    fn glGenTextures(n: i32, ids: *mut u32);
    fn glDeleteTextures(n: i32, ids: *const u32);
    #[cfg(target_os = "macos")]
    fn glDrawBuffer(mode: u32);
    #[cfg(target_os = "macos")]
    fn glReadBuffer(mode: u32);
    fn glTexParameterfv(target: u32, key: u32, data: *const f32);
    fn glGetTexParameterfv(target: u32, key: u32, data: *mut f32);
    fn glTexParameteriv(target: u32, key: u32, data: *const i32);
    fn glGetTexParameteriv(target: u32, key: u32, data: *mut i32);
    #[cfg(target_os = "macos")]
    fn glGetTexLevelParameteriv(target: u32, level: i32, key: u32, data: *mut i32);
    #[cfg(target_os = "macos")]
    fn glGetTexLevelParameterfv(target: u32, level: i32, key: u32, data: *mut f32);
    fn glPixelStorei(key: u32, value: i32);
    fn glTexImage2D(
        target: u32,
        level: i32,
        internal: i32,
        w: i32,
        h: i32,
        border: i32,
        format: u32,
        ty: u32,
        pixels: *const u8,
    );
    fn glTexSubImage2D(
        target: u32,
        level: i32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        format: u32,
        ty: u32,
        pixels: *const u8,
    );
    fn glCopyTexImage2D(
        target: u32,
        level: i32,
        internal: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        border: i32,
    );
    fn glCopyTexSubImage2D(
        target: u32,
        level: i32,
        x: i32,
        y: i32,
        sx: i32,
        sy: i32,
        w: i32,
        h: i32,
    );
}

pub(super) fn exports(op: &str) -> bool {
    matches!(
        op,
        "glGenTextures"
            | "glDeleteTextures"
            | "glReadBuffer"
            | "glDrawBuffer"
            | "glTexParameterfv"
            | "glGetTexParameterfv"
            | "glTexParameteriv"
            | "glGetTexParameteriv"
            | "glGetTexLevelParameteriv"
            | "glGetTexLevelParameterfv"
            | "glTexImage2D"
            | "glTexSubImage2D"
            | "glCopyTexImage2D"
            | "glCopyTexSubImage2D"
            | "glDrawArrays"
            | "glDrawElements"
    )
}

fn dimensions(w: i32, h: i32) -> Gl {
    if !(0..=16384).contains(&w) || !(0..=16384).contains(&h) {
        return Err(INVALID_VALUE);
    }
    if (w as usize) * (h as usize) > MAX_READ / 4 {
        return Err(OUT_OF_MEMORY);
    }
    Ok(())
}

pub(super) fn call(
    op: &str,
    cpu: &Cpu,
    img: &mut Image,
    unpack: usize,
    source: &super::super::program::Unpack,
    #[cfg(target_os = "android")] current: &cgl::Current<'_>,
) -> Gl {
    let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
    let (target, level) = (a as u32, b as i32);
    let arg = |i| stack(cpu, img, i).map(|v| v as i32);
    #[cfg(target_os = "android")]
    let binding = || -> Gl<(u32, i32)> {
        if target != 0xde1 {
            return Err(INVALID_ENUM);
        }
        let mut id = 0;
        unsafe { glGetIntegerv(0x8069, &mut id) };
        Ok((id as u32, level))
    };
    #[cfg(target_os = "android")]
    let define = |w, h| -> Gl {
        let error = current.error();
        if error != 0 {
            return Err(error);
        }
        current.texture(binding()?, Some([w, h, c as i32]));
        Ok(())
    };
    match op {
        "glGenTextures" | "glDeleteTextures" => {
            let count = target as i32;
            if !(0..=65536).contains(&count) {
                return Err(INVALID_VALUE);
            }
            if count == 0 {
                return Ok(());
            }
            let len = count as usize * 4;
            let mut ids = vec![0u32; count as usize];
            if op == "glGenTextures" {
                let p = img.writable(b, len).map_err(|_| INVALID_OPERATION)?;
                unsafe { glGenTextures(count, ids.as_mut_ptr()) };
                for (dst, id) in img.mem[p..p + len]
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(ids)
                {
                    dst.copy_from_slice(&id.to_le_bytes());
                }
            } else {
                let p = img.offset(b, len).map_err(|_| INVALID_OPERATION)?;
                for (id, src) in ids.iter_mut().zip(img.mem[p..p + len].as_chunks::<4>().0) {
                    *id = u32::from_le_bytes(*src);
                }
                unsafe { glDeleteTextures(count, ids.as_ptr()) };
                #[cfg(target_os = "android")]
                current.forget(&ids);
            }
        }
        // A pbuffer has one color buffer for the two window aliases.
        #[cfg(target_os = "android")]
        "glReadBuffer" | "glDrawBuffer" => match target {
            0x400..=0x405 | 0x408 => (),
            _ => return Err(INVALID_ENUM),
        },
        #[cfg(target_os = "macos")]
        "glReadBuffer" | "glDrawBuffer" => {
            // The guest window's front and back map to the bound color attachment.
            let mode = match target {
                0 => 0,
                0x400..=0x405 | 0x408 => 0x8ce0,
                _ => return Err(INVALID_ENUM),
            };
            unsafe {
                if op == "glReadBuffer" {
                    glReadBuffer(mode)
                } else {
                    glDrawBuffer(mode)
                }
            }
        }
        "glTexParameteriv" | "glGetTexParameteriv" | "glTexParameterfv" | "glGetTexParameterfv" => {
            let key = b as u32;
            let n = if matches!(key, 0x1004 | 0x8e46) {
                16
            } else {
                4
            };
            let mut values = [0i32; 4];
            if matches!(op, "glTexParameteriv" | "glTexParameterfv") {
                let p = img.offset(c, n).map_err(|_| INVALID_OPERATION)?;
                for (v, src) in values.iter_mut().zip(img.mem[p..p + n].as_chunks::<4>().0) {
                    *v = i32::from_le_bytes(*src);
                }
                if op == "glTexParameterfv" {
                    let floats = values.map(|v| f32::from_bits(v as u32));
                    unsafe { glTexParameterfv(target, key, floats.as_ptr()) }
                } else {
                    unsafe { glTexParameteriv(target, key, values.as_ptr()) }
                }
            } else {
                let p = img.writable(c, n).map_err(|_| INVALID_OPERATION)?;
                if op == "glGetTexParameterfv" {
                    let mut floats = [0f32; 4];
                    unsafe { glGetTexParameterfv(target, key, floats.as_mut_ptr()) }
                    values = floats.map(|v| v.to_bits() as i32);
                } else {
                    unsafe { glGetTexParameteriv(target, key, values.as_mut_ptr()) }
                }
                for (dst, v) in img.mem[p..p + n]
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(values)
                {
                    dst.copy_from_slice(&v.to_le_bytes());
                }
            }
        }
        "glGetTexLevelParameteriv" | "glGetTexLevelParameterfv" => {
            let p = img.writable(d, 4).map_err(|_| INVALID_OPERATION)?;
            #[cfg(target_os = "android")]
            let v = {
                if level < 0 {
                    return Err(INVALID_VALUE);
                }
                let values = current.texture(binding()?, None);
                let value = match c as u32 {
                    0x1000 => values[0],
                    0x1001 => values[1],
                    0x1003 => values[2],
                    _ => return Err(INVALID_ENUM),
                };
                if op.ends_with("fv") {
                    (value as f32).to_bits() as i32
                } else {
                    value
                }
            };
            #[cfg(target_os = "macos")]
            let mut v = 0;
            #[cfg(target_os = "macos")]
            if op == "glGetTexLevelParameteriv" {
                unsafe { glGetTexLevelParameteriv(target, level, c as u32, &mut v) }
            } else {
                let mut val = 0.0;
                unsafe { glGetTexLevelParameterfv(target, level, c as u32, &mut val) }
                v = val.to_bits() as i32;
            }
            img.mem[p..p + 4].copy_from_slice(&v.to_le_bytes());
        }
        "glTexImage2D" | "glTexSubImage2D" => {
            let sub = op == "glTexSubImage2D";
            let (w, h) = if sub {
                (arg(5)?, arg(6)?)
            } else {
                (d as i32, arg(5)?)
            };
            dimensions(w, h)?;
            let (format, ty, ptr) = (arg(7)? as u32, arg(8)? as u32, stack(cpu, img, 9)?);
            let pixel = cgl::pixel_bytes(format, ty).ok_or(INVALID_ENUM)?;
            let row = w as usize * pixel;
            let pitch = if source.row == 0 {
                row
            } else {
                source.row * pixel
            };
            let stride = pitch.next_multiple_of(unpack);
            let border = if sub { 0 } else { arg(6)? };
            let send = |data: *const u8| unsafe {
                glPixelStorei(UNPACK_ALIGNMENT, 1);
                if sub {
                    glTexSubImage2D(target, level, c as i32, d as i32, w, h, format, ty, data);
                } else {
                    glTexImage2D(target, level, c as i32, w, h, border, format, ty, data);
                }
            };
            if w == 0 || h == 0 || ptr == 0 && !sub && source.id() == 0 {
                send(std::ptr::null());
            } else {
                let len = stride * (h as usize - 1) + row;
                if len > MAX_READ {
                    return Err(OUT_OF_MEMORY);
                }
                source.pixels(img, ptr, len, |bytes| {
                    if stride == row || h == 1 {
                        send(bytes.as_ptr());
                    } else {
                        // ES 2 need not have UNPACK_ROW_LENGTH. Never leave
                        // that state set when the next upload uses guest RAM.
                        let mut packed = Vec::with_capacity(row * h as usize);
                        for i in 0..h as usize {
                            packed.extend_from_slice(&bytes[i * stride..i * stride + row]);
                        }
                        send(packed.as_ptr());
                    }
                })?;
            }
            #[cfg(target_os = "android")]
            if !sub {
                define(w, h)?;
            }
        }
        "glCopyTexImage2D" => {
            let (w, h) = (arg(6)?, arg(7)?);
            dimensions(w, h)?;
            unsafe { glCopyTexImage2D(target, level, c as u32, d as i32, arg(5)?, w, h, arg(8)?) }
            #[cfg(target_os = "android")]
            define(w, h)?;
        }
        "glCopyTexSubImage2D" => {
            let (w, h) = (arg(7)?, arg(8)?);
            dimensions(w, h)?;
            unsafe {
                glCopyTexSubImage2D(target, level, c as i32, d as i32, arg(5)?, arg(6)?, w, h)
            }
        }
        // Client vertex arrays are unavailable. Never send a guest index
        // pointer to the host without a checked array binding.
        "glDrawArrays" | "glDrawElements" => return Err(INVALID_OPERATION),
        _ => return Err(INVALID_ENUM),
    }
    Ok(())
}
