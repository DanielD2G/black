use super::*;

#[cfg(feature = "lab")]
mod transport;
#[cfg(all(feature = "lab", feature = "apk"))]
pub(super) use transport::receiver;

const READ: u32 = 0x20000;
const WRITE: u32 = 0x10000;
const NO_WAIT: u32 = 0x100000;
const BUSY: u64 = 0x887a000a;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct StageCopy {
    src: u32,
    level: u32,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    offset: u32,
    pitch: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct TextureCopy {
    src: u32,
    dst: u32,
    src_layer: u32,
    dst_layer: u32,
    layers: u32,
    src_mip: u32,
    dst_mip: u32,
    levels: u32,
    sx: u32,
    sy: u32,
    dx: u32,
    dy: u32,
    width: u32,
    height: u32,
    dst_width: u32,
    dst_height: u32,
}

unsafe extern "C" {
    fn black_gpu_copy_texture11(gpu: *mut c_void, region: *const TextureCopy) -> i32;
    fn black_gpu_copy_depth11(
        gpu: *mut c_void,
        src: u32,
        dst: u32,
        src_layer: u32,
        dst_layer: u32,
        layers: u32,
    ) -> i32;
    fn black_gpu_stage_buffer(gpu: *mut c_void, id: u32, size: u32) -> i32;
    fn black_gpu_map_stage11(
        gpu: *mut c_void,
        id: u32,
        size: u32,
        clear: i32,
        guest: *mut u64,
        need: *mut u64,
    ) -> i32;
    fn black_gpu_stage_copy(
        gpu: *mut c_void,
        id: u32,
        region: *const StageCopy,
        preserve: *const u8,
    ) -> i32;
    fn black_gpu_stage_uploads11(
        gpu: *mut c_void,
        id: u32,
        regions: *const StageCopy,
        count: u32,
    ) -> i32;
    fn black_gpu_stage_read(
        gpu: *mut c_void,
        id: u32,
        data: *mut u8,
        size: usize,
        wait: i32,
        pending: *mut i32,
    ) -> i32;
}

#[derive(Clone, Copy)]
pub(super) struct Layout {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) depth: u32,
    pub(super) levels: u32,
    pub(super) format: u32,
    block: TexelBlock,
}

#[derive(Clone, Copy)]
struct Mip {
    #[cfg(feature = "lab")]
    format: u32,
    width: u32,
    height: u32,
    depth: u32,
    pitch: u32,
    slice: u32,
    size: u32,
    offset: u32,
    block: u32,
    dim: u32,
}

impl Layout {
    fn bytes(self) -> u32 {
        let last = self.mip(self.levels - 1);
        last.offset + last.size
    }

    fn copy_initial(self, img: &mut Image, data: u64, mapping: u64) -> Result<bool> {
        for i in 0..self.levels {
            let (src, pitch, slice) = Upload::Initial(data).source(img, i)?;
            let level = self.mip(i);
            let (row, rows) = level.rows(level.width, level.height);
            if (pitch as usize) < row
                || (level.depth > 1
                    && (slice as usize) < (level.height - 1) as usize * pitch as usize + row)
            {
                return Ok(false);
            }
            if level.depth > 1 && pitch.checked_mul(level.height) != Some(slice) {
                for z in 0..level.depth {
                    let from = src
                        .checked_add(u64::from(z) * u64::from(slice))
                        .ok_or("staging slice overflow")?;
                    let to = level.addr(mapping) + u64::from(z * level.slice);
                    copy_rows(
                        img,
                        (from, pitch),
                        (to, level.pitch),
                        row,
                        level.height as usize,
                    )?;
                }
                continue;
            }
            copy_rows(
                img,
                (src, pitch),
                (level.addr(mapping), level.pitch),
                row,
                rows,
            )?;
        }
        Ok(true)
    }

    fn mip(self, level: u32) -> Mip {
        let dim = self.block.dim;
        let mut offset = 0;
        for i in 0..=level {
            let width = (self.width >> i).max(1);
            let height = (self.height >> i).max(1);
            let pitch = width.div_ceil(dim) * self.block.bytes;
            let slice = height.div_ceil(dim) * pitch;
            // Depth zero distinguishes 2D images from a one-slice mip of a volume.
            let depth = (self.depth >> i).max(u32::from(self.depth != 0));
            let size = slice * depth.max(1);
            if i == level {
                return Mip {
                    #[cfg(feature = "lab")]
                    format: self.format,
                    width,
                    height,
                    depth,
                    pitch,
                    slice,
                    size,
                    offset,
                    block: self.block.bytes,
                    dim,
                };
            }
            offset += size.next_multiple_of(16);
        }
        unreachable!()
    }
}

