use super::*;

const UNSUPPORTED: u64 = 0x887a0004;

unsafe extern "C" {
    pub(super) fn black_reserved_buffer12(gpu: *mut c_void, size: u64) -> *mut c_void;
    fn black_reserved_image12(
        gpu: *mut c_void,
        desc: *const u32,
        shape: *const u32,
        count: u32,
    ) -> *mut c_void;
    fn black_bind_pages12(
        gpu: *mut c_void,
        buffer: *mut c_void,
        image: *mut c_void,
        changes: *const [u32; 6],
        count: u32,
    ) -> i32;
    fn black_zero_page12(gpu: *mut c_void, dst: *mut c_void, to: u64, len: u64) -> i32;
    pub(super) fn black_tile12(
        gpu: *mut c_void,
        image: *mut c_void,
        buffer: *mut c_void,
        heap: *mut c_void,
        offset: u64,
        region: *const u32,
        store: i32,
    ) -> i32;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Level {
    start: u32,
    grid: [u32; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Page {
    heap: u64,
    index: u32,
}

// Large reservations keep only populated virtual pages. The software path
// addresses the mapped physical heap directly and never allocates holes.
pub(super) struct Reserved {
    shape: [u32; 3],
    levels: Vec<Level>,
    pages: BTreeMap<usize, Page>,
    count: usize,
    large: bool,
    desc: [u32; 13],
}

impl Reserved {
    pub(super) fn uses_storage(&self, key: u64) -> bool {
        self.pages.values().any(|page| page.heap == key)
    }

    fn new(mut d: [u32; 13]) -> Option<Self> {
        let (bytes, _) = layout::allocation(&d)?;
        if d[9] != 1 {
            return None;
        }
        let shape = match d[0] {
            1 => [65536, 1, 1],
            3 | 4
                if d[11] == 2
                    && d[12] & 2 == 0
                    && !matches!(d[8], 19..=22 | 44..=47 | 103..=105 | 130) =>
            {
                let block = if matches!(d[8], 70..=84 | 94..=99) {
                    4
                } else {
                    1
                };
                let (size, _) = layout::packed_rows(d[8], 1, 1)?;
                if !size.is_power_of_two() || block == 1 && matches!(d[8], 66 | 68 | 69 | 107..=109)
                {
                    return None;
                }
                let bits = (65536 / size).ilog2();
                let z = if d[0] == 4 { bits / 3 } else { 0 };
                let y = (bits - z) / 2;
                [block << (bits - y - z), block << y, 1 << z]
            }
            _ => return None,
        };
        let mips = if d[0] == 1 {
            1
        } else {
            layout::texture_mips(&d)?
        };
        d[7] = (mips << 16) | (d[7] & 65535);
        let layers = if d[0] == 3 { d[7] & 65535 } else { 1 };
        let depth = if d[0] == 4 { d[7] & 65535 } else { 1 };
        let mut levels = Vec::new();
        let mut total = 0u32;
        for i in 0..layers * mips {
            let mip = i % mips;
            let grid: [u32; 3] = if d[0] == 1 {
                [(bytes / ALIGN) as u32, 1, 1]
            } else {
                std::array::from_fn(|j| ([d[4], d[6], depth][j] >> mip).max(1).div_ceil(shape[j]))
            };
            levels.push(Level { start: total, grid });
            total = total.checked_add(grid.iter().product::<u32>())?;
            if total > 1 << 24 {
                return None;
            }
        }
        Some(Self {
            shape,
            levels,
            pages: BTreeMap::new(),
            count: total as usize,
            large: bytes > 1 << 30,
            desc: d,
        })
    }

    fn buffer_run(&self, first: usize) -> usize {
        let page = self.pages.get(&first).copied();
        let mut count = 1;
        while first + count < self.count {
            let next = page.map(|p| Page {
                index: p.index + count as u32,
                ..p
            });
            if self.pages.get(&(first + count)).copied() != next {
                break;
            }
            count += 1;
        }
        count
    }

    fn region(&self, coord: [u32; 4], size: Option<[u32; 4]>, dst: &mut Vec<usize>) -> Result<()> {
        let [x, y, z, sub] = coord;
        let l = self
            .levels
            .get(sub as usize)
            .ok_or("invalid tile subresource")?;
        let [w, h, d] = l.grid;
        if x >= w || y >= h || z >= d {
            return Err("tile coordinate out of bounds".into());
        }
        let start = l.start + x + w * (y + h * z);
        let [count, boxed, width, hd] = size.unwrap_or([1, 0, 0, 0]);
        let limit = self.count as u32;
        if boxed == 0 {
            if count > limit - start || dst.len() + count as usize > limit as usize {
                return Err("tile range out of bounds".into());
            }
            dst.extend(start as usize..(start + count) as usize);
        } else {
            let (height, depth) = (hd & 65535, hd >> 16);
            if width == 0
                || height == 0
                || depth == 0
                || width > w - x
                || height > h - y
                || depth > d - z
                || dst.len() + (width * height * depth) as usize > limit as usize
            {
                return Err("tile box out of bounds".into());
            }
            for k in 0..depth {
                for j in 0..height {
                    let row = start + (k * h + j) * w;
                    dst.extend(row as usize..(row + width) as usize);
                }
            }
        }
        Ok(())
    }
}

impl System {
    pub(in crate::win::d3d12) fn reserved12(
        &mut self,
        img: &mut Image,
        cpu: &Cpu,
        desc: [u32; 13],
        args: ResourceArgs,
    ) -> Result<u64> {
        if !check_iid(img, args.iid, args.out, Resource)? {
            return Ok(NO_INTERFACE);
        }
        if layout::allocation(&desc).is_none() || desc[0] != 1 && desc[11] != 2 {
            return Ok(INVALID);
        }
        let Some(info) = Reserved::new(desc) else {
            return Ok(UNSUPPORTED);
        };
        let status = if desc[0] == 1 {
            self.allocate_buffer12(img, cpu, false, true, desc, args)?
        } else {
            self.create_surface12(img, args, desc, [0; 5], 0, None)?
        };
        if status == 0 {
            if info.large && desc[0] != 1 {
                let id = img.read64(args.out)?;
                let g = &mut self.gpu12;
                g.surfaces.get_mut(&id).unwrap().raw = unsafe {
                    black_reserved_image12(
                        g.raw,
                        info.desc.as_ptr(),
                        info.shape.as_ptr(),
                        info.count as u32,
                    )
                };
            }
            self.gpu12
                .memory
                .reserved
                .insert(img.read64(args.out)?, info);
        }
        Ok(status)
    }

    pub(in crate::win::d3d12) fn release_tiles12(
        &mut self,
        img: &mut Image,
        id: u64,
    ) -> Result<()> {
        if let Some(info) = self.gpu12.memory.reserved.remove(&id) {
            for page in info.pages.into_values() {
                let mem = &mut self.gpu12.memory;
                let owner = mem.parents.get(&page.heap).unwrap_or(&page.heap);
                mem.blocks.get_mut(owner).unwrap().children -= 1;
                self.release_block12(img, page.heap)?;
            }
        }
        Ok(())
    }

    pub(in crate::win::d3d12) fn tile_mappings12(
        &mut self,
        img: &mut Image,
        cpu: &Cpu,
        copy: bool,
    ) -> Result<u64> {
        let [id, n, ptr, sp] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9], cpu.gpr[4]];
        // The lists before this call use the previous mappings.
        self.gpu12.flush_open()?;
        let mem = &mut self.gpu12.memory;
        let dst = mem
            .reserved
            .get(&id)
            .ok_or("missing D3D12 reserved destination")?;
        let mut indices = Vec::new();
        let mut changes = Vec::new();
        if copy {
            let src = mem
                .reserved
                .get(&ptr)
                .ok_or("missing D3D12 reserved source")?;
            let size = Some(words(img, img.read64(sp + 48)?)?);
            dst.region(words(img, n)?, size, &mut indices)?;
            let mut from = Vec::new();
            src.region(words(img, img.read64(sp + 40)?)?, size, &mut from)?;
            if src.shape != dst.shape || img.read64(sp + 56)? as u32 > 1 {
                return Err("incompatible D3D12 tile mappings".into());
            }
            changes.extend(
                indices
                    .iter()
                    .copied()
                    .zip(from.into_iter().map(|i| src.pages.get(&i).copied())),
            );
        } else {
            let sizes = img.read64(sp + 40)?;
            let heap = img.read64(sp + 48)?;
            let ranges = img.read64(sp + 56)? as u32;
            let flags = img.read64(sp + 64)?;
            let offsets = img.read64(sp + 72)?;
            let counts = img.read64(sp + 80)?;
            let n = n as u32;
            if n > 1 << 24 || ranges > 1 << 24 || img.read64(sp + 88)? as u32 > 1 {
                return Err("invalid D3D12 tile range count or flags".into());
            }
            if n == 1 && ptr == 0 && sizes == 0 {
                indices.extend(0..dst.count);
            } else {
                for i in 0..u64::from(n) {
                    let coord = if ptr == 0 {
                        [0; 4]
                    } else {
                        words(img, ptr.checked_add(i * 16).ok_or("tile pointer")?)?
                    };
                    let size = if sizes == 0 {
                        None
                    } else {
                        Some(words(img, sizes.checked_add(i * 16).ok_or("tile sizes")?)?)
                    };
                    dst.region(coord, size, &mut indices)?;
                }
            }
            let mut cursor = 0;
            for i in 0..u64::from(ranges) {
                let value = |p: u64, default| -> Result<u32> {
                    if p == 0 {
                        return Ok(default);
                    }
                    Ok(words::<1>(img, p.checked_add(i * 4).ok_or("tile range pointer")?)?[0])
                };
                let flag = value(flags, 0)?;
                let count = value(counts, (indices.len() - cursor) as u32)? as usize;
                let base = value(offsets, 0)?;
                if count > indices.len() - cursor || !matches!(flag, 0 | 1 | 2 | 4) {
                    return Err("invalid D3D12 tile range".into());
                }
                if flag == 0 || flag == 4 {
                    let h = mem
                        .blocks
                        .get(&heap)
                        .filter(|h| h.refs != 0 && h.desc.props[0] == DEFAULT)
                        .ok_or("invalid D3D12 tile heap")?;
                    let deny = if dst.desc[0] == 1 {
                        4
                    } else if dst.desc[12] & 3 != 0 {
                        64
                    } else {
                        128
                    };
                    if h.desc.flags & deny != 0
                        || u64::from(base) + if flag == 4 { 1 } else { count as u64 }
                            > h.desc.size / ALIGN
                    {
                        return Err("D3D12 tile heap range out of bounds".into());
                    }
                }
                for (j, &index) in indices[cursor..cursor + count].iter().enumerate() {
                    if flag != 2 {
                        let page = (flag != 1).then(|| Page {
                            heap,
                            index: base + if flag == 4 { 0 } else { j as u32 },
                        });
                        changes.push((index, page));
                    }
                }
                cursor += count;
            }
            if cursor != indices.len() {
                return Err("incomplete D3D12 tile mappings".into());
            }
            if changes.iter().any(|(_, p)| p.is_some()) {
                let h = mem.blocks.get_mut(&heap).unwrap();
                if h.desc.lazy(self.gpu12.raw) {
                    for page in changes.iter_mut().filter_map(|(_, p)| p.as_mut()) {
                        let (key, offset) = mem
                            .backing(self.gpu12.raw, heap, u64::from(page.index) * ALIGN, ALIGN)
                            .ok_or("D3D12 tile backing allocation failed")?;
                        page.heap = key;
                        page.index = (offset / ALIGN) as u32;
                    }
                } else if h.raw.is_null() {
                    vk(
                        unsafe {
                            black_heap_create12(self.gpu12.raw, DEFAULT, h.desc.size, 1, &mut h.raw)
                        },
                        "tile backing",
                    )?;
                }
            }
        }
        let dst = mem.reserved.get_mut(&id).unwrap();
        if dst.large {
            let buffer = mem.blocks.get(&id).map_or(std::ptr::null_mut(), |b| b.raw);
            let image = self
                .gpu12
                .surfaces
                .get(&id)
                .map_or(std::ptr::null_mut(), |s| s.raw);
            if !buffer.is_null() || !image.is_null() {
                let unique: BTreeMap<_, _> = changes.iter().copied().collect();
                let binds: Vec<_> = unique
                    .into_iter()
                    .map(|(index, page)| {
                        let (sub, [x, y, z]) = if dst.desc[0] == 1 {
                            (0, [0; 3])
                        } else {
                            dst.tile_origin(index as u32)
                        };
                        [index as u32, u32::from(page.is_some()), sub, x, y, z]
                    })
                    .collect();
                vk(
                    unsafe {
                        black_bind_pages12(
                            self.gpu12.raw,
                            buffer,
                            image,
                            binds.as_ptr(),
                            binds.len() as u32,
                        )
                    },
                    "sparse residency",
                )?;
            }
        }
        let mut retired = std::collections::BTreeSet::new();
        for (index, page) in changes {
            if let Some(p) = page {
                mem.blocks
                    .get_mut(mem.parents.get(&p.heap).unwrap_or(&p.heap))
                    .unwrap()
                    .children += 1;
            }
            let old = match page {
                Some(p) => dst.pages.insert(index, p),
                None => dst.pages.remove(&index),
            };
            if let Some(p) = old {
                mem.blocks
                    .get_mut(mem.parents.get(&p.heap).unwrap_or(&p.heap))
                    .unwrap()
                    .children -= 1;
                retired.insert(p.heap);
            }
        }
        for heap in retired {
            self.release_block12(img, heap)?;
        }
        Ok(0)
    }
}

impl Graphics {
    pub(in crate::win::d3d12) fn tiling12(&self, img: &mut Image, cpu: &Cpu) -> Result<u64> {
        let [id, total, packed, sp] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9], cpu.gpr[4]];
        let Some(r) = self.memory.reserved.get(&id) else {
            if total != 0 {
                put32(img, total, 0)?;
            }
            return Ok(0);
        };
        let shape = img.read64(sp + 40)?;
        let count = img.read64(sp + 48)?;
        let first = img.read64(sp + 56)? as u32 as usize;
        let out = img.read64(sp + 64)?;
        if total != 0 {
            put32(img, total, r.count as u32)?;
        }
        if packed != 0 {
            put_words(img, packed, &[r.desc[7] >> 16, 0, 0])?;
        }
        if shape != 0 {
            put_words(img, shape, &r.shape)?;
        }
        if count != 0 {
            let n = (words::<1>(img, count)?[0] as usize).min(r.levels.len().saturating_sub(first));
            if out != 0 {
                img.writable(out, n * 12)?;
                for (i, level) in r.levels.iter().skip(first).take(n).enumerate() {
                    let [x, y, z] = level.grid;
                    put_words(img, out + i as u64 * 12, &[x, y | (z << 16), level.start])?;
                }
            }
            put32(img, count, n as u32)?;
        }
        Ok(0)
    }

    pub(in crate::win::d3d12) fn sync_tiles12(&self, store: bool) -> Result<bool> {
        for (&id, r) in &self.memory.reserved {
            let buffer = if r.desc[0] == 1 {
                self.memory.blocks[&id].raw
            } else {
                std::ptr::null_mut()
            };
            if r.large {
                let image = self
                    .surfaces
                    .get(&id)
                    .map_or(std::ptr::null_mut(), |s| s.raw);
                if buffer.is_null() && image.is_null() {
                    continue;
                }
                for (&idx, p) in &r.pages {
                    let (sub, [x, y, z]) = if r.desc[0] == 1 {
                        (0, [0; 3])
                    } else {
                        r.tile_origin(idx as u32)
                    };
                    let [w, h, d] = r.shape;
                    let region = [sub, x, y, z, w, h, d];
                    let heap = self.memory.blocks[&p.heap].raw;
                    let offset = u64::from(p.index) * ALIGN;
                    let rc = unsafe {
                        if !buffer.is_null() {
                            let logical = idx as u64 * ALIGN;
                            if store {
                                black_heap_copy12(
                                    self.raw,
                                    heap,
                                    offset,
                                    buffer,
                                    logical,
                                    ALIGN,
                                    std::ptr::null(),
                                )
                            } else {
                                black_heap_copy12(
                                    self.raw,
                                    buffer,
                                    logical,
                                    heap,
                                    offset,
                                    ALIGN,
                                    std::ptr::null(),
                                )
                            }
                        } else {
                            black_tile12(
                                self.raw,
                                image,
                                buffer,
                                heap,
                                offset,
                                region.as_ptr(),
                                i32::from(store),
                            )
                        }
                    };
                    vk(rc, "sparse tile transfer")?;
                }
                continue;
            }
            for (sub, level) in r.levels.iter().enumerate() {
                let [w, h, d] = level.grid;
                let [x, y, z] = r.shape;
                let (image, local) = if let Some(s) = self.surfaces.get(&id) {
                    if s.layers > 1 {
                        (self.surfaces[&s.layer_handle(sub as u32)?].raw, 0)
                    } else {
                        (s.raw, sub as u32)
                    }
                } else {
                    (std::ptr::null_mut(), 0)
                };
                let mut next = 0;
                while next < w * h * d {
                    let i = next;
                    let idx = (level.start + i) as usize;
                    let page = r.pages.get(&idx).copied();
                    let run = if buffer.is_null() {
                        1
                    } else {
                        r.buffer_run(idx) as u32
                    };
                    next += run;
                    if store && page.is_none() {
                        continue;
                    }
                    let (heap, off) = page.map_or((std::ptr::null_mut(), 0), |p| {
                        (self.memory.blocks[&p.heap].raw, u64::from(p.index) * ALIGN)
                    });
                    let region = [
                        local,
                        i % w * x,
                        i / w % h * y,
                        i / (w * h) * z,
                        x * run,
                        y,
                        z,
                    ];
                    vk(
                        unsafe {
                            black_tile12(
                                self.raw,
                                image,
                                buffer,
                                heap,
                                off,
                                region.as_ptr(),
                                i32::from(store),
                            )
                        },
                        "reserved tile transfer",
                    )?;
                }
            }
        }
        Ok(!self.memory.reserved.is_empty())
    }
}

