use super::*;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::sync::Arc;

#[cfg(test)]
mod tests;

const WINDOW_LIMIT: usize = crate::pe::MAX_WINDOWS;
const MAX_VIEWS: usize = 128;
const MAX_HANDLES: usize = 256;

const MAP_READ: u32 = 4;
const MAP_WRITE: u32 = 2;
const MAP_EXECUTE: u32 = 0x20;
const SEC_COMMIT: u32 = 0x0800_0000;

fn section_access(protection: u32) -> Option<u32> {
    match protection & !SEC_COMMIT {
        2 => Some(MAP_READ),
        4 => Some(MAP_READ | MAP_WRITE),
        0x20 => Some(MAP_READ | MAP_EXECUTE),
        0x40 => Some(MAP_READ | MAP_WRITE | MAP_EXECUTE),
        _ => None,
    }
}

fn map_access(flags: u32) -> Option<u32> {
    let access = match flags & !MAP_EXECUTE {
        MAP_READ => MAP_READ,
        MAP_WRITE => MAP_WRITE,
        6 | 0xf001f => MAP_READ | MAP_WRITE,
        _ => return None,
    };
    Some(access | (flags & MAP_EXECUTE))
}

enum Backing {
    File {
        path: String,
        file: Option<Arc<std::fs::File>>,
    },
    Pagefile(OwnedFd),
}

enum Prepared {
    Pagefile {
        size: u64,
        fd: Option<OwnedFd>,
    },
    File {
        section: Arc<Section>,
        offset: u64,
        len: u64,
        tail: io::Result<Vec<u8>>,
    },
}

struct Section {
    name: Option<String>,
    backing: Backing,
    access: u32,
    size: u64,
}

struct SectionHandle {
    section: Arc<Section>,
    access: u32,
}

impl SectionHandle {
    fn protection(&self, flags: u32) -> Option<u32> {
        let access = map_access(flags)?;
        let write = access & MAP_WRITE != 0;
        let required = if write { access & !MAP_READ } else { access };
        if required & !self.access != 0 {
            return None;
        }
        let mode = if write { 4 } else { 2 };
        Some(if access & MAP_EXECUTE != 0 {
            mode << 4
        } else {
            mode
        })
    }
}

struct View {
    section: Arc<Section>,
    offset: u64,
    len: u64,
    span: u64,
    protection: u32,
}

impl View {
    fn read(&self, start: u64, buf: &mut [u8], source: &[u8]) -> Result<()> {
        let Backing::File { file, .. } = &self.section.backing else {
            return Err("anonymous mapping range".into());
        };
        if start > self.span || buf.len() as u64 > self.span - start {
            return Err("file mapping range".into());
        }
        let offset = self.offset + start;
        let n = (self.len.saturating_sub(start) as usize).min(buf.len());
        if n != 0 {
            if let Some(file) = file {
                file.read_exact_at(&mut buf[..n], offset)
                    .map_err(|e| format!("file mapping read: {e}"))?;
            } else {
                let i = offset as usize;
                buf[..n].copy_from_slice(source.get(i..i + n).ok_or("missing mapped executable")?);
            }
        }
        buf[n..].fill(0);
        Ok(())
    }
}

// The fd survives CloseHandle while any view or other handle owns the section.
// All guest views use MAP_SHARED, including small views on 16 KiB hosts.
fn pagefile(size: u64) -> Option<OwnedFd> {
    #[cfg(target_os = "macos")]
    let raw = {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let name =
            std::ffi::CString::new(format!("/black-{:x}-{id:x}", std::process::id())).ok()?;
        let fd = unsafe {
            libc::shm_open(
                name.as_ptr(),
                libc::O_CREAT | libc::O_EXCL | libc::O_RDWR,
                0o600u32,
            )
        };
        if fd >= 0 {
            unsafe {
                libc::shm_unlink(name.as_ptr());
            }
        }
        fd
    };
    #[cfg(not(target_os = "macos"))]
    let raw = unsafe {
        libc::syscall(libc::SYS_memfd_create, c"black".as_ptr(), libc::MFD_CLOEXEC) as i32
    };
    if raw < 0 {
        return None;
    }
    let fd = unsafe { OwnedFd::from_raw_fd(raw) };
    let span = size.next_multiple_of(crate::pe::arena::page_size() as u64);
    (unsafe { libc::ftruncate(raw, span as _) } == 0).then_some(fd)
}

