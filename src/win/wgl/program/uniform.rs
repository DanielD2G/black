use super::*;

unsafe extern "C" {
    fn glGetActiveUniform(
        program: u32,
        index: u32,
        cap: i32,
        len: *mut i32,
        n: *mut i32,
        ty: *mut u32,
        name: *mut c_char,
    );
    fn glGetActiveAttrib(
        program: u32,
        index: u32,
        cap: i32,
        len: *mut i32,
        n: *mut i32,
        ty: *mut u32,
        name: *mut c_char,
    );
    fn glUniform1fv(loc: i32, n: i32, data: *const f32);
    fn glUniform2fv(loc: i32, n: i32, data: *const f32);
    fn glUniform3fv(loc: i32, n: i32, data: *const f32);
    fn glUniform4fv(loc: i32, n: i32, data: *const f32);
    fn glUniform1iv(loc: i32, n: i32, data: *const i32);
    fn glUniform2iv(loc: i32, n: i32, data: *const i32);
    fn glUniform3iv(loc: i32, n: i32, data: *const i32);
    fn glUniform4iv(loc: i32, n: i32, data: *const i32);
    fn glUniformMatrix2fv(loc: i32, n: i32, transpose: u8, data: *const f32);
    fn glUniformMatrix3fv(loc: i32, n: i32, transpose: u8, data: *const f32);
    fn glUniformMatrix4fv(loc: i32, n: i32, transpose: u8, data: *const f32);
}

pub(super) fn extension(op: &str) -> bool {
    matches!(
        op,
        "glGetActiveUniform"
            | "glGetActiveAttrib"
            | "glUniform1fv"
            | "glUniform2fv"
            | "glUniform3fv"
            | "glUniform4fv"
            | "glUniform1iv"
            | "glUniform2iv"
            | "glUniform3iv"
            | "glUniform4iv"
            | "glUniformMatrix2fv"
            | "glUniformMatrix3fv"
            | "glUniformMatrix4fv"
            | "glUniform2i"
            | "glUniform3i"
            | "glUniform4i"
    )
}

fn active(op: &str, cpu: &Cpu, img: &mut Image) -> Gl {
    let cap = cpu.gpr[8] as i32;
    if !(0..=1 << 20).contains(&cap) {
        return Err(INVALID_VALUE);
    }
    let (len, size, ty, out) = (
        cpu.gpr[9],
        stack(cpu, img, 5)?,
        stack(cpu, img, 6)?,
        stack(cpu, img, 7)?,
    );
    let mut name = vec![0u8; cap.max(1) as usize];
    let (mut length, mut count, mut kind) = (0, 0, 0);
    let get = if op == "glGetActiveAttrib" {
        glGetActiveAttrib
    } else {
        glGetActiveUniform
    };
    unsafe {
        get(
            cpu.gpr[1] as u32,
            cpu.gpr[2] as u32,
            cap,
            &mut length,
            &mut count,
            &mut kind,
            name.as_mut_ptr().cast(),
        )
    };
    if cap > 0 {
        let n = (length.max(0) as usize + 1).min(cap as usize);
        let p = img.writable(out, n).map_err(|_| INVALID_OPERATION)?;
        img.mem[p..p + n].copy_from_slice(&name[..n]);
    }
    for (p, value) in [(len, length as u32), (size, count as u32), (ty, kind)] {
        if p != 0 {
            img.put32(p, value).map_err(|_| INVALID_OPERATION)?;
        }
    }
    Ok(())
}

// Copy to aligned storage. A guest array may be unaligned or cross the end
// of a mapping. ES requires column-major matrices even for transpose=true.
fn upload<const N: usize>(
    img: &Image,
    ptr: u64,
    n: i32,
    transpose: usize,
    send: impl FnOnce(*const f32),
) -> Gl {
    let read = |i: u64| -> Gl<[f32; N]> {
        let p = ptr
            .checked_add(i * (4 * N) as u64)
            .ok_or(INVALID_OPERATION)?;
        let a = floats::<N>(img, p)?;
        Ok(if transpose == 0 {
            a
        } else {
            std::array::from_fn(|j| a[j % transpose * transpose + j / transpose])
        })
    };
    if n == 1 {
        send(read(0)?.as_ptr());
    } else {
        let values = (0..n as u64).map(read).collect::<Gl<Vec<_>>>()?;
        send(values.as_ptr().cast());
    }
    Ok(())
}

pub(super) fn call(op: &str, cpu: &Cpu, img: &mut Image) -> Gl {
    if matches!(op, "glGetActiveUniform" | "glGetActiveAttrib") {
        return active(op, cpu, img);
    }
    let (loc, n, p, t) = (cpu.gpr[1] as i32, cpu.gpr[2] as i32, cpu.gpr[8], cpu.gpr[9]);
    unsafe {
        match op {
            "glUniform2i" => return Ok(glUniform2iv(loc, 1, [n, p as i32].as_ptr())),
            "glUniform3i" => return Ok(glUniform3iv(loc, 1, [n, p as i32, t as i32].as_ptr())),
            "glUniform4i" => {
                return Ok(glUniform4iv(
                    loc,
                    1,
                    [n, p as i32, t as i32, stack(cpu, img, 5)? as i32].as_ptr(),
                ));
            }
            _ => (),
        }
    }
    if !(0..=4096).contains(&n) {
        return Err(INVALID_VALUE);
    }
    if n == 0 || loc == -1 {
        return Ok(());
    }
    let transpose = |dim| if p as u8 != 0 { dim } else { 0 };
    unsafe {
        match op {
            "glUniform1fv" => upload::<1>(img, p, n, 0, |d| glUniform1fv(loc, n, d)),
            "glUniform2fv" => upload::<2>(img, p, n, 0, |d| glUniform2fv(loc, n, d)),
            "glUniform3fv" => upload::<3>(img, p, n, 0, |d| glUniform3fv(loc, n, d)),
            "glUniform4fv" => upload::<4>(img, p, n, 0, |d| glUniform4fv(loc, n, d)),
            "glUniform1iv" => upload::<1>(img, p, n, 0, |d| glUniform1iv(loc, n, d.cast())),
            "glUniform2iv" => upload::<2>(img, p, n, 0, |d| glUniform2iv(loc, n, d.cast())),
            "glUniform3iv" => upload::<3>(img, p, n, 0, |d| glUniform3iv(loc, n, d.cast())),
            "glUniform4iv" => upload::<4>(img, p, n, 0, |d| glUniform4iv(loc, n, d.cast())),
            "glUniformMatrix2fv" => upload::<4>(img, t, n, transpose(2), |d| {
                glUniformMatrix2fv(loc, n, 0, d)
            }),
            "glUniformMatrix3fv" => upload::<9>(img, t, n, transpose(3), |d| {
                glUniformMatrix3fv(loc, n, 0, d)
            }),
            "glUniformMatrix4fv" => upload::<16>(img, t, n, transpose(4), |d| {
                glUniformMatrix4fv(loc, n, 0, d)
            }),
            _ => Err(INVALID_OPERATION),
        }
    }
}