impl Mip {
    fn addr(self, mapping: u64) -> u64 {
        mapping + u64::from(self.offset)
    }
    fn region(self, x: u32, y: u32, w: u32, h: u32) -> Result<u32> {
        if w == 0
            || h == 0
            || w > self.width
            || h > self.height
            || x > self.width - w
            || y > self.height - h
            || !x.is_multiple_of(self.dim)
            || !y.is_multiple_of(self.dim)
            || (!w.is_multiple_of(self.dim) && x + w != self.width)
            || (!h.is_multiple_of(self.dim) && y + h != self.height)
        {
            return Err("D3D11 texture copy bounds or alignment".into());
        }
        Ok(y / self.dim * self.pitch + x / self.dim * self.block)
    }
    // A block-aligned box may include padding at the last block. Keep
    // oversized boxes unchanged so region() rejects them.
    fn extent(self, x: u32, y: u32, w: u32, h: u32) -> [u32; 2] {
        let edge = |size: u32, remaining: u32| {
            if size == remaining.next_multiple_of(self.dim) {
                remaining
            } else {
                size
            }
        };
        [
            edge(w, self.width.saturating_sub(x)),
            edge(h, self.height.saturating_sub(y)),
        ]
    }

    // A partial block at the source edge still writes one whole block.
    // Call after validating the source region, before checking the destination.
    fn destination(self, x: u32, y: u32, w: u32, h: u32) -> [u32; 2] {
        self.extent(
            x,
            y,
            w.next_multiple_of(self.dim),
            h.next_multiple_of(self.dim),
        )
    }

    fn check_volume(self, dst: Self, w: u32, h: u32) -> Result<()> {
        if self.depth != dst.depth
            || (self.depth != 0
                && ((w, h) != (self.width, self.height) || (w, h) != (dst.width, dst.height)))
        {
            return Err("D3D11 partial or incompatible volume copy".into());
        }
        Ok(())
    }
    fn rows(self, w: u32, h: u32) -> (usize, usize) {
        (
            (w.div_ceil(self.dim) * self.block) as usize,
            (h.div_ceil(self.dim) * self.depth.max(1)) as usize,
        )
    }
}

pub(super) struct Readback {
    id: u32,
    direct: bool,
    dirty: bool,
}

impl Material {
    // A placed allocation owns every mip. Separate readback buffers are
    // per level and must not inherit their neighbors' synchronization.
    fn staging_key(&self, key: (u64, u32)) -> (u64, u32) {
        let base = (key.0, 0);
        if key.1 != 0 && self.readback.get(&base).is_some_and(|r| r.direct) {
            base
        } else {
            key
        }
    }

    pub(in crate::win::d3d11) fn staging(&self, ptr: u64) -> bool {
        self.objects
            .get(&ptr)
            .is_some_and(|o| matches!(o.kind, Staging { .. }))
    }
}

impl Graphics {
    /// A direct mapping belongs to the device, not the guest heap.
    pub(super) fn release_stage11(&mut self, ptr: u64, layout: Layout) -> Result<bool> {
        let mut direct = false;
        let material = &mut self.material;
        if material.readback.is_empty() {
            return Ok(false);
        }
        for i in 0..layout.levels {
            if let Some(r) = material.readback.remove(&(ptr, i)) {
                direct |= r.direct;
                #[cfg(feature = "lab")]
                if let Some(client) = self.draw.remote.as_mut() {
                    client.record(display::RELEASE, &[r.id], &[])?;
                    material.free_ids.push(r.id);
                    continue;
                }
                check(
                    unsafe { black_gpu_material_release(self.raw, r.id) },
                    "staging release",
                )?;
                material.free_ids.push(r.id);
            }
        }
        Ok(direct)
    }

    pub(in crate::win::d3d11) fn bind_target11(&mut self) -> Result<()> {
        let m = &mut self.material;
        if let Some(&ptr) = m.target_reads.keys().next() {
            let output = m.objects[&ptr].kind;
            m.invalidate_target_reads();
            self.unbind_sampled11(output)?;
        }
        Ok(())
    }
}

