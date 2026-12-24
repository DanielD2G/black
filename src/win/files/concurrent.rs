//! Native code can only own plain disk handles. The first dispatcher access
//! withdraws them, including the cursors and temporary contents, before any
//! legacy API (CRT streams, locks, mapping, enumeration...) sees the table.
use super::*;
use std::cell::OnceCell;
use std::sync::{
    Arc, Mutex, RwLock,
    atomic::{AtomicUsize, Ordering::Relaxed},
};

pub(in crate::win) struct Files {
    local: OnceCell<Local>,
    parked: Cell<Option<Local>>,
    native: NativeFiles,
    pub(super) io: host_io::AsyncIo,
}

impl Default for Files {
    fn default() -> Self {
        Self {
            local: OnceCell::from(Local::default()),
            parked: Cell::new(None),
            native: NativeFiles::default(),
            io: host_io::AsyncIo::default(),
        }
    }
}

impl Files {
    // Ports, OVERLAPPED handles and range locks always stay in the VM.
    // Accessing those objects must not withdraw unrelated synchronous files.
    pub(super) fn resident(&mut self) -> &Local {
        self.local
            .get()
            .or_else(|| self.parked.get_mut().as_ref())
            .unwrap()
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        if self.resident().index().is_some() && !std::thread::panicking() {
            self.finish();
        }
    }
}

impl std::ops::Deref for Files {
    type Target = Local;

    fn deref(&self) -> &Local {
        self.local.get_or_init(|| {
            let mut local = self.parked.take().unwrap();
            let table = self.native.0.write().unwrap().take().unwrap();
            // No further lookup can succeed. Taking the file from each slot
            // also invalidates any lookup that has not yet acquired its cursor.
            for (id, slot) in table.streams {
                let reader = slot.lock().unwrap().take().unwrap();
                let stream = local.streams.get_mut(&id).unwrap();
                reader.restore(stream);
            }
            for (id, slot) in table.slots {
                let file = slot.file.lock().unwrap().take().unwrap();
                local.handles.insert(id, Handle::sync(Rc::new(file)));
            }
            for (id, shared) in table.shared {
                let cursor = shared.cursor.lock().unwrap().take();
                // Duplicates of one file also share its cursor.
                if let (Some(cursor), Some(h)) = (cursor, local.handles.get(&id)) {
                    h.pos.set(cursor.pos);
                    if let Data::Stdio(len) = &h.data {
                        len.set(cursor.len);
                    }
                }
            }
            for (path, data) in table.temporary {
                local
                    .files
                    .insert(path, std::mem::take(&mut *data.lock().unwrap()));
            }
            local.bytes = table.used.load(Relaxed);
            local
        })
    }
}

impl std::ops::DerefMut for Files {
    fn deref_mut(&mut self) -> &mut Local {
        let _ = &**self;
        self.local.get_mut().unwrap()
    }
}

type Contents = Arc<Mutex<Blob>>;

const END: usize = usize::MAX;

struct Slot {
    // Opening another file only needs the immutable sharing policy.
    path: String,
    access: u8,
    deny: u8,
    file: Mutex<Option<OpenFile>>,
    contents: Option<Contents>,
    used: Arc<AtomicUsize>,
}

/// A handle that the dispatcher keeps, because something else refers to its
/// file or closing it does more. Native code borrows its cursor and contents.
struct Shared {
    access: u8,
    append: bool,
    overlapped: bool,
    cursor: Arc<Mutex<Option<Cursor>>>,
    // Unredirected output has none.
    contents: Option<Contents>,
    used: Arc<AtomicUsize>,
}