pub(in crate::win::d3d12) enum TileCopy {
    Buffer(Operation),
    Texture {
        surface: surfaces::Reference,
        linear: Reference,
        offset: u64,
        upload: bool,
        indices: Box<[u32]>,
    },
}

impl Reserved {
    fn tile_origin(&self, index: u32) -> (u32, [u32; 3]) {
        let sub = self.levels.partition_point(|l| l.start <= index) - 1;
        let level = self.levels[sub];
        let i = index - level.start;
        let [w, h, _] = level.grid;
        let [x, y, z] = self.shape;
        (sub as u32, [i % w * x, i / w % h * y, i / (w * h) * z])
    }
}

impl Graphics {
    pub(in crate::win::d3d12) fn copy_tiles(&mut self, img: &Image, cpu: &Cpu) -> Result<()> {
        let [id, start, size, sp] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9], cpu.gpr[4]];
        let [lo, hi, off, high, flags] = words(img, sp.checked_add(40).ok_or("D3D12 tile stack")?)?;
        let buffer = u64::from(lo) | u64::from(hi) << 32;
        let offset = u64::from(off) | u64::from(high) << 32;
        if self.in_pass() || id == buffer || flags > 5 || !offset.is_multiple_of(512) {
            return Err("invalid D3D12 CopyTiles arguments".into());
        }
        // NONE also copies from the tiled resource into the linear buffer.
        let upload = flags & 2 != 0;
        let mem = &self.memory;
        let tiled = mem
            .reserved
            .get(&id)
            .ok_or("missing D3D12 tiled resource")?;
        let mut indices = Vec::new();
        tiled.region(words(img, start)?, Some(words(img, size)?), &mut indices)?;
        if indices.is_empty() {
            return Ok(());
        }
        let len = indices.len() as u64 * ALIGN;
        let linear = mem.reference(buffer)?;
        let r = &mem.regions[&buffer];
        if !r.range(offset, len)
            || mem.blocks[&r.block].desc.props[0] == if upload { READBACK } else { UPLOAD }
        {
            return Err("invalid D3D12 CopyTiles linear buffer".into());
        }
        let op = if tiled.desc[0] == 1 {
            // A buffer has a single row of tiles, including the padded last page.
            let target = mem.reference(id)?;
            let base = indices[0] as u64 * ALIGN;
            let (dst, to, src, from) = if upload {
                (target, base, linear, offset)
            } else {
                (linear, offset, target, base)
            };
            TileCopy::Buffer(Operation::Copy {
                dst,
                to,
                src,
                from,
                len,
            })
        } else {
            TileCopy::Texture {
                surface: self.surfaces[&id].key,
                linear,
                offset,
                upload,
                indices: indices.into_iter().map(|i| i as u32).collect(),
            }
        };
        self.record(Command::Tiles(Box::new(op)))
            .map_err(Into::into)
    }

    pub(in crate::win::d3d12) fn execute_tiles(
        &mut self,
        op: &TileCopy,
        img: &dyn Guest,
    ) -> Result<()> {
        use super::super::regions::{Area, Footprint};
        match *op {
            TileCopy::Buffer(ref copy) => {
                self.memory
                    .execute(self.raw, img, copy, 0, std::ptr::null_mut())?;
            }
            TileCopy::Texture {
                surface,
                linear,
                offset,
                upload,
                ref indices,
            } => {
                let s = self
                    .surfaces
                    .get(&surface.handle)
                    .filter(|s| s.key == surface)
                    .ok_or("expired D3D12 CopyTiles texture")?;
                let tiled = &self.memory.reserved[&surface.handle];
                let paged = tiled.large && s.raw.is_null();
                let shape = tiled.shape;
                let format = s.desc[8];
                let (pitch, rows) = layout::packed_rows(format, shape[0], shape[1])
                    .ok_or("invalid D3D12 tile layout")?;
                let state = if upload { COPY_DEST } else { COPY_SOURCE };
                for (n, &index) in indices.iter().enumerate() {
                    let (sub, origin) = self.memory.reserved[&surface.handle].tile_origin(index);
                    let (slice, mip) = if s.layers > 1 {
                        (&self.surfaces[&s.layer_handle(sub)?], 0)
                    } else {
                        (s, sub)
                    };
                    let extent = slice
                        .copy_extent(mip)
                        .ok_or("invalid D3D12 tiled subresource")?;
                    // Edge tiles keep the full row and slice strides in the linear buffer.
                    let size = std::array::from_fn(|j| (extent[j] - origin[j]).min(shape[j]));
                    let area = Area {
                        src: if upload { [0; 3] } else { origin },
                        dst: if upload { origin } else { [0; 3] },
                        size,
                    };
                    let footprint = Footprint {
                        offset: offset + n as u64 * ALIGN,
                        pitch,
                        rows,
                        format,
                        size: shape,
                        len: ALIGN,
                    };
                    if paged {
                        slice.copy_access(state, mip)?;
                        self.memory.paged_box(
                            self.raw,
                            img,
                            surface.handle,
                            mip,
                            linear,
                            footprint,
                            area,
                            upload,
                        )?;
                        continue;
                    }
                    self.memory.transfer_box(
                        self.raw,
                        img,
                        slice.region_target(mip, state)?,
                        mip,
                        linear,
                        footprint,
                        area,
                        upload,
                    )?;
                }
            }
        }
        Ok(())
    }
}

