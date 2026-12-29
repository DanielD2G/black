// Automation values live entirely in guest memory. Keep allocation metadata outside
// the mutable SAFEARRAY descriptor so bounds and pvData cannot redirect a free.
use super::*;

const INVALID: u64 = 0x80070057;
const BAD_TYPE: u64 = 0x80020008;
const MISMATCH: u64 = 0x80020005;
const OVERFLOW: u64 = 0x8002000a;
const LOCKED: u64 = 0x8002000d;
const OUT_OF_MEMORY: u64 = 0x8007000e;

#[derive(Default)]
pub(super) struct Automation {
    strings: BTreeSet<u64>,
    arrays: BTreeMap<u64, Array>,
}

#[derive(Clone, Copy)]
struct Array {
    data: u64,
    count: usize,
    vt: u16,
    dims: u16,
    locks: u32,
}

fn u32_at(img: &Image, p: u64) -> Result<u32> {
    let i = img.offset(p, 4)?;
    Ok(u32::from_le_bytes(img.mem[i..i + 4].try_into().unwrap()))
}
fn put32(img: &mut Image, p: u64, n: u32) -> Result<()> {
    let i = img.writable(p, 4)?;
    img.mem[i..i + 4].copy_from_slice(&n.to_le_bytes());
    Ok(())
}
fn element(vt: u16) -> Option<usize> {
    let word = crate::wow::word() as usize;
    Some(match vt {
        16 | 17 => 1,
        2 | 11 | 18 => 2,
        3 | 4 | 10 | 19 | 22 | 23 => 4,
        5..=7 | 20 | 21 => 8,
        8 => word,
        14 => 16,
        12 => 8 + 2 * word,
        _ => return None,
    })
}
/// Where the bounds of an array begin, behind the pointer to its data. The
/// program looks into both, so they have its layout.
fn bounds_at() -> u64 {
    8 + 2 * u64::from(crate::wow::word())
}

