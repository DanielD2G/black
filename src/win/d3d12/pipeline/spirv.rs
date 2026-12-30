pub(super) mod alpha;
mod arrays;
mod barriers;
pub(super) mod bgra;
mod bounds;
mod clears;
mod delta;
mod dual;
mod helper;
pub(super) mod instance_base;
mod instructions;
mod known;
mod layers;
mod lod;
mod packing;
mod pages;
mod points;
mod push;
pub(super) mod resident;
mod runs;
#[cfg(all(test, black_mac_vulkan))]
mod sets;
mod skews;
mod uniforms;
mod volumes;
mod waves;
mod wide;
use super::*;
use crate::dxil_spirv::{Binding, Shader};
use sha2_aot::{Digest, Sha256};

#[derive(Default)]
pub(super) struct Graphics<'a> {
    pub formats: [u32; 8],
    pub count: u32,
    pub depth_format: u32,
    pub samples: u32,
    pub topology: u32,
    pub patch_points: u32,
    pub attributes: &'a [Attribute],
    pub writes: [u32; 8],
    pub depth: u32,
    pub stencil: u32,
    pub cull: u32,
    pub ccw: u32,
    pub depth_clamp: u32,
    pub bias: state::Bias,
    pub extra: state::Extra,
}

#[repr(C)]
struct Module {
    words: *const u32,
    bytes: usize,
    stage: u32,
    grid: clears::Grid,
    // The native side makes these, takes them and frees them.
    packed: *mut c_void,
    shader: u64,
}

/// What `prepare` made of the shaders of a blueprint, whose words they point to.
struct Prepared {
    raw: *mut c_void,
    gate: Arc<recorder::Gate>,
    modules: Vec<Module>,
}

// Only the thread that holds it uses it, and the gate keeps the device alive then.
unsafe impl Send for Prepared {}

impl Drop for Prepared {
    fn drop(&mut self) {
        unsafe extern "C" {
            fn black_discard_module12(raw: *mut c_void, module: *mut Module);
        }
        for module in &mut self.modules {
            (self.gate).pass(|| unsafe { black_discard_module12(self.raw, module) });
        }
    }
}

// An immutable identifier owned and destroyed by the Vulkan device. The
// recording catalog never dereferences it. Only device-lane calls pass it
// back to Vulkan while the owning device is live, and `warm`, whose callers
// hold the device's gate.
#[derive(Clone, Copy, PartialEq)]
struct PipelineId(*mut c_void);
unsafe impl Send for PipelineId {}
unsafe impl Sync for PipelineId {}

// Resolve a slot with one lookup. Buffer limits, buffer alignment and
// image window positions are known once, when the shaders are linked.
#[derive(Clone, Copy, Default, PartialEq)]
struct SlotInfo {
    // Cache key for this register once its buffer limits are final.
    class: u64,
    uniform: u32,
    skew: u8,
    window: Option<std::num::NonZeroU16>,
}

#[derive(Clone, PartialEq)]
pub(super) struct Pipeline {
    pub(super) record: Option<std::sync::Arc<str>>,
    handle: PipelineId,
    plan: roots::SamplingPlan,
    slots: Arc<[Binding]>,
    info: Arc<[SlotInfo]>,
    indirect: Arc<[u32]>,
    volume_sets: usize,
    window_words: usize,
    pub(super) retain_indexed: bool,
    pub(super) by_slice: bool,
    null_descriptors: bool,
    // Heap descriptors live in the set shared by every pipeline.
    pub(super) resident: bool,
    whole: [bool; 2],
}

impl std::fmt::Debug for Pipeline {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pipeline")
            .field("slots", &self.slots)
            .finish()
    }
}

impl Pipeline {
    pub(super) fn slots(&self) -> &[Binding] {
        &self.slots
    }

    /// Has a worker build the pipeline if only its shaders are there.
    pub(super) fn warm(&self) {
        unsafe extern "C" {
            fn black_warm_pipeline12(handle: *mut c_void);
        }
        unsafe { black_warm_pipeline12(self.handle.0) }
    }
}

// Per-execution scratch, owned by the queue that submits this list. Keep
// mapping pages stable while root bindings and buffer contents change.
#[derive(Default)]
pub(super) struct Scratch {
    writes: Vec<Write>,
    last: delta::Last,
    lod: lod::Cache,
    maps: Vec<Mapping>,
    starts: Vec<u32>,
    wants: Vec<std::ops::Range<u32>>,
    volumes: Vec<u32>,
}

impl Scratch {
    pub(super) fn item(&self, binding: u32) -> Option<&Bound12> {
        self.writes
            .iter()
            .find(|w| w.binding == binding && w.element == 0)
            .map(|w| &w.item)
    }
}

#[derive(Default)]
struct Mapping {
    indices: Vec<u32>,
    words: Vec<u32>,
}

impl Mapping {
    fn compact(&mut self, writes: &mut [Write]) -> &[u32] {
        if self.words.is_empty()
            || !self
                .indices
                .iter()
                .copied()
                .eq(writes.iter().map(|w| w.element))
        {
            self.words.clear();
            self.indices.clear();
            for (i, w) in writes.iter().enumerate() {
                self.indices.push(w.element);
                if w.element != u32::MAX {
                    pages::insert(&mut self.words, w.element, i as u32);
                }
            }
            if self.indices.first() == Some(&u32::MAX) {
                pages::empty_page(&mut self.words);
            } else if writes.is_empty() {
                self.words.push(0);
            }
        }
        for (i, w) in writes.iter_mut().enumerate() {
            w.element = i as u32;
        }
        &self.words
    }
}

#[test]
fn null_entries_share_slot_zero_even_on_absent_pages() {
    let mut mapping = Mapping::default();
    let mut writes = [u32::MAX, 0, 257].map(|element| Write {
        binding: 0,
        element,
        item: Bound12 {
            resource: std::ptr::null(),
            format: 0,
            sampler: [0; 13],
        },
    });
    let map = mapping.compact(&mut writes);
    let lookup = |index: usize| map[map[index / 256] as usize + index % 256];
    assert_eq!([lookup(0), lookup(257)], [1, 2]);
    assert_eq!([lookup(1), lookup(512), lookup(513)], [0; 3]);
    assert_eq!(writes.map(|w| w.element), [0, 1, 2]);
}

#[repr(C)]
struct Write {
    binding: u32,
    element: u32,
    item: Bound12,
}

unsafe extern "C" {
    fn black_gpu_int6412(gpu: *mut c_void) -> i32;
    fn black_gpu_instance_base12(gpu: *mut c_void, attributes: *const Attribute, count: u32)
    -> i32;
    fn black_gpu_layer_output(gpu: *mut c_void) -> i32;
    fn black_gpu_constant_wave12(gpu: *mut c_void) -> u32;
    fn black_pair_samples12(gpu: *mut c_void) -> i32;
    fn black_gpu_group_wave12(gpu: *mut c_void) -> u32;
    fn black_gpu_word_runs12(gpu: *mut c_void) -> i32;
    fn black_gpu_typed_load12(gpu: *mut c_void) -> i32;
    fn black_null_descriptors12(gpu: *mut c_void) -> i32;
    fn black_push_bytes12(gpu: *mut c_void) -> u32;
    fn black_skew_bytes12(gpu: *mut c_void) -> u32;
    fn black_pipeline12(
        raw: *mut c_void,
        modules: *mut Module,
        count: u32,
        slots: *const Binding,
        n: u32,
        graphics: *const u32,
        attributes: *const Attribute,
        num_attributes: u32,
        digest: *const u8,
        out: *mut *mut c_void,
    ) -> i32;
    fn black_dispatch_spirv12(
        raw: *mut c_void,
        handle: *mut c_void,
        heaps: *const resident::Sets,
        starts: *const u32,
        writes: *mut Write,
        count: u32,
        groups: *const u32,
    ) -> i32;
    fn black_bind_spirv12(
        raw: *mut c_void,
        handle: *mut c_void,
        heaps: *const resident::Sets,
        starts: *const u32,
        writes: *mut Write,
        count: u32,
        streams: *const Stream,
        target: *mut c_void,
        depth: *mut c_void,
        extra: *const *mut c_void,
        program: u32,
        keep_indexed: u32,
        slice: u32,
        missing: u32,
    ) -> i32;
}

