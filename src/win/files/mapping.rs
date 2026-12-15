use super::*;
use std::os::unix::fs::FileExt;
use std::rc::Rc;

#[cfg(test)]
mod tests;

const SLOTS: usize = 12;
const CHUNK: u64 = 64 << 10;
// Keep one page in common so unaligned SIMD loads fit a single guard window.
const SLOT_BYTES: usize = CHUNK as usize + 4096;
const WINDOW_LIMIT: usize = crate::pe::MAX_WINDOWS;
const MAX_VIEWS: usize = 128;
const MAX_HANDLES: usize = 256;
const MAX_VIEW_BYTES: u64 = 1 << 40;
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
        file: Option<std::fs::File>,
    },
    Pagefile(usize),
}

struct Section {
    name: Option<String>,
    backing: Backing,
    access: u32,
    size: u64,
}

struct SectionHandle {
    section: Rc<Section>,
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
    section: Rc<Section>,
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

struct Slot {
    start: Option<u64>,
    offset: usize,
}

#[derive(Default)]
pub(in crate::win) struct Mappings {
    handles: BTreeMap<u64, SectionHandle>,
    views: BTreeMap<u64, View>,
    pagefile_span: u64,
    slots: Vec<Slot>,
    next: usize,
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

    pub(in crate::win) fn comparing(&self, a: u64, b: u64) -> bool {
        !self.views.is_empty() && (self.view(a).is_some() || self.view(b).is_some())
    }

    fn slice<'a>(
        &self,
        img: &'a Image,
        ptr: u64,
        out: &'a mut [u8],
        source: &[u8],
    ) -> Result<&'a [u8]> {
        if let Some((base, view)) = self.view(ptr)
            && matches!(view.section.backing, Backing::File { .. })
        {
            view.read(ptr - base, out, source)?;
            Ok(out)
        } else {
            let p = img.offset(ptr, out.len())?;
            Ok(&img.mem[p..p + out.len()])
        }
    }

    pub(in crate::win) fn compare(
        &self,
        img: &Image,
        a: u64,
        b: u64,
        len: u64,
        source: &[u8],
    ) -> Result<u64> {
        if len > MAX_IO as u64 {
            return Err("file mapping comparison budget".into());
        }
        let mut left = [0u8; 8192];
        let mut right = [0u8; 8192];
        for delta in (0..len).step_by(left.len()) {
            let n = ((len - delta) as usize).min(left.len());
            let l = self.slice(
                img,
                a.checked_add(delta).ok_or("comparison overflow")?,
                &mut left[..n],
                source,
            )?;
            let r = self.slice(
                img,
                b.checked_add(delta).ok_or("comparison overflow")?,
                &mut right[..n],
                source,
            )?;
            if l != r {
                let i = l.iter().zip(r).position(|(x, y)| x != y).unwrap();
                return Ok((l[i] as i32 - r[i] as i32) as u32 as u64);
            }
        }
        Ok(0)
    }

    pub(in crate::win) fn owns(&self, id: u64) -> bool {
        self.handles.contains_key(&id)
    }

    fn named(&self, name: &str) -> Option<Rc<Section>> {
        self.handles
            .values()
            .map(|h| &h.section)
            .chain(self.views.values().map(|v| &v.section))
            .find(|s| s.name.as_deref() == Some(name))
            .cloned()
    }

    fn handle(&mut self, img: &mut Image, section: Rc<Section>, access: u32) -> Result<u64> {
        let Some(id) =
            (0x6000..0x6000 + MAX_HANDLES as u64).find(|id| !self.handles.contains_key(id))
        else {
            return failure(img, 4, 0);
        };
        let access = access & section.access;
        self.handles.insert(id, SectionHandle { section, access });
        Ok(id)
    }

    fn slot(&mut self, img: &mut Image) -> Result<usize> {
        let active = self.slots.iter().any(|s| s.start.is_some());
        if img.windows.len() < WINDOW_LIMIT - 4 || !active && img.windows.len() < WINDOW_LIMIT {
            if let Some(i) = self.slots.iter().position(|s| s.start.is_none()) {
                return Ok(i);
            }
            if self.slots.len() < SLOTS {
                let offset = img.mem.len();
                img.mem
                    .try_reserve(SLOT_BYTES)
                    .map_err(|_| "mapping arena limit")?;
                img.mem.resize(offset + SLOT_BYTES, 0);
                self.slots.push(Slot {
                    start: None,
                    offset,
                });
                return Ok(self.slots.len() - 1);
            }
        }
        if !active {
            return Err("file mapping window budget".into());
        }
        loop {
            let i = self.next % self.slots.len();
            self.next = (i + 1) % self.slots.len();
            if let Some(addr) = self.slots[i].start.take() {
                let w = img
                    .windows
                    .iter()
                    .position(|w| w.start == addr && w.offset == self.slots[i].offset)
                    .ok_or("lost mapping window")?;
                img.windows.swap_remove(w);
                return Ok(i);
            }
        }
    }

    fn unmap(&mut self, img: &mut Image, base: u64) -> Option<Rc<Section>> {
        let view = self.views.remove(&base)?;
        if matches!(view.section.backing, Backing::Pagefile(_)) {
            self.pagefile_span -= view.span;
        }
        let in_view = |addr: u64| addr.wrapping_sub(base) < view.span;
        img.windows.retain(|w| !in_view(w.start));
        for slot in &mut self.slots {
            if slot.start.is_some_and(in_view) {
                slot.start = None;
            }
        }
        Some(view.section)
    }
}

