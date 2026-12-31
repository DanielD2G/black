use super::*;
use crate::hash::Numbers;

#[cfg(feature = "lab")]
pub(super) mod display;
const MAX_BYTES: u32 = 64 << 20;
/// Shader resource and unordered access.
const SHADERS: u32 = 0x88;
const RAW: u32 = 0x20;

unsafe extern "C" {
    pub(super) fn black_gpu_buffer_create(
        gpu: *mut c_void,
        bind: u32,
        size: u32,
        initial: *const u8,
        out: *mut u32,
    ) -> i32;
    fn black_gpu_buffer_update(
        gpu: *mut c_void,
        id: u32,
        offset: u32,
        src: *const u8,
        size: u32,
    ) -> i32;
    fn black_gpu_buffer_written11(gpu: *mut c_void, id: u32, guest: *const u8, discard: i32)
    -> i32;
    fn black_gpu_map_geometry11(gpu: *mut c_void, id: u32, discard: i32, need: *mut u64) -> u64;
    fn black_gpu_return_geometry11(gpu: *mut c_void) -> u64;
    fn black_gpu_place_geometry11(
        gpu: *mut c_void,
        guest: u64,
        host: *mut c_void,
        bytes: u64,
    ) -> i32;
    fn black_gpu_buffer_release(gpu: *mut c_void, id: u32);
    fn black_gpu_geometry_view11(
        gpu: *mut c_void,
        id: u32,
        buffer: u32,
        offset: u32,
        size: u32,
    ) -> i32;
}

pub(in crate::win) const STREAMS: usize = 16;

#[derive(Default, Clone, Copy)]
#[repr(C)]
pub(in crate::win) struct Stream {
    pub id: u32,
    pub offset: u32,
    pub stride: u32,
}

#[derive(Default, Clone, Copy)]
#[repr(C)]
pub(in crate::win) struct Index {
    pub id: u32,
    pub offset: u32,
    pub format: u32,
    pub base: i32,
}

struct Buffer {
    id: u32,
    bind: u32,
    usage: u32,
    size: u32,
    refs: u32,
    mapping: u64, // Owned guest allocation for the mirror or display lab.
    direct: u64,  // Last mapping in the device's coherent geometry pool, if any.
    mapped: bool,
    discard: bool,
    previous: Vec<u8>, // Only the display lab looks for what changed.
}

fn changed_span(previous: &[u8], bytes: &[u8]) -> std::ops::Range<usize> {
    if previous.is_empty() {
        return 0..bytes.len();
    }
    debug_assert_eq!(previous.len(), bytes.len());
    // Map has no written range. Skip equal runs with bulk comparisons before refining the edges.
    const BLOCK: usize = 1024;
    let mut chunks = previous.chunks(BLOCK).zip(bytes.chunks(BLOCK)).enumerate();
    let Some((i, (a, b))) = chunks.find(|(_, (a, b))| a != b) else {
        return 0..0;
    };
    let start = i * BLOCK + a.iter().zip(b).position(|(x, y)| x != y).unwrap();
    let (j, (a, b)) = chunks.rfind(|(_, (a, b))| a != b).unwrap_or((i, (a, b)));
    let end = j * BLOCK + a.iter().zip(b).rposition(|(x, y)| x != y).unwrap() + 1;
    start..end
}

impl Buffer {
    fn update(
        &self,
        raw: *mut c_void,
        #[cfg(feature = "lab")] remote: Option<&mut lab::Client>,
        offset: u32,
        data: &[u8],
    ) -> Result<()> {
        #[cfg(feature = "lab")]
        if let Some(client) = remote {
            return display::update(client, self.id, offset, data);
        }
        check(
            unsafe {
                black_gpu_buffer_update(raw, self.id, offset, data.as_ptr(), data.len() as u32)
            },
            "geometry update",
        )
    }
}

#[derive(Default)]
pub(super) struct Geometry {
    #[cfg(feature = "lab")]
    ids: display::Ids,
    buffers: Numbers<u64, Buffer>,
    prepared: Numbers<u32, ([u32; 6], Result<u32>)>,
    vertices: [u64; STREAMS],
    indices: u64,
    pub streams: [Stream; STREAMS],
    pub index: Index,
    mapped: u32,
    pub(super) reservations: usize,
    logged_maps: u8,
    pub strides_dirty: bool,
}

