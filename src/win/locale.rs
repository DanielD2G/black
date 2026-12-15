use super::*;

impl System {
    pub(super) fn locale_field(&mut self, img: &mut Image, op: &str) -> Result<u64> {
        match op {
            "___lc_codepage_func" | "___lc_collate_cp_func" => return Ok(0),
            "___mb_cur_max_func" => return Ok(1),
            _ => (),
        }
        if self.locale_data == 0 {
            let base = self.alloc(img, 1024)?;
            let dot = base + 160;
            let blank = dot + 2;
            img.put64(dot, b'.' as u64)?;
            for i in 0..10 {
                img.put64(base + i * 8, if i == 0 { dot } else { blank })?;
            }
            for i in 0..8 {
                img.put64(base + 88 + i * 8, if i == 0 { dot } else { blank })?;
            }
            let p = img.writable(base + 80, 8)?;
            img.mem[p..p + 8].fill(if self.unsigned_locale { 255 } else { 127 });
            let table = img.writable(base + 512, 512)?;
            for c in 0..=127u8 {
                let flags = ctype::locale_flags(c);
                let p = table + 2 * c as usize;
                img.mem[p..p + 2].copy_from_slice(&flags.to_le_bytes());
            }
            self.locale_data = base;
        }
        Ok(self.locale_data
            + match op {
                "__pctype_func" => 512,
                "___lc_locale_name_func" => 192,
                _ => 0,
            })
    }
}
