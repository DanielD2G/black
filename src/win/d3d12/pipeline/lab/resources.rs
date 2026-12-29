use super::*;
use std::{cell::Cell, collections::HashMap, rc::Rc};

pub(in crate::win::d3d12) struct Resources<'a> {
    pub image: &'a Image,
    pub display: [u32; 2],
    pub memory: &'a mut memory::Memory,
    pub uploads: &'a Uploads,
    pub roots: &'a roots::Roots,
    pub surfaces: &'a mut surfaces::Surfaces,
}

#[derive(Clone, Copy, PartialEq)]
enum Origin {
    Empty,
    Cpu,
    Local,
    Remote(u32),
}

pub(in crate::win::d3d12) struct Snapshot {
    desc: [u32; 3],
    depth: u32,
    levels: u32,
    layers: u32,
    origin: Rc<Cell<Origin>>,
    version: u64,
    local_version: Cell<u64>,
    data: Vec<u8>,
    last_sent: Cell<Option<u64>>,
    rows: Option<[u32; 2]>,
}

pub(super) fn bytes([w, h, format]: [u32; 3]) -> usize {
    layout::packed_rows(format, w, h).map_or(0, |(row, rows)| row as usize * rows as usize)
}

fn mip_offset([w, h, format]: [u32; 3], count: u32) -> usize {
    let mut length = 0usize;
    for mip in 0..count {
        length = length.next_multiple_of(4) + bytes([(w >> mip).max(1), (h >> mip).max(1), format]);
    }
    length
}

pub(super) fn extended_bytes(
    desc @ [w, h, format]: [u32; 3],
    depth: u32,
    levels: u32,
) -> Option<usize> {
    if !(1..=4096).contains(&w) || !(1..=4096).contains(&h) {
        return None;
    }
    if depth != 0 {
        if levels != 1 || depth > 2048 {
            return None;
        }
        surfaces::volume_family(format, w, h, 0x10000 | depth, 0)?;
        return bytes(desc).checked_mul(depth as usize);
    }
    if !(2..=w.max(h).ilog2() + 1).contains(&levels)
        || (!matches!(format, 9..=11 | RG32_FLOAT | R32_FLOAT | 24 | 26..=29 | 56 | 87 | 90 | 91)
            && layout::sample_family(format).is_none())
    {
        return None;
    }
    Some(mip_offset(desc, levels))
}

pub(super) fn row_format(format: u32) -> bool {
    matches!(format, 27..=29 | 48 | 49 | 60 | 61 | 87 | 90 | 91)
}

fn changed_rows(old: &[u8], src: &[u8], row: usize, pitch: usize) -> [usize; 2] {
    let equal = |y: usize| old[y * row..y * row + row] == src[y * pitch..y * pitch + row];
    let mut end = old.len() / row;
    let mut start = 0;
    while start < end && equal(start) {
        start += 1;
    }
    while end > start && equal(end - 1) {
        end -= 1;
    }
    [start, end]
}

impl Snapshot {
    pub fn new(w: u32, h: u32, format: u32, depth: u32, levels: u32) -> Self {
        Self {
            desc: [w, h, format],
            depth,
            levels,
            layers: 1,
            origin: Rc::new(Cell::new(Origin::Empty)),
            version: 0,
            local_version: Cell::new(0),
            data: Vec::new(),
            last_sent: Cell::new(None),
            rows: None,
        }
    }

    pub fn with_layers(mut self, layers: u32) -> Self {
        self.layers = layers;
        self
    }
    fn subresource(&self, index: u32) -> Result<(u32, u32, usize)> {
        if index >= self.levels * self.layers {
            return Err("invalid display mip index".into());
        }
        let [w, h, _] = self.desc;
        if index == 0 {
            return Ok((w, h, 0));
        }
        let mip = index % self.levels;
        let layer = index / self.levels;
        let start = if layer == 0 {
            0
        } else {
            layer as usize * mip_offset(self.desc, self.levels)
        };
        Ok((
            (w >> mip).max(1),
            (h >> mip).max(1),
            start + mip_offset(self.desc, mip).next_multiple_of(4),
        ))
    }

    pub fn invalidate(&self) {
        self.origin.set(Origin::Local);
        self.local_version.set(0);
    }

    pub fn remote(&self) -> bool {
        matches!(self.origin.get(), Origin::Remote(_))
    }

    pub fn stale_local(&self) -> bool {
        match self.origin.get() {
            Origin::Cpu => self.local_version.get() != self.version,
            Origin::Remote(_) => true,
            _ => false,
        }
    }

    pub fn sync_local(&self) {
        self.local_version.set(self.version);
    }

    pub(in crate::win::d3d12) fn copy_from(
        &mut self,
        src: Option<&Self>,
        from: u32,
        to: u32,
        local: bool,
    ) -> Result<()> {
        let src = src.ok_or("missing D3D12 copy source")?;
        if local && (src.origin.get() == Origin::Local || self.origin.get() == Origin::Local) {
            self.invalidate();
            return Ok(());
        }
        if !matches!(src.origin.get(), Origin::Cpu | Origin::Empty)
            || !matches!(self.origin.get(), Origin::Cpu | Origin::Empty)
        {
            return Err("unsupported D3D12 display GPU image copy".into());
        }
        let (w, h, offset) = src.subresource(from)?;
        let (dw, dh, _) = self.subresource(to)?;
        let (row, rows) =
            layout::packed_rows(src.desc[2], w, h).ok_or("invalid D3D12 display copy format")?;
        if (w, h, src.depth) != (dw, dh, self.depth)
            || layout::packed_rows(self.desc[2], w, h) != Some((row, rows))
        {
            return Err("invalid D3D12 display copy extent".into());
        }
        let len = row as usize * rows as usize * src.depth.max(1) as usize;
        if src.origin.get() == Origin::Empty {
            if self.origin.get() == Origin::Empty {
                return Ok(());
            }
            let (_, _, start) = self.subresource(to)?;
            self.data
                .get_mut(start..start + len)
                .ok_or("short D3D12 destination snapshot")?
                .fill(0);
            self.version += 1;
            self.rows = None;
            return Ok(());
        }
        let data = src
            .data
            .get(offset..offset + len)
            .ok_or("short D3D12 source snapshot")?;
        self.write(data, row as usize, to)
    }