// Identical D3D registers can refer to unrelated views in different stages.
// Give every stage its own dense interval in set zero without modifying cached modules.
fn link(
    stage: u32,
    shader: &Shader,
    slots: &mut Vec<Binding>,
    points: &mut u32,
    layer_output: bool,
    samples: u32,
) -> Result<(Vec<u32>, bool)> {
    let mut words = shader.words.clone();
    if words.len() < 5 || words[0] != 0x07230203 {
        return Err("invalid D3D12 SPIR-V module".into());
    }
    let mut map = crate::hash::Numbers::default();
    for mut slot in shader.bindings.iter().copied() {
        let index = slots.len() as u32;
        if slot.stage != stage
            || index >= 256
            || slot.count == 0
            || !matches!(
                (slot.kind, slot.descriptor),
                (0, 2 | 4 | 7) | (1, 3 | 5 | 7) | (2, 6) | (3, 0) | (4, 7)
            )
            || map.insert(slot.binding, index).is_some()
        {
            return Err("invalid or duplicate D3D12 SPIR-V binding".into());
        }
        slot.binding = index;
        slots.push(slot);
    }
    let mut multisampled = false;
    let mut raster_samples = 0;
    let mut geometry = None;
    let mut layer = false;
    let mut needs_geometry = false;
    let mut layer_capability = false;
    let total = words.len();
    let mut code = &mut words[5..];
    while let Some(&op) = code.first() {
        let len = (op >> 16) as usize;
        if len == 0 || len > code.len() {
            return Err("truncated D3D12 SPIR-V instruction".into());
        }
        let at = total - code.len();
        let (inst, rest) = code.split_at_mut(len);
        match (op & 65535, inst) {
            // The converter reserves specialization constant zero for rasterizer queries.
            (71, [_, id, 1, 0]) if stage == 0 => raster_samples = *id,
            (50, [_, _, id, value]) if *id == raster_samples => *value = samples,
            (25, [_, _, _, 1, _, _, 1, 1, ..]) => multisampled = true,
            (17, [_, 2]) => geometry = Some(at),
            (17, [_, 5254]) => layer_capability = true,
            (71, [_, _, 11, 9]) => layer = true,
            (71, [_, _, 11, 7 | 8]) => needs_geometry = true,
            (71, [_, _, 33, binding]) => {
                *binding = *map.get(binding).ok_or("missing DXIL descriptor metadata")?;
            }
            (71, [_, _, 34, set]) if *set != 0 => {
                return Err("unexpected DXIL descriptor set".into());
            }
            (16, [_, _, 26, count]) if stage == 3 && *points == 0 => *points = *count,
            (54, _) => break,
            _ => {}
        }
        code = rest;
    }
    // DXIL declares Geometry even for Layer between VS/TES and PS. The
    // viewport-index/layer extension permits this interface without a GS.
    // PrimitiveId and InvocationId can still require Geometry independently.
    if let Some(at) = geometry
        && matches!(stage, 0 | 1 | 4)
        && layer_output
        && layer
        && !needs_geometry
    {
        if layer_capability {
            words.drain(at..at + 2);
        } else {
            words[at + 1] = 5254;
            let mut end = at + 2;
            while words.get(end) == Some(&(2 << 16 | 17)) {
                end += 2;
            }
            let name = b"SPV_EXT_shader_viewport_index_layer\0";
            let extension = name
                .as_chunks::<4>()
                .0
                .iter()
                .copied()
                .map(u32::from_le_bytes);
            words.splice(end..end, std::iter::once(10 << 16 | 10).chain(extension));
        }
    }
    Ok((words, multisampled))
}

pub(super) fn instance_base(raw: *mut c_void, attributes: &[Attribute]) -> bool {
    !raw.is_null()
        && unsafe {
            black_gpu_instance_base12(raw, attributes.as_ptr(), attributes.len() as u32) != 0
        }
}

pub(super) fn typed_loads(raw: *mut c_void) -> bool {
    !raw.is_null() && unsafe { black_gpu_typed_load12(raw) } != 0
}

/// What the device needs to make a pipeline out of its shaders.
pub(super) struct Blueprint {
    grid: clears::Grid,
    code: Vec<(u32, Vec<u32>)>,
    slots: Vec<Binding>,
    fixed: [u32; 34],
    attributes: Vec<Attribute>,
    digest: sha2_aot::digest::Output<Sha256>,
    prepared: Option<Prepared>,
}

impl Blueprint {
    /// Stands for the modules, which only the native side runs from here on. A
    /// game can create ten thousand pipelines, and theirs take hundreds of
    /// megabytes.
    pub(super) fn identity(&self) -> Vec<u32> {
        let (chunks, _) = self.digest.as_chunks::<4>();
        chunks.iter().map(|&b| u32::from_le_bytes(b)).collect()
    }

    fn modules(&self) -> Vec<Module> {
        (self.code.iter())
            .map(|(stage, words)| Module {
                words: words.as_ptr(),
                bytes: words.len() * 4,
                stage: *stage,
                grid: if *stage == 5 {
                    self.grid
                } else {
                    Default::default()
                },
                packed: std::ptr::null_mut(),
                shader: 0,
            })
            .collect()
    }

    /// Does what takes `build` longer the larger the shaders are. As before, any
    /// thread may do it while others use the device.
    pub(super) fn prepare(&mut self, raw: *mut c_void, gate: &Arc<recorder::Gate>) {
        unsafe extern "C" {
            fn black_prepare_module12(raw: *mut c_void, module: *mut Module);
        }
        let mut modules = self.modules();
        for module in &mut modules {
            gate.pass(|| unsafe { black_prepare_module12(raw, module) });
        }
        self.prepared = Some(Prepared {
            raw,
            gate: Arc::clone(gate),
            modules,
        });
    }
}

pub(super) fn create(
    raw: *mut c_void,
    signature: Option<&roots::InputSignature>,
    stages: &[(u32, &Shader)],
    graphics: Option<&Graphics<'_>>,
) -> Result<Pipeline> {
    let (mut pipeline, mut blueprint) = draft(raw, signature, stages, graphics)?;
    pipeline.build(raw, &mut blueprint)?;
    Ok(pipeline)
}

