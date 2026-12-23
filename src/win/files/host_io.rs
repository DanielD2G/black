use super::*;
use std::{fs::File, os::unix::fs::FileExt, sync::Arc};

// No handle-table reference survives dispatch. In particular, a pathname and
// a recycled Win32 handle are not sufficient to identify an open file.
type Done = Box<dyn FnOnce(&mut System, &mut Image, &Cpu) -> Result<Option<u64>> + Send>;
pub(super) type Job = Box<dyn FnOnce() -> Done + Send>;

pub(crate) struct HostIo {
    file: Arc<File>,
    offset: usize,
    count: usize,
}

pub(crate) struct IoResult {
    file: Arc<File>,
    offset: usize,
    data: io::Result<Vec<u8>>,
}

impl HostIo {
    pub(crate) fn run(self) -> IoResult {
        let mut buf = vec![0; self.count];
        let data = self
            .file
            .read_exact_at(&mut buf, self.offset as u64)
            .map(|_| buf);
        IoResult {
            file: self.file,
            offset: self.offset,
            data,
        }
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
            && self.data.as_ref().map_or(true, |v| v.len() == count)
    }

    pub(super) fn copy(self, dst: &mut [u8]) -> io::Result<()> {
        dst.copy_from_slice(&self.data?);
        Ok(())
    }

    pub(super) fn finish(
        self,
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
        let ov = image.read64(cpu.gpr[4] + 40)?;
        let pos = if ov == 0 {
            h.pos.get()
        } else {
            image.read64(ov + 16)? as usize
        };
        if pos != self.offset {
            return Ok(None);
        }
        sys.transfer_file(false, cpu, image, false, &[], Some(self))
            .map(Some)
    }
}

impl System {
    pub(crate) fn file_job(&self, op: &str, image: &Image, cpu: &Cpu) -> Result<Option<Job>> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        match op {
            "CreateFileA" | "CreateFileW" if a != 0 => {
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
                let steam = self.steam.is_some()
                    && path == r"c:\program files (x86)\steam\steamclient64.dll";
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
                    Box::new(move |sys, img, cpu| result.finish(sys, img, cpu))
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
        self.files.read_request(image, cpu)
    }
}

impl Local {
    fn read_request(&self, image: &Image, cpu: &Cpu) -> Option<HostIo> {
        let h = self.handles.get(&cpu.gpr[1])?;
        let Data::Installed(entry) = &h.data else {
            return None;
        };
        if h.access & READ == 0 || entry.directory {
            return None;
        }
        let ov = image.read64(cpu.gpr[4].checked_add(40)?).ok()?;
        let offset = if ov != 0 {
            image.read64(ov.checked_add(16)?).ok()? as usize
        } else if h.overlapped || cpu.gpr[9] == 0 {
            return None;
        } else {
            h.pos.get()
        };
        let count = (cpu.gpr[8] as u32 as usize).min(entry.size.saturating_sub(offset));
        if count == 0
            || count > MAX_IO
            || self
                .locks
                .blocked(h.data.key(&h.path), cpu.gpr[1], offset, count, false)
        {
            return None;
        }
        Some(HostIo {
            file: entry.reader(),
            offset,
            count,
        })
    }
}

use std::sync::{Mutex, Weak, mpsc};
use std::thread;

type Work = Box<dyn FnOnce() + Send>;
type Waiters = Arc<Mutex<Vec<Weak<sync::Parker>>>>;

// Workers only see owned buffers and file descriptions. Guest memory,
// completion ports and event objects stay on the dispatch side.
struct Pool {
    tx: mpsc::SyncSender<Work>,
    done: mpsc::Sender<(u64, usize, IoResult)>,
    rx: mpsc::Receiver<(u64, usize, IoResult)>,
    outstanding: usize,
    next: u64,
}

impl Pool {
    fn new() -> Option<Self> {
        let (tx, reads) = mpsc::sync_channel::<Work>(64);
        let reads = Arc::new(Mutex::new(reads));
        let (done, rx) = mpsc::channel();
        for i in 0..2 {
            let reads = reads.clone();
            thread::Builder::new()
                .name(format!("black-io-{i}"))
                .spawn(move || {
                    loop {
                        let Ok(job) = reads.lock().unwrap().recv() else {
                            break;
                        };
                        job();
                    }
                })
                .ok()?;
        }
        Some(Self {
            tx,
            done,
            rx,
            outstanding: 0,
            next: 0,
        })
    }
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
        if image.put64(self.ov + 8, bytes.into()).is_err() || image.put64(self.ov, status).is_err()
        {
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
    waiters: Waiters,
}

impl AsyncIo {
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
    pub(crate) fn file_waiter(&self, parker: &Arc<sync::Parker>) {
        if !self.pending_file_io() {
            return;
        }
        let mut list = self.files.io.waiters.lock().unwrap();
        let weak = Arc::downgrade(parker);
        if !list.iter().any(|w| w.ptr_eq(&weak)) {
            list.push(weak);
        }
    }

