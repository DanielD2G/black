use super::*;

#[path = "compute/flow.rs"]
mod flow;
#[path = "compute/memory.rs"]
mod memory;

pub(crate) struct ComputeShader {
    pub words: Vec<u32>,
    pub bindings: Vec<Binding>,
    pub threads: [u32; 3],
    pub partition: bool,
    pub sum_pitch: Option<u32>,
    pub scatter: Option<[u32; 3]>,
    pub linear: Option<u32>,
    pub window: Option<[u32; 2]>,
}

const U2: u32 = VOLUME_PTR + 1;
pub(super) const U3: u32 = U2 + 1;
const THREAD_PTR: u32 = U3 + 1;
pub(super) const SINT: u32 = THREAD_PTR + 1;
const SIGNED: u32 = SINT + 1;
const SHARED_PTR: u32 = SIGNED + 1;
const STORAGE_2D: u32 = SHARED_PTR + 1;
const STORAGE_3D: u32 = STORAGE_2D + 1;
const STORAGE_2D_PTR: u32 = STORAGE_3D + 1;
const STORAGE_3D_PTR: u32 = STORAGE_2D_PTR + 1;
const STORAGE_R32: u32 = STORAGE_3D_PTR + 1;
const STORAGE_R32_PTR: u32 = STORAGE_R32 + 1;
const STORAGE_RG32: u32 = STORAGE_R32_PTR + 1;
const STORAGE_RG32_PTR: u32 = STORAGE_RG32 + 1;

struct Kernel {
    b: Builder,
    threads: [u32; 3],
    label: u32,
    entry: Vec<u32>,
    storage: [Image; CS_UAVS],
    /// Types of the images without a format: component and depth, type and pointer.
    images: Vec<((u32, bool, bool), u32, u32)>,
    atomics: u64,
    texel_ptr: u32,
    formatless: bool,
    /// The unordered slots with a typed load.
    loaded: u64,
    shared: [Shared; 64],
    local_index: u32,
    shared_bytes: u32,
    scope: u32,
    semantics: u32,
    /// Whether an earlier return left some of the invocations behind.
    divergent_exit: bool,
    /// Whether only some of the invocations may run the current block.
    varying: bool,
    /// Whether nothing reaches the current point.
    dead: bool,
    exits: Vec<flow::Exit>,
    merge_budget: usize,
    /// Set for the statements of a graphics shader.
    shading: Option<Shading>,
}

pub(super) use flow::graphics;

/// A typed view: its variable, image type and vector of four lanes.
#[derive(Clone, Copy, Default)]
struct Image {
    id: u32,
    ty: u32,
    vector: u32,
    volume: bool,
}

/// An array of group memory. The length counts words, and the count elements of `words` words.
#[derive(Clone, Copy, Default)]
struct Shared {
    id: u32,
    length: u32,
    count: u32,
    words: u32,
}

pub(crate) fn compile_compute(bytes: &[u8]) -> Result<ComputeShader> {
    dxbc_shader(parts(bytes)?, bytes)
}

pub(crate) fn compile_compute12(
    bytes: &[u8],
    slots: &mut Vec<(u32, u32)>,
    heaps: &mut Vec<HeapBinding>,
) -> Result<ComputeShader> {
    let data = as_parts(check_features(scan_chunks(bytes)?, Some(5))?)?;
    if !data.dxil {
        return dxbc_shader(data, bytes);
    }
    if !matches!(word(data.code, 0)?, 0x50060..=0x50066)
        || data.code.len() < 24
        || data.code.len() > 256 << 10
        || word(data.code, 4)? as usize * 4 != data.code.len()
        || !signature(data.inputs, true, Interface::Other)?.is_empty()
        || !signature(data.outputs, true, Interface::Other)?.is_empty()
    {
        return Err("expected a DXIL compute shader 6.0 through 6.6".into());
    }
    #[cfg(feature = "wave-dxil")]
    if data.mask & dxil::WAVE_OPS != 0 && embedded_root(bytes)? {
        return Err("embedded DXIL wave root signature".into());
    }
    #[cfg(feature = "typed-dxil")]
    if data.mask == dxil::TYPED_HEAP {
        if embedded_root(bytes)? {
            return Err("embedded DXIL typed root signature".into());
        }
        return lower_compute12(&data, slots, heaps, true);
    }
    if data.mask == dxil::PARTITION {
        return lower_compute12(&data, slots, heaps, true);
    }
    let regular = lower_compute12(&data, slots, heaps, false);
    #[cfg(all(feature = "ssbo-dxil", feature = "wave-dxil", feature = "guarded-dxil"))]
    if regular.is_err() && data.mask == (dxil::HEAP_FLAGS | dxil::WAVE_OPS) {
        return lower_compute12(&data, slots, heaps, true);
    }
    #[cfg(all(feature = "ssbo-dxil", feature = "wave-dxil", feature = "guarded-dxil"))]
    if regular.is_err()
        && data.mask == (dxil::RESOURCE_HEAP | dxil::WAVE_OPS)
        && let Ok(shader) = lower_compute12(&data, slots, heaps, true)
    {
        return Ok(shader);
    }
    #[cfg(feature = "guarded-dxil")]
    if regular.is_err()
        && word(data.code, 0)? == 0x50066
        && matches!(data.mask, dxil::RESOURCE_HEAP | dxil::HEAP_FLAGS)
        && !embedded_root(bytes)?
        && let Ok(shader) = lower_compute12(&data, slots, heaps, true)
    {
        return Ok(shader);
    }
    regular
}

