use super::dxbc::{BUFFER_BASE, Binding, SAMPLER_BASE, STAGE_SLOTS};
use super::*;
use crate::hash::Numbers;
use std::fmt::Write as _;

mod attachment;
pub(super) use attachment::DepthFormat;
mod buffer;
#[cfg(feature = "lab")]
pub(in crate::win::d3d11) mod display;
pub(super) mod objects;
mod staging;
pub(super) mod storage;

// Sampled and staging textures share a mip chain. The 64 MiB upload
// limit applies per level, so an 8192-square BC3 image fits exactly.
const TEXTURE_SIDE: u32 = 8192;
const TEXTURE_LEVELS: usize = TEXTURE_SIDE.ilog2() as usize + 1;

// Graphics binding numbers use banks 0 (VS), 1 (PS), 3 (HS) and 4 (DS).
// Bank 2 is reserved for pixel UAVs. Compute uses its own descriptor set.
const PIXEL_UAV: usize = 2 * STAGE_SLOTS as usize;
const COMPUTE: usize = 5;
const CS_OFFSET: usize = COMPUTE * STAGE_SLOTS as usize;

fn graphics_slot(index: usize) -> bool {
    index < PIXEL_UAV || (3 * STAGE_SLOTS as usize..CS_OFFSET).contains(&index)
}
const UAV_OFFSET: usize = CS_OFFSET + STAGE_SLOTS as usize;
// The D3D11.1 context tracks all compute slots even when the current
// shader only addresses a subset. An inactive slot can still alias an SRV.
const CS_UAVS: usize = 64;
const OM_OFFSET: usize = UAV_OFFSET + CS_UAVS;
const SLOT_COUNT: usize = OM_OFFSET + 8;

/// Array and volume views as `Binding::layers` stores them.
const ARRAY_VIEW: u32 = u32::MAX;
const VOLUME_VIEW: u32 = u32::MAX - 1;