    pub(crate) fn pending_file_io(&self) -> bool {
        !self.files.io.pending.is_empty()
    }

    pub(crate) fn poll_file_io(&mut self, image: &mut Image) -> Result<()> {
        let io = &mut self.files.io;
        let Some(pool) = &mut io.pool else {
            return Ok(());
        };
        while let Ok((token, count, result)) = pool.rx.try_recv() {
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

    pub(crate) fn submit_read(&mut self, image: &mut Image, cpu: &Cpu) -> Result<Option<Job>> {
        let id = cpu.gpr[1];
        // Drain cancelled jobs too, which no longer have a pending request
        // but still own their buffer quota until the worker has returned.
        if self.files.io.pool.is_some() && !self.pending_file_io() {
            self.poll_file_io(image)?;
        }
        let local = self.files.resident();
        let Some(h) = local.handles.get(&id).filter(|h| h.overlapped) else {
            return Ok(None);
        };
        let Some(read) = local.read_request(image, cpu) else {
            return Ok(None);
        };
        let ov = image.read64(cpu.gpr[4] + 40)?;
        let buf = cpu.gpr[2];
        let out = cpu.gpr[9];
        if image.writable(ov, 32).is_err()
            || image.writable(buf, read.count).is_err()
            || out != 0 && image.writable(out, 4).is_err()
        {
            return Ok(None);
        }
        let event = image.read64(ov + 24)?;
        let port = if event == 0 && h.completion(0).is_some() {
            h.completion.clone()
        } else {
            None
        };
        let io = &mut self.files.io;
        if io.pool.is_none() {
            io.pool = Pool::new();
        }
        let Some(pool) = &mut io.pool else {
            return Ok(None);
        };
        let Some(port) = port else {
            // Inline event and skip-on-success requests finish on the
            // original guest pthread, outside the VM lock.
            let tx = pool.tx.clone();
            return Ok(Some(Box::new(move || {
                let (done, rx) = mpsc::sync_channel(1);
                let work: Work = Box::new(move || {
                    let _ = done.send(read.run());
                });
                if let Err(e) = tx.send(work) {
                    (e.0)();
                }
                let result = rx.recv();
                Box::new(move |sys, img, cpu| {
                    result
                        .map_err(|_| "file worker stopped")?
                        .finish(sys, img, cpu)
                })
            })));
        };
        let count = read.count;
        if pool.outstanding + count > MAX_IO || io.pending.len() >= 64 || !port.reserve_locks(1) {
            return Ok(None);
        }
        let token = pool.next;
        let done = pool.done.clone();
        let waiters = io.waiters.clone();
        let work: Work = Box::new(move || {
            if done.send((token, count, read.run())).is_ok() {
                for parker in waiters
                    .lock()
                    .unwrap()
                    .drain(..)
                    .filter_map(|w| w.upgrade())
                {
                    parker.notify();
                }
            }
        });
        if pool.tx.try_send(work).is_err() {
            port.release_read();
            return Ok(None);
        }
        pool.next = token.wrapping_add(1);
        pool.outstanding += count;
        io.pending.insert(
            token,
            Pending {
                id,
                tid: image.tid,
                ov,
                buf,
                port,
                outputs: Vec::new(),
            },
        );
        if out != 0 {
            put32(image, out, 0)?;
        }
        image.put64(ov + 8, 0)?;
        image.put64(ov, STATUS_PENDING)?;
        set_error(image, 997)?;
        Ok(Some(Box::new(|| Box::new(|_, _, _| Ok(Some(0))))))
    }
}