impl System {
    pub(in crate::win::d3d11) fn create_stage11(
        &mut self,
        img: &mut Image,
        desc: u64,
        data: u64,
        out: u64,
        volume: bool,
    ) -> Result<u64> {
        if out != 0 {
            img.put64(out, 0)?;
        }
        let (width, height, depth, n, format, access) = if volume {
            let [
                w,
                h,
                depth,
                n,
                format @ (9 | 10 | 27..=29 | 61),
                3,
                0,
                access,
                0,
            ] = words(img, desc)?
            else {
                return Ok(dxgi::INVALID_ARG);
            };
            if !valid_volume(w, h, depth, n) {
                return Ok(dxgi::INVALID_ARG);
            }
            (w, h, depth, n, format, access)
        } else {
            let [w, h, n, 1, format, 1, 0, 3, 0, access, 0] = words(img, desc)? else {
                return Ok(dxgi::INVALID_ARG);
            };
            (w, h, 0, n, format, access)
        };
        if !(1..=TEXTURE_SIDE).contains(&width)
            || !(1..=TEXTURE_SIDE).contains(&height)
            || access & !(WRITE | READ) != 0
        {
            return Ok(dxgi::INVALID_ARG);
        }
        let max = width.max(height).max(depth).ilog2() + 1;
        let levels = if n == 0 { max } else { n };
        if levels > max {
            return Ok(dxgi::INVALID_ARG);
        }
        let block = unsafe {
            storage::black_gpu_load_layout11(self.gpu.raw, storage::image_format(format))
        };
        if block.bytes == 0 {
            return Ok(0x887a0004);
        }
        if block.dim == 1
            && u64::from(width * height * depth.max(1)) * u64::from(block.bytes) > 64 << 20
        {
            return Ok(0x8007000e);
        }
        if out == 0 {
            return Ok(1);
        }
        let layout = Layout {
            width,
            height,
            depth,
            levels,
            format,
            block,
        };
        let size = layout.bytes();
        // The complete chain is one allocation. Each subresource keeps its
        // aligned offset and all GPU accesses use the same retirement fence.
        let mut direct = None;
        if access != 0 && block.bytes.is_power_of_two() {
            let m = &self.gpu.material;
            let id = m.free_ids.last().copied().unwrap_or(m.next);
            let addr = self.direct_stage11(img, id, size, true)?;
            if addr != 0 {
                direct = Some((id, addr));
            }
        }
        let mapping = match direct {
            Some((_, addr)) => addr,
            None => self.alloc(img, u64::from(size))?,
        };
        let result = (|| {
            if data != 0 && !layout.copy_initial(img, data, mapping)? {
                return Ok(dxgi::INVALID_ARG);
            }
            let mut object = Object::new(
                Staging {
                    layout,
                    access,
                    locked: 0,
                },
                u32::MAX,
                3,
            );
            object.mapping = mapping;
            self.add_material11(img, object, out)
        })();
        if !matches!(result, Ok(0)) {
            if let Some((id, _)) = direct {
                check(
                    unsafe { black_gpu_material_release(self.gpu.raw, id) },
                    "staging rollback",
                )?;
            } else {
                self.free(mapping);
            }
            return result;
        }
        if let Some((id, _)) = direct {
            let ptr = img.read64(out)?;
            let m = &mut self.gpu.material;
            m.commit_id();
            m.readback.insert(
                (ptr, 0),
                Readback {
                    id,
                    dirty: false,
                    direct: true,
                },
            );
        }
        result
    }

    fn sync_stage11(
        &mut self,
        img: &mut Image,
        key: (u64, u32),
        addr: u64,
        size: u32,
        wait: bool,
    ) -> Result<bool> {
        let gpu = &mut self.gpu;
        let key = gpu.material.staging_key(key);
        let Some(r) = gpu.material.readback.get_mut(&key).filter(|r| r.dirty) else {
            return Ok(true);
        };
        let (addr, size) = if r.direct {
            let obj = &gpu.material.objects[&key.0];
            let Staging { layout, .. } = obj.kind else {
                unreachable!()
            };
            (obj.mapping, layout.bytes())
        } else {
            (addr, size)
        };
        let start = img.writable(addr, size as usize)?;
        #[cfg(feature = "lab")]
        if let Some(client) = gpu.draw.remote.as_mut() {
            let ready = client.readback(r.id, wait, &mut img.mem[start..start + size as usize])?;
            r.dirty = !ready;
            return Ok(ready);
        }
        let mut pending = 0;
        let code = unsafe {
            black_gpu_stage_read(
                gpu.raw,
                r.id,
                // Do not borrow bytes that the GPU may still be writing.
                img.mem.atomic_ptr(start, size as usize, true)?,
                size as usize,
                i32::from(wait),
                &mut pending,
            )
        };
        gpu.submitted = pending != 0;
        if !wait && code == 1 {
            return Ok(false);
        }
        check(code, "staging read")?;
        r.dirty = false;
        Ok(true)
    }

    pub(in crate::win::d3d11) fn map_stage11(
        &mut self,
        method: &str,
        cpu: &Cpu,
        img: &mut Image,
    ) -> Result<u64> {
        let [ptr, level, mode, sp] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9], cpu.gpr[4]];
        let level = level as u32;
        let obj = self.gpu.material.objects.get_mut(&ptr).unwrap();
        let Staging {
            layout,
            access,
            locked,
        } = &mut obj.kind
        else {
            unreachable!()
        };
        if level >= layout.levels {
            return Ok(dxgi::INVALID_ARG);
        }
        let bit = 1 << level;
        if method == "Unmap" {
            if *locked & bit == 0 {
                return Err("D3D11 staging mip is not mapped".into());
            }
            *locked &= !bit;
            return Ok(0);
        }
        let flags = img.read64(sp + 40)? as u32;
        let out = img.read64(sp + 48)?;
        let need = match mode as u32 {
            1 => READ,
            2 => WRITE,
            3 => READ | WRITE,
            _ => return Ok(dxgi::INVALID_ARG),
        };
        if out == 0 || *locked & bit != 0 || *access & need != need || flags & !NO_WAIT != 0 {
            return Ok(dxgi::INVALID_ARG);
        }
        img.writable(out, 16)?;
        let mip = layout.mip(level);
        let addr = mip.addr(obj.mapping);
        let format = layout.format;
        if !self.sync_stage11(img, (ptr, level), addr, mip.size, flags == 0)? {
            return Ok(BUSY);
        }
        if self.graphics_log != 0 {
            self.graphics_log -= 1;
            eprintln!(
                "compat D3D11 staging map mode={} level={level} addr={addr:#x} pitch={} size={} format={}",
                mode as u32, mip.pitch, mip.size, format
            );
        }
        img.put64(out, addr)?;
        img.put64(out + 8, u64::from(mip.pitch) | (u64::from(mip.slice) << 32))?;
        let Staging { locked, .. } = &mut self.gpu.material.objects.get_mut(&ptr).unwrap().kind
        else {
            unreachable!()
        };
        *locked |= bit;
        Ok(0)
    }
}

