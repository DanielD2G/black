use super::super::content::{Laid, Ready};
use super::*;
use crate::vm::{fast::Context, gate::Gate};
use std::{fs::File, os::unix::fs::FileExt, sync::Arc};

// No handle-table reference survives dispatch. In particular, a pathname and
// a recycled Win32 handle are not sufficient to identify an open file.
type Done = Box<dyn FnOnce(&mut System, &mut Image, &Cpu) -> Result<Option<u64>> + Send>;
pub(super) type Job = Box<dyn FnOnce() -> Done + Send>;

pub(crate) struct HostIo {
    file: Arc<File>,
    laid: Option<Arc<Laid>>,
    offset: usize,
    count: usize,
}

pub(crate) struct IoResult {
    file: Arc<File>,
    offset: usize,
    count: usize,
    /// Empty if the program already has the bytes.
    data: io::Result<Bytes>,
}

/// What a read brought, or where it lies already.
enum Bytes {
    Own(Vec<u8>),
    Ready(Ready),
}

impl std::ops::Deref for Bytes {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match self {
            Self::Own(bytes) => bytes,
            Self::Ready(bytes) => bytes,
        }
    }
}

impl HostIo {
    fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.file, &other.file)
            && (self.offset, self.count) == (other.offset, other.count)
    }

    pub(crate) fn run(self) -> IoResult {
        let ready = self.laid.and_then(|l| l.whole(self.offset, self.count));
        let data = ready.map_or_else(
            || {
                let mut buf = vec![0; self.count];
                let read = self.file.read_exact_at(&mut buf, self.offset as u64);
                read.map(|()| Bytes::Own(buf))
            },
            |ready| Ok(Bytes::Ready(ready)),
        );
        IoResult {
            file: self.file,
            offset: self.offset,
            count: self.count,
            data,
        }
    }
}

/// A read with more bytes than are worth keeping until the world lock is back. They
/// go to the memory of the program as they come.
pub(super) struct LongRead {
    pub(super) entry: Entry,
    pub(super) offset: usize,
    pub(super) count: usize,
    pub(super) to: u64,
    pub(super) evictions: u32,
}

impl LongRead {
    const PIECE: usize = 1 << 20;
    const AHEAD: usize = 8 << 20;

    pub(super) fn fits(&self, image: &Image) -> bool {
        self.count > MAX_IO && Context::view(image).write(self.to, self.count).is_some()
    }

    /// None if the memory changed so that only the dispatcher can write there.
    pub(super) fn run(&self, gate: &Gate) -> Option<io::Result<()>> {
        let (mut done, mut ahead) = (0, 0);
        while done < self.count {
            let next = (done + Self::AHEAD).min(self.count);
            self.entry.ahead(self.offset + ahead, next - ahead);
            ahead = next;
            let n = Self::PIECE.min(self.count - done);
            // Whoever changes the memory map waits for one piece at most.
            let (_inside, view) = gate.take_turn()?;
            if gate.evictions() != self.evictions {
                return None;
            }
            let to = view.write(self.to + done as u64, n)?;
            if let Err(e) = unsafe { self.entry.fill(self.offset + done, to, n, true) } {
                return Some(Err(e));
            }
            done += n;
        }
        Some(Ok(()))
    }
}

/// Reads that never wait for the disk.
pub(super) mod cached {
    use super::*;

    /// A bigger read takes so long that the thread that asks has better things to do.
    const LIMIT: usize = 256 << 10;

    pub(super) fn worth(count: usize) -> bool {
        count <= LIMIT && system::possible()
    }

    /// Whether the system had everything in memory and has copied it to `to`, an
    /// address that it checks.
    pub(super) fn read(io: &HostIo, to: usize) -> bool {
        let part = libc::iovec {
            iov_base: to as *mut libc::c_void,
            iov_len: io.count,
        };
        system::read(&io.file, &part, io.offset as i64) == io.count as isize
    }

    #[cfg(target_os = "android")]
    mod system {
        use super::*;
        use std::os::fd::AsRawFd;

        type Read = unsafe extern "C" fn(i32, *const libc::iovec, i32, i64, i32) -> isize;