    pub(super) fn copy_cpu(
        &self,
        mem: &mut memory::Memory,
        op: &memory::Operation,
    ) -> Result<bool> {
        if !matches!(self.origin.get(), Origin::Cpu | Origin::Empty) {
            return Ok(false);
        }
        let memory::Operation::Texture {
            pitch,
            len,
            upload: false,
            mip,
            ..
        } = *op
        else {
            return Err("invalid D3D12 readback destination".into());
        };
        let format = self.desc[2];
        let (w, h, start) = self.subresource(mip)?;
        let (row, rows) =
            layout::packed_rows(format, w, h).ok_or("invalid display texture format")?;
        if layout::transfer_len_3d(format, w, h, self.depth.max(1), pitch) != Some(len) {
            return Err("invalid CPU texture copy extent".into());
        }
        let dest = mem.readback(op)?;
        if self.origin.get() == Origin::Empty {
            for line in dest.chunks_mut(pitch as usize) {
                line[..row as usize].fill(0);
            }
        } else {
            let size = row as usize * rows as usize * self.depth.max(1) as usize;
            let pixels = self
                .data
                .get(start..start + size)
                .ok_or("short D3D12 texture snapshot")?;
            readback::place(dest, row as usize, pitch as usize, 0, pixels);
        }
        Ok(true)
    }

    pub fn write(&mut self, bytes: &[u8], pitch: usize, mip: u32) -> Result<()> {
        let (width, height, offset) = self.subresource(mip)?;
        let format = self.desc[2];
        let (row, rows) =
            layout::packed_rows(format, width, height).ok_or("invalid display texture format")?;
        let (row, h) = (row as usize, rows as usize * self.depth.max(1) as usize);
        if pitch < row || pitch > u32::MAX as usize || bytes.len() < pitch * (h - 1) + row {
            return Err("incomplete D3D12 display upload".into());
        }
        self.rows = None;
        if self.levels > 1 || self.layers > 1 {
            if self.data.is_empty() {
                let stride = if self.levels == 1 {
                    mip_offset(self.desc, 1)
                } else {
                    extended_bytes(self.desc, self.depth, self.levels)
                        .ok_or("invalid display mip chain")?
                };
                let size = stride
                    .checked_mul(self.layers as usize)
                    .ok_or("invalid display array length")?;
                self.data
                    .try_reserve_exact(size)
                    .map_err(|_| "insufficient memory for D3D12 mip data")?;
                self.data.resize(size, 0);
            }
            let target = &mut self.data[offset..offset + row * h];
            if row == pitch {
                target.copy_from_slice(&bytes[..row * h]);
            } else {
                for (dst, src) in target.chunks_exact_mut(row).zip(bytes.chunks(pitch)) {
                    dst.copy_from_slice(&src[..row]);
                }
            }
        } else if self.remote() && self.depth == 0 && pitch == row && self.data == bytes[..row * h]
        {
            // Replay the cached upload, even if the GPU has since modified its destination.
            self.origin.set(Origin::Cpu);
            return Ok(());
        } else if self.depth == 0
            && row_format(format)
            && row * h >= MAX
            && h > 1
            && self.origin.get() == Origin::Cpu
            && self.data.len() == row * h
        {
            let [start, end] = changed_rows(&self.data, bytes, row, pitch);
            if end - start < h {
                self.rows = Some([start as u32, (end - start) as u32]);
            }
            if end != start {
                let dst = &mut self.data[start * row..end * row];
                if pitch == row {
                    dst.copy_from_slice(&bytes[start * row..end * row]);
                } else {
                    for (line, src) in dst
                        .chunks_exact_mut(row)
                        .zip(bytes[start * pitch..].chunks(pitch))
                    {
                        line.copy_from_slice(&src[..row]);
                    }
                }
            }
        } else {
            self.data.clear();
            self.data.reserve(row * h);
            if row == pitch {
                self.data.extend_from_slice(&bytes[..row * h]);
            } else {
                for src in bytes.chunks(pitch).take(h) {
                    self.data.extend_from_slice(&src[..row]);
                }
            }
        }
        self.version += 1;
        self.origin.set(Origin::Cpu);
        Ok(())
    }
}

struct Entry {
    slot: u32,
    version: u64,
    used: u32,
    size: usize,
    owner: std::rc::Weak<Cell<Origin>>,
}

#[derive(Clone, Copy, Default)]
struct Evicted {
    serial: u64,
    version: u64,
    format: u32,
    used: u32,
}

const HISTORY: usize = 256;

#[derive(Default)]
pub(super) struct Cache {
    evicted: Vec<Evicted>,
    slots: HashMap<(u64, u32), Entry>,
    free: Vec<u32>,
    allocated: usize,
    slot_limit: usize,
    byte_limit: usize,
    pub(super) uploads: u64,
    pub(super) bytes: u64,
}

impl Cache {
    fn changed_rows(&self, key: (u64, u32), upload: &Snapshot) -> Option<[u32; 2]> {
        let rows = upload.rows?;
        let old = self.slots.get(&key)?;
        // Evictions and intermediate CPU writes require a complete replacement.
        (old.version.checked_add(1) == Some(upload.version)
            && old.size == upload.data.len()
            && upload.origin.get() == Origin::Cpu
            && row_format(key.1))
        .then_some(rows)
    }

    fn staging_key(&self, serial: u64, version: u64, sequence: u32, shape: u32) -> (u64, u32) {
        // Multiple uploads in one batch need distinct staging images until their copies execute.
        // Keep a whole chain and its differently sized mip uploads in distinct cache slots.
        debug_assert!(shape < 16);
        let mut key = (serial, u32::MAX - shape);
        while self
            .slots
            .get(&key)
            .is_some_and(|slot| slot.used == sequence && slot.version != version)
        {
            key.1 -= 16;
        }
        key
    }

