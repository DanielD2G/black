use super::*;

const INVALID: u64 = 0x80070057;

fn word(img: &Image, p: u64) -> Result<u32> {
    let i = img.offset(p, 4)?;
    Ok(u32::from_le_bytes(img.mem[i..i + 4].try_into().unwrap()))
}

// DROPFILES.pFiles is a byte offset, including for UTF-16 lists.
fn query_drop(
    img: &mut Image,
    base: u64,
    len: usize,
    index: u32,
    out: u64,
    cap: u32,
) -> Result<u64> {
    if len < 20 || img.offset(base, len).is_err() {
        return Ok(0);
    }
    let mut off = word(img, base)? as usize;
    let wide = word(img, base + 16)? != 0;
    if off < 20 {
        return Ok(0);
    }
    for k in 0..65536 {
        if off >= len {
            return Ok(0);
        }
        let Ok(s) = string(img, base + off as u64, wide) else {
            return Ok(0);
        };
        off += (paths::units(&s, wide) + 1) * (1 + wide as usize);
        if off > len {
            return Ok(0);
        }
        if s.is_empty() {
            return Ok(if index == u32::MAX { k as u64 } else { 0 });
        }
        if k == index {
            let n = paths::units(&s, true);
            if out != 0 && cap != 0 {
                paths::write(img, out, &s, true, n.min(cap as usize - 1))?
            }
            return Ok(n as u64);
        }
    }
    Ok(0)
}

impl System {
    fn file_operation(&mut self, img: &mut Image, addr: u64, source: &[u8]) -> Result<u64> {
        let Ok(i) = img.writable(addr, 56) else {
            return Ok(87);
        };
        img.mem[i + 36..i + 40].fill(0);
        let op = word(img, addr + 8)?;
        let mut from = img.read64(addr + 16)?;
        let to = img.read64(addr + 24)?;
        if from == 0 || !matches!(op, 1..=4) || op != 3 && to == 0 {
            return Ok(87);
        }
        // Validate the entire list before changing the virtual file system.
        let mut files = Vec::new();
        loop {
            let Ok(name) = string(img, from, true) else {
                return Ok(87);
            };
            if name.is_empty() {
                break;
            }
            if files.len() >= 1024 || name.contains(['*', '?']) {
                return Ok(50);
            }
            let Ok(path) = self.files.path(&name) else {
                return Ok(87);
            };
            files.push((from, path));
            from += 2 * (paths::units(&name, true) + 1) as u64;
        }
        if files.is_empty() {
            return Ok(0);
        }
        if op != 3 && files.len() > 1 {
            return Ok(50);
        }
        for (ptr, path) in files {
            let mut args = Cpu::default();
            args.gpr[1] = ptr;
            args.gpr[2] = to;
            let api = match op {
                1 | 4 => "MoveFileW",
                2 => "CopyFileW",
                _ if self.has_directory(&path) => "RemoveDirectoryW",
                _ => "DeleteFileW",
            };
            if self.disk(api, &args, img, false, source)? == 0 {
                img.mem[i + 36] = 1;
                return Ok(word(img, img.teb + 0x68)? as u64);
            }
        }
        Ok(0)
    }

