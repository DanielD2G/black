mod position;
use super::host_io::{Job, LongRead};
use super::*;
use crate::vm::gate::Gate;
use std::sync::Arc;

const EOF: u64 = u32::MAX as u64;
pub(super) const CACHE: usize = 8192;
const FD_LIMIT: usize = 259;

fn fail(image: &mut Image, code: u32, result: u64) -> Result<u64> {
    put32(image, image.teb + 0x6050, code)?;
    Ok(result)
}

// The guest uses UCRT errno numbers, which differ from both Darwin and Android.
fn error_text(code: u32) -> &'static str {
    match code {
        0 => "No error",
        1 => "Operation not permitted",
        2 => "No such file or directory",
        3 => "No such process",
        4 => "Interrupted function call",
        5 => "Input/output error",
        6 => "No such device or address",
        7 => "Arg list too long",
        8 => "Exec format error",
        9 => "Bad file descriptor",
        10 => "No child processes",
        11 => "Resource temporarily unavailable",
        12 => "Not enough space",
        13 => "Permission denied",
        14 => "Bad address",
        16 => "Resource device",
        17 => "File exists",
        18 => "Improper link",
        19 => "No such device",
        20 => "Not a directory",
        21 => "Is a directory",
        22 => "Invalid argument",
        23 => "Too many open files in system",
        24 => "Too many open files",
        25 => "Inappropriate I/O control operation",
        27 => "File too large",
        28 => "No space left on device",
        29 => "Invalid seek",
        30 => "Read-only file system",
        31 => "Too many links",
        32 => "Broken pipe",
        33 => "Domain error",
        34 => "Result too large",
        36 => "Resource deadlock avoided",
        38 => "Filename too long",
        39 => "No locks available",
        40 => "Function not implemented",
        41 => "Directory not empty",
        42 => "Illegal byte sequence",
        100 => "address in use",
        101 => "address not available",
        102 => "address family not supported",
        103 => "connection already in progress",
        104 => "bad message",
        105 => "operation canceled",
        106 => "connection aborted",
        107 => "connection refused",
        108 => "connection reset",
        109 => "destination address required",
        110 => "host unreachable",
        111 => "identifier removed",
        112 => "operation in progress",
        113 => "already connected",
        114 => "too many symbolic link levels",
        115 => "message size",
        116 => "network down",
        117 => "network reset",
        118 => "network unreachable",
        119 => "no buffer space",
        120 => "no message available",
        121 => "no link",
        122 => "no message",
        123 => "no protocol option",
        124 => "no stream resources",
        125 => "not a stream",
        126 => "not connected",
        127 => "state not recoverable",
        128 => "not a socket",
        129 => "not supported",
        130 => "operation not supported",
        132 => "value too large",
        133 => "owner dead",
        134 => "protocol error",
        135 => "protocol not supported",
        136 => "wrong protocol type",
        137 => "stream timeout",
        138 => "timed out",
        139 => "text file busy",
        140 => "operation would block",
        _ => "Unknown error",
    }
}

fn error_string(image: &mut Image, op: &str, a: u64, b: u64, c: u64) -> Result<u64> {
    let wide = op.starts_with("_w");
    if op.ends_with("_s") {
        if a == 0 || b == 0 {
            return fail(image, 22, 22);
        }
        let text = error_text(c as u32);
        paths::write(image, a, text, wide, text.len().min(b as usize - 1))?;
        return Ok(0);
    }
    // Two buffers in the per-thread CRT area, after errno and before static TLS.
    let ptr = image.teb + if wide { 0x6200 } else { 0x6100 };
    let text = error_text(a as u32);
    paths::write(image, ptr, text, wide, text.len())?;
    Ok(ptr)
}

#[derive(Default)]
pub(super) struct Cache {
    start: usize,
    bytes: Vec<u8>,
}

struct Mode {
    access: u8,
    binary: bool,
    create: bool,
    truncate: bool,
    append: bool,
    exclusive: bool,
    temporary: bool,
    inherit: bool,
    deny: u8,
}

impl Mode {
    fn flags(flags: u32, default: u32) -> Option<Self> {
        let access = match flags & 3 {
            0 => READ,
            1 => WRITE,
            2 => READ | WRITE,
            _ => return None,
        };
        if flags & !0xd7fb != 0
            || flags & 0xc000 == 0xc000
            || flags & 0x208 != 0 && access & WRITE == 0
        {
            return None;
        }
        Some(Self {
            access,
            binary: flags & 0x8000 != 0 || flags & 0x4000 == 0 && default == 0x8000,
            create: flags & 0x100 != 0,
            truncate: flags & 0x200 != 0,
            append: flags & 8 != 0,
            temporary: flags & 0x40 != 0,
            inherit: flags & 0x80 == 0,
            exclusive: flags & 0x500 == 0x500,
            deny: 0,
        })
    }

    fn parse(text: &str, default: u32, share: u32) -> Option<Self> {
        let mut chars = text.trim().bytes();
        let mut flags = match chars.next()? {
            b'r' => 0,
            b'w' => 0x301,
            b'a' => 0x109,
            _ => return None,
        };
        for byte in chars {
            match byte {
                b'+' if flags & 2 == 0 => flags = flags & !1 | 2,
                b'b' if flags & 0xc000 == 0 => flags |= 0x8000,
                b't' if flags & 0xc000 == 0 => flags |= 0x4000,
                b'x' if flags & 0x200 != 0 => flags |= 0x400,
                b'D' => flags |= 0x40,
                b'N' => flags |= 0x80,
                b'R' | b'S' | b'c' | b'n' | b'T' | b' ' => (),
                _ => return None,
            }
        }
        Self::flags(flags, default)?.sharing(share)
    }

    fn sharing(mut self, share: u32) -> Option<Self> {
        self.deny = match share {
            0x10 => READ | WRITE,
            0x20 => WRITE,
            0x30 => READ,
            0x40 => 0,
            0x80 if self.access == READ => WRITE,
            0x80 => READ | WRITE,
            _ => return None,
        };
        Some(self)
    }
}

impl Handle {
    pub(super) fn sync(file: Rc<OpenFile>) -> Self {
        Self {
            file,
            stream: None,
            overlapped: false,
            completion: None,
            skip_completion: false,
            enumeration: None,
            handle_flags: 0,
        }
    }
}