        /// An app may make this call since the version whose library knows it.
        static READ: LazyLock<Option<Read>> = LazyLock::new(|| unsafe {
            let found = libc::dlsym(libc::RTLD_DEFAULT, c"preadv2".as_ptr());
            (!found.is_null()).then(|| std::mem::transmute::<*mut libc::c_void, Read>(found))
        });

        pub(super) fn possible() -> bool {
            READ.is_some()
        }

        pub(super) fn read(file: &File, part: &libc::iovec, offset: i64) -> isize {
            READ.map_or(-1, |read| unsafe {
                read(file.as_raw_fd(), part, 1, offset, libc::RWF_NOWAIT)
            })
        }
    }

    #[cfg(not(target_os = "android"))]
    mod system {
        use super::*;

        pub(super) fn possible() -> bool {
            #[cfg(test)]
            return IN_MEMORY.get().is_some();
            #[cfg(not(test))]
            false
        }

        #[cfg_attr(not(test), expect(unused_variables))]
        pub(super) fn read(file: &File, part: &libc::iovec, offset: i64) -> isize {
            #[cfg(test)]
            if IN_MEMORY.get() == Some(true) {
                use std::os::fd::AsRawFd;
                return unsafe {
                    libc::pread(file.as_raw_fd(), part.iov_base, part.iov_len, offset)
                };
            }
            -1
        }
    }

    #[cfg(all(test, not(target_os = "android")))]
    thread_local! {
        /// What the system of a test says about every file, if it can tell at all.
        pub(in super::super) static IN_MEMORY: Cell<Option<bool>> = const { Cell::new(None) };
    }
}

impl Handle {
    fn same_file(&self, file: &Arc<File>) -> bool {
        matches!(&self.data, Data::Installed(entry) if Arc::ptr_eq(file, &entry.reader()))
    }
}

impl IoResult {
    pub(super) fn matches(&self, h: &Handle, offset: usize, count: usize) -> bool {
        h.same_file(&self.file)
            && offset == self.offset
            && (self.data.is_err() || self.count == count)
    }

    pub(super) fn copy(self, dst: &mut [u8]) -> io::Result<()> {
        let data = self.data?;
        if !data.is_empty() {
            dst.copy_from_slice(&data);
        }
        Ok(())
    }

    pub(super) fn finish(
        self,
        op: &str,
        sys: &mut System,
        image: &mut Image,
        cpu: &Cpu,
    ) -> Result<Option<u64>> {
        let Some(h) = sys
            .files
            .handles
            .get(&cpu.gpr[1])
            .filter(|h| h.same_file(&self.file))
        else {
            return failure(image, 6, 0).map(Some);
        };
        // Re-dispatch the import on contention. Never repeat pread inside the
        // world lock, and never advance a cursor before guest validation.
        let ov = overlapped(op, image, cpu)?;
        let pos = if ov == 0 {
            h.pos.get()
        } else {
            image.read64(ov + completion::layout().offset)? as usize
        };
        if pos != self.offset {
            return Ok(None);
        }
        sys.read_file(op, cpu, image, Some(self)).map(Some)
    }
}

/// Where a read keeps its position and its state, or 0.
fn overlapped(op: &str, image: &Image, cpu: &Cpu) -> Result<u64> {
    if op == "ReadFileEx" {
        Ok(cpu.gpr[9])
    } else {
        image.read64(cpu.gpr[4] + 40)
    }
}

impl System {
    fn read_file(
        &mut self,
        op: &str,
        cpu: &Cpu,
        image: &mut Image,
        read: Option<IoResult>,
    ) -> Result<u64> {
        if op == "ReadFileEx" {
            self.transfer_ex(false, cpu, image, false, &[], read)
        } else {
            self.transfer_file(false, cpu, image, false, &[], read)
        }
    }

    /// The operations of the kernel that `file_job` or `long_read` knows.
    pub(crate) fn file_import(op: &str) -> bool {
        matches!(
            op,
            "CreateFileA"
                | "CreateFileW"
                | "ReadFile"
                | "ReadFileEx"
                | "GetFileSize"
                | "GetFileSizeEx"
                | "SetFilePointer"
                | "SetFilePointerEx"
                | "CreateFileMappingA"
                | "CreateFileMappingW"
                | "MapViewOfFile"
                | "MapViewOfFileEx"
        )
    }