/// Lowers the shaders of a pipeline for the device. It only asks the device for
/// what never changes, so any thread may do it while others use the device.
pub(super) fn draft(
    raw: *mut c_void,
    signature: Option<&roots::InputSignature>,
    stages: &[(u32, &Shader)],
    graphics: Option<&Graphics<'_>>,
) -> Result<(Pipeline, Blueprint)> {
    let mut mask = 0;
    let mut multisampled = 0;
    let mut slots = Vec::new();
    let mut code = Vec::with_capacity(stages.len());
    let mut digest = Sha256::new();
    let mut points = graphics.map_or(0, |g| g.patch_points);
    let original = stages
        .iter()
        .map(|(_, shader)| shader.bindings.len())
        .sum::<usize>();
    let mut indirect = Vec::new();
    let mut layouts = Vec::new();
    let mut volume_layouts = Vec::new();
    let layer_output = graphics.is_some() && unsafe { black_gpu_layer_output(raw) } != 0;
    let location = if graphics.is_some() && !layer_output {
        layers::location(stages)?
    } else {
        None
    };
    let wave = unsafe { black_gpu_constant_wave12(raw) };
    let group = unsafe { black_gpu_group_wave12(raw) };
    let mut pushes = Vec::new();
    let mut push_offset = 0;
    let mut ranges = [const { 0..0 }; 6];
    let depth =
        (location.is_some() && !stages.iter().any(|&(stage, _)| stage == 0)).then(layers::depth);
    for (stage, shader) in stages
        .iter()
        .copied()
        .chain(depth.as_ref().map(|shader| (0, shader)))
    {
        if stage > 5 || mask & (1 << stage) != 0 {
            return Err("invalid D3D12 shader stages".into());
        }
        mask |= 1 << stage;
        let start = slots.len();
        let samples = graphics.map_or(1, |g| g.samples.max(1));
        let (mut words, ms) = link(
            stage,
            shader,
            &mut slots,
            &mut points,
            layer_output,
            samples,
        )?;
        if ms {
            multisampled |= 1 << stage;
        }
        if stage == 0 {
            helper::lower(&mut words);
            if graphics.is_some_and(|g| state::dual_source(g.writes[0])) {
                dual::lower(&mut words)?;
            }
            if let Some(g) = graphics
                && g.formats.contains(&65)
            {
                alpha::outputs(&mut words, &g.formats)?;
            }
        }
        waves::lower(&mut words, wave);
        if stage == 5 {
            barriers::lower(&mut words, group);
        }
        if let Some(location) = location {
            layers::lower(&mut words, stage, location)?;
        } else if let Some(signature) = signature {
            // Vulkan allows a single push block per shader. Every stage
            // gets a disjoint byte interval inside the portable 128 bytes.
            for slot in &slots[start..] {
                if let Some(bytes) = signature.root_bytes(slot)
                    && push::lower(&mut words, slot.binding, push_offset, bytes).is_some()
                {
                    pushes.push((slot.binding as usize, push_offset, bytes));
                    push_offset += bytes;
                    break;
                }
            }
        }
        ranges[stage as usize] = start..slots.len();
        code.push((stage, words));
    }
    // They only end the descriptors, so the digest leaves them out.
    let declared: Vec<_> = slots
        .iter_mut()
        .map(|s| match s.kind {
            2 => std::mem::take(&mut s.stride),
            _ => 0,
        })
        .collect();
    let plan = signature
        .map(|s| s.spirv_plan(&slots, graphics.is_none()))
        .transpose()?
        .unwrap_or_default();
    for (stage, words) in &mut code {
        arrays::lower(words, &mut slots[ranges[*stage as usize].clone()]);
    }
    let indexed = slots.iter().filter(|s| s.count == u32::MAX).count();
    let first_volume = original + indexed;
    let mut info = vec![
        SlotInfo {
            uniform: 65536,
            ..Default::default()
        };
        original
    ];
    let window_words = volumes::plan(&slots, &mut info, multisampled);
    let start_base = push_offset.max(skews::FIRST);
    let mut starts = Vec::new();
    let mut whole = [false; 2];
    let mut resident = indexed != 0 && resident::supported(raw);
    if resident {
        for b in slots.iter().filter(|b| b.count == u32::MAX) {
            if b.heap == 1 && resident::class(b.kind, b.descriptor).is_some() {
                whole[usize::from(b.kind == 3)] = true;
            } else if matches!(b.descriptor, 2 | 3) {
                starts.push(skews::Slot {
                    binding: b.binding,
                    count: 1,
                    at: starts.len() as u32 * 4,
                });
            } else {
                // Keep the per-table stride checks and sampler errors.
                resident = false;
                break;
            }
        }
        if !resident || start_base + starts.len() as u32 * 4 > unsafe { black_push_bytes12(raw) } {
            resident = false;
            starts.clear();
        }
    }
    let skew = resident && resident::skewed(raw);
    let lookup = if resident {
        resident::lookup(raw)
    } else {
        pages::Lookup::Paged
    };
    let mut grid = clears::Grid::default();
    let samplers = resident && resident::direct_samplers(raw);
    let heap_image = |b: &Binding| b.count == u32::MAX && b.kind == 0 && b.descriptor == 2;
    let images = resident && slots.iter().any(heap_image);
    let images = if images {
        resident::direct_images(raw)
    } else {
        0
    };
    for (stage, words) in &mut code {
        let stage = *stage;
        let stage_slots = &slots[ranges[stage as usize].clone()];
        let mut tables = Vec::new();
        for slot in stage_slots {
            if slot.count == u32::MAX {
                let binding = (original + layouts.len()) as u32;
                tables.push((slot.binding, binding));
                indirect.push(slot.binding);
                layouts.push(Binding {
                    stage,
                    binding,
                    descriptor: 7,
                    heap: 2, // page map lives beside its array in set one
                    count: 1,
                    ..Default::default()
                });
            }
        }
        let skewed: Vec<_> = stage_slots
            .iter()
            .filter(|s| {
                skew && s.count == u32::MAX && s.kind != 4 && matches!(s.descriptor, 4 | 5 | 7)
            })
            .map(|s| s.binding)
            .collect();
        let direct: Vec<_> = stage_slots
            .iter()
            .filter_map(|s| match s.kind {
                3 if samplers && s.count == u32::MAX => Some((s.binding, pages::SAMPLERS)),
                0 if images != 0 && heap_image(s) => Some((s.binding, images)),
                _ => None,
            })
            .collect();
        if !starts.is_empty() {
            skews::tables(words, &starts, start_base);
        }
        pages::lower(words, &tables, &skewed, &direct, lookup)?;
        // Look before storage views add the A8 format test. The recorder
        // checks the actual view and falls back for a channel remapping.
        if stage == 5 && !resident {
            grid = clears::grid(words).unwrap_or_default();
        }
        let binding = (first_volume + volume_layouts.len()) as u32;
        let paired = multisampled & (1 << stage) != 0 && unsafe { black_pair_samples12(raw) } != 0;
        if (paired || stage_slots.iter().any(|b| b.descriptor == 3))
            && volumes::lower(words, binding, paired, &slots, &info)?
        {
            volume_layouts.push(Binding {
                stage,
                binding,
                descriptor: 7,
                count: 1,
                ..Default::default()
            });
        }
        if resident {
            resident::relocate(words, &slots, &tables, resident::image_binding(raw))?;
        }
        if words[5..]
            .as_chunks::<2>()
            .0
            .iter()
            .take_while(|pair| pair[0] == (2 << 16 | 17))
            .any(|pair| pair[1] == 11)
            && unsafe { black_gpu_int6412(raw) } == 0
        {
            wide::lower(words)?;
        }
    }
    // Bindless arrays carry their starts in the page map instead.
    let mut skews: Vec<skews::Slot> = Vec::new();
    let mut skew_bytes = 0;
    let skew_base = start_base + starts.len() as u32 * 4;
    let room = unsafe { black_skew_bytes12(raw) }.saturating_sub(skew_base);
    if room != 0 {
        let buffers = slots
            .iter()
            .filter(|b| b.kind < 2 && matches!(b.descriptor, 4 | 5 | 7));
        let mut all: Vec<_> = buffers
            .map(|b| skews::Slot {
                binding: b.binding,
                count: b.count,
                at: 0,
            })
            .collect();
        let mut found = vec![0; all.len()];
        for (_, words) in &code {
            skews::survey(words, &all, &mut found);
        }
        for (slot, unit) in all.iter_mut().zip(found) {
            if !matches!(unit, 0 | skews::FIXED) && slot.count <= room - skew_bytes {
                info[slot.binding as usize].skew = unit;
                slot.at = skew_bytes;
                skew_bytes += slot.count;
                skews.push(*slot);
            }
        }
    }
    if !skews.is_empty() {
        for (_, words) in &mut code {
            skews::lower(words, &skews, skew_base, skew_bytes);
        }
    }
    if unsafe { black_gpu_word_runs12(raw) } != 0 {
        for (_, words) in &mut code {
            runs::lower(words);
        }
    }
    if graphics.is_some_and(|g| g.topology == 1)
        && let Some((_, words)) = code.iter_mut().find(|(stage, _)| *stage == 1)
        && mask & 4 == 0
    {
        points::lower(words)?;
    }
    packing::lower(&mut code);
    for (stage, words) in &code {
        let bytes = words.len() * 4;
        digest.update(stage.to_le_bytes());
        digest.update(bytes.to_le_bytes());
        // The u32 words contain no padding.
        digest.update(unsafe { std::slice::from_raw_parts(words.as_ptr().cast::<u8>(), bytes) });
    }
    if graphics.is_some() {
        if mask & 34 != 2
            || !matches!(mask & 24, 0 | 24)
            || points > 32
            || (mask & 24 != 0) != (points != 0)
        {
            return Err("incompatible D3D12 graphics stages or patch size".into());
        }
    } else if mask != 32 {
        return Err("expected one D3D12 compute stage".into());
    }
    let default = Graphics::default();
    let g = graphics.unwrap_or(&default);
    let mut fixed = [0u32; 34];
    fixed[..8].copy_from_slice(&g.formats);
    fixed[8..13].copy_from_slice(&[
        g.count,
        g.depth_format,
        g.samples.max(1),
        g.topology,
        points,
    ]);
    fixed[13..21].copy_from_slice(&g.writes);
    fixed[21..].copy_from_slice(&[
        g.depth,
        g.stencil,
        g.cull,
        g.ccw,
        g.depth_clamp,
        g.bias.constant as u32,
        g.bias.slope,
        u32::from(g.extra.wire),
        g.extra.bias_clamp.to_bits(),
        g.extra.hidden,
        u32::from(g.extra.coverage),
        u32::from(g.extra.restart),
        g.extra.logic,
    ]);
    // Keep the D3D bindings intact. Only the device layout uses internal
    // heap numbers and encodes push offsets in the stride.
    let mut device_slots = slots.clone();
    for &(i, offset, bytes) in &pushes {
        device_slots[i].heap = 3;
        device_slots[i].stride = offset | (bytes << 8);
    }
    for skew in &skews {
        let i = skew.binding as usize;
        device_slots[i].heap = skews::HEAP;
        device_slots[i].stride = skew.at | u32::from(info[i].skew) << 16;
    }
    device_slots.extend(layouts);
    let volume_sets = volume_layouts.len();
    device_slots.extend(volume_layouts);
    if resident {
        // Heap 4 leaves the array or map to the shared layout.
        for slot in &mut device_slots {
            if slot.count == u32::MAX || slot.heap == 2 {
                slot.heap = 4;
            }
        }
    }
    // Heap 6 also tells the layout where to push the first heap index.
    for start in &starts {
        let slot = &mut device_slots[start.binding as usize];
        slot.heap = 6;
        slot.stride = start.at / 4;
    }
    for slot in &device_slots {
        for word in [
            slot.stage,
            slot.kind,
            slot.space,
            slot.reg,
            slot.binding,
            slot.count,
            slot.heap,
            slot.descriptor,
            slot.stride,
        ] {
            digest.update(word.to_le_bytes());
        }
    }
    for (_, words) in &code {
        for (binding, bytes) in uniforms::sizes(words) {
            if let Some(slot) = info.get_mut(binding as usize) {
                slot.uniform = bytes.min(65536);
            }
        }
    }
    for (slot, declared) in info.iter_mut().zip(declared) {
        if declared != 0 {
            slot.uniform = declared.next_multiple_of(16).min(slot.uniform);
        }
    }
    for (slot, b) in info.iter_mut().zip(&slots) {
        slot.class = known::class(b, slot.uniform, slot.skew, volume_sets != 0);
    }
    let pipeline = Pipeline {
        by_slice: location.is_some(),
        resident,
        whole,
        null_descriptors: unsafe { black_null_descriptors12(raw) } != 0,
        record: None,
        retain_indexed: !resident
            && volume_sets == 0
            && !indirect.is_empty()
            && slots
                .iter()
                .all(|s| !matches!(s.kind, 1 | 4) && (s.count != u32::MAX || s.heap == 1)),
        indirect: indirect.into(),
        handle: PipelineId(std::ptr::null_mut()),
        volume_sets,
        plan,
        slots: slots.into(),
        info: info.into(),
        window_words,
    };
    let blueprint = Blueprint {
        grid,
        code,
        slots: device_slots,
        fixed,
        attributes: g.attributes.to_vec(),
        digest: digest.finalize(),
        prepared: None,
    };
    Ok((pipeline, blueprint))
}

