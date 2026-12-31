use super::*;

pub(super) const CREATE_NEW: u32 = 1;
pub(super) const CREATE_ALWAYS: u32 = 2;
pub(super) const OPEN_EXISTING: u32 = 3;
pub(super) const OPEN_ALWAYS: u32 = 4;
pub(super) const TRUNCATE_EXISTING: u32 = 5;
const STATUS_DISK_FULL: u64 = 0xc000007f;

fn resize(data: &mut Vec<u8>, used: &mut usize, len: usize) -> bool {
    if len > MAX_TEMP - (*used - data.len()) {
        return false;
    }
    *used = *used - data.len() + len;
    data.resize(len, 0);
    if data.capacity() > len * 2 {
        data.shrink_to_fit();
    }
    true
}

pub(super) fn write_bytes(
    bytes: &mut Vec<u8>,
    used: &mut usize,
    pos: usize,
    data: &[u8],
    extra: usize,
) -> Option<usize> {
    if data.is_empty() {
        return Some(pos);
    }
    let end = pos.checked_add(data.len() + extra)?;
    let growth = end.saturating_sub(bytes.len());
    if growth > MAX_TEMP - *used {
        return None;
    }
    if extra != 0 {
        if growth != 0 {
            bytes.resize(end, 0);
        }
        let mut i = pos;
        for &x in data {
            if x == b'\n' {
                bytes[i] = b'\r';
                i += 1;
            }
            bytes[i] = x;
            i += 1;
        }
    } else if growth == 0 {
        bytes[pos..end].copy_from_slice(data);
    } else {
        if pos > bytes.len() {
            bytes.reserve(growth);
        }
        bytes.resize(pos, 0);
        bytes.extend_from_slice(data);
    }
    *used += growth;
    Some(end)
}

impl Local {
    pub(super) fn conflicts(&self, path: &str, access: u8, deny: u8) -> bool {
        self.handles
            .values()
            .any(|h| (h.deny & access != 0 || deny & h.access != 0) && h.path == path)
    }

    pub(super) fn next_handle(&self) -> Option<u64> {
        let mut id = 0x1000;
        for &used in self.handles.keys() {
            if id != used {
                break;
            }
            id += 1;
        }
        (id < 0x1400).then_some(id)
    }

    pub(super) fn delete_temp(&mut self, path: String) {
        if self.in_use(&path) {
            self.pending_delete.insert(path);
        } else {
            self.pending_delete.remove(&path);
            self.indices.remove(&path);
            self.attributes.remove(&path);
            self.times.remove(&path);
            if let Some(file) = self.files.remove(&path) {
                self.bytes -= file.len();
                self.forget(&path);
            }
        }
    }

    pub(super) fn close_file(
        &mut self,
        image: &mut Image,
        id: u64,
        sync: &mut sync::Sync,
    ) -> Result<u64> {
        let Some(handle) = self.handles.remove(&id) else {
            return failure(image, 6, 0);
        };
        self.locks
            .close(handle.data.key(&handle.path), id, image, sync);
        if handle.delete_on_close || self.pending_delete.contains(&handle.path) {
            self.delete_temp(handle.path.clone());
        } else if handle.access & (WRITE | WRITE_ATTRIBUTES) != 0 && !self.writing(&handle.path) {
            self.keep(&handle.path, false);
        }
        Ok(1)
    }

    pub(super) fn information(
        &mut self,
        image: &mut Image,
        id: u64,
        out: u64,
        source: &[u8],
    ) -> Result<u64> {
        let Some(h) = self.handles.get(&id) else {
            return failure(image, 6, 0);
        };
        if out == 0 {
            return failure(image, 87, 0);
        }
        let Ok(p) = image.writable(out, 52) else {
            return failure(image, 998, 0);
        };
        let index = if matches!(h.data, Data::Exe) {
            1
        } else if let Some(&index) = self.indices.get(&h.path) {
            index
        } else {
            self.next_index += 1;
            let index = self.next_index + 1;
            self.indices.insert(h.path.clone(), index);
            index
        };
        let size = h.data.size(source, &self.files) as u64;
        let info = &mut image.mem[p..p + 52];
        info[..4].copy_from_slice(&self.attrs(&h.path, h.data.directory()).to_le_bytes());
        write_times(&mut info[4..28], self.times(&h.path, h.data.modified()));
        info[28..32].copy_from_slice(&1u32.to_le_bytes());
        info[32..36].copy_from_slice(&((size >> 32) as u32).to_le_bytes());
        info[36..40].copy_from_slice(&(size as u32).to_le_bytes());
        info[40..44].copy_from_slice(&1u32.to_le_bytes());
        info[44..48].copy_from_slice(&((index >> 32) as u32).to_le_bytes());
        info[48..52].copy_from_slice(&(index as u32).to_le_bytes());
        Ok(1)
    }