fn pair(high: u64, low: u64) -> u64 {
    (high << 32) | (low & 0xffff_ffff)
}

impl System {
    fn drop_section(&mut self, image: &mut Image, section: Rc<Section>) {
        if let Some(Section {
            backing: Backing::Pagefile(offset),
            size,
            ..
        }) = Rc::into_inner(section)
        {
            self.private.release_section(image, offset, size);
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

    pub(crate) fn page_in(&mut self, img: &mut Image, fault: u64, source: &[u8]) -> Result<bool> {
        let Some((base, view)) = self.maps.view(fault) else {
            return Ok(false);
        };
        if matches!(view.section.backing, Backing::Pagefile(_)) {
            return Ok(false);
        }
        let delta = (fault - base) & !(CHUNK - 1);
        let addr = base + delta;
        if self.maps.slots.iter().any(|s| s.start == Some(addr)) {
            return Ok(false);
        }
        let n = (view.span - delta).min(SLOT_BYTES as u64) as usize;
        let i = self.maps.slot(img)?;
        let slot = &mut self.maps.slots[i];
        let offset = slot.offset;
        self.maps.views[&base].read(delta, &mut img.mem[offset..offset + n], source)?;
        slot.start = Some(addr);
        img.windows.push(crate::pe::Window {
            start: addr,
            size: n as u64,
            offset,
            protection: 2,
        });
        Ok(true)
    }

    pub(crate) fn copy_mapped(
        &self,
        img: &mut Image,
        ptr: u64,
        dest: usize,
        n: usize,
        source: &[u8],
    ) -> Result<()> {
        let (base, view) = self
            .maps
            .view(ptr)
            .ok_or_else(|| format!("guest memory {ptr:#x} ({n} bytes)"))?;
        view.read(ptr - base, &mut img.mem[dest..dest + n], source)
    }

    pub(in crate::win) fn mapping(
        &mut self,
        op: &str,
        cpu: &Cpu,
        image: &mut Image,
        source: &[u8],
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
                    let Some(offset) = self.private.take_section(image, size) else {
                        return failure(image, 8, 0);
                    };
                    let section = Rc::new(Section {
                        name,
                        backing: Backing::Pagefile(offset),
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
                    Data::Exe => (None, self.files.executable().to_owned()),
                    _ => return failure(image, 5, 0),
                };
                set_error(image, 0)?;
                self.maps.handle(
                    image,
                    Rc::new(Section {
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
            "MapViewOfFile" | "MapViewOfFileEx" => {
                let offset = pair(c, d);
                let count = image.read64(sp + 40)?;
                let hint = if op.ends_with("Ex") {
                    image.read64(sp + 48)?
                } else {
                    0
                };
                let Some(handle) = self.maps.handles.get(&a) else {
                    return failure(image, 6, 0);
                };
                let Some(protection) = handle.protection(b as u32) else {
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
                    || len > MAX_VIEW_BYTES
                    || hint > 0x7fff_ffff_0000 - len
                {
                    return failure(image, 8, 0);
                }
                let span = len.next_multiple_of(4096);
                // Each alias has a separate dispatch guard per 64 KiB, even for shared pages.
                if matches!(section.backing, Backing::Pagefile(_))
                    && (image.windows.len() >= WINDOW_LIMIT
                        || span > crate::win::memory::COMMIT_LIMIT - self.maps.pagefile_span)
                {
                    return failure(image, 8, 0);
                }
                let base = self.reserve_view(image, hint, span)?;
                if base == 0 {
                    return Ok(0);
                }
                if base > 0x7fff_ffff_0000 - span {
                    self.reservations.remove(&base);
                    return failure(image, 8, 0);
                }
                if let Backing::Pagefile(p) = &section.backing {
                    image.windows.push(crate::pe::Window {
                        start: base,
                        size: span,
                        offset: *p + offset as usize,
                        protection: protection.into(),
                    });
                    self.maps.pagefile_span += span;
                }
                self.maps.views.insert(
                    base,
                    View {
                        section,
                        offset,
                        len,
                        span,
                        protection,
                    },
                );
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
                self.drop_section(image, section);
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
                self.drop_section(image, handle.section);
                Ok(1)
            }
            _ => unreachable!(),
        }
    }
}