struct Cursor {
    pos: usize,
    len: usize,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Transfer {
    pub count: usize,
    pub disk: bool,
    /// Where the file pointer is now. Overlapped handles have none.
    pub pos: Option<usize>,
}

/// Move bytes between guest memory and a file kept in memory. Returns the
/// position that was used, which is the end when appending, and the count.
unsafe fn exchange(
    data: &mut Blob,
    used: &AtomicUsize,
    (write, append): (bool, bool),
    pos: usize,
    requested: usize,
    span: impl FnOnce(usize) -> Option<*mut u8>,
) -> Option<(usize, usize)> {
    let pos = if write && append { data.len() } else { pos };
    let count = if write {
        requested
    } else {
        requested.min(data.len().saturating_sub(pos))
    };
    if count > MAX_IO {
        return None;
    }
    if count != 0 {
        let ptr = span(count)?;
        if write {
            let end = pos.checked_add(count)?;
            let extra = end.saturating_sub(data.len());
            if extra != 0 {
                used.try_update(Relaxed, Relaxed, |used| {
                    (extra <= MAX_TEMP - used).then(|| used + extra)
                })
                .ok()?;
            }
            let data: &mut Vec<u8> = data;
            if extra != 0 {
                data.resize(end, 0);
            }
            unsafe { std::ptr::copy_nonoverlapping(ptr, data.as_mut_ptr().add(pos), count) };
        } else {
            unsafe { std::ptr::copy_nonoverlapping(data.as_ptr().add(pos), ptr, count) };
        }
    }
    Some((pos, count))
}

impl Shared {
    unsafe fn transfer(
        &self,
        write: bool,
        requested: usize,
        at: Option<usize>,
        span: impl FnOnce(usize) -> Option<*mut u8>,
    ) -> Option<Transfer> {
        if self.access & (if write { WRITE } else { READ }) == 0 || self.overlapped && at.is_none()
        {
            return None;
        }
        let mut guard = self.cursor.lock().unwrap();
        let cursor = guard.as_mut()?;
        let pos = at.unwrap_or(cursor.pos);
        let (pos, count) = if let Some(contents) = &self.contents {
            let mut data = contents.lock().unwrap();
            let mode = (write, self.append || at == Some(END));
            unsafe { exchange(&mut data, &self.used, mode, pos, requested, span)? }
        } else {
            if !write || at.is_some() || pos > i64::MAX as usize - requested {
                return None;
            }
            if requested != 0 {
                span(requested)?;
            }
            cursor.len = cursor.len.max(pos + requested);
            (pos, requested)
        };
        if at.is_some() && !write && count == 0 && requested != 0 {
            return None;
        }
        if !self.overlapped {
            cursor.pos = pos + count;
        }
        Some(Transfer {
            count,
            disk: false,
            pos: (!self.overlapped).then_some(cursor.pos),
        })
    }
}

#[derive(Default, Clone)]
pub(crate) struct NativeFiles(Arc<RwLock<Option<Table>>>);

struct Table {
    streams: BTreeMap<u64, Arc<Mutex<Option<Reader>>>>,
    slots: BTreeMap<u64, Arc<Slot>>,
    shared: BTreeMap<u64, Arc<Shared>>,
    reserved: BTreeSet<u64>,
    blocked: BTreeSet<String>,
    temporary: BTreeMap<String, Contents>,
    used: Arc<AtomicUsize>,
    cwd: String,
    mount: Option<Mount>,
    directories: Arc<BTreeSet<String>>,
    /// Files on disk that only the dispatcher opens, if it saves them at all.
    index: Option<Arc<saves::Index>>,
}

impl Table {
    fn insert(&mut self, id: u64, file: OpenFile) {
        let contents = self.temporary.get(&file.path).cloned();
        self.slots.insert(
            id,
            Arc::new(Slot {
                path: file.path.clone(),
                access: file.access,
                deny: file.deny,
                file: Mutex::new(Some(file)),
                contents,
                used: self.used.clone(),
            }),
        );
    }