#[cfg(feature = "ssbo-dxil")]
pub(crate) fn compile_storage12_slots(
    bytes: &[u8],
    slots: &mut Vec<(u32, u32)>,
) -> Result<ComputeShader> {
    lower_storage12(bytes, false, slots)
}

#[cfg(all(feature = "wave-dxil", feature = "ssbo-dxil"))]
pub(crate) fn compile_maximal12(
    bytes: &[u8],
    slots: &mut Vec<(u32, u32)>,
) -> Result<ComputeShader> {
    lower_storage12(bytes, true, slots)
}

#[cfg(test)]
#[allow(dead_code)]
pub(crate) fn compile_ssbo_probe(bytes: &[u8], maximal: bool) -> Result<ComputeShader> {
    lower_storage12(bytes, maximal, &mut Vec::new())
}

#[cfg(any(test, feature = "ssbo-dxil"))]
fn lower_storage12(
    bytes: &[u8],
    maximal: bool,
    slots: &mut Vec<(u32, u32)>,
) -> Result<ComputeShader> {
    let data = as_parts(check_features(scan_chunks(bytes)?, Some(5))?)?;
    if !data.dxil
        || word(data.code, 0)? != 0x50066
        || data.mask != if maximal { dxil::WAVE_OPS } else { 0 }
        || !(24..=256 << 10).contains(&data.code.len())
        || word(data.code, 4)? as usize * 4 != data.code.len()
        || !signature(data.inputs, true, Interface::Other)?.is_empty()
        || !signature(data.outputs, true, Interface::Other)?.is_empty()
        || embedded_root(bytes)?
    {
        return Err("expected standalone DXIL 6.6 compute".into());
    }
    let mut kernel = Kernel::new();
    kernel.b.d3d12 = true;
    kernel.b.bound = STORAGE_RG32_PTR + 1;
    kernel.b.compute_group = Some([0; 3]);
    kernel.b.ssbo = true;
    kernel.b.wave_requested = maximal;
    let regs = dxil::lower(&mut kernel.b, data.code, &[], &[])?;
    let bindings = &kernel.b.bindings;
    let valid = if kernel.b.ssbo_srvs {
        !maximal && (regs.is_empty() || regs.len() == bindings.len()) && static_views(bindings)
    } else {
        regs.is_empty() && storage_layout(bindings)
    };
    if !valid
        || !kernel.b.heap_store
        || maximal != (kernel.b.wave_caps != 0)
        || !kernel.b.heaps.is_empty()
        || kernel.b.compute_group.is_none_or(|g| g.contains(&0))
    {
        return Err("unsupported DXIL SSBO layout".into());
    }
    kernel
        .entry
        .extend(kernel.b.inputs[..6].iter().copied().filter(|&id| id != 0));
    kernel.threads = kernel.b.compute_group.ok_or("missing DXIL thread group")?;
    *slots = regs;
    Ok(kernel.finish())
}

#[cfg(any(test, feature = "ssbo-dxil"))]
fn static_views(bindings: &[Binding]) -> bool {
    let mut read = 0;
    let mut write = 0;
    for (i, b) in bindings.iter().enumerate() {
        if bindings[..i].iter().any(|other| other.number == b.number) {
            return false;
        }
        match (b.number, b.layers, b.vectors) {
            (0..=127, Binding::RAW, 0..=512) => read += 1,
            (160..=167, Binding::RAW, 0..=512) => write += 1,
            (144..=157, 0, 1..=4096) => (),
            _ => return false,
        }
    }
    read != 0 && write != 0 && read + write <= 8
}