fn geometry_args<'a>(img: &'a dyn d3d12::Guest, cpu: &Cpu) -> Result<([u32; 6], &'a [u8])> {
    let [b, c, d] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
    let desc = d3d12::words(img, b)?;
    // Shaders reach vertices and indices through raw views only. The element
    // size matters to structured buffers and is otherwise free.
    let [size, usage, bind, access, misc, _] = desc;
    let shared = bind & SHADERS != 0;
    if bind & 3 == 0
        || bind & !(3 | SHADERS) != 0
        || misc != if shared { RAW } else { 0 }
        || shared && ((usage, access) != (0, 0) || !size.is_multiple_of(4))
    {
        return Err(format!("D3D11 geometry description {desc:x?}"));
    }
    if !(1..=MAX_BYTES).contains(&size)
        || !matches!((usage, access), (0 | 1, 0) | (2, 0x10000))
        || (usage == 1 && c == 0)
        || d == 0
    {
        return Err("D3D11 geometry size or usage".into());
    }
    let initial = if c == 0 {
        &[][..]
    } else {
        let data = img.read64(c)?;
        if data == 0 {
            return Err("D3D11 missing geometry data".into());
        }
        img.bytes(data, size as usize)?
    };
    Ok((desc, initial))
}

impl Geometry {
    pub(super) fn live(&self) -> bool {
        self.buffers.values().any(|b| b.refs != 0)
    }

    fn bind_vertices(&mut self, cpu: &Cpu, img: &dyn d3d12::Guest) -> Result<()> {
        let [start, count] = [cpu.gpr[2], cpu.gpr[8]].map(|v| v as u32 as usize);
        let [sp, d] = [cpu.gpr[4], cpu.gpr[9]];
        let strides = img.read64(sp.checked_add(40).ok_or("D3D11 vertex stack overflow")?)?;
        let offsets = img.read64(sp.checked_add(48).ok_or("D3D11 vertex stack overflow")?)?;
        if count > 0 {
            img.bytes(d, count * 8)?;
            img.bytes(strides, count * 4)?;
            img.bytes(offsets, count * 4)?;
        }

        let mut next = [(0, Stream::default()); STREAMS];
        for (i, entry) in next[..count].iter_mut().enumerate() {
            let pointer = img.read64(d + i as u64 * 8)?;
            let stream = if pointer == 0 {
                Stream::default()
            } else {
                let buffer = self.get(pointer)?;
                let [stride] = d3d12::words(img, strides + i as u64 * 4)?;
                let [offset] = d3d12::words(img, offsets + i as u64 * 4)?;
                if buffer.bind & 1 == 0
                    || !offset.is_multiple_of(4)
                    || offset >= buffer.size
                    || !stride.is_multiple_of(4)
                    || stride > 2048
                {
                    return Err(format!(
                        "D3D11 vertex stream slot={} bind={:#x} size={} offset={offset} stride={stride}",
                        start + i,
                        buffer.bind,
                        buffer.size
                    ));
                }
                Stream {
                    id: buffer.id,
                    offset,
                    stride,
                }
            };
            *entry = (pointer, stream);
        }
        for (i, &(pointer, stream)) in next[..count].iter().enumerate() {
            let slot = start + i;
            self.strides_dirty |= self.streams[slot].stride != stream.stride;
            self.streams[slot] = stream;
            self.vertices[slot] = pointer;
        }
        Ok(())
    }

    fn bind_index(&mut self, cpu: &Cpu) -> Result<()> {
        let [b, c, d] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        self.index = if b == 0 {
            Index::default()
        } else {
            let buffer = self.get(b)?;
            let format = c as u32;
            let width = match format {
                57 => 2,
                42 => 4,
                _ => return Err("D3D11 index format".into()),
            };
            let offset = d as u32;
            if buffer.bind & 2 == 0 || !offset.is_multiple_of(width) || offset >= buffer.size {
                return Err("D3D11 index buffer bounds or alignment".into());
            }
            Index {
                id: buffer.id,
                offset,
                format,
                base: 0,
            }
        };
        self.indices = b;
        Ok(())
    }

    pub(super) fn contains(&self, ptr: u64) -> bool {
        self.buffers.contains_key(&ptr)
    }

