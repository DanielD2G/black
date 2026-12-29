use super::*;

#[derive(Clone, Copy)]
pub(super) struct Section {
    pub(super) addr: u64,
    top_down: bool,
    pub(super) bits: usize,
    pub(super) pitch: usize,
}

impl System {
    pub(in crate::win) fn dib_section(&mut self, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [dc, info, usage, out] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        if img.put64(out, 0).is_err() || img.offset(info, 40).is_err() || usage as u32 != 0 {
            return bad(img, 87);
        }
        if dc != 0 && !self.windows.gdi.has_dc(dc) {
            return bad(img, 6);
        }
        if stack(img, cpu, 5)? != 0 || stack(img, cpu, 6)? as u32 != 0 {
            return bad(img, 50);
        }
        let w = read32(img, info + 4)? as usize;
        let height = read32(img, info + 8)? as i32;
        let h = height.unsigned_abs() as usize;
        let format = read32(img, info + 12)?;
        let bits = (format >> 16) as usize;
        let compression = read32(img, info + 16)?;
        if !matches!(read32(img, info)?, 40 | 108 | 124)
            || format as u16 != 1
            || !bitmap::valid(w, h, self.windows.gdi.bitmaps.available())
        {
            return bad(img, 87);
        }
        if !matches!(bits, 24 | 32)
            || compression != 0
                && !(compression == 3
                    && bits == 32
                    && img.offset(info, 52).is_ok()
                    && read32(img, info + 40)? == 0xff0000
                    && read32(img, info + 44)? == 0xff00
                    && read32(img, info + 48)? == 0xff)
        {
            return bad(img, 50);
        }
        let Some(key) = self.windows.gdi.allocate() else {
            return bad(img, 8);
        };
        let pitch = (w * bits).div_ceil(32) * 4;
        let Ok(addr) = self.alloc(img, (pitch * h) as u64) else {
            return bad(img, 8);
        };
        let g = &mut self.windows.gdi;
        g.bitmaps.insert(
            key,
            Bitmap {
                w,
                h,
                mono: false,
                pixels: vec![0; w * h],
            },
        );
        g.sections.insert(
            key,
            Section {
                addr,
                top_down: height < 0,
                bits,
                pitch,
            },
        );
        g.objects += 1;
        img.put64(out, addr)?;
        Ok(key)
    }

    pub(in crate::win) fn delete_gdi(&mut self, img: &mut Image, cpu: &Cpu) -> Result<u64> {
        let handle = cpu.gpr[1];
        let result = self.window("DeleteObject", cpu, img)?;
        if result != 0
            && let Some(section) = self.windows.gdi.sections.remove(&handle)
        {
            self.free(section.addr);
        }
        Ok(result)
    }
}

impl Gdi {
    // Single-pixel operations must not round-trip the entire DIB.
    pub(super) fn section_pixel(
        &self,
        op: &str,
        cpu: &Cpu,
        img: &mut Image,
    ) -> Result<Option<u64>> {
        let Some(id) = self.dc.get(&cpu.gpr[1]).map(|dc| dc.key()) else {
            return Ok(None);
        };
        let Some(s) = self.sections.get(&id) else {
            return Ok(None);
        };
        let map = self.bitmaps.get(id).ok_or("missing DIB section")?;
        let x = cpu.gpr[2] as u32 as usize;
        let y = cpu.gpr[8] as u32 as usize;
        if x >= map.w || y >= map.h {
            return Ok(Some(if op == "SetPixelV" { 0 } else { INVALID }));
        }
        let row = if s.top_down { y } else { map.h - 1 - y };
        let bytes = s.bits / 8;
        let ptr = s.addr + (row * s.pitch + x * bytes) as u64;
        if op == "GetPixel" {
            let i = img.offset(ptr, 3)?;
            let pixel = u32::from_le_bytes([img.mem[i + 2], img.mem[i + 1], img.mem[i], 0]);
            return Ok(Some(pixel as u64));
        }
        let color = cpu.gpr[9] as u32 & WHITE;
        let [r, g, b, _] = color.to_le_bytes();
        let i = img.writable(ptr, bytes)?;
        img.mem[i..i + bytes].copy_from_slice(&[b, g, r, 0][..bytes]);
        Ok(Some(if op == "SetPixelV" { 1 } else { color as u64 }))
    }

    fn sync_pixels(&mut self, img: &mut Image, id: u64, write: bool) -> Result<()> {
        let Some(s) = self.sections.get(&id) else {
            return Ok(());
        };
        let map = self.bitmaps.get_mut(id).ok_or("missing DIB section")?;
        let n = s.pitch * map.h;
        let i = if write {
            img.writable(s.addr, n)?
        } else {
            img.offset(s.addr, n)?
        };
        let bytes = s.bits / 8;
        for (y, row) in img.mem[i..i + n].chunks_exact_mut(s.pitch).enumerate() {
            let base = if s.top_down { y } else { map.h - 1 - y } * map.w;
            for (dst, pixel) in row
                .chunks_exact_mut(bytes)
                .zip(&mut map.pixels[base..base + map.w])
            {
                if write {
                    let [r, g, b, x] = pixel.to_le_bytes();
                    dst.copy_from_slice(&[b, g, r, x][..bytes]);
                } else {
                    *pixel = u32::from_le_bytes([
                        dst[2],
                        dst[1],
                        dst[0],
                        dst.get(3).copied().unwrap_or(0),
                    ])
                }
            }
        }
        Ok(())
    }

    pub(super) fn prepare(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<Option<u64>> {
        let a = cpu.gpr[1];
        match op {
            "GetDIBits" => {
                self.sync_pixels(img, cpu.gpr[2], false)?;
                return Ok(None);
            }
            "BitBlt" | "StretchBlt" => {
                if let Some(src) = self.dc.get(&stack(img, cpu, 6)?) {
                    self.sync_pixels(img, src.key(), false)?;
                }
            }
            "CopyImage" => {
                self.sync_pixels(img, a, false)?;
                return Ok(None);
            }
            "PatBlt" | "FillRect" | "DrawFrameControl" | "DrawTextA" | "DrawTextW" | "FillRgn"
            | "PaintRgn" | "InvertRgn" => (),
            _ => return Ok(None),
        }
        let Some(key) = self
            .dc
            .get(&a)
            .map(|dc| dc.key())
            .filter(|id| self.sections.contains_key(id))
        else {
            return Ok(None);
        };
        self.sync_pixels(img, key, false)?;
        Ok(Some(key))
    }

    pub(super) fn flush(&mut self, img: &mut Image, id: u64) -> Result<()> {
        self.sync_pixels(img, id, true)
    }
}