#[cfg(any(test, feature = "ssbo-dxil"))]
fn storage_layout(bindings: &[Binding]) -> bool {
    let mut seen = 0u32;
    let mut buffers = 0u8;
    let mut structured = 0u8;
    let mut counters = 0u8;
    for &Binding {
        number,
        vectors,
        layers,
    } in bindings
    {
        if (BUFFER_BASE..BUFFER_BASE + 14).contains(&number) {
            if layers != 0 || !(1..=4096).contains(&vectors) {
                return false;
            }
        } else if layers == Binding::RAW && (STAGE_SLOTS..STAGE_SLOTS + 16).contains(&number) {
            let slot = number - STAGE_SLOTS;
            match (slot, vectors) {
                (0..=7, 0..=512) => {
                    buffers |= 1 << slot;
                    if vectors != 0 {
                        structured |= 1 << slot;
                    }
                }
                (8..=15, 0) => counters |= 1 << (slot - 8),
                _ => return false,
            }
        } else {
            return false;
        }
        let bit = 1 << (number - BUFFER_BASE);
        if seen & bit != 0 {
            return false;
        }
        seen |= bit;
    }
    buffers != 0 && counters & !structured == 0
}

#[test]
fn storage_read_views_require_disjoint_slots_and_a_counterless_write_target() {
    let view = |number, vectors| Binding {
        number,
        vectors,
        layers: Binding::RAW,
    };
    let mut eight = vec![view(0, 0), view(127, 512)];
    eight.extend((160..=165).map(|number| view(number, 1)));
    eight.push(Binding {
        number: 144,
        vectors: 4096,
        layers: 0,
    });
    assert!(static_views(&eight));
    eight.push(view(166, 0));
    assert!(!static_views(&eight));
    let pair = [view(0, 1), view(160, 1)];
    assert!(static_views(&pair));
    assert!(!static_views(&pair[..1]));
    assert!(!static_views(&pair[1..]));
    for bad in [
        view(0, 0),
        view(1, 513),
        view(128, 0),
        view(144, 0),
        view(160, 0),
        view(161, 513),
        view(168, 0),
        Binding {
            number: 1,
            vectors: 0,
            layers: 1,
        },
    ] {
        assert!(!static_views(&[pair[0], pair[1], bad]));
    }
}

#[test]
fn static_storage_layout_requires_a_unique_uav_and_paired_counters() {
    let raw = |number, vectors| Binding {
        number,
        vectors,
        layers: Binding::RAW,
    };
    let cbv = |number, vectors| Binding {
        number,
        vectors,
        layers: 0,
    };
    assert!(storage_layout(&[
        raw(175, 0),
        raw(167, 512),
        raw(160, 0),
        cbv(144, 1),
        cbv(157, 4096)
    ]));
    assert!(!storage_layout(&[]));
    assert!(!storage_layout(&[cbv(144, 1)]));
    assert!(!storage_layout(&[raw(160, 0), raw(168, 0)]));
    assert!(!storage_layout(&[raw(160, 1), raw(169, 0)]));
    for bad in [
        raw(160, 0),
        raw(161, 513),
        raw(168, 1),
        raw(176, 0),
        raw(159, 0),
        raw(0, 0),
        raw(u32::MAX, 0),
        cbv(144, 2),
        cbv(143, 1),
        cbv(158, 1),
        cbv(145, 0),
        cbv(145, 4097),
        cbv(161, 1),
        raw(145, 1),
    ] {
        assert!(!storage_layout(&[cbv(144, 1), raw(160, 1), bad]));
    }
}

#[cfg(any(
    test,
    feature = "ssbo-dxil",
    feature = "guarded-dxil",
    feature = "wave-dxil",
    feature = "typed-dxil"
))]
fn embedded_root(bytes: &[u8]) -> Result<bool> {
    // Chunk offsets were checked by scan_chunks before either lowering.
    for i in 0..word(bytes, 28)? as usize {
        if word(bytes, word(bytes, 32 + 4 * i)? as usize)? == u32::from_le_bytes(*b"RTS0") {
            return Ok(true);
        }
    }
    Ok(false)
}

fn lower_compute12(
    data: &Parts<'_>,
    slots: &mut Vec<(u32, u32)>,
    heaps: &mut Vec<HeapBinding>,
    guarded: bool,
) -> Result<ComputeShader> {
    let mut kernel = Kernel::new();
    kernel.b.d3d12 = true;
    kernel.b.bound = STORAGE_RG32_PTR + 1;
    kernel.b.compute_group = Some([0; 3]);
    kernel.b.guarded_heap = guarded;
    kernel.b.partition = data.mask == dxil::PARTITION;
    kernel.b.heap_flags = data.mask & dxil::HEAP_FLAGS;
    kernel.b.typed_read = data.mask == dxil::TYPED_HEAP;
    kernel.b.wave_requested = data.mask & dxil::WAVE_OPS != 0;
    kernel.b.math.fetch = U2;
    let registers = dxil::lower(&mut kernel.b, data.code, &[], &[])?;
    kernel
        .entry
        .extend(kernel.b.inputs[..6].iter().copied().filter(|&id| id != 0));
    kernel.threads = kernel.b.compute_group.ok_or("missing DXIL thread group")?;
    let empty = kernel.b.bindings.is_empty() && kernel.b.body.is_empty();
    if kernel.threads[0] == 0
        || !empty
            && !kernel
                .b
                .bindings
                .iter()
                .any(|binding| binding.number >= STAGE_SLOTS)
        || !registers.is_empty() && registers.len() != kernel.b.bindings.len()
    {
        return Err("incomplete DXIL compute bindings".into());
    }
    let wave_ops = if guarded {
        (kernel.b.partition || kernel.b.quad_emitted || kernel.b.sum_pitch.is_some())
            && kernel.b.wave_caps == 0
    } else {
        kernel.b.wave_caps != 0
    };
    if kernel.b.wave_requested && (!kernel.b.heap_store || !wave_ops) {
        return Err("missing DXIL wave operation or compute store".into());
    }
    if guarded {
        checked_layout(&kernel.b, &registers)?;
    }
    *slots = registers;
    *heaps = std::mem::take(&mut kernel.b.heaps);
    Ok(kernel.finish())
}