/// The bytes of a file in memory, for a view that only reads them.
fn snapshot(bytes: &[u8]) -> io::Result<std::fs::File> {
    #[cfg(target_os = "macos")]
    let mut file = {
        // The shared memory of macOS cannot be read as a file.
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("black-map-{}-{id}", std::process::id()));
        let file = std::fs::File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)?;
        std::fs::remove_file(path)?;
        file
    };
    #[cfg(not(target_os = "macos"))]
    let mut file = std::fs::File::from(pagefile(0).ok_or(io::ErrorKind::OutOfMemory)?);
    io::Write::write_all(&mut file, bytes)?;
    Ok(file)
}

impl View {
    fn install(
        &self,
        img: &mut Image,
        base: u64,
        source: &[u8],
        tail: Option<&[u8]>,
    ) -> Result<()> {
        let span = self.span as usize;
        let page = crate::pe::arena::page_size();
        let mut direct = 0;
        match &self.section.backing {
            Backing::Pagefile(fd) => {
                if !img.mem.map_file(
                    base as usize,
                    span,
                    fd.as_raw_fd(),
                    self.offset as usize,
                    Some(Arc::as_ptr(&self.section) as usize),
                    self.protection as u8,
                ) {
                    return Err("shared guest mapping failed".into());
                }
                return Ok(());
            }
            Backing::File {
                file: Some(file), ..
            } => {
                // A partial last page must not expose bytes past the requested
                // view, even if the file has more data.
                let prefix = self.len as usize / page * page;
                if prefix > 0
                    && img.mem.map_file(
                        base as usize,
                        prefix,
                        file.as_raw_fd(),
                        self.offset as usize,
                        None,
                        self.protection as u8,
                    )
                {
                    direct = prefix;
                }
            }
            _ => {}
        }
        if direct < span {
            let start = base + direct as u64;
            let p = img.mem.offset(start);
            img.protect_pages(start, base + self.span, 4);
            let dst = &mut img.mem[p..p + span - direct];
            let result = if let Some(bytes) = tail {
                // MAP_FIXED and page permissions are published with the arena
                // under the VM lock. The host read has already completed.
                if bytes.len() != dst.len() {
                    Err("failed direct mapping".into())
                } else {
                    dst.copy_from_slice(bytes);
                    Ok(())
                }
            } else {
                self.read(direct as u64, dst, source)
            };
            if let Err(err) = result {
                img.unmap_pages(base, self.span);
                return Err(err);
            }
            img.protect_pages(start, base + self.span, self.protection as u64);
        }
        Ok(())
    }
}

#[derive(Default)]
pub(in crate::win) struct Mappings {
    handles: BTreeMap<u64, SectionHandle>,
    views: BTreeMap<u64, View>,
    pagefile_span: u64,
}

impl Mappings {
    fn view(&self, addr: u64) -> Option<(u64, &View)> {
        let (&start, view) = self.views.range(..=addr).next_back()?;
        (addr - start < view.span).then_some((start, view))
    }

    pub(in crate::win) fn region(&self, addr: u64) -> Option<(u64, u64, u32)> {
        self.view(addr)
            .map(|(start, v)| (start, v.span, v.protection))
    }

    pub(in crate::win) fn overlaps(&self, addr: u64, len: u64) -> bool {
        self.views
            .range(..addr.saturating_add(len.max(1)))
            .next_back()
            .is_some_and(|(&start, v)| start + v.span > addr)
    }