    fn acquire(
        &mut self,
        key: (u64, u32),
        version: u64,
        sequence: u32,
        size: usize,
        mut release: impl FnMut(u32) -> Result<()>,
    ) -> Result<(u32, bool)> {
        if let Some(entry) = self.slots.get_mut(&key) {
            let changed = entry.version != version;
            if changed && entry.used == sequence {
                return Err("D3D12 display texture changed during a draw batch".into());
            }
            entry.used = sequence;
            entry.version = version;
            return Ok((entry.slot, changed));
        }
        if size > MAX_TEXTURE_BYTES {
            return Err("oversized D3D12 display texture".into());
        }
        if self.slot_limit == 0 {
            self.slot_limit = 256;
            self.byte_limit = 256 << 20;
        }
        while self.slots.len() >= self.slot_limit || self.allocated + size > self.byte_limit {
            let mut oldest = sequence;
            let mut candidate = None;
            for (&id, v) in &self.slots {
                if v.used < oldest
                    && !v
                        .owner
                        .upgrade()
                        .is_some_and(|origin| matches!(origin.get(), Origin::Remote(_)))
                {
                    oldest = v.used;
                    candidate = Some(id);
                }
            }
            // An exact refault needs headroom for the remaining textures of this batch.
            let recent = sequence.saturating_sub(2);
            let refault = self.slots.len() < self.slot_limit
                && self.allocated + size <= MAX_TEXTURE_BYTES
                && oldest >= recent
                && self
                    .evicted
                    .get(key.0 as usize % HISTORY)
                    .is_some_and(|old| {
                        old.format != 0
                            && old.serial == key.0
                            && old.format == key.1
                            && old.version == version
                            && old.used >= recent
                    });
            let Some(id) = candidate.filter(|_| !refault) else {
                let count = self.slots.len();
                let total = self.allocated + size;
                if count >= MAX_TEXTURES || total > MAX_TEXTURE_BYTES {
                    return Err(format!(
                        "too many simultaneous D3D12 display textures slots={count} bytes={} request={size} batch={sequence}",
                        self.allocated
                    ));
                }
                if count >= self.slot_limit {
                    self.slot_limit = (2 * self.slot_limit).min(MAX_TEXTURES);
                }
                if total > self.byte_limit {
                    self.byte_limit = (2 * self.byte_limit).max(total).min(MAX_TEXTURE_BYTES);
                }
                eprintln!(
                    "compat D3D12 texture cache slots={count}/{} bytes={total}/{} batch={sequence}",
                    self.slot_limit, self.byte_limit
                );
                break;
            };
            let old = self.slots.remove(&id).unwrap();
            release(old.slot)?;
            if id.1 != 0 && self.byte_limit < MAX_TEXTURE_BYTES {
                if self.evicted.is_empty() {
                    self.evicted.resize(HISTORY, Evicted::default());
                }
                self.evicted[id.0 as usize % HISTORY] = Evicted {
                    serial: id.0,
                    version: old.version,
                    format: id.1,
                    used: old.used,
                };
            }
            self.allocated -= old.size;
            self.free.push(old.slot);
        }
        let slot = self.free.pop().unwrap_or(self.slots.len() as u32 + 1);
        self.allocated += size;
        self.slots.insert(
            key,
            Entry {
                slot,
                version,
                used: sequence,
                size,
                owner: Default::default(),
            },
        );
        Ok((slot, true))
    }
}

impl Client {
    pub(in crate::win::d3d12) fn stage_source(
        &mut self,
        gpu: *mut c_void,
        source: &mut surfaces::Surface,
    ) -> Result<()> {
        let Some(image) = source.snapshot.as_deref() else {
            return source.require_local();
        };
        if !image.stale_local() {
            return source.require_local();
        }
        if image.remote() || image.layers != 1 || image.data.is_empty() {
            return Err("unavailable D3D12 local compute texture".into());
        }
        let texture = source.allocate_local(gpu)?;
        let image = source.snapshot.as_deref_mut().unwrap();
        let size = image.data.len();
        self.staging.reserve(gpu, size)?;
        vk(
            unsafe {
                black_lab_texture12(
                    gpu,
                    texture,
                    self.staging.raw,
                    self.staging.cursor,
                    0,
                    image.data.as_ptr(),
                    size,
                    0,
                    0,
                )
            },
            "local compute texture upload",
        )?;
        self.staging.cursor += size;
        image.sync_local();
        Ok(())
    }

    pub(super) fn replace_upload(
        &mut self,
        s: &mut surfaces::Surface,
        bytes: &[u8],
        pitch: usize,
        mip: u32,
    ) -> Result<()> {
        let image = s
            .snapshot
            .as_deref_mut()
            .ok_or("missing D3D12 upload target")?;
        if image.remote() {
            // Earlier commands in this batch may reference the previous contents.
            let old = self
                .cache
                .slots
                .get_mut(&(s.key.serial, 0))
                .ok_or("missing display image")?;
            old.used = self.sequence;
        }
        if let Origin::Remote(target) = image.origin.get()
            && surfaces::float_mips(&s.desc)
        {
            let (w, h, _) = image.subresource(mip)?;
            let format = image.desc[2];
            let mut upload = Snapshot::new(w, h, format, 0, 1);
            upload.write(bytes, pitch, 0)?;
            image.version += 1;
            upload.version = image.version;
            let key = self
                .cache
                .staging_key(s.key.serial, upload.version, self.sequence, 1 + mip);
            append(&mut self.batch, [OP_COPY_MIP, target, mip]);
            return self.flat_texture(&upload, format, key, false, 0);
        }
        image.write(bytes, pitch, mip)
    }

    fn acquire(&mut self, key: (u64, u32), version: u64, size: usize) -> Result<(u32, bool)> {
        self.cache.acquire(key, version, self.sequence, size, |id| {
            self.resources.clear();
            append(&mut self.resources, [DROP_TEXTURE, self.sequence, id]);
            send(&mut self.link, &self.resources)
        })
    }