impl Pipeline {
    /// Has the device make the pipeline, or find an equal one.
    pub(super) fn build(&mut self, raw: *mut c_void, blueprint: &mut Blueprint) -> Result<()> {
        roots::stats::pipeline(&self.slots);
        let mut plain = blueprint.modules();
        let modules = match &mut blueprint.prepared {
            Some(prepared) => &mut prepared.modules,
            None => &mut plain,
        };
        vk(
            unsafe {
                black_pipeline12(
                    raw,
                    modules.as_mut_ptr(),
                    modules.len() as u32,
                    blueprint.slots.as_ptr(),
                    blueprint.slots.len() as u32,
                    blueprint.fixed.as_ptr(),
                    blueprint.attributes.as_ptr(),
                    blueprint.attributes.len() as u32,
                    blueprint.digest.as_ptr(),
                    &mut self.handle.0,
                )
            },
            "create DXIL pipeline",
        )
    }

    #[cfg(all(test, black_mac_vulkan))]
    pub(super) fn wait(&self) -> Result<()> {
        unsafe extern "C" {
            fn black_wait_pipeline12(handle: *mut c_void) -> i32;
        }
        vk(
            unsafe { black_wait_pipeline12(self.handle.0) },
            "compile DXIL pipeline",
        )
    }

    pub(super) fn plan(&self) -> roots::SamplingPlan {
        self.plan.clone()
    }