    pub(in crate::win) fn contains(&self, addr: u64, len: u64) -> bool {
        self.view(addr)
            .is_some_and(|(start, v)| len <= v.span - (addr - start))
    }

    pub(in crate::win) fn owns(&self, id: u64) -> bool {
        self.handles.contains_key(&id)
    }

    fn named(&self, name: &str) -> Option<Arc<Section>> {
        self.handles
            .values()
            .map(|h| &h.section)
            .chain(self.views.values().map(|v| &v.section))
            .find(|s| s.name.as_deref() == Some(name))
            .cloned()
    }

    fn handle(&mut self, img: &mut Image, section: Arc<Section>, access: u32) -> Result<u64> {
        let Some(id) =
            (0x6000..0x6000 + MAX_HANDLES as u64).find(|id| !self.handles.contains_key(id))
        else {
            return failure(img, 4, 0);
        };
        let access = access & section.access;
        self.handles.insert(id, SectionHandle { section, access });
        Ok(id)
    }

    fn unmap(&mut self, img: &mut Image, base: u64) -> Option<Arc<Section>> {
        let view = self.views.remove(&base)?;
        if matches!(view.section.backing, Backing::Pagefile(_)) {
            self.pagefile_span -= view.span;
        }
        let in_view = |addr: u64| addr.wrapping_sub(base) < view.span;
        img.windows.retain(|w| !in_view(w.start));
        img.unmap_pages(base, view.span);
        Some(view.section)
    }
}

fn pair(high: u64, low: u64) -> u64 {
    (high << 32) | (low & 0xffff_ffff)
}

impl System {
    fn drop_section(&mut self, section: Arc<Section>) {
        if let Some(Section {
            backing: Backing::Pagefile(_),
            size,
            ..
        }) = Arc::into_inner(section)
        {
            self.private.release_section(size);
        }
    }