    pub(super) fn output(
        &mut self,
        s: &surfaces::Surface,
        format: u32,
        discard: bool,
    ) -> Result<u32> {
        let image = s
            .snapshot
            .as_deref()
            .ok_or("missing D3D12 display output")?;
        if !matches!(
            format,
            10 | R10G10B10A2_UNORM
                | R11G11B10_FLOAT
                | RG8_UNORM
                | RG16_FLOAT
                | RG16_UNORM
                | RGBA32_FLOAT
                | RG32_FLOAT
                | R32_FLOAT
                | R16_FLOAT
                | R16_UNORM
                | RGBA16_UNORM
                | RGBA8
                | 29
                | BGRA8
                | 91
                | 20
                | 40
                | 61
        ) {
            return Err("unsupported D3D12 display output format".into());
        }
        let typed_depth = image.desc[2] == 40 && format == 40 && s.desc[9] == 1;
        let mips = surfaces::float_mips(&s.desc) && s.desc[12] == 4 && format == image.desc[2];
        match image.origin.get() {
            Origin::Remote(id) => return Ok(id),
            Origin::Cpu if typed_depth || mips => {}
            Origin::Cpu | Origin::Local if !discard => {
                return Err("D3D12 display needs a full clear before switching GPUs".into());
            }
            _ => {}
        }
        let [w, h, resource] = image.desc;
        let key = (s.key.serial, 0);
        let size = if mips {
            extended_bytes(image.desc, 0, image.levels).ok_or("invalid D3D12 display mip chain")?
        } else {
            bytes(image.desc) * s.desc[9] as usize * image.depth.max(1) as usize
        };
        let (slot, new) = self.acquire(key, 0, size)?;
        if new {
            let (format, flags) = if format == 20 {
                (20, 2)
            } else if format == 40 {
                (
                    if resource == 39 && s.desc[12] & 8 == 0 {
                        39
                    } else {
                        40
                    },
                    2,
                )
            } else {
                let base = if views(resource)[1] != 0 {
                    resource
                } else {
                    format
                };
                (base, s.desc[12] & 5)
            };
            self.resources.clear();
            let op = if mips {
                MIP_SURFACE
            } else if image.depth != 0 {
                if !surfaces::float_volume(format)
                    || flags != 4
                    || image.levels != 1
                    || s.desc[0] != 4
                {
                    return Err("unsupported D3D12 display volume output".into());
                }
                VOLUME_SURFACE
            } else if s.desc[9] == 4 {
                MSAA_SURFACE
            } else if s.desc[0] == 2 {
                LINE_SURFACE
            } else {
                SURFACE
            };
            append(
                &mut self.resources,
                [
                    op,
                    self.sequence,
                    slot,
                    w,
                    h,
                    format,
                    flags | ((if mips { image.levels } else { image.depth }) << 16),
                ],
            );
            send(&mut self.link, &self.resources)?;
            self.cache.slots.get_mut(&key).unwrap().owner = Rc::downgrade(&image.origin);
        }
        if mips && image.origin.get() == Origin::Cpu {
            // Upload packets precede the batch. Copy the chain before replacing only one mip.
            append(&mut self.batch, [OP_COPY_MIP, slot, u32::MAX]);
            self.texture(s, format)?;
        }
        if typed_depth && !discard {
            match image.origin.get() {
                Origin::Cpu => {
                    // Upload packets precede the command batch. Copy from staging at the recorded position.
                    append(&mut self.batch, [OP_COPY_DEPTH]);
                    self.texture(s, 40)?;
                    append(&mut self.batch, [slot]);
                }
                Origin::Empty => append(&mut self.batch, [OP_CLEAR_DEPTH, slot, 0]),
                _ => {}
            }
        }
        image.origin.set(Origin::Remote(slot));
        Ok(slot)
    }

    fn uploaded(&mut self, start: Option<Stamp>, upload: &Snapshot, size: usize, chunk: usize) {
        self.cache.uploads += 1;
        self.cache.bytes += size as u64;
        if let (Some(stats), Some(start)) = (&mut self.geometry_stats, start) {
            stats.texture.add(start, Stamp::now());
            stats.texture_packets += size.div_ceil(chunk) as u64;
            match upload.last_sent.replace(Some(upload.version)) {
                None => stats.first_bytes += size as u64,
                Some(v) if v == upload.version => stats.repeated_bytes += size as u64,
                Some(_) => stats.changed_bytes += size as u64,
            }
        }
    }

    pub(super) fn texture(&mut self, surface: &surfaces::Surface, format: u32) -> Result<()> {
        if surface.desc[9] != 1 {
            return Err("unsupported multisampled D3D12 display texture input".into());
        }
        let upload = surface
            .snapshot
            .as_deref()
            .ok_or("missing D3D12 display texture")?;
        let serial = surface.key.serial;
        let line = surface.desc[0] == 2;
        let [w, h, resource] = upload.desc;
        let selector = view_bit(resource, format);
        match upload.origin.get() {
            Origin::Remote(slot)
                if matches!(
                    format,
                    10 | R10G10B10A2_UNORM
                        | R11G11B10_FLOAT
                        | RG8_UNORM
                        | RG16_FLOAT
                        | RG16_UNORM
                        | RGBA32_FLOAT
                        | RG32_FLOAT
                        | R32_FLOAT
                        | R16_FLOAT
                        | R16_UNORM
                        | RGBA16_UNORM
                        | RGBA8
                        | 29
                        | BGRA8
                        | 91
                        | 61
                ) =>
            {
                append(&mut self.batch, [slot | selector]);
                return Ok(());
            }
            Origin::Cpu | Origin::Empty => (),
            _ => return Err("D3D12 display needs a current texture with a compatible view".into()),
        }
        let format = if views(resource)[1] != 0 {
            resource
        } else {
            format
        };
        if upload.depth != 0 || upload.levels > 1 {
            let size = extended_bytes(upload.desc, upload.depth, upload.levels)
                .ok_or("invalid display texture shape")?;
            if !upload.data.is_empty() && size != upload.data.len() {
                return Err("incomplete display texture chain".into());
            }
            let key = if surfaces::float_mips(&surface.desc) && surface.desc[12] == 4 {
                self.cache
                    .staging_key(serial, upload.version, self.sequence, 0)
            } else {
                (serial, format)
            };
            let (slot, send_data) = self.acquire(key, upload.version, size)?;
            if send_data {
                const CHUNK: usize = (MAX - 36) & !3;
                let start = self.geometry_stats.as_ref().map(|_| Stamp::now());
                for offset in (0..size).step_by(CHUNK) {
                    self.resources.clear();
                    append(
                        &mut self.resources,
                        [
                            if line { LINE_MIPS } else { EXTENDED_TEXTURE },
                            self.sequence,
                            slot,
                            w,
                            h,
                            format,
                            upload.depth,
                            upload.levels,
                            offset as u32,
                        ],
                    );
                    let end = (offset + CHUNK).min(size);
                    if upload.data.is_empty() {
                        self.resources.resize(36 + end - offset, 0);
                    } else {
                        self.resources.extend_from_slice(&upload.data[offset..end]);
                    }
                    send(&mut self.link, &self.resources)?;
                }
                self.uploaded(start, upload, size, CHUNK);
            }
            append(&mut self.batch, [slot | selector]);
            return Ok(());
        }
        let key = if format == 40 {
            self.cache
                .staging_key(serial, upload.version, self.sequence, 0)
        } else {
            (serial, format)
        };
        self.flat_texture(upload, format, key, line, selector)
    }

