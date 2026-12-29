use super::*;

pub(super) const LUID: u64 = 1;
pub(super) const ADAPTER: &str = r"\\?\DISPLAY#BLACK#ADAPTER";
const INTERNAL: u32 = 0x80000000;
const INVALID: u64 = 87;
const UNSUPPORTED: u64 = 50;
const SMALL: u64 = 122;

fn fields(img: &mut Image, p: u64, values: &[u32]) -> Result<()> {
    let len = values.len() * 4;
    let start = img.writable(p, len)?;
    for (dst, value) in img.mem[start..start + len]
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(values)
    {
        *dst = value.to_le_bytes();
    }
    Ok(())
}

fn signal(img: &mut Image, p: u64) -> Result<()> {
    let lines = DESKTOP_MODE.height * DESKTOP_MODE.hz;
    img.put64(p, DESKTOP_MODE.width as u64 * lines as u64)?;
    fields(
        img,
        p + 8,
        &[
            lines,
            1,
            DESKTOP_MODE.hz,
            1,
            DESKTOP_MODE.width,
            DESKTOP_MODE.height,
            DESKTOP_MODE.width,
            DESKTOP_MODE.height,
            0,
            1,
        ],
    )
}

fn device(img: &mut Image, p: u64) -> Result<u64> {
    if p == 0 {
        return Ok(INVALID);
    }
    img.offset(p, 20)?;
    let kind = read32(img, p)?;
    let len = read32(img, p + 4)? as usize;
    let required = match kind {
        1 => 84,
        2 => 420,
        3 => 80,
        4 => 276,
        6 => 24,
        9 => 32,
        _ => return Ok(UNSUPPORTED),
    };
    if len < required || img.read64(p + 8)? != LUID || read32(img, p + 16)? != 0 {
        return Ok(INVALID);
    }
    let i = img.writable(p, required)?;
    img.mem[i + 20..i + required].fill(0);
    match kind {
        1 => {
            output(img, p + 20, 32, r"\\.\DISPLAY1", true)?;
        }
        2 => {
            fields(img, p + 20, &[2, INTERNAL])?;
            output(img, p + 36, 64, "Black Display", true)?;
            output(img, p + 164, 128, r"\\?\DISPLAY#BLACK#1", true)?;
        }
        3 => {
            fields(img, p + 20, &[DESKTOP_MODE.width, DESKTOP_MODE.height])?;
            signal(img, p + 32)?;
        }
        4 => {
            output(img, p + 20, 128, ADAPTER, true)?;
        }
        6 => write32(img, p + 20, INTERNAL)?,
        9 => write32(img, p + 28, 8)?,
        _ => unreachable!(),
    }
    Ok(0)
}

pub(super) fn query(op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
    let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
    if op == "DisplayConfigGetDeviceInfo" {
        return device(img, a);
    }
    let flags = a as u32;
    if !matches!(flags & 7, 1 | 2 | 4) || flags & !0x77 != 0 || b == 0 || c == 0 {
        return Ok(INVALID);
    }
    if op == "GetDisplayConfigBufferSizes" {
        write32(img, b, 1)?;
        write32(img, c, 2)?;
        return Ok(0);
    }
    let modes = stack(img, cpu, 5)?;
    let topology = stack(img, cpu, 6)?;
    if d == 0 || modes == 0 || (flags & 7 == 4) != (topology != 0) {
        return Ok(INVALID);
    }
    if read32(img, b)? < 1 || read32(img, d)? < 2 {
        return Ok(SMALL);
    }
    let path = img.writable(c, 72)?;
    let data = img.writable(modes, 128)?;
    img.mem[path..path + 72].fill(0);
    img.mem[data..data + 128].fill(0);
    img.put64(c, LUID)?;
    write32(img, c + 16, 1)?;
    img.put64(c + 20, LUID)?;
    fields(
        img,
        c + 32,
        &[1, INTERNAL, 1, 1, DESKTOP_MODE.hz, 1, 1, 1, 1, 1],
    )?;
    write32(img, modes, 1)?;
    img.put64(modes + 8, LUID)?;
    fields(
        img,
        modes + 16,
        &[DESKTOP_MODE.width, DESKTOP_MODE.height, 4],
    )?;
    write32(img, modes + 64, 2)?;
    img.put64(modes + 72, LUID)?;
    signal(img, modes + 80)?;
    write32(img, b, 1)?;
    write32(img, d, 2)?;
    if topology != 0 {
        write32(img, topology, 1)?;
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn topology_limits_buffers_and_preserves_header() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let base = img.stack - 4096;
        let mut cpu = Cpu::default();
        cpu.gpr[4] = img.stack;
        cpu.gpr[1] = 2;
        cpu.gpr[2] = base;
        cpu.gpr[8] = base + 4;
        assert_eq!(query("GetDisplayConfigBufferSizes", &cpu, &mut img), Ok(0));
        assert_eq!(img.read64(base).unwrap(), 0x200000001);
        let path = base + 64;
        let modes = base + 256;
        cpu.gpr[8] = path;
        cpu.gpr[9] = base + 4;
        img.put64(img.stack + 40, modes).unwrap();
        img.put64(img.stack + 48, 0).unwrap();
        write32(&mut img, base + 4, 1).unwrap();
        img.put64(path, 42).unwrap();
        assert_eq!(query("QueryDisplayConfig", &cpu, &mut img), Ok(SMALL));
        assert_eq!(img.read64(path).unwrap(), 42);
        write32(&mut img, base + 4, 2).unwrap();
        assert_eq!(query("QueryDisplayConfig", &cpu, &mut img), Ok(0));
        assert_eq!(img.read64(path + 20).unwrap(), LUID);
        assert_eq!(img.read64(modes + 72).unwrap(), LUID);
        let desc = base + 512;
        fields(&mut img, desc, &[2, 420, 1, 0, 0]).unwrap();
        assert_eq!(device(&mut img, desc), Ok(0));
        assert_eq!(img.read64(desc).unwrap(), (420 << 32) | 2);
        assert_eq!(string(&img, desc + 36, true).unwrap(), "Black Display");
    }
}