    pub(crate) fn file_job(&self, op: &str, image: &Image, cpu: &Cpu) -> Result<Option<Job>> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        match op {
            "CreateFileA" | "CreateFileW" if a != 0 && d == 0 => {
                let name = string(image, a, op.ends_with('W'))?;
                if name.is_empty()
                    || name.starts_with(r"\\.\")
                    || name
                        .get(..8)
                        .is_some_and(|s| s.eq_ignore_ascii_case(r"\\?\HID#"))
                {
                    return Ok(None);
                }
                let Ok(path) = self.files.path(&name) else {
                    return Ok(None);
                };
                if path.contains(['*', '?', '"', '<', '>', '|'])
                    || self.local_input(&path).is_some()
                    || self.files.stored(&path)
                {
                    return Ok(None);
                }
                let disposition = image.read64(cpu.gpr[4] + 40)? as u32;
                let flags = image.read64(cpu.gpr[4] + 48)? as u32;
                if disposition != handles::OPEN_EXISTING {
                    self.files.note(&name);
                }
                let mut mount = self.files.mount.clone();
                #[cfg(target_os = "android")]
                let steam = self.steam.is_some() && crate::win::discovery::is_client(&path);
                Ok(Some(Box::new(move || {
                    let mut open = |p: &str| -> io::Result<Entry> {
                        #[cfg(target_os = "android")]
                        if steam && p == path {
                            return Entry::steam_client();
                        }
                        mount.as_mut().ok_or(io::ErrorKind::NotFound)?.open(p)
                    };
                    let entry = open(&path);
                    let parent = entry
                        .as_ref()
                        .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
                        && path
                            .rsplit_once('\\')
                            .is_some_and(|(dir, _)| open(dir).is_ok_and(|e| e.directory));
                    Box::new(move |sys, img, _| {
                        sys.install_file(
                            img,
                            path,
                            (b as u32, c as u32),
                            disposition,
                            flags,
                            Some((entry, parent)),
                        )
                        .map(Some)
                    })
                })))
            }
            "ReadFile" => Ok(self.host_io(image, cpu).map(|io| -> Job {
                Box::new(move || {
                    let result = io.run();
                    Box::new(move |sys, img, cpu| result.finish("ReadFile", sys, img, cpu))
                })
            })),
            "GetFileSize" | "GetFileSizeEx" | "SetFilePointer" | "SetFilePointerEx" => {
                let Some(h) = self.files.handles.get(&a) else {
                    return Ok(None);
                };
                let Data::Installed(entry) = &h.data else {
                    return Ok(None);
                };
                let file = entry.reader();
                let len = entry.size;
                let pos = h.pos.get();
                let ex = op.ends_with("Ex");
                let seek = op.starts_with("Set");
                let delta = if seek && !ex && c != 0 {
                    (get32(image, c)? as i64) << 32 | b as u32 as i64
                } else if ex {
                    b as i64
                } else {
                    b as i32 as i64
                };
                Ok(Some(Box::new(move || {
                    let result = if seek {
                        seek_position(pos, len, delta, d as u32, ex || c != 0)
                    } else {
                        Ok(len)
                    };
                    Box::new(move |sys, img, _| {
                        let Some(h) = sys.files.handles.get(&a).filter(|h| h.same_file(&file))
                        else {
                            return failure(img, 6, if ex { 0 } else { u32::MAX as u64 }).map(Some);
                        };
                        if seek && d as u32 == 1 && h.pos.get() != pos {
                            return Ok(None);
                        }
                        if seek {
                            h.set_position(img, result, ex, c).map(Some)
                        } else {
                            file_size(img, len, ex, b).map(Some)
                        }
                    })
                })))
            }
            "CreateFileMappingA" | "CreateFileMappingW" | "MapViewOfFile" | "MapViewOfFileEx" => {
                self.mapping_job(op, image, cpu)
            }
            _ => Ok(None),
        }
    }

    pub(crate) fn host_io(&self, image: &Image, cpu: &Cpu) -> Option<HostIo> {
        let (entry, io) = self.files.requested(image, cpu)?;
        entry.note(io.offset, io.count);
        Some(io)
    }

