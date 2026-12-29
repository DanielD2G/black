use super::*;

fn errno(img: &mut Image, code: u32, secure: bool) -> Result<u64> {
    put32(img, img.teb + 0x6050, code)?;
    Ok(if secure { code as u64 } else { u32::MAX as u64 })
}

impl System {
    pub(in crate::win) fn stat(
        &mut self,
        op: &str,
        cpu: &Cpu,
        img: &mut Image,
        source: &[u8],
    ) -> Result<u64> {
        let (a, b) = (cpu.gpr[1], cpu.gpr[2]);
        let access = op.contains("access");
        let secure = op.ends_with("_s");
        if !access && b == 0 || access && b as u32 & !6 != 0 {
            return errno(img, 22, secure);
        }
        let owned;
        let name;
        let (data, key) = if op.starts_with("_f") {
            let fd = a as u32;
            let Some(id) = self.descriptor(img, fd)? else {
                return errno(img, 9, false);
            };
            let stream = self
                .files
                .streams
                .get(&id)
                .ok_or("missing descriptor stream")?;
            (&stream.file.data, &stream.file.path)
        } else {
            if a == 0 {
                return errno(img, 22, secure);
            }
            let text = string(img, a, op.starts_with("_w"))?;
            if text.is_empty() {
                return errno(img, 2, secure);
            }
            let Ok(path) = self.files.path(&text) else {
                return errno(img, 2, secure);
            };
            owned = match self.examine(&path) {
                Ok(data) => data,
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                    return errno(img, 13, secure);
                }
                Err(_) => return errno(img, 2, secure),
            };
            name = path;
            (&owned, &name)
        };
        let rw = match data {
            Data::Temp(path) => !self.files.read_only(path),
            Data::Directory => true,
            _ => false,
        };
        if access {
            return if !rw && !data.directory() && b & 2 != 0 {
                errno(img, 13, secure)
            } else {
                Ok(0)
            };
        }
        let len = data.size(source, &self.files.files) as u64;
        let times = match data {
            Data::Temp(_) | Data::Directory => {
                let [created, accessed, written] = self.files.times(key, 0);
                [accessed, written, created]
            }
            _ => [data.modified(); 3],
        };
        let size64 = op.ends_with("64");
        let time64 = op.ends_with("64i32") || op.ends_with("64") && !op.ends_with("32i64");
        let (bytes, size_offset, time_offset) = match (size64, time64) {
            (true, true) => (56, 24, 32),
            (true, false) => (48, 24, 32),
            (false, true) => (48, 20, 24),
            (false, false) => (36, 20, 24),
        };
        let p = img.writable(b, bytes)?;
        let out = &mut img.mem[p..p + bytes];
        out.fill(0);
        let kind = if data.directory() {
            0o040000u16
        } else {
            0o100000u16
        };
        let perms = 0o444
            | if rw { 0o222 } else { 0 }
            | if data.directory() || matches!(data, Data::Exe) {
                0o111
            } else {
                0
            };
        out[..4].copy_from_slice(&2u32.to_le_bytes());
        out[6..8].copy_from_slice(&(kind | perms).to_le_bytes());
        out[8..10].copy_from_slice(&1u16.to_le_bytes());
        out[16..20].copy_from_slice(&2u32.to_le_bytes());
        out[size_offset..time_offset]
            .copy_from_slice(&len.to_le_bytes()[..time_offset - size_offset]);
        let stride = if time64 { 8 } else { 4 };
        for (i, time) in times.into_iter().enumerate() {
            let timestamp = (time / 10_000_000).saturating_sub(11_644_473_600);
            let off = time_offset + stride * i;
            out[off..off + stride].copy_from_slice(&timestamp.to_le_bytes()[..stride]);
        }
        Ok(0)
    }
}
