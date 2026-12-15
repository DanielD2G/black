use super::dxbc::{BUFFER_BASE, Binding, SAMPLER_BASE, STAGE_SLOTS};
use super::*;
use std::collections::HashMap;

mod attachment;
mod buffer;
#[cfg(feature = "lab")]
pub(in crate::win::d3d11) mod display;
pub(super) mod objects;
mod staging;

const CS_OFFSET: usize = 2 * STAGE_SLOTS as usize;
const UAV_OFFSET: usize = CS_OFFSET + STAGE_SLOTS as usize;
const OM_OFFSET: usize = UAV_OFFSET + 8;
const SLOT_COUNT: usize = OM_OFFSET + 8;

fn graphics_uniform(b: &Binding) -> bool {
    b.number < 2 * STAGE_SLOTS
        && (BUFFER_BASE..BUFFER_BASE + 14).contains(&(b.number % STAGE_SLOTS))
        && b.layers == 0
        && (1..=4096).contains(&b.vectors)
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Pixels {
    data: *const u8,
    size: usize,
    pitch: u32,
    slice: u32,
}

#[derive(Clone, Copy)]
#[repr(C)]
pub(super) struct TexelBlock {
    pub(super) bytes: u32,
    dim: u32,
}

unsafe extern "C" {
    pub(super) fn black_gpu_sample_layout(gpu: *mut c_void, format: u32) -> TexelBlock;
    fn black_gpu_texture(
        gpu: *mut c_void,
        id: u32,
        width: u32,
        height: u32,
        format: u32,
        levels: u32,
        layers: u32,
        cube: u32,
        storage: u32,
    ) -> i32;
    pub(super) fn black_gpu_storage11(gpu: *mut c_void) -> u32;
    fn black_gpu_cube_array11(gpu: *mut c_void) -> u32;
    fn black_gpu_volume11(
        gpu: *mut c_void,
        id: u32,
        width: u32,
        height: u32,
        depth: u32,
        format: u32,
        levels: u32,
        storage: u32,
    ) -> i32;
    fn black_gpu_mip_view(
        gpu: *mut c_void,
        id: u32,
        source: u32,
        base: u32,
        count: u32,
        first: u32,
        layers: u32,
        dimension: u32,
    ) -> i32;
    fn black_gpu_sampler(
        gpu: *mut c_void,
        id: u32,
        filter: u32,
        address: *const u32,
        bias: f32,
        min: f32,
        max: f32,
        anisotropy: u32,
        compare: u32,
    ) -> i32;
    fn black_gpu_structured11(gpu: *mut c_void, id: u32, size: u32, stride: u32, bind: u32) -> i32;
    fn black_gpu_uniform(gpu: *mut c_void, id: u32, size: u32) -> i32;
    fn black_gpu_constants(gpu: *mut c_void, id: u32, data: *const u8, size: usize) -> i32;
    fn black_gpu_pixels(
        gpu: *mut c_void,
        id: u32,
        base: u32,
        count: u32,
        rect: *const u32,
        data: *const Pixels,
    ) -> i32;
    fn black_gpu_material_release(gpu: *mut c_void, id: u32) -> i32;
    fn black_gpu_bind(gpu: *mut c_void, ids: *const u32, count: u32) -> i32;
}

#[derive(Clone, Copy)]
enum Kind {
    ShaderBuffer([u32; 6]),
    Staging {
        layout: staging::Layout,
        access: u32,
        locked: u32,
    },
    Texture {
        samples: u32,
        width: u32,
        height: u32,
        depth: u32,
        format: u32,
        levels: u32,
        layers: u32,
        bind: u32,
        misc: u32,
        block: TexelBlock,
    },
    View {
        texture: u64,
        unordered: bool,
        dimension: u32,
        format: u32,
        base: u32,
        count: u32,
        first_layer: u32,
        layer_count: u32,
    },
    Sampler([u32; 13]),
    Uniform(u32),
}
use Kind::*;

#[derive(Clone, Copy)]
struct Object {
    kind: Kind,
    refs: u32,
    priority: u32,
    id: u32,
    usage: u32,
    mapping: u64,
    mapped: bool,
    version: u64,
}

enum Upload {
    Initial(u64),
    Update {
        level: u32,
        region: u64,
        data: u64,
        pitch: u32,
        slice: u32,
    },
}

impl Upload {
    fn source(&self, img: &Image, index: u32) -> Result<(u64, u32, u32)> {
        let (data, pitch, slice) = match *self {
            Self::Initial(base) => {
                let addr = base
                    .checked_add(u64::from(index) * 16)
                    .ok_or("D3D11 subresource pointer")?;
                let [lo, hi, pitch, slice] = words(img, addr)?;
                (u64::from(lo) | u64::from(hi) << 32, pitch, slice)
            }
            Self::Update {
                data, pitch, slice, ..
            } => (data, pitch, slice),
        };
        if data == 0 {
            return Err("null D3D11 subresource data".into());
        }
        Ok((data, pitch, slice))
    }
}

fn valid_volume(width: u32, height: u32, depth: u32, levels: u32) -> bool {
    [width, height, depth]
        .iter()
        .all(|v| (1..=2048).contains(v))
        && u64::from(width) * u64::from(height) * u64::from(depth) <= 1 << 24
        && levels <= width.max(height).max(depth).ilog2() + 1
}

impl Object {
    fn upload(
        &self,
        raw: *mut c_void,
        img: &Image,
        upload: Upload,
        #[cfg(feature = "lab")] mut remote: Option<&mut lab::Client>,
    ) -> Result<()> {
        match self.kind {
            Uniform(size) => {
                if !matches!(
                    upload,
                    Upload::Initial(_)
                        | Upload::Update {
                            level: 0,
                            region: 0,
                            ..
                        }
                ) {
                    return Err("D3D11 uniform update range".into());
                }
                let (data, _, _) = upload.source(img, 0)?;
                let start = img.offset(data, size as usize)?;
                #[cfg(feature = "lab")]
                if let Some(client) = remote {
                    return client.record(
                        display::CONSTANTS,
                        &[self.id],
                        &img.mem[start..start + size as usize],
                    );
                }
                check(
                    unsafe {
                        black_gpu_constants(raw, self.id, img.mem[start..].as_ptr(), size as usize)
                    },
                    "constant upload",
                )
            }
            Texture {
                samples: 1,
                width,
                height,
                depth,
                levels,
                layers,
                block,
                ..
            } => {
                let (base, count, region) = match upload {
                    Upload::Initial(_) => (0, levels, 0),
                    Upload::Update { level, region, .. } if level < levels * layers => {
                        (level, 1, region)
                    }
                    _ => return Err("D3D11 mip index".into()),
                };
                let faces = if matches!(upload, Upload::Initial(_)) {
                    layers
                } else {
                    1
                };
                let mip = if layers == 1 { base } else { base % levels };
                for face in 0..faces {
                    let mut rect = [0; 4];
                    let mut sources = [Pixels::default(); 13];
                    for i in 0..count {
                        let (data, pitch, slice) = upload.source(img, face * levels + i)?;
                        let mut w = (width >> (mip + i)).max(1);
                        let mut h = (height >> (mip + i)).max(1);
                        let slices = (depth >> (mip + i)).max(1);
                        if region != 0 && depth != 0 {
                            if words::<6>(img, region)? != [0, 0, 0, w, h, slices] {
                                return Err("D3D11 partial volume upload".into());
                            }
                        } else if region != 0 {
                            let [x, y, 0, right, bottom, 1] = words(img, region)? else {
                                return Err("D3D11 texture depth".into());
                            };
                            if right <= x || bottom <= y {
                                return Ok(());
                            }
                            if right > w || bottom > h {
                                return Err("D3D11 texture upload bounds".into());
                            }
                            w = right - x;
                            h = bottom - y;
                            rect = [x, y, w, h];
                        }
                        let dim = block.dim;
                        let row = w.div_ceil(dim) * block.bytes;
                        if pitch < row {
                            return Err("D3D11 texture row pitch".into());
                        }
                        let rows = h.div_ceil(dim);
                        let span = (rows - 1) as usize * pitch as usize + row as usize;
                        let size = (slices - 1) as usize * slice as usize + span;
                        if slices > 1 && (slice as usize) < span {
                            return Err("D3D11 volume slice pitch".into());
                        }
                        let gap = if slices > 1 && pitch.checked_mul(rows) != Some(slice) {
                            slice
                        } else {
                            0
                        };
                        let start = img.offset(data, size)?;
                        #[cfg(feature = "lab")]
                        if let Some(client) = remote.as_deref_mut() {
                            display::send_pixels(
                                client,
                                self.id,
                                base + face * levels + i,
                                rect,
                                row,
                                [pitch, gap],
                                &img.mem[start..start + size],
                            )?;
                            continue;
                        }
                        sources[i as usize] = Pixels {
                            data: img.mem[start..].as_ptr(),
                            size,
                            pitch,
                            slice: gap,
                        };
                    }
                    #[cfg(feature = "lab")]
                    if remote.is_some() {
                        continue;
                    }
                    let bounds = if region == 0 || depth != 0 {
                        std::ptr::null()
                    } else {
                        rect.as_ptr()
                    };
                    check(
                        unsafe {
                            black_gpu_pixels(
                                raw,
                                self.id,
                                base + face * levels,
                                count,
                                bounds,
                                sources.as_ptr(),
                            )
                        },
                        "texture upload",
                    )?;
                }
                Ok(())
            }
            _ => Err("unsupported D3D11 subresource upload".into()),
        }
    }
}

pub(super) struct Material {
    buffer_bytes: u32,
    buffer_objects: u32,
    structured: HashMap<u64, (u32, u64)>,
    attachments: attachment::Attachments,
    objects: HashMap<u64, Object>,
    target_reads: HashMap<u64, bool>,
    readback: HashMap<(u64, u32), staging::Readback>,
    pub tables: [u64; 3],
    next: u32,
    zero_constants: Option<u32>,
    free_ids: Vec<u32>,
    bound: [u64; SLOT_COUNT],
    slots: [u32; SLOT_COUNT],
    sampled: [u128; 3],
    dirty: bool,
    mapped: u32,
}

impl Default for Material {
    fn default() -> Self {
        Self {
            buffer_bytes: 0,
            buffer_objects: 0,
            structured: HashMap::new(),
            objects: HashMap::new(),
            readback: HashMap::new(),
            target_reads: HashMap::new(),
            attachments: Default::default(),
            tables: [0; 3],
            next: 0,
            zero_constants: None,
            free_ids: Vec::new(),
            bound: [0; SLOT_COUNT],
            slots: [u32::MAX; SLOT_COUNT],
            sampled: [0; 3],
            dirty: true,
            mapped: 0,
        }
    }
}

impl Kind {
    fn create(
        &self,
        raw: *mut c_void,
        id: u32,
        source: u32,
        #[cfg(feature = "lab")] remote: Option<&mut lab::Client>,
    ) -> Result<i32> {
        #[cfg(feature = "lab")]
        if let Some(client) = remote {
            return display::create(client, id, source, *self);
        }
        Ok(match *self {
            Texture {
                width,
                height,
                format,
                bind: bind @ (0x40 | 0x48),
                layers,
                samples,
                ..
            } => unsafe {
                attachment::black_gpu_depth11(raw, id, width, height, format, bind, layers, samples)
            },
            Texture {
                width,
                height,
                format,
                bind: 0x28,
                ..
            } => unsafe { attachment::black_gpu_attachment11(raw, id, width, height, format) },
            Texture {
                width,
                height,
                depth,
                format,
                levels,
                layers,
                misc,
                bind,
                ..
            } => {
                let storage = u32::from(bind & 0x80 != 0);
                if depth == 0 {
                    unsafe {
                        black_gpu_texture(
                            raw, id, width, height, format, levels, layers, misc, storage,
                        )
                    }
                } else {
                    unsafe {
                        black_gpu_volume11(raw, id, width, height, depth, format, levels, storage)
                    }
                }
            }
            View {
                dimension,
                base,
                count,
                first_layer,
                layer_count,
                unordered,
                ..
            } => unsafe {
                black_gpu_mip_view(
                    raw,
                    id,
                    source,
                    base,
                    count,
                    first_layer,
                    if unordered { 1 } else { layer_count },
                    dimension,
                )
            },
            Sampler([filter, u, v, w, bias, aniso, compare, _, _, _, _, min, max]) => unsafe {
                black_gpu_sampler(
                    raw,
                    id,
                    filter,
                    [u, v, w].as_ptr(),
                    f32::from_bits(bias),
                    f32::from_bits(min),
                    f32::from_bits(max),
                    aniso,
                    if filter & 0x80 != 0 { compare } else { 0 },
                )
            },
            Uniform(size) => unsafe { black_gpu_uniform(raw, id, size) },
            ShaderBuffer(
                [
                    size,
                    _,
                    bind @ (8 | 0x80 | 0x88),
                    0,
                    buffer::STRUCTURED,
                    stride,
                ],
            ) => unsafe { black_gpu_structured11(raw, id, size, stride, bind) },
            Staging { .. } | ShaderBuffer(_) => {
                return Err("invalid D3D11 material allocation".into());
            }
        })
    }

    fn overlaps(&self, other: &Self) -> bool {
        match (self, other) {
            (
                View {
                    texture: a,
                    base: x,
                    count: n,
                    ..
                },
                View {
                    texture: b,
                    base: y,
                    count: m,
                    ..
                },
            ) => a == b && *x < y + m && *y < x + n,
            _ => false,
        }
    }
}

impl Material {
    fn commit_id(&mut self) {
        if self.free_ids.pop().is_none() {
            self.next += 1;
        }
    }

    pub(super) fn live(&self) -> bool {
        !self.objects.is_empty()
    }

    pub(super) fn contains(&self, ptr: u64) -> bool {
        self.objects.contains_key(&ptr)
    }

    pub(super) fn invalidate_bindings(&mut self) {
        self.dirty = true;
    }

    pub(super) fn compute_ids(&self, bindings: &[Binding], ids: &mut [u32; 64]) -> Result<()> {
        if bindings.len() > ids.len() || self.mapped != 0 {
            return Err("D3D11 excessive descriptors or mapped compute constants".into());
        }
        for (id, b) in ids.iter_mut().zip(bindings) {
            let slot = b.number as usize;
            *id = *self.slots[CS_OFFSET..OM_OFFSET]
                .get(slot)
                .ok_or("D3D11 compute descriptor index")?;
            if *id == u32::MAX {
                return Err(format!("unbound D3D11 compute descriptor {slot}"));
            }
            if *id == buffer::ID {
                return Err(format!(
                    "unsupported D3D11 raw/structured buffer compute access at slot {slot}"
                ));
            }
        }
        Ok(())
    }

    #[cfg(test)]
    fn display_bindings(&mut self, bindings: &[Binding], ids: &mut [u32; 64]) -> Result<()> {
        self.graphics_bindings(
            std::ptr::null_mut(),
            bindings,
            ids,
            #[cfg(feature = "lab")]
            None,
        )
    }

    #[cold]
    fn zero_buffer(
        &mut self,
        raw: *mut c_void,
        #[cfg(feature = "lab")] remote: Option<&mut lab::Client>,
    ) -> Result<u32> {
        #[cfg(feature = "lab")]
        let local = remote.is_none();
        #[cfg(not(feature = "lab"))]
        let local = true;
        if local && raw.is_null() {
            return Err("missing D3D11 device for null constants".into());
        }
        let id = self.free_ids.last().copied().unwrap_or(self.next);
        check(
            Uniform(65536).create(
                raw,
                id,
                0,
                #[cfg(feature = "lab")]
                remote,
            )?,
            "zero constant buffer",
        )?;
        self.commit_id();
        self.zero_constants = Some(id);
        Ok(id)
    }

    pub(super) fn graphics_bindings(
        &mut self,
        raw: *mut c_void,
        bindings: &[Binding],
        ids: &mut [u32; 64],
        #[cfg(feature = "lab")] mut remote: Option<&mut lab::Client>,
    ) -> Result<()> {
        if bindings.len() > ids.len() || self.mapped != 0 {
            return Err("D3D11 excessive descriptors or mapped constants".into());
        }
        for (dest, b) in ids.iter_mut().zip(bindings) {
            let index = b.number as usize;
            let slot = if index < CS_OFFSET {
                index
            } else if (CS_OFFSET + self.color_count()..CS_OFFSET + 8).contains(&index)
                && ((b.vectors == 0 && b.layers == 1)
                    || (b.layers == Binding::RAW && (1..=512).contains(&b.vectors)))
            {
                OM_OFFSET + index - CS_OFFSET
            } else {
                return Err("invalid D3D11 graphics descriptor".into());
            };
            *dest = self.slots[slot];
            if *dest == u32::MAX {
                if !graphics_uniform(b) {
                    return Err(format!("unbound D3D11 descriptor {}", b.number));
                }
                *dest = match self.zero_constants {
                    Some(id) => id,
                    None => self.zero_buffer(
                        raw,
                        #[cfg(feature = "lab")]
                        remote.as_deref_mut(),
                    )?,
                };
                continue;
            }
            if *dest == buffer::ID {
                if b.layers == Binding::RAW
                    && let Some(&(id, _)) = self.structured_id(self.bound[slot])
                {
                    *dest = id;
                    continue;
                }
                return Err(format!(
                    "unsupported D3D11 raw/structured buffer shader access at slot {}",
                    b.number
                ));
            }
        }
        Ok(())
    }

    pub(super) fn bind(&mut self, raw: *mut c_void, bindings: &[Binding]) -> Result<()> {
        if bindings.is_empty() {
            return Ok(());
        }
        if self.mapped != 0 {
            return Err("D3D11 drawing with mapped constants".into());
        }
        if !self.dirty {
            return Ok(());
        }
        let mut ids = [0; 64];
        self.graphics_bindings(
            raw,
            bindings,
            &mut ids,
            #[cfg(feature = "lab")]
            None,
        )?;
        check(
            unsafe { black_gpu_bind(raw, ids.as_ptr(), bindings.len() as u32) },
            "descriptor set",
        )?;
        self.dirty = false;
        Ok(())
    }
}

impl System {
    pub(super) fn clear_material11(&mut self) -> Result<()> {
        if self.gpu.material.objects.is_empty() {
            return Ok(());
        }
        self.gpu.material.slots.fill(u32::MAX);
        self.gpu.material.sampled.fill(0);
        for i in 0..self.gpu.material.bound.len() {
            let old = std::mem::take(&mut self.gpu.material.bound[i]);
            if old != 0 {
                self.release_material11(old)?;
            }
        }
        self.gpu.material.dirty = true;
        Ok(())
    }

    fn unbind_sampled11(&mut self, output: Kind) -> Result<()> {
        for (stage, mut mask) in self.gpu.material.sampled.into_iter().enumerate() {
            while mask != 0 {
                let index = mask.trailing_zeros() as usize;
                mask &= mask - 1;
                let slot = stage * STAGE_SLOTS as usize + index;
                let m = &mut self.gpu.material;
                let ptr = m.bound[slot];
                if output.overlaps(&m.objects[&ptr].kind) {
                    m.sampled[stage] &= !(1u128 << index);
                    m.bound[slot] = 0;
                    m.slots[slot] = u32::MAX;
                    m.dirty |= slot < CS_OFFSET;
                    self.release_material11(ptr)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn set_pixel_uavs11(
        &mut self,
        img: &Image,
        colors: usize,
        start: u32,
        count: u32,
        ptr: u64,
    ) -> Result<()> {
        if count == u32::MAX {
            return self.set_unordered11(OM_OFFSET, 0, &[[0; 8]; 8][..colors]);
        }
        if start > 8 || count > 8 - start || (count != 0 && (ptr == 0 || start < colors as u32)) {
            return Err("D3D11 pixel UAV range".into());
        }
        let mut list = [[0; 8]; 8];
        if count != 0 {
            let size = count as usize * 8;
            let p = img.offset(ptr, size)?;
            list[start as usize..(start + count) as usize]
                .copy_from_slice(img.mem[p..p + size].as_chunks::<8>().0);
        }
        self.set_unordered11(OM_OFFSET, 0, &list)
    }

    fn set_unordered11(&mut self, offset: usize, start: usize, list: &[[u8; 8]]) -> Result<()> {
        let m = &mut self.gpu.material;
        let old = &m.bound[offset..offset + 8];
        let mut next = [0; 8];
        next.copy_from_slice(old);
        let end = start + list.len();
        for (dst, bytes) in next[start..end].iter_mut().zip(list) {
            *dst = u64::from_le_bytes(*bytes);
        }
        if old == next {
            return Ok(());
        }
        let mut outputs: [Option<&Kind>; 8] = [None; 8];
        for (i, ptr) in next.iter().enumerate() {
            if *ptr == 0 {
                continue;
            }
            let Some(Object {
                kind: kind @ View {
                    unordered: true, ..
                },
                ..
            }) = m.objects.get(ptr)
            else {
                return Err("D3D11 expected unordered view".into());
            };
            if offset == OM_OFFSET
                && !matches!(
                    kind,
                    View {
                        dimension: 4,
                        format: 28,
                        count: 1,
                        ..
                    } | View {
                        dimension: 1,
                        format: 0,
                        first_layer: 0,
                        ..
                    }
                )
            {
                return Err("unsupported D3D11 pixel UAV type".into());
            }
            if outputs[..i]
                .iter()
                .flatten()
                .any(|other| kind.overlaps(other))
            {
                return Err("D3D11 overlapping unordered views".into());
            }
            outputs[i] = Some(kind);
        }
        // Retain every replacement before releasing a view moved to another slot.
        for i in start..end {
            if next[i] != 0 && next[i] != old[i] {
                m.objects.get_mut(&next[i]).unwrap().retain()?;
            }
        }
        for (i, &ptr) in next.iter().enumerate().take(end).skip(start) {
            let m = &mut self.gpu.material;
            let slot = offset + i;
            let old = std::mem::replace(&mut m.bound[slot], ptr);
            if old == ptr {
                continue;
            }
            m.dirty |= offset == OM_OFFSET;
            if ptr != 0 {
                let obj = &m.objects[&ptr];
                m.slots[slot] = obj.id;
                let kind = obj.kind;
                let other = if offset == OM_OFFSET {
                    UAV_OFFSET
                } else {
                    OM_OFFSET
                };
                for j in other..other + 8 {
                    let m = &mut self.gpu.material;
                    let alias = m.bound[j];
                    if alias != 0 && kind.overlaps(&m.objects[&alias].kind) {
                        m.bound[j] = 0;
                        m.slots[j] = u32::MAX;
                        m.dirty |= other == OM_OFFSET;
                        self.release_material11(alias)?;
                    }
                }
                self.unbind_sampled11(kind)?;
            } else {
                m.slots[slot] = u32::MAX;
            }
            if old != 0 {
                self.release_material11(old)?;
            }
        }
        Ok(())
    }

    fn set_material11(
        &mut self,
        img: &Image,
        method: &str,
        start: u32,
        count: u32,
        ptr: u64,
    ) -> Result<()> {
        let (base, limit) = match &method[2..] {
            "SetShaderResources" => (0, 128),
            "SetSamplers" => (SAMPLER_BASE, 16),
            "SetConstantBuffers" => (BUFFER_BASE, 14),
            "SetUnorderedAccessViews" => (STAGE_SLOTS, 8),
            _ => return Err("D3D11 binding method".into()),
        };
        if start > limit || count > limit - start || (count != 0 && ptr == 0) {
            return Err("D3D11 binding range".into());
        }
        let stage = match &method[..2] {
            "PS" => 1,
            "CS" => 2,
            _ => 0,
        };
        if count == 0 {
            return Ok(());
        }
        let size = count as usize * 8;
        let p = img.offset(ptr, size)?;
        let list = img.mem[p..p + size].as_chunks::<8>().0;
        if base == STAGE_SLOTS {
            return self.set_unordered11(UAV_OFFSET, start as usize, list);
        }
        for (i, bytes) in list.iter().enumerate() {
            let mut object = u64::from_le_bytes(*bytes);
            let slot = stage * STAGE_SLOTS as usize + (base + start) as usize + i;
            let m = &mut self.gpu.material;
            let old = m.bound[slot];
            if base == 0
                && object != 0
                && m.conflicts_with_output(object, self.gpu.draw.render_target)
            {
                object = 0;
            }
            if old == object {
                continue;
            }
            if base == 0 && object != 0 && m.bound[UAV_OFFSET..].iter().any(|&p| p != 0) {
                let view = &m.objects.get(&object).ok_or("D3D11 unknown resource")?.kind;
                if !matches!(
                    view,
                    View {
                        unordered: false,
                        ..
                    }
                ) {
                    return Err("D3D11 expected shader resource view".into());
                }
                if m.bound[UAV_OFFSET..]
                    .iter()
                    .any(|p| *p != 0 && view.overlaps(&m.objects[p].kind))
                {
                    object = 0;
                }
            }
            let id = if object == 0 {
                u32::MAX
            } else {
                let r = m.objects.get_mut(&object).ok_or("D3D11 unknown resource")?;
                if !matches!(
                    (base, r.kind),
                    (
                        0,
                        View {
                            unordered: false,
                            ..
                        }
                    ) | (SAMPLER_BASE, Sampler(_))
                        | (BUFFER_BASE, Uniform(_))
                ) {
                    return Err("D3D11 resource type mismatch".into());
                }
                r.retain()?;
                r.id
            };
            if base == 0 {
                let bit = 1u128 << (start as usize + i);
                if object == 0 {
                    m.sampled[stage] &= !bit;
                } else {
                    m.sampled[stage] |= bit;
                }
            }
            m.bound[slot] = object;
            m.dirty |= slot < CS_OFFSET && m.slots[slot] != id;
            m.slots[slot] = id;
            if old != 0 {
                self.release_material11(old)?;
            }
        }
        Ok(())
    }
}

impl System {
    pub(super) fn material_call(
        &mut self,
        method: &str,
        cpu: &Cpu,
        img: &mut Image,
    ) -> Result<u64> {
        let [this, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let sp = cpu.gpr[4];
        let raw = self.gpu.raw;
        let device = this == self.gpu.device;
        let ctx = this == self.gpu.context;
        if device && method == "CreateShaderResourceView" && b != 0 && b == self.gpu.target {
            return self.sample_target11(img, c, d);
        }
        let m = &mut self.gpu.material;
        let id = m.free_ids.last().copied().unwrap_or(m.next);
        let (kind, usage, initial, out) = match method {
            "CreateTexture2D" if device => {
                let [
                    w,
                    h,
                    mips,
                    layers,
                    format,
                    1,
                    0,
                    usage @ (0 | 1),
                    bind @ (8 | 0x80 | 0x88),
                    0,
                    misc @ (0 | 4),
                ] = words(img, b)?
                else {
                    return Err(format!(
                        "unsupported D3D11 sampled texture {:x?} data={}",
                        words::<11>(img, b)?,
                        c != 0
                    ));
                };
                if d != 0 {
                    img.put64(d, 0)?;
                }
                let storage = u32::from(bind & 0x80 != 0);
                if (storage != 0 && (usage != 0 || format != 28 || layers != 1 || misc != 0))
                    || !(1..=2048).contains(&layers)
                    || (misc == 4 && (!layers.is_multiple_of(6) || w != h))
                    || !(1..=4096).contains(&w)
                    || !(1..=4096).contains(&h)
                    || (usage == 1 && c == 0)
                {
                    return Ok(dxgi::INVALID_ARG);
                }
                let full = w.max(h).ilog2() + 1;
                let levels = if mips == 0 { full } else { mips };
                if levels > full {
                    return Ok(dxgi::INVALID_ARG);
                }
                let block = unsafe { black_gpu_sample_layout(raw, format) };
                if block.bytes == 0
                    || (storage != 0 && unsafe { black_gpu_storage11(raw) } == 0)
                    || (misc == 4 && layers > 6 && unsafe { black_gpu_cube_array11(raw) } == 0)
                {
                    return Ok(0x887a0004);
                }
                if block.dim == 1 && w * h * block.bytes > 64 << 20 {
                    return Ok(0x8007000e);
                }
                if layers > 1 {
                    let bytes = (0..levels)
                        .map(|i| {
                            (w >> i).max(1).div_ceil(block.dim)
                                * (h >> i).max(1).div_ceil(block.dim)
                                * block.bytes
                        })
                        .sum::<u32>();
                    if u64::from(bytes) * u64::from(layers) > 256 << 20 {
                        return Ok(0x8007000e);
                    }
                }
                if d == 0 {
                    return Ok(1);
                }
                (
                    Texture {
                        samples: 1,
                        width: w,
                        height: h,
                        depth: 0,
                        bind,
                        format,
                        levels,
                        layers,
                        misc,
                        block,
                    },
                    usage,
                    c,
                    d,
                )
            }
            "CreateTexture3D" if device => {
                if d != 0 {
                    img.put64(d, 0)?;
                }
                let [
                    width,
                    height,
                    depth,
                    levels,
                    format @ (28 | 29),
                    usage @ (0 | 1),
                    bind @ (8 | 0x80 | 0x88),
                    0,
                    0,
                ] = words(img, b)?
                else {
                    if self.graphics_log != 0 {
                        self.graphics_log -= 1;
                        eprintln!(
                            "compat D3D11 unsupported volume {:x?} data={}",
                            words::<9>(img, b)?,
                            c != 0
                        );
                    }
                    return Ok(dxgi::INVALID_ARG);
                };
                let storage = u32::from(bind & 0x80 != 0);
                if !valid_volume(width, height, depth, levels)
                    || (storage != 0 && format != 28)
                    || (usage == 1 && (storage != 0 || c == 0))
                {
                    return Ok(dxgi::INVALID_ARG);
                }
                let levels = if levels == 0 {
                    width.max(height).max(depth).ilog2() + 1
                } else {
                    levels
                };
                let block = unsafe { black_gpu_sample_layout(raw, format) };
                if block.bytes == 0 || (storage != 0 && unsafe { black_gpu_storage11(raw) } == 0) {
                    return Ok(0x887a0004);
                }
                if d == 0 {
                    return Ok(1);
                }
                (
                    Texture {
                        samples: 1,
                        width,
                        height,
                        depth,
                        format,
                        levels,
                        layers: 1,
                        bind,
                        misc: 0,
                        block,
                    },
                    usage,
                    c,
                    d,
                )
            }
            "CreateShaderResourceView" | "CreateUnorderedAccessView" if device => {
                if let Some(obj) = m.objects.get(&b)
                    && matches!(obj.kind, ShaderBuffer(_))
                {
                    return self.shader_buffer_view11(
                        img,
                        b,
                        c,
                        d,
                        method == "CreateUnorderedAccessView",
                    );
                }
                if m.staging(b) {
                    if d != 0 {
                        img.put64(d, 0)?;
                    }
                    return Ok(dxgi::INVALID_ARG);
                }
                let Some(&Object {
                    kind:
                        Texture {
                            format,
                            levels,
                            layers,
                            depth,
                            bind,
                            misc,
                            ..
                        },
                    id: source,
                    ..
                }) = m.objects.get(&b)
                else {
                    if b == 0 {
                        if d != 0 {
                            img.put64(d, 0)?;
                        }
                        return Ok(dxgi::INVALID_ARG);
                    }
                    return Err("D3D11 expected sampled texture".into());
                };
                if d != 0 {
                    img.put64(d, 0)?;
                }
                if matches!(bind, 0x28 | 0x48) && method == "CreateShaderResourceView" {
                    return self.attachment_srv11(img, b, c, d);
                }
                let unordered = method == "CreateUnorderedAccessView";
                if bind & (if unordered { 0x80 } else { 8 }) == 0 {
                    return Ok(dxgi::INVALID_ARG);
                }
                let default_dimension = if depth != 0 {
                    8
                } else if misc == 4 && layers > 6 {
                    10
                } else if misc == 4 {
                    9
                } else if layers > 1 {
                    5
                } else {
                    4
                };
                let (dimension, base, count, first_layer, layer_count) = if unordered {
                    let mip = if c == 0 {
                        0
                    } else {
                        let [fmt, dim, mip, first, n] = words(img, c)?;
                        if (fmt != 0 && fmt != format)
                            || dim != default_dimension
                            || mip >= levels
                            || (depth != 0
                                && (first != 0 || (n != (depth >> mip).max(1) && n != u32::MAX)))
                        {
                            return Ok(dxgi::INVALID_ARG);
                        }
                        mip
                    };
                    (default_dimension, mip, 1, 0, 1)
                } else if c != 0 {
                    let [fmt, dim, first, n, slice, slices] = words(img, c)?;
                    if (fmt != 0 && fmt != format)
                        || first >= levels
                        || n == 0
                        || (n != u32::MAX && n > levels - first)
                    {
                        return Ok(dxgi::INVALID_ARG);
                    }
                    let (start, len) = match dim {
                        8 if depth != 0 => (0, 1),
                        4 if layers == 1 && depth == 0 => (0, 1),
                        9 if misc == 4 => (0, 6),
                        10 if misc == 4 && slice < layers && slice.is_multiple_of(6) => {
                            let available = (layers - slice) / 6;
                            if slices == 0 || (slices != u32::MAX && slices > available) {
                                return Ok(dxgi::INVALID_ARG);
                            }
                            (slice, slices.min(available) * 6)
                        }
                        5 if depth == 0
                            && slice < layers
                            && slices != 0
                            && (slices == u32::MAX || slices <= layers - slice) =>
                        {
                            (slice, slices.min(layers - slice))
                        }
                        _ => return Ok(dxgi::INVALID_ARG),
                    };
                    (dim, first, n.min(levels - first), start, len)
                } else {
                    (default_dimension, 0, levels, 0, layers)
                };
                if dimension == 10 && unsafe { black_gpu_cube_array11(raw) } == 0 {
                    return Ok(0x887a0004);
                }
                if d == 0 {
                    return Ok(1);
                }
                let kind = View {
                    texture: b,
                    unordered,
                    dimension,
                    format,
                    base,
                    count,
                    first_layer,
                    layer_count: if unordered && depth != 0 {
                        (depth >> base).max(1)
                    } else {
                        layer_count
                    },
                };
                let view = if !unordered
                    && dimension == default_dimension
                    && count == levels
                    && layer_count == layers
                {
                    source
                } else {
                    check(
                        kind.create(
                            raw,
                            id,
                            source,
                            #[cfg(feature = "lab")]
                            self.gpu.draw.remote.as_deref_mut(),
                        )?,
                        "texture view",
                    )?;
                    m.commit_id();
                    id
                };
                m.retain(b)?;
                return self.add_material11(img, Object::new(kind, view, 0), d);
            }
            "CreateSamplerState" if device => {
                let desc = words(img, b)?;
                let [_, _, _, _, bias, _, _, _, _, _, _, min, max] = desc;
                let [bias, min, max] = [bias, min, max].map(f32::from_bits);
                if c != 0 {
                    img.put64(c, 0)?;
                }
                if !bias.is_finite()
                    || !min.is_finite()
                    || !max.is_finite()
                    || min > max
                    || !(-16.0..16.0).contains(&bias)
                    || desc[0] & 0x180 == 0x80 && !(1..=8).contains(&desc[6])
                {
                    return Ok(dxgi::INVALID_ARG);
                }
                if c == 0 {
                    return Ok(1);
                }
                (Sampler(desc), 0, 0, c)
            }
            "CreateBuffer" if device => {
                let [size, usage, 4, access, 0, 0] = words(img, b)? else {
                    return Err("D3D11 uniform buffer description".into());
                };
                if !matches!((usage, access), (0 | 1, 0) | (2, 0x10000)) {
                    return Err("D3D11 constant buffer usage".into());
                }
                (Uniform(size), usage, c, d)
            }
            "CSSetShaderResources"
            | "CSSetUnorderedAccessViews"
            | "CSSetSamplers"
            | "CSSetConstantBuffers"
            | "VSSetConstantBuffers"
            | "PSSetConstantBuffers"
            | "VSSetShaderResources"
            | "PSSetShaderResources"
            | "VSSetSamplers"
            | "PSSetSamplers"
                if ctx =>
            {
                self.set_material11(img, method, b as u32, c as u32, d)?;
                return Ok(0);
            }
            "UpdateSubresource" if ctx => {
                let object = m.objects.get(&b).ok_or("D3D11 update resource")?;
                if matches!(
                    object.kind,
                    Texture {
                        bind: 0x40 | 0x48,
                        ..
                    }
                ) {
                    return Err("D3D11 depth texture cannot be updated".into());
                }
                if object.usage != 0 {
                    return Err("D3D11 update requires default usage".into());
                }
                if let ShaderBuffer([size, ..]) = object.kind {
                    if d != 0
                        && m.structured.contains_key(&b)
                        && words::<6>(img, d)? != [0, 0, 0, size, 1, 1]
                    {
                        return Err("partial CPU update of GPU-written structured buffer".into());
                    }
                    let result = buffer::update(
                        img,
                        object.mapping,
                        size,
                        c as u32,
                        d,
                        img.read64(sp + 40)?,
                    )?;
                    m.objects.get_mut(&b).unwrap().version += 1;
                    return Ok(result);
                }
                let source = Upload::Update {
                    level: c as u32,
                    region: d,
                    data: img.read64(sp + 40)?,
                    pitch: img.read64(sp + 48)? as u32,
                    slice: if matches!(object.kind, Texture { depth: 1.., .. }) {
                        img.read64(sp + 56)? as u32
                    } else {
                        0
                    },
                };
                object.upload(
                    raw,
                    img,
                    source,
                    #[cfg(feature = "lab")]
                    self.gpu.draw.remote.as_deref_mut(),
                )?;
                return Ok(0);
            }
            "Map" | "Unmap" if ctx && m.objects.get(&b).is_some_and(|o| o.id == buffer::ID) => {
                return buffer::map(m.objects.get_mut(&b).unwrap(), method, img, cpu);
            }
            "Map" if ctx && c as u32 == 0 && d as u32 == 4 && img.read64(sp + 40)? as u32 == 0 => {
                let Some(&Object {
                    kind: Uniform(size),
                    usage: 2,
                    mapped: false,
                    mapping,
                    ..
                }) = m.objects.get(&b)
                else {
                    return Err("D3D11 discard requires dynamic buffer".into());
                };
                let out = img.read64(sp + 48)?;
                let address = if mapping == 0 {
                    self.alloc(img, size as u64)?
                } else {
                    mapping
                };
                let m = &mut self.gpu.material;
                let object = m.objects.get_mut(&b).unwrap();
                object.mapping = address;
                object.mapped = true;
                m.mapped += 1;
                img.put64(out, address)?;
                img.put64(out + 8, (size as u64) | ((size as u64) << 32))?;
                return Ok(0);
            }
            "Unmap" if ctx && c as u32 == 0 => {
                let object = m
                    .objects
                    .get_mut(&b)
                    .filter(|o| o.mapped)
                    .ok_or("D3D11 buffer not mapped")?;
                object.upload(
                    raw,
                    img,
                    Upload::Update {
                        level: 0,
                        region: 0,
                        data: object.mapping,
                        pitch: 0,
                        slice: 0,
                    },
                    #[cfg(feature = "lab")]
                    self.gpu.draw.remote.as_deref_mut(),
                )?;
                object.mapped = false;
                m.mapped -= 1;
                return Ok(0);
            }
            _ => return Err(format!("unsupported D3D11 material call {method}")),
        };
        let rc = kind.create(
            raw,
            id,
            0,
            #[cfg(feature = "lab")]
            self.gpu.draw.remote.as_deref_mut(),
        )?;
        if rc == -8 && matches!(kind, Sampler(_)) {
            return Ok(0x887a0004);
        }
        check(
            rc,
            match kind {
                Texture { depth: 0, .. } => "sampled texture",
                Texture { .. } => "volume texture",
                Uniform(_) => "constant buffer",
                _ => "sampler",
            },
        )?;
        let object = Object::new(kind, id, usage);
        if initial != 0 {
            object.upload(
                raw,
                img,
                Upload::Initial(initial),
                #[cfg(feature = "lab")]
                self.gpu.draw.remote.as_deref_mut(),
            )?;
        } else if usage == 1 {
            return Err("D3D11 missing immutable data".into());
        }
        self.gpu.material.commit_id();
        self.add_material11(img, object, out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_constant_buffer_is_internal_and_read_only_for_graphics() -> Result<()> {
        let mut m = Material::default();
        let mut ids = [0; 64];
        let vs = Binding {
            number: BUFFER_BASE,
            layers: 0,
            vectors: 4096,
        };
        let ps = Binding {
            number: STAGE_SLOTS + BUFFER_BASE + 13,
            vectors: 1,
            ..vs
        };
        assert!(m.display_bindings(&[vs], &mut ids).is_err());
        assert_eq!((m.zero_constants, m.next), (None, 0));
        m.zero_constants = Some(7);
        m.display_bindings(&[vs, ps], &mut ids)?;
        assert_eq!(&ids[..2], &[7, 7]);
        assert_eq!(m.slots[vs.number as usize], u32::MAX);
        assert!(!m.live());
        for b in [
            Binding { number: 0, ..vs },
            Binding {
                number: SAMPLER_BASE,
                ..vs
            },
            Binding {
                number: BUFFER_BASE + 14,
                ..vs
            },
            Binding { vectors: 0, ..vs },
            Binding {
                vectors: 4097,
                ..vs
            },
            Binding { layers: 1, ..vs },
        ] {
            assert!(m.display_bindings(&[b], &mut ids).is_err());
        }
        assert!(m.compute_ids(&[vs], &mut ids).is_err());
        Ok(())
    }

    #[test]
    fn compute_views_keep_disjoint_mips_and_unbind_overlaps() -> Result<()> {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let addr = img.stack - 32;
        for (ptr, unordered, base, count) in [
            (1, false, 0, 1),
            (2, false, 0, 3),
            (3, true, 1, 1),
            (4, true, 2, 1),
            (5, true, 2, 1),
        ] {
            let view = View {
                texture: 10,
                unordered,
                dimension: 4,
                format: 28,
                base,
                count,
                first_layer: 0,
                layer_count: 1,
            };
            sys.gpu
                .material
                .objects
                .insert(ptr, Object::new(view, ptr as u32, 0));
        }
        img.put64(addr, 1)?;
        img.put64(addr + 8, 2)?;
        sys.set_material11(&img, "CSSetShaderResources", 0, 2, addr)?;
        sys.set_material11(&img, "PSSetShaderResources", 127, 1, addr + 8)?;
        sys.gpu.material.dirty = false;
        img.put64(addr, 3)?;
        img.put64(addr + 8, 4)?;
        sys.set_material11(&img, "CSSetUnorderedAccessViews", 0, 2, addr)?;
        assert!(sys.gpu.material.dirty);
        assert_eq!(sys.gpu.material.objects[&2].refs, 1);
        assert_eq!(&sys.gpu.material.bound[CS_OFFSET..CS_OFFSET + 2], &[1, 0]);
        assert_eq!(sys.gpu.material.bound[STAGE_SLOTS as usize + 127], 0);
        sys.gpu.material.dirty = false;
        img.put64(addr, 2)?;
        sys.set_material11(&img, "VSSetShaderResources", 0, 1, addr)?;
        assert_eq!(sys.gpu.material.bound[0], 0);
        img.put64(addr, 5)?;
        assert!(
            sys.set_material11(&img, "CSSetUnorderedAccessViews", 0, 2, addr)
                .is_err()
        );
        img.put64(addr, 4)?;
        img.put64(addr + 8, 3)?;
        sys.set_material11(&img, "CSSetUnorderedAccessViews", 0, 2, addr)?;
        assert!(!sys.gpu.material.dirty);
        let bindings = [0, STAGE_SLOTS, STAGE_SLOTS + 1].map(|number| Binding {
            number,
            vectors: 0,
            layers: 1,
        });
        let mut ids = [0; 64];
        sys.gpu.material.compute_ids(&bindings, &mut ids)?;
        assert_eq!(&ids[..3], &[1, 4, 3]);
        let pixel = [Binding {
            number: 2 * STAGE_SLOTS + 1,
            vectors: 0,
            layers: 1,
        }];
        assert!(sys.set_pixel_uavs11(&img, 2, 1, 1, addr).is_err());
        assert!(sys.set_pixel_uavs11(&img, 1, 7, 2, addr).is_err());
        sys.set_pixel_uavs11(&img, 1, 1, 1, addr)?;
        assert!(sys.gpu.material.dirty);
        assert_eq!(&sys.gpu.material.bound[UAV_OFFSET..UAV_OFFSET + 2], &[0, 3]);
        sys.gpu.material.display_bindings(&pixel, &mut ids)?;
        assert_eq!(ids[0], 4);
        sys.set_pixel_uavs11(&img, 1, 0, u32::MAX, 0)?;
        sys.gpu.material.display_bindings(&pixel, &mut ids)?;
        sys.set_material11(&img, "CSSetUnorderedAccessViews", 0, 1, addr)?;
        assert!(sys.gpu.material.display_bindings(&pixel, &mut ids).is_err());
        sys.set_pixel_uavs11(&img, 1, 1, 1, addr)?;
        sys.set_pixel_uavs11(&img, 2, 0, u32::MAX, 0)?;
        assert!(sys.gpu.material.display_bindings(&pixel, &mut ids).is_err());
        assert!(
            sys.set_material11(&img, "CSSetShaderResources", 0, 1, addr)
                .is_err()
        );
        assert!(
            sys.set_material11(&img, "CSSetUnorderedAccessViews", 7, 2, addr)
                .is_err()
        );
        sys.clear_material11()?;
        assert!(sys.gpu.material.compute_ids(&bindings, &mut ids).is_err());
        assert!(sys.gpu.material.objects.values().all(|o| o.refs == 1));
        Ok(())
    }
}