    pub(super) fn finish_file(
        &mut self,
        image: &mut Image,
        id: u64,
        truncate: bool,
    ) -> Result<u64> {
        let Some(h) = self.handles.get(&id) else {
            return failure(image, 6, 0);
        };
        if h.access & WRITE == 0 || (truncate && h.append) {
            return failure(image, 5, 0);
        }
        if truncate && matches!(h.data, Data::Stdio(_)) {
            return failure(image, 5, 0);
        }
        if truncate {
            let bytes = self
                .files
                .get_mut(&h.path)
                .ok_or("missing temporary file")?;
            if self.locks.blocked(
                &h.path,
                id,
                h.pos.get().min(bytes.len()),
                h.pos.get().abs_diff(bytes.len()),
                true,
            ) {
                return failure(image, 33, 0);
            }
            if !resize(bytes, &mut self.bytes, h.pos.get()) {
                return failure(image, 112, 0);
            }
        } else if let Data::Temp(path) = &h.data
            && let Some(file) = self.files.get_mut(path)
        {
            file.flushed = true;
        }
        Ok(1)
    }
}

pub(super) fn access_mode(desired: u32, share: u32, flags: u32) -> (u8, u8, bool, bool, bool) {
    let delete_on_close = flags & FILE_FLAG_DELETE_ON_CLOSE != 0;
    let read = desired & 0x9000_0001 != 0;
    let write = desired & 0x5000_0002 != 0;
    let append = !write && desired & 4 != 0;
    let delete = delete_on_close || desired & 0x1001_0000 != 0;
    let access = (u8::from(read) * READ)
        | (u8::from(write || append) * WRITE)
        | (u8::from(delete) * DELETE)
        | (u8::from(desired & (0x5000_0000 | FILE_WRITE_ATTRIBUTES) != 0) * WRITE_ATTRIBUTES);
    // An attributes-only open neither requests file data nor denies access
    // to it. In particular, a zero sharing mask must not block other readers.
    let deny = if access & (READ | WRITE | DELETE) == 0 {
        0
    } else {
        !share as u8 & (READ | WRITE | DELETE)
    };
    (access, deny, write, append, delete_on_close)
}

impl System {
    pub(super) fn final_file_path(
        &self,
        image: &mut Image,
        id: u64,
        out: u64,
        cap: u32,
        flags: u32,
        wide: bool,
    ) -> Result<u64> {
        let Some(h) = self.files.handles.get(&id) else {
            return failure(image, 6, 0);
        };
        if matches!(h.data, Data::Stdio(_)) {
            return failure(image, 6, 0);
        }
        // Use only paths in the guest namespace, never the backing file descriptor.
        let prefix = match flags & !8 {
            0 => r"\\?\C:\",
            1 => paths::VOLUME,
            2 => r"\Device\HarddiskVolume1\",
            4 => r"\",
            _ => return failure(image, 87, 0),
        };
        if out == 0 && cap != 0 {
            return failure(image, 87, 0);
        }
        let path = if matches!(h.data, Data::Exe) {
            self.files.executable()
        } else {
            &h.path
        };
        let Some(relative) = path.strip_prefix("c:").or_else(|| path.strip_prefix("C:")) else {
            return failure(image, 1006, 0);
        };
        let mut text = prefix.to_owned();
        text.push_str(relative.trim_start_matches('\\'));
        if let Some(leaf) = self
            .files
            .spelling(path)
            .or_else(|| self.spelling.get(path).cloned())
            && let Some(i) = text.rfind('\\')
        {
            text.replace_range(i + 1.., &leaf);
        }
        let n = paths::units(&text, wide);
        if cap as usize <= n {
            return Ok(n as u64 + 1);
        }
        if paths::write(image, out, &text, wide, n).is_err() {
            return failure(image, 998, 0);
        }
        Ok(n as u64)
    }