impl<F: std::ops::Deref<Target = OpenFile>> Stream<F> {
    fn peek<'a>(&'a mut self, source: &'a [u8], files: &'a Temporary) -> io::Result<&'a [u8]> {
        let pos = self.file.pos.get();
        match &self.file.data {
            Data::Exe => Ok(&source[pos..]),
            Data::Temp(path) => Ok(&files[path][pos..]),
            Data::Installed(file) => {
                let cache = &mut self.cache;
                let left = file.size - pos;
                if pos < cache.start || cache.start + cache.bytes.len() < pos + left.min(2) {
                    cache.bytes.resize(CACHE.min(left), 0);
                    if let Err(e) = file.read(pos, &mut cache.bytes) {
                        cache.bytes.clear();
                        return Err(e);
                    }
                    cache.start = pos;
                }
                Ok(&cache.bytes[pos - cache.start..])
            }
            Data::Seen(_) | Data::Stdio(_) | Data::Directory => {
                Err(io::ErrorKind::PermissionDenied.into())
            }
        }
    }

    /// Return the character and whether it counts as a read (not pushback or EOF).
    pub(super) fn character(
        &mut self,
        source: &[u8],
        files: &Temporary,
        locks: &locks::Locks,
    ) -> std::result::Result<(u64, bool), u32> {
        if self.access & self.file.access & READ == 0 {
            self.failed = true;
            return Err(9);
        }
        self.writing = false;
        if let Some((byte, _)) = self.pushback.pop() {
            return Ok((byte.into(), false));
        }
        let pos = self.file.pos.get();
        if self.binary
            && let Some(&byte) = self.cache.bytes.get(pos.wrapping_sub(self.cache.start))
            && !locks.blocked(&self.file.path, self.handle, pos, 1, false)
        {
            self.file.pos.set(pos + 1);
            return Ok((byte.into(), true));
        }
        let mut ch = [0];
        match self.read(source, files, &mut ch, false, locks) {
            Ok(0) => Ok((EOF, false)),
            Ok(_) => Ok((ch[0].into(), true)),
            Err(e) => {
                self.failed = true;
                Err(if e.kind() == io::ErrorKind::PermissionDenied {
                    13
                } else {
                    5
                })
            }
        }
    }

    pub(super) fn read_buffered(
        &mut self,
        source: &[u8],
        files: &Temporary,
        dest: &mut [u8],
        line: bool,
        locks: &locks::Locks,
        low: bool,
    ) -> io::Result<usize> {
        if low {
            let saved = self.eof;
            let result = self.read(source, files, dest, line, locks);
            self.eof = saved;
            return result;
        }
        self.writing = false;
        if self.pushback.is_empty() {
            return self.read(source, files, dest, line, locks);
        }
        let mut n = 0;
        while n < dest.len()
            && let Some((byte, _)) = self.pushback.pop()
        {
            dest[n] = byte;
            n += 1;
            if line && byte == b'\n' {
                return Ok(n);
            }
        }
        if n == dest.len() {
            return Ok(n);
        }
        match self.read(source, files, &mut dest[n..], line, locks) {
            Ok(read) => Ok(n + read),
            Err(_) if n != 0 => {
                self.failed = true;
                Ok(n)
            }
            Err(error) => Err(error),
        }
    }

    fn read(
        &mut self,
        source: &[u8],
        files: &Temporary,
        dest: &mut [u8],
        line: bool,
        locks: &locks::Locks,
    ) -> io::Result<usize> {
        let total = self.file.data.size(source, files);
        let limit = locks.read_limit(
            self.file.data.key(&self.file.path),
            self.handle,
            self.file.pos.get(),
        );
        if self.file.pos.get() >= total && !dest.is_empty() {
            self.eof = true;
            return Ok(0);
        }
        if limit < total
            && !dest.is_empty()
            && (self.file.pos.get() >= limit
                || (self.binary && !line && self.file.pos.get().saturating_add(dest.len()) > limit))
        {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        if self.binary && !line && dest.len() >= CACHE {
            let n = dest.len().min(total.saturating_sub(self.file.pos.get()));
            if n != 0 {
                self.file
                    .data
                    .read(self.file.pos.get(), &mut dest[..n], source, files)?;
                self.file.pos.set(self.file.pos.get() + n);
            }
            self.eof = n < dest.len();
            return Ok(n);
        }
        let mut used = 0;
        let binary = self.binary;
        while used < dest.len() && self.file.pos.get() < limit {
            let start = self.file.pos.get();
            if start >= total {
                self.eof = true;
                break;
            }
            let src = self.peek(source, files)?;
            let src = &src[..src.len().min(limit - start)];
            let end = src.len().min(dest.len() - used);
            if binary && !line {
                dest[used..used + end].copy_from_slice(&src[..end]);
                self.file.pos.set(self.file.pos.get() + end);
                used += end;
                continue;
            }
            let mut consumed = 0;
            let mut stop = false;
            while consumed < src.len() && used < dest.len() {
                let byte = src[consumed];
                if !binary && byte == 0x1a {
                    stop = true;
                    self.eof = true;
                    self.text_end = Some(start + consumed);
                    break;
                }
                if !binary
                    && byte == b'\r'
                    && consumed + 1 == src.len()
                    && start + src.len() < total.min(limit)
                {
                    break;
                }
                let crlf = !binary && byte == b'\r' && src.get(consumed + 1) == Some(&b'\n');
                consumed += 1 + usize::from(crlf);
                dest[used] = if crlf { b'\n' } else { byte };
                used += 1;
                if line && dest[used - 1] == b'\n' {
                    stop = true;
                    break;
                }
            }
            self.file.pos.set(start + consumed);
            if stop {
                break;
            }
        }
        Ok(used)
    }
}

impl Local {
    fn bind(&mut self, fd: u32, id: u64) {
        if self.fds.is_empty() {
            self.fds.resize(FD_LIMIT, 0);
        }
        self.fds[fd as usize] = id;
    }