    pub(in crate::win) fn mapped_file_name(
        &self,
        img: &mut Image,
        cpu: &Cpu,
        wide: bool,
    ) -> Result<u64> {
        let [process, addr, out] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
        let cap = cpu.gpr[9] as u32 as usize;
        if cap != 0 && out == 0 {
            return failure(img, 87, 0);
        }
        if process != u64::MAX {
            return failure(img, 6, 0);
        }
        let path = if let Some((_, view)) = self.maps.view(addr) {
            let Backing::File { path, .. } = &view.section.backing else {
                return failure(img, 59, 0);
            };
            path
        } else if (img.base..img.gs).contains(&addr) {
            self.files.executable()
        } else if let Some(lib) = self.libraries.at(addr) {
            &lib.path
        } else {
            return failure(img, 59, 0);
        };
        if cap == 0 {
            return failure(img, 122, 0);
        }
        let Some(relative) = path
            .strip_prefix(r"C:\")
            .or_else(|| path.strip_prefix(r"c:\"))
        else {
            return failure(img, 1006, 0);
        };
        let units = r"\Device\HarddiskVolume1\"
            .encode_utf16()
            .chain(relative.encode_utf16());
        let len = units.clone().count();
        let n = len.min(cap - 1);
        let bytes = (n + 1) << wide as usize;
        let Ok(p) = img.writable(out, bytes) else {
            return failure(img, 998, 0);
        };
        let dst = &mut img.mem[p..p + bytes];
        let units = units.take(n).chain([0]);
        if wide {
            for (slot, unit) in dst.as_chunks_mut::<2>().0.iter_mut().zip(units) {
                *slot = unit.to_le_bytes();
            }
            // Wine reports the full UTF-16 length even when the W buffer truncates.
            if len >= cap {
                set_error(img, 122)?;
            }
            Ok(len as u64)
        } else {
            for (slot, unit) in dst.iter_mut().zip(units) {
                *slot = cp1252_encode(unit).unwrap_or(b'?');
            }
            Ok(len.min(cap) as u64)
        }
    }

    pub(super) fn mapping_job(
        &self,
        op: &str,
        img: &Image,
        cpu: &Cpu,
    ) -> Result<Option<host_io::Job>> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let sp = cpu.gpr[4];
        if op.starts_with("Create") {
            if a != u64::MAX || section_access(c as u32).is_none() {
                return Ok(None);
            }
            let Some(size) = pair(d, img.read64(sp + 40)?).checked_next_multiple_of(4096) else {
                return Ok(None);
            };
            if size == 0 || size > crate::win::memory::commit_limit() {
                return Ok(None);
            }
            let op = if op.ends_with('W') {
                "CreateFileMappingW"
            } else {
                "CreateFileMappingA"
            };
            return Ok(Some(Box::new(move || {
                let pending = Prepared::Pagefile {
                    size,
                    fd: pagefile(size),
                };
                Box::new(move |sys, img, cpu| {
                    sys.finish_mapping(op, cpu, img, &[], Some(pending))
                        .map(Some)
                })
            })));
        }
        let Some(handle) = self.maps.handles.get(&a) else {
            return Ok(None);
        };
        let section = handle.section.clone();
        let Backing::File { file: Some(_), .. } = &section.backing else {
            return Ok(None);
        };
        let offset = pair(c, d);
        if offset & 65535 != 0 || offset >= section.size || handle.protection(b as u32).is_none() {
            return Ok(None);
        }
        let count = img.read64(sp + 40)?;
        if count > section.size - offset {
            return Ok(None);
        }
        let len = if count == 0 {
            section.size - offset
        } else {
            count
        };
        let page = crate::pe::arena::page_size() as u64;
        let prefix = len / page * page;
        if prefix == len {
            return Ok(None);
        }
        let op = if op.ends_with("Ex") {
            "MapViewOfFileEx"
        } else {
            "MapViewOfFile"
        };
        Ok(Some(Box::new(move || {
            let Backing::File {
                file: Some(file), ..
            } = &section.backing
            else {
                unreachable!()
            };
            let mut buf = vec![0; (len.next_multiple_of(4096) - prefix) as usize];
            let tail = file
                .read_exact_at(&mut buf[..(len - prefix) as usize], offset + prefix)
                .map(|_| buf);
            let pending = Prepared::File {
                section,
                offset,
                len,
                tail,
            };
            Box::new(move |sys, img, cpu| {
                sys.finish_mapping(op, cpu, img, &[], Some(pending))
                    .map(Some)
            })
        })))
    }

    pub(in crate::win) fn mapping(
        &mut self,
        op: &str,
        cpu: &Cpu,
        image: &mut Image,
        source: &[u8],
    ) -> Result<u64> {
        self.finish_mapping(op, cpu, image, source, None)
    }

    fn finish_mapping(
        &mut self,
        op: &str,
        cpu: &Cpu,
        image: &mut Image,
        source: &[u8],
        prepared: Option<Prepared>,
    ) -> Result<u64> {
        let done = self.map_section(op, cpu, image, source, prepared)?;
        // A name that is not there is a normal answer.
        if done == 0 && !op.starts_with("Open") {
            let error = crate::win::memory::last_error(image)?;
            let (sections, views) = (self.maps.handles.len(), self.maps.views.len());
            self.private.complain(op, error, || {
                format!("mapping refused call={op} error={error} sections={sections} views={views}")
            });
        }
        Ok(done)
    }

    fn map_section(
        &mut self,
        op: &str,
        cpu: &Cpu,
        image: &mut Image,
        source: &[u8],
        prepared: Option<Prepared>,
    ) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let sp = cpu.gpr[4];
        match op {
            "CreateFileMappingA" | "CreateFileMappingW" => {
                let size = pair(d, image.read64(sp + 40)?);
                let ptr = image.read64(sp + 48)?;
                let Some(access) = section_access(c as u32) else {
                    return failure(image, 87, 0);
                };
                if a == u64::MAX && size == 0 {
                    return failure(image, 87, 0);
                }
                let name = if ptr != 0 {
                    let name = string(image, ptr, op.ends_with('W'))?;
                    if let Some(section) = self.maps.named(&name) {
                        set_error(image, 183)?;
                        return self.maps.handle(image, section, access);
                    }
                    (!name.is_empty()).then_some(name)
                } else {
                    None
                };
                if a == u64::MAX {
                    if self.maps.handles.len() >= MAX_HANDLES {
                        return failure(image, 4, 0);
                    }
                    let Some(size) = size.checked_next_multiple_of(4096) else {
                        return failure(image, 8, 0);
                    };
                    set_error(image, 0)?;
                    if !self.private.take_section(size) {
                        return failure(image, 1455, 0);
                    }
                    let fd = match prepared {
                        Some(Prepared::Pagefile { size: expected, fd }) if expected == size => fd,
                        Some(_) => None,
                        None => pagefile(size),
                    };
                    let Some(fd) = fd else {
                        self.private.release_section(size);
                        return failure(image, 8, 0);
                    };
                    let section = Arc::new(Section {
                        name,
                        backing: Backing::Pagefile(fd),
                        access,
                        size,
                    });
                    return self.maps.handle(image, section, access);
                }
                let Some(h) = self.files.handles.get(&a) else {
                    return failure(image, 6, 0);
                };
                if h.access & READ == 0 || c as u32 != 2 {
                    return failure(image, 5, 0);
                }
                let len = h.data.size(source, &self.files.files) as u64;
                if len == 0 {
                    return failure(image, 1006, 0);
                }
                if size > len {
                    return failure(image, 5, 0);
                }
                let (file, path) = match &h.data {
                    Data::Installed(entry) => match entry.map_file() {
                        Ok(file) => (Some(file), h.path.clone()),
                        Err(e) => return failure(image, io_error(&e), 0),
                    },
                    Data::Temp(path) => match snapshot(&self.files.files[path]) {
                        Ok(file) => (Some(Arc::new(file)), h.path.clone()),
                        Err(_) => return failure(image, 8, 0),
                    },
                    Data::Exe => (None, self.files.executable().to_owned()),
                    _ => return failure(image, 5, 0),
                };
                set_error(image, 0)?;
                self.maps.handle(
                    image,
                    Arc::new(Section {
                        name,
                        backing: Backing::File { path, file },
                        access: MAP_READ,
                        size: if size == 0 { len } else { size },
                    }),
                    MAP_READ,
                )
            }
            "OpenFileMappingA" | "OpenFileMappingW" => {
                if c == 0 {
                    return failure(image, 87, 0);
                }
                let name = string(image, c, op.ends_with('W'))?;
                let Some(section) = self.maps.named(&name) else {
                    return failure(image, 2, 0);
                };
                let Some(access) = map_access(a as u32) else {
                    return failure(image, 5, 0);
                };
                if access & !section.access != 0 {
                    return failure(image, 5, 0);
                }
                self.maps.handle(image, section, access)
            }
            "MapViewOfFile" | "MapViewOfFileEx" | "MapViewOfFile3" => {
                let count = image.read64(sp + 40)?;
                let (offset, hint, access) = if op == "MapViewOfFile3" {
                    if self
                        .startup
                        .process_handles
                        .get(&b)
                        .is_some_and(|access| access & 8 == 0)
                    {
                        return failure(image, 5, 0);
                    }
                    if !matches!(self.startup.process_handle(b), 0 | u64::MAX) {
                        return failure(image, 6, 0);
                    }
                    let flags = image.read64(sp + 48)? as u32;
                    if flags != 0 {
                        return failure(image, if flags & 0x20000000 != 0 { 1314 } else { 87 }, 0);
                    }
                    let Some(access) = section_access(image.read64(sp + 56)? as u32) else {
                        return failure(image, 87, 0);
                    };
                    (d, c, access)
                } else {
                    (
                        pair(c, d),
                        if op.ends_with("Ex") {
                            image.read64(sp + 48)?
                        } else {
                            0
                        },
                        b as u32,
                    )
                };
                let Some(handle) = self.maps.handles.get(&a) else {
                    return failure(image, 6, 0);
                };
                let Some(protection) = handle.protection(access) else {
                    return failure(image, 5, 0);
                };
                let section = handle.section.clone();
                if offset & 65535 != 0 || hint & 65535 != 0 {
                    return failure(image, 1132, 0);
                }
                if offset >= section.size || count > section.size - offset {
                    return failure(image, 87, 0);
                }
                let len = if count == 0 {
                    section.size - offset
                } else {
                    count
                };
                if self.maps.views.len() >= MAX_VIEWS
                    || len > image.jit_len() as u64
                    || hint > image.jit_len() as u64 - len
                {
                    return failure(image, 8, 0);
                }
                let span = len.next_multiple_of(4096);
                if image.windows.len() >= WINDOW_LIMIT
                    || (matches!(section.backing, Backing::Pagefile(_))
                        && span > crate::win::memory::commit_limit() - self.maps.pagefile_span)
                {
                    return failure(image, 8, 0);
                }
                let tail = match prepared {
                    Some(Prepared::File {
                        section: original,
                        offset: start,
                        len: bytes,
                        tail,
                    }) => {
                        if !Arc::ptr_eq(&section, &original) || offset != start || len != bytes {
                            return failure(image, 6, 0);
                        }
                        let Ok(tail) = tail else {
                            return failure(image, 8, 0);
                        };
                        Some(tail)
                    }
                    _ => None,
                };
                let hint = if op == "MapViewOfFile3" {
                    match self.extended_address(
                        image,
                        hint,
                        span,
                        image.read64(sp + 64)?,
                        image.read64(sp + 72)? as u32,
                        false,
                    ) {
                        Ok(p) => p,
                        Err(code) => return failure(image, code, 0),
                    }
                } else {
                    hint
                };
                let base = self.reserve_view(image, hint, span)?;
                if base == 0 {
                    return Ok(0);
                }
                let view = View {
                    section,
                    offset,
                    len,
                    span,
                    protection,
                };
                if view.install(image, base, source, tail.as_deref()).is_err() {
                    self.reservations.remove(&base);
                    return failure(image, 8, 0);
                }
                if matches!(view.section.backing, Backing::Pagefile(_)) {
                    self.maps.pagefile_span += span;
                }
                image.windows.push(crate::pe::Window {
                    start: base,
                    size: span,
                    offset: image.mem.offset(base),
                    protection: protection.into(),
                });
                self.maps.views.insert(base, view);
                Ok(base)
            }
            "UnmapViewOfFile" | "UnmapViewOfFileEx" => {
                if op.ends_with("Ex") && b as u32 != 0 {
                    return failure(image, 87, 0);
                }
                let Some(section) = self.maps.unmap(image, a) else {
                    return failure(image, 487, 0);
                };
                self.reservations.remove(&a);
                self.drop_section(section);
                Ok(1)
            }
            "FlushViewOfFile" => {
                if self.maps.contains(a, b) {
                    Ok(1)
                } else {
                    failure(image, 487, 0)
                }
            }
            "CloseHandle" => {
                let Some(handle) = self.maps.handles.remove(&a) else {
                    return failure(image, 6, 0);
                };
                self.drop_section(handle.section);
                Ok(1)
            }
            _ => unreachable!(),
        }
    }
}

#[cfg(test)]
impl Image {
    pub(crate) fn test_shared_views(&mut self, views: &[(u64, usize, usize, u64)]) {
        let size = views.iter().map(|&(_, off, n, _)| off + n).max().unwrap();
        let fd = pagefile(size as u64).unwrap();
        let section = views[0].0 as usize;
        for &(start, offset, len, protection) in views {
            assert!(self.mem.map_file(
                start as usize,
                len,
                fd.as_raw_fd(),
                offset,
                Some(section),
                protection as u8
            ));
            self.windows.push(crate::pe::Window {
                start,
                offset: self.mem.offset(start),
                size: len as u64,
                protection,
            });
        }
    }
}