    fn share(
        &mut self,
        id: u64,
        h: &Handle,
        cursors: &mut Vec<(*const OpenFile, Arc<Mutex<Option<Cursor>>>)>,
    ) {
        let len = match &h.data {
            Data::Stdio(len) => len.get(),
            _ => 0,
        };
        let contents = self.temporary.get(&h.path).cloned();
        if contents.is_none() && !matches!(h.data, Data::Stdio(_)) {
            return;
        }
        let file = Rc::as_ptr(&h.file);
        let cursor = if let Some((_, cursor)) = cursors.iter().find(|c| c.0 == file) {
            cursor.clone()
        } else {
            let cursor = Cursor {
                pos: h.pos.get(),
                len,
            };
            let cursor = Arc::new(Mutex::new(Some(cursor)));
            cursors.push((file, cursor.clone()));
            cursor
        };
        let shared = Shared {
            access: h.access,
            append: h.append,
            overlapped: h.overlapped,
            cursor,
            contents,
            used: self.used.clone(),
        };
        self.shared.insert(id, Arc::new(shared));
    }

    fn publish(local: &mut Local, directories: &Arc<BTreeSet<String>>) -> Self {
        let mut table = Self {
            streams: BTreeMap::new(),
            slots: BTreeMap::new(),
            shared: BTreeMap::new(),
            reserved: BTreeSet::new(),
            blocked: local.pending_delete.clone(),
            temporary: std::mem::take(&mut local.files)
                .into_iter()
                .map(|(path, data)| (path, Arc::new(Mutex::new(data))))
                .collect(),
            used: Arc::new(AtomicUsize::new(local.bytes)),
            cwd: local.directory().to_owned(),
            mount: local.mount.clone(),
            directories: directories.clone(),
            index: local.index(),
        };
        #[cfg(target_os = "android")]
        table
            .blocked
            .insert(r"c:\program files (x86)\steam\steamclient64.dll".into());
        for (path, bits) in &local.attributes {
            if bits & FILE_ATTRIBUTE_READONLY != 0 {
                table.blocked.insert(path.clone());
            }
        }
        if *FAST_STDIO {
            for (&id, s) in &mut local.streams {
                if !local.locks.active(&s.file.path)
                    && let Some(reader) = Reader::take(s)
                {
                    table.streams.insert(id, Arc::new(Mutex::new(Some(reader))));
                }
            }
        }
        let mut cursors: Vec<(*const OpenFile, Arc<Mutex<Option<Cursor>>>)> = vec![];
        for (id, h) in std::mem::take(&mut local.handles) {
            if h.stream.is_some()
                || h.overlapped
                || h.delete_on_close
                || h.data.directory()
                || !matches!(h.data, Data::Installed(_) | Data::Temp(_))
                || local.locks.active(&h.path)
                || local.pending_delete.contains(&h.path)
                || Rc::strong_count(&h.file) != 1
            {
                if *crate::vm::fast::options::SHARED_FILES
                    && h.completion.is_none()
                    && !local.locks.active(&h.path)
                    && !local.pending_delete.contains(&h.path)
                    && matches!(h.data, Data::Stdio(_) | Data::Temp(_))
                {
                    table.share(id, &h, &mut cursors);
                }
                table.blocked.insert(h.path.clone());
                table.reserved.insert(id);
                local.handles.insert(id, h);
            } else {
                table.insert(id, Rc::into_inner(h.file).unwrap());
            }
        }
        table
    }
}

impl System {
    pub(crate) fn prepare_files(&mut self, state: &mut NativeFiles) {
        let files = &mut self.files;
        if files.resident().overdue() {
            self.registry.sweep();
            files.sweep();
        }
        if let Some(mut local) = files.local.take() {
            let table = Table::publish(&mut local, &self.directories);
            files.parked.set(Some(local));
            *files.native.0.write().unwrap() = Some(table);
        }
        if !Arc::ptr_eq(&state.0, &files.native.0) {
            *state = files.native.clone();
        }
    }
}

impl NativeFiles {
    fn slot(&self, id: u64) -> Option<Arc<Slot>> {
        self.0.read().unwrap().as_ref()?.slots.get(&id).cloned()
    }

    fn shared(&self, id: u64) -> Option<Arc<Shared>> {
        self.0.read().unwrap().as_ref()?.shared.get(&id).cloned()
    }