    pub(super) fn dispatch(
        &self,
        raw: *mut c_void,
        tables: Option<&roots::Tables>,
        samples: &mut Execution<'_>,
        surfaces: &surfaces::Surfaces,
        memory: &mut memory::Memory,
        groups: [u32; 3],
    ) -> Result<()> {
        let heaps = self.resolve(raw, tables, samples, surfaces, memory, false)?;
        let writes = &mut samples.scratch.writes;
        let handle = if samples.scratch.lod.active {
            samples.scratch.lod.select(self, writes)?
        } else {
            self.handle.0
        };
        vk(
            unsafe {
                black_dispatch_spirv12(
                    raw,
                    handle,
                    heaps.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
                    samples.scratch.starts.as_ptr(),
                    writes.as_mut_ptr(),
                    writes.len() as u32,
                    groups.as_ptr(),
                )
            },
            "dispatch DXIL pipeline",
        )
    }

    pub(super) fn resolve_copy(
        &self,
        tables: Option<&roots::Tables>,
        samples: &mut Execution<'_>,
        surfaces: &surfaces::Surfaces,
        memory: &mut memory::Memory,
    ) -> Result<()> {
        // Only a bound heap needs the device.
        debug_assert!(!self.resident);
        self.resolve(
            std::ptr::null_mut(),
            tables,
            samples,
            surfaces,
            memory,
            false,
        )?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn bind_graphics(
        &self,
        raw: *mut c_void,
        tables: Option<&roots::Tables>,
        samples: &mut Execution<'_>,
        surfaces: &surfaces::Surfaces,
        memory: &mut memory::Memory,
        streams: &[Stream; STREAMS],
        (target, depth, extra, missing): (*mut c_void, *mut c_void, [*mut c_void; 7], u32),
        raster: Raster,
        keep_indexed: bool,
        slice: u32,
    ) -> Result<()> {
        // A retained array would omit its clamps from the variant key.
        let keep_indexed = keep_indexed && !samples.scratch.lod.active;
        let heaps = self.resolve(raw, tables, samples, surfaces, memory, keep_indexed)?;
        let writes = &mut samples.scratch.writes;
        let handle = if samples.scratch.lod.active {
            samples.scratch.lod.select(self, writes)?
        } else {
            self.handle.0
        };
        vk(
            unsafe {
                black_bind_spirv12(
                    raw,
                    handle,
                    heaps.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
                    samples.scratch.starts.as_ptr(),
                    writes.as_mut_ptr(),
                    writes.len() as u32,
                    streams.as_ptr(),
                    target,
                    depth,
                    extra.as_ptr(),
                    raster.program,
                    u32::from(keep_indexed),
                    if self.by_slice { slice } else { u32::MAX },
                    missing,
                )
            },
            "bind DXIL pipeline",
        )
        .inspect_err(|_| {
            if let Some(record) = &self.record {
                eprintln!("compat {record}");
            }
        })
    }
}

#[cfg(all(test, black_mac_vulkan))]
#[test]
fn compact_modules_unpack_to_the_same_words() {
    unsafe extern "C" {
        fn black_test_store12(words: *const u32, count: usize, packed: *mut usize) -> i32;
    }
    let mut words = vec![0x07230203, 0x10300, 0, 40, 0, 2 << 16 | 17, 1];
    words.push(34 << 16 | 5); // longer than the short form holds
    words.extend((0..33).map(|i| 0x2020_2020 << (i % 5)));
    words.extend([4 << 16 | 43, 6, 7, u32::MAX, 1 << 16 | 253, 1 << 16 | 56]);
    let mut packed = 0;
    for count in 0..=words.len() {
        assert_ne!(
            unsafe { black_test_store12(words.as_ptr(), count, &mut packed) },
            0
        );
    }
    assert!(packed < words.len() * 4);
}

#[cfg(all(test, black_mac_vulkan))]
pub(super) fn with_gpu(f: impl FnOnce(*mut c_void)) {
    let mut catalog = dxgi::Catalog::default();
    let mut gpu = super::super::Graphics::default();
    assert!(catalog.device(0, &mut gpu.raw).unwrap());
    f(gpu.raw)
}

// Buffers carry the available byte range, heap offset and optional typed view.
// Host data is copied to a batch-owned buffer before returning across the FFI.
struct BufferView {
    handle: u64,
    serial: u64,
    offset: u64,
    bytes: u64,
    format: u32,
}

impl BufferView {
    fn root(address: u64, size: u32) -> Self {
        Self {
            handle: 0,
            serial: 0,
            offset: address,
            bytes: u64::from(size),
            format: 0,
        }
    }