    pub(super) fn write(
        &mut self,
        id: u64,
        data: &[u8],
        trace: bool,
        low: bool,
    ) -> std::result::Result<(), u32> {
        let stream = self.streams.get_mut(&id).ok_or(9u32)?;
        if stream.file.access & WRITE == 0 || !low && stream.access & WRITE == 0 {
            stream.failed = true;
            return Err(9);
        }
        if data.is_empty() {
            return Ok(());
        }
        let extra = if stream.binary {
            0
        } else {
            data.iter().filter(|&&x| x == b'\n').count()
        };
        match &stream.file.data {
            Data::Stdio(len) => {
                // Unredirected output has no reader. Preserve offsets without retaining the bytes.
                stream
                    .file
                    .pos
                    .set(stream.file.pos.get().saturating_add(data.len() + extra));
                len.set(len.get().max(stream.file.pos.get()));
            }
            Data::Temp(path) => {
                let bytes = self.files.get_mut(path).ok_or(9u32)?;
                let pos = if stream.append {
                    bytes.len()
                } else {
                    stream.file.pos.get()
                };
                if self
                    .locks
                    .blocked(path, stream.handle, pos, data.len() + extra, true)
                {
                    stream.failed = true;
                    return Err(13);
                }
                let Some(end) = handles::write_bytes(bytes, &mut self.bytes, pos, data, extra)
                else {
                    stream.failed = true;
                    return Err(28);
                };
                stream.file.pos.set(end);
            }
            _ => {
                stream.failed = true;
                return Err(9);
            }
        }
        if !low {
            stream.writing = true;
            stream.pushback.clear();
        }
        stream.text_end = None;
        if trace && !stream.binary {
            eprintln!(
                "guest output {:?}",
                String::from_utf8_lossy(&data[..data.len().min(512)])
            );
        }
        Ok(())
    }

    pub(in crate::win) fn wide_write(
        &mut self,
        image: &mut Image,
        id: u64,
        data: &[u8],
        trace: bool,
    ) -> Result<u64> {
        let text = std::str::from_utf8(data).map_err(|_| "invalid wide format")?;
        let count = text.encode_utf16().count();
        let bytes: Vec<u8> = if self.streams.get(&id).is_some_and(|s| s.binary) {
            text.encode_utf16().flat_map(u16::to_le_bytes).collect()
        } else {
            text.chars()
                .map(|c| u8::try_from(c as u32).unwrap_or(b'?'))
                .collect()
        };
        match self.write(id, &bytes, trace, false) {
            Ok(()) => Ok(count as u64),
            Err(code) => fail(image, code, EOF),
        }
    }

    pub(in crate::win) fn formatted_write(
        &mut self,
        image: &mut Image,
        id: u64,
        data: &[u8],
        trace: bool,
    ) -> Result<u64> {
        match self.write(id, data, trace, false) {
            Ok(()) => Ok(data.len() as u64),
            Err(code) => fail(image, code, EOF),
        }
    }
}

impl System {
    pub(in crate::win) fn error_table(&mut self, image: &mut Image, op: &str) -> Result<u64> {
        const COUNT: u32 = 43;
        if op == "__sys_nerr" {
            let slot = image.gs + 0x6008;
            if !self.nerr_initialized {
                image.put32(slot, COUNT)?;
                self.nerr_initialized = true;
            }
            return Ok(slot);
        }
        if self.error_list == 0 {
            // The CRT keeps the fallback message just beyond the numbered entries.
            let entries = (0..=COUNT)
                .map(|code| error_text(code).to_owned())
                .collect::<Vec<_>>();
            self.error_list = self.string_list(image, &entries, false)?;
        }
        Ok(self.error_list)
    }

    fn vacant_fd(&self) -> Option<u32> {
        (3..FD_LIMIT)
            .find(|&fd| self.files.fds.get(fd).copied().unwrap_or(0) == 0)
            .map(|fd| fd as u32)
    }

    fn attach(&mut self, fd: u32, id: u64, handle: u64, binary: bool, append: bool) {
        let h = self.files.handles.get_mut(&handle).unwrap();
        h.stream = Some(id);
        let stream = Stream {
            fd,
            file: h.file.clone(),
            handle,
            access: h.access,
            append: append || h.append,
            binary,
            eof: false,
            writing: false,
            text_end: None,
            pushback: Vec::new(),
            failed: false,
            cache: Cache::default(),
        };
        self.files.streams.insert(id, stream);
        self.files.bind(fd, id);
    }

    pub(super) fn descriptor(&mut self, image: &mut Image, fd: u32) -> Result<Option<u64>> {
        let id = self.files.fds.get(fd as usize).copied().unwrap_or(0);
        match id {
            0 if fd < 3 => {
                let Some(handle) = self.files.next_handle() else {
                    return Ok(None);
                };
                let id = self.alloc(image, 64)?;
                let file = Rc::new(OpenFile {
                    path: format!("\0stdio{fd}"),
                    data: Data::Stdio(Cell::new(0)),
                    pos: Cell::new(0),
                    access: if fd == 0 { READ } else { WRITE },
                    deny: 0,
                    append: false,
                    delete_on_close: false,
                });
                self.files.handles.insert(handle, Handle::sync(file));
                self.attach(
                    fd,
                    id,
                    handle,
                    image.read32(image.crt_fmode())? == 0x8000,
                    false,
                );
                Ok(Some(id))
            }
            0 | u64::MAX => Ok(None),
            _ => Ok(Some(id)),
        }
    }

    pub(crate) fn close_crt_streams(&mut self, image: &mut Image) -> Result<()> {
        while let Some(s) = self.files.streams.values().next() {
            self.close_disk_handle(image, s.handle)?;
        }
        Ok(())
    }

    fn detach(&mut self, id: u64) {
        let s = self.files.streams.remove(&id).unwrap();
        self.sections.remove(&(id + 24));
        self.files.bind(s.fd, if s.fd < 3 { u64::MAX } else { 0 });
    }

    pub(super) fn close_disk_handle(&mut self, image: &mut Image, handle: u64) -> Result<u64> {
        if let Some(id) = self.files.handles.get(&handle).and_then(|h| h.stream) {
            self.detach(id);
            self.free(id);
        }
        self.files.io.cancel(handle, 0, None, image, &mut self.sync);
        self.files.close_file(image, handle, &mut self.sync)
    }