fn graphics_uniform(b: &Binding) -> bool {
    graphics_slot(b.number as usize)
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
        format: u32,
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
    fn black_gpu_argument_buffer11(gpu: *mut c_void, id: u32, size: u32, bind: u32) -> i32;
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
    fn black_gpu_fill_view11(gpu: *mut c_void, id: u32) -> i32;
    fn black_gpu_mips11(gpu: *mut c_void, id: u32) -> i32;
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
    fn source(&self, img: &dyn d3d12::Guest, index: u32) -> Result<(u64, u32, u32)> {
        let (data, pitch, slice) = match *self {
            Self::Initial(base) => {
                let addr = base
                    .checked_add(u64::from(index) * 16)
                    .ok_or("D3D11 subresource pointer")?;
                let [lo, hi, pitch, slice] = d3d12::words(img, addr)?;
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

/// The typed format of the image that `Kind::create` makes.
fn image_format(bind: u32, format: u32) -> u32 {
    if bind & 0x80 != 0 {
        storage::image_format(format)
    } else {
        format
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
        img: &dyn d3d12::Guest,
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
                let source = img.bytes(data, size as usize)?;
                #[cfg(feature = "lab")]
                if let Some(client) = remote {
                    return client.record(display::CONSTANTS, &[self.id], source);
                }
                check(
                    unsafe { black_gpu_constants(raw, self.id, source.as_ptr(), source.len()) },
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
                    let mut sources = [Pixels::default(); TEXTURE_LEVELS];
                    for i in 0..count {
                        let (data, pitch, slice) = upload.source(img, face * levels + i)?;
                        let mut w = (width >> (mip + i)).max(1);
                        let mut h = (height >> (mip + i)).max(1);
                        let slices = (depth >> (mip + i)).max(1);
                        if region != 0 && depth != 0 {
                            if d3d12::words::<6>(img, region)? != [0, 0, 0, w, h, slices] {
                                return Err("D3D11 partial volume upload".into());
                            }
                        } else if region != 0 {
                            let [x, y, 0, right, bottom, 1] = d3d12::words(img, region)? else {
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
                        let source = img.bytes(data, size)?;
                        #[cfg(feature = "lab")]
                        if let Some(client) = remote.as_deref_mut() {
                            display::send_pixels(
                                client,
                                self.id,
                                base + face * levels + i,
                                rect,
                                row,
                                [pitch, gap],
                                source,
                            )?;
                            continue;
                        }
                        sources[i as usize] = Pixels {
                            data: source.as_ptr(),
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
    structured: Numbers<u64, (u32, u64)>,
    attachments: attachment::Attachments,
    objects: Numbers<u64, Object>,
    target_reads: Numbers<u64, bool>,
    readback: Numbers<(u64, u32), staging::Readback>,
    pub tables: [u64; 3],
    next: u32,
    /// Objects that stand for empty slots, by descriptor type.
    nulls: Numbers<(u32, u32), u32>,
    /// Comparison samplers without the comparison, by their description.
    plain: Numbers<[u32; 13], u32>,
    free_ids: Vec<u32>,
    bound: [u64; SLOT_COUNT],
    slots: [u32; SLOT_COUNT],
    sampled: [u128; COMPUTE + 1],
    dirty: bool,
    mapped: u32,
}

impl Default for Material {
    fn default() -> Self {
        Self {
            buffer_bytes: 0,
            buffer_objects: 0,
            structured: Numbers::default(),
            objects: Numbers::default(),
            readback: Numbers::default(),
            target_reads: Numbers::default(),
            attachments: Default::default(),
            tables: [0; 3],
            next: 0,
            nulls: Numbers::default(),
            plain: Numbers::default(),
            free_ids: Vec::new(),
            bound: [0; SLOT_COUNT],
            slots: [u32::MAX; SLOT_COUNT],
            sampled: [0; COMPUTE + 1],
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
                levels,
                depth: 0,
                bind: bind @ (0x28 | 0xa8),
                ..
            } if format == 42 || !storage::integer(format) => unsafe {
                attachment::black_gpu_attachment11(
                    raw,
                    id,
                    width,
                    height,
                    format,
                    levels,
                    bind & 0x80,
                )
            },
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
                format,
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
                    format,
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
            ShaderBuffer([size, _, bind @ (8 | 0x80 | 0x88), 0, buffer::INDIRECT, 4]) => unsafe {
                black_gpu_argument_buffer11(raw, id, size, bind)
            },
            ShaderBuffer(
                [
                    size,
                    _,
                    bind @ (8 | 0x80 | 0x88),
                    0,
                    buffer::STRUCTURED | buffer::RAW,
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
    /// Maps a dynamic buffer that already has guest memory. `None` leaves
    /// every other case, and every error, to the dispatcher.
    pub(super) fn remap11(&mut self, ptr: u64, mode: u32) -> Option<(u64, u32)> {
        let object = self
            .objects
            .get_mut(&ptr)
            .filter(|o| !o.mapped && o.mapping != 0)?;
        let size = match object.kind {
            Uniform(size) if object.usage == 2 && mode == 4 => {
                self.mapped += 1;
                size
            }
            ShaderBuffer([size, 2, ..]) if matches!(mode, 2 | 4) => size,
            _ => return None,
        };
        object.mapped = true;
        Some((object.mapping, size))
    }

    /// Whether `ptr` is a buffer that `unmap_material11` can unmap.
    pub(super) fn mapped_buffer(&self, ptr: u64) -> bool {
        self.objects
            .get(&ptr)
            .is_some_and(|o| o.mapped && matches!(o.kind, Uniform(_) | ShaderBuffer(_)))
    }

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

    /// Whether the output stage holds unordered views.
    pub(super) fn pixel_uavs11(&self) -> bool {
        self.bound[OM_OFFSET..].iter().any(|v| *v != 0)
    }

    pub(super) fn invalidate_bindings(&mut self) {
        self.dirty = true;
    }

    /// Stores to an unbound UAV are discarded. No workgroup can affect
    /// another resource if none of the shader's outputs are bound.
    pub(super) fn compute_outputs(&self, bindings: &[Binding]) -> bool {
        bindings.iter().any(|b| {
            b.number >= STAGE_SLOTS
                && self.bound[UAV_OFFSET..OM_OFFSET]
                    .get((b.number - STAGE_SLOTS) as usize)
                    .is_none_or(|&view| view != 0)
        })
    }

    pub(super) fn compute_ids(
        &mut self,
        raw: *mut c_void,
        img: &dyn d3d12::Guest,
        bindings: &[Binding],
        ids: &mut [u32; 64],
        #[cfg(feature = "lab")] mut remote: Option<&mut lab::Client>,
    ) -> Result<()> {
        if bindings.len() > ids.len() || self.mapped != 0 {
            return Err("D3D11 excessive descriptors or mapped compute constants".into());
        }
        for (id, b) in ids.iter_mut().zip(bindings) {
            let slot = b.number as usize;
            *id = *self.slots[CS_OFFSET..OM_OFFSET]
                .get(slot)
                .ok_or("D3D11 compute descriptor index")?;
            if *id == u32::MAX {
                if b.number >= STAGE_SLOTS {
                    return Err(format!("unbound D3D11 compute descriptor {slot}"));
                }
                *id = self.null_object(
                    raw,
                    b,
                    false,
                    #[cfg(feature = "lab")]
                    remote.as_deref_mut(),
                )?;
            } else if *id == buffer::ID {
                if b.layers != Binding::RAW {
                    return Err(format!(
                        "D3D11 compute shader reads the buffer at slot {slot} as an image"
                    ));
                }
                *id = self.prepare_buffer(
                    raw,
                    img,
                    b.vectors,
                    self.bound[CS_OFFSET + slot],
                    b.number >= STAGE_SLOTS,
                    #[cfg(feature = "lab")]
                    remote.as_deref_mut(),
                )?;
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

    /// A comparison against an empty slot fails. The depth that makes it fail
    /// is the far one when the bound sampler passes nearer or equal values.
    fn passes_near(&self, bindings: &[Binding]) -> bool {
        bindings.iter().any(|b| {
            b.layers == Binding::COMPARISON
                && (SAMPLER_BASE..BUFFER_BASE).contains(&(b.number % STAGE_SLOTS))
                && matches!(
                    self.objects
                        .get(&self.bound[b.number as usize])
                        .map(|o| o.kind),
                    Some(Sampler([_, _, _, _, _, _, 5 | 7, ..]))
                )
        })
    }

    /// The object an empty slot reads from: zeros for textures and buffers,
    /// the default state for samplers.
    #[cold]
    fn null_object(
        &mut self,
        raw: *mut c_void,
        b: &Binding,
        far: bool,
        #[cfg(feature = "lab")] mut remote: Option<&mut lab::Client>,
    ) -> Result<u32> {
        let missing = || format!("unbound D3D11 descriptor {} type={:#x}", b.number, b.layers);
        let slot = b.number % STAGE_SLOTS;
        let sampled = slot < SAMPLER_BASE && graphics_slot(b.number as usize);
        let texture = |depth, layers, misc| Texture {
            samples: 1,
            width: 1,
            height: 1,
            depth,
            format: 28,
            levels: 1,
            layers,
            bind: 8,
            misc,
            block: TexelBlock { bytes: 4, dim: 1 },
        };
        let (key, kind) = match b.layers {
            0 if graphics_uniform(b) => ((0, 0), Uniform(65536)),
            Binding::RAW if sampled && b.vectors <= 512 => {
                let stride = b.vectors * 4;
                let desc = if stride == 0 {
                    [4, 1, 8, 0, buffer::RAW, 0]
                } else {
                    [stride, 1, 8, 0, buffer::STRUCTURED, stride]
                };
                ((b.layers, stride), ShaderBuffer(desc))
            }
            1 if sampled && b.vectors == 0 => ((1, 0), texture(0, 1, 0)),
            6 if sampled => ((6, 0), texture(0, 6, 4)),
            ARRAY_VIEW if sampled => ((ARRAY_VIEW, 0), texture(0, 2, 0)),
            VOLUME_VIEW if sampled => ((VOLUME_VIEW, 0), texture(1, 1, 0)),
            layers @ (0 | Binding::COMPARISON)
                if (SAMPLER_BASE..BUFFER_BASE).contains(&slot) && b.vectors == 0 =>
            {
                let [filter, option] = if layers == 0 { [0x15, 1] } else { [0x95, 1] };
                let lod = [f32::MIN.to_bits(), f32::MAX.to_bits()];
                let compare = if layers == 0 { 0 } else { option };
                let desc = [filter, 3, 3, 3, 0, 1, compare, 0, 0, 0, 0, lod[0], lod[1]];
                ((2, filter), Sampler(desc))
            }
            Binding::COMPARISON | Binding::CUBE_COMPARISON if sampled => {
                let cube = b.layers == Binding::CUBE_COMPARISON;
                let mut depth = texture(0, if cube { 6 } else { 1 }, if cube { 4 } else { 0 });
                if let Texture {
                    format,
                    bind,
                    block,
                    ..
                } = &mut depth
                {
                    (*format, *bind, block.bytes) = (19, 0x48, 8);
                }
                ((b.layers, u32::from(far)), depth)
            }
            _ => return Err(missing()),
        };
        if let Some(&id) = self.nulls.get(&key) {
            return Ok(id);
        }
        if key != (0, 0) && std::env::var_os("BLACK_GUEST_DEBUG").is_some() {
            eprintln!(
                "compat D3D11 null descriptor number={} type={key:x?}",
                b.number
            );
        }
        #[cfg(feature = "lab")]
        let local = remote.is_none();
        #[cfg(not(feature = "lab"))]
        let local = true;
        if local && raw.is_null() {
            return Err(missing());
        }
        let id = self.free_ids.last().copied().unwrap_or(self.next);
        check(
            kind.create(
                raw,
                id,
                0,
                #[cfg(feature = "lab")]
                remote.as_deref_mut(),
            )?,
            "null descriptor",
        )?;
        self.commit_id();
        if let ShaderBuffer([size, ..]) = kind {
            let zero = [0u8; 2048];
            let zero = &zero[..size as usize];
            #[cfg(feature = "lab")]
            if let Some(client) = remote.as_deref_mut() {
                client.record(display::CONSTANTS, &[id], zero)?;
            }
            if local {
                check(
                    unsafe { black_gpu_constants(raw, id, zero.as_ptr(), zero.len()) },
                    "null buffer upload",
                )?;
            }
        }
        if let Texture {
            layers, bind: 0x48, ..
        } = kind
        {
            let depth = if far { 1f32 } else { 0. };
            for face in 0..layers {
                #[cfg(feature = "lab")]
                if let Some(client) = remote.as_deref_mut() {
                    let args = [id, 3, depth.to_bits(), 0, face];
                    client.record(
                        display::CLEAR_DEPTH,
                        &args[..4 + usize::from(face != 0)],
                        &[],
                    )?;
                    continue;
                }
                check(
                    unsafe { attachment::black_gpu_clear_depth11(raw, id, 3, depth, 0, face) },
                    "null depth clear",
                )?;
            }
            let view = self.free_ids.last().copied().unwrap_or(self.next);
            attachment::srv(
                raw,
                view,
                id,
                21,
                true,
                [0, 1],
                #[cfg(feature = "lab")]
                remote,
            )?;
            self.commit_id();
            self.nulls.insert(key, view);
            return Ok(view);
        }
        if let Texture { layers, .. } = kind {
            let zero = [0u8; 4];
            for layer in 0..layers {
                #[cfg(feature = "lab")]
                if let Some(client) = remote.as_deref_mut() {
                    display::send_pixels(client, id, layer, [0; 4], 4, [4, 0], &zero)?;
                    continue;
                }
                let source = Pixels {
                    data: zero.as_ptr(),
                    size: 4,
                    pitch: 4,
                    slice: 0,
                };
                check(
                    unsafe { black_gpu_pixels(raw, id, layer, 1, std::ptr::null(), &source) },
                    "null texture upload",
                )?;
            }
        }
        self.nulls.insert(key, id);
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
            let slot = if graphics_slot(index) {
                index
            } else if (PIXEL_UAV + self.color_count()..PIXEL_UAV + 8).contains(&index)
                && ((b.vectors == 0 && b.layers == 1)
                    || (b.layers == Binding::RAW && (1..=512).contains(&b.vectors)))
            {
                OM_OFFSET + index - PIXEL_UAV
            } else {
                return Err("invalid D3D11 graphics descriptor".into());
            };
            *dest = self.slots[slot];
            if *dest == u32::MAX {
                *dest = self.null_object(
                    raw,
                    b,
                    self.passes_near(bindings),
                    #[cfg(feature = "lab")]
                    remote.as_deref_mut(),
                )?;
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
        let mut code = unsafe { black_gpu_bind(raw, ids.as_ptr(), bindings.len() as u32) };
        if code != 0 && self.complete(raw, bindings, &mut ids)? {
            code = unsafe { black_gpu_bind(raw, ids.as_ptr(), bindings.len() as u32) };
        }
        if code != 0 {
            return Err(format!(
                "Vulkan descriptor set returned {code}: {}",
                self.describe(bindings, &ids)
            ));
        }
        self.dirty = false;
        Ok(())
    }

    /// Supplies what D3D11 lets a program leave out and Vulkan does not. Texels
    /// that nobody wrote become zeros. A plain sampler where the shader compares,
    /// or the reverse, becomes the default state of the declared kind.
    #[cold]
    fn complete(
        &mut self,
        raw: *mut c_void,
        bindings: &[Binding],
        ids: &mut [u32; 64],
    ) -> Result<bool> {
        let mut changed = false;
        for (id, b) in ids.iter_mut().zip(bindings) {
            let index = b.number as usize;
            let slot = b.number % STAGE_SLOTS;
            if !graphics_slot(index) || slot >= BUFFER_BASE {
                continue;
            }
            if slot < SAMPLER_BASE {
                match unsafe { black_gpu_fill_view11(raw, *id) } {
                    0 => {}
                    1 => changed = true,
                    code => check(code, "fill unwritten texture")?,
                }
                continue;
            }
            let Some(Sampler(desc)) = self.objects.get(&self.bound[index]).map(|o| o.kind) else {
                continue;
            };
            let compares = desc[0] & 0x80 != 0;
            if compares && b.layers != Binding::COMPARISON {
                *id = self.plain_sampler(raw, desc)?;
                changed = true;
            } else if !compares && b.layers == Binding::COMPARISON {
                *id = self.null_object(
                    raw,
                    b,
                    false,
                    #[cfg(feature = "lab")]
                    None,
                )?;
                changed = true;
            }
        }
        Ok(changed)
    }

    /// Makes zeros of the texels that nobody wrote and a compute shader is about to read.
    #[cold]
    pub(super) fn fill_sources11(
        &self,
        raw: *mut c_void,
        bindings: &[Binding],
        ids: &[u32],
    ) -> Result<bool> {
        let mut changed = false;
        for (&id, _) in ids
            .iter()
            .zip(bindings)
            .filter(|(_, b)| b.number < SAMPLER_BASE)
        {
            match unsafe { black_gpu_fill_view11(raw, id) } {
                0 => {}
                1 => changed = true,
                code => check(code, "fill unwritten texture")?,
            }
        }
        Ok(changed)
    }

    /// The filter and addressing of a comparison sampler, for a shader that only samples.
    fn plain_sampler(&mut self, raw: *mut c_void, mut desc: [u32; 13]) -> Result<u32> {
        desc[0] &= !0x80;
        desc[6] = 0;
        if let Some(&id) = self.plain.get(&desc) {
            return Ok(id);
        }
        let id = self.free_ids.last().copied().unwrap_or(self.next);
        let status = Sampler(desc).create(
            raw,
            id,
            0,
            #[cfg(feature = "lab")]
            None,
        )?;
        check(status, "sampler without comparison")?;
        self.commit_id();
        self.plain.insert(desc, id);
        Ok(id)
    }

    #[cold]
    pub(super) fn about(&self, ptr: u64) -> String {
        match self.objects.get(&ptr).map(|o| o.kind) {
            Some(Texture {
                samples,
                width,
                height,
                depth,
                format,
                levels,
                layers,
                bind,
                misc,
                ..
            }) => format!(
                "texture {width}x{height}x{depth} format={format} mips={levels} layers={layers} samples={samples} bind={bind:#x} misc={misc:#x}"
            ),
            Some(ShaderBuffer(desc)) => format!("buffer {desc:x?}"),
            Some(_) => "other object".into(),
            None => "unknown resource".into(),
        }
    }

    #[cold]
    fn describe(&self, bindings: &[Binding], ids: &[u32; 64]) -> String {
        let mut text = String::new();
        for (id, b) in ids.iter().zip(bindings) {
            let bound = self.bound.get(b.number as usize).copied().unwrap_or(0);
            let _ = write!(text, "[{} {:#x}/{} id={id} ", b.number, b.layers, b.vectors);
            let _ = match self.objects.get(&bound).map(|o| o.kind) {
                None => write!(text, "empty]"),
                Some(Uniform(size)) => write!(text, "uniform {size}]"),
                Some(Sampler([filter, ..])) => write!(text, "sampler {filter:#x}]"),
                Some(ShaderBuffer(desc)) => write!(text, "buffer {desc:x?}]"),
                Some(Staging { .. }) => write!(text, "staging]"),
                Some(Texture { format, bind, .. }) => {
                    write!(text, "texture format={format} bind={bind:#x}]")
                }
                Some(View {
                    texture,
                    dimension,
                    format,
                    base,
                    count,
                    layer_count,
                    ..
                }) => {
                    let source = self.objects.get(&texture).map(|o| o.kind);
                    let bind = match source {
                        Some(Texture { bind, .. }) => bind,
                        _ => 0,
                    };
                    write!(
                        text,
                        "view dim={dimension} format={format} mips={base}+{count} layers={layer_count} bind={bind:#x}]"
                    )
                }
            };
        }
        text
    }
}

impl Graphics {
    /// UpdateSubresource of a texture or of constants, which can run again
    /// after an error.
    pub(super) fn update_material11(&mut self, cpu: &Cpu, img: &dyn d3d12::Guest) -> Result<()> {
        let [b, c, d, sp] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9], cpu.gpr[4]];
        let object = (self.material.objects.get(&b)).ok_or("D3D11 update resource")?;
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
        let stack = |at| img.read64(sp.checked_add(at).ok_or("D3D11 update stack")?);
        object.upload(
            self.raw,
            img,
            Upload::Update {
                level: c as u32,
                region: d,
                data: stack(40)?,
                pitch: stack(48)? as u32,
                slice: if matches!(object.kind, Texture { depth: 1.., .. }) {
                    stack(56)? as u32
                } else {
                    0
                },
            },
            #[cfg(feature = "lab")]
            self.draw.remote.as_deref_mut(),
        )
    }

    pub(super) fn unmap_material11(&mut self, ptr: u64, img: &dyn d3d12::Guest) -> Result<()> {
        let m = &mut self.material;
        let object = m
            .objects
            .get_mut(&ptr)
            .filter(|o| o.mapped)
            .ok_or("D3D11 buffer not mapped")?;
        if object.id == buffer::ID {
            object.mapped = false;
            object.version += 1;
            return Ok(());
        }
        object.upload(
            self.raw,
            img,
            Upload::Update {
                level: 0,
                region: 0,
                data: object.mapping,
                pitch: 0,
                slice: 0,
            },
            #[cfg(feature = "lab")]
            self.draw.remote.as_deref_mut(),
        )?;
        object.mapped = false;
        m.mapped -= 1;
        Ok(())
    }

    fn unbind_sampled11(&mut self, output: Kind) -> Result<()> {
        for (stage, mut mask) in self.material.sampled.into_iter().enumerate() {
            while mask != 0 {
                let index = mask.trailing_zeros() as usize;
                mask &= mask - 1;
                let slot = stage * STAGE_SLOTS as usize + index;
                let m = &mut self.material;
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
        img: &dyn d3d12::Guest,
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
            list[start as usize..(start + count) as usize]
                .copy_from_slice(img.bytes(ptr, size)?.as_chunks::<8>().0);
        }
        self.set_unordered11(OM_OFFSET, 0, &list)
    }

    fn set_unordered11(&mut self, offset: usize, start: usize, list: &[[u8; 8]]) -> Result<()> {
        let m = &mut self.material;
        let first = offset + start;
        let end = first + list.len();
        let old = &m.bound[first..end];
        let mut next = [0; CS_UAVS];
        let next = &mut next[..list.len()];
        for (dst, bytes) in next.iter_mut().zip(list) {
            *dst = u64::from_le_bytes(*bytes);
        }
        if old == next {
            return Ok(());
        }
        let mut outputs: [Option<&Kind>; CS_UAVS] = [None; CS_UAVS];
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
        for i in 0..next.len() {
            if next[i] != 0 && next[i] != old[i] {
                m.objects.get_mut(&next[i]).unwrap().retain()?;
            }
        }
        for (i, &ptr) in next.iter().enumerate() {
            let m = &mut self.material;
            let slot = first + i;
            let old = std::mem::replace(&mut m.bound[slot], ptr);
            if old == ptr {
                continue;
            }
            m.dirty |= offset == OM_OFFSET;
            if ptr != 0 {
                let obj = &m.objects[&ptr];
                m.slots[slot] = obj.id;
                let kind = obj.kind;
                // Newly bound outputs displace older aliases both in the
                // same stage and in the other one. Simultaneous writes in
                // this call were checked together before touching the table.
                for j in (UAV_OFFSET..first).chain(end..SLOT_COUNT) {
                    let m = &mut self.material;
                    let alias = m.bound[j];
                    if alias != 0 && kind.overlaps(&m.objects[&alias].kind) {
                        m.bound[j] = 0;
                        m.slots[j] = u32::MAX;
                        m.dirty |= j >= OM_OFFSET;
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

    pub(super) fn set_material11(
        &mut self,
        img: &dyn d3d12::Guest,
        method: Method,
        start: u32,
        count: u32,
        ptr: u64,
    ) -> Result<()> {
        let (stage, base, limit) = match method {
            Method::VSSetShaderResources => (0, 0, 128),
            Method::PSSetShaderResources => (1, 0, 128),
            Method::HSSetShaderResources => (3, 0, 128),
            Method::DSSetShaderResources => (4, 0, 128),
            Method::CSSetShaderResources => (COMPUTE, 0, 128),
            Method::VSSetSamplers => (0, SAMPLER_BASE, 16),
            Method::PSSetSamplers => (1, SAMPLER_BASE, 16),
            Method::HSSetSamplers => (3, SAMPLER_BASE, 16),
            Method::DSSetSamplers => (4, SAMPLER_BASE, 16),
            Method::CSSetSamplers => (COMPUTE, SAMPLER_BASE, 16),
            Method::VSSetConstantBuffers => (0, BUFFER_BASE, 14),
            Method::PSSetConstantBuffers => (1, BUFFER_BASE, 14),
            Method::HSSetConstantBuffers => (3, BUFFER_BASE, 14),
            Method::DSSetConstantBuffers => (4, BUFFER_BASE, 14),
            Method::CSSetConstantBuffers => (COMPUTE, BUFFER_BASE, 14),
            Method::CSSetUnorderedAccessViews => (COMPUTE, STAGE_SLOTS, CS_UAVS as u32),
            _ => return Err("D3D11 binding method".into()),
        };
        if start > limit || count > limit - start || (count != 0 && ptr == 0) {
            return Err(format!(
                "D3D11 binding range {method:?} start={start} count={count} null={}",
                ptr == 0
            ));
        }
        if count == 0 {
            return Ok(());
        }
        let size = count as usize * 8;
        let list = img.bytes(ptr, size)?.as_chunks::<8>().0;
        if base == STAGE_SLOTS {
            return self.set_unordered11(UAV_OFFSET, start as usize, list);
        }
        for (i, bytes) in list.iter().enumerate() {
            let mut object = u64::from_le_bytes(*bytes);
            let slot = stage * STAGE_SLOTS as usize + (base + start) as usize + i;
            let m = &mut self.material;
            let old = m.bound[slot];
            if base == 0 && object != 0 && m.conflicts_with_output(object, self.draw.render_target)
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
            // Distinct buffer views share a placeholder until prepare_buffers
            // resolves the backing range. A cached range can still change here.
            m.dirty |= slot < CS_OFFSET && (m.slots[slot] != id || id == buffer::ID);
            m.slots[slot] = id;
            if old != 0 {
                self.release_material11(old)?;
            }
        }
        Ok(())
    }

    /// Uploads the first contents of an object without a committed ID. A failure frees the ID for the next one.
    fn fill_material11(&mut self, img: &Image, object: &Object, initial: u64) -> Result<()> {
        let result = if initial != 0 {
            object.upload(
                self.raw,
                img,
                Upload::Initial(initial),
                #[cfg(feature = "lab")]
                self.draw.remote.as_deref_mut(),
            )
        } else if object.usage == 1 {
            Err("D3D11 missing immutable data".into())
        } else {
            Ok(())
        };
        #[cfg(feature = "lab")]
        let local = self.draw.remote.is_none();
        #[cfg(not(feature = "lab"))]
        let local = true;
        if result.is_err() && local {
            check(
                unsafe { black_gpu_material_release(self.raw, object.id) },
                "material release",
            )?;
        }
        result
    }

    pub(super) fn clear_material11(&mut self) -> Result<()> {
        if self.material.objects.is_empty() {
            return Ok(());
        }
        self.material.slots.fill(u32::MAX);
        self.material.sampled.fill(0);
        for i in 0..self.material.bound.len() {
            let old = std::mem::take(&mut self.material.bound[i]);
            if old != 0 {
                self.release_material11(old)?;
            }
        }
        self.material.dirty = true;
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
                    bind @ (8 | 0x80 | 0x88 | 0xa8),
                    0,
                    misc @ (0 | 1 | 4),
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
                let writable = bind & 0x80 != 0;
                let target = bind & 0x20 != 0;
                if (writable && (usage != 0 || layers != 1 || misc == 4))
                    || (misc == attachment::GENERATE_MIPS && !target)
                    || !(1..=2048).contains(&layers)
                    || (misc == 4 && (!layers.is_multiple_of(6) || w != h))
                    || !(1..=TEXTURE_SIDE).contains(&w)
                    || !(1..=TEXTURE_SIDE).contains(&h)
                    || (usage == 1 && c == 0)
                {
                    return Ok(dxgi::INVALID_ARG);
                }
                let full = w.max(h).ilog2() + 1;
                let levels = if mips == 0 { full } else { mips };
                if levels > full {
                    return Ok(dxgi::INVALID_ARG);
                }
                let image = image_format(bind, format);
                let block = unsafe { storage::black_gpu_load_layout11(raw, image) };
                if block.bytes == 0
                    || (writable && !storage::writable(raw, format))
                    || (target
                        && !storage::integer(format)
                        && unsafe { black_gpu_color_supported11(raw, format) } == 0)
                    || (misc == attachment::GENERATE_MIPS
                        && unsafe { black_gpu_mips_supported11(raw, format) } == 0)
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
                    format @ (9 | 10 | 27..=29 | 61),
                    usage @ (0 | 1),
                    bind @ (8 | 0x80 | 0x88 | 0xa8),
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
                let writable = bind & 0x80 != 0;
                if !valid_volume(width, height, depth, levels)
                    || (writable && matches!(format, 29 | 61))
                    || (!writable && matches!(format, 9 | 27))
                    || (usage == 1 && (writable || c == 0))
                {
                    return Ok(dxgi::INVALID_ARG);
                }
                let levels = if levels == 0 {
                    width.max(height).max(depth).ilog2() + 1
                } else {
                    levels
                };
                let block =
                    unsafe { storage::black_gpu_load_layout11(raw, image_format(bind, format)) };
                if block.bytes == 0 || (writable && !storage::writable(raw, format)) {
                    return Ok(0x887a0004);
                }
                if u64::from(width * height * depth) * u64::from(block.bytes) > 64 << 20 {
                    return Ok(0x8007000e);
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
                let unordered = method == "CreateUnorderedAccessView";
                if self.gpu.geometry.contains(b) {
                    return self.geometry_view11(img, b, c, d, unordered);
                }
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
                let requested = if c == 0 { 0 } else { words::<1>(img, c)?[0] };
                let view = if bind & 0x80 != 0 {
                    storage::view_format(format, requested)
                } else {
                    (requested == 0 || requested == format).then_some(format)
                };
                let Some(view) = view else {
                    return Ok(dxgi::INVALID_ARG);
                };
                // The remote volume protocol uses the format of the backing image.
                #[cfg(feature = "lab")]
                if depth != 0
                    && self.gpu.draw.remote.is_some()
                    && view != image_format(bind, format)
                {
                    return Ok(0x887a0004);
                }
                if unordered && !storage::writable(raw, view)
                    || unsafe { storage::black_gpu_load_layout11(raw, view) }.bytes == 0
                {
                    return Ok(0x887a0004);
                }
                let (dimension, base, count, first_layer, layer_count) = if unordered {
                    let (dim, mip) = if c == 0 {
                        (default_dimension, 0)
                    } else {
                        let [_, dim, mip, first, n] = words(img, c)?;
                        let single_array = dim == 5
                            && default_dimension == 4
                            && first == 0
                            && matches!(n, 1 | u32::MAX);
                        if (dim != default_dimension && !single_array)
                            || mip >= levels
                            || (depth != 0
                                && (first != 0 || (n != (depth >> mip).max(1) && n != u32::MAX)))
                        {
                            return Ok(dxgi::INVALID_ARG);
                        }
                        (dim, mip)
                    };
                    (dim, mip, 1, 0, 1)
                } else if c != 0 {
                    let [_, dim, first, n, slice, slices] = words(img, c)?;
                    if first >= levels || n == 0 || (n != u32::MAX && n > levels - first) {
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
                    format: view,
                    base,
                    count,
                    first_layer,
                    layer_count: if unordered && depth != 0 {
                        (depth >> base).max(1)
                    } else {
                        layer_count
                    },
                };
                let native = if !unordered
                    && view == image_format(bind, format)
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
                return self.add_material11(img, Object::new(kind, native, 0), d);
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
            "GenerateMips" if ctx => {
                let Some(&Object {
                    kind:
                        View {
                            texture,
                            unordered: false,
                            ..
                        },
                    id,
                    ..
                }) = m.objects.get(&b)
                else {
                    return Ok(0);
                };
                // Without the option at creation, D3D11 ignores the call.
                if !matches!(m.objects[&texture].kind, Texture { misc, .. } if misc & attachment::GENERATE_MIPS != 0)
                {
                    return Ok(0);
                }
                #[cfg(feature = "lab")]
                if self.gpu.draw.remote.is_some() {
                    return Err("D3D11 level generation on the display lab".into());
                }
                check(unsafe { black_gpu_mips11(raw, id) }, "mip generation")?;
                return Ok(0);
            }
            "UpdateSubresource" if ctx => {
                // Guest memory holds the data of a shader buffer.
                if let Some(&Object {
                    kind: ShaderBuffer([size, ..]),
                    usage: 0,
                    mapping,
                    ..
                }) = m.objects.get(&b)
                {
                    if d != 0
                        && m.structured.contains_key(&b)
                        && words::<6>(img, d)? != [0, 0, 0, size, 1, 1]
                    {
                        return Err("partial CPU update of GPU-written structured buffer".into());
                    }
                    let result =
                        buffer::update(img, mapping, size, c as u32, d, img.read64(sp + 40)?)?;
                    m.objects.get_mut(&b).unwrap().version += 1;
                    return Ok(result);
                }
                self.gpu.update_material11(cpu, img)?;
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
                self.gpu.unmap_material11(b, img)?;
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
        self.gpu.fill_material11(img, &object, initial)?;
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
        assert_eq!((m.nulls.len(), m.next), (0, 0));
        m.nulls.insert((0, 0), 7);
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
        let img = crate::tests::vm(&[0xc3]).image;
        m.compute_ids(
            std::ptr::null_mut(),
            &img,
            &[vs],
            &mut ids,
            #[cfg(feature = "lab")]
            None,
        )?;
        assert_eq!(ids[0], 7);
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
        sys.gpu
            .set_material11(&img, Method::CSSetShaderResources, 0, 2, addr)?;
        sys.gpu
            .set_material11(&img, Method::PSSetShaderResources, 127, 1, addr + 8)?;
        sys.gpu.material.dirty = false;
        img.put64(addr, 3)?;
        img.put64(addr + 8, 4)?;
        sys.gpu
            .set_material11(&img, Method::CSSetUnorderedAccessViews, 0, 2, addr)?;
        assert!(sys.gpu.material.dirty);
        assert_eq!(sys.gpu.material.objects[&2].refs, 1);
        assert_eq!(&sys.gpu.material.bound[CS_OFFSET..CS_OFFSET + 2], &[1, 0]);
        assert_eq!(sys.gpu.material.bound[STAGE_SLOTS as usize + 127], 0);
        sys.gpu.material.dirty = false;
        img.put64(addr, 2)?;
        sys.gpu
            .set_material11(&img, Method::VSSetShaderResources, 0, 1, addr)?;
        assert_eq!(sys.gpu.material.bound[0], 0);
        img.put64(addr, 5)?;
        assert!(
            sys.gpu
                .set_material11(&img, Method::CSSetUnorderedAccessViews, 0, 2, addr)
                .is_err()
        );
        img.put64(addr, 4)?;
        img.put64(addr + 8, 3)?;
        sys.gpu
            .set_material11(&img, Method::CSSetUnorderedAccessViews, 0, 2, addr)?;
        assert!(!sys.gpu.material.dirty);
        let bindings = [0, STAGE_SLOTS, STAGE_SLOTS + 1].map(|number| Binding {
            number,
            vectors: 0,
            layers: 1,
        });
        let mut ids = [0; 64];
        assert!(sys.gpu.material.compute_outputs(&bindings));
        assert!(!sys.gpu.material.compute_outputs(&bindings[..1]));
        sys.gpu.material.compute_ids(
            std::ptr::null_mut(),
            &img,
            &bindings,
            &mut ids,
            #[cfg(feature = "lab")]
            None,
        )?;
        assert_eq!(&ids[..3], &[1, 4, 3]);
        let pixel = [Binding {
            number: 2 * STAGE_SLOTS + 1,
            vectors: 0,
            layers: 1,
        }];
        assert!(sys.gpu.set_pixel_uavs11(&img, 2, 1, 1, addr).is_err());
        assert!(sys.gpu.set_pixel_uavs11(&img, 1, 7, 2, addr).is_err());
        sys.gpu.set_pixel_uavs11(&img, 1, 1, 1, addr)?;
        assert!(sys.gpu.material.dirty);
        assert_eq!(&sys.gpu.material.bound[UAV_OFFSET..UAV_OFFSET + 2], &[0, 3]);
        assert!(sys.gpu.material.compute_outputs(&bindings));
        assert!(!sys.gpu.material.compute_outputs(&bindings[..2]));
        sys.gpu.material.display_bindings(&pixel, &mut ids)?;
        assert_eq!(ids[0], 4);
        sys.gpu.set_pixel_uavs11(&img, 1, 0, u32::MAX, 0)?;
        sys.gpu.material.display_bindings(&pixel, &mut ids)?;
        sys.gpu
            .set_material11(&img, Method::CSSetUnorderedAccessViews, 0, 1, addr)?;
        assert!(sys.gpu.material.display_bindings(&pixel, &mut ids).is_err());
        sys.gpu.set_pixel_uavs11(&img, 1, 1, 1, addr)?;
        sys.gpu.set_pixel_uavs11(&img, 2, 0, u32::MAX, 0)?;
        assert!(sys.gpu.material.display_bindings(&pixel, &mut ids).is_err());
        assert!(
            sys.gpu
                .set_material11(&img, Method::CSSetShaderResources, 0, 1, addr)
                .is_err()
        );
        assert!(
            sys.gpu
                .set_material11(&img, Method::CSSetUnorderedAccessViews, 63, 2, addr)
                .is_err()
        );
        let empty = img.stack - 1024;
        let p = img.writable(empty, 64 * 8)?;
        img.mem[p..p + 64 * 8].fill(0);
        img.put64(empty + 63 * 8, 2)?; // SRV in a UAV list must leave all slots intact.
        assert!(
            sys.gpu
                .set_material11(&img, Method::CSSetUnorderedAccessViews, 0, 64, empty)
                .is_err()
        );
        assert!(sys.gpu.material.compute_outputs(&bindings));
        img.put64(empty + 63 * 8, 0)?;
        img.put64(addr, 3)?;
        sys.gpu
            .set_material11(&img, Method::CSSetUnorderedAccessViews, 8, 1, addr)?;
        assert_eq!(sys.gpu.material.bound[UAV_OFFSET + 1], 0);
        assert_eq!(sys.gpu.material.bound[UAV_OFFSET + 8], 3);
        assert_eq!(sys.gpu.material.objects[&3].refs, 2);
        sys.gpu
            .set_material11(&img, Method::CSSetUnorderedAccessViews, 63, 1, addr)?;
        assert_eq!(sys.gpu.material.bound[UAV_OFFSET + 8], 0);
        assert_eq!(sys.gpu.material.bound[UAV_OFFSET + 63], 3);
        sys.gpu
            .set_material11(&img, Method::CSSetUnorderedAccessViews, 1, 1, addr)?;
        assert_eq!(sys.gpu.material.bound[UAV_OFFSET + 63], 0);
        assert_eq!(sys.gpu.material.objects[&3].refs, 2);
        sys.gpu
            .set_material11(&img, Method::CSSetUnorderedAccessViews, 8, 56, empty)?;
        assert!(sys.gpu.material.compute_outputs(&bindings));
        sys.gpu
            .set_material11(&img, Method::CSSetUnorderedAccessViews, 0, 64, empty)?;
        assert!(!sys.gpu.material.compute_outputs(&bindings));
        sys.gpu.clear_material11()?;
        assert!(!sys.gpu.material.compute_outputs(&bindings));
        // Descriptor resolution itself must never supply a fake output.
        assert!(
            sys.gpu
                .material
                .compute_ids(
                    std::ptr::null_mut(),
                    &img,
                    &bindings[1..],
                    &mut ids,
                    #[cfg(feature = "lab")]
                    None,
                )
                .is_err()
        );
        assert!(sys.gpu.material.objects.values().all(|o| o.refs == 1));
        Ok(())
    }
}