    fn flat_texture(
        &mut self,
        upload: &Snapshot,
        format: u32,
        key: (u64, u32),
        line: bool,
        selector: u32,
    ) -> Result<()> {
        let [w, h, _] = upload.desc;
        let size = if upload.data.is_empty() {
            bytes(upload.desc)
        } else {
            upload.data.len()
        };
        let rows = self.cache.changed_rows(key, upload);
        let (slot, send_data) = self.acquire(key, upload.version, size)?;
        if send_data && upload.origin.get() == Origin::Empty {
            self.resources.clear();
            append(
                &mut self.resources,
                [
                    if line { EMPTY_LINE } else { EMPTY_TEXTURE },
                    self.sequence,
                    slot,
                    w,
                    h,
                    format,
                    0,
                ],
            );
            send(&mut self.link, &self.resources)?;
        } else if send_data {
            if bytes(upload.desc) != upload.data.len() {
                return Err("invalid D3D12 display texture footprint".into());
            }
            let start = self.geometry_stats.as_ref().map(|_| Stamp::now());
            let (tag, data, chunk) = if let Some([first, count]) = rows {
                let stride = size / h as usize;
                let range = first as usize * stride..(first + count) as usize * stride;
                (TEXTURE_ROWS, &upload.data[range], (MAX - 36) & !3)
            } else {
                let tag = if format == 40 {
                    DEPTH_UPLOAD
                } else if line {
                    LINE_TEXTURE
                } else {
                    TEXTURE
                };
                (tag, &upload.data[..], (MAX - 28) & !3)
            };
            for (i, part) in data.chunks(chunk).enumerate() {
                self.resources.clear();
                append(
                    &mut self.resources,
                    [tag, self.sequence, slot, w, h, format],
                );
                if let Some(span) = rows {
                    append(&mut self.resources, span);
                }
                append(&mut self.resources, [(i * chunk) as u32]);
                self.resources.extend_from_slice(part);
                send(&mut self.link, &self.resources)?;
            }
            if rows.is_some()
                && let Some(stats) = &mut self.geometry_stats
            {
                stats.row_saved_bytes += (size - data.len()) as u64;
                stats.row_updates += 1;
                stats.row_identical += u64::from(data.is_empty());
            }
            if !data.is_empty() {
                self.uploaded(start, upload, data.len(), chunk);
            }
        }
        append(&mut self.batch, [slot | selector]);
        Ok(())
    }

    fn storage_output(
        &mut self,
        surface: &surfaces::Surface,
        format: u32,
        start: usize,
    ) -> Result<u32> {
        if let Some(image) = surface.snapshot.as_deref()
            && image.origin.get() == Origin::Cpu
            && surface.desc[0] == 3
            && surface.desc[7] == 0x10001
            && surface.desc[9] == 1
            && image.desc[2] == format
            && matches!(format, RGBA8 | R32_FLOAT | RG32_FLOAT)
        {
            // Preserve untouched texels. Uploads precede the batch, but the copy must
            // run after earlier writes and before this dispatch, outside its descriptors.
            let key = self
                .cache
                .staging_key(surface.key.serial, image.version, self.sequence, 0);
            append(&mut self.batch, [OP_COPY_COLOR]);
            self.flat_texture(image, format, key, false, 0)?;
            let id = self.output(surface, format, true)?;
            append(&mut self.batch, [id]);
            self.batch[start..].rotate_right(12);
            return Ok(id);
        }
        self.output(surface, format, false)
    }