    fn duplicate_fd(&mut self, image: &mut Image, fd: u32, target: Option<u32>) -> Result<u64> {
        let Some(id) = self.descriptor(image, fd)? else {
            return fail(image, 9, EOF);
        };
        let Some(to) = target.or_else(|| self.vacant_fd()) else {
            return fail(image, 24, EOF);
        };
        if to as usize >= FD_LIMIT {
            return fail(image, 9, EOF);
        }
        if to == fd {
            return Ok(0);
        }
        let s = &self.files.streams[&id];
        let (file, binary, append) = (s.file.clone(), s.binary, s.append);
        let previous = self.files.fds[to as usize];
        let Some(handle) = self.files.next_handle() else {
            return fail(image, 24, EOF);
        };
        let slot = if matches!(previous, 0 | u64::MAX) {
            self.alloc(image, 64)?
        } else {
            let old = self.files.streams[&previous].handle;
            self.detach(previous);
            self.files.close_file(image, old, &mut self.sync)?;
            previous
        };
        self.files.handles.insert(handle, Handle::sync(file));
        self.attach(to, slot, handle, binary, append);
        Ok(if target.is_some() { 0 } else { to as u64 })
    }

    fn open_stream(&mut self, op: &str, cpu: &Cpu, image: &mut Image, trace: bool) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let wide = op.starts_with("_w");
        let dispatch = op.ends_with("_dispatch");
        let shared = matches!(op, "_sopen" | "_wsopen" | "_sopen_s" | "_wsopen_s") || dispatch;
        let low = shared || matches!(op, "_open" | "_wopen");
        let secure = op.ends_with("_s");
        let reopen = op.contains("freopen");
        let error = |image: &mut Image, code: u32| {
            fail(
                image,
                code,
                if secure || dispatch {
                    code as u64
                } else if low {
                    EOF
                } else {
                    0
                },
            )
        };
        let out = if dispatch {
            image.read64(cpu.gpr[4] + 40)?
        } else if secure {
            a
        } else {
            0
        };
        if secure || dispatch {
            if out == 0 || image.writable(out, if low { 4 } else { 8 }).is_err() {
                return error(image, 22);
            }
            if low {
                put32(image, out, u32::MAX)?;
            } else {
                image.put64(out, 0)?;
            }
        }
        let (path_ptr, flags, share) = if secure { (b, c, d) } else { (a, b, c) };
        if path_ptr == 0 || (!low && flags == 0) {
            return error(image, 22);
        }
        let mut attributes = 0;
        let default = image.read32(image.crt_fmode())?;
        let mode = if low {
            let flags = flags as u32;
            if shared && flags & 0x100 != 0 {
                let pmode = if secure {
                    image.read64(cpu.gpr[4] + 40)?
                } else {
                    d
                } as u32;
                if (secure || dispatch && image.read64(cpu.gpr[4] + 48)? as u32 != 0)
                    && pmode & !0x180 != 0
                {
                    return error(image, 22);
                }
                if pmode & 0x80 == 0 {
                    attributes |= FILE_ATTRIBUTE_READONLY;
                }
            }
            Mode::flags(flags, default)
                .and_then(|m| m.sharing(if shared { share as u32 } else { 0x40 }))
        } else {
            string(image, flags, wide).ok().and_then(|text| {
                Mode::parse(
                    &text,
                    default,
                    if op.ends_with("fsopen") {
                        c as u32
                    } else {
                        0x40
                    },
                )
            })
        };
        let name = string(image, path_ptr, wide).ok();
        let old = if secure { d } else { c };
        let slot = if reopen {
            let Some(s) = self.files.streams.get(&old) else {
                return error(image, if old == 0 { 22 } else { 9 });
            };
            let (fd, handle) = (s.fd, s.handle);
            let start = image.writable(old, 64)?;
            image.mem[start..start + 64].fill(0);
            self.detach(old);
            self.files.close_file(image, handle, &mut self.sync)?;
            Some((fd, old))
        } else {
            None
        };
        let (fd, id) = match self.create_stream(image, name, mode, attributes, slot, trace) {
            Ok(value) => value,
            Err(code) => {
                if reopen {
                    self.free(old);
                }
                return error(image, code);
            }
        };
        if secure || dispatch {
            if low {
                put32(image, out, fd)?;
            } else {
                image.put64(out, id)?;
            }
            Ok(0)
        } else if low {
            Ok(fd as u64)
        } else {
            Ok(id)
        }
    }

    fn temporary_stream(&mut self, image: &mut Image, trace: bool) -> Result<(u64, u32)> {
        loop {
            // Only the CRT makes these names, so the counter alone avoids most collisions.
            let number = self.files.last_temp.wrapping_add(1);
            self.files.last_temp = number;
            let name = format!(r"C:\Users\Player\AppData\Local\Temp\crt{number:x}.tmp");
            let mode = Mode::parse("w+xbD", 0x8000, 0x40);
            match self.create_stream(image, Some(name), mode, 0, None, trace) {
                Ok((_, id)) => return Ok((id, 0)),
                Err(17) if number != 0 => (),
                Err(code) => return Ok((0, code)),
            }
        }
    }

    fn create_stream(
        &mut self,
        image: &mut Image,
        name: Option<String>,
        mode: Option<Mode>,
        mut attributes: u32,
        slot: Option<(u32, u64)>,
        trace: bool,
    ) -> std::result::Result<(u32, u64), u32> {
        let mode = mode.ok_or(22u32)?;
        let name = name.ok_or(22u32)?;
        if name.is_empty() {
            return Err(2);
        }
        let path = self.files.path(&name).map_err(|_| 22u32)?;
        if trace {
            eprintln!(
                "guest open {path:?} access={} binary={}",
                mode.access, mode.binary
            );
        }
        let Some(fd) = slot.map(|(fd, _)| fd).or_else(|| self.vacant_fd()) else {
            return Err(24);
        };
        let desired = match mode.access {
            READ => 0x8000_0000,
            WRITE => 0x4000_0000,
            _ => 0xc000_0000,
        };
        let disposition = match (mode.create, mode.truncate) {
            _ if mode.exclusive => 1,
            (true, true) => 2,
            (false, false) => 3,
            (true, false) => 4,
            (false, true) => 5,
        };
        let mut sharing = (READ | WRITE) & !mode.deny;
        if mode.temporary {
            attributes |= FILE_FLAG_DELETE_ON_CLOSE;
            sharing |= DELETE;
        }
        if disposition != handles::OPEN_EXISTING {
            self.files.note(&name);
        }
        let handle = self
            .open_file(
                image,
                path,
                desired,
                sharing as u32,
                disposition,
                attributes,
            )
            .map_err(|_| 22u32)?;
        if handle == u64::MAX {
            let code = match get32(image, image.teb + 0x68).unwrap_or(87) {
                2 | 3 => 2,
                4 => 24,
                80 | 183 => 17,
                87 => 22,
                _ => 13,
            };
            return Err(code);
        }
        let id = if let Some((_, id)) = slot {
            id
        } else {
            match self.alloc(image, 64) {
                Ok(id) => id,
                Err(_) => {
                    self.files
                        .close_file(image, handle, &mut self.sync)
                        .map_err(|_| 9u32)?;
                    return Err(12);
                }
            }
        };
        self.files.handles.get_mut(&handle).unwrap().handle_flags = u32::from(mode.inherit);
        self.attach(fd, id, handle, mode.binary, mode.append);
        Ok((fd, id))
    }

    fn read_character(&mut self, image: &mut Image, id: u64, source: &[u8]) -> Result<u64> {
        let (byte, disk) = match self.files.character(id, source) {
            Ok(result) => result,
            Err(code) => return fail(image, code, EOF),
        };
        if disk && let Some(stats) = self.load.as_mut() {
            stats.read(1);
        }
        Ok(byte)
    }

    /// The operations of the runtime that `long_read` knows.
    pub(crate) fn stream_import(dll: &str, op: &str) -> bool {
        matches!(
            dll,
            "msvcrt.dll" | "ucrtbase.dll" | "api-ms-win-crt-stdio-l1-1-0.dll"
        ) && matches!(
            op,
            "_read" | "fread" | "_fread_nolock" | "fread_s" | "_fread_nolock_s"
        )
    }

    pub(super) fn long_stream(
        &self,
        op: &str,
        image: &Image,
        cpu: &Cpu,
        gate: &Arc<Gate>,
    ) -> Option<Job> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let low = op == "_read";
        let (id, to, unit, count) = match op {
            "_read" => (
                *self.files.fds.get(a as u32 as usize)?,
                b,
                1,
                c as u32 as u64,
            ),
            "fread" | "_fread_nolock" => (d, a, b, c),
            _ if b < c.checked_mul(d)? => return None,
            _ => (image.read64(cpu.gpr[4] + 40).ok()?, a, c, d),
        };
        let asked = unit.checked_mul(count)? as usize;
        let s = self.files.streams.get(&id)?;
        let Data::Installed(entry) = &s.file.data else {
            return None;
        };
        let offset = s.file.pos.get();
        let read = LongRead {
            entry: entry.clone(),
            offset,
            count: asked.min(entry.size.saturating_sub(offset)),
            to,
            evictions: gate.evictions(),
        };
        let path = s.file.data.key(&s.file.path);
        if !s.binary
            || !low && !s.pushback.is_empty()
            || s.file.access & READ == 0
            || !low && s.access & READ == 0
            || (self.files.locks).blocked(path, s.handle, offset, read.count, false)
            || !read.fits(image)
        {
            return None;
        }
        let (op, gate) = (op.to_owned(), gate.clone());
        Some(Box::new(move || {
            let done = read.run(&gate);
            Box::new(move |sys, img, cpu| {
                let same = |s: &&mut Stream| {
                    s.file.pos.get() == offset
                        && matches!(&s.file.data, Data::Installed(e)
                            if Arc::ptr_eq(&e.reader(), &read.entry.reader()))
                };
                let Some(s) = sys.files.streams.get_mut(&id).filter(same) else {
                    return Ok(None);
                };
                if !matches!(done, Some(Ok(()))) || !low && !s.pushback.is_empty() {
                    // The world lock is there now, so any memory will do.
                    return sys.stdio(&op, cpu, img, false, &[]).map(Some);
                }
                s.file.pos.set(offset + read.count);
                if !low {
                    s.eof = read.count < asked;
                    s.writing = false;
                }
                if let Some(stats) = &mut sys.load {
                    stats.read(read.count);
                }
                Ok(Some(read.count as u64 / unit))
            })
        }))
    }

    pub(crate) fn stdio(
        &mut self,
        op: &str,
        cpu: &Cpu,
        image: &mut Image,
        trace: bool,
        source: &[u8],
    ) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let fd = a as u32;
        let op = match op {
            "_fread_nolock_s" => "fread_s",
            "_fseeki64_nolock" => "_fseeki64",
            "_ftelli64_nolock" => "_ftelli64",
            "_fclose_nolock" => "fclose",
            "_fflush_nolock" => "fflush",
            "getc" | "fgetc" | "_fgetc_nolock" | "_getc_nolock" => {
                return self.read_character(image, a, source);
            }
            "_fputc_nolock" | "_putc_nolock" => "fputc",
            "_fread_nolock" => "fread",
            "_fseek_nolock" => "fseek",
            "_ftell_nolock" => "ftell",
            "_fwrite_nolock" => "fwrite",
            "_ungetc_nolock" => "ungetc",
            _ => op,
        };
        match op {
            "__p__commode" => Ok(image.gs + 0x6000),
            "__p__fmode" => Ok(image.crt_fmode()),
            "_set_fmode" => {
                image.put32(image.crt_fmode(), a as u32)?;
                Ok(0)
            }
            "_get_fmode" => {
                if a == 0 {
                    return fail(image, 22, 22);
                }
                image.put32(a, image.read32(image.crt_fmode())?)?;
                Ok(0)
            }
            "strerror" | "_wcserror" | "strerror_s" | "_wcserror_s" => {
                error_string(image, op, a, b, c)
            }
            "_open" | "_wopen" | "_fsopen" | "_wfsopen" | "_wfopen" | "fopen" | "_wfopen_s"
            | "fopen_s" | "_sopen" | "_wsopen" | "_sopen_s" | "_wsopen_s" | "_sopen_dispatch"
            | "_wsopen_dispatch" | "freopen" | "_wfreopen" | "freopen_s" | "_wfreopen_s" => {
                self.open_stream(op, cpu, image, trace)
            }
            "tmpfile" | "tmpfile_s" => {
                let secure = op == "tmpfile_s";
                if secure && (a == 0 || image.writable(a, 8).is_err()) {
                    return fail(image, 22, 22);
                }
                let (id, code) = self.temporary_stream(image, trace)?;
                if secure {
                    image.put64(a, id)?;
                }
                let result = if secure { code.into() } else { id };
                if code != 0 {
                    return fail(image, code, result);
                }
                Ok(result)
            }
            "_dup" | "_dup2" => self.duplicate_fd(image, fd, (op == "_dup2").then_some(b as u32)),
            "_get_osfhandle" => {
                let Some(id) = self.descriptor(image, fd)? else {
                    return fail(image, 9, u64::MAX);
                };
                Ok(self.files.streams[&id].handle)
            }
            "_open_osfhandle" => {
                let Some(h) = self.files.handles.get(&a) else {
                    return fail(image, 9, EOF);
                };
                if h.stream.is_some() || h.data.directory() || h.overlapped {
                    return fail(image, 22, EOF);
                }
                let flags = b as u32;
                if flags & !0xc08b != 0 || flags & 0xc000 == 0xc000 || flags & 3 == 3 {
                    return fail(image, 22, EOF);
                }
                let Some(fd) = self.vacant_fd() else {
                    return fail(image, 24, EOF);
                };
                let Ok(id) = self.alloc(image, 64) else {
                    return fail(image, 12, EOF);
                };
                self.attach(fd, id, a, flags & 0x4000 == 0, flags & 8 != 0);
                Ok(fd as u64)
            }
            "_fdopen" | "_wfdopen" => {
                if b == 0 {
                    return fail(image, 22, 0);
                }
                let default = image.read32(image.crt_fmode())?;
                let Some(mode) = string(image, b, op == "_wfdopen")
                    .ok()
                    .and_then(|text| Mode::parse(&text, default, 0x40))
                else {
                    return fail(image, 22, 0);
                };
                let Some(id) = self.descriptor(image, fd)? else {
                    return fail(image, 9, 0);
                };
                let stream = self.files.streams.get_mut(&id).unwrap();
                stream.reset_buffer();
                stream.access = mode.access;
                stream.failed = false;
                stream.eof = false;
                Ok(id)
            }
            "_get_stream_buffer_pointers" => {
                if !self.files.streams.contains_key(&a) {
                    return fail(image, 22, 22);
                }
                // The x64 CRT exposes addresses of the unbuffered FILE fields to basic_filebuf.
                for (out, offset) in [(b, 8), (c, 0), (d, 16)] {
                    if out != 0 {
                        image.put64(out, a + offset)?
                    }
                }
                Ok(0)
            }
            "__acrt_iob_func" if fd < 3 => Ok(self.descriptor(image, fd)?.unwrap_or(0)),
            "_isatty" => {
                if self.descriptor(image, fd)?.is_none() {
                    return fail(image, 9, 0);
                }
                Ok(0)
            }
            "fclose" | "_close" => {
                let id = if op == "_close" {
                    let Some(id) = self.descriptor(image, fd)? else {
                        return fail(image, 9, EOF);
                    };
                    id
                } else {
                    a
                };
                let Some(s) = self.files.streams.get(&id) else {
                    return fail(image, 9, EOF);
                };
                self.close_disk_handle(image, s.handle)?;
                Ok(0)
            }
            "_lock_file" | "_unlock_file" => {
                if !self.files.streams.contains_key(&a) {
                    return fail(image, 22, 0);
                }
                let lock = a + 24;
                let action = if op == "_lock_file" {
                    self.sections.entry(lock).or_default();
                    sync::LockOp::Enter
                } else {
                    sync::LockOp::Leave
                };
                self.lock_call(action, lock, image)
            }
            "setvbuf" => {
                // Streams already commit writes synchronously. Buffer policy only
                // affects caching, never the guest-visible file position.
                if !self.files.streams.contains_key(&a)
                    || !matches!(c as u32, 0 | 0x40 | 4)
                    || c as u32 != 4 && !(2..=i32::MAX as u64).contains(&d)
                {
                    return fail(image, 22, EOF);
                }
                Ok(0)
            }
            "fgetwc" => {
                // Withdraw the reader before consuming either half of a wide
                // character so another reader cannot take the second byte.
                let binary = self.files.streams.get(&a).is_some_and(|s| s.binary);
                let lo = self.read_character(image, a, source)?;
                if lo == EOF {
                    return Ok(0xffff);
                }
                if binary {
                    let hi = self.read_character(image, a, source)?;
                    if hi == EOF {
                        return Ok(0xffff);
                    }
                    Ok(lo | hi << 8)
                } else {
                    Ok(lo)
                }
            }
            "fputwc" => {
                let bytes = (a as u16).to_le_bytes();
                let binary = self.files.streams.get(&b).is_some_and(|s| s.binary);
                if !binary && bytes[1] != 0 {
                    return fail(image, 42, 0xffff);
                }
                match self
                    .files
                    .write(b, &bytes[..1 + binary as usize], trace, false)
                {
                    Ok(()) => Ok(a as u16 as u64),
                    Err(code) => fail(image, code, 0xffff),
                }
            }
            "ungetwc" => self.stream_position(op, cpu, image, source),
            "fflush" if a == 0 => Ok(0),
            "feof" | "ferror" | "clearerr" | "clearerr_s" | "_fileno" | "fflush" | "ftell"
            | "_ftelli64" | "rewind" | "ungetc" | "fgetpos" | "fsetpos" | "_lseeki64"
            | "_lseek" | "fseek" | "_fseeki64" => self.stream_position(op, cpu, image, source),
            "_tell" | "_telli64" | "_filelength" | "_filelengthi64" | "_eof" | "_setmode"
            | "_chsize" | "_chsize_s" | "_commit" => {
                self.descriptor_status(op, fd, b, image, source)
            }
            "fputs" | "fputc" | "putc" | "fwrite" | "_write" => {
                let ch = [a as u8];
                let (id, ptr, len, success, bad) = match op {
                    "_write" => {
                        let Some(id) = self.descriptor(image, fd)? else {
                            return fail(image, 9, EOF);
                        };
                        let len = c as u32 as usize;
                        (id, b, len, len as u64, EOF)
                    }
                    "fputs" => {
                        let p = image.offset(a, 1)?;
                        let end = image.mem.end(p).min(p + (1 << 20));
                        let len = image.mem[p..end]
                            .iter()
                            .position(|&x| x == 0)
                            .ok_or("unterminated fputs")?;
                        image.offset(a, len + 1)?;
                        (b, a, len, 0, EOF)
                    }
                    "fwrite" => {
                        let Some(len) = b.checked_mul(c) else {
                            return fail(image, 22, 0);
                        };
                        if len == 0 {
                            return Ok(0);
                        }
                        (d, a, len as usize, c, 0)
                    }
                    _ => (b, 0, 1, ch[0] as u64, EOF),
                };
                if len > MAX_IO {
                    return fail(image, 22, bad);
                }
                let bytes = if matches!(op, "fputc" | "putc") {
                    &ch[..]
                } else if len == 0 {
                    &[]
                } else {
                    let p = image.offset(ptr, len)?;
                    &image.mem[p..p + len]
                };
                match self.files.write(id, bytes, trace, op == "_write") {
                    Ok(()) => Ok(success),
                    Err(code) => {
                        if self.guest_debug && op == "fwrite" {
                            eprintln!(
                                "compat CRT fwrite count={c} errno={code} bytes={len} temp_bytes={} temp_limit={MAX_TEMP}",
                                self.files.bytes
                            );
                        }
                        fail(image, code, bad)
                    }
                }
            }
            "fgets" | "fread" | "_read" | "fread_s" => {
                let line = op == "fgets";
                let bad = if op == "_read" { EOF } else { 0 };
                let (id, unit, count) = match op {
                    "_read" => {
                        let Some(id) = self.descriptor(image, fd)? else {
                            return fail(image, 9, bad);
                        };
                        (id, 1, c as u32 as u64)
                    }
                    "fread_s" => (image.read64(cpu.gpr[4] + 40)?, c, d),
                    "fgets" if b as i32 <= 0 => return fail(image, 22, 0),
                    "fgets" => (c, 1, b as u32 as u64 - 1),
                    _ => (d, b, c),
                };
                let secure = op == "fread_s";
                if secure && id == 0 {
                    if a != 0
                        && let Ok(p) = image.writable(a, b as usize)
                    {
                        image.mem[p..p + b as usize].fill(0);
                    }
                    return fail(image, 22, 0);
                }
                let most = if op == "_read" {
                    i32::MAX as u64
                } else {
                    u64::MAX
                };
                let Some(size) = unit.checked_mul(count).filter(|&n| n <= most) else {
                    return fail(image, 22, bad);
                };
                if size == 0 && !line {
                    return Ok(0);
                }
                let local = &mut *self.files;
                let Some(stream) = local.streams.get_mut(&id) else {
                    return fail(image, 9, bad);
                };
                let low = op == "_read";
                if stream.file.access & READ == 0 || !low && stream.access & READ == 0 {
                    if !low {
                        stream.failed = true;
                    }
                    return fail(image, 9, bad);
                }
                let ptr = if low { b } else { a };
                let mut capacity = if secure { size.min(b) } else { size } as usize;
                // The memory only has to hold what there still is.
                if !line {
                    let total = stream.file.data.size(source, &local.files);
                    let left = total.saturating_sub(stream.file.pos.get());
                    let pushed = if low { 0 } else { stream.pushback.len() };
                    capacity = capacity.min(left + pushed);
                }
                let dest = {
                    if ptr == 0 {
                        return fail(image, 22, bad);
                    }
                    let len = capacity + usize::from(line);
                    let Ok(p) = image.writable(ptr, len) else {
                        return fail(image, 22, bad);
                    };
                    &mut image.mem[p..p + len]
                };
                let mut read = |buf: &mut [u8]| {
                    stream.read_buffered(source, &local.files, buf, line, &local.locks, low)
                };
                let result = read(&mut dest[..capacity]);
                let result = if capacity < size as usize && matches!(result, Ok(n) if n == capacity)
                {
                    match read(&mut [0]) {
                        Ok(0) => result,
                        Ok(_) => {
                            dest.fill(0);
                            return fail(image, 34, 0);
                        }
                        Err(e) => Err(e),
                    }
                } else {
                    result
                };
                let len = match result {
                    Ok(n) => n,
                    Err(e) => {
                        if !low {
                            stream.failed = true;
                        }
                        let code = if e.kind() == io::ErrorKind::PermissionDenied {
                            13
                        } else {
                            let file = &stream.file;
                            handles::refused_read(&file.path, file.pos.get(), capacity, 5);
                            5
                        };
                        return fail(image, code, bad);
                    }
                };
                if let Some(stats) = self.load.as_mut()
                    && len != 0
                    && matches!(stream.file.data, Data::Installed(_))
                {
                    stats.read(len);
                }
                if line {
                    if len == 0 && size != 0 {
                        return Ok(0);
                    }
                    dest[len] = 0;
                    Ok(a)
                } else {
                    Ok(len as u64 / unit)
                }
            }
            _ => Err(format!("unsupported stream operation {op}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(sys: &mut System, image: &mut Image, op: &str, args: [u64; 4]) -> u64 {
        let mut cpu = Cpu::default();
        cpu.gpr[4] = image.stack - 64;
        [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]] = args;
        sys.call(op, &mut cpu, image, false, &[]).unwrap();
        cpu.gpr[0]
    }

    #[test]
    fn fmode_is_shared_across_threads_and_crt_imports() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let slot = call(
            &mut sys,
            &mut img,
            "api-ms-win-crt-stdio-l1-1-0.dll!__p__fmode",
            [0; 4],
        );
        assert_eq!(img.read32(slot), Ok(0x4000));
        img.put32(slot, 0x8000).unwrap();
        img.teb = img.stack - 0x8000;
        assert_eq!(
            call(&mut sys, &mut img, "ucrtbase.dll!__p__fmode", [0; 4]),
            slot
        );
        let out = img.stack - 128;
        assert_eq!(
            call(
                &mut sys,
                &mut img,
                "ucrtbase.dll!_get_fmode",
                [out, 0, 0, 0]
            ),
            0
        );
        assert_eq!(img.read32(out), Ok(0x8000));
        assert_eq!(
            call(&mut sys, &mut img, "ucrtbase.dll!_get_fmode", [0; 4]),
            22
        );
        assert_eq!(img.read32(img.teb + 0x6050), Ok(22));
        assert_eq!(
            call(
                &mut sys,
                &mut img,
                "api-ms-win-crt-stdio-l1-1-0.dll!_set_fmode",
                [0x4000, 0, 0, 0]
            ),
            0
        );
        assert_eq!(img.read32(slot), Ok(0x4000));
    }

    #[test]
    fn fputs_requires_a_terminator_within_the_first_mib() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let mut cpu = Cpu::default();
        cpu.gpr[1] = img.stack - (2 << 20);
        cpu.gpr[2] = sys.descriptor(&mut img, 1).unwrap().unwrap();
        let n = 1 << 20;
        let p = img.writable(cpu.gpr[1], n + 1).unwrap();
        img.mem[p..p + n].fill(b'x');
        img.mem[p + n] = 0;
        assert_eq!(
            sys.stdio("fputs", &cpu, &mut img, false, &[]),
            Err("unterminated fputs".into())
        );
        img.mem[p + n - 1] = 0;
        assert_eq!(sys.stdio("fputs", &cpu, &mut img, false, &[]), Ok(0));
        cpu.gpr[1] += n as u64 - 1;
        assert_eq!(sys.stdio("fputs", &cpu, &mut img, false, &[]), Ok(0));
    }

    #[test]
    fn crt_exit_closes_each_stream_once_with_duplicated_descriptors() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let out = sys.descriptor(&mut img, 1).unwrap().unwrap();
        assert_eq!(
            call(&mut sys, &mut img, "ucrtbase.dll!_dup2", [1, 5, 0, 0]),
            0
        );
        let dup = sys.descriptor(&mut img, 5).unwrap().unwrap();
        assert_ne!(dup, out);
        sys.close_crt_streams(&mut img).unwrap();
        sys.close_crt_streams(&mut img).unwrap();
        assert_eq!(sys.descriptor(&mut img, 1).unwrap(), None);
        assert_eq!(sys.descriptor(&mut img, 5).unwrap(), None);
        assert!(!sys.allocations.contains_key(&out));
        assert!(!sys.allocations.contains_key(&dup));
        assert!(sys.files.handles.is_empty());
    }

    #[test]
    fn error_list_is_shared_and_independent_of_strerror_scratch_space() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let api = "api-ms-win-crt-runtime-l1-1-0.dll!__sys_errlist";
        let list = call(&mut sys, &mut img, api, [0; 4]);
        assert_ne!(list, 0);
        let count = call(&mut sys, &mut img, "ucrtbase.dll!__sys_nerr", [0; 4]);
        let n = img.read32(count).unwrap();
        for i in 0..=n {
            let ptr = img.read_word(list + u64::from(i) * 8).unwrap();
            let tmp = call(
                &mut sys,
                &mut img,
                "ucrtbase.dll!strerror",
                [u64::from(i), 0, 0, 0],
            );
            assert_ne!(ptr, tmp);
            assert_eq!(string(&img, ptr, false), string(&img, tmp, false));
        }
        assert_eq!(
            call(&mut sys, &mut img, "ucrtbase.dll!__sys_errlist", [0; 4]),
            list
        );
    }

    #[test]
    fn strerror_after_failed_write_uses_thread_local_messages() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let first = img.teb;
        let input = call(&mut sys, &mut img, "ucrtbase.dll!__acrt_iob_func", [0; 4]);
        let data = img.stack - 1024;
        assert_eq!(
            call(
                &mut sys,
                &mut img,
                "api-ms-win-crt-stdio-l1-1-0.dll!fwrite",
                [data, 1, 8, input]
            ),
            0
        );
        assert_eq!(
            call(&mut sys, &mut img, "ucrtbase.dll!ferror", [input, 0, 0, 0]),
            1
        );
        let errno = call(
            &mut sys,
            &mut img,
            "api-ms-win-crt-runtime-l1-1-0.dll!_errno",
            [0; 4],
        );
        assert_eq!(get32(&img, errno), Ok(9));
        let op = "api-ms-win-crt-runtime-l1-1-0.dll!strerror";
        let msg = call(&mut sys, &mut img, op, [9, 0, 0, 0]);
        let wide = call(&mut sys, &mut img, "ucrtbase.dll!_wcserror", [28, 0, 0, 0]);
        assert_eq!(string(&img, msg, false).unwrap(), "Bad file descriptor");
        assert_eq!(string(&img, wide, true).unwrap(), "No space left on device");
        assert_eq!(get32(&img, errno), Ok(9));

        img.teb = img.stack - 0x8000;
        let other = call(&mut sys, &mut img, op, [13, 0, 0, 0]);
        assert_ne!(msg, other);
        assert_eq!(string(&img, other, false).unwrap(), "Permission denied");
        assert_eq!(string(&img, msg, false).unwrap(), "Bad file descriptor");
        let other_wide = call(
            &mut sys,
            &mut img,
            "msvcrt.dll!_wcserror",
            [u64::MAX, 0, 0, 0],
        );
        assert_ne!(wide, other_wide);
        assert_eq!(string(&img, other_wide, true).unwrap(), "Unknown error");
        assert_eq!(string(&img, wide, true).unwrap(), "No space left on device");

        img.teb = first;
        assert_eq!(call(&mut sys, &mut img, op, [0, 0, 0, 0]), msg);
        assert_eq!(string(&img, msg, false).unwrap(), "No error");
        assert_eq!(get32(&img, errno), Ok(9));
    }

    #[test]
    fn secure_errors_truncate_in_character_units_and_preserve_sentinels() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let dst = img.stack - 512;
        let p = img.writable(dst, 128).unwrap();
        let errno = img.teb + 0x6050;
        for (op, wide) in [
            ("ucrtbase.dll!strerror_s", false),
            ("api-ms-win-crt-runtime-l1-1-0.dll!_wcserror_s", true),
        ] {
            put32(&mut img, errno, 34).unwrap();
            for cap in [1, 5, 26, u64::MAX] {
                img.mem[p..p + 128].fill(0xa5);
                assert_eq!(call(&mut sys, &mut img, op, [dst, cap, 2, 0]), 0);
                let expected = "No such file or directory";
                let len = expected.len().min(cap as usize - 1);
                assert_eq!(string(&img, dst, wide).unwrap(), &expected[..len]);
                assert_eq!(img.mem[p + ((len + 1) << usize::from(wide))], 0xa5);
                assert_eq!(get32(&img, errno), Ok(34));
            }
            for (ptr, cap) in [(dst, 0), (0, 4)] {
                img.mem[p..p + 128].fill(0xa5);
                put32(&mut img, errno, 0).unwrap();
                assert_eq!(call(&mut sys, &mut img, op, [ptr, cap, 22, 0]), 22);
                assert_eq!(get32(&img, errno), Ok(22));
                assert_eq!(img.mem[p], 0xa5);
            }
        }
        let end = img.base + img.main_len as u64;
        assert!(error_string(&mut img, "_wcserror_s", end - 1, 1, 2).is_err());
        assert!(error_string(&mut img, "strerror_s", u64::MAX, 2, 2).is_err());
    }
}