#[test]
fn buffer_runs_stop_at_holes_heap_changes_and_reused_pages() {
    let mut r = Reserved::new([1, 0, 0, 0, 7 * 65536, 0, 1, 0x10001, 0, 1, 0, 1, 0]).unwrap();
    let page = |heap, index| Some(Page { heap, index });
    for (i, p) in [page(1, 2), page(1, 3), page(1, 3), page(2, 4), page(2, 5)]
        .into_iter()
        .enumerate()
    {
        r.pages.insert(i + 2, p.unwrap());
    }
    assert_eq!(r.buffer_run(0), 2);
    assert_eq!(r.buffer_run(2), 2);
    assert_eq!(r.buffer_run(4), 1);
    assert_eq!(r.buffer_run(5), 2);
}

#[test]
fn tile_boxes_preserve_row_stride_layer_and_mip() {
    let t = Reserved::new([3, 0, 0, 0, 512, 0, 384, 0x20002, 28, 1, 0, 2, 0]).unwrap();
    assert_eq!(t.shape, [128, 128, 1]);
    assert_eq!(t.count, 32);
    let mut dst = Vec::new();
    t.region([1, 1, 0, 2], Some([4, 1, 2, 0x10002]), &mut dst)
        .unwrap();
    assert_eq!(dst, [21, 22, 25, 26]);
    assert_eq!(t.tile_origin(21), (2, [128, 128, 0]));
    assert_eq!(t.tile_origin(29), (3, [128, 0, 0]));
    assert!(
        t.region([3, 0, 0, 2], Some([2, 1, 2, 0x10001]), &mut dst)
            .is_err()
    );
    assert!(t.region([0, 0, 0, 4], None, &mut dst).is_err());
    assert!(
        t.region([1, 1, 0, 3], Some([2, 0, 0, 0]), &mut dst)
            .is_err()
    );
    let bc = Reserved::new([3, 0, 0, 0, 512, 0, 256, 0x10001, 71, 1, 0, 2, 0]).unwrap();
    assert_eq!(bc.shape, [512, 256, 1]);
    assert_eq!(bc.count, 1);
}