    /// Whether a call asks for more than `host_io` keeps.
    pub(crate) fn long(op: &str, cpu: &Cpu) -> bool {
        let [b, c, d] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let bytes = match op {
            "ReadFile" | "ReadFileEx" | "_read" => c & 0xffff_ffff,
            "fread" | "_fread_nolock" => b.saturating_mul(c),
            "fread_s" | "_fread_nolock_s" => c.saturating_mul(d),
            _ => 0,
        };
        bytes > MAX_IO as u64
    }

    /// Reads that much without the world lock.
    pub(crate) fn long_read(
        &self,
        op: &str,
        image: &Image,
        cpu: &Cpu,
        gate: &Arc<Gate>,
    ) -> Option<Job> {
        let op = match op {
            "ReadFile" => "ReadFile",
            "ReadFileEx" => {
                let h = self.files.handles.get(&cpu.gpr[1])?;
                let callback = image.read64(cpu.gpr[4].checked_add(40)?).ok()?;
                if !h.overlapped
                    || h.completion.is_some()
                    || cpu.gpr[9] == 0
                    || image.callable(callback).is_err()
                    || !self.sync.can_queue(image.tid)
                {
                    return None;
                }
                "ReadFileEx"
            }
            _ => return self.long_stream(op, image, cpu, gate),
        };
        let (entry, offset, count) = self.files.read_request(op, image, cpu)?;
        // LongRead writes directly into the destination before transfer()
        // runs. Check the whole request, including the trailing event, now.
        let ov = overlapped(op, image, cpu).ok()?;
        if ov != 0 {
            let layout = completion::layout();
            image.writable(ov, layout.size).ok()?;
            if op == "ReadFile" {
                let event = image.read_word(ov + layout.event).ok()? & !1;
                if event != 0 && !self.sync.is_event(event) {
                    return None;
                }
            }
        }
        let read = LongRead {
            entry: entry.clone(),
            offset,
            count,
            to: cpu.gpr[2],
            evictions: gate.evictions(),
        };
        if !read.fits(image) {
            return None;
        }
        let (file, gate) = (entry.reader(), gate.clone());
        Some(Box::new(move || {
            let read = read.run(&gate);
            Box::new(move |sys, img, cpu| {
                if let Some(data) = read {
                    let result = IoResult {
                        file,
                        offset,
                        count,
                        data: data.map(|()| Bytes::Own(Vec::new())),
                    };
                    return result.finish(op, sys, img, cpu);
                }
                let handle = sys.files.handles.get(&cpu.gpr[1]);
                if !handle.is_some_and(|h| h.same_file(&file)) {
                    return Ok(None);
                }
                sys.read_file(op, cpu, img, None).map(Some)
            })
        }))
    }
}

impl Local {
    fn requested(&self, image: &Image, cpu: &Cpu) -> Option<(&Entry, HostIo)> {
        let (entry, offset, count) = self.read_request("ReadFile", image, cpu)?;
        if count > MAX_IO {
            return None;
        }
        let read = HostIo {
            file: entry.reader(),
            laid: entry.laid(),
            offset,
            count,
        };
        Some((entry, read))
    }

    /// Where a read of an installed file begins and how much it gives.
    fn read_request(&self, op: &str, image: &Image, cpu: &Cpu) -> Option<(&Entry, usize, usize)> {
        let h = self.handles.get(&cpu.gpr[1])?;
        let Data::Installed(entry) = &h.data else {
            return None;
        };
        if h.access & READ == 0 || entry.directory {
            return None;
        }
        let ov = overlapped(op, image, cpu).ok()?;
        let offset = if ov != 0 {
            image
                .read64(ov.checked_add(completion::layout().offset)?)
                .ok()? as usize
        } else if h.overlapped || cpu.gpr[9] == 0 {
            return None;
        } else {
            h.pos.get()
        };
        let count = (cpu.gpr[8] as u32 as usize).min(entry.size.saturating_sub(offset));
        if count == 0
            || self
                .locks
                .blocked(h.data.key(&h.path), cpu.gpr[1], offset, count, false)
        {
            return None;
        }
        Some((entry, offset, count))
    }
}

use std::collections::VecDeque;
use std::sync::{Condvar, LazyLock, Mutex, MutexGuard, PoisonError};

/// Threads that read for the program. By default two read while one delivers.
pub(crate) static READERS: LazyLock<usize> = LazyLock::new(|| {
    let asked = std::env::var("BLACK_READ_THREADS").ok();
    asked
        .and_then(|n| n.parse().ok())
        .map_or(3, |n: usize| n.min(16))
});