    pub(crate) fn close(&self, id: u64) -> Option<u64> {
        if !(0x1000..0x1400).contains(&id) {
            return None;
        }
        let mut guard = self.0.write().unwrap();
        let table = guard.as_mut()?;
        // Retire before recycling the numeric handle. Never wait on a disk
        // operation with the registry locked.
        let slot = table.slots.get(&id)?;
        if table.index.is_some()
            && slot.access & (WRITE | WRITE_ATTRIBUTES) != 0
            && let Some(contents) = &slot.contents
            && contents.try_lock().ok()?.changed.is_some()
        {
            return None;
        }
        let file = slot.file.try_lock().ok()?.take()?;
        table.slots.remove(&id);
        drop(guard);
        drop(file);
        Some(1)
    }

    pub(crate) fn position(&self, id: u64, seek: Option<(i64, u32, bool)>) -> Option<usize> {
        if let Some(shared) = self.shared(id) {
            let mut guard = shared.cursor.lock().unwrap();
            let cursor = guard.as_mut()?;
            let len = shared.contents.as_ref()?.lock().unwrap().len();
            let Some((delta, origin, wide)) = seek else {
                return Some(len);
            };
            cursor.pos = seek_position(cursor.pos, len, delta, origin, wide).ok()?;
            return Some(cursor.pos);
        }
        let slot = self.slot(id)?;
        let guard = slot.file.lock().unwrap();
        let file = guard.as_ref()?;
        let len = match &file.data {
            Data::Installed(entry) => entry.size,
            Data::Temp(_) => slot.contents.as_ref()?.lock().unwrap().len(),
            _ => return None,
        };
        let Some((delta, origin, wide)) = seek else {
            return Some(len);
        };
        let pos = seek_position(file.pos.get(), len, delta, origin, wide).ok()?;
        file.pos.set(pos);
        Some(pos)
    }