fn checked_layout(b: &Builder, registers: &[(u32, u32)]) -> Result<()> {
    let sampler = match b.heap_flags {
        dxil::HEAP_FLAGS => true,
        dxil::RESOURCE_HEAP => false,
        _ => return Err("unsupported guarded DXIL flags".into()),
    };
    let count = b.bindings.len();
    let base = if b.sum_pitch == Some(0) {
        5
    } else if b.scatter.is_some() {
        6
    } else if sampler {
        5
    } else {
        4
    };
    let max = if b.quad_emitted { base + 3 } else { base };
    if !(base..=max).contains(&count) {
        return Err("unexpected guarded DXIL roots".into());
    }
    if b.typed_read && !b.typed_loaded
        || !b.heap_words
        || !b.heap_store
        || b.heaps.len() != count - 2
        || registers.len() != count
        || registers[..2] != [(1, 1), (158, 0)]
        || b.bindings[0]
            != (Binding {
                number: 1,
                vectors: 0,
                layers: Binding::RAW,
            })
        || b.bindings[1]
            != (Binding {
                number: 144,
                vectors: 1,
                layers: 0,
            })
    {
        return Err("unexpected guarded DXIL roots".into());
    }
    let mut used = 0;
    for ((binding, slot), link) in b.bindings[2..].iter().zip(&registers[2..]).zip(&b.heaps) {
        let bit = match (binding.number, binding.vectors, binding.layers) {
            (160, 1, Binding::RAW) if b.partition => 4,
            (161, 1, Binding::RAW) if b.partition => 8,
            (0, 2, Binding::RAW) if b.sum_pitch == Some(0) => 1,
            (160, 1..=512, Binding::RAW) if b.sum_pitch == Some(0) => 4,
            (161, 1..=512, Binding::RAW) if b.sum_pitch == Some(0) => 8,
            (0, 0, v) if v == u32::MAX - 1 && b.sum_pitch.is_some_and(|p| p > 0) => 1,
            (160, 2, Binding::FLOAT_BUFFER) if b.sum_pitch.is_some_and(|p| p > 0) => 4,
            (0 | 2, 1..=512, Binding::RAW) if b.scatter.is_some() => 8,
            (2, 0, 1) if b.scatter.is_some() => 1,
            (160, 1..=512, Binding::SCATTER) if b.scatter.is_some() => 4,
            (0, 0, 1) => 1,
            (i @ 2..=4, 0, 1) if b.quad_emitted => 1 << (i + 1),
            (128, 0, 0) if sampler => 2,
            (161, 0, 1) if b.quad_writer => 64,
            (160, 1, Binding::FLOAT_BUFFER) if sampler && b.linear.is_some() => 4,
            (160, 2, 1) => 4,
            (160, 0..=1, 1) if !b.typed_read => 4,
            _ => return Err("unsupported guarded DXIL view".into()),
        };
        if used & bit != 0
            || *slot != (binding.number, 0)
            || link.number != binding.number
            || link.raw != 1
            || link.constant != 144
            || link.word != 0
            || !link.offset.is_multiple_of(4)
        {
            return Err("invalid guarded DXIL heap mapping".into());
        }
        used |= bit;
    }
    let required = if b.partition {
        12
    } else if b.sum_pitch == Some(0) {
        13
    } else if b.scatter.is_some() {
        15
    } else if sampler {
        7
    } else {
        5
    };
    let required = if b.quad_writer {
        required | 64
    } else {
        required
    };
    if used & required != required {
        return Err("incomplete guarded DXIL heap views".into());
    }
    Ok(())
}