    pub(super) fn mapped_buffer(&self, ptr: u64) -> bool {
        self.mapped != 0 && self.buffers.get(&ptr).is_some_and(|b| b.mapped)
    }

    /// Maps a dynamic buffer that already has guest memory. `None` leaves
    /// every other case, and every error, to the dispatcher.
    pub(super) fn remap11(
        &mut self,
        ptr: u64,
        mode: u32,
        img: &dyn d3d12::Guest,
        remote: bool,
        raw: *mut c_void,
    ) -> Option<(u64, u32)> {
        let buffer = self
            .buffers
            .get_mut(&ptr)
            .filter(|b| b.usage == 2 && !b.mapped && matches!(mode, 2 | 4 | 5))?;
        if !remote && (mode == 4 || buffer.direct != 0) {
            let mut need = 0;
            let direct =
                unsafe { black_gpu_map_geometry11(raw, buffer.id, (mode == 4).into(), &mut need) };
            if direct != 0 {
                buffer.direct = direct;
                buffer.mapped = true;
                buffer.discard = mode == 4;
                self.mapped += 1;
                return Some((direct, buffer.size));
            }
            // Only the dispatcher may reserve pages or restore an old mapping.
            if need != 0 || buffer.direct != 0 {
                return None;
            }
        }
        if buffer.mapping == 0 {
            return None;
        }
        match mode {
            4 => buffer.previous.clear(),
            2 | 5 if remote && buffer.previous.is_empty() => {
                let data = img.bytes(buffer.mapping, buffer.size as usize).ok()?;
                buffer.previous.extend_from_slice(data);
            }
            2 | 5 => {}
            _ => return None,
        }
        buffer.mapped = true;
        buffer.discard = mode == 4;
        self.mapped += 1;
        Some((buffer.mapping, buffer.size))
    }
    fn get(&self, ptr: u64) -> Result<&Buffer> {
        self.buffers
            .get(&ptr)
            .ok_or_else(|| "unknown D3D11 geometry buffer".into())
    }
    pub(super) fn ready(&self, indexed: bool) -> Result<()> {
        if indexed && self.index.id == 0 {
            return Err("D3D11 missing index buffer".into());
        }
        if self.mapped != 0
            && (self
                .vertices
                .iter()
                .any(|p| self.buffers.get(p).is_some_and(|b| b.mapped))
                || indexed && self.get(self.indices)?.mapped)
        {
            return Err("D3D11 draw while buffer is mapped".into());
        }
        Ok(())
    }
}

impl Geometry {
    pub(super) fn retain(&mut self, ptr: u64) -> Result<()> {
        let buffer = self
            .buffers
            .get_mut(&ptr)
            .ok_or("unknown D3D11 geometry buffer")?;
        buffer.refs = buffer
            .refs
            .checked_add(1)
            .ok_or("D3D11 geometry reference count")?;
        Ok(())
    }

    /// Creates material `id` as a raw view of `count` words from `first`.
    /// Returns whether the description fits the buffer.
    pub(super) fn view(
        &self,
        raw: *mut c_void,
        ptr: u64,
        id: Option<u32>,
        unordered: bool,
        [first, count]: [u32; 2],
    ) -> Result<bool> {
        let buffer = self.get(ptr)?;
        let words = buffer.size / 4;
        if buffer.bind & (if unordered { 0x80 } else { 8 }) == 0
            || first >= words
            || !(1..=words - first).contains(&count)
        {
            return Ok(false);
        }
        if let Some(id) = id {
            check(
                unsafe { black_gpu_geometry_view11(raw, id, buffer.id, first * 4, count * 4) },
                "geometry shader view",
            )?;
        }
        Ok(true)
    }
}

impl Graphics {
    /// Another process owns the buffers.
    pub(super) fn remote_geometry(&self) -> bool {
        #[cfg(feature = "lab")]
        return self.draw.remote.is_some();
        #[cfg(not(feature = "lab"))]
        false
    }

    pub(super) fn set_vertices11(&mut self, cpu: &Cpu, img: &dyn d3d12::Guest) -> Result<()> {
        let [start, count] = [cpu.gpr[2], cpu.gpr[8]].map(|v| v as u32 as usize);
        if start + count > STREAMS {
            return Err("D3D11 vertex stream range".into());
        }
        let old = self.geometry.vertices;
        self.geometry.bind_vertices(cpu, img)?;
        for &ptr in &old[start..start + count] {
            self.collect_geometry(ptr)?;
        }
        Ok(())
    }