    // The caller validates guest spans against the current native flight.
    // No Rust slice borrows concurrently accessible guest memory. `at` is the
    // offset of an OVERLAPPED block.
    pub(crate) unsafe fn transfer(
        &self,
        id: u64,
        write: bool,
        requested: usize,
        at: Option<usize>,
        span: impl FnOnce(usize) -> Option<*mut u8>,
    ) -> Option<Transfer> {
        // All ones in a write means the end of the file, wherever it is by then.
        if at.is_some_and(|at| at > i64::MAX as usize && !(write && at == END)) {
            return None;
        }
        let Some(slot) = self.slot(id) else {
            return unsafe { self.shared(id)?.transfer(write, requested, at, span) };
        };
        if slot.access & (if write { WRITE } else { READ }) == 0 {
            return None;
        }
        let guard = slot.file.lock().unwrap();
        let file = guard.as_ref()?;
        let pos = at.unwrap_or(file.pos.get());
        let (pos, count, disk) = if let Data::Installed(entry) = &file.data {
            let count = requested.min(entry.size.saturating_sub(pos));
            if write || count > MAX_IO || at.is_some() && count == 0 && requested != 0 {
                return None;
            }
            if count == 0 {
                (pos, 0, true)
            } else {
                use std::os::fd::AsRawFd;
                let dst = span(count)?;
                let reader = entry.reader();
                let n = unsafe { libc::pread(reader.as_raw_fd(), dst.cast(), count, pos as _) };
                // A short read already wrote guest memory. Commit the actual
                // byte count rather than replaying it through the dispatcher.
                (pos, usize::try_from(n).ok()?, true)
            }
        } else {
            let mut data = slot.contents.as_ref()?.lock().unwrap();
            let mode = (write, file.append || at == Some(END));
            let (pos, count) =
                unsafe { exchange(&mut data, &slot.used, mode, pos, requested, span)? };
            if at.is_some() && !write && count == 0 && requested != 0 {
                return None;
            }
            (pos, count, false)
        };
        file.pos.set(pos + count);
        Some(Transfer {
            count,
            disk,
            pos: Some(pos + count),
        })
    }
}

impl NativeFiles {
    pub(crate) fn open(
        &self,
        name: &str,
        desired: u32,
        share: u32,
        disposition: u32,
        flags: u32,
    ) -> Option<(u64, bool)> {
        use handles::{CREATE_ALWAYS, CREATE_NEW, OPEN_EXISTING, TRUNCATE_EXISTING};
        if name.is_empty()
            || name.starts_with(r"\\.\")
            || share & !7 != 0
            || !(CREATE_NEW..=TRUNCATE_EXISTING).contains(&disposition)
            || flags & (FILE_FLAG_OVERLAPPED | FILE_FLAG_DELETE_ON_CLOSE) != 0
        {
            return None;
        }
        let (access, deny, write, append, _) = handles::access_mode(desired, share, flags);
        let (path, generation, mut mount, local, parent) = {
            let guard = self.0.read().unwrap();
            let table = guard.as_ref()?;
            let path = paths::key(paths::full(&table.cwd, name).ok()?);
            if path.contains(['*', '?', '"', '<', '>', '|'])
                || path == r"c:\game.exe"
                || table.mount.as_ref().is_some_and(|m| m.is_exe(&path))
                || table.blocked.contains(&path)
                || table.index.as_ref().is_some_and(|i| i.covers(&path))
                || table.directories.contains(&path)
            {
                return None;
            }
            let (dir, _) = path.rsplit_once('\\')?;
            let parent = table.directories.contains(dir);
            let local = table.temporary.contains_key(&path);
            (path, table.used.clone(), table.mount.clone(), local, parent)
        };
        // Lookup can touch the host filesystem. Recheck both the publication
        // and the virtual namespace before committing the result.
        let mut lookup = |p: &str| {
            mount
                .as_mut()
                .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?
                .open(p)
        };
        let entry = if local {
            None
        } else {
            match lookup(&path) {
                Ok(entry) if !entry.directory && desired & WRITE_ACCESS == 0 => Some(entry),
                Err(e)
                    if e.kind() == io::ErrorKind::NotFound
                        && !matches!(disposition, OPEN_EXISTING | TRUNCATE_EXISTING)
                        && (parent
                            || lookup(path.rsplit_once('\\')?.0).is_ok_and(|e| e.directory)) =>
                {
                    None
                }
                _ => return None,
            }
        };
        let mut guard = self.0.write().unwrap();
        let table = guard.as_mut()?;
        if !Arc::ptr_eq(&generation, &table.used) {
            return None;
        }
        let entry = entry.filter(|_| !table.temporary.contains_key(&path));
        let exists = entry.is_some() || table.temporary.contains_key(&path);
        let truncate = exists && matches!(disposition, CREATE_ALWAYS | TRUNCATE_EXISTING);
        if (exists && disposition == CREATE_NEW)
            || (truncate && !write)
            || (!exists
                && (flags & SETTABLE != 0
                    || table.temporary.len() >= MAX_TEMP_FILES
                    || table.index.is_some()))
            || (truncate && table.index.is_some())
        {
            return None;
        }
        if table
            .slots
            .values()
            .any(|h| (h.deny & access != 0 || deny & h.access != 0) && h.path == path)
        {
            return None;
        }
        let id = (0x1000..0x1400)
            .find(|i| !table.slots.contains_key(i) && !table.reserved.contains(i))?;
        let data = if let Some(entry) = entry {
            Data::Installed(entry)
        } else {
            let data = table.temporary.entry(path.clone()).or_default();
            if truncate {
                let mut bytes = data.try_lock().ok()?;
                table.used.fetch_sub(bytes.len(), Relaxed);
                bytes.empty();
            }
            Data::Temp(path.clone())
        };
        table.insert(
            id,
            OpenFile {
                data,
                path,
                pos: Cell::new(0),
                access,
                deny,
                append,
                delete_on_close: false,
            },
        );
        Some((id, exists))
    }
}

pub(crate) static FAST_STDIO: std::sync::LazyLock<bool> =
    std::sync::LazyLock::new(|| std::env::var_os("BLACK_FAST_STDIO").is_none_or(|v| v != "0"));

// The dispatcher keeps the descriptor and the FILE alias. During a flight,
// only this cursor owns the buffering state. Duplicate descriptors, pending
// deletes, temporary files and byte-range locks stay in the dispatcher.
struct Reader {
    stream: Stream<Box<OpenFile>>,
    buf: Vec<u8>,
}
impl Reader {
    fn take(s: &mut Stream) -> Option<Self> {
        if Rc::strong_count(&s.file) != 2
            || s.access != READ
            || s.file.access & READ == 0
            || s.file.delete_on_close
            || s.writing
        {
            return None;
        }
        let Data::Installed(entry) = &s.file.data else {
            return None;
        };
        if entry.directory {
            return None;
        }
        let file = Box::new(OpenFile {
            data: Data::Installed(entry.clone()),
            pos: s.file.pos.clone(),
            path: s.file.path.clone(),
            access: s.file.access,
            deny: s.file.deny,
            append: s.file.append,
            delete_on_close: false,
        });
        Some(Self {
            stream: Stream {
                fd: s.fd,
                file,
                handle: s.handle,
                eof: s.eof,
                writing: false,
                text_end: s.text_end,
                pushback: std::mem::take(&mut s.pushback),
                access: s.access,
                append: s.append,
                failed: s.failed,
                cache: std::mem::take(&mut s.cache),
                binary: s.binary,
            },
            buf: vec![],
        })
    }
    fn restore(self, s: &mut Stream) {
        let r = self.stream;
        s.file.pos.set(r.file.pos.get());
        s.eof = r.eof;
        s.text_end = r.text_end;
        s.pushback = r.pushback;
        s.failed = r.failed;
        s.cache = r.cache;
    }
}

impl NativeFiles {
    fn reader(&self, id: u64) -> Option<Arc<Mutex<Option<Reader>>>> {
        self.0.read().unwrap().as_ref()?.streams.get(&id).cloned()
    }
    pub(crate) fn stream_status(&self, id: u64, error: bool) -> Option<u64> {
        let reader = self.reader(id)?;
        let guard = reader.lock().unwrap();
        let s = &guard.as_ref()?.stream;
        Some(u64::from(if error { s.failed } else { s.eof }))
    }
    pub(crate) fn stream_position(
        &self,
        id: u64,
        delta: Option<(i64, u32)>,
        wide: bool,
    ) -> Option<u64> {
        let reader = self.reader(id)?;
        let mut guard = reader.lock().unwrap();
        let s = &mut guard.as_mut()?.stream;
        if let Some((offset, origin)) = delta {
            let base = match origin {
                0 => 0,
                1 => s.position(),
                2 => s.file.data.size(&[], &Temporary::default()),
                _ => return None,
            };
            s.reposition(seek(base, offset)?);
            Some(0)
        } else {
            let pos = s.position();
            (wide || pos <= i32::MAX as usize).then_some(pos as u64)
        }
    }