#[test]
fn guarded_compute_requires_matching_roots_and_a_complete_heap_map() -> Result<()> {
    let mut b = Builder {
        heap_words: true,
        heap_store: true,
        heap_flags: dxil::RESOURCE_HEAP,
        bindings: vec![
            Binding {
                number: 1,
                vectors: 0,
                layers: Binding::RAW,
            },
            Binding {
                number: 144,
                vectors: 1,
                layers: 0,
            },
            Binding {
                number: 0,
                vectors: 0,
                layers: 1,
            },
            Binding {
                number: 160,
                vectors: 0,
                layers: 1,
            },
        ],
        heaps: [(0, 4), (160, 36)]
            .map(|(number, offset)| HeapBinding {
                number,
                raw: 1,
                constant: 144,
                word: 0,
                offset,
            })
            .into(),
        ..Default::default()
    };
    let mut slots = [(1, 1), (158, 0), (0, 0), (160, 0)];
    checked_layout(&b, &slots)?;
    slots[0].1 = 0;
    assert!(checked_layout(&b, &slots).is_err());
    slots[0].1 = 1;
    b.heap_flags = dxil::HEAP_FLAGS;
    assert!(checked_layout(&b, &slots).is_err());
    b.heap_flags = dxil::RESOURCE_HEAP;
    b.heaps[1].offset = 37;
    assert!(checked_layout(&b, &slots).is_err());
    b.heaps[1].offset = 36;
    b.heaps[0].word = 1;
    assert!(checked_layout(&b, &slots).is_err());
    b.heaps[0].word = 0;
    checked_layout(&b, &slots)?;
    let mut pair = slots.to_vec();
    b.heap_flags = dxil::HEAP_FLAGS;
    b.quad_emitted = true;
    for (number, layers) in [(128, 0), (161, 1)] {
        b.bindings.push(Binding {
            number,
            vectors: 0,
            layers,
        });
        b.heaps.push(HeapBinding {
            number,
            offset: number * 4,
            ..b.heaps[0]
        });
        pair.push((number, 0));
    }
    assert!(checked_layout(&b, &pair).is_err());
    b.quad_writer = true;
    checked_layout(&b, &pair)?;
    b.bindings[5].vectors = 1;
    assert!(checked_layout(&b, &pair).is_err());
    b.bindings.truncate(4);
    b.heaps.truncate(2);
    b.heap_flags = dxil::RESOURCE_HEAP;
    b.quad_writer = false;
    b.quad_emitted = false;
    b.heap_store = false;
    assert!(checked_layout(&b, &slots).is_err());
    b.heap_store = true;
    b.heap_words = false;
    assert!(checked_layout(&b, &slots).is_err());
    b.heap_words = true;
    b.bindings[3] = b.bindings[2];
    slots[3] = slots[2];
    b.heaps[1].number = 0;
    assert!(checked_layout(&b, &slots).is_err());
    Ok(())
}

fn dxbc_shader(parts: Parts<'_>, _bytes: &[u8]) -> Result<ComputeShader> {
    if parts.dxil
        || word(parts.code, 0)? != 0x50050
        || word(parts.code, 4)? as usize * 4 != parts.code.len()
        || parts.code.len() > 256 << 10
        || !signature(parts.inputs, false, Interface::Other)?.is_empty()
        || !signature(parts.outputs, false, Interface::Other)?.is_empty()
    {
        return Err("expected a DXBC compute shader 5.0".into());
    }
    #[cfg(any(black_mac_vulkan, target_os = "android"))]
    let cached = crate::dxil_spirv::cache::dxbc(_bytes, 5, false);
    #[cfg(any(black_mac_vulkan, target_os = "android"))]
    if let Some(shader) = cached.as_ref().and_then(cache::compute) {
        return Ok(shader);
    }
    let tokens = parts.code[8..]
        .as_chunks::<4>()
        .0
        .iter()
        .copied()
        .map(u32::from_le_bytes)
        .collect::<Vec<_>>();
    let mut kernel = Kernel::new();
    let mut stream = tokens.as_slice();
    kernel.b.compute_group = Some([0; 3]);
    kernel.scan_images(stream)?;
    kernel.declarations(&mut stream)?;
    if kernel.block(&mut stream, 0)? != 62 || !stream.is_empty() {
        return Err("invalid DXBC compute return".into());
    }
    let shader = kernel.finish();
    #[cfg(any(black_mac_vulkan, target_os = "android"))]
    if let Some(entry) = cached
        && !shader.partition
        && shader.sum_pitch.is_none()
        && shader.scatter.is_none()
        && shader.linear.is_none()
        && shader.window.is_none()
    {
        cache::write(&entry, &shader.bindings, &[], &shader.words);
    }
    Ok(shader)
}

