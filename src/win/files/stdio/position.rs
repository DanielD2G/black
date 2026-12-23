use super::*;

impl<F: std::ops::Deref<Target = OpenFile>> Stream<F> {
    fn pushed_width(&self) -> u16 {
        self.pushback.last().map_or(0, |&(_, total)| total)
    }

    pub(in crate::win::files) fn position(&self) -> usize {
        self.file
            .pos
            .get()
            .saturating_sub(self.pushed_width() as usize)
    }

    pub(super) fn reset_buffer(&mut self) {
        self.pushback.clear();
        self.writing = false;
    }

    pub(in crate::win::files) fn reposition(&mut self, pos: usize) {
        self.reset_buffer();
        self.eof = false;
        self.text_end = None;
        self.file.pos.set(pos);
    }

    fn push(&mut self, byte: u8, source: &[u8], files: &Temporary, locks: &locks::Locks) -> u64 {
        if self.writing
            || self.access & self.file.access & READ == 0
            || self.pushback.len() >= CACHE
        {
            return EOF;
        }
        // A translated CRLF takes two physical bytes even when the replacement differs.
        let mut width = 1;
        if !self.binary {
            let pos = self.position();
            let mut pair = [0; 2];
            if pos >= 2
                && pos <= self.file.data.size(source, files)
                && !locks.blocked(
                    self.file.data.key(&self.file.path),
                    self.handle,
                    pos - 2,
                    2,
                    false,
                )
                && self
                    .file
                    .data
                    .read(pos - 2, &mut pair, source, files)
                    .is_ok()
                && pair == *b"\r\n"
            {
                width = 2;
            }
        }
        self.pushback.push((byte, self.pushed_width() + width));
        self.eof = false;
        self.failed = false;
        byte as u64
    }
}

impl System {
    pub(super) fn stream_position(
        &mut self,
        op: &str,
        cpu: &Cpu,
        image: &mut Image,
        source: &[u8],
    ) -> Result<u64> {
        let [a, b, c] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
        let low = matches!(op, "_lseek" | "_lseeki64");
        let bad = if matches!(op, "_lseeki64" | "_ftelli64") {
            u64::MAX
        } else if op == "clearerr_s" {
            22
        } else {
            EOF
        };
        let id = if low {
            let Some(id) = self.descriptor(image, a as u32)? else {
                return fail(image, 9, bad);
            };
            id
        } else if matches!(op, "ungetc" | "ungetwc") {
            b
        } else {
            a
        };
        if id == 0 {
            return fail(image, 22, bad);
        }
        let local = &mut *self.files;
        let Some(s) = local.streams.get_mut(&id) else {
            return fail(image, 9, if op == "clearerr_s" { 9 } else { bad });
        };
        match op {
            "feof" => Ok(s.eof as u64),
            "ferror" => Ok(s.failed as u64),
            "clearerr" | "clearerr_s" | "rewind" => {
                if op == "rewind" {
                    s.reposition(0);
                }
                s.eof = false;
                s.failed = false;
                Ok(0)
            }
            "fflush" => {
                s.reset_buffer();
                Ok(0)
            }
            "_fileno" => Ok(s.fd as u64),
            "ungetwc" => {
                let ch = a as u16;
                let bytes = ch.to_le_bytes();
                if ch == 0xffff
                    || (!s.binary && ch > 255)
                    || s.pushback.len() + 1 + s.binary as usize > CACHE
                {
                    return Ok(0xffff);
                }
                for &byte in bytes[..1 + s.binary as usize].iter().rev() {
                    if s.push(byte, source, &local.files, &local.locks) == EOF {
                        return Ok(0xffff);
                    }
                }
                Ok(ch as u64)
            }
            "ungetc" if a as i32 == -1 => Ok(EOF),
            "ungetc" => Ok(s.push(a as u8, source, &local.files, &local.locks)),
            "ftell" | "_ftelli64" | "fgetpos" => {
                let pos = s.position() as u64;
                if op == "fgetpos" {
                    if b == 0 || image.put64(b, pos).is_err() {
                        return fail(image, 22, EOF);
                    }
                    return Ok(0);
                }
                if op == "ftell" && pos > i32::MAX as u64 {
                    return fail(image, 22, EOF);
                }
                Ok(pos)
            }
            "_lseeki64" | "_lseek" | "fseek" | "_fseeki64" | "fsetpos" => {
                let (origin, delta) = match op {
                    "fsetpos" => {
                        let Ok(pos) = image.read64(b) else {
                            return fail(image, 22, EOF);
                        };
                        (0, pos as i64)
                    }
                    "_lseek" | "fseek" => (c as u32, b as i32 as i64),
                    _ => (c as u32, b as i64),
                };
                let base = match origin {
                    0 => 0,
                    1 if low => s.file.pos.get(),
                    1 => s.position(),
                    2 => s.file.data.size(source, &local.files),
                    _ => return fail(image, 22, bad),
                };
                let Some(pos) =
                    seek(base, delta).filter(|&pos| op != "_lseek" || pos <= i32::MAX as usize)
                else {
                    return fail(image, 22, bad);
                };
                s.reposition(pos);
                Ok(if low { pos as u64 } else { 0 })
            }
            _ => unreachable!(),
        }
    }

    pub(super) fn descriptor_status(
        &mut self,
        op: &str,
        fd: u32,
        value: u64,
        image: &mut Image,
        source: &[u8],
    ) -> Result<u64> {
        let secure = op == "_chsize_s";
        let wide = matches!(op, "_filelengthi64" | "_telli64");
        let error = |image: &mut Image, code: u32| {
            fail(
                image,
                code,
                if secure {
                    code as u64
                } else if wide {
                    u64::MAX
                } else {
                    EOF
                },
            )
        };
        if secure && (value as i64) < 0 {
            return error(image, 22);
        }
        let Some(id) = self.descriptor(image, fd)? else {
            return error(image, 9);
        };
        let local = &mut *self.files;
        let s = local.streams.get_mut(&id).unwrap();
        match op {
            "_setmode" => {
                let old = if s.binary { 0x8000 } else { 0x4000 };
                s.binary = match value as u32 {
                    0x8000 => true,
                    0x4000 => false,
                    _ => return error(image, 22),
                };
                s.text_end = None;
                Ok(old)
            }
            "_eof" => {
                let pos = s.file.pos.get();
                Ok(u64::from(
                    s.text_end == Some(pos) || pos == s.file.data.size(source, &local.files),
                ))
            }
            "_filelength" | "_filelengthi64" | "_tell" | "_telli64" => {
                let n = if op.starts_with("_file") {
                    s.file.data.size(source, &local.files)
                } else {
                    s.file.pos.get()
                };
                if !wide && n > i32::MAX as usize {
                    return error(image, 22);
                }
                Ok(n as u64)
            }
            "_chsize" | "_chsize_s" | "_commit" => {
                let truncate = op != "_commit";
                let size = if secure {
                    value as i64
                } else {
                    value as i32 as i64
                };
                if op == "_chsize" && size < 0 {
                    return error(image, 22);
                }
                let handle = s.handle;
                let file = s.file.clone();
                let saved = file.pos.get();
                if truncate {
                    file.pos.set(size as usize);
                }
                let result = local.finish_file(image, handle, truncate);
                file.pos.set(saved);
                if result? != 0 {
                    return Ok(0);
                }
                let code = match get32(image, image.teb + 0x68)? {
                    6 => 9,
                    112 => 28,
                    _ => 13,
                };
                error(image, code)
            }
            _ => unreachable!(),
        }
    }
}