impl System {
    fn bstr(&mut self, img: &mut Image, src: u64, units: u32) -> Result<u64> {
        let len = units as usize * 2;
        if len > 64 << 20 || self.automation.strings.len() >= 65536 {
            return Ok(0);
        }
        let source = if src != 0 && len != 0 {
            let Ok(i) = img.offset(src, len) else {
                return Ok(0);
            };
            Some(i)
        } else {
            None
        };
        let Ok(ptr) = self.alloc(img, (len + 10) as u64) else {
            return Ok(0);
        };
        let data = ptr + 8;
        put32(img, data - 4, len as u32)?;
        if let Some(start) = source {
            let dst = img.writable(data, len)?;
            img.mem.copy_within(start..start + len, dst);
        }
        self.automation.strings.insert(data);
        Ok(data)
    }
    fn free_bstr(&mut self, p: u64) {
        if self.automation.strings.remove(&p) {
            self.free(p - 8);
        }
    }
    fn new_array(&mut self, img: &mut Image, vt: u16, dims: u32, bounds: u64) -> Result<u64> {
        let Some(width) = element(vt) else {
            return Ok(0);
        };
        if !(1..=64).contains(&dims) || self.automation.arrays.len() >= 4096 {
            return Ok(0);
        }
        let len = dims as usize * 8;
        let Ok(i) = img.offset(bounds, len) else {
            return Ok(0);
        };
        let mut count = 1usize;
        for b in img.mem[i..i + len].as_chunks::<8>().0 {
            count = count.saturating_mul(u32::from_le_bytes(b[..4].try_into().unwrap()) as usize);
            if count > (64 << 20) / width {
                return Ok(0);
            }
        }
        let head = bounds_at();
        let Ok(base) = self.alloc(img, 16 + head + (len + width * count) as u64) else {
            return Ok(0);
        };
        let p = base + 16;
        let data = p + head + len as u64;
        let flags = 0x80
            | match vt {
                8 => 0x100,
                12 => 0x800,
                _ => 0,
            };
        put32(img, p - 4, vt as u32)?;
        put32(img, p, dims | (flags << 16))?;
        put32(img, p + 4, width as u32)?;
        img.put_word(p + head - u64::from(crate::wow::word()), data)?;
        let j = img.writable(p + head, len)?;
        for k in (0..len).step_by(8) {
            img.mem.copy_within(i + k..i + k + 8, j + len - k - 8)
        }
        self.automation.arrays.insert(
            p,
            Array {
                data,
                count,
                vt,
                dims: dims as u16,
                locks: 0,
            },
        );
        Ok(p)
    }
    fn array_call(&mut self, op: &str, img: &mut Image, p: u64, b: u64, c: u64) -> Result<u64> {
        if p == 0 && op == "SafeArrayDestroy" {
            return Ok(0);
        }
        let Some(array) = self.automation.arrays.get_mut(&p) else {
            return Ok(if op == "SafeArrayGetDim" { 0 } else { INVALID });
        };
        match op {
            "SafeArrayGetDim" => return Ok(array.dims as u64),
            "SafeArrayGetVartype" => {
                let Ok(i) = img.writable(b, 2) else {
                    return Ok(INVALID);
                };
                img.mem[i..i + 2].copy_from_slice(&array.vt.to_le_bytes());
            }
            "SafeArrayGetLBound" | "SafeArrayGetUBound" => {
                let n = b as u32;
                if n == 0 || n > array.dims as u32 {
                    return Ok(0x8002000b);
                }
                let bound = p + bounds_at() + 8 * (array.dims as u32 - n) as u64;
                let mut v = u32_at(img, bound + 4)?;
                if op == "SafeArrayGetUBound" {
                    v = v.wrapping_add(u32_at(img, bound)?).wrapping_sub(1)
                }
                if put32(img, c, v).is_err() {
                    return Ok(INVALID);
                }
            }
            "SafeArrayAccessData" => {
                if array.locks == 65535 {
                    return Ok(0x8000ffff);
                }
                if img.put64(b, array.data).is_err() {
                    return Ok(INVALID);
                }
                array.locks += 1;
                put32(img, p + 8, array.locks)?;
            }
            "SafeArrayUnaccessData" => {
                if array.locks == 0 {
                    return Ok(0x8000ffff);
                }
                array.locks -= 1;
                put32(img, p + 8, array.locks)?;
            }
            "SafeArrayDestroy" => {
                if array.locks != 0 {
                    return Ok(LOCKED);
                }
                let array = *array;
                // Avoid recursive destruction of guest-controlled graphs.
                let width = element(array.vt).unwrap_or(0) as u64;
                if array.vt == 12 {
                    for k in 0..array.count {
                        if !matches!(u32_at(img,array.data+width*k as u64)? as u16,0..=8|10|11|14|16..=23)
                        {
                            return Ok(BAD_TYPE);
                        }
                    }
                }
                if matches!(array.vt, 8 | 12) {
                    for k in 0..array.count as u64 {
                        let at = array.data + k * width;
                        if array.vt == 8 || u32_at(img, at)? as u16 == 8 {
                            self.free_bstr(img.read_word(at + if array.vt == 8 { 0 } else { 8 })?);
                        }
                    }
                }
                self.automation.arrays.remove(&p);
                self.free(p - 16);
            }
            _ => return Ok(INVALID),
        }
        Ok(0)
    }

    pub(super) fn variant_clear(&mut self, img: &mut Image, p: u64, prop: bool) -> Result<u64> {
        let Ok(i) = img.writable(p, 24) else {
            return Ok(INVALID);
        };
        let vt = u32_at(img, p)? as u16;
        let ptr = img.read64(p + 8)?;
        match vt {
            8 => self.free_bstr(ptr),
            0..=7 | 10 | 11 | 14 | 16..=23 => (),
            t if t & 0x4000 != 0 => (),
            t if t & 0x2000 != 0 => {
                let hr = self.array_call("SafeArrayDestroy", img, ptr, 0, 0)?;
                if hr != 0 {
                    return Ok(hr);
                }
            }
            _ if prop => return self.clear_variant(img, p),
            _ => return Ok(BAD_TYPE),
        }
        img.mem[i..i + 24].fill(0);
        Ok(0)
    }

