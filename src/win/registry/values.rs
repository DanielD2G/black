use super::*;

impl Tree {
    pub(super) fn enumerate_value(
        &self,
        img: &mut Image,
        cpu: &Cpu,
        base: &str,
        wide: bool,
    ) -> Result<u64> {
        let [index, name, names] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let sp = cpu.gpr[4];
        let ty = img.read64(sp + 48)?;
        let data = img.read64(sp + 56)?;
        let bytes = img.read64(sp + 64)?;
        if name == 0 || names == 0 || img.read64(sp + 40)? != 0 || (data != 0 && bytes == 0) {
            return Ok(87);
        }
        let Some(node) = self.node(base) else {
            return Ok(6);
        };
        let Some(v) = node.values.values().nth(index as u32 as usize) else {
            return Ok(259);
        };
        let text = matches!(v.ty, 1 | 2 | 7);
        let n = v.name.encode_utf16().count();
        let len = if text && !wide {
            v.data.len() / 2
        } else {
            v.data.len()
        };
        let cap = if data != 0 { length(img, bytes)? } else { 0 };
        let fits = length(img, names)? > n;
        number(img, ty, v.ty as usize)?;
        number(img, bytes, len)?;
        if !fits {
            return Ok(234);
        }
        write_string(img, name, &v.name, n, wide)?;
        number(img, names, n)?;
        if data == 0 || len == 0 {
            return Ok(0);
        }
        if cap < len {
            return Ok(234);
        }
        let stride = if wide { 2 } else { 1 };
        let terminate = text && cap >= len + stride && !v.data.ends_with(&[0, 0]);
        let end = len + if terminate { stride } else { 0 };
        let p = img.writable(data, end)?;
        let dst = &mut img.mem[p..p + end];
        if text && !wide {
            for (out, unit) in dst.iter_mut().zip(v.data.as_chunks::<2>().0) {
                *out = cp1252_encode(u16::from_le_bytes(*unit)).unwrap_or(b'?');
            }
        } else {
            dst[..len].copy_from_slice(&v.data);
        }
        dst[len..].fill(0);
        Ok(0)
    }
}