#[cfg(all(test, black_mac_vulkan))]
#[test]
#[ignore = "requires BLACK_OFFSCREEN=1 and tools/build-probe resourceviews12"]
fn resourceviews12_pe() {
    let f = std::fs::read("target/resourceviews12.exe").unwrap();
    assert_eq!(
        crate::run(&f, true, false, true, None).unwrap().1,
        Ok(0x1204a11a)
    );
}

impl Memory {
    pub(in crate::win::d3d12) fn paged_image(&self, handle: u64) -> bool {
        self.reserved.get(&handle).is_some_and(|t| t.large)
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::win::d3d12) fn paged_box(
        &mut self,
        raw: *mut c_void,
        img: &dyn Guest,
        id: u64,
        sub: u32,
        linear: Reference,
        f: super::super::regions::Footprint,
        area: super::super::regions::Area,
        upload: bool,
    ) -> Result<()> {
        let state = if upload { COPY_SOURCE } else { COPY_DEST };
        let (h, r) = self.access(linear, state, state, false)?;
        let base = r.offset + f.offset;
        let source = if h.desc.props[0] == UPLOAD {
            Some(img.bytes(h.guest + base, f.len as usize)?)
        } else {
            None
        };
        if !upload {
            if h.desc.props[0] == READBACK {
                h.mark(base, f.len);
            } else {
                r.checks.write(base, f.len, None);
            }
        }
        let copy = |pos, offset: u64, len| {
            let page = (id, pos);
            let regular = (linear.handle, base + offset);
            let (dst, src) = if upload {
                (page, regular)
            } else {
                (regular, page)
            };
            self.page_copy(
                raw,
                dst,
                src,
                len,
                source.map(|bytes| &bytes[offset as usize..]),
            )
        };
        let t = &self.reserved[&id];
        let [tw, th, td] = t.shape;
        let Level {
            start,
            grid: [gw, gh, _],
        } = t.levels[sub as usize];
        let [left, top, front] = if upload { area.dst } else { area.src };
        let [width, height, depth] = area.size;
        let block = super::super::regions::block_size(f.format);
        let bytes = layout::packed_rows(f.format, 1, 1).unwrap().0;
        let page = |x, y, z| u64::from(start + x / tw + gw * (y / th + gh * (z / td))) * ALIGN;
        if area.size == t.shape
            && left % tw == 0
            && top % th == 0
            && front % td == 0
            && f.pitch == tw / block * bytes
            && f.rows == th / block
        {
            return copy(page(left, top, front), 0, ALIGN);
        }
        for z in front..front + depth {
            for y in (top..top + height).step_by(block as usize) {
                let row = u64::from(z - front) * u64::from(f.rows) + u64::from((y - top) / block);
                let mut x = left;
                while x < left + width {
                    let n = (left + width - x).min(tw - x % tw);
                    let line = (z % td) * (th / block) + (y % th) / block;
                    let inside = (line * (tw / block) + (x % tw) / block) * bytes;
                    let offset = row * u64::from(f.pitch) + u64::from((x - left) / block * bytes);
                    copy(
                        page(x, y, z) + u64::from(inside),
                        offset,
                        u64::from(n.div_ceil(block) * bytes),
                    )?;
                    x += n;
                }
            }
        }
        Ok(())
    }