    fn copy_property(&mut self, img: &mut Image, dst: u64, src: u64) -> Result<u64> {
        let (Ok(i), Ok(j)) = (img.offset(src, 24), img.writable(dst, 24)) else {
            return Ok(INVALID);
        };
        if i == j {
            return Ok(0);
        }
        let vt = u32_at(img, src)? as u16;
        let off = if matches!(vt, 65 | 0x1011) { 16 } else { 8 };
        let ptr = img.read64(src + off)?;
        let data = match vt {
            0..=7 | 10 | 11 | 14 | 16..=23 | 64 => ptr,
            8 if ptr != 0 => self.bstr(img, ptr, u32_at(img, ptr.saturating_sub(4))? / 2)?,
            8 | 30 | 31 | 65 | 72 | 0x1011 if ptr == 0 => 0,
            30 | 31 | 65 | 72 | 0x1011 => {
                let len = match vt {
                    30 => byte_string(img, ptr, 1 << 20, None)?.len() + 1,
                    31 => (string(img, ptr, true)?.encode_utf16().count() + 1) * 2,
                    72 => 16,
                    _ => u32_at(img, src + 8)? as usize,
                };
                if len > 64 << 20 {
                    return Ok(OUT_OF_MEMORY);
                }
                let start = img.offset(ptr, len)?;
                let out = self.task_alloc_bytes(img, len as u64)?;
                let to = img.writable(out, len)?;
                img.mem.copy_within(start..start + len, to);
                out
            }
            _ => return Ok(BAD_TYPE),
        };
        if vt == 8 && ptr != 0 && data == 0 {
            return Ok(OUT_OF_MEMORY);
        }
        img.mem.copy_within(i..i + 24, j);
        img.put64(dst + off, data)?;
        Ok(0)
    }