/// Reads under way, for the threads that carry them out. Those see only owned
/// buffers and file descriptions here. Guest memory, completion ports and waits
/// change when a read is delivered, under the world lock.
#[derive(Default)]
pub(crate) struct Reads {
    traffic: Mutex<Traffic>,
    more: Condvar,
}

#[derive(Default)]
struct Traffic {
    waiting: VecDeque<(u64, HostIo)>,
    done: Vec<(u64, usize, IoResult)>,
    /// Someone is about to deliver whatever is done by then.
    delivering: bool,
    closed: bool,
}

impl Reads {
    const DEPTH: usize = 64;

    fn traffic(&self) -> MutexGuard<'_, Traffic> {
        self.traffic.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn submit(&self, token: u64, read: HostIo) -> bool {
        let mut traffic = self.traffic();
        if traffic.waiting.len() >= Self::DEPTH {
            return false;
        }
        traffic.waiting.push_back((token, read));
        drop(traffic);
        self.more.notify_one();
        true
    }

    /// Reads until something is done that nobody is about to deliver, which is up
    /// to the caller then. Returns false when there is nothing left to do here.
    pub(crate) fn work(&self) -> bool {
        let mut traffic = self.traffic();
        loop {
            traffic = self
                .more
                .wait_while(traffic, |t| t.waiting.is_empty() && !t.closed)
                .unwrap_or_else(PoisonError::into_inner);
            if traffic.closed {
                return false;
            }
            let (token, read) = traffic.waiting.pop_front().unwrap();
            drop(traffic);
            let count = read.count;
            let result = read.run();
            traffic = self.traffic();
            traffic.done.push((token, count, result));
            if !std::mem::replace(&mut traffic.delivering, true) {
                return true;
            }
        }
    }

    /// Takes what is done. A read that ends after this needs another delivery.
    fn take(&self) -> Vec<(u64, usize, IoResult)> {
        let mut traffic = self.traffic();
        traffic.delivering = false;
        std::mem::take(&mut traffic.done)
    }

    fn close(&self) {
        let mut traffic = self.traffic();
        traffic.closed = true;
        traffic.waiting.clear();
        self.more.notify_all();
    }
}

#[derive(Default)]
struct Pool {
    reads: Arc<Reads>,
    served: bool,
    outstanding: usize,
    next: u64,
}

type ReadWait = (std::rc::Weak<Cell<Option<u32>>>, u64);

struct Pending {
    id: u64,
    tid: u32,
    ov: u64,
    buf: u64,
    port: completion::Association,
    outputs: Vec<ReadWait>,
}

impl Pending {
    fn finish(self, image: &mut Image, sync: &mut sync::Sync, mut status: u64, bytes: u32) {
        if completion::progress(image, self.ov, status, bytes.into()).is_err() {
            status = STATUS_ACCESS_VIOLATION;
        }
        for (wait, out) in self.outputs {
            if let Some(result) = wait.upgrade() {
                let error = if put32(image, out, bytes).is_ok() {
                    handles::io_error_code(status)
                } else {
                    998
                };
                result.set(Some(error));
                sync.wake = true;
            }
        }
        sync.wake |= self.port.finish_io(self.ov, status, bytes);
    }
}

#[derive(Default)]
pub(super) struct AsyncIo {
    pool: Option<Pool>,
    pending: BTreeMap<u64, Pending>,
}

impl AsyncIo {
    fn outstanding(&self) -> usize {
        self.pool.as_ref().map_or(0, |pool| pool.outstanding)
    }

    pub(super) fn cancel(
        &mut self,
        id: u64,
        ov: u64,
        tid: Option<u32>,
        image: &mut Image,
        sync: &mut sync::Sync,
    ) -> usize {
        let keys: Vec<_> = self
            .pending
            .iter()
            .filter_map(|(&key, p)| {
                (p.id == id && (ov == 0 || p.ov == ov) && tid.is_none_or(|t| p.tid == t))
                    .then_some(key)
            })
            .collect();
        for key in &keys {
            self.pending
                .remove(key)
                .unwrap()
                .finish(image, sync, STATUS_CANCELLED, 0);
        }
        keys.len()
    }