    pub(super) fn shell_call(
        &mut self,
        op: &str,
        cpu: &Cpu,
        img: &mut Image,
        source: &[u8],
    ) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        match op {
            "DllGetVersion" => {
                let Ok(n @ (20 | 32)) = word(img, a) else {
                    return Ok(INVALID);
                };
                let Ok(i) = img.writable(a, n as usize) else {
                    return Ok(INVALID);
                };
                for (j, val) in [6u32, 0, 19045, 2].into_iter().enumerate() {
                    img.mem[i + 4 + j * 4..i + 8 + j * 4].copy_from_slice(&val.to_le_bytes());
                }
                if n == 32 {
                    img.mem[i + 20..i + 24].fill(0);
                    img.put64(a + 24, (6 << 48) | (19045 << 16))?
                }
                Ok(0)
            }
            "DragFinish" => self.global_memory("GlobalFree", cpu, img),
            "DragQueryFileW" => {
                let ptr = self.global_memory("GlobalLock", cpu, img)?;
                if ptr == 0 {
                    return Ok(0);
                }
                let len = self.global_memory("GlobalSize", cpu, img)?;
                let result = query_drop(img, ptr, len as usize, b as u32, c, d as u32);
                self.global_memory("GlobalUnlock", cpu, img)?;
                result
            }
            "SHFileOperationW" => self.file_operation(img, a, source),
            "ILCreateFromPathA" | "ILCreateFromPathW" | "#189" => {
                let Ok(name) = string(img, a, op.ends_with('W')) else {
                    return Ok(0);
                };
                let Ok(path) = self.files.path(&name) else {
                    return Ok(0);
                };
                let n = paths::units(&path, true);
                if n > 32763 || !self.has_path(&path) {
                    return Ok(0);
                }
                // One process-private SHITEMID, terminated by a zero cb.
                let cb = (4 + 2 * n) as u16;
                let pidl = self.task_alloc_bytes(img, cb as u64 + 2)?;
                let i = img.writable(pidl, 2)?;
                img.mem[i..i + 2].copy_from_slice(&cb.to_le_bytes());
                paths::write(img, pidl + 2, &path, true, n)?;
                Ok(pidl)
            }
            "ILFree" | "#155" => Ok(self.task_free(a).unwrap_or_default()),
            "SHOpenFolderAndSelectItems" => {
                let Some(&size) = self.allocations.get(&a) else {
                    return Ok(INVALID);
                };
                if size < 6
                    || word(img, a)? as u16 as usize + 2 != size
                    || b as u32 > 1024
                    || d as u32 & !3 != 0
                    || b as u32 != 0 && img.offset(c, b as u32 as usize * 8).is_err()
                {
                    return Ok(INVALID);
                }
                // There is no Explorer process on the guest desktop.
                Ok(0x80070032)
            }
            // The same folders, with another order of parameters.
            "SHGetSpecialFolderPathW" | "SHGetSpecialFolderPathA" => {
                let wide = op.ends_with('W');
                Ok((self.folder(img, b, c as u32, wide)? == 0).into())
            }
            "SHGetFolderPathW" | "SHGetFolderPathA" => {
                let out = img.read64(cpu.gpr[4] + 40)?;
                let wide = op.ends_with('W');
                // The buffer is empty after any failure.
                if c != 0 || d as u32 > 1 {
                    let _ = paths::write(img, out, "", wide, 0);
                    return Ok(INVALID);
                }
                self.folder(img, out, b as u32, wide)
            }
            _ => Ok(INVALID),
        }
    }

    fn folder(&mut self, img: &mut Image, out: u64, id: u32, wide: bool) -> Result<u64> {
        if paths::write(img, out, "", wide, 0).is_err() {
            return Ok(INVALID);
        }
        let path = match id & 0xffff00ff {
            0 | 0x10 => r"C:\Users\Player\Desktop",
            5 => r"C:\Users\Player\Documents",
            0xd => r"C:\Users\Player\Music",
            0xe => r"C:\Users\Player\Videos",
            0x1a => r"C:\Users\Player\AppData\Roaming",
            0x1c => r"C:\Users\Player\AppData\Local",
            0x23 => r"C:\ProgramData",
            0x24 => r"C:\Windows",
            0x25 => r"C:\Windows\System32",
            0x26 => r"C:\Program Files",
            0x27 => r"C:\Users\Player\Pictures",
            0x28 => r"C:\Users\Player",
            0x2a => r"C:\Program Files (x86)",
            _ => return Ok(INVALID),
        };
        std::sync::Arc::make_mut(&mut self.directories).insert(path.to_ascii_lowercase());
        paths::write(img, out, path, wide, path.len())?;
        Ok(0)
    }
}
