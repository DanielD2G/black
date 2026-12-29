use super::{
    Cpu, Image, cgl,
    gl::{Gl, INVALID_ENUM, INVALID_OPERATION, INVALID_VALUE, OUT_OF_MEMORY},
};
pub(super) const MAX_READ: usize = 64 << 20;
pub(super) fn stack(cpu: &Cpu, img: &Image, slot: u64) -> Gl<u64> {
    let addr = cpu.gpr[4].checked_add(8 * slot).ok_or(INVALID_OPERATION)?;
    img.read64(addr).map_err(|_| INVALID_OPERATION)
}

pub(super) fn floats<const N: usize>(img: &Image, ptr: u64) -> Gl<[f32; N]> {
    let start = img.offset(ptr, N * 4).map_err(|_| INVALID_OPERATION)?;
    let b = &img.mem[start..start + N * 4];
    Ok(std::array::from_fn(|i| {
        f32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap())
    }))
}

pub(super) fn read_pixels(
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