impl ComputeShader {
    pub(crate) fn clear_rect() -> Result<Self> {
        let mut kernel = Kernel::new();
        kernel.threads = [8, 8, 1];
        kernel.thread_id(0x20072)?;
        kernel.b.declare(89, 0, &mut &[0x208e46, 0, 2][..])?;
        kernel.storage_image(3, &mut &[0x11e000, 0, 0x5555][..])?;
        let b = &mut kernel.b;
        let bool2 = b.id();
        emit(&mut b.constants, 23, &[bool2, BOOL, 2]);
        let rect = b.constant(&mut &[0, 0][..])?;
        let color = b.constant(&mut &[0, 1][..])?;
        let bounds = b.op(124, BITS, &[rect]);
        let index = b.op(124, BITS, &[b.thread_ids[0].value]);
        let position = b.op(128, BITS, &[bounds, index]);
        let xy = b.op(79, U2, &[position, position, 0, 1]);
        let limit = b.op(79, U2, &[bounds, bounds, 2, 3]);
        // Round workgroups up to 8x8 and mask lanes past the exclusive right and bottom edges.
        let compare = b.op(176, bool2, &[xy, limit]);
        let inside = b.op(155, BOOL, &[compare]);
        let write = b.id();
        let done = b.id();
        emit(&mut b.body, 247, &[done, 0]);
        emit(&mut b.body, 250, &[inside, write, done]);
        emit(&mut b.body, 248, &[write]);
        let image = b.op(61, STORAGE_2D, &[kernel.storage[0].id]);
        emit(&mut b.body, 99, &[image, xy, color]);
        emit(&mut b.body, 249, &[done]);
        emit(&mut b.body, 248, &[done]);
        Ok(kernel.finish())
    }
}

impl Builder {
    pub(super) fn dxil_thread_id(&mut self, op: u32, lane: u32) -> Result<u32> {
        let builtin = match op {
            93 => 28,
            94 => 26,
            95 => 27,
            96 => 29,
            _ => return Err("invalid DXIL thread identifier".into()),
        };
        if self.compute_group.is_none() || lane > 2 || op == 96 && lane != 0 {
            return Err("invalid DXIL thread component".into());
        }
        let slot = (op - 93) as usize;
        let (ptr, ty) = if op == 96 {
            (INSTANCE_PTR, UINT)
        } else {
            (THREAD_PTR, U3)
        };
        let mut id = self.inputs[slot];
        if id == 0 {
            id = self.id();
            self.inputs[slot] = id;
            emit(&mut self.annotations, 71, &[id, 11, builtin]);
            emit(&mut self.variables, 59, &[ptr, id, 1]);
        }
        let input = self.op(61, ty, &[id]);
        Ok(if op == 96 {
            input
        } else {
            self.op(81, UINT, &[input, lane])
        })
    }
}

#[test]
fn dxil_compute_ids_reject_other_stages_and_invalid_lanes() {
    let mut b = Kernel::new().b;
    for op in 93..=96 {
        assert!(b.dxil_thread_id(op, 0).is_err());
    }
    b.compute_group = Some([8, 4, 2]);
    for op in 93..=95 {
        assert!(b.dxil_thread_id(op, 3).is_err());
    }
    assert!(b.dxil_thread_id(96, 1).is_err());
    assert!(b.dxil_thread_id(97, 0).is_err());
    assert!(b.variables.is_empty());
}

fn resource_slot(kind: u32, args: &mut &[u32]) -> Result<u32> {
    if take(args)? != kind {
        return Err("invalid DXBC compute buffer declaration".into());
    }
    take(args)
}

fn element_size(args: &mut &[u32]) -> Result<u32> {
    let stride = take(args)?;
    if !(4..=2048).contains(&stride) || !stride.is_multiple_of(4) {
        return Err("invalid DXBC structured stride".into());
    }
    Ok(stride)
}

impl Kernel {
    fn new() -> Self {
        let mut b = Builder {
            bound: STORAGE_3D_PTR + 1,
            ..Default::default()
        };
        // Compute modules always declare the signed types.
        b.math.signed = SIGNED;
        // Array fetch coordinates share the existing three-component thread ID type.
        b.math.array_fetch = U3;
        Kernel {
            b,
            threads: [0; 3],
            label: LABEL,
            entry: vec![5, MAIN, 0x6e69616d, 0],
            storage: [Image::default(); CS_UAVS],
            images: Vec::new(),
            atomics: 0,
            texel_ptr: 0,
            formatless: false,
            loaded: 0,
            shared: [Shared::default(); 64],
            local_index: 0,
            shared_bytes: 0,
            scope: 0,
            semantics: 0,
            divergent_exit: false,
            varying: false,
            dead: false,
            exits: Vec::new(),
            merge_budget: 1 << 20,
            shading: None,
        }
    }