    fn resolve(
        self,
        b: &Binding,
        limit: u32,
        (resident, unit): (bool, u8),
        cx: &mut resident::Context<'_, '_>,
    ) -> Result<Bound12> {
        let resident::Context {
            image,
            uploads,
            memory,
            stamp,
            ..
        } = cx;
        let Self {
            handle,
            serial,
            offset,
            bytes,
            format,
        } = self;
        let writable = matches!(b.kind, 1 | 4);
        let mut sampler = [0; 13];
        sampler[2] = format;
        if !writable {
            let upload = if handle == 0 {
                let align = if b.kind == 2 { 256 } else { 4 };
                uploads
                    .locate(offset, bytes.max(1), align)
                    .map(|(id, o)| (id, u64::from(o)))
            } else {
                uploads.handles.get(&handle).map(|&id| (id, offset))
            };
            if let Some((id, start)) = upload {
                let buf = uploads.get(id)?;
                let available = (buf.size as u64)
                    .checked_sub(start)
                    .ok_or("invalid D3D12 upload offset")?;
                let size = if bytes == 0 { available } else { bytes };
                let size = if b.kind == 2 {
                    size.min(u64::from(limit)).min(available)
                } else {
                    size
                };
                if size == 0
                    || size > available
                    || size > u32::MAX as u64
                    || handle != 0 && buf.srv_serial != Some(serial)
                {
                    return Err("invalid DXIL upload range or generation".into());
                }
                let skew = b.kind != 2
                    && (resident || unit != 0 && start.is_multiple_of(4 * u64::from(unit)));
                // Constants of a draw change often. Their set keeps dynamic offsets.
                if (resident || b.kind != 2)
                    && let Some((heap, at)) = memory.direct_upload(buf.handle, start, skew)
                {
                    sampler[0] = at as u32;
                    sampler[1] = (at >> 32) as u32;
                    sampler[3] = 1;
                    return Ok(Bound12 {
                        resource: heap,
                        format: size as u32,
                        sampler,
                    });
                }
                let data = image.bytes(buf.address + start, size as usize)?;
                sampler[4] = *stamp as u32;
                sampler[5] = (*stamp >> 32) as u32;
                return Ok(Bound12 {
                    resource: data.as_ptr().cast(),
                    format: size as u32,
                    sampler,
                });
            }
        }
        let found = if resident {
            memory.resident_buffer(handle, serial, offset, bytes)
        } else {
            memory.dxil_buffer(handle, serial, offset, bytes, writable)
        };
        // Constants read zeros past the end of the buffer. Few views do, so only
        // one that no buffer holds whole looks for how much of it there is.
        if found.is_err() && b.kind == 2 && handle == 0 {
            let held = match uploads.locate(offset, 1, 256) {
                Some((id, at)) => Some(uploads.get(id)?.size as u64 - u64::from(at)),
                None => memory.held(offset),
            };
            if let Some(held) = held.filter(|&held| held < bytes) {
                return Self {
                    bytes: held,
                    ..self
                }
                .resolve(b, limit, (resident, unit), cx);
            }
        }
        let (resource, start, size) = found?;
        sampler[0] = start as u32;
        sampler[1] = (start >> 32) as u32;
        sampler[3] = 1;
        Ok(Bound12 {
            resource,
            format: if b.kind == 2 { size.min(limit) } else { size },
            sampler,
        })
    }
}

// A one-channel zero image normally reads (0, 0, 0, 1). Give sampled
// views four real zero components of the shader's numeric type instead.
fn zero_view(raw: *mut c_void, b: &Binding, d: &[u32; 16]) -> Result<Bound12> {
    unsafe extern "C" {
        fn black_zero_view12(
            gpu: *mut c_void,
            dim: u32,
            format: u32,
            storage: u32,
            out: *mut Bound12,
        ) -> i32;
    }
    let format = match (b.kind, b.descriptor, d[4]) {
        (_, 7, _) => 0,
        (0, _, 4 | 14 | 18 | 32 | 38 | 43 | 52 | 59 | 64) => 4,
        (0, _, 22 | 47) => 3,
        (0, _, f) if state::integer_color(f) => 3,
        (0, _, _) => 2,
        (_, _, f) => f,
    };
    let mut item = Bound12 {
        resource: std::ptr::null(),
        format: 0,
        sampler: [0; 13],
    };
    vk(
        unsafe { black_zero_view12(raw, d[5], format, u32::from(b.kind != 0), &mut item) },
        "create D3D12 null view",
    )?;
    Ok(item)
}

fn descriptor_item(
    b: &Binding,
    d: &[u32; 16],
    volumes: bool,
    resident: bool,
    (limit, unit): (u32, u8),
    cx: &mut resident::Context<'_, '_>,
) -> Result<Bound12> {
    let mut item = Bound12 {
        resource: std::ptr::null(),
        format: 0,
        sampler: [0; 13],
    };
    let wide = |i: usize| u64::from(d[i]) | u64::from(d[i + 1]) << 32;
    let view = match d[0] {
        1 | 2 if d[5] != 1 => {
            let surface = cx.surfaces.get(&wide(2)).ok_or("expired DXIL image")?;
            item.resource = surface.dxil_view(wide(14), d[4], d[0] == 2, b.stage == 0, resident)?;
            item.format = d[4];
            let view = d[4..14].try_into().unwrap();
            let desc = surface
                .shader_range(view, d[0] == 2)
                .ok_or("invalid DXIL image subresource range")?;
            item.sampler[..7].copy_from_slice(&desc);
            if d[0] == 1 {
                if d[6] != roots::IDENTITY {
                    item.sampler[8] = d[6];
                }
                item.sampler[9] = surfaces::Surface::min_lod(view);
            }
            if volumes && matches!(desc[1], 6 | 7) {
                item.sampler[7] = surface.desc[9];
            }
            if d[0] == 2 && d[5] == 8 && volumes {
                item.sampler[7] = ((surface.desc[7] & 65535) >> desc[2]).max(1);
            }
            None
        }
        1 => {
            let stride = match d[4] {
                0 => d[11],
                39 => 4,
                f => {
                    layout::buffer_element_size(f).ok_or("unsupported typed DXIL buffer format")?
                }
            };
            let bytes = u64::from(d[10]) * u64::from(stride);
            if bytes == 0 {
                return Err("empty DXIL buffer SRV".into());
            }
            Some(BufferView {
                handle: wide(2),
                serial: wide(14),
                format: d[4],
                bytes,
                offset: wide(8)
                    .checked_mul(u64::from(stride))
                    .ok_or("invalid DXIL buffer SRV offset")?,
            })
        }
        3 => Some(BufferView::root(wide(2), d[4])),
        4 => {
            item.sampler.copy_from_slice(&d[1..14]);
            None
        }
        5 if b.kind == 4 => Some(BufferView {
            handle: wide(10),
            serial: wide(12),
            offset: wide(14),
            bytes: 4,
            format: 0,
        }),
        5..=8 => Some(BufferView {
            handle: wide(2),
            serial: wide(4),
            offset: wide(6),
            bytes: wide(8),
            format: match d[0] {
                6 => 41,
                7 => 16,
                8 => d[1],
                _ => 0,
            },
        }),
        _ => return Err("unknown DXIL descriptor tag".into()),
    };
    view.map_or(Ok(item), |v| v.resolve(b, limit, (resident, unit), cx))
}

impl Pipeline {
    // Direct3D 12 only reads the descriptors that a shader selects. A table can
    // hold others that are stale, or whose kind does not match the register.
    fn unusable(&self, b: &Binding, cause: String) -> Result<Bound12> {
        roots::stats::null();
        if !self.null_descriptors {
            // Constants always have an exact replacement.
            if b.kind != 2 {
                return Err(cause);
            }
            static ZEROS: [u32; 16384] = [0; 16384];
            return Ok(Bound12 {
                resource: ZEROS.as_ptr().cast(),
                format: self.info[b.binding as usize].uniform,
                sampler: [0; 13],
            });
        }
        imports::note(&format!("null descriptor kind={}: {cause}", b.kind));
        let mut sampler = [0; 13];
        if b.kind == 3 {
            // Point filtering with clamped coordinates and every mip available.
            sampler[1..4].fill(3);
            sampler[5] = 1;
            sampler[6] = 1;
            sampler[12] = f32::MAX.to_bits();
        }
        Ok(Bound12 {
            resource: std::ptr::null(),
            format: 0,
            sampler,
        })
    }