    fn physical(&self, id: u64, pos: u64) -> Option<(*mut c_void, u64)> {
        if let Some(r) = self.regions.get(&id) {
            let h = &self.blocks[&r.block];
            if !h.raw.is_null() {
                return Some((h.raw, pos));
            }
        }
        let page = self.reserved[&id].pages.get(&((pos / ALIGN) as usize))?;
        Some((
            self.blocks[&page.heap].raw,
            u64::from(page.index) * ALIGN + pos % ALIGN,
        ))
    }

    pub(super) fn page_copy(
        &self,
        raw: *mut c_void,
        (dst, to): (u64, u64),
        (src, from): (u64, u64),
        len: u64,
        upload: Option<&[u8]>,
    ) -> Result<()> {
        let mut cursor = 0;
        while cursor < len {
            let (a, b) = (from + cursor, to + cursor);
            let size = (len - cursor).min(ALIGN - a % ALIGN).min(ALIGN - b % ALIGN);
            if let Some((dest, y)) = self.physical(dst, b) {
                let rc = match self.physical(src, a) {
                    None => unsafe { black_zero_page12(raw, dest, y, size) },
                    Some((input, x)) if input == dest && x == y => 0,
                    Some((input, x)) => unsafe {
                        black_heap_copy12(
                            raw,
                            dest,
                            y,
                            input,
                            x,
                            size,
                            upload.map_or(std::ptr::null(), |bytes| {
                                bytes[cursor as usize..].as_ptr()
                            }),
                        )
                    },
                };
                vk(rc, "paged resource copy")?;
            }
            cursor += size;
        }
        Ok(())
    }
}

#[test]
fn large_reservations_track_only_mapped_pages() {
    let mut r = Reserved::new([1, 0, 0, 0, 65536, 1, 1, 0x10001, 0, 1, 0, 1, 0]).unwrap();
    assert!(r.large && r.pages.is_empty());
    assert_eq!(r.count, 65537);
    let mut indices = Vec::new();
    r.region([65535, 0, 0, 0], Some([2, 0, 0, 0]), &mut indices)
        .unwrap();
    assert_eq!(indices, [65535, 65536]);
    r.pages.insert(indices[1], Page { heap: 3, index: 7 });
    assert_eq!(r.pages.len(), 1);
    let t = Reserved::new([3, 0, 0, 0, 16384, 0, 16384, 0x10002, 28, 1, 0, 2, 0]).unwrap();
    assert!(t.large && t.pages.is_empty());
    assert_eq!(t.tile_origin(32767), (1, [16256, 16256, 0]));
}