fn copy_rows(
    img: &mut Image,
    src: (u64, u32),
    dst: (u64, u32),
    row: usize,
    rows: usize,
) -> Result<()> {
    let (a, b) = (src.1 as usize, dst.1 as usize);
    let p = img.offset(src.0, (rows - 1) * a + row)?;
    let q = img.writable(dst.0, (rows - 1) * b + row)?;
    if a == row && b == row {
        img.mem.copy_within(p..p + row * rows, q);
    } else {
        for i in 0..rows {
            img.mem.copy_within(p + i * a..p + i * a + row, q + i * b);
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Resource {
    layers: u32,
    layout: Layout,
    mapping: u64,
    locked: u32,
    id: u32,
    immutable: bool,
}

/// A copy between two resources that fit each other.
pub(in crate::win::d3d11) struct Copying {
    all: bool,
    src: Resource,
    dst: Resource,
    /// The object and the subresource of each end.
    from: (u64, u32),
    to: (u64, u32),
    at: [u32; 2],
    region: u64,
}

/// One mip of a copy: the box in the source, and where it starts in the
/// memory of both.
struct Step {
    src: Mip,
    dst: Mip,
    area: [u32; 4],
    starts: [u32; 2],
    dst_extent: [u32; 2],
}

impl Copying {
    fn levels(&self) -> u32 {
        if self.all { self.src.layout.levels } else { 1 }
    }

    /// An empty box copies nothing, which is not an error.
    fn step(&self, img: &dyn d3d12::Guest, i: u32) -> Result<Option<Step>> {
        let mip = |r: &Resource, first: u32| {
            let level = if r.layers == 1 {
                first
            } else {
                first % r.layout.levels
            };
            r.layout.mip(level + i)
        };
        let (src, dst) = (mip(&self.src, self.from.1), mip(&self.dst, self.to.1));
        let area = if self.region == 0 {
            [0, 0, src.width, src.height]
        } else {
            let [left, top, front, right, bottom, back] = d3d12::words(img, self.region)?;
            if right <= left || bottom <= top || back <= front {
                return Ok(None);
            }
            if front != 0 || back != src.depth.max(1) {
                return Err("D3D11 texture box depth".into());
            }
            [left, top, right - left, bottom - top]
        };
        let ([x, y, w, h], [dx, dy]) = (area, self.at);
        let [w, h] = src.extent(x, y, w, h);
        src.check_volume(dst, w, h)?;
        let (starts, dst_extent) = src
            .region(x, y, w, h)
            .and_then(|s| {
                let [dw, dh] = dst.destination(dx, dy, w, h);
                dst.region(dx, dy, dw, dh).map(|d| ([s, d], [dw, dh]))
            })
            .map_err(|err| {
                format!(
                    "{err}: {}x{} fmt={} mip={} box={area:?} to {}x{} fmt={} mip={} at={:?}",
                    src.width,
                    src.height,
                    self.src.layout.format,
                    self.from.1 % self.src.layout.levels,
                    dst.width,
                    dst.height,
                    self.dst.layout.format,
                    self.to.1 % self.dst.layout.levels,
                    self.at
                )
            })?;
        Ok(Some(Step {
            src,
            dst,
            area: [x, y, w, h],
            starts,
            dst_extent,
        }))
    }
}

impl Graphics {
    /// Copies what the GPU can copy on its own, which can run again after an
    /// error. Returns the copies from or to staging textures, whose data is in
    /// guest memory.
    pub(in crate::win::d3d11) fn copy_gpu11(
        &mut self,
        all: bool,
        cpu: &Cpu,
        img: &dyn d3d12::Guest,
    ) -> Result<Option<Copying>> {
        let [dst, c, d, sp] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9], cpu.gpr[4]];
        if dst == self.target {
            self.material.invalidate_target_reads();
        }
        let (src, from, to, at, region) = if all {
            (c, 0, 0, [0; 2], 0)
        } else {
            let stack = |at| img.read64(sp.checked_add(at).ok_or("D3D11 copy stack")?);
            if stack(48)? as u32 != 0 {
                return Err("D3D11 texture copy depth".into());
            }
            let at = [d as u32, stack(40)? as u32];
            (stack(56)?, stack(64)? as u32, c as u32, at, stack(72)?)
        };
        if let Some((s, sk)) = self.material.depth_texture(src)
            && let Some((d, dk)) = self.material.depth_texture(dst)
        {
            let ([width, height, layers, samples], other) = (sk, dk);
            if src == dst
                || [width, height, samples] != [other[0], other[1], other[3]]
                || at != [0; 2]
                || from >= layers
                || to >= other[2]
                || all && layers != other[2]
                || !whole(img, region, width, height)?
            {
                return Err("D3D11 incompatible depth copy".into());
            }
            #[cfg(feature = "lab")]
            if self.draw.remote.is_some() {
                return Err("D3D11 depth copy on the display lab".into());
            }
            if self.submitted {
                self.resume(false)?;
            }
            let count = if all { layers } else { 1 };
            check(
                unsafe { black_gpu_copy_depth11(self.raw, s, d, from, to, count) },
                "depth copy",
            )?;
            return Ok(None);
        }
        let a = self.copy_resource11(src)?;
        let b = self.copy_resource11(dst)?;
        let (s, t) = (a.layout, b.layout);
        if (src == dst && from == to)
            || from >= s.levels * a.layers
            || to >= t.levels * b.layers
            || (all && a.layers != b.layers)
            || (s.depth == 0) != (t.depth == 0)
            || b.immutable
            || family(s.format) != family(t.format)
            || (all
                && (s.width, s.height, s.depth, s.levels) != (t.width, t.height, t.depth, t.levels))
        {
            return Err("D3D11 incompatible texture copy".into());
        }
        let copy = Copying {
            all,
            src: a,
            dst: b,
            from: (src, from),
            to: (dst, to),
            at,
            region,
        };
        if a.mapping != 0 || b.mapping != 0 {
            return Ok(Some(copy));
        }
        if self.submitted {
            self.resume(false)?;
        }
        let Some(step) = copy.step(img, 0)? else {
            return Ok(None);
        };
        let ([sx, sy, width, height], [dx, dy]) = (step.area, at);
        let region = TextureCopy {
            src: a.id,
            dst: b.id,
            src_layer: from / s.levels,
            dst_layer: to / t.levels,
            layers: if all { a.layers } else { 1 },
            src_mip: from % s.levels,
            dst_mip: to % t.levels,
            levels: copy.levels(),
            sx,
            sy,
            dx,
            dy,
            width,
            height,
            dst_width: step.dst_extent[0],
            dst_height: step.dst_extent[1],
        };
        #[cfg(feature = "lab")]
        if let Some(client) = self.draw.remote.as_mut() {
            transport::copy(client, region)?;
            return Ok(None);
        }
        check(
            unsafe { black_gpu_copy_texture11(self.raw, &region) },
            "GPU texture copy",
        )?;
        Ok(None)
    }

    fn copy_resource11(&self, ptr: u64) -> Result<Resource> {
        if ptr != 0 && ptr == self.target {
            if self.chain.buffers != 0 && self.format == 87 {
                return Err("D3D11 byte copy of BGRA swap buffer on RGBA display".into());
            }
            let layout = Layout {
                width: self.width,
                height: self.height,
                depth: 0,
                levels: 1,
                format: self.format,
                block: TexelBlock { bytes: 4, dim: 1 },
            };
            return Ok(Resource {
                layers: 1,
                layout,
                mapping: 0,
                locked: 0,
                id: u32::MAX,
                immutable: false,
            });
        }
        let obj = self
            .material
            .objects
            .get(&ptr)
            .ok_or("D3D11 unknown copy resource")?;
        let (layout, locked, layers) = match obj.kind {
            ShaderBuffer(_) => return Err("unsupported D3D11 shader buffer copy".into()),
            Texture {
                bind: 0x40 | 0x48, ..
            } => return Err("unsupported D3D11 depth copy".into()),
            Texture {
                width,
                height,
                depth,
                format,
                levels,
                block,
                layers,
                ..
            } => (
                Layout {
                    width,
                    height,
                    depth,
                    levels,
                    format,
                    block,
                },
                0,
                layers,
            ),
            Staging { layout, locked, .. } => (layout, locked, 1),
            _ => return Err("D3D11 copy requires textures".into()),
        };
        Ok(Resource {
            layers,
            layout,
            mapping: obj.mapping,
            locked,
            id: obj.id,
            immutable: obj.usage == 1,
        })
    }
}

/// The mip boxes that a depth copy accepts: none, or the whole surface.
fn whole(img: &dyn d3d12::Guest, region: u64, width: u32, height: u32) -> Result<bool> {
    Ok(region == 0 || d3d12::words(img, region)? == [0, 0, 0, width, height, 1])
}

fn family(format: u32) -> u32 {
    match format {
        1 | 3 | 4 => 2,
        9 | 11..=14 => 10,
        15 | 17 | 18 => 16,
        23 | 25 => 24,
        27 | 29..=32 => 28,
        33 | 35..=38 => 34,
        39 | 42 | 43 => 41,
        48 | 50..=52 => 49,
        53 | 56..=59 => 54,
        60 | 62..=64 => 61,
        90 | 91 => 87,
        72 | 75 | 78 | 81 | 84 | 96 | 99 => format - 1,
        _ => format,
    }
}

impl System {
    fn direct_stage11(&mut self, img: &mut Image, id: u32, size: u32, clear: bool) -> Result<u64> {
        #[cfg(feature = "lab")]
        if self.gpu.draw.remote.is_some() {
            return Ok(0);
        }
        let raw = self.gpu.raw;
        let (mut addr, mut need) = (0, 0);
        let map = |addr: &mut u64, need: &mut u64| {
            check(
                unsafe { black_gpu_map_stage11(raw, id, size, clear.into(), addr, need) },
                "direct staging buffer",
            )
        };
        map(&mut addr, &mut need)?;
        if need != 0 && self.grow_direct11(img, need)? {
            map(&mut addr, &mut need)?;
        }
        Ok(addr)
    }

    fn gpu_stage_copy11(
        &mut self,
        img: &mut Image,
        key: (u64, u32),
        addr: u64,
        mip: Mip,
        region: StageCopy,
    ) -> Result<()> {
        let raw = self.gpu.raw;
        let gpu = &mut self.gpu;
        let m = &mut gpu.material;
        #[cfg(feature = "lab")]
        if let Some(client) = gpu.draw.remote.as_mut() {
            return transport::stage(m, client, img, key, addr, mip, region);
        }
        let key = m.staging_key(key);
        let mut region = region;
        let r = if let Some(existing) = m.readback.get_mut(&key) {
            if existing.direct {
                region.offset += mip.offset;
            }
            existing
        } else {
            let id = m.free_ids.last().copied().unwrap_or(m.next);
            // Only replace the allocation when the first GPU copy covers
            // every byte. Partial copies and mip chains retain their mirror.
            let direct = if mip.block.is_power_of_two()
                && (region.width, region.height) == (mip.width, mip.height)
                && matches!(m.objects[&key.0].kind, Staging { layout, .. } if layout.levels == 1)
            {
                self.direct_stage11(img, id, mip.size, false)?
            } else {
                0
            };
            if direct != 0 {
                // Keep the old contents and ID ownership intact if the
                // source cannot be restored or the transfer fails.
                let rc = unsafe { black_gpu_stage_copy(raw, id, &region, std::ptr::null()) };
                if rc != 0 {
                    check(
                        unsafe { black_gpu_material_release(raw, id) },
                        "staging rollback",
                    )?;
                    return check(rc, "staging copy");
                }
                let m = &mut self.gpu.material;
                m.commit_id();
                m.readback.insert(
                    key,
                    Readback {
                        id,
                        dirty: true,
                        direct: true,
                    },
                );
                m.objects.get_mut(&key.0).unwrap().mapping = direct;
                self.free(addr);
                return Ok(());
            }
            check(
                unsafe { black_gpu_stage_buffer(raw, id, mip.size) },
                "staging buffer",
            )?;
            let m = &mut self.gpu.material;
            m.commit_id();
            m.readback.entry(key).or_insert(Readback {
                id,
                dirty: false,
                direct: false,
            })
        };
        let preserve =
            if !r.direct && !r.dirty && (region.width, region.height) != (mip.width, mip.height) {
                let p = img.offset(addr, mip.size as usize)?;
                img.mem[p..p + mip.size as usize].as_ptr()
            } else {
                std::ptr::null()
            };
        check(
            unsafe { black_gpu_stage_copy(raw, r.id, &region, preserve) },
            "staging copy",
        )?;
        r.dirty = true;
        Ok(())
    }

    // An unread copy still lives in the Vulkan buffer. Placed mappings
    // remain authoritative after a CPU map. Check the whole chain before
    // issuing a transfer so that a mixed CPU/GPU source can fall back intact.
    fn upload_stages11(&mut self, img: &Image, copy: &Copying) -> Result<bool> {
        #[cfg(feature = "lab")]
        if self.gpu.draw.remote.is_some() {
            return Ok(false);
        }
        let m = &mut self.gpu.material;
        let (src, from) = copy.from;
        let count = copy.levels();
        let mut uploads = [StageCopy::default(); TEXTURE_LEVELS];
        for i in 0..count {
            let key = m.staging_key((src, from + i));
            let Some(r) = m.readback.get(&key).filter(|r| r.dirty || r.direct) else {
                return Ok(false);
            };
            let Some(step) = copy.step(img, i)? else {
                return Ok(true);
            };
            let offset = step.starts[0] + if r.direct { step.src.offset } else { 0 };
            if !offset.is_multiple_of(4) {
                return Ok(false);
            }
            let [width, height] = step.dst_extent;
            uploads[i as usize] = StageCopy {
                src: r.id,
                level: copy.to.1 + i,
                x: copy.at[0],
                y: copy.at[1],
                width,
                height,
                offset,
                pitch: step.src.pitch,
            };
        }
        // A later CPU writer must wait for every GPU read, even if a
        // subsequent level fails to allocate its destination.
        for i in 0..count {
            let key = m.staging_key((src, from + i));
            m.readback.get_mut(&key).unwrap().dirty = true;
        }
        check(
            unsafe {
                black_gpu_stage_uploads11(self.gpu.raw, copy.dst.id, uploads.as_ptr(), count)
            },
            "staging buffer to image",
        )?;
        Ok(true)
    }

    pub(in crate::win::d3d11) fn copy_texture11(
        &mut self,
        method: &str,
        cpu: &Cpu,
        img: &mut Image,
    ) -> Result<u64> {
        let all = method == "CopyResource";
        let Some(copy) = self.gpu.copy_gpu11(all, cpu, img)? else {
            return Ok(0);
        };
        let (a, b) = (copy.src, copy.dst);
        let ((src, from), (dst, to)) = (copy.from, copy.to);
        if b.mapping == 0 && b.id == u32::MAX {
            return Err("D3D11 staging upload to render target".into());
        }
        let count = copy.levels();
        let mask = (1 << count) - 1;
        if (a.locked != 0 && a.locked & (mask << from) != 0)
            || (b.locked != 0 && b.locked & (mask << to) != 0)
        {
            return Err("D3D11 copy of mapped mip".into());
        }
        if self.gpu.submitted && (a.mapping == 0 || b.mapping == 0) {
            self.gpu.resume(false)?;
        }
        if a.mapping != 0 && b.mapping == 0 && self.upload_stages11(img, &copy)? {
            return Ok(0);
        }
        let mut pixels = [Pixels::default(); TEXTURE_LEVELS];
        let mut rect = [0; 4];
        for i in 0..count {
            let Some(step) = copy.step(img, i)? else {
                return Ok(0);
            };
            let Step {
                src: sm, dst: dm, ..
            } = step;
            let ([x, y, w, h], [so, dest], [dx, dy]) = (step.area, step.starts, copy.at);
            let (start, end) = (sm.addr(a.mapping), dm.addr(b.mapping));
            if a.mapping == 0 {
                self.gpu_stage_copy11(
                    img,
                    (dst, to + i),
                    end,
                    dm,
                    StageCopy {
                        src: a.id,
                        level: from + i,
                        x,
                        y,
                        width: w,
                        height: h,
                        offset: dest,
                        pitch: dm.pitch,
                    },
                )?;
            } else {
                self.sync_stage11(img, (src, from + i), start, sm.size, true)?;
                let source = start + u64::from(so);
                let (row, rows) = sm.rows(w, h);
                if b.mapping != 0 {
                    self.sync_stage11(img, (dst, to + i), end, dm.size, true)?;
                    copy_rows(
                        img,
                        (source, sm.pitch),
                        (end + u64::from(dest), dm.pitch),
                        row,
                        rows,
                    )?;
                } else {
                    let [w, h] = step.dst_extent;
                    let size = (rows - 1) * sm.pitch as usize + row;
                    let p = img.offset(source, size)?;
                    #[cfg(feature = "lab")]
                    if let Some(client) = self.gpu.draw.remote.as_mut() {
                        display::send_pixels(
                            client,
                            b.id,
                            to + i,
                            if dm.depth == 0 {
                                [dx, dy, w, h]
                            } else {
                                [0; 4]
                            },
                            row as u32,
                            [sm.pitch, 0],
                            &img.mem[p..p + size],
                        )?;
                        continue;
                    }
                    pixels[i as usize] = Pixels {
                        data: img.mem[p..p + size].as_ptr(),
                        size,
                        pitch: sm.pitch,
                        slice: 0,
                    };
                    rect = [dx, dy, w, h];
                }
            }
        }
        #[cfg(feature = "lab")]
        if self.gpu.draw.remote.is_some() {
            return Ok(0);
        }
        if b.mapping == 0 {
            let bounds = if all || b.layout.depth != 0 {
                std::ptr::null()
            } else {
                rect.as_ptr()
            };
            check(
                unsafe { black_gpu_pixels(self.gpu.raw, b.id, to, count, bounds, pixels.as_ptr()) },
                "staging upload",
            )?;
        }
        Ok(0)
    }
}

impl System {
    pub(super) fn sample_target11(&mut self, img: &mut Image, desc: u64, out: u64) -> Result<u64> {
        if out != 0 {
            img.put64(out, 0)?;
        }
        let target = self.gpu.target;
        let base = self.gpu.format;
        if self.gpu.chain.info[6] & 0x10 == 0 || base != 28 {
            return Ok(dxgi::INVALID_ARG);
        }
        let format = if desc == 0 {
            base
        } else {
            let [fmt, 4, 0, 1 | u32::MAX] = words(img, desc)? else {
                return Ok(dxgi::INVALID_ARG);
            };
            match fmt {
                0 => base,
                28 | 29 => fmt,
                _ => return Ok(dxgi::INVALID_ARG),
            }
        };
        if out == 0 {
            return Ok(1);
        }
        let view = View {
            texture: target,
            unordered: false,
            dimension: 4,
            format,
            base: 0,
            count: 1,
            first_layer: 0,
            layer_count: 1,
        };
        self.add_material11(img, Object::new(view, u32::MAX, 0), out)?;
        self.gpu.target_refs.retain(false)?;
        self.gpu
            .material
            .target_reads
            .insert(img.read64(out)?, false);
        Ok(0)
    }
}

impl Material {
    pub(in crate::win::d3d11) fn invalidate_target_reads(&mut self) {
        if !self.target_reads.is_empty() {
            for current in self.target_reads.values_mut() {
                *current = false;
            }
        }
    }

    pub(in crate::win::d3d11) fn prepare_target_reads(
        &mut self,
        bindings: &[Binding],
        raw: *mut c_void,
        width: u32,
        height: u32,
        #[cfg(feature = "lab")] mut remote: Option<&mut lab::Client>,
    ) -> Result<()> {
        if self.target_reads.is_empty() || self.sampled[COMPUTE] == 0 {
            return Ok(());
        }
        for b in bindings {
            if b.number >= 128 {
                continue;
            }
            let slot = CS_OFFSET + b.number as usize;
            let ptr = self.bound[slot];
            let Some(&current) = self.target_reads.get(&ptr) else {
                continue;
            };
            let obj = self.objects[&ptr];
            let mut id = obj.id;
            if id == u32::MAX {
                let View { format, .. } = obj.kind else {
                    return Err("D3D11 expected a back buffer view".into());
                };
                id = self.free_ids.last().copied().unwrap_or(self.next);
                let texture = Texture {
                    samples: 1,
                    width,
                    height,
                    format,
                    depth: 0,
                    levels: 1,
                    layers: 1,
                    bind: 8,
                    misc: 0,
                    block: TexelBlock { bytes: 4, dim: 1 },
                };
                check(
                    texture.create(
                        raw,
                        id,
                        0,
                        #[cfg(feature = "lab")]
                        remote.as_deref_mut(),
                    )?,
                    "sampled back buffer",
                )?;
                self.commit_id();
                self.objects.get_mut(&ptr).unwrap().id = id;
            }
            if !current {
                let copy = TextureCopy {
                    src: u32::MAX,
                    dst: id,
                    src_layer: 0,
                    dst_layer: 0,
                    layers: 1,
                    src_mip: 0,
                    dst_mip: 0,
                    levels: 1,
                    sx: 0,
                    sy: 0,
                    dx: 0,
                    dy: 0,
                    width,
                    height,
                    dst_width: width,
                    dst_height: height,
                };
                #[cfg(feature = "lab")]
                let local = if let Some(client) = remote.as_deref_mut() {
                    transport::copy(client, copy)?;
                    false
                } else {
                    true
                };
                #[cfg(not(feature = "lab"))]
                let local = true;
                if local {
                    check(
                        unsafe { black_gpu_copy_texture11(raw, &copy) },
                        "sample back buffer",
                    )?;
                }
                self.target_reads.insert(ptr, true);
            }
            self.slots[slot] = id;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placed_chains_share_one_fence_and_keep_aligned_offsets() {
        let layout = Layout {
            width: 65,
            height: 65,
            depth: 0,
            levels: 3,
            format: 28,
            block: TexelBlock { bytes: 4, dim: 1 },
        };
        assert_eq!(layout.mip(1).offset, 16912);
        assert_eq!(layout.mip(2).offset, 21008);
        assert_eq!(layout.bytes(), 22032);
        let mut m = Material::default();
        for direct in [false, true] {
            m.readback.insert(
                (7, 0),
                Readback {
                    id: 3,
                    direct,
                    dirty: false,
                },
            );
            assert_eq!(m.staging_key((7, 2)), (7, if direct { 0 } else { 2 }));
            assert_eq!(m.staging_key((8, 2)), (8, 2));
        }
    }

    #[test]
    fn block_edges_preserve_the_number_of_blocks() {
        let mip = Layout {
            width: 10,
            height: 6,
            depth: 0,
            levels: 1,
            format: 77,
            block: TexelBlock { bytes: 16, dim: 4 },
        }
        .mip(0);
        assert_eq!(mip.extent(4, 4, 8, 4), [6, 2]);
        assert_eq!(mip.destination(4, 4, 7, 1), [6, 2]);
        assert_eq!(mip.destination(0, 0, 2, 1), [4, 4]);
        assert_eq!(mip.region(4, 4, 6, 2).unwrap(), 64);
        for (x, y, w, h) in [(4, 4, 12, 4), (2, 4, 8, 4), (4, 0, 2, 4), (8, 8, 4, 4)] {
            let [width, height] = mip.extent(x, y, w, h);
            assert!(mip.region(x, y, width, height).is_err());
        }
        let [w, h] = mip.destination(8, 4, 5, 1);
        assert!(mip.region(8, 4, w, h).is_err());
    }

    #[test]
    fn volume_mip_offsets_and_slice_pitches() {
        let layout = Layout {
            width: 7,
            height: 5,
            depth: 9,
            levels: 4,
            format: 28,
            block: TexelBlock { bytes: 4, dim: 1 },
        };
        assert!(valid_volume(7, 5, 9, 4));
        assert!(!valid_volume(7, 5, 9, 5));
        assert!(!valid_volume(2048, 2048, 5, 1));
        assert!(!valid_volume(1, 1, 0, 1));
        let m = layout.mip(0);
        assert_eq!((m.pitch, m.slice, m.size), (28, 140, 1260));
        assert_eq!(m.rows(7, 5), (28, 45));
        let m = layout.mip(1);
        assert_eq!((m.offset, m.pitch, m.slice, m.size), (1264, 12, 24, 96));
        let m = layout.mip(3);
        assert_eq!((m.offset, m.pitch, m.slice, m.size), (1376, 4, 4, 4));
    }
}