    pub(super) fn set_indices11(&mut self, cpu: &Cpu) -> Result<()> {
        let old = self.geometry.indices;
        self.geometry.bind_index(cpu)?;
        self.collect_geometry(old)
    }

    /// The buffer's UpdateSubresource, which can run again after an error.
    pub(super) fn update_geometry11(&mut self, cpu: &Cpu, img: &dyn d3d12::Guest) -> Result<()> {
        let [b, d, sp] = [cpu.gpr[2], cpu.gpr[9], cpu.gpr[4]];
        let buffer = self.geometry.get(b)?;
        let [start, 0, 0, end, 1, 1] = (if d == 0 {
            [0, 0, 0, buffer.size, 1, 1]
        } else {
            d3d12::words(img, d)?
        }) else {
            return Err("D3D11 buffer box".into());
        };
        if buffer.usage != 0 || start >= end || end > buffer.size {
            return Err("D3D11 geometry update bounds or usage".into());
        }
        let data = img.read64(sp.checked_add(40).ok_or("D3D11 update stack")?)?;
        if data == 0 {
            return Err("D3D11 missing geometry update".into());
        }
        buffer.update(
            self.raw,
            #[cfg(feature = "lab")]
            self.draw.remote.as_deref_mut(),
            start,
            img.bytes(data, (end - start) as usize)?,
        )
    }

    pub(super) fn unmap_geometry11(&mut self, ptr: u64, img: &dyn d3d12::Guest) -> Result<()> {
        let remote = self.remote_geometry();
        let geo = &mut self.geometry;
        let buffer = geo
            .buffers
            .get_mut(&ptr)
            .filter(|x| x.mapped)
            .ok_or("D3D11 geometry buffer not mapped")?;
        let address = if buffer.direct != 0 {
            buffer.direct
        } else {
            buffer.mapping
        };
        let data = img.bytes(address, buffer.size as usize)?;
        let span = if remote {
            changed_span(&buffer.previous, data)
        } else {
            0..0
        };
        if !remote {
            // The buffer goes before its mapping, which never moves.
            let discard = i32::from(buffer.discard);
            check(
                unsafe { black_gpu_buffer_written11(self.raw, buffer.id, data.as_ptr(), discard) },
                "geometry mapping",
            )?;
        } else if !span.is_empty() {
            buffer.update(
                self.raw,
                #[cfg(feature = "lab")]
                self.draw.remote.as_deref_mut(),
                span.start as u32,
                &data[span.clone()],
            )?;
            if !buffer.previous.is_empty() {
                buffer.previous[span.clone()].copy_from_slice(&data[span]);
            }
        }
        buffer.mapped = false;
        geo.mapped -= 1;
        Ok(())
    }

    fn collect_geometry(&mut self, ptr: u64) -> Result<()> {
        let geo = &mut self.geometry;
        if ptr == 0
            || geo.indices == ptr
            || geo.vertices.contains(&ptr)
            || !geo.buffers.get(&ptr).is_some_and(|b| b.refs == 0)
        {
            return Ok(());
        }
        let buffer = geo.buffers.remove(&ptr).unwrap();
        #[cfg(feature = "lab")]
        let local = if let Some(client) = self.draw.remote.as_mut() {
            geo.ids.release(client, buffer.id)?;
            false
        } else {
            true
        };
        #[cfg(not(feature = "lab"))]
        let local = true;
        if local && !self.raw.is_null() {
            unsafe { black_gpu_buffer_release(self.raw, buffer.id) }
        }
        if buffer.mapping != 0 {
            self.trash.push(buffer.mapping);
        }
        self.forget_metadata(ptr);
        self.trash.push(ptr);
        Ok(())
    }

    /// Drops the reference that a view held.
    pub(super) fn release_geometry11(&mut self, ptr: u64) -> Result<()> {
        let buffer = self
            .geometry
            .buffers
            .get_mut(&ptr)
            .ok_or("unknown D3D11 geometry buffer")?;
        buffer.refs = buffer
            .refs
            .checked_sub(1)
            .ok_or("D3D11 geometry reference count")?;
        self.collect_geometry(ptr)
    }