    fn convert_variant(
        &mut self,
        img: &mut Image,
        dst: u64,
        src: u64,
        flags: u16,
        vt: u16,
    ) -> Result<u64> {
        if img.offset(src, 24).is_err() || img.writable(dst, 24).is_err() {
            return Ok(INVALID);
        }
        let ty = u32_at(img, src)? as u16;
        let bits = img.read64(src + 8)?;
        if ty == vt && ty != 8 && matches!(ty,0..=7|10|11|14|16..=23) {
            if dst == src {
                return Ok(0);
            }
            let hr = self.variant_clear(img, dst, false)?;
            if hr != 0 {
                return Ok(hr);
            }
            return self.copy_property(img, dst, src);
        }
        let text = match ty {
            0 => String::new(),
            2 => (bits as i16).to_string(),
            3 | 22 => (bits as i32).to_string(),
            4 => f32::from_bits(bits as u32).to_string(),
            5 => f64::from_bits(bits).to_string(),
            8 if bits == 0 => String::new(),
            8 => {
                let len = u32_at(img, bits.saturating_sub(4))? as usize;
                if len > 64 << 20 {
                    return Ok(OUT_OF_MEMORY);
                }
                let p = img.offset(bits, len)?;
                String::from_utf16_lossy(
                    &img.mem[p..p + len]
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .copied()
                        .map(u16::from_le_bytes)
                        .collect::<Vec<_>>(),
                )
            }
            11 if vt == 8 && flags & 2 != 0 => {
                if bits as u16 == 0 { "False" } else { "True" }.to_owned()
            }
            11 => if bits as u16 == 0 { "0" } else { "-1" }.to_owned(),
            16 => (bits as i8).to_string(),
            17 => (bits as u8).to_string(),
            18 => (bits as u16).to_string(),
            19 | 23 => (bits as u32).to_string(),
            20 => (bits as i64).to_string(),
            21 => bits.to_string(),
            _ => return Ok(MISMATCH),
        };
        let data = if vt == 8 {
            let n = text.encode_utf16().count();
            let p = self.bstr(img, 0, n as u32)?;
            if p == 0 {
                return Ok(OUT_OF_MEMORY);
            }
            let at = img.writable(p, n * 2 + 2)?;
            for (out, v) in img.mem[at..at + n * 2]
                .as_chunks_mut::<2>()
                .0
                .iter_mut()
                .zip(text.encode_utf16())
            {
                *out = v.to_le_bytes()
            }
            p
        } else if vt == 0 || vt == 1 {
            0
        } else {
            let s = text.trim();
            let value = if ty == 0 || vt == 11 && s.eq_ignore_ascii_case("false") {
                0.
            } else if vt == 11 && s.eq_ignore_ascii_case("true") {
                -1.
            } else if let Ok(n) = s.parse::<f64>() {
                n
            } else {
                return Ok(MISMATCH);
            };
            let n = s
                .parse::<i128>()
                .unwrap_or_else(|_| value.round_ties_even() as i128);
            match vt {
                4 => (value as f32).to_bits() as u64,
                5 => value.to_bits(),
                11 => {
                    if value == 0. {
                        0
                    } else {
                        65535
                    }
                }
                2 | 3 | 16..=23 => {
                    let width = element(vt).unwrap() * 8;
                    let signed = matches!(vt, 2 | 3 | 16 | 20 | 22);
                    let limit = 1i128 << (width - usize::from(signed));
                    if n >= limit || n < if signed { -limit } else { 0 } {
                        return Ok(OVERFLOW);
                    }
                    (n & ((1i128 << width) - 1)) as u64
                }
                _ => return Ok(BAD_TYPE),
            }
        };
        let hr = self.variant_clear(img, dst, false)?;
        if hr != 0 {
            if vt == 8 {
                self.free_bstr(data)
            }
            return Ok(hr);
        }
        put32(img, dst, vt as u32)?;
        img.put64(dst + 8, data)?;
        Ok(0)
    }
    pub(super) fn automation_call(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let op = match op {
            "#2" => "SysAllocString",
            "#4" => "SysAllocStringLen",
            "#6" => "SysFreeString",
            "#7" => "SysStringLen",
            "#8" => "VariantInit",
            "#9" => "VariantClear",
            "#12" => "VariantChangeType",
            "#15" => "SafeArrayCreate",
            "#16" => "SafeArrayDestroy",
            "#17" => "SafeArrayGetDim",
            "#19" => "SafeArrayGetUBound",
            "#20" => "SafeArrayGetLBound",
            "#23" => "SafeArrayAccessData",
            "#24" => "SafeArrayUnaccessData",
            "#77" => "SafeArrayGetVartype",
            _ => op,
        };
        match op {
            "SysAllocString" if a == 0 => Ok(0),
            "SysAllocString" => {
                let mut n = 0;
                while n < 1 << 24 {
                    let Ok(i) = img.offset(a.wrapping_add(n * 2), 2) else {
                        return Ok(0);
                    };
                    if img.mem[i..i + 2] == [0, 0] {
                        return self.bstr(img, a, n as u32);
                    }
                    n += 1;
                }
                Ok(0)
            }
            "SysAllocStringLen" => self.bstr(img, a, b as u32),
            "SysFreeString" => {
                self.free_bstr(a);
                Ok(0)
            }
            "SysStringLen" => Ok((u32_at(img, a.wrapping_sub(4)).unwrap_or(0) / 2) as u64),
            "SafeArrayCreate" => self.new_array(img, a as u16, b as u32, c),
            "VariantInit" => {
                let i = img.writable(a, 24)?;
                img.mem[i..i + 24].fill(0);
                Ok(0)
            }
            "VariantClear" => self.variant_clear(img, a, false),
            "VariantChangeType" => self.convert_variant(img, a, b, c as u16, d as u16),
            "PropVariantCopy" => self.copy_property(img, a, b),
            "PropVariantClear" => self.variant_clear(img, a, true),
            _ => self.array_call(op, img, a, b, c),
        }
    }
}