    pub(super) fn open_file(
        &mut self,
        image: &mut Image,
        path: String,
        desired: u32,
        share: u32,
        disposition: u32,
        flags: u32,
    ) -> Result<u64> {
        self.install_file(image, path, (desired, share), disposition, flags, None)
    }

    pub(super) fn install_file(
        &mut self,
        image: &mut Image,
        path: String,
        (desired, share): (u32, u32),
        disposition: u32,
        flags: u32,
        opened: Option<(io::Result<Entry>, bool)>,
    ) -> Result<u64> {
        let bad = u64::MAX;
        if !(CREATE_NEW..=TRUNCATE_EXISTING).contains(&disposition) || share & !7 != 0 {
            return failure(image, 87, bad);
        }
        let (mut access, deny, write, append, delete_on_close) = access_mode(desired, share, flags);
        let (input, parent_exists) = if let Some((entry, parent)) = opened {
            // A virtual file may have been created while openat was in progress.
            (
                self.local_input(&path)
                    .map_or_else(|| entry.map(Data::Installed), Ok),
                Some(parent),
            )
        } else {
            (self.input(&path), None)
        };
        let input = match input {
            Ok(Data::Installed(entry)) if desired & WRITE_ACCESS != 0 => {
                self.files.adopt(&path, entry)
            }
            input => input,
        };
        let exists = input.is_ok();
        let data = match input {
            Ok(_) if disposition == CREATE_NEW => return failure(image, 80, bad),
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if !path
                    .rsplit_once('\\')
                    .is_some_and(|(dir, _)| match parent_exists {
                        Some(present) => self.local_input(dir).map_or(present, |d| d.directory()),
                        None => self.has_directory(dir),
                    })
                {
                    return failure(image, 3, bad);
                }
                if matches!(disposition, OPEN_EXISTING | TRUNCATE_EXISTING) {
                    return failure(image, 2, bad);
                }
                if !self.files.room(0) {
                    return failure(image, 4, bad);
                }
                Data::Temp(path.clone())
            }
            Err(e) => return failure(image, io_error(&e), bad),
        };
        let truncate = exists && matches!(disposition, CREATE_ALWAYS | TRUNCATE_EXISTING);
        let forbidden = match data {
            Data::Temp(_) => 0,
            Data::Directory => WRITE_ACCESS & !FILE_WRITE_ATTRIBUTES,
            _ => WRITE_ACCESS,
        };
        // Changing attributes does not revoke access already granted to open handles.
        if (truncate && !write)
            || (exists && (write || append || delete_on_close) && self.files.read_only(&path))
            || desired & forbidden != 0
            || (delete_on_close && !matches!(data, Data::Temp(_)))
            || (data.directory()
                && (flags & FILE_FLAG_BACKUP_SEMANTICS == 0 || disposition != OPEN_EXISTING))
            || self.files.pending_delete.contains(&path)
        {
            return failure(image, 5, bad);
        }
        if data.directory() {
            access &= WRITE_ATTRIBUTES;
        }
        // Better to refuse a save than to accept one that has nowhere to go.
        if (truncate || !exists) && self.files.full(&path) {
            return failure(image, 112, bad);
        }
        if self.files.conflicts(&path, access, deny) {
            return failure(image, 32, bad);
        }
        let Some(id) = self.files.next_handle() else {
            let open = self.files.handles.len();
            let what = || format!("file refused path={path} open={open} error=4");
            self.private.complain("CreateFile", 4, what);
            return failure(image, 4, bad);
        };
        if !exists {
            if flags & SETTABLE != 0 {
                self.files.set_attrs(&path, flags);
            }
            self.files.files.insert(path.clone(), Vec::new().into());
        } else if truncate {
            let local = &mut *self.files;
            let bytes = local.files.get_mut(&path).ok_or("missing temporary file")?;
            if local.locks.blocked(&path, 0, 0, bytes.len(), true) {
                return failure(image, 33, bad);
            }
            local.bytes -= bytes.len();
            bytes.empty();
        }
        self.files.handles.insert(
            id,
            Handle {
                file: Rc::new(OpenFile {
                    path,
                    data,
                    pos: Cell::new(0),
                    access,
                    deny,
                    append,
                    delete_on_close,
                }),
                stream: None,
                overlapped: flags & FILE_FLAG_OVERLAPPED != 0,
                completion: None,
                skip_completion: false,
                enumeration: None,
                handle_flags: 0,
            },
        );
        if matches!(disposition, CREATE_ALWAYS | OPEN_ALWAYS) {
            set_error(image, if exists { 183 } else { 0 })?;
        }
        Ok(id)
    }

    pub(crate) fn transfer_file(
        &mut self,
        write: bool,
        cpu: &Cpu,
        image: &mut Image,
        trace: bool,
        source: &[u8],
        prefetched: Option<IoResult>,
    ) -> Result<u64> {
        self.transfer(write, cpu, image, trace, source, (prefetched, None))
    }

    pub(in crate::win) fn transfer_ex(
        &mut self,
        write: bool,
        cpu: &Cpu,
        image: &mut Image,
        trace: bool,
        source: &[u8],
        prefetched: Option<IoResult>,
    ) -> Result<u64> {
        let callback = image.read64(cpu.gpr[4] + 40)?;
        let ov = cpu.gpr[9];
        let Some(h) = self.files.handles.get(&cpu.gpr[1]) else {
            return failure(image, 6, 0);
        };
        if !h.overlapped || h.completion.is_some() || ov == 0 || image.callable(callback).is_err() {
            return failure(image, 87, 0);
        }
        if !self.sync.can_queue(image.tid) {
            return failure(image, 8, 0);
        }
        let ok = self.transfer(write, cpu, image, trace, source, (prefetched, Some(ov)))?;
        if ok == 0 {
            return Ok(0);
        }
        let count = image.read_word(ov + completion::layout().count)?;
        self.sync
            .enqueue_callback(image.tid, callback, 0, Some([count, ov]), image)
    }

    fn transfer(
        &mut self,
        write: bool,
        cpu: &Cpu,
        image: &mut Image,
        trace: bool,
        source: &[u8],
        mode: (Option<IoResult>, Option<u64>),
    ) -> Result<u64> {
        let (prefetched, apc) = mode;
        let [id, buf, size, out] = [
            cpu.gpr[1],
            cpu.gpr[2],
            cpu.gpr[8],
            if apc.is_some() { 0 } else { cpu.gpr[9] },
        ];
        if out != 0 && put32(image, out, 0).is_err() {
            return failure(image, 998, 0);
        }
        let local = &mut *self.files;
        let Some(h) = local.handles.get_mut(&id) else {
            return failure(image, 6, 0);
        };
        let need = if write { WRITE } else { READ };
        if h.access & need == 0 {
            return failure(image, 5, 0);
        }
        let ov = match apc {
            Some(ov) => ov,
            None => image.read64(cpu.gpr[4] + 40)?,
        };
        if (h.overlapped || out == 0) && ov == 0 {
            return failure(image, 87, 0);
        }
        let (mut offset, event) = if ov != 0 {
            if image.writable(ov, completion::layout().size).is_err() {
                return failure(image, 998, 0);
            }
            let event = if apc.is_some() {
                0
            } else {
                image.read_word(ov + completion::layout().event)?
            };
            if event & !1 != 0 && !self.sync.is_event(event & !1) {
                return failure(image, 6, 0);
            }
            (
                image.read64(ov + completion::layout().offset)? as usize,
                event,
            )
        } else {
            (h.pos.get(), 0)
        };
        let completion = h.completion(event);
        let requested = size as u32 as usize;
        if completion.as_ref().is_some_and(|(port, _)| !port.reserve()) {
            if !write {
                refused_read(&h.path, offset, requested, 8);
            }
            return failure(image, 8, 0);
        }
        let mut status = 0;
        let count = if let Data::Stdio(len) = &h.data {
            if !write {
                0
            } else {
                if requested != 0 && image.offset(buf, requested).is_err() {
                    return failure(image, 998, 0);
                }
                if offset > i64::MAX as usize - requested {
                    return failure(image, 87, 0);
                }
                len.set(len.get().max(offset + requested));
                requested
            }
        } else if write {
            let bytes = local
                .files
                .get_mut(&h.path)
                .ok_or("missing temporary file")?;
            if h.append || offset == usize::MAX {
                offset = bytes.len();
            }
            if offset > i64::MAX as usize {
                return failure(image, 87, 0);
            }
            if requested == 0 {
                0
            } else if requested > MAX_IO {
                return failure(image, 8, 0);
            } else if local.locks.blocked(&h.path, id, offset, requested, true) {
                status = locks::CONFLICT;
                0
            } else if offset + requested > MAX_TEMP - (local.bytes - bytes.len()) {
                status = STATUS_DISK_FULL;
                0
            } else {
                let Ok(p) = image.offset(buf, requested) else {
                    return failure(image, 998, 0);
                };
                let data = &image.mem[p..p + requested];
                write_bytes(bytes, &mut local.bytes, offset, data, 0)
                    .ok_or("invalid temporary file size")?;
                if trace {
                    eprintln!(
                        "guest write {:?} \"{}\"",
                        h.path,
                        data[..data.len().min(512)].escape_ascii()
                    );
                }
                requested
            }
        } else {
            let available = h.data.size(source, &local.files).saturating_sub(offset);
            let mut count = requested.min(available);
            if local
                .locks
                .blocked(h.data.key(&h.path), id, offset, count, false)
            {
                status = locks::CONFLICT;
                count = 0;
            }
            if count > 0 {
                let p = image.writable(buf, count)?;
                let dst = &mut image.mem[p..p + count];
                let read = match prefetched {
                    Some(data) if data.matches(h, offset, count) => data.copy(dst),
                    Some(_) => return failure(image, 995, 0),
                    None => h.data.read(offset, dst, source, &local.files),
                };
                if read.is_err() {
                    refused_read(&h.path, offset, count, 30);
                    return failure(image, 30, 0);
                }
                if let Some(stats) = self.load.as_mut()
                    && matches!(h.data, Data::Installed(_))
                {
                    stats.read(count);
                }
            } else if ov != 0 && requested != 0 && status == 0 {
                status = STATUS_END_OF_FILE;
            }
            count
        };
        if !h.overlapped && status == 0 {
            h.pos.set(offset + count)
        }
        // Port-only disk reads publish their status at dequeue. The payload is already
        // copied directly to the guest, so the queue never needs a second buffer.
        let pending = completion.is_some()
            && event == 0
            && count != 0
            && !write
            && matches!(h.data, Data::Installed(_));
        if out != 0 && !pending {
            put32(image, out, count as u32)?
        }
        if ov != 0 {
            let (now, bytes) = if pending {
                (STATUS_PENDING, 0)
            } else {
                (status, count as u64)
            };
            completion::progress(image, ov, now, bytes)?;
            // A synchronous narrow call used to advance only the temporary copy.
            if !h.overlapped && status == 0 && !crate::wow::enabled() {
                image.put64(ov + 16, h.pos.get() as u64)?
            }
            if event != 0 {
                self.sync.signal(event & !1, true);
            }
            if status == 0
                && let Some((port, key)) = completion
            {
                self.sync.wake |= port.post_io(
                    count as u32,
                    key,
                    ov,
                    if pending { STATUS_PENDING } else { 0 },
                );
                if pending {
                    return failure(image, 997, 0);
                }
            }
        }
        complete(image, status)
    }
}

/// Says which read Black fails although the program did nothing wrong.
pub(super) fn refused_read(path: &str, offset: usize, bytes: usize, error: u32) {
    if std::env::var_os("BLACK_LOG").is_some() {
        eprintln!("compat read refused path={path} offset={offset} bytes={bytes} error={error}");
    }
}

pub(super) fn io_error_code(status: u64) -> u32 {
    match status {
        0 => 0,
        STATUS_END_OF_FILE => 38,
        STATUS_DISK_FULL => 112,
        STATUS_CANCELLED => 995,
        STATUS_ACCESS_VIOLATION => 998,
        locks::CONFLICT | locks::DENIED => 33,
        locks::NOT_LOCKED => 158,
        _ => 30,
    }
}

pub(super) fn complete(image: &mut Image, status: u64) -> Result<u64> {
    match io_error_code(status) {
        0 => Ok(1),
        error => failure(image, error, 0),
    }
}