    pub(super) fn wait(&mut self, id: u64, ov: u64, out: u64) -> Option<Rc<Cell<Option<u32>>>> {
        let p = self
            .pending
            .values_mut()
            .find(|p| p.id == id && p.ov == ov)?;
        let result = Rc::new(Cell::new(None));
        p.outputs.retain(|(wait, _)| wait.strong_count() != 0);
        p.outputs.push((Rc::downgrade(&result), out));
        Some(result)
    }
}

impl System {
    pub(crate) fn pending_file_io(&self) -> bool {
        !self.files.io.pending.is_empty()
    }

    /// The queue of a program that just began to read this way. It has no thread
    /// yet to serve it.
    pub(crate) fn unserved_reads(&mut self) -> Option<Arc<Reads>> {
        let pool = self.files.io.pool.as_mut()?;
        (!std::mem::replace(&mut pool.served, true)).then(|| pool.reads.clone())
    }

    /// Lets the threads that read end. What is still under way stays undone.
    pub(crate) fn close_reads(&mut self) {
        if let Some(pool) = self.files.io.pool.take() {
            pool.reads.close();
        }
        self.files.io.pending.clear();
    }

    /// Completes the reads that are done. `sync.wake` tells whether a thread was
    /// waiting for one of them.
    pub(crate) fn poll_file_io(&mut self, image: &mut Image) -> Result<()> {
        let io = &mut self.files.io;
        let Some(pool) = &mut io.pool else {
            return Ok(());
        };
        for (token, count, result) in pool.reads.take() {
            pool.outstanding -= count;
            let Some(p) = io.pending.remove(&token) else {
                continue;
            };
            let mut bytes = 0;
            let status = if let Ok(dst) = image.writable(p.buf, count) {
                if result.copy(&mut image.mem[dst..dst + count]).is_ok() {
                    bytes = count as u32;
                    if let Some(load) = &mut self.load {
                        load.read(count);
                    }
                    0
                } else {
                    0xc0000185
                }
            } else {
                STATUS_ACCESS_VIOLATION
            };
            p.finish(image, &mut self.sync, status, bytes);
        }
        Ok(())
    }

    /// The read that a call asks for and the port that hears of its end, when others
    /// can carry it out. Reads with an event and those that may succeed at once end on
    /// the thread that asks for them, like those of any other file.
    fn overlapped_read(
        &mut self,
        image: &mut Image,
        cpu: &Cpu,
    ) -> Result<Option<(HostIo, completion::Association)>> {
        let local = self.files.resident();
        let Some(h) = local.handles.get(&cpu.gpr[1]).filter(|h| h.overlapped) else {
            return Ok(None);
        };
        let Some((_, read)) = local.requested(image, cpu) else {
            return Ok(None);
        };
        let ov = image.read64(cpu.gpr[4] + 40)?;
        let out = cpu.gpr[9];
        if image.writable(ov, completion::layout().size).is_err()
            || image.writable(cpu.gpr[2], read.count).is_err()
            || out != 0 && image.writable(out, 4).is_err()
            || image.read_word(ov + completion::layout().event)? != 0
            || h.completion(0).is_none_or(|(port, _)| !port.reserve())
        {
            return Ok(None);
        }
        let port = h.completion.clone().unwrap();
        let io = &self.files.io;
        let free = *READERS != 0
            && io.pending.len() < Reads::DEPTH
            && io.outstanding() + read.count <= MAX_IO;
        Ok(free.then_some((read, port)))
    }

    /// Begins a read of a program that does not wait for its end here. The thread that
    /// asks reads what is in memory already, for which another one would only be late.
    pub(crate) fn submit_read(&mut self, image: &mut Image, cpu: &Cpu) -> Result<Option<Job>> {
        let Some((read, port)) = self.overlapped_read(image, cpu)? else {
            return Ok(None);
        };
        if let Some((entry, _)) = self.files.resident().requested(image, cpu) {
            entry.note(read.offset, read.count);
        }
        if !cached::worth(read.count) {
            let begun = self.queue_read(image, cpu, read, port)?;
            return Ok(begun.then(|| -> Job { Box::new(|| Box::new(|_, _, _| Ok(Some(0)))) }));
        }
        let at = image.writable(cpu.gpr[2], read.count)?;
        // Preparing a mutable slice also invalidates watched pages in its range.
        let to = image.mem[at..at + read.count].as_mut_ptr().addr();
        Ok(Some(Box::new(move || {
            let done = cached::read(&read, to);
            Box::new(move |sys, image, cpu| {
                // Other threads went on meanwhile. The call starts over if they
                // closed the file, say.
                let now = sys.overlapped_read(image, cpu)?;
                let Some((_, port)) = now.filter(|(now, _)| now.same(&read)) else {
                    return Ok(None);
                };
                let begun = if done {
                    sys.end_read(image, cpu, read.count, port)?
                } else {
                    sys.queue_read(image, cpu, read, port)?
                };
                Ok(begun.then_some(0))
            })
        })))
    }

