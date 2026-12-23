use super::*;

const INVALID: u64 = 0xc000000d;
const NOT_SUPPORTED: u64 = 0xc00000bb;
use super::topology::LUID;

#[derive(Default)]
pub(super) struct Adapters {
    next: u32,
    open: BTreeSet<u32>,
}

impl Adapters {
    fn acquire(&mut self) -> Option<u32> {
        if self.open.len() >= 1024 {
            return None;
        }
        self.next = self.next.checked_add(1)?;
        self.open.insert(self.next);
        Some(self.next)
    }
    pub(super) fn call(&mut self, op: &str, img: &mut Image, p: u64) -> Result<u64> {
        let Ok(first) = read32(img, p) else {
            return Ok(INVALID);
        };
        match op {
            "D3DKMTEnumAdapters2" => {
                let out = img.read64(p + 8)?;
                if img.writable(p, 4).is_err() {
                    return Ok(INVALID);
                }
                write32(img, p, 1)?;
                if out == 0 {
                    return Ok(0);
                }
                if first == 0 {
                    return Ok(0x80000005);
                }
                if img.writable(out, 20).is_err() {
                    return Ok(INVALID);
                }
                let Some(handle) = self.acquire() else {
                    return Ok(0xc0000017);
                };
                write32(img, out, handle)?;
                img.put64(out + 4, LUID)?;
                img.put64(out + 12, 1)?;
            }
            "D3DKMTOpenAdapterFromDeviceName" => {
                let Ok(name) = string(img, img.read64(p)?, true) else {
                    return Ok(INVALID);
                };
                if ![topology::ADAPTER, display::DEVICE]
                    .iter()
                    .any(|s| name.eq_ignore_ascii_case(s))
                    || img.writable(p, 20).is_err()
                {
                    return Ok(INVALID);
                }
                let Some(handle) = self.acquire() else {
                    return Ok(0xc0000017);
                };
                write32(img, p + 8, handle)?;
                img.put64(p + 12, LUID)?;
            }
            "D3DKMTCloseAdapter" => {
                if !self.open.remove(&first) {
                    return Ok(INVALID);
                }
            }
            "D3DKMTQueryAdapterInfo" => {
                if !self.open.contains(&first) {
                    return Ok(INVALID);
                }
                let ty = read32(img, p + 4)?;
                let out = img.read64(p + 8)?;
                let size = read32(img, p + 16)?;
                let value = match ty {
                    15 => 3, // render + display
                    30 => 1, // one physical adapter
                    _ => return Ok(NOT_SUPPORTED),
                };
                if size < 4 || write32(img, out, value).is_err() {
                    return Ok(INVALID);
                }
            }
            _ => return Ok(NOT_SUPPORTED),
        }
        Ok(0)
    }
}