    fn declarations(&mut self, stream: &mut &[u32]) -> Result<()> {
        while let Some(&token) = stream.first() {
            if self.b.starts_constants(stream) {
                self.b.immediate_constants(stream)?;
                continue;
            }
            if !matches!(
                token & 2047,
                88..=90 | 95 | 104..=106 | 155..=162
            ) {
                break;
            }
            let (op, flags, _, mut args) = instruction(stream)?;
            match (op, flags) {
                (156, 3 | 5 | 0x23 | 0x25) => self.storage_image(flags, &mut args)?,
                (88, 3 | 5 | 8) | (89..=90, _) => self.b.declare(op, flags, &mut args)?,
                (95, 0) => self.thread_id(take(&mut args)?)?,
                (104, 0) if self.b.temps.is_empty() => {
                    let count = take(&mut args)?;
                    if !(1..=4096).contains(&count) {
                        return Err("DXBC compute temporary count".into());
                    }
                    self.b.temps.resize(count as usize, Register::default());
                }
                (105, 0) => {
                    // An invocation owns its array across branches and loop iterations.
                    self.b.general = true;
                    self.b.declare_indexed(&mut args)?;
                }
                (106, f) if f & !0x11 == 0 => {}
                (155, 0) if self.threads[0] == 0 => {
                    let [x, y, z] = [take(&mut args)?, take(&mut args)?, take(&mut args)?];
                    if !(1..=1024).contains(&x)
                        || !(1..=1024).contains(&y)
                        || !(1..=64).contains(&z)
                        || x * y * z > 1024
                    {
                        return Err("invalid DXBC thread group size".into());
                    }
                    self.threads = [x, y, z];
                }
                (159 | 160, 0) => self.group_array(op == 159, &mut args)?,
                (161 | 162, 0) => {
                    let slot = resource_slot(0x107000, &mut args)?;
                    let stride = if op == 162 {
                        element_size(&mut args)?
                    } else {
                        0
                    };
                    dxil::raw_buffer(&mut self.b, slot, stride)?;
                }
                // Global coherence asks for no more than Vulkan already gives a dispatch.
                (157 | 158, 0 | 0x20) => {
                    let slot = resource_slot(0x11e000, &mut args)?;
                    if slot as usize >= CS_UAVS || self.storage[slot as usize].id != 0 {
                        return Err("invalid or duplicate DXBC compute buffer".into());
                    }
                    let stride = if op == 158 {
                        element_size(&mut args)?
                    } else {
                        0
                    };
                    dxil::storage_block(&mut self.b, STAGE_SLOTS + slot, stride, true)?;
                }
                _ => {
                    return Err(format!(
                        "unsupported DXBC compute declaration {op}, flags {flags:#x}"
                    ));
                }
            }
            if !args.is_empty() {
                return Err("extra DXBC compute declaration operands".into());
            }
        }
        if self.threads[0] == 0 || self.b.bindings.iter().all(|b| b.number < STAGE_SLOTS) {
            return Err("DXBC compute requires a group size and output".into());
        }
        Ok(())
    }

    fn thread_id(&mut self, operand: u32) -> Result<()> {
        let kind = operand >> 12;
        let builtin = match kind {
            32 => 28, // GlobalInvocationId
            33 => 26, // WorkgroupId
            34 => 27, // LocalInvocationId
            36 => 29, // LocalInvocationIndex
            _ => return Err("unknown DXBC thread identifier".into()),
        };
        let b = &mut self.b;
        let index = kind as usize - 32;
        if b.thread_ids[index].value != 0 {
            return Err("duplicate DXBC thread identifier".into());
        }
        let (ptr, ty, written) = match (kind, operand & 0xfff) {
            (36, 0) => (INSTANCE_PTR, UINT, 1),
            (32..=34, bits) if bits & !0x70 == 2 && bits != 2 => {
                (THREAD_PTR, U3, (bits >> 4) as u8)
            }
            _ => return Err("invalid DXBC thread identifier declaration".into()),
        };
        let id = b.id();
        self.entry.push(id);
        emit(&mut b.annotations, 71, &[id, 11, builtin]);
        emit(&mut b.variables, 59, &[ptr, id, 1]);
        let input = b.op(61, ty, &[id]);
        let vec = if ty == U3 {
            b.op(80, BITS, &[input, ZERO])
        } else {
            self.local_index = input;
            b.op(80, BITS, &[input; 4])
        };
        b.thread_ids[index] = Register {
            value: b.op(124, VECTOR, &[vec]),
            written,
            uniform: if kind == 33 { written } else { 0 },
            local_index: if kind == 36 { written } else { 0 },
            ceiling: Ceiling::default(),
        };
        Ok(())
    }