    fn resolve(
        &self,
        raw: *mut c_void,
        tables: Option<&roots::Tables>,
        samples: &mut Execution<'_>,
        surfaces: &surfaces::Surfaces,
        memory: &mut memory::Memory,
        keep_indexed: bool,
    ) -> Result<Option<resident::Sets>> {
        use roots::{RawView, Sample, SpirvResource::*};
        samples.scratch.lod.active = false;
        samples.scratch.lod.heap.clear();
        if self.slots.is_empty() {
            samples.scratch.writes.clear();
            samples.scratch.last.end();
            return Ok(None);
        }
        let tables = tables.ok_or("missing DXIL descriptor tables")?;
        let mut writes = std::mem::take(&mut samples.scratch.writes);
        samples.transition();
        let mut cx = resident::Context {
            image: samples.image,
            uploads: samples.uploads,
            surfaces,
            memory,
            stamp: samples.residents.stamp(),
        };
        let known = &mut samples.residents.known;
        let keeps = known.enter(cx.stamp);
        let age = if keeps { known.age() } else { 0 };
        let last = &mut samples.scratch.last;
        let follows = last.enter(self, tables, age, keep_indexed, &mut writes);
        let mut place = (0, 0);
        if self.resident {
            samples.scratch.starts.clear();
            samples.scratch.wants.clear();
        }
        if follows && last.equals(tables) {
            known.counts[2] += writes.len() as u64;
        } else {
            let (before, mut patch) = last.patch(self, &mut writes);
            let constants = before.as_ptr();
            let base = tables.data().as_ptr();
            // Only decode descriptors on a miss. Reused bindings need neither
            // the buffer resolver nor a new Bound12 on the stack.
            let mut resolve = |b: &Binding,
                               source: roots::SpirvResource<'_>,
                               class: u64|
             -> Result<(Bound12, bool)> {
                let mut item = Bound12 {
                    resource: std::ptr::null(),
                    format: 0,
                    sampler: [0; 13],
                };
                // Whether the same arguments always lead to the same item.
                let mut lasts = false;
                let root = matches!(source, Root(_));
                let view = match source {
                    Root(Sample::Constants(words)) => {
                        let at = unsafe { words.as_ptr().offset_from_unsigned(base) };
                        item.resource = constants.wrapping_add(at).cast();
                        lasts = true;
                        item.format = std::mem::size_of_val(words) as u32;
                        None
                    }
                    Root(
                        Sample::Buffer { address, .. } | Sample::Raw(RawView::Address(address)),
                    ) => Some(BufferView::root(address, 0)),
                    Root(Sample::Sampler(s)) => {
                        lasts = true;
                        item.sampler = s;
                        None
                    }
                    Root(_) | Same | Array(_) | Place(_) => {
                        return Err("invalid DXIL root source".into());
                    }
                    // A CBV already gives the GPU address and size. Send it
                    // straight to the same resolver as a root buffer.
                    Descriptor(d) if d[0] == 3 => {
                        let address = u64::from(d[2]) | u64::from(d[3]) << 32;
                        Some(BufferView::root(address, d[4]))
                    }
                    Descriptor(d) => {
                        let i = b.binding as usize;
                        let read = (self.info[i].uniform, self.info[i].skew);
                        item = match descriptor_item(
                            b,
                            &d,
                            self.volume_sets != 0,
                            false,
                            read,
                            &mut cx,
                        ) {
                            Ok(item) => {
                                lasts = class != 0;
                                item
                            }
                            Err(cause) => self.unusable(b, cause)?,
                        };
                        None
                    }
                    Null(d) => {
                        roots::stats::null();
                        if !self.null_descriptors && !raw.is_null() {
                            item = zero_view(raw, b, &d)?;
                        }
                        lasts = self.null_descriptors;
                        None
                    }
                    Unusable(cause) => {
                        // A mismatch in the table is stable for this register class.
                        // A resource lookup failure above may recover on a later draw.
                        item = self.unusable(b, cause)?;
                        lasts = self.null_descriptors;
                        None
                    }
                };
                if let Some(v) = view {
                    let i = b.binding as usize;
                    item = match v.resolve(
                        b,
                        self.info[i].uniform,
                        (false, self.info[i].skew),
                        &mut cx,
                    ) {
                        Ok(item) => {
                            // Table entries need a cacheable register class.
                            // Of root buffers only upload bytes can be kept.
                            lasts = if root {
                                item.sampler[3] == 0
                            } else {
                                class != 0
                            };
                            item
                        }
                        Err(cause) => self.unusable(b, cause)?,
                    };
                }
                Ok((item, lasts))
            };
            tables.spirv_bindings(
                samples.roots,
                samples.image,
                &self.slots,
                keep_indexed || self.resident,
                follows.then_some(before),
                |b, element, source| {
                    match source {
                        Same => {
                            let left = patch.leave(b);
                            known.counts[2] += if left { b.count.into() } else { 0 };
                            return Ok(left);
                        }
                        Array(range) => {
                            samples.scratch.starts.push(range.start);
                            samples.scratch.wants.push(range);
                            return Ok(true);
                        }
                        Place(start) => {
                            let i = b.binding as usize;
                            let class = self.info[i].class;
                            if !keeps || class == 0 {
                                return Ok(false);
                            }
                            let Some(item) = known.find(start, class) else {
                                place = (start, class);
                                return Ok(false);
                            };
                            samples.scratch.lod.active |= b.descriptor == 2 && item.sampler[9] != 0;
                            patch.put(b, element, item, true);
                            return Ok(true);
                        }
                        _ => {}
                    }
                    let (start, class) = std::mem::take(&mut place);
                    let first_null = b.count == u32::MAX && matches!(source, Null(_));
                    let (item, lasts) = resolve(b, source, class)?;
                    if first_null {
                        patch.put_first(b, item);
                        return Ok(true);
                    }
                    if class != 0 && lasts {
                        known.keep(start, class, item);
                    }
                    samples.scratch.lod.active |= b.descriptor == 2 && item.sampler[9] != 0;
                    patch.put(b, element, item, lasts);
                    Ok(true)
                },
            )?;
            patch.end();
            // enter already copied the arguments for a fresh set of writes.
            if follows {
                last.update(tables);
            }
        }
        if self.resident {
            let heaps = samples.residents.bind(
                raw,
                tables,
                samples.roots,
                self.whole,
                &samples.scratch.wants,
                &mut cx,
            )?;
            last.leave(self, writes.len());
            samples
                .residents
                .clamps(heaps[0], &mut samples.scratch.lod.heap);
            samples.scratch.lod.active |= !samples.scratch.lod.heap.is_empty();
            volumes::bind(
                &mut writes,
                &mut samples.scratch.volumes,
                self,
                samples.residents.windows(heaps[0]),
            );
            samples.scratch.writes = writes;
            return Ok(Some(heaps));
        }
        last.leave(self, writes.len());
        if keep_indexed {
            samples.scratch.writes = writes;
            return Ok(None);
        }
        // Root constants are usually different on the next draw. They never
        // affect the page map for an unchanged set of descriptor indices.
        let maps = &mut samples.scratch.maps;
        if maps.len() < self.indirect.len() {
            maps.resize_with(self.indirect.len(), Mapping::default);
        }
        let mut cursor = 0;
        let original = writes.len();
        for (i, &slot) in self.indirect.iter().enumerate() {
            while cursor < original && writes[cursor].binding < slot {
                cursor += 1;
            }
            let start = cursor;
            while cursor < original && writes[cursor].binding == slot {
                cursor += 1;
            }
            let map = maps[i].compact(&mut writes[start..cursor]);
            writes.push(Write {
                binding: (self.slots.len() + i) as u32,
                element: 0,
                item: Bound12 {
                    resource: map.as_ptr().cast(),
                    format: (map.len() * 4) as u32,
                    sampler: [0; 13],
                },
            });
        }
        volumes::bind(&mut writes, &mut samples.scratch.volumes, self, [&[], &[]]);
        samples.scratch.writes = writes;
        Ok(None)
    }
}

#[test]
fn layer_interfaces_do_not_require_a_geometry_stage() -> Result<()> {
    let mut shader = Shader {
        words: vec![
            0x07230203,
            0x10300,
            0,
            3,
            0,
            2 << 16 | 17,
            2,
            4 << 16 | 71,
            1,
            11,
            9,
        ],
        bindings: vec![],
        uav_components: 0,
    };
    let translate = |s: &Shader, stage| {
        link(stage, s, &mut Vec::new(), &mut 0, true, 1).map(|(words, _)| words)
    };
    let fragment = translate(&shader, 0)?;
    assert_eq!(fragment[6..8], [5254, 10 << 16 | 10]);
    assert_eq!(fragment[17..], shader.words[7..]);
    assert_eq!(translate(&shader, 2)?, shader.words);
    shader.words.splice(7..7, [2 << 16 | 17, 5254]);
    assert_eq!(translate(&shader, 1)?[5..], shader.words[7..]);
    shader.words.extend([4 << 16 | 71, 2, 11, 7]);
    assert_eq!(translate(&shader, 0)?, shader.words);
    Ok(())
}

#[test]
fn overlapping_registers_use_distinct_vulkan_bindings() -> Result<()> {
    let mut slots = Vec::new();
    for (stage, location) in [(1, 0), (0, 1)] {
        let binding = Binding {
            stage,
            kind: 2,
            reg: 0,
            space: 3,
            binding: 256,
            count: 1,
            descriptor: 6,
            ..Default::default()
        };
        let mut shader = Shader {
            words: vec![0x07230203, 0x10300, 0, 2, 0, 4 << 16 | 71, 1, 33, 256],
            bindings: vec![binding],
            uav_components: 0,
        };
        let (words, _) = link(stage, &shader, &mut slots, &mut 0, false, 1)?;
        assert_eq!(words[8], location);
        assert_eq!(shader.words[8], 256);
        assert_eq!(slots[location as usize].space, 3);
        shader.bindings.clear();
        assert!(link(stage, &shader, &mut Vec::new(), &mut 0, false, 1).is_err());
    }
    Ok(())
}

/// An empty compute shader whose local size tells two pipelines apart.
#[cfg(all(test, black_mac_vulkan))]
fn empty_shader(x: u32) -> Shader {
    let mut words = vec![0x07230203, 0x10300, 0, 5, 0, 2 << 16 | 17, 1];
    words.extend([3 << 16 | 14, 0, 1]);
    words.extend([5 << 16 | 15, 5, 3, u32::from_le_bytes(*b"main"), 0]);
    words.extend([6 << 16 | 16, 3, 17, x, 1, 1]);
    words.extend([2 << 16 | 19, 1, 3 << 16 | 33, 2, 1]);
    words.extend([5 << 16 | 54, 1, 3, 0, 2, 2 << 16 | 248, 4]);
    words.extend([1 << 16 | 253, 1 << 16 | 56]);
    Shader {
        words,
        bindings: Vec::new(),
        uav_components: 0,
    }
}

#[cfg(all(test, black_mac_vulkan))]
#[test]
fn a_prepared_pipeline_is_the_one_that_creation_finds() {
    unsafe extern "C" {
        fn black_test_pipelines12(raw: *mut c_void, count: u32);
    }
    with_gpu(|raw| {
        let gate = Arc::new(recorder::Gate::default());
        let made = |b: &Blueprint| {
            let module = &b.prepared.as_ref().unwrap().modules[0];
            (module.shader != 0, !module.packed.is_null())
        };
        // Few pipelines keep a module, and later ones only its words. The last two
        // find another number of pipelines than the one they prepared for.
        let few = (true, false);
        let many = (false, true);
        for (x, (before, after, ready)) in (1..).zip([
            (0, 0, few),
            (4096, 4096, many),
            (0, 4096, few),
            (4096, 0, many),
        ]) {
            unsafe { black_test_pipelines12(raw, before) };
            let (mut pipeline, mut blueprint) =
                draft(raw, None, &[(5, &empty_shader(x))], None).unwrap();
            blueprint.prepare(raw, &gate);
            assert_eq!(made(&blueprint), ready);
            unsafe { black_test_pipelines12(raw, after) };
            pipeline.build(raw, &mut blueprint).unwrap();
            let left = if before == after {
                (false, false)
            } else {
                ready
            };
            assert_eq!(made(&blueprint), left);
            pipeline.wait().unwrap();
            let again = create(raw, None, &[(5, &empty_shader(x))], None).unwrap();
            assert!(pipeline == again);
        }
        // Nobody asks a device that has ended.
        gate.close();
        let (_, mut late) = draft(raw, None, &[(5, &empty_shader(9))], None).unwrap();
        late.prepare(raw, &gate);
        assert_eq!(made(&late), (false, false));
    });
}

#[cfg(all(test, black_mac_vulkan))]
#[test]
fn pipelines_past_the_old_limit_are_created_and_run() {
    unsafe extern "C" {
        fn black_test_pipelines12(raw: *mut c_void, count: u32);
    }
    let shader = empty_shader;
    with_gpu(|raw| {
        // Ghost of Tsushima creates 17104 pipelines before its menu.
        unsafe { black_test_pipelines12(raw, 16384) };
        let pipeline = create(raw, None, &[(5, &shader(1))], None).unwrap();
        pipeline.wait().unwrap();
        let groups = [1; 3];
        let run = unsafe {
            black_dispatch_spirv12(
                raw,
                pipeline.handle.0,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null_mut(),
                0,
                groups.as_ptr(),
            )
        };
        vk(run, "dispatch past the old limit").unwrap();
        unsafe { black_test_pipelines12(raw, 1 << 20) };
        assert!(create(raw, None, &[(5, &shader(2))], None).is_err());
    });
}

#[cfg(all(test, black_mac_vulkan))]
#[test]
fn a_repeated_failure_is_described_once_for_each_pipeline() {
    unsafe extern "C" {
        fn black_test_failures12(count: u32);
    }
    const CHILD: &str = "BLACK_TEST_FAILURES";
    if std::env::var_os(CHILD).is_some() {
        unsafe { black_test_failures12(64) };
        return;
    }
    // The test harness does not capture what native code prints.
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "a_repeated_failure_is_described_once_for_each_pipeline",
            "--nocapture",
        ])
        .env(CHILD, "1")
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&output.stderr);
    let lines = |text: &str| log.lines().filter(|line| line.contains(text)).count();
    assert_eq!(lines("compat vk12 attribute="), 2 * 14);
    // One with the details and one more each time that the number doubles.
    assert_eq!(lines("compat vk12 descriptors rc=-3"), 2 * 7);
    assert_eq!(lines("count=64"), 2);
}

