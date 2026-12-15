use super::*;
use std::collections::HashMap;

#[cfg(feature = "lab")]
pub(super) mod display;
const MAX_BYTES: u32 = 64 << 20;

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
    fn black_gpu_buffer_release(gpu: *mut c_void, id: u32);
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
    mapping: u64,
    mapped: bool,
    previous: Vec<u8>,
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
    buffers: HashMap<u64, Buffer>,
    vertices: [u64; STREAMS],
    indices: u64,
    pub streams: [Stream; STREAMS],
    pub index: Index,
    mapped: u32,
    logged_maps: u8,
    pub strides_dirty: bool,
}

impl Geometry {
    pub(super) fn live(&self) -> bool {
        self.buffers.values().any(|b| b.refs != 0)
    }

    pub(super) fn contains(&self, ptr: u64) -> bool {
        self.buffers.contains_key(&ptr)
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

impl System {
    pub(super) fn clear_geometry(&mut self) -> Result<()> {
        let geo = &mut self.gpu.geometry;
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

    fn collect_geometry(&mut self, ptr: u64) -> Result<()> {
        let geo = &mut self.gpu.geometry;
        if ptr == 0
            || geo.indices == ptr
            || geo.vertices.contains(&ptr)
            || !geo.buffers.get(&ptr).is_some_and(|b| b.refs == 0)
        {
            return Ok(());
        }
        let buffer = geo.buffers.remove(&ptr).unwrap();
        #[cfg(feature = "lab")]
        let local = if let Some(client) = self.gpu.draw.remote.as_mut() {
            geo.ids.release(client, buffer.id)?;
            false
        } else {
            true
        };
        #[cfg(not(feature = "lab"))]
        let local = true;
        if local && !self.gpu.raw.is_null() {
            unsafe { black_gpu_buffer_release(self.gpu.raw, buffer.id) }
        }
        if buffer.mapping != 0 {
            self.free(buffer.mapping);
        }
        self.free(ptr);
        Ok(())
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
                let desc = words(img, b)?;
                let [size, usage, bind @ 1..=3, access, 0, 0] = desc else {
                    return Err(format!("D3D11 geometry description {desc:x?}"));
                };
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
                    let start = img.offset(data, size as usize)?;
                    &img.mem[start..start + size as usize]
                };
                let mut id = 0;
                #[cfg(feature = "lab")]
                if let Some(client) = self.gpu.draw.remote.as_mut() {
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
                        mapped: false,
                        previous: Vec::new(),
                    },
                );
                img.put64(d, ptr)?;
            }
            "IASetVertexBuffers" if ctx => {
                let start = b as u32 as usize;
                let count = c as u32 as usize;
                if start + count > STREAMS {
                    return Err("D3D11 vertex stream range".into());
                }
                let strides = img.read64(sp + 40)?;
                let offsets = img.read64(sp + 48)?;
                if count > 0 {
                    img.offset(d, count * 8)?;
                    img.offset(strides, count * 4)?;
                    img.offset(offsets, count * 4)?;
                }
                let old = geo.vertices;
                for i in 0..count {
                    let pointer = img.read64(d + i as u64 * 8)?;
                    let stream = if pointer == 0 {
                        Stream::default()
                    } else {
                        let buffer = geo.get(pointer)?;
                        let [stride] = words(img, strides + i as u64 * 4)?;
                        let [offset] = words(img, offsets + i as u64 * 4)?;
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
                    let slot = start + i;
                    geo.strides_dirty |= geo.streams[slot].stride != stream.stride;
                    geo.streams[slot] = stream;
                    geo.vertices[slot] = pointer;
                }
                for &ptr in &old[start..start + count] {
                    self.collect_geometry(ptr)?;
                }
            }
            "IASetIndexBuffer" if ctx => {
                let old = geo.indices;
                geo.index = if b == 0 {
                    Index::default()
                } else {
                    let buffer = geo.get(b)?;
                    let format = c as u32;
                    let width = match format {
                        57 => 2,
                        42 => 4,
                        _ => return Err("D3D11 index format".into()),
                    };
                    let offset = d as u32;
                    if buffer.bind & 2 == 0
                        || !offset.is_multiple_of(width)
                        || offset >= buffer.size
                    {
                        return Err("D3D11 index buffer bounds or alignment".into());
                    }
                    Index {
                        id: buffer.id,
                        offset,
                        format,
                        base: 0,
                    }
                };
                geo.indices = b;
                self.collect_geometry(old)?;
            }
            "UpdateSubresource" if ctx && c as u32 == 0 => {
                let buffer = geo.get(b)?;
                let [start, 0, 0, end, 1, 1] = (if d == 0 {
                    [0, 0, 0, buffer.size, 1, 1]
                } else {
                    words(img, d)?
                }) else {
                    return Err("D3D11 buffer box".into());
                };
                if buffer.usage != 0 || start >= end || end > buffer.size {
                    return Err("D3D11 geometry update bounds or usage".into());
                }
                let data = img.read64(sp + 40)?;
                if data == 0 {
                    return Err("D3D11 missing geometry update".into());
                }
                let pos = img.offset(data, (end - start) as usize)?;
                buffer.update(
                    raw,
                    #[cfg(feature = "lab")]
                    self.gpu.draw.remote.as_deref_mut(),
                    start,
                    &img.mem[pos..pos + (end - start) as usize],
                )?;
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
                let (address, size) = (buffer.mapping, buffer.size);
                let first = address == 0;
                let address = if first {
                    self.alloc(img, size.into())?
                } else {
                    address
                };
                let geo = &mut self.gpu.geometry;
                let slot = geo.buffers.get_mut(&b).unwrap();
                if mode == 4 {
                    slot.previous.clear();
                } else if !first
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
                slot.mapping = address;
                slot.mapped = true;
                geo.mapped += 1;
                img.put64(out, address)?;
                img.put64(out + 8, size as u64 * 0x100000001)?;
            }
            "Unmap" if ctx && c as u32 == 0 => {
                let buffer = geo
                    .buffers
                    .get_mut(&b)
                    .filter(|x| x.mapped)
                    .ok_or("D3D11 geometry buffer not mapped")?;
                let pos = img.offset(buffer.mapping, buffer.size as usize)?;
                let data = &img.mem[pos..pos + buffer.size as usize];
                let span = changed_span(&buffer.previous, data);
                if !span.is_empty() {
                    buffer.update(
                        raw,
                        #[cfg(feature = "lab")]
                        self.gpu.draw.remote.as_deref_mut(),
                        span.start as u32,
                        &data[span.clone()],
                    )?;
                    if !buffer.previous.is_empty() {
                        buffer.previous[span.clone()].copy_from_slice(&data[span]);
                    }
                }
                buffer.mapped = false;
                geo.mapped -= 1;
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
                    self.collect_geometry(this)?;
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
    use super::changed_span;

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