    fn finish(self) -> ComputeShader {
        let mut b = self.b;
        let mut words = Vec::with_capacity(
            240 + self.entry.len()
                + b.annotations.len()
                + b.constants.len()
                + b.variables.len()
                + b.body.len(),
        );
        let version = if b.wave_caps == 0 { 0x10000 } else { 0x10300 };
        words.extend_from_slice(&[0x07230203, version, 0, b.bound, 0]);
        emit(&mut words, 17, &[1]);
        for capability in 61..=65 {
            if b.wave_caps & (1 << (capability - 61)) != 0 {
                emit(&mut words, 17, &[capability]);
            }
        }
        let rg32 = b
            .bindings
            .iter()
            .any(|b| b.number >= STAGE_SLOTS && b.layers == 1 && b.vectors == 2);
        if rg32 {
            emit(&mut words, 17, &[49]); // StorageImageExtendedFormats
        }
        if b.math.fetch != 0 {
            emit(&mut words, 17, &[50]);
        }
        if self.loaded & !self.atomics != 0 {
            emit(&mut words, 17, &[55]); // StorageImageReadWithoutFormat
        }
        if self.formatless {
            emit(&mut words, 17, &[56]); // StorageImageWriteWithoutFormat
        }
        #[cfg(any(test, all(feature = "ssbo-dxil", feature = "wave-dxil")))]
        if b.ssbo && b.wave_requested {
            let name = b"SPV_KHR_maximal_reconvergence\0\0\0";
            let extension: [u32; 8] = std::array::from_fn(|i| {
                u32::from_le_bytes(name[4 * i..4 * i + 4].try_into().unwrap())
            });
            emit(&mut words, 10, &extension);
        }
        if b.math.glsl {
            emit(
                &mut words,
                11,
                &[GLSL, 0x4c534c47, 0x6474732e, 0x3035342e, 0],
            );
        }
        emit(&mut words, 14, &[0, 1]);
        emit(&mut words, 15, &self.entry);
        let [x, y, z] = self.threads;
        emit(&mut words, 16, &[MAIN, 17, x, y, z]);
        #[cfg(any(test, all(feature = "ssbo-dxil", feature = "wave-dxil")))]
        if b.ssbo && b.wave_requested {
            emit(&mut words, 16, &[MAIN, 6023]); // MaximallyReconvergesKHR
        }
        words.extend(b.annotations);
        emit(&mut words, 19, &[VOID]);
        emit(&mut words, 22, &[FLOAT, 32]);
        emit(&mut words, 23, &[VECTOR, FLOAT, 4]);
        emit(&mut words, 33, &[FUNCTION, VOID]);
        b.math.masks = true;
        b.math.declare(&mut words, true, b.volumes | b.arrays != 0);
        resource_types(
            &mut words,
            false,
            b.arrays != 0,
            b.volumes != 0,
            b.comparison_samplers != 0,
        );
        emit(&mut words, 23, &[U2, UINT, 2]);
        emit(&mut words, 23, &[U3, UINT, 3]);
        emit(&mut words, 32, &[THREAD_PTR, 1, U3]);
        emit(&mut words, 32, &[INSTANCE_PTR, 1, UINT]);
        emit(&mut words, 21, &[SINT, 32, 1]);
        emit(&mut words, 23, &[SIGNED, SINT, 4]);
        emit(&mut words, 32, &[SHARED_PTR, 4, FLOAT]);
        let images = [
            (STORAGE_2D, STORAGE_2D_PTR, 1),
            (STORAGE_3D, STORAGE_3D_PTR, 2),
        ];
        for (ty, ptr, dimension) in images.into_iter().filter(|_| !self.formatless) {
            emit(&mut words, 25, &[ty, FLOAT, dimension, 0, 0, 0, 2, 4]);
            emit(&mut words, 32, &[ptr, 0, ty]);
        }
        if b.bindings
            .iter()
            .any(|b| b.number >= STAGE_SLOTS && b.layers == 1 && b.vectors == 1)
        {
            emit(&mut words, 25, &[STORAGE_R32, FLOAT, 1, 0, 0, 0, 2, 3]); // R32f
            emit(&mut words, 32, &[STORAGE_R32_PTR, 0, STORAGE_R32]);
        }
        if rg32 {
            emit(&mut words, 25, &[STORAGE_RG32, FLOAT, 1, 0, 0, 0, 2, 6]); // Rg32f
            emit(&mut words, 32, &[STORAGE_RG32_PTR, 0, STORAGE_RG32]);
        }
        words.extend(b.constants);
        words.extend(b.variables);
        emit(&mut words, 54, &[VOID, MAIN, 0, FUNCTION]);
        emit(&mut words, 248, &[LABEL]);
        words.extend(b.body);
        emit(&mut words, 253, &[]);
        emit(&mut words, 56, &[]);
        ComputeShader {
            words,
            bindings: b.bindings,
            threads: self.threads,
            partition: b.partition,
            sum_pitch: b.sum_pitch,
            scatter: b.scatter,
            linear: b.linear,
            window: b.window,
        }
    }
}
