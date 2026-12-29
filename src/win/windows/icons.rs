use super::*;

#[derive(Default)]
pub(super) struct Icons {
    next: u32,
    handles: BTreeMap<u64, bool>,
}

impl Icons {
    pub(super) fn insert(&mut self, img: &mut Image, icon: bool) -> Result<u64> {
        if self.handles.len() >= 4096 || self.next >= 0xffffff {
            return bad(img, 8);
        }
        self.next += 1;
        let p = 0x48000000 + self.next as u64;
        self.handles.insert(p, icon);
        Ok(p)
    }

    fn kind(&self, h: u64) -> Option<bool> {
        match h {
            0xdd7f00..=0xdd7f8b => Some(true),
            0xde7f00..=0xde7f8b => Some(false),
            _ => self.handles.get(&h).copied(),
        }
    }

    pub(super) fn call(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        match op {
            "CopyImage" => {
                let flags = stack(img, cpu, 5)? as u32;
                let Some(icon) = self.kind(a) else {
                    return bad(img, 6);
                };
                if b as u32 != if icon { 1 } else { 2 } || (c as i32) < 0 || (d as i32) < 0 {
                    return bad(img, 87);
                }
                if flags & 4 != 0 && c == 0 && d == 0 {
                    return Ok(a);
                }
                let out = self.insert(img, icon)?;
                if out != 0 && flags & 8 != 0 {
                    self.handles.remove(&a);
                }
                Ok(out)
            }
            "CreateIconFromResource" => {
                let n = b as u32 as usize;
                let Ok(i) = img.offset(a, n) else {
                    return bad(img, 998);
                };
                let bytes = &img.mem[i..i + n];
                let off = if c as u32 == 0 { 4 } else { 0 };
                if d as u32 != 0x30000 || n < off + 16 {
                    return bad(img, 87);
                }
                let data = &bytes[off..];
                if !data.starts_with(b"\x89PNG\r\n\x1a\n")
                    && (data.len() < 40
                        || !matches!(
                            u32::from_le_bytes(data[..4].try_into().unwrap()),
                            40 | 108 | 124
                        ))
                {
                    return bad(img, 13);
                }
                self.insert(img, c as u32 != 0)
            }
            "DestroyIcon" | "DestroyCursor" => {
                if self.handles.remove(&a).is_some() || self.kind(a).is_some() {
                    Ok(1)
                } else {
                    bad(img, 6)
                }
            }
            _ => self.insert(img, a != 0),
        }
    }
}
