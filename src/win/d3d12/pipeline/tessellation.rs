use super::*;

#[derive(Hash, PartialEq)]
pub(super) struct Tessellation {
    pub points: u32,
    hull: Box<[u32]>,
    domain: Box<[u32]>,
}

#[repr(C)]
pub(super) struct Patch {
    hull: *const u32,
    domain: *const u32,
    hull_size: usize,
    domain_size: usize,
    points: u32,
}

impl Tessellation {
    pub fn parse(img: &Image, ptr: u64) -> Result<Box<Self>> {
        let read = |slot| {
            let size = img.read64(ptr + slot + 8)?;
            if !(32..=1 << 20).contains(&size) {
                return Err("invalid D3D12 patch bytecode size".to_owned());
            }
            let off = img.offset(img.read64(ptr + slot)?, size as usize)?;
            Ok(&img.mem[off..off + size as usize])
        };
        let hull = read(56)?;
        let domain = read(40)?;
        let result = Self::compile(hull, domain);
        if result.is_err() {
            d3d11::Program::diagnostic12(hull, 3);
            d3d11::Program::diagnostic12(domain, 4);
        }
        result
    }

    #[cfg(not(black_tessellation))]
    fn compile(_: &[u8], _: &[u8]) -> Result<Box<Self>> {
        Err("D3D12 tessellation requires a build with the DXIL patch compiler".into())
    }

    #[cfg(black_tessellation)]
    fn compile(hull: &[u8], domain: &[u8]) -> Result<Box<Self>> {
        let (points, outputs) = interface(hull, 3).ok_or("unsupported hull interface")?;
        let (inputs, _) = interface(domain, 4).ok_or("unsupported domain interface")?;
        if inputs != outputs {
            return Err("D3D12 hull/domain control point mismatch".into());
        }
        Ok(Box::new(Self {
            points,
            hull: translate(hull, 3)?,
            domain: translate(domain, 4)?,
        }))
    }

    pub fn bytes(&self) -> usize {
        (self.hull.len() + self.domain.len()) * 4
    }

    pub fn patch(&self) -> Patch {
        Patch {
            hull: self.hull.as_ptr(),
            domain: self.domain.as_ptr(),
            hull_size: self.hull.len() * 4,
            domain_size: self.domain.len() * 4,
            points: self.points,
        }
    }
}

#[cfg(any(black_tessellation, test))]
fn interface(bytes: &[u8], stage: u32) -> Option<(u32, u32)> {
    fn word(bytes: &[u8], off: usize) -> Option<u32> {
        Some(u32::from_le_bytes(
            bytes.get(off..off + 4)?.try_into().ok()?,
        ))
    }
    let count = word(bytes, 28)? as usize;
    let mut end = 32 + count * 4;
    let mut seen = 0;
    let mut points = None;
    for i in 0..count {
        let start = word(bytes, 32 + 4 * i)? as usize;
        if start < end {
            return None;
        }
        end = start + 8 + word(bytes, start + 4)? as usize;
        let data = bytes.get(start + 8..end)?;
        let tag = bytes.get(start..start + 4)?;
        let bit = match tag {
            b"ISG1" | b"OSG1" => {
                if word(data, 0)? != 1
                    || word(data, 4)? != 8
                    || word(data, 16)? != 0
                    || word(data, 20)? != 1
                    || word(data, 24)? != 3
                    || word(data, 28)? != 0
                    || *data.get(32)? != 15
                {
                    return None;
                }
                if tag == b"ISG1" { 1 } else { 2 }
            }
            b"PSG1" => {
                if word(data, 0)? != 4 || word(data, 4)? != 8 {
                    return None;
                }
                for j in 0..4 {
                    let p = 8 + j * 32;
                    if word(data, p + 12)? != if j == 3 { 14 } else { 13 }
                        || word(data, p + 8)? != if j == 3 { 0 } else { j as u32 }
                        || word(data, p + 16)? != 3
                    {
                        return None;
                    }
                }
                4
            }
            b"PSV0" => {
                let size = word(data, 0)? as usize;
                if size < 24
                    || word(data, size + 4)? != 0
                    || word(data, 12)? != 2
                    || (size >= 28 && *data.get(28)? as u32 != stage)
                {
                    return None;
                }
                let input = word(data, 4)?;
                let output = if stage == 3 {
                    if !matches!(word(data, 16)?, 3 | 4) {
                        return None;
                    }
                    word(data, 8)?
                } else {
                    if data[8] != 1 {
                        return None;
                    }
                    1
                };
                if !(1..=32).contains(&input) || !(1..=32).contains(&output) {
                    return None;
                }
                points = Some((input, output));
                8
            }
            _ => continue,
        };
        if seen & bit != 0 {
            return None;
        }
        seen |= bit;
    }
    if seen == 15 && end == bytes.len() {
        points
    } else {
        None
    }
}

#[cfg(black_tessellation)]
fn translate(code: &[u8], stage: u32) -> Result<Box<[u32]>> {
    unsafe extern "C" {
        fn black_tess_compile(
            code: *const u8,
            size: usize,
            stage: u32,
            words: *mut *mut u32,
            bytes: *mut usize,
        ) -> i32;
        fn black_tess_free(words: *mut u32);
    }
    let mut raw = std::ptr::null_mut();
    let mut size = 0;
    let rc = unsafe { black_tess_compile(code.as_ptr(), code.len(), stage, &mut raw, &mut size) };
    if rc != 0 || raw.is_null() || !(20..=MAX_SPIRV).contains(&size) || !size.is_multiple_of(4) {
        unsafe { black_tess_free(raw) };
        return Err(format!("DXIL patch conversion stage={stage} rc={rc}"));
    }
    let words = unsafe { std::slice::from_raw_parts(raw, size / 4) }.into();
    unsafe { black_tess_free(raw) };
    Ok(words)
}

#[test]
fn reject_truncated_or_missing_interfaces() {
    for length in [0, 1, 28, 32, 48, 256] {
        assert!(interface(&vec![0xff; length], 3).is_none());
        assert!(interface(&vec![0; length], 4).is_none());
    }
}