    pub(super) fn clear_geometry(&mut self) -> Result<()> {
        let geo = &mut self.geometry;
        let indices = std::mem::take(&mut geo.indices);
        let vertices = std::mem::take(&mut geo.vertices);
        geo.index = Index::default();
        geo.streams.fill(Stream::default());
        geo.strides_dirty |= vertices.iter().any(|&p| p != 0);
        self.collect_geometry(indices)?;
        for p in vertices {
            if p != 0 {
                self.collect_geometry(p)?;
            }
        }
        Ok(())
    }
}

impl System {
    pub(in crate::win) fn create_geometry_job11(
        &mut self,
        cpu: &Cpu,
        img: &Image,
    ) -> Option<dxgi::jobs::Job> {
        let g = &self.gpu;
        let tid = img.tid;
        if g.raw.is_null() || cpu.gpr[1] != g.device || g.geometry.prepared.contains_key(&tid) {
            return None;
        }
        #[cfg(feature = "lab")]
        if g.draw.remote.is_some() {
            return None;
        }
        // The dispatcher may remap the source while this device job runs.
        let (desc, initial) = geometry_args(img, cpu).ok()?;
        let initial = initial.to_vec();
        let gpu = dxgi::jobs::Backend(g.raw);
        let submitted = g.submitted;
        Some(self.dxgi.devices[0].start(false, move || {
            let status = if submitted {
                unsafe { black_gpu_resume11(gpu.raw(), 0) }
            } else {
                0
            };
            let mut id = 0;
            let src = if initial.is_empty() {
                std::ptr::null()
            } else {
                initial.as_ptr()
            };
            let result = check(status, "resume").map(|()| {
                check(
                    unsafe { black_gpu_buffer_create(gpu.raw(), desc[2], desc[0], src, &mut id) },
                    "geometry buffer",
                )
                .map(|()| id)
            });
            move |sys: &mut System| {
                // The call runs again and takes its buffer, or the reason why there is none, from here.
                let created = result?;
                sys.gpu.submitted = false;
                sys.gpu.geometry.prepared.insert(tid, (desc, created));
                Ok(())
            }
        }))
    }

    pub(super) fn discard_geometry11(&mut self, tid: u32) {
        if let Some((_, Ok(id))) = self.gpu.geometry.prepared.remove(&tid) {
            unsafe { black_gpu_buffer_release(self.gpu.raw, id) };
        }
    }

    // Reserve whole pages only on demand. The device owns a successful
    // mapping while any live or submitted buffer still uses its slices.
    fn direct_geometry11(&mut self, img: &mut Image, id: u32, discard: bool) -> Result<u64> {
        let raw = self.gpu.raw;
        let mut need = 0;
        let at = unsafe { black_gpu_map_geometry11(raw, id, discard.into(), &mut need) };
        if need == 0 {
            return Ok(at);
        }
        if !self.grow_direct11(img, need)? {
            return Ok(0);
        }
        Ok(unsafe { black_gpu_map_geometry11(raw, id, discard.into(), std::ptr::null_mut()) })
    }

    pub(super) fn grow_direct11(&mut self, img: &mut Image, need: u64) -> Result<bool> {
        let raw = self.gpu.raw;
        loop {
            let retired = unsafe { black_gpu_return_geometry11(raw) };
            if retired == 0 {
                break;
            }
            self.virtual_free(img, retired, 0, 0x8000)?;
            self.gpu.geometry.reservations -= 1;
        }
        let guest = self.virtual_alloc(img, 0, need, 0x3000, 4)?;
        if guest == 0 {
            return Ok(false);
        }
        let start = img.mem.offset(guest);
        let host = img.mem[start..start + need as usize].as_mut_ptr();
        let rc = unsafe { black_gpu_place_geometry11(raw, guest, host.cast(), need) };
        if rc != 0 {
            self.virtual_free(img, guest, 0, 0x8000)?;
            return Ok(false);
        }
        self.gpu.geometry.reservations += 1;
        Ok(true)
    }

