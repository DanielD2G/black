use super::*;

impl System {
    pub(in crate::win) fn extended_file(
        &mut self,
        op: &str,
        cpu: &Cpu,
        img: &mut Image,
        trace: bool,
        source: &[u8],
    ) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        if op == "CreateFile2" {
            let options = img.read64(cpu.gpr[4] + 40)?;
            let flags = if options == 0 {
                0
            } else {
                if get32(img, options)? != 32 {
                    return failure(img, 87, u64::MAX);
                }
                get32(img, options + 4)? | get32(img, options + 8)? | get32(img, options + 12)?
            };
            let path = match self.files.checked_path(img, a, true) {
                Ok(path) => path,
                Err(e) => return failure(img, e, u64::MAX),
            };
            return self.open_file(img, path, b as u32, c as u32, d as u32, flags);
        }
        if op == "SetFileInformationByHandle" {
            let local = &mut *self.files;
            let Some(h) = local.handles.get(&a) else {
                return failure(img, 6, 0);
            };
            match b as u32 {
                4 if d as u32 >= 1 => {
                    if h.access & DELETE == 0 || !matches!(h.data, Data::Temp(_)) {
                        return failure(img, 5, 0);
                    }
                    let flag = img.mem[img.offset(c, 1)?];
                    if flag != 0 {
                        local.pending_delete.insert(h.path.clone());
                    } else {
                        local.pending_delete.remove(&h.path);
                    }
                    return Ok(1);
                }
                5 | 6 if d as u32 >= 8 => {
                    let len = img.read64(c)?;
                    if (len as i64) < 0 {
                        return failure(img, 87, 0);
                    }
                    if h.access & WRITE == 0 {
                        return failure(img, 5, 0);
                    }
                    if b as u32 == 5 && len >= h.data.size(source, &local.files) as u64 {
                        return Ok(1);
                    }
                    let file = h.file.clone();
                    let pos = file.pos.replace(len as usize);
                    let result = self.files.finish_file(img, a, true);
                    file.pos.set(pos);
                    return result;
                }
                _ => return failure(img, 87, 0),
            }
        }
        let hresult = op == "CopyFile2";
        let (flags, cancel, progress) = if hresult {
            if c == 0 {
                (0, 0, 0)
            } else {
                if get32(img, c)? != 32 {
                    return Ok(0x80070057);
                }
                (get32(img, c + 4)?, img.read64(c + 8)?, img.read64(c + 16)?)
            }
        } else {
            (
                img.read64(cpu.gpr[4] + 48)? as u32,
                img.read64(cpu.gpr[4] + 40)?,
                c,
            )
        };
        let result = if cancel != 0 && get32(img, cancel)? != 0 {
            failure(img, 1235, 0)?
        } else if progress != 0 {
            failure(img, 50, 0)?
        } else {
            let mut copy = Cpu::default();
            copy.gpr[1] = a;
            copy.gpr[2] = b;
            copy.gpr[8] = (flags & 1).into();
            self.disk(
                if op.ends_with('A') {
                    "CopyFileA"
                } else {
                    "CopyFileW"
                },
                &copy,
                img,
                trace,
                source,
            )?
        };
        if !hresult {
            Ok(result)
        } else if result != 0 {
            Ok(0)
        } else {
            Ok(0x80070000 | u64::from(get32(img, img.teb + 0x68)?))
        }
    }
}

impl Local {
    pub(in crate::win) fn directory_cookie(
        &mut self,
        img: &mut Image,
        arg: u64,
        add: bool,
    ) -> Result<u64> {
        if !add {
            if self.dll_dirs.remove(&arg).is_some() {
                return Ok(1);
            }
            return failure(img, 87, 0);
        }
        if arg == 0 {
            return failure(img, 87, 0);
        }
        let text = string(img, arg, true)?;
        if !text
            .as_bytes()
            .get(1..3)
            .is_some_and(|s| s == b":\\" || s == b":/")
        {
            return failure(img, 87, 0);
        }
        let Ok(path) = paths::full(self.directory(), &text) else {
            return failure(img, 87, 0);
        };
        let Some(cookie) = (0xf40000..0xf40400).find(|c| !self.dll_dirs.contains_key(c)) else {
            return failure(img, 8, 0);
        };
        self.dll_dirs.insert(cookie, path);
        Ok(cookie)
    }
}