    fn pending(cpu: &Cpu, image: &mut Image, port: completion::Association) -> Result<Pending> {
        let ov = image.read64(cpu.gpr[4] + 40)?;
        if cpu.gpr[9] != 0 {
            put32(image, cpu.gpr[9], 0)?;
        }
        completion::progress(image, ov, STATUS_PENDING, 0)?;
        set_error(image, 997)?;
        Ok(Pending {
            id: cpu.gpr[1],
            tid: image.tid,
            ov,
            buf: cpu.gpr[2],
            port,
            outputs: Vec::new(),
        })
    }

    /// Tells the program about a read that ended before its call did. The answer is
    /// that of any other read, which programs know better.
    fn end_read(
        &mut self,
        image: &mut Image,
        cpu: &Cpu,
        count: usize,
        port: completion::Association,
    ) -> Result<bool> {
        if !port.reserve_locks(1) {
            return Ok(false);
        }
        if let Some(load) = &mut self.load {
            load.read(count);
        }
        let read = Self::pending(cpu, image, port)?;
        read.finish(image, &mut self.sync, 0, count as u32);
        Ok(true)
    }

    /// Leaves a read to the threads for that.
    fn queue_read(
        &mut self,
        image: &mut Image,
        cpu: &Cpu,
        read: HostIo,
        port: completion::Association,
    ) -> Result<bool> {
        let count = read.count;
        let io = &mut self.files.io;
        let pool = io.pool.get_or_insert_default();
        if !port.reserve_locks(1) {
            return Ok(false);
        }
        let token = pool.next;
        if !pool.reads.submit(token, read) {
            port.release_read();
            return Ok(false);
        }
        pool.next = token.wrapping_add(1);
        pool.outstanding += count;
        io.pending.insert(token, Self::pending(cpu, image, port)?);
        Ok(true)
    }
}

#[test]
fn no_finished_read_is_left_without_a_delivery() {
    use std::time::Duration;
    // Threads that wait for more reads would keep a failed test from ending.
    struct End<'a>(&'a Reads);
    impl Drop for End<'_> {
        fn drop(&mut self) {
            self.0.close();
        }
    }
    let file = Arc::new(File::open(std::env::current_exe().unwrap()).unwrap());
    let reads = Reads::default();
    // Stands in for the world lock.
    let seen = Mutex::new(Vec::new());
    let all = Condvar::new();
    let mut asked = 0;
    std::thread::scope(|scope| {
        let _end = End(&reads);
        for _ in 0..3 {
            scope.spawn(|| {
                while reads.work() {
                    let mut seen = seen.lock().unwrap();
                    for (token, count, result) in reads.take() {
                        assert!(count == 16 && result.data.is_ok());
                        seen.push(token);
                    }
                    all.notify_all();
                }
            });
        }
        // A few at a time, since any later one would make up for one that is lost.
        for round in 0..4000 {
            for _ in 0..=round % 4 {
                let read = HostIo {
                    file: file.clone(),
                    laid: None,
                    offset: asked as usize,
                    count: 16,
                };
                assert!(reads.submit(asked, read));
                asked += 1;
            }
            let missing = |seen: &mut Vec<u64>| (seen.len() as u64) < asked;
            let (seen, late) = all
                .wait_timeout_while(seen.lock().unwrap(), Duration::from_secs(20), missing)
                .unwrap();
            assert!(!late.timed_out(), "only {} of {asked} came", seen.len());
        }
    });
    let mut seen = seen.into_inner().unwrap();
    seen.sort_unstable();
    assert!(seen.into_iter().eq(0..asked));
    assert!(!reads.work());
}