    pub(super) fn geometry_call(
        &mut self,
        method: &str,
        cpu: &Cpu,
        img: &mut Image,
    ) -> Result<u64> {
        let [this, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let sp = cpu.gpr[4];
        let raw = self.gpu.raw;
        let ctx = this == self.gpu.context;
        let geo = &mut self.gpu.geometry;
        match method {
            "CreateBuffer" if this == self.gpu.device => {
                let (desc, initial) = geometry_args(img, cpu)?;
                let [size, usage, bind, ..] = desc;
                let mut id = if let Some((expected, created)) = geo.prepared.remove(&img.tid) {
                    let id = created?;
                    if desc != expected {
                        unsafe { black_gpu_buffer_release(raw, id) };
                        return Err("D3D11 geometry changed during creation".into());
                    }
                    id
                } else {
                    0
                };
                #[cfg(feature = "lab")]
                if let Some(client) = self.gpu.draw.remote.as_mut() {
                    if bind & SHADERS != 0 {
                        return Err("shader views of D3D11 geometry on the display lab".into());
                    }
                    id = geo.ids.create(client, bind, usage, size, initial)?;
                }
                if id == 0 {
                    let src = if initial.is_empty() {
                        std::ptr::null()
                    } else {
                        initial.as_ptr()
                    };
                    check(
                        unsafe { black_gpu_buffer_create(raw, bind, size, src, &mut id) },
                        "geometry buffer",
                    )?;
                }
                let ptr = self.object(img)?;
                let mapping = if usage == 2 && c != 0 {
                    let address = self.alloc(img, size.into())?;
                    let src = img.offset(img.read64(c)?, size as usize)?;
                    let dst = img.writable(address, size as usize)?;
                    img.mem.copy_within(src..src + size as usize, dst);
                    address
                } else {
                    0
                };
                self.gpu.geometry.buffers.insert(
                    ptr,
                    Buffer {
                        id,
                        bind,
                        usage,
                        size,
                        refs: 1,
                        mapping,
                        direct: 0,
                        mapped: false,
                        discard: false,
                        previous: Vec::new(),
                    },
                );
                img.put64(d, ptr)?;
            }
            "IASetVertexBuffers" if ctx => {
                self.gpu.set_vertices11(cpu, img)?;
            }
            "IASetIndexBuffer" if ctx => {
                self.gpu.set_indices11(cpu)?;
            }
            "UpdateSubresource" if ctx && c as u32 == 0 => {
                self.gpu.update_geometry11(cpu, img)?;
            }
            "Map" if ctx => {
                let buffer = geo.get(b)?;
                let mode = d as u32;
                let flags = img.read64(sp + 40)? as u32;
                let out = img.read64(sp + 48)?;
                if buffer.usage != 2
                    || buffer.mapped
                    || c as u32 != 0
                    || out == 0
                    || !matches!(mode, 2 | 4 | 5)
                    || flags != 0
                {
                    if self.rejected_buffers != 0 {
                        self.rejected_buffers -= 1;
                        eprintln!(
                            "compat D3D11 geometry Map rejected mode={mode} flags={flags:#x} sub={} bind={} usage={} size={} mapped={} output={}",
                            c as u32,
                            buffer.bind,
                            buffer.usage,
                            buffer.size,
                            buffer.mapped,
                            out != 0,
                        );
                    }
                    return Ok(dxgi::INVALID_ARG);
                }
                img.writable(out, 16)?;
                let (id, size, owned, prior) =
                    (buffer.id, buffer.size, buffer.mapping, buffer.direct);
                let remote = self.gpu.remote_geometry();
                let direct = if !remote && (mode == 4 || prior != 0) {
                    self.direct_geometry11(img, id, mode == 4)?
                } else {
                    0
                };
                let first = owned == 0;
                let address = if direct != 0 {
                    direct
                } else if first {
                    self.alloc(img, size.into())?
                } else {
                    owned
                };
                if prior != 0 && direct == 0 && mode != 4 {
                    // A busy page cannot be exposed for writing. Preserve
                    // untouched bytes before returning to the mirror.
                    let src = img.offset(prior, size as usize)?;
                    let dst = img.writable(address, size as usize)?;
                    img.mem.copy_within(src..src + size as usize, dst);
                }
                let geo = &mut self.gpu.geometry;
                let slot = geo.buffers.get_mut(&b).unwrap();
                if mode == 4 {
                    slot.previous.clear();
                } else if remote
                    && !first
                    && slot.previous.is_empty()
                    && slot.previous.try_reserve_exact(size as usize).is_ok()
                {
                    let pos = img.offset(address, size as usize)?;
                    slot.previous
                        .extend_from_slice(&img.mem[pos..pos + size as usize]);
                }
                if self.guest_debug && geo.logged_maps & (1 << mode) == 0 {
                    geo.logged_maps |= 1 << mode;
                    eprintln!(
                        "compat D3D11 geometry Map mode={mode} bind={} usage={} size={size}",
                        slot.bind, slot.usage,
                    );
                }
                if direct == 0 {
                    slot.mapping = address;
                }
                slot.direct = direct;
                slot.mapped = true;
                slot.discard = mode == 4;
                geo.mapped += 1;
                img.put64(out, address)?;
                img.put64(out + 8, size as u64 * 0x100000001)?;
            }
            "Unmap" if ctx && c as u32 == 0 => {
                self.gpu.unmap_geometry11(b, img)?;
            }
            "AddRef" | "Release" => {
                let buffer = geo.buffers.get_mut(&this).ok_or("D3D11 geometry object")?;
                if method == "Release" && buffer.mapped {
                    return Err("D3D11 releasing mapped geometry".into());
                }
                buffer.refs = if method == "Release" {
                    buffer.refs.checked_sub(1)
                } else {
                    buffer.refs.checked_add(1)
                }
                .ok_or("D3D11 geometry reference count")?;
                let refs = buffer.refs as u64
                    + u64::from(geo.indices == this)
                    + geo.vertices.iter().filter(|&&p| p == this).count() as u64;
                if refs == 0 {
                    self.gpu.collect_geometry(this)?;
                }
                return Ok(refs);
            }
            _ => return Err(format!("unsupported D3D11 geometry call {method}")),
        }
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_on_the_device_thread_reaches_the_program_that_asked() -> Result<()> {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        sys.gpu.device = 1;
        let at = img.stack - 2048;
        // 64 bytes of vertices.
        img.put64(at, 64)?;
        img.put64(at + 8, 1)?;
        img.put64(at + 16, 0)?;
        let mut cpu = Cpu::default();
        cpu.gpr[1] = 1;
        cpu.gpr[2] = at;
        cpu.gpr[9] = at + 64;
        let (desc, _) = geometry_args(&img, &cpu)?;
        let full = "Vulkan geometry buffer returned -10".to_string();
        let prepared = &mut sys.gpu.geometry.prepared;
        prepared.insert(img.tid, (desc, Err(full.clone())));
        prepared.insert(img.tid + 1, (desc, Err(full.clone())));
        let result = sys.geometry_call("CreateBuffer", &cpu, &mut img);
        assert_eq!(result, Err(full));
        // Nothing stays for the next buffer of this thread.
        assert!(!sys.gpu.geometry.prepared.contains_key(&img.tid));
        sys.discard_geometry11(img.tid + 1);
        assert!(sys.gpu.geometry.prepared.is_empty());
        Ok(())
    }

    #[test]
    fn unbinding_the_last_reference_forgets_geometry_private_data() -> Result<()> {
        let mut gpu = Graphics::default();
        let ptr = 0x10000;
        gpu.geometry.buffers.insert(
            ptr,
            Buffer {
                id: 1,
                bind: 1,
                usage: 0,
                size: 64,
                refs: 1,
                mapping: 0,
                direct: 0,
                mapped: false,
                discard: false,
                previous: Vec::new(),
            },
        );
        gpu.metadata.insert((ptr, 1), vec![1]);
        gpu.geometry.vertices[0] = ptr;
        gpu.release_geometry11(ptr)?;
        assert!(gpu.metadata.contains_key(&(ptr, 1)));
        gpu.clear_geometry()?;
        assert!(gpu.metadata.is_empty());
        Ok(())
    }

    #[test]
    fn changes_span_the_first_and_last_modified_bytes_across_partial_blocks() {
        let initial = [0; 4097];
        assert_eq!(changed_span(&[], &initial), 0..4097);
        assert!(changed_span(&initial, &initial).is_empty());
        for (start, end) in [(0, 0), (3, 14), (1023, 1024), (3, 3079), (4096, 4096)] {
            let mut bytes = initial;
            bytes[start] = 1;
            bytes[end] = 2;
            assert_eq!(changed_span(&initial, &bytes), start..end + 1);
        }
    }
}