#[cfg(all(test, black_mac_vulkan))]
#[test]
#[ignore = "requires probes/dxil fixtures in target/dxil and a Vulkan device"]
fn pipeline_batch12() {
    use std::time::Instant;
    let read = |name| std::fs::read(format!("target/dxil/{name}.dxil")).unwrap();
    let (vs, ps, cs) = (read("choose_vs"), read("choose_ps"), read("cs_empty"));
    let translation = Instant::now();
    let vertex = crate::dxil::compile(&vs, 1).unwrap();
    let mut pixel = crate::dxil::compile(&ps, 0).unwrap();
    let compute = crate::dxil::compile(&cs, 5).unwrap();
    let translation = translation.elapsed();
    crate::dxil::link(&vs, &ps, &mut pixel.words).unwrap();
    let attrs = [Attribute::replay(0, 2, 0), Attribute::replay(1, 2, 16)];
    with_gpu(|raw| {
        let mut pipelines = Vec::new();
        let start = Instant::now();
        for i in 0..32 {
            let mut graphics = Graphics {
                count: 1,
                samples: 1,
                topology: 3,
                attributes: &attrs,
                cull: i >> 4,
                ..Default::default()
            };
            graphics.formats[0] = 28;
            graphics.writes[0] = i & 15;
            pipelines
                .push(create(raw, None, &[(1, &vertex), (0, &pixel)], Some(&graphics)).unwrap());
        }
        let cs = create(raw, None, &[(5, &compute)], None).unwrap();
        assert_eq!(cs, create(raw, None, &[(5, &compute)], None).unwrap());
        let enqueue = start.elapsed();
        assert!(cs.slots.is_empty());
        vk(
            unsafe {
                black_dispatch_spirv12(
                    raw,
                    cs.handle.0,
                    std::ptr::null(),
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    0,
                    [1; 3].as_ptr(),
                )
            },
            "test dispatch",
        )
        .unwrap();
        let dispatch = start.elapsed();
        for p in &pipelines {
            p.wait().unwrap();
        }
        eprintln!("dispatch_us={}", dispatch.as_micros());
        eprintln!(
            "translate_us={} create_us={} ready_us={}",
            translation.as_micros(),
            enqueue.as_micros(),
            start.elapsed().as_micros()
        );
    });
}