    pub(super) fn bind(
        &mut self,
        ctx: &Resources,
        tables: Option<&roots::Tables>,
        bindings: &[d3d11::Binding],
        pass: Pass,
    ) -> Result<()> {
        if bindings.is_empty() {
            return Ok(());
        }
        let tables = tables.ok_or("missing D3D12 display descriptors")?;
        tables.resolve_uploads(ctx.roots, ctx.image, ctx.uploads, |i, sample| {
            let b = bindings.get(i).ok_or("D3D12 display descriptor count")?;
            let bytes = b.vectors * 16;
            let slot = b.number % d3d11::STAGE_SLOTS;
            match sample {
                roots::Sample::StorageBuffer(_) => {
                    return Err("display cannot bind DEFAULT buffers".into());
                }
                roots::Sample::Storage {
                    handle,
                    serial,
                    format,
                } if b.number >= d3d11::STAGE_SLOTS => {
                    let Pass::Compute(start) = pass else {
                        return Err("invalid D3D12 display storage pass".into());
                    };
                    let surface = ctx
                        .surfaces
                        .get(&handle)
                        .ok_or("expired D3D12 display storage")?;
                    compute::check_uav_format(b, format)?;
                    surface.check_storage(serial, format)?;
                    let id = self.storage_output(surface, format, start)?;
                    append(&mut self.batch, [id]);
                }
                roots::Sample::Image {
                    dimension,
                    handle,
                    serial,
                    format,
                    mapping,
                } if slot < d3d11::SAMPLER_BASE => {
                    if mapping != roots::IDENTITY {
                        return Err("unsupported D3D12 display component mapping".into());
                    }
                    let surface = ctx
                        .surfaces
                        .get(&handle)
                        .ok_or("expired D3D12 shader resource")?;
                    if b.vectors == d3d11::Binding::UINT4_LANES {
                        return Err("unsupported D3D12 display unsigned texture".into());
                    }
                    if !surface.matches_binding(dimension, b.layers) {
                        return Err("unsupported D3D12 display texture dimension".into());
                    }
                    surface.check_sample(serial, format, b.number >= d3d11::STAGE_SLOTS)?;
                    if format == 41 && surface.desc[8] == 39 && surface.desc[12] & 2 != 0 {
                        self.output(surface, 40, false)?;
                    }
                    self.texture(surface, format)?;
                }
                roots::Sample::Sampler(desc)
                    if (d3d11::SAMPLER_BASE..d3d11::BUFFER_BASE).contains(&slot) =>
                {
                    append(&mut self.batch, desc)
                }
                roots::Sample::Constants(values) if bytes != 0 => {
                    let words = values
                        .get(..bytes as usize / 4)
                        .ok_or("D3D12 root constants too short")?;
                    for &word in words {
                        self.batch.extend_from_slice(&word.to_le_bytes());
                    }
                }
                roots::Sample::Raw(view) => {
                    let data = sampling::raw_data(ctx.image, ctx.uploads, view, b)?;
                    if self.batch.len() + 4 + data.len() > MAX_BATCH {
                        return Err("D3D12 display RAW range exceeds batch limit".into());
                    }
                    append(&mut self.batch, [data.len() as u32]);
                    self.batch.extend_from_slice(data);
                }
                roots::Sample::Buffer { address, size } if bytes != 0 => {
                    let data =
                        sampling::constant_data(ctx.image, ctx.uploads, address, size, bytes)?;
                    self.batch.extend_from_slice(&data);
                }
                _ => return Err("unsupported D3D12 display descriptor".into()),
            }
            if self.batch.len() > MAX_BATCH {
                return Err("D3D12 display batch too large".into());
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_copies_keep_other_blocks_and_reject_stale_snapshots() -> Result<()> {
        let mut a = Snapshot::new(8, 8, 95, 0, 2).with_layers(2);
        let mut b = Snapshot::new(8, 8, 95, 0, 2).with_layers(2);
        b.write(&[77; 64], 32, 0)?;
        a.write(&[99; 16], 16, 3)?;
        b.copy_from(Some(&a), 3, 1, false)?;
        assert_eq!(&b.data[..64], &[77; 64]);
        assert_eq!(&b.data[64..80], &[99; 16]);
        a.write(&[42; 16], 16, 3)?;
        assert_eq!(&b.data[64..80], &[99; 16]);
        assert!(b.copy_from(Some(&a), 0, 3, false).is_err());
        assert!(b.copy_from(Some(&a), 3, 4, false).is_err());
        let empty = Snapshot::new(4, 4, 95, 0, 1);
        b.copy_from(Some(&empty), 0, 1, false)?;
        assert_eq!(&b.data[64..80], &[0; 16]);
        assert_eq!(&b.data[..64], &[77; 64]);
        a.origin.set(Origin::Remote(1));
        assert!(b.copy_from(Some(&a), 3, 1, false).is_err());
        a.invalidate();
        assert!(b.copy_from(Some(&a), 3, 1, false).is_err());
        b.copy_from(Some(&a), 3, 1, true)?;
        assert!(b.origin.get() == Origin::Local);
        Ok(())
    }

    #[test]
    fn packed_hdr_mips_and_volumes_use_four_byte_texels() {
        assert_eq!(extended_bytes([5, 3, 26], 0, 3), Some((15 + 2 + 1) * 4));
        assert_eq!(extended_bytes([5, 3, 26], 0, 4), None);
        assert_eq!(extended_bytes([5, 3, 26], 1, 1), Some(60));
        assert_eq!(extended_bytes([5, 3, 26], 7, 1), Some(420));
        assert_eq!(extended_bytes([5, 3, 26], 7, 2), None);
    }

    #[test]
    fn snapshots_pack_odd_extents_without_copying_padding_or_expanding_blocks() {
        for (format, row, rows) in [
            (60, 5, 5),
            (48, 10, 5),
            (26, 20, 5),
            (70, 16, 2),
            (97, 32, 2),
            (9, 40, 5),
        ] {
            let mut image = Snapshot::new(5, 5, format, 0, 1);
            let mut source = vec![0xfe; 256 * (rows - 1) + row];
            for (i, line) in source.chunks_mut(256).enumerate() {
                line[..row].fill(i as u8);
            }
            assert!(image.write(&source[..source.len() - 1], 256, 0).is_err());
            image.write(&source, 256, 0).unwrap();
            assert_eq!(bytes(image.desc), row * rows);
            assert_eq!(image.data.len(), row * rows);
            for (i, line) in image.data.chunks(row).enumerate() {
                assert!(line.iter().all(|&v| v == i as u8));
            }
        }
    }

    #[test]
    fn bc_array_uploads_obey_pitch_and_do_not_alias_the_next_slice() {
        let mut image = Snapshot::new(8, 8, 95, 0, 3).with_layers(2);
        assert_eq!(image.subresource(3).unwrap(), (8, 8, 96));
        assert_eq!(image.subresource(5).unwrap(), (2, 2, 176));
        assert!(image.write(&[1; 16], 256, 6).is_err());
        image.write(&[0x33; 16], 256, 5).unwrap();
        image.write(&[0x77; 16], 256, 2).unwrap();
        let mut block = [0xaa; 288];
        block[32..256].fill(0x99);
        image.write(&block, 256, 3).unwrap();
        assert_eq!(image.data.len(), 192);
        assert_eq!(image.data[..80], [0; 80]);
        assert_eq!(image.data[80..96], [0x77; 16]);
        assert_eq!(image.data[96..160], [0xaa; 64]);
        assert_eq!(image.data[160..176], [0; 16]);
        assert_eq!(image.data[176..], [0x33; 16]);
    }

    #[test]
    fn pack_disjoint_mips_in_any_order_and_align_level_starts_only() {
        assert_eq!(extended_bytes([512, 512, 97], 0, 6), Some(349440));
        assert_eq!(extended_bytes([64, 32, 97], 0, 3), Some(2688));
        assert_eq!(extended_bytes([5, 1, 60], 0, 3), Some(13));
        let mut image = Snapshot::new(5, 1, 60, 0, 3);
        assert!(image.write(&[1], 1, 3).is_err());
        image.write(&[9], 256, 2).unwrap();
        assert_eq!(image.data, [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 9]);
        image.write(&[1, 2, 3, 4, 5], 5, 0).unwrap();
        image.write(&[6, 7, 8], 256, 1).unwrap();
        assert_eq!(image.data, [1, 2, 3, 4, 5, 0, 0, 0, 6, 7, 0, 0, 9]);
        assert!(image.write(&[5], 1, 1).is_err());
        assert_eq!(image.version, 3);
    }

    #[test]
    fn packed_volumes_preserve_all_depth_slices() {
        let mut image = Snapshot::new(1, 2, 90, 2, 1);
        let src: Vec<u8> = (0..28).collect();
        assert!(image.write(&src[..27], 8, 0).is_err());
        image.write(&src, 8, 0).unwrap();
        assert_eq!(
            image.data,
            [0, 1, 2, 3, 8, 9, 10, 11, 16, 17, 18, 19, 24, 25, 26, 27]
        );
        let mut r8 = Snapshot::new(3, 2, 61, 2, 1);
        assert!(r8.write(&src[..26], 8, 0).is_err());
        r8.write(&src[..27], 8, 0).unwrap();
        assert_eq!(r8.data, [0, 1, 2, 8, 9, 10, 16, 17, 18, 24, 25, 26]);
        assert_eq!(extended_bytes([64, 64, 61], 64, 1), Some(262144));
        assert_eq!(extended_bytes([32, 32, 90], 32, 1), Some(131072));
        assert_eq!(extended_bytes([512, 512, 97], 1, 1), None);
        assert_eq!(extended_bytes([4096, 4096, 90], 1, 1), None);
        assert_eq!(extended_bytes([32, 32, 90], 32, 2), None);
        assert_eq!(extended_bytes([32, 32, 90], 0, 7), None);
        assert_eq!(extended_bytes([32, 32, 90], 0, 1), None);
        assert_eq!(extended_bytes([32, 32, 90], 0, 0), None);
    }

    #[test]
    fn copies_only_active_texels_and_tracks_gpu_writes() {
        let mut image = Snapshot::new(1, 2, 28, 0, 1);
        let bytes = [1, 2, 3, 4, 9, 9, 9, 9, 5, 6, 7, 8];
        assert!(image.write(&bytes, 3, 0).is_err());
        assert!(image.write(&bytes[..11], 8, 0).is_err());
        image.write(&bytes, 8, 0).unwrap();
        assert_eq!(image.data, [1, 2, 3, 4, 5, 6, 7, 8]);
        assert!(image.origin.get() == Origin::Cpu);
        image.invalidate();
        assert!(image.origin.get() == Origin::Local);
        image.write(&bytes[..8], 4, 0).unwrap();
        assert!(image.origin.get() == Origin::Cpu);
        assert_eq!(image.version, 2);
        assert_eq!(image.data, bytes[..8]);
    }

    #[test]
    fn local_compute_follows_upload_versions_and_rejects_display_writes() -> Result<()> {
        let mut image = Snapshot::new(2, 2, RGBA8, 0, 1);
        image.write(&[7; 16], 8, 0)?;
        assert!(image.stale_local());
        image.sync_local();
        assert!(!image.stale_local());
        image.origin.set(Origin::Remote(1));
        assert!(image.stale_local());
        image.write(&[7; 16], 8, 0)?;
        assert!(!image.stale_local());
        image.write(&[8; 16], 8, 0)?;
        assert!(image.stale_local());
        image.sync_local();
        let mut other = Snapshot::new(2, 2, RGBA8, 0, 1);
        other.write(&[11; 16], 8, 0)?;
        image.copy_from(Some(&other), 0, 0, false)?;
        assert!(image.stale_local());
        image.sync_local();
        assert!(!image.stale_local());
        image.invalidate();
        image.origin.set(Origin::Remote(1));
        image.write(&[11; 16], 8, 0)?;
        assert!(image.stale_local());
        Ok(())
    }

    #[test]
    fn repeated_upload_reuses_staging_but_restores_cpu_ownership() -> Result<()> {
        let mut image = Snapshot::new(2, 2, RGBA8, 0, 1);
        let mut data = [7; 16];
        image.write(&data, 8, 0)?;
        image.origin.set(Origin::Remote(1));
        assert!(image.write(&data[..15], 8, 0).is_err());
        assert!(image.remote());
        image.write(&data, 8, 0)?;
        assert!(image.origin.get() == Origin::Cpu);
        assert_eq!(image.version, 1);
        image.origin.set(Origin::Remote(1));
        data[15] ^= 1;
        image.write(&data, 8, 0)?;
        assert_eq!(image.version, 2);
        assert_eq!(image.data, data);
        Ok(())
    }

    #[test]
    fn mip_staging_reuses_only_matching_extents() -> Result<()> {
        let mut cache = Cache::default();
        for (version, batch, shape, slot) in [
            (1, 5, 0, 1),
            (2, 5, 1, 2),
            (3, 5, 2, 3),
            (4, 5, 1, 4),
            (5, 6, 2, 3),
            (6, 6, 1, 2),
        ] {
            let key = cache.staging_key(9, version, batch, shape);
            assert_eq!(
                cache.acquire(key, version, batch, 4096 >> shape, |_| panic!())?,
                (slot, true)
            );
        }
        assert_eq!(cache.allocated, 4096 + 2 * 2048 + 1024);
        Ok(())
    }

    #[test]
    fn depth_staging_retains_distinct_uploads_until_the_next_batch() -> Result<()> {
        let mut cache = Cache::default();
        let mut stage = |version, sequence| {
            let key = cache.staging_key(7, version, sequence, 0);
            cache.acquire(key, version, sequence, 4096, |_| panic!())
        };
        assert_eq!(stage(1, 4)?, (1, true));
        assert_eq!(stage(2, 4)?, (2, true));
        assert_eq!(stage(2, 4)?, (2, false));
        assert_eq!(stage(3, 4)?, (3, true));
        assert_eq!(stage(4, 5)?, (1, true));
        assert_eq!(cache.allocated, 3 * 4096);
        assert_eq!(cache.slots.len(), 3);
        Ok(())
    }

    #[test]
    fn eviction_preserves_slots_used_by_the_current_batch() {
        let mut c = Cache {
            slot_limit: MAX_TEXTURES,
            byte_limit: MAX_TEXTURE_BYTES,
            ..Cache::default()
        };
        let mut freed = Vec::new();
        let mut acquire = |id, version, frame, size| {
            c.acquire((id, 28), version, frame, size, |slot| {
                freed.push(slot);
                Ok(())
            })
        };
        let page = MAX_TEXTURE_BYTES / 4;
        for id in 1..=4 {
            assert_eq!(acquire(id, 1, id as u32, page).unwrap(), (id as u32, true));
        }
        assert_eq!(acquire(1, 1, 5, page).unwrap(), (1, false));
        assert_eq!(acquire(5, 1, 5, page).unwrap(), (2, true));
        assert_eq!(acquire(6, 1, 5, page).unwrap(), (3, true));
        assert_eq!(acquire(4, 2, 5, page).unwrap(), (4, true));
        assert!(acquire(7, 1, 5, page).is_err());
        assert!(acquire(4, 3, 5, page).is_err());
        assert_eq!(freed, [2, 3]);
    }

    #[test]
    fn protects_the_only_copy_of_a_gpu_image_until_overwrite_or_release() {
        for drop_owner in [false, true] {
            let mut cache = Cache::default();
            let key = (1, 0);
            let (slot, _) = cache
                .acquire(key, 0, 1, MAX_TEXTURE_BYTES, |_| panic!())
                .unwrap();
            let mut image = Snapshot::new(1, 1, 28, 0, 1);
            image.origin.set(Origin::Remote(slot));
            cache.slots.get_mut(&key).unwrap().owner = Rc::downgrade(&image.origin);
            assert!(cache.acquire((2, 28), 1, 2, 4, |_| panic!()).is_err());
            if drop_owner {
                drop(image);
            } else {
                image.write(&[0; 4], 4, 0).unwrap();
            }
            let result = cache.acquire((2, 28), 1, 3, 4, |old| {
                assert_eq!(old, slot);
                Ok(())
            });
            assert_eq!(result.unwrap(), (slot, true));
            assert_eq!(cache.allocated, 4);
        }
    }

    #[test]
    fn grows_for_pinned_images_and_reuses_slots_after_submission() {
        let mut c = Cache::default();
        for i in 1..=257 {
            c.acquire((i, 28), 1, 1, 1 << 20, |_| panic!()).unwrap();
        }
        assert_eq!((c.slot_limit, c.byte_limit), (512, 512 << 20));
        let result = c.acquire((258, 28), 1, 2, 256 << 20, |_| Ok(())).unwrap();
        assert!(result.0 <= 257);
        assert_eq!((c.slots.len(), c.allocated), (257, 512 << 20));
        assert_eq!(c.byte_limit, 512 << 20);
        assert!(
            c.acquire((259, 28), 1, 2, usize::MAX, |_| panic!())
                .is_err()
        );
    }

    #[test]
    fn reuses_the_oldest_slot_at_the_descriptor_limit() {
        let mut c = Cache::default();
        for i in 1..=MAX_TEXTURES as u32 {
            assert_eq!(
                c.acquire((i.into(), 28), 1, 1, 4, |_| panic!()).unwrap(),
                (i, true)
            );
        }
        assert!(c.acquire((1, 29), 1, 1, 4, |_| panic!()).is_err());
        for i in 2..=MAX_TEXTURES as u32 {
            c.acquire((i.into(), 28), 1, 2, 4, |_| panic!()).unwrap();
        }
        let result = c.acquire((1, 29), 1, 3, 4, |slot| {
            assert_eq!(slot, 1);
            Ok(())
        });
        assert_eq!(result.unwrap(), (1, true));
        assert_eq!(c.allocated, 4 * MAX_TEXTURES);
    }

    #[test]
    fn only_rapid_reuse_of_the_same_version_and_format_protects_a_recent_image() -> Result<()> {
        for (serial, format, version, batch, grow) in [
            (1, 28, 7, 3, true),
            (1, 28, 8, 3, false),
            (1, 29, 7, 3, false),
            (1, 28, 7, 4, false),
            (1 + HISTORY as u64, 28, 7, 3, false),
        ] {
            let mut cache = Cache::default();
            let page = 256 << 20;
            assert_eq!(cache.acquire((1, 28), 7, 1, page, |_| panic!())?, (1, true));
            assert_eq!(cache.acquire((2, 28), 7, 2, page, |_| Ok(()))?, (1, true));
            let mut drops = Vec::new();
            let result = cache.acquire((serial, format), version, batch, page, |id| {
                drops.push(id);
                Ok(())
            })?;
            assert_eq!(result, (if grow { 2 } else { 1 }, true));
            assert_eq!(drops.len(), usize::from(!grow));
            assert_eq!(cache.allocated, if grow { 2 * page } else { page });
            assert_eq!(cache.byte_limit, cache.allocated);
            if grow {
                assert_eq!(
                    cache.acquire((2, 28), 7, 4, page, |_| panic!())?,
                    (1, false)
                );
                assert_eq!(cache.acquire((1, 28), 8, 4, page, |_| panic!())?, (2, true));
                assert!(cache.acquire((1, 28), 9, 4, page, |_| panic!()).is_err());
            }
        }
        Ok(())
    }

    #[test]
    fn refault_leaves_headroom_for_the_rest_of_a_mixed_size_batch() -> Result<()> {
        let mut cache = Cache::default();
        let page = 16 << 20;
        cache.acquire((1, 28), 1, 1, page, |_| panic!())?;
        cache.acquire((2, 28), 1, 2, 15 * page, |_| panic!())?;
        cache.acquire((3, 28), 1, 2, page, |_| Ok(()))?;
        cache.acquire((1, 28), 1, 3, page, |_| panic!())?;
        cache.acquire((4, 28), 1, 3, 3 * page, |_| panic!())?;
        for (id, pages) in [(2, 15), (3, 1), (1, 1), (4, 3)] {
            assert!(!cache.acquire((id, 28), 1, 4, pages * page, |_| panic!())?.1);
        }
        assert_eq!(cache.allocated, 20 * page);
        assert_eq!(cache.byte_limit, 512 << 20);
        Ok(())
    }

    #[test]
    fn refaults_never_bypass_the_hard_memory_or_descriptor_limit() -> Result<()> {
        for (slots, page) in [(1, 256 << 20), (256, (MAX_TEXTURE_BYTES / 2) + 1)] {
            let mut cache = Cache {
                slot_limit: slots,
                byte_limit: page,
                ..Cache::default()
            };
            for batch in 1..=8 {
                let result =
                    cache.acquire((batch as u64 % 2 + 1, 28), 1, batch, page, |_| Ok(()))?;
                assert_eq!(result, (1, true));
                assert_eq!(cache.allocated, page);
                assert_eq!(cache.byte_limit, page);
            }
        }
        Ok(())
    }

    #[test]
    fn recent_reuse_still_reclaims_a_stale_unpinned_surface_first() -> Result<()> {
        let mut cache = Cache::default();
        let page = 128 << 20;
        let (slot, _) = cache.acquire((9, 0), 0, 1, page, |_| panic!())?;
        let owner = Rc::new(Cell::new(Origin::Remote(slot)));
        cache.slots.get_mut(&(9, 0)).unwrap().owner = Rc::downgrade(&owner);
        cache.acquire((1, 28), 7, 2, page, |_| panic!())?;
        cache.acquire((2, 28), 7, 3, page, |id| {
            assert_ne!(id, slot);
            Ok(())
        })?;
        drop(owner);
        let result = cache.acquire((1, 28), 7, 4, page, |id| {
            assert_eq!(id, slot);
            Ok(())
        })?;
        assert_eq!(result, (slot, true));
        assert_eq!(cache.allocated, 2 * page);
        assert_eq!(cache.byte_limit, cache.allocated);
        Ok(())
    }

    #[test]
    fn changed_rows_require_the_exact_previous_cpu_image_and_ignore_padding() -> Result<()> {
        let mut s = Snapshot::new(256, 256, 61, 0, 1);
        let mut c = Cache::default();
        let key = (1, 61);
        let mut data = vec![1; 512 * 256 - 256];
        s.write(&data, 512, 0)?;
        assert_eq!(s.rows, None);
        c.acquire(key, s.version, 1, s.data.len(), |_| panic!())?;
        data[257] = 9;
        s.write(&data, 512, 0)?;
        assert_eq!(c.changed_rows(key, &s), Some([256, 0]));
        c.acquire(key, s.version, 2, s.data.len(), |_| panic!())?;
        data[512 * 3 + 255] = 11;
        data[512 * 9] = 22;
        s.write(&data, 512, 0)?;
        assert_eq!(c.changed_rows(key, &s), Some([3, 7]));
        assert_eq!((s.data[256 * 3 + 255], s.data[256 * 9]), (11, 22));
        assert_eq!(c.changed_rows((1, 49), &s), None);
        assert_eq!(c.changed_rows((2, 61), &s), None);
        s.write(&data, 512, 0)?;
        assert_eq!(c.changed_rows(key, &s), None);
        s.invalidate();
        s.write(&data, 512, 0)?;
        assert_eq!(s.rows, None);
        let empty = Snapshot::new(256, 256, 61, 0, 1);
        s.write(&data, 512, 0)?;
        s.copy_from(Some(&empty), 0, 0, false)?;
        assert_eq!(s.rows, None);
        data.fill(2);
        s.write(&data, 512, 0)?;
        assert_eq!(s.rows, None);
        assert!(s.data.iter().all(|&b| b == 2));
        Ok(())
    }
}
