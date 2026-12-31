use super::*;
use crate::win::content::search::Search;

pub(super) struct Cursor {
    path: String,
    entries: std::iter::Peekable<Search>,
}

impl System {
    /// Synchronous FileFullDirectoryInformation. A scan belongs to the open
    /// directory, and the first call captures its filter even across restarts.
    pub(in crate::win) fn query_directory(
        &mut self,
        cpu: &Cpu,
        img: &mut Image,
        source: &[u8],
    ) -> Result<u64> {
        let sp = cpu.gpr[4];
        if crate::wow::enabled() || cpu.gpr[2] != 0 || cpu.gpr[8] != 0 || img.read32(sp + 64)? != 2
        {
            return Ok(0xc00000bb);
        }
        let id = cpu.gpr[1];
        let Some(handle) = self.files.handles.get(&id) else {
            return Ok(0xc0000008);
        };
        if !handle.data.directory() {
            return Ok(0xc0000103);
        }
        if handle.overlapped {
            return Ok(0xc00000bb);
        }
        let iosb = img.read64(sp + 40)?;
        let info = img.read64(sp + 48)?;
        let len = img.read32(sp + 56)? as usize;
        let single = img.read32(sp + 72)? as u8 != 0;
        let filter = img.read64(sp + 80)?;
        let restart = img.read32(sp + 88)? as u8 != 0;
        const HEADER: usize = 68;
        if len < 72 {
            return Ok(0xc0000004);
        }
        let Ok(p) = img.writable(info, len) else {
            return Ok(0xc0000005);
        };
        if img.writable(iosb, 16).is_err() {
            return Ok(0xc0000005);
        }
        let first = handle.enumeration.is_none();
        if first || restart {
            let path = if let Some(cursor) = &handle.enumeration {
                cursor.path.clone()
            } else {
                let pattern = if filter == 0 {
                    "*".to_owned()
                } else {
                    let lengths = img.read32(filter)?;
                    let n = (lengths & 0xffff) as usize;
                    if n == 0 || n % 2 != 0 || n > (lengths >> 16) as usize || n > 510 {
                        return Ok(0xc000000d);
                    }
                    let start = img.offset(img.read64(filter + 8)?, n)?;
                    let words = img.mem[start..start + n]
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|v| u16::from_le_bytes(*v))
                        .collect::<Vec<_>>();
                    let Ok(s) = String::from_utf16(&words) else {
                        return Ok(0xc000000d);
                    };
                    if s.contains(['\\', '/', '\0', ':']) {
                        return Ok(0xc000000d);
                    }
                    s
                };
                format!("{}\\{pattern}", handle.path.trim_end_matches('\\'))
            };
            let Ok(entries) = Search::open(self, &path, false, false, source) else {
                return Ok(0xc000003a);
            };
            self.files.handles.get_mut(&id).unwrap().enumeration = Some(Box::new(Cursor {
                path,
                entries: entries.peekable(),
            }));
        }
        let cursor = self
            .files
            .handles
            .get_mut(&id)
            .unwrap()
            .enumeration
            .as_mut()
            .unwrap();
        let out = &mut img.mem[p..p + len];
        let mut used = 0usize;
        let mut previous = 0;
        let mut status = 0u64;
        while let Some((name, attrs, size, times)) = cursor.entries.peek() {
            let at = used.next_multiple_of(8);
            let bytes = name.encode_utf16().count() * 2;
            let end = at + HEADER + bytes;
            if end > len && (used != 0 || !first) {
                break;
            }
            if used != 0 {
                out[previous..previous + 4]
                    .copy_from_slice(&((at - previous) as u32).to_le_bytes());
            }
            previous = at;
            out[used..end.min(len)].fill(0);
            used = end.min(len);
            let record = &mut out[at..used];
            write_times(&mut record[8..32], *times);
            record[32..40].copy_from_slice(&times[2].to_le_bytes());
            record[40..48].copy_from_slice(&size.to_le_bytes());
            record[48..56].copy_from_slice(&size.to_le_bytes());
            record[56..60].copy_from_slice(&attrs.to_le_bytes());
            record[60..64].copy_from_slice(&(bytes as u32).to_le_bytes());
            for (unit, ch) in record[HEADER..]
                .chunks_exact_mut(2)
                .zip(name.encode_utf16())
            {
                unit.copy_from_slice(&ch.to_le_bytes());
            }
            if end > len {
                status = 0x80000005;
                break;
            }
            cursor.entries.next();
            if single {
                break;
            }
        }
        if used == 0 && cursor.entries.peek().is_none() {
            status = if first && filter != 0 {
                0xc000000f
            } else {
                0x80000006
            };
        }
        img.put64(iosb, status)?;
        img.put64(iosb + 8, used as u64)?;
        Ok(status)
    }
}