    // SAFETY: the caller pins and validates the destination and errno slots.
    // Do not borrow guest pages as an exclusive Rust slice.
    pub(crate) unsafe fn read_stream(
        &self,
        id: u64,
        dst: *mut u8,
        n: usize,
        line: bool,
        errno: *mut u8,
    ) -> Option<std::result::Result<usize, ()>> {
        if n > MAX_IO {
            return None;
        }
        let reader = self.reader(id)?;
        let mut guard = reader.lock().unwrap();
        let Reader { stream, buf } = guard.as_mut()?;
        let mut tmp = Vec::new();
        let scratch = if n <= 65536 { buf } else { &mut tmp };
        scratch.resize(n, 0);
        let count = match stream.read_buffered(
            &[],
            &Temporary::default(),
            scratch,
            line,
            &locks::Locks::default(),
            false,
        ) {
            Ok(count) => count,
            Err(e) => {
                stream.failed = true;
                let code = if e.kind() == io::ErrorKind::PermissionDenied {
                    13
                } else {
                    5
                };
                unsafe { errno.cast::<u32>().write_unaligned(code) };
                return Some(Err(()));
            }
        };
        unsafe {
            std::ptr::copy_nonoverlapping(scratch.as_ptr(), dst, count);
            if line && (count != 0 || n == 0) {
                dst.add(count).write(0);
            }
        }
        Some(Ok(count))
    }
}
