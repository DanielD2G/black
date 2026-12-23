use std::collections::HashMap;

include!("dxbc/resources.rs");
include!("dxbc/storage.rs");
include!("dxbc/arithmetic.rs");
include!("dxbc/indexed.rs");
include!("dxbc/loops.rs");
include!("dxbc/float_search.rs");
include!("dxbc/branches.rs");

#[cfg(any(black_mac_vulkan, target_os = "android"))]
#[path = "dxbc/cache.rs"]
mod cache;

#[path = "dxbc/compute.rs"]
mod compute;
#[cfg(all(feature = "ssbo-dxil", feature = "wave-dxil"))]
#[allow(unused_imports)]
pub(crate) use compute::compile_maximal12;
#[cfg(test)]
#[allow(unused_imports)]
pub(crate) use compute::compile_ssbo_probe;
#[cfg(feature = "ssbo-dxil")]
pub(crate) use compute::compile_storage12_slots;
#[cfg(feature = "ssbo-dxil")]
#[allow(dead_code)]
pub(crate) fn compile_storage12(bytes: &[u8]) -> Result<ComputeShader> {
    compile_storage12_slots(bytes, &mut Vec::new())
}
pub(crate) use compute::{ComputeShader, compile_compute, compile_compute12};

#[path = "dxbc/dxil.rs"]
mod dxil;

#[path = "dxbc/prime.rs"]
pub(super) mod prime;

type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Stage {
    Vertex,
    Pixel,
}

#[derive(PartialEq, Eq)]
pub(super) struct Parameter {
    pub name: String,
    pub index: u32,
    pub register: u32,
    system: u32,
    component: u8,
    mask: u8,
}

const DEPTH_SLOT: usize = 16;
const OUTPUT_COUNT: usize = DEPTH_SLOT + 1;

impl Parameter {
    pub(super) fn accepts_vertex_format(&self, format: u32) -> bool {
        match self.component {
            1 => matches!(
                format,
                3 | 7 | 12 | 17 | 25 | 30 | 36 | 42 | 50 | 57 | 62
            ),
            2 => matches!(format, 4 | 8 | 14 | 18 | 32 | 38 | 43 | 52 | 59 | 64),
            3 => !matches!(
                format,
                3 | 4 | 7 | 8 | 12 | 14 | 17 | 18 | 25 | 30 | 32 | 36 | 38 | 42 | 43 | 50 | 52 | 57 | 59 | 62 | 64
            ),
            _ => false,
        }
    }

    fn unsupported_integer_input(&self) -> bool {
        self.integer_varying() && (self.component != 1 || !matches!(self.mask, 1 | 3))
    }

    fn integer_varying(&self) -> bool {
        self.system == 0 && self.component != 3
    }

    fn slot(&self) -> usize {
        // SV_Depth has no numbered output register.
        if self.system == 65 {
            DEPTH_SLOT
        } else {
            self.register as usize
        }
    }
}

// All bindings are physical Vulkan numbers, including the stage offset.
// Read a byte address from CBV[word], then a heap index from RAW[address + offset].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HeapBinding {
    pub number: u32,
    pub raw: u32,
    pub constant: u32,
    pub word: u32,
    pub offset: u32,
}

pub(super) struct Shader {
    pub inputs: Vec<Parameter>,
    pub vertex_id: bool,
    outputs: Vec<Parameter>,
    pub words: Vec<u32>,
    pub bindings: Vec<Binding>,
    pub registers: Vec<(u32, u32)>,
    locations: Vec<usize>,
}

impl Shader {
    pub fn color_masks12(&self) -> [u32; 8] {
        let mut masks = [0; 8];
        for p in &self.outputs {
            if matches!(p.system, 0 | 64) {
                masks[p.register as usize] = u32::from(p.mask);
            }
        }
        masks
    }

    pub fn writes_color(&self) -> bool {
        self.outputs.iter().any(|p| matches!(p.system, 0 | 64))
    }
    pub fn writes_layer(&self) -> bool {
        self.outputs.iter().any(|p| p.system == 4)
    }
    pub fn link(&mut self, vertex: &Shader) -> Result<()> {
        let mut inputs = 0u32;
        let mut outputs = 0u32;
        for (param, &patch) in self.inputs.iter().zip(&self.locations) {
            let source = vertex
                .outputs
                .iter()
                .find(|p| {
                    p.system == 0
                        && p.component == param.component
                        && p.name == param.name
                        && p.index == param.index
                        && param.mask & !p.mask == 0
                })
                .ok_or("unmatched DXBC varying")?;
            // A packed register must still map to exactly one Vulkan location.
            if inputs & (1 << param.register) != 0 {
                if self.words[patch] != source.register {
                    return Err("split DXBC varying register".into());
                }
            } else if outputs & (1 << source.register) != 0 {
                return Err("overlapping DXBC varying locations".into());
            }
            inputs |= 1 << param.register;
            outputs |= 1 << source.register;
            self.words[patch] = source.register;
        }
        Ok(())
    }
}

fn word(data: &[u8], index: usize) -> Result<u32> {
    let bytes = data.get(index..index + 4).ok_or("truncated DXBC field")?;
    Ok(u32::from_le_bytes(bytes.try_into().unwrap()))
}

enum Interface {
    VertexInput11,
    VertexInput12,
    PixelInput,
    PixelOutput,
    VertexOutput,
    Other,
}

fn signature(bytes: &[u8], extended: bool, role: Interface) -> Result<Vec<Parameter>> {
    let count = word(bytes, 0)? as usize;
    let stride = if extended { 32 } else { 24 };
    if count > 32 || word(bytes, 4)? != 8 || bytes.len() < 8 + count * stride {
        return Err("invalid DXBC signature".into());
    }
    let mut params = Vec::with_capacity(count);
    for i in 0..count {
        let start = 8 + stride * i;
        if extended && (word(bytes, start)? != 0 || word(bytes, start + 28)? != 0) {
            return Err("DXIL stream or minimum precision".into());
        }
        let base = start + if extended { 4 } else { 0 };
        let name = word(bytes, base)? as usize;
        let index = word(bytes, base + 4)?;
        let system = word(bytes, base + 8)?;
        let register = word(bytes, base + 16)?;
        // Legacy OSGN may identify SV_Depth only by its unnumbered scalar output and name.
        let system = if !extended
            && matches!(role, Interface::PixelOutput)
            && register == u32::MAX
            && system == 0
        {
            65
        } else {
            system
        };
        let vertex_id =
            matches!(role, Interface::VertexInput11 | Interface::VertexInput12) && system == 6;
        let front_face = !extended && matches!(role, Interface::PixelInput) && system == 9;
        let uint_system = vertex_id
            || front_face
            || !extended && matches!(system, 4 | 8)
            || matches!(role, Interface::VertexInput12) && system == 8;
        let ty = word(bytes, base + 12)?;
        let mask = bytes[base + 20];
        let packed = matches!(role, Interface::PixelInput | Interface::VertexOutput) && system == 0;
        let integer_varying = system == 0
            && ((!extended && matches!(ty, 1 | 2))
                || (matches!(role, Interface::VertexInput12) && matches!(ty, 1 | 2)));
        if name < 8 + count * stride
            || name >= bytes.len()
            || if system == 65 {
                !matches!(role, Interface::PixelOutput)
                    || register != u32::MAX
                    || index != 0
                    || mask != 1
                    || !extended && bytes[base + 21] & 1 != 0
            } else {
                register >= 16
            }
            || (!integer_varying && ty != if uint_system { 1 } else { 3 })
            || (uint_system && (index != 0 || bytes[base + 20] != 1))
            || (front_face && bytes[base + 21] > 1)
            || !(matches!(mask, 1 | 3 | 7 | 15)
                || packed && matches!(mask, 2 | 4 | 6 | 8 | 12 | 14))
        {
            return Err("invalid DXBC parameter type, register or mask".into());
        }
        let text = &bytes[name..bytes.len().min(name + 128)];
        let end = text
            .iter()
            .position(|&c| c == 0)
            .ok_or("unterminated DXBC semantic")?;
        if end == 0 || !text[..end].is_ascii() {
            return Err("invalid DXBC semantic".into());
        }
        if front_face && !text[..end].eq_ignore_ascii_case(b"SV_IsFrontFace") {
            return Err("invalid DXBC face semantic".into());
        }
        // In OSGN, a set ReadWriteMask bit means the component is never written.
        if !extended {
            let usage = bytes[base + 21];
            let unused = match role {
                Interface::PixelInput => usage == 0,
                Interface::VertexInput11 if system == 0 => usage == 0,
                Interface::VertexOutput if system == 0 => usage & mask == mask,
                _ => false,
            };
            if unused {
                continue;
            }
        }
        let name = std::str::from_utf8(&text[..end])
            .unwrap()
            .to_ascii_uppercase();
        if (system == 65) != (name == "SV_DEPTH") {
            return Err("DXBC invalid depth semantic".into());
        }
        if vertex_id != (name == "SV_VERTEXID")
            || (system == 4 && name != "SV_RENDERTARGETARRAYINDEX")
            || (system == 8 && name != "SV_INSTANCEID")
        {
            return Err("DXBC invalid integer semantic".into());
        }
        if params.iter().any(|p: &Parameter| {
            (p.name == name && p.index == index)
                || p.register == register
                    && (!packed || p.system != 0 || p.component != ty as u8 || p.mask & mask != 0)
        }) {
            return Err("duplicate DXBC parameter".into());
        }
        params.push(Parameter {
            name,
            index,
            system,
            register,
            component: ty as u8,
            mask,
        });
    }
    Ok(params)
}

struct Chunks<'a> {
    inputs: Option<&'a [u8]>,
    mask: u64,
    outputs: Option<&'a [u8]>,
    code: Option<&'a [u8]>,
    dxil: bool,
}

fn scan_chunks(bytes: &[u8]) -> Result<Chunks<'_>> {
    if bytes.len() > 1 << 20
        || bytes.get(..4) != Some(b"DXBC")
        || word(bytes, 20)? != 1
        || word(bytes, 24)? as usize != bytes.len()
    {
        return Err("invalid DXBC header".into());
    }
    let count = word(bytes, 28)? as usize;
    if count > 64 || bytes.len() < 32 + count * 4 {
        return Err("invalid DXBC chunk table".into());
    }
    let (mut inputs, mut outputs, mut code) = (None, None, None);
    let mut dxil = None;
    let mut features = None;
    let mut ranges = Vec::with_capacity(count);
    for i in 0..count {
        let begin = word(bytes, 32 + i * 4)? as usize;
        let len = word(bytes, begin + 4)? as usize;
        let end = begin + 8 + len;
        if begin < 32 + 4 * count
            || !begin.is_multiple_of(4)
            || end > bytes.len()
            || ranges.iter().any(|&(a, b)| begin < b && a < end)
        {
            return Err("invalid DXBC chunk bounds".into());
        }
        ranges.push((begin, end));
        let (dst, extended) = match &bytes[begin..begin + 4] {
            b"ISGN" => (&mut inputs, false),
            b"OSGN" => (&mut outputs, false),
            b"SHDR" | b"SHEX" => (&mut code, false),
            b"ISG1" => (&mut inputs, true),
            b"OSG1" => (&mut outputs, true),
            b"DXIL" => (&mut code, true),
            b"SFI0" => {
                if features.replace(&bytes[begin + 8..end]).is_some() {
                    return Err("duplicate shader features".into());
                }
                continue;
            }
            _ => continue,
        };
        if dxil.replace(extended).is_some_and(|prev| prev != extended) {
            return Err("mixed DXBC/DXIL chunks".into());
        }
        if dst.replace(&bytes[begin + 8..end]).is_some() {
            return Err("duplicate DXBC chunk".into());
        }
    }
    let dxil = dxil.unwrap_or(false);
    let mask = match features {
        Some(flags) if dxil => {
            u64::from_le_bytes(flags.try_into().map_err(|_| "invalid DXIL SFI0 length")?)
        }
        _ => 0,
    };
    Ok(Chunks {
        inputs,
        outputs,
        code,
        dxil,
        mask,
    })
}

#[cfg(any(target_os = "android", black_mac_vulkan))]
pub(super) fn vertex_inputs12(bytes: &[u8]) -> Result<(Vec<Parameter>, [bool; 2])> {
    let chunks = scan_chunks(bytes)?;
    let mut inputs = signature(
        chunks.inputs.ok_or("missing DXIL vertex input signature")?,
        chunks.dxil,
        Interface::VertexInput12,
    )?;
    // SV_VertexID and SV_InstanceID
    let ids = [6, 8].map(|system| inputs.iter().any(|p| p.system == system));
    inputs.retain(|p| p.system == 0);
    Ok((inputs, ids))
}

fn chunks(bytes: &[u8]) -> Result<Chunks<'_>> {
    checked_chunks(bytes, None)
}

fn checked_chunks(bytes: &[u8], heap_stage: Option<Stage>) -> Result<Chunks<'_>> {
    check_features(
        scan_chunks(bytes)?,
        heap_stage.map(|stage| u32::from(stage == Stage::Vertex)),
    )
}

fn check_features(data: Chunks<'_>, heap_stage: Option<u32>) -> Result<Chunks<'_>> {
    let mask = data.mask;
    let partition = cfg!(all(
        feature = "wave-dxil",
        feature = "guarded-dxil",
        feature = "ssbo-dxil"
    )) && mask == dxil::PARTITION
        && heap_stage == Some(5)
        && data.dxil
        && data
            .code
            .is_some_and(|code| word(code, 0).ok() == Some(0x50066));
    let wave = cfg!(feature = "wave-dxil")
        && heap_stage == Some(5)
        && mask & dxil::WAVE_OPS != 0
        && mask & !(dxil::WAVE_OPS | dxil::HEAP_FLAGS) == 0
        && data.dxil
        && data.code.is_some_and(|code| match word(code, 0) {
            Ok(0x50060..=0x50066) if mask == dxil::WAVE_OPS => true,
            Ok(0x50066) => mask & dxil::RESOURCE_HEAP != 0,
            _ => false,
        });
    let typed = cfg!(feature = "typed-dxil")
        && heap_stage == Some(5)
        && mask == dxil::TYPED_HEAP
        && data.dxil
        && data
            .code
            .is_some_and(|code| word(code, 0).ok() == Some(0x50066));
    if mask != 0
        && !typed
        && !wave
        && !partition
        && !(heap_stage == Some(5)
            && matches!(mask, dxil::RESOURCE_HEAP | dxil::HEAP_FLAGS)
            && data
                .code
                .is_some_and(|code| word(code, 0).ok() == Some(0x50066)))
        && !(heap_stage == Some(1)
            && matches!(mask, dxil::RESOURCE_HEAP | dxil::HEAP_FLAGS)
            && data.dxil
            && data
                .code
                .is_some_and(|code| word(code, 0).ok() == Some(0x10066)))
        && !(heap_stage == Some(0)
            && mask & !dxil::HEAP_FLAGS == 0
            && data
                .code
                .is_some_and(|code| word(code, 0).ok() == Some(0x66)))
    {
        let stage = match data
            .code
            .and_then(|code| word(code, 0).ok())
            .map(|v| v >> 16)
        {
            Some(0) => "ps",
            Some(1) => "vs",
            Some(2) => "gs",
            Some(3) => "hs",
            Some(4) => "ds",
            Some(5) => "cs",
            _ => "unknown",
        };
        return Err(format!(
            "unsupported DXIL feature flags stage={stage} mask={mask:#018x}"
        ));
    }
    Ok(data)
}

// Structural checks for rejected DXIL only. Compilation and replay always go through chunks.
pub(super) fn diagnostic_mask12(bytes: &[u8], stage: u32) -> Option<u64> {
    let data = scan_chunks(bytes).ok()?;
    if !data.dxil || (!matches!(stage, 3..=5) && (data.mask == 0 || !matches!(stage, 0 | 1))) {
        return None;
    }
    let code = data.code?;
    let version = word(code, 0).ok()?;
    let offset = 8 + word(code, 16).ok()? as usize;
    let size = word(code, 20).ok()? as usize;
    (version >> 16 == stage
        && version & 0xfff0 == 0x60
        && word(code, 4).ok()? as usize * 4 == code.len()
        && &code[8..12] == b"DXIL"
        && word(code, 12).ok()? == 0x100 + (version & 15)
        && offset >= 24
        && offset.is_multiple_of(4)
        && size >= 4
        && offset + size == code.len()
        && &code[offset..offset + 4] == b"BC\xc0\xde")
        .then_some(data.mask)
}

#[cfg(test)]
pub(super) fn diagnostic_blob12(stage: u32, mask: u64) -> [u8; 120] {
    let mut blob = [0u8; 120];
    blob[..4].copy_from_slice(b"DXBC");
    for (p, v) in [
        (20, 1u32),
        (24, 120),
        (28, 4),
        (32, 48),
        (36, 64),
        (40, 72),
        (44, 80),
        (52, 8),
        (84, 32),
        (88, stage << 16 | 0x60),
        (92, 8),
        (100, 0x100),
        (104, 16),
        (108, 8),
    ] {
        blob[p..p + 4].copy_from_slice(&v.to_le_bytes());
    }
    for (p, tag) in [(48, b"SFI0"), (64, b"ISG1"), (72, b"OSG1"), (80, b"DXIL")] {
        blob[p..p + 4].copy_from_slice(tag);
    }
    blob[56..64].copy_from_slice(&mask.to_le_bytes());
    blob[96..100].copy_from_slice(b"DXIL");
    blob[112..116].copy_from_slice(b"BC\xc0\xde");
    blob
}

#[test]
fn dxil_features_report_stage_and_full_mask_without_accepting_unsupported_shaders() {
    let mask = 0x8000_0000_0000_0012;
    for stage in [3, 4] {
        let patch = diagnostic_blob12(stage, 0);
        assert_eq!(diagnostic_mask12(&patch, stage), Some(0));
        assert_eq!(diagnostic_mask12(&patch, 7 - stage), None);
    }
    for (kind, stage) in [(0u32, "ps"), (1, "vs"), (5, "cs")] {
        let blob = diagnostic_blob12(kind, 0);
        assert_eq!(shader_stage(&blob), Some(kind));
        assert_eq!(diagnostic_mask12(&blob, kind), (kind == 5).then_some(0));
        let blob = diagnostic_blob12(kind, mask);
        assert_eq!(shader_stage(&blob), None);
        assert_eq!(diagnostic_mask12(&blob, kind), Some(mask));
        assert_eq!(diagnostic_mask12(&blob, kind ^ 1), None);
        assert_eq!(
            chunks(&blob).err().unwrap(),
            format!("unsupported DXIL feature flags stage={stage} mask=0x8000000000000012")
        );
    }
    for offset in [24, 36, 52, 80, 84, 88, 92, 96, 100, 104, 108, 112] {
        let mut blob = diagnostic_blob12(5, mask);
        blob[offset] ^= 128;
        assert_eq!(diagnostic_mask12(&blob, 5), None);
    }
    let mut blob = diagnostic_blob12(5, mask);
    blob[52] = 4;
    assert_eq!(chunks(&blob).err().unwrap(), "invalid DXIL SFI0 length");
}

#[test]
fn heap_flags_require_explicit_opt_in_and_graphics_model_6_6() {
    for (stage, model, mask, eligible) in [
        (0, 0x66, 0x2000000, true),
        (0, 0x66, 0x6000000, true),
        (0, 0x65, 0x6000000, false),
        (1, 0x66, 0x6000000, true),
        (1, 0x66, 0x2000000, true),
        (1, 0x65, 0x2000000, false),
        (1, 0x66, 0x4000000, false),
        (1, 0x66, 0x6004000, false),
        (5, 0x66, 0x6000000, false),
        (0, 0x66, 0x6004000, false),
        (0, 0x66, 0x2000800, false),
    ] {
        let mut blob = diagnostic_blob12(stage, mask);
        blob[88] = model;
        assert!(chunks(&blob).is_err());
        let graphics = if stage == 1 {
            Stage::Vertex
        } else {
            Stage::Pixel
        };
        assert_eq!(checked_chunks(&blob, Some(graphics)).is_ok(), eligible);
    }
}

struct Parts<'a> {
    inputs: &'a [u8],
    outputs: &'a [u8],
    code: &'a [u8],
    dxil: bool,
    mask: u64,
}

fn parts(bytes: &[u8]) -> Result<Parts<'_>> {
    checked_parts(bytes, None)
}

fn checked_parts(bytes: &[u8], heaps: Option<Stage>) -> Result<Parts<'_>> {
    as_parts(checked_chunks(bytes, heaps)?)
}

fn as_parts(data: Chunks<'_>) -> Result<Parts<'_>> {
    Ok(Parts {
        inputs: data.inputs.ok_or("missing DXBC ISGN")?,
        dxil: data.dxil,
        mask: data.mask,
        outputs: data.outputs.ok_or("missing DXBC OSGN")?,
        code: data.code.ok_or("missing DXBC code")?,
    })
}

pub(super) fn shader_stage(bytes: &[u8]) -> Option<u32> {
    let code = parts(bytes).ok()?.code;
    Some(word(code, 0).ok()? >> 16)
}

pub(super) fn shader_stage11(bytes: &[u8]) -> Option<u32> {
    let parts = parts(bytes).ok()?;
    let code = parts.code;
    if parts.dxil || code.len() < 12 || word(code, 4).ok()? as usize * 4 != code.len() {
        return None;
    }
    let header = word(code, 0).ok()?;
    match (header >> 16, header & 0xffff) {
        (stage @ (0 | 1), 0x40 | 0x41 | 0x50) => Some(stage),
        (5, 0x50) => Some(5),
        _ => None,
    }
}

pub(super) fn inputs(bytes: &[u8]) -> Result<Vec<Parameter>> {
    // CreateInputLayout accepts the standalone ISGN blob as well as a full shader.
    let parts = chunks(bytes)?;
    if parts.dxil {
        return Err("D3D11 requires DXBC".into());
    }
    let mut params = signature(
        parts.inputs.ok_or("missing DXBC ISGN")?,
        false,
        Interface::VertexInput11,
    )?;
    if params.iter().any(Parameter::unsupported_integer_input) {
        return Err("unsupported integer DXBC vertex input".into());
    }
    params.retain(|p| !matches!(p.system, 6 | 8));
    Ok(params)
}

fn emit(words: &mut Vec<u32>, opcode: u32, args: &[u32]) {
    words.push((((args.len() + 1) as u32) << 16) | opcode);
    words.extend_from_slice(args);
}

const VOID: u32 = 1;
const FLOAT: u32 = 2;
const VECTOR: u32 = 3;
const INPUT_PTR: u32 = 4;
const OUTPUT_PTR: u32 = 5;
const FUNCTION: u32 = 6;
const MAIN: u32 = 7;
const LABEL: u32 = 8;
const INSTANCE_PTR: u32 = ARRAY_PTR + 1;
const LAYER_PTR: u32 = INSTANCE_PTR + 1;

#[derive(Default)]
struct Builder {
    bound: u32,
    pixel: bool,
    may_discard: bool,
    d3d12: bool,
    lines: u128,
    cubes: u128,
    arrays: u128,
    volumes: u128,
    thread_ids: [Register; 5],
    resources: HashMap<u32, (u32, u32)>,
    dynamic_buffers: u16,
    // The device returns zero for a constant buffer read past the end.
    uniform_zero: bool,
    unroll: bool,
    comparison_samplers: u16,
    ms_textures: u128,
    uint_image: u32,
    uint_pointer: u32,
    last_uint_view: Option<(u32, u32, u32)>,
    last_element: Option<dxil::ElementAccess>,
    ms_image: u32,
    ms_pointer: u32,
    plain_samples: u128,
    depth_samples: u128,
    annotations: Vec<u32>,
    variables: Vec<u32>,
    bindings: Vec<Binding>,
    compute_group: Option<[u32; 3]>,
    heap_flags: u64,
    guarded_heap: bool,
    typed_read: bool,
    typed_loaded: bool,
    wave_requested: bool,
    quad_emitted: bool,
    quad_writer: bool,
    partition: bool,
    sum_pitch: Option<u32>,
    scatter: Option<[u32; 3]>,
    linear: Option<u32>,
    window: Option<[u32; 2]>,
    wave_caps: u32,
    heap_words: bool,
    #[cfg(any(test, feature = "ssbo-dxil"))]
    ssbo: bool,
    ssbo_srvs: bool,
    heap_store: bool,
    heaps: Vec<HeapBinding>,
    constants: Vec<u32>,
    body: Vec<u32>,
    literals: HashMap<[u32; 4], u32>,
    inputs: [u32; 16],
    input_masks: [u8; 16],
    varying_ids: [u32; 16],
    outputs: [u32; OUTPUT_COUNT],
    output_masks: [u8; OUTPUT_COUNT],
    written: [u8; OUTPUT_COUNT],
    temps: Vec<Register>,
    indexed: Vec<Indexed>,
    math: MathTypes,
}

fn take(data: &mut &[u32]) -> Result<u32> {
    let (&item, rest) = data.split_first().ok_or("truncated DXBC instruction")?;
    *data = rest;
    Ok(item)
}

fn target(src: &mut &[u32]) -> Result<(u32, usize, u8)> {
    let op = take(src)?;
    if op == 0xc001 {
        return Ok((2, DEPTH_SLOT, 1));
    }
    let mask = ((op >> 4) & 15) as u8;
    if op & !0xff0f0 != 0x100002 || mask == 0 {
        return Err("invalid DXBC destination".into());
    }
    let file = (op >> 12) & 255;
    let index = take(src)? as usize;
    if file == 2 && index >= DEPTH_SLOT {
        return Err("invalid numbered DXBC output".into());
    }
    Ok((file, index, mask))
}

impl Builder {
    fn integer_interface(
        &mut self,
        p: &Parameter,
        pointers: &mut [u32; 2],
        storage: u32,
    ) -> (u32, u32) {
        let signed = p.component == 2;
        let ty = self.integer_vector(signed);
        let ptr = &mut pointers[usize::from(signed)];
        if *ptr == 0 {
            *ptr = self.id();
            emit(&mut self.constants, 32, &[*ptr, storage, ty]);
        }
        (ty, *ptr)
    }

    fn id(&mut self) -> u32 {
        let id = self.bound;
        self.bound += 1;
        id
    }
    fn op(&mut self, code: u32, ty: u32, args: &[u32]) -> u32 {
        let id = self.id();
        self.body
            .extend_from_slice(&[(((args.len() + 3) as u32) << 16) | code, ty, id]);
        self.body.extend_from_slice(args);
        id
    }
    fn literal(&mut self, value: [u32; 4]) -> u32 {
        if let Some(&id) = self.literals.get(&value) {
            return id;
        }
        let mut ids = [0; 4];
        for (i, bits) in value.into_iter().enumerate() {
            if i > 0 && bits == value[0] {
                ids[i] = ids[0];
            } else {
                ids[i] = self.id();
                emit(&mut self.constants, 43, &[FLOAT, ids[i], bits]);
            }
        }
        let id = self.id();
        emit(
            &mut self.constants,
            44,
            &[VECTOR, id, ids[0], ids[1], ids[2], ids[3]],
        );
        self.literals.insert(value, id);
        id
    }
}

/// Whether the device keeps constant buffer reads in bounds, see `BLACK_UNIFORM_CHECK`.
fn uniform_zero() -> bool {
    #[cfg(any(black_mac_vulkan, target_os = "android"))]
    {
        unsafe extern "C" {
            fn black_uniform_zero() -> u32;
        }
        unsafe { black_uniform_zero() != 0 }
    }
    #[cfg(not(any(black_mac_vulkan, target_os = "android")))]
    false
}

/// Whether `BLACK_UNROLL11=1` asks the driver to unroll the shortest loops.
fn unroll() -> bool {
    static ASKED: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var("BLACK_UNROLL11").as_deref() == Ok("1"));
    *ASKED
}

pub(super) fn compile(bytes: &[u8], stage: Stage) -> Result<Shader> {
    translate(bytes, stage, false, None)
}

pub(super) fn compile12(bytes: &[u8], stage: Stage) -> Result<Shader> {
    compile12_with_heap(bytes, stage, None)
}

pub(super) fn compile12_with_heap<'a>(
    bytes: &[u8],
    stage: Stage,
    heaps: impl Into<Option<&'a mut Vec<HeapBinding>>>,
) -> Result<Shader> {
    translate(bytes, stage, true, heaps.into())
}

fn color_output(mask: u8) -> Result<(u32, usize)> {
    match mask {
        1 => Ok((FLOAT, 1)),
        3 => Ok((UV, 2)),
        7 => Ok((DIRECTION, 3)),
        15 => Ok((VECTOR, 4)),
        _ => Err("invalid DXIL render target mask".into()),
    }
}

fn translate(
    bytes: &[u8],
    stage: Stage,
    d3d12: bool,
    heaps: Option<&mut Vec<HeapBinding>>,
) -> Result<Shader> {
    let parts = checked_parts(bytes, heaps.is_some().then_some(stage))?;
    let (input, output) = match stage {
        Stage::Vertex if !d3d12 => (Interface::VertexInput11, Interface::VertexOutput),
        Stage::Vertex => (Interface::VertexInput12, Interface::VertexOutput),
        Stage::Pixel => (Interface::PixelInput, Interface::PixelOutput),
    };
    let mut inputs = signature(parts.inputs, parts.dxil, input)?;
    let outputs = signature(parts.outputs, parts.dxil, output)?;
    let code = parts.code;
    let version = word(code, 0)?;
    let model = version & 0xffff;
    let supported = if parts.dxil {
        d3d12 && (0x60..=0x66).contains(&model)
    } else {
        matches!(model, 0x40 | 0x41 | 0x50)
    };
    if !supported
        || version >> 16 != u32::from(stage == Stage::Vertex)
        || word(code, 4)? as usize * 4 != code.len()
        || code.len() > 256 << 10
    {
        return Err("DXBC shader stage or version".into());
    }
    let system_varying = !parts.dxil && stage == Stage::Vertex;
    if !parts.dxil
        && stage == Stage::Vertex
        && inputs.iter().any(|p| {
            if d3d12 {
                p.integer_varying()
            } else {
                p.unsupported_integer_input()
            }
        })
    {
        return Err("unsupported integer DXBC vertex input".into());
    }
    if stage == Stage::Pixel && outputs.iter().any(Parameter::integer_varying) {
        return Err("unsupported integer DXBC render target".into());
    }
    let layer = outputs.iter().any(|p| p.system == 4);
    let frag_coord = stage == Stage::Pixel;
    let depth = frag_coord && outputs.iter().any(|p| p.system == 65);
    if inputs.iter().any(|p| match p.system {
        0 => false,
        1 if frag_coord => p.name != "SV_POSITION" || p.index != 0 || p.mask != 15,
        6 | 8 if stage == Stage::Vertex => false,
        9 if frag_coord && !parts.dxil => false,
        _ => true,
    }) || (stage == Stage::Vertex
        && (outputs.iter().filter(|p| p.system == 1).count() != 1
            || outputs.iter().any(|p| {
                (p.system > 1 && !(system_varying && p.system == 4))
                    || p.system == 1 && p.mask != 15
            })))
        || (stage == Stage::Pixel
            && (outputs.is_empty() && !parts.dxil
                || outputs.len() > (if d3d12 { 8 } else { 4 }) + usize::from(depth)
                || outputs.iter().any(|p| match p.system {
                    0 | 64 => {
                        p.register >= if d3d12 { 8 } else { 4 }
                            || d3d12 && !parts.dxil && p.mask != 15
                            || p.name != "SV_TARGET"
                            || p.index != p.register
                    }
                    65 if depth => p.name != "SV_DEPTH",
                    _ => true,
                })))
    {
        return Err("unsupported DXBC system value".into());
    }
    // Only D3D11 binds exactly the declared vectors.
    let uniform_zero = !d3d12 && uniform_zero();
    let unroll = unroll();
    #[cfg(any(black_mac_vulkan, target_os = "android"))]
    let cached = if parts.dxil {
        None
    } else {
        let choices = u8::from(uniform_zero) << 7 | u8::from(unroll) << 6;
        let stage = u8::from(stage == Stage::Vertex) | choices;
        crate::dxil_spirv::cache::dxbc(bytes, stage, d3d12)
    };
    #[cfg(any(black_mac_vulkan, target_os = "android"))]
    if let Some(hit) = cached
        .as_ref()
        .and_then(|entry| cache::load(entry, &inputs))
    {
        let vertex_id = inputs.iter().any(|p| p.system == 6);
        inputs.retain(|p| p.system == 0);
        return Ok(Shader {
            inputs,
            outputs,
            vertex_id,
            registers: Vec::new(),
            words: hit.words,
            bindings: hit.bindings,
            locations: hit.locations,
        });
    }
    let parameters = inputs.len() + outputs.len();
    let mut b = Builder {
        bound: VOLUME_PTR + 1,
        pixel: stage == Stage::Pixel,
        heap_flags: parts.mask,
        d3d12,
        uniform_zero,
        unroll,
        annotations: Vec::with_capacity(4 * parameters),
        variables: Vec::with_capacity(4 * parameters),
        body: Vec::with_capacity(4 * parameters + if parts.dxil { 32 } else { code.len() / 4 }),
        ..Default::default()
    };
    let mut entry = Vec::with_capacity(4 + parameters);
    entry.extend_from_slice(&[if b.pixel { 4 } else { 0 }, MAIN, 0x6e69616d, 0]);
    let mut locations = Vec::with_capacity(inputs.len());
    let mut patches = [0; 16];
    let mut output_ids = [0; OUTPUT_COUNT];
    let mut integer_pointers = [0; 2];
    let depth_ptr = if depth { b.id() } else { 0 };
    let mut vertex_id = false;
    let mut index_input = false;
    for p in &inputs {
        if parts.dxil {
            b.input_masks[p.slot()] |= p.mask;
        }
        if b.inputs[p.slot()] != 0 {
            locations.push(patches[p.slot()]);
            continue;
        }
        let id = b.id();
        entry.push(id);
        if p.system == 9 {
            let ptr = b.id();
            b.math.condition = true;
            emit(&mut b.constants, 32, &[ptr, 1, BOOL]);
            emit(&mut b.annotations, 71, &[id, 11, 17]); // BuiltIn FrontFacing
            emit(&mut b.variables, 59, &[ptr, id, 1]);
            let front = b.op(61, BOOL, &[id]);
            let yes = b.uint(u32::MAX);
            let no = b.uint(0);
            let mask = b.op(169, UINT, &[front, yes, no]);
            let bits = b.op(124, FLOAT, &[mask]);
            b.inputs[p.slot()] = b.op(80, VECTOR, &[bits; 4]);
            continue;
        }
        if matches!(p.system, 6 | 8) {
            vertex_id |= p.system == 6;
            index_input = true;
            let builtin = if p.system == 6 { 42 } else { 43 }; // VertexIndex or InstanceIndex
            emit(&mut b.annotations, 71, &[id, 11, builtin]);
            emit(&mut b.variables, 59, &[INSTANCE_PTR, id, 1]);
            let index = b.op(61, UINT, &[id]);
            b.inputs[p.slot()] = if parts.dxil {
                index
            } else {
                // DXBC exposes the readable lanes when it declares the register.
                let bits = b.op(124, FLOAT, &[index]);
                b.op(80, VECTOR, &[bits; 4])
            };
            continue;
        }
        if p.system == 1 {
            emit(&mut b.annotations, 71, &[id, 11, 15]); // BuiltIn FragCoord
        } else {
            emit(&mut b.annotations, 71, &[id, 30, p.register]);
            if parts.dxil && b.pixel {
                b.varying_ids[p.slot()] = id;
            }
            patches[p.slot()] = b.annotations.len() - 1;
            locations.push(b.annotations.len() - 1);
        }
        let (ty, ptr) = if p.integer_varying() {
            if b.pixel {
                emit(&mut b.annotations, 71, &[id, 14]); // Flat
            }
            b.integer_interface(p, &mut integer_pointers, 1)
        } else {
            (VECTOR, INPUT_PTR)
        };
        emit(&mut b.variables, 59, &[ptr, id, 1]);
        let value = b.op(61, ty, &[id]);
        b.inputs[p.register as usize] = if ty == VECTOR || parts.dxil {
            value
        } else {
            b.op(124, VECTOR, &[value])
        };
    }
    // SPIR-V pointer types include the storage class, even for identical integer vectors.
    let mut integer_pointers = [0; 2];
    for p in &outputs {
        if parts.dxil {
            b.output_masks[p.slot()] |= p.mask;
        }
        if output_ids[p.slot()] != 0 {
            continue;
        }
        let id = b.id();
        entry.push(id);
        let (decoration, value, ptr) = match p.system {
            4 => (11, 9, LAYER_PTR),
            1 => (11, 0, OUTPUT_PTR),
            65 => (11, 22, depth_ptr), // BuiltIn FragDepth
            0 | 64 if b.pixel && parts.dxil && p.mask != 15 => {
                let (ty, _) = color_output(p.mask)?;
                b.math.dp2 |= ty == UV;
                b.math.dp3 |= ty == DIRECTION;
                let ptr = if depth && ty == FLOAT {
                    depth_ptr
                } else {
                    let ptr = b.id();
                    emit(&mut b.constants, 32, &[ptr, 3, ty]);
                    ptr
                };
                (30, p.register, ptr)
            }
            0 if p.integer_varying() => {
                emit(&mut b.annotations, 71, &[id, 14]);
                let (_, pointer) = b.integer_interface(p, &mut integer_pointers, 3);
                (30, p.register, pointer)
            }
            _ => (30, p.register, OUTPUT_PTR),
        };
        emit(&mut b.annotations, 71, &[id, decoration, value]);
        if parts.dxil && !b.pixel && p.system == 0 {
            b.varying_ids[p.slot()] = id;
        }
        output_ids[p.slot()] = id;
        emit(&mut b.variables, 59, &[ptr, id, 3]);
    }
    let registers = if parts.dxil {
        dxil::lower(&mut b, code, &inputs, &outputs)?
    } else {
        tokens(&mut b, stage, code, &inputs, &outputs)?;
        Vec::new()
    };
    for p in &outputs {
        let index = p.slot();
        let id = std::mem::take(&mut output_ids[index]);
        if id == 0 {
            continue;
        }
        let mut value = b.outputs[index];
        if value == 0 {
            return Err("unwritten DXBC output".into());
        }
        if p.integer_varying() {
            let ty = b.integer_vector(p.component == 2);
            value = b.op(124, ty, &[value]);
        } else if p.system == 65 && !parts.dxil {
            value = b.op(81, FLOAT, &[value, 0]);
        } else if p.system == 4 {
            let bits = b.op(81, FLOAT, &[value, 0]);
            value = b.op(124, UINT, &[bits]);
        } else if p.system == 1 {
            // D3D and a positive Vulkan viewport use opposite clip-space Y axes.
            let y = b.op(81, FLOAT, &[value, 1]);
            let neg = b.op(127, FLOAT, &[y]);
            value = b.op(82, VECTOR, &[neg, value, 1]);
        }
        emit(&mut b.body, 62, &[id, value]);
    }
    let mut words = Vec::with_capacity(
        64 + entry.len()
            + b.annotations.len()
            + b.constants.len()
            + b.variables.len()
            + b.body.len()
            + usize::from(!b.bindings.is_empty()) * 64
            + usize::from(b.math.masks) * 32,
    );
    words.extend_from_slice(&[0x07230203, 0x10000, 0, b.bound, 0]);
    emit(&mut words, 17, &[1]);
    if b.math.derivative_control {
        emit(&mut words, 17, &[51]); // DerivativeControl
    }
    if b.math.fetch != 0 {
        emit(&mut words, 17, &[50]); // ImageQuery
    }
    if layer {
        emit(&mut words, 17, &[5254]);
        let name = b"SPV_EXT_shader_viewport_index_layer\0";
        let extension: [u32; 9] =
            std::array::from_fn(|i| u32::from_le_bytes(name[4 * i..4 * i + 4].try_into().unwrap()));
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
    emit(&mut words, 15, &entry);
    if stage == Stage::Pixel {
        emit(&mut words, 16, &[MAIN, 7]);
        if depth {
            emit(&mut words, 16, &[MAIN, 12]); // DepthReplacing
        }
    }
    for offset in &mut locations {
        *offset += words.len()
    }
    words.extend(b.annotations);
    emit(&mut words, 19, &[VOID]);
    emit(&mut words, 22, &[FLOAT, 32]);
    emit(&mut words, 23, &[VECTOR, FLOAT, 4]);
    emit(&mut words, 32, &[INPUT_PTR, 1, VECTOR]);
    emit(&mut words, 32, &[OUTPUT_PTR, 3, VECTOR]);
    if depth {
        emit(&mut words, 32, &[depth_ptr, 3, FLOAT]);
    }
    emit(&mut words, 33, &[FUNCTION, VOID]);
    b.math.uint |= index_input || layer;
    b.math.declare(
        &mut words,
        !b.bindings.is_empty(),
        b.cubes | b.arrays | b.volumes != 0,
    );
    if index_input {
        emit(&mut words, 32, &[INSTANCE_PTR, 1, UINT]);
    }
    if inputs.len() != locations.len() {
        inputs.retain(|p| p.system == 0);
    }
    if layer {
        emit(&mut words, 32, &[LAYER_PTR, 3, UINT]);
    }
    if !b.bindings.is_empty() {
        resource_types(
            &mut words,
            b.cubes != 0,
            b.arrays != 0,
            b.volumes != 0,
            b.comparison_samplers != 0,
        );
    }
    words.extend(b.constants);
    words.extend(b.variables);
    emit(&mut words, 54, &[VOID, MAIN, 0, FUNCTION]);
    emit(&mut words, 248, &[LABEL]);
    words.extend(b.body);
    emit(&mut words, 253, &[]);
    emit(&mut words, 56, &[]);
    if let Some(entries) = heaps
        && !b.heaps.is_empty()
    {
        if entries.capacity() == 0 {
            *entries = b.heaps;
        } else {
            entries.extend(b.heaps);
        }
    }
    #[cfg(any(black_mac_vulkan, target_os = "android"))]
    if let Some(entry) = cached {
        cache::write(&entry, &b.bindings, &locations, &words);
    }
    Ok(Shader {
        inputs,
        vertex_id,
        outputs,
        words,
        bindings: b.bindings,
        registers,
        locations,
    })
}

type Instruction<'a> = (u32, u32, Option<u32>, &'a [u32]);

fn instruction<'a>(stream: &mut &'a [u32]) -> Result<Instruction<'a>> {
    let token = take(stream)?;
    let len = ((token >> 24) & 127) as usize;
    if len == 0 || len - 1 > stream.len() {
        return Err("invalid DXBC instruction length or control flow".into());
    }
    let (mut args, next) = stream.split_at(len - 1);
    *stream = next;
    let opcode = token & 2047;
    let control = (token >> 11) & 0x1fff;
    let mut dimension = None;
    if token >> 31 != 0 {
        if !matches!(opcode, 45 | 46 | 61 | 69 | 71..=74 | 109 | 126 | 165 | 167) {
            return Err("unsupported extended DXBC opcode".into());
        }
        let mut typed = false;
        loop {
            let ext = take(&mut args)?;
            match ext & 0x7fff_ffff {
                value
                    if value & 63 == 2
                        && dimension.is_none()
                        && (matches!(value >> 6, 2 | 3 | 5 | 6 | 8)
                            || (opcode == 167 && (value >> 6) & 31 == 12)
                            || (opcode == 165 && value >> 6 == 11)
                            || (opcode == 46 && value >> 6 == 4)) =>
                {
                    dimension = Some(value >> 6);
                }
                value
                    if value
                        == (if matches!(opcode, 165 | 167) {
                            0x6666
                        } else {
                            0x5555
                        } << 6
                            | 3)
                        && !typed =>
                {
                    typed = true
                }
                _ => return Err("unsupported DXBC sample extension".into()),
            }
            if ext >> 31 == 0 {
                break;
            }
        }
    }
    Ok((opcode, control, dimension, args))
}

fn tokens(
    b: &mut Builder,
    stage: Stage,
    code: &[u8],
    inputs: &[Parameter],
    outputs: &[Parameter],
) -> Result<()> {
    let tokens: Vec<u32> = code[8..]
        .as_chunks::<4>()
        .0
        .iter()
        .copied()
        .map(u32::from_le_bytes)
        .collect();
    let mut stream = tokens.as_slice();
    if stream.first() == Some(&0x1835) {
        b.immediate_constants(&mut stream)?;
    }
    let mut structured = code[0] == 0x50;
    let mut pixel_store = None;
    let mut declared_out = 0u32;
    let mut returned = false;
    let mut early_returns = 0;
    let mut branches: Vec<Selection> = Vec::new();
    let mut label = LABEL;
    let mut budget = 1usize << 18;
    let mut search_budget = 128;
    let mut setup = stream;
    while !stream.is_empty() {
        if returned {
            return Err("invalid DXBC instruction length or control flow".into());
        }
        let (opcode, control, dimension, mut args) = instruction(&mut stream)?;
        if !branches.is_empty()
            && (matches!(opcode, 88..=106 | 156 | 158 | 162)
                || opcode == 54 && args.first().is_some_and(|x| x & !0xf0 == 0x203002))
        {
            return Err("unsupported DXBC conditional declaration or indexed write".into());
        }
        match opcode {
            18 | 21 if branches.len() == early_returns => {
                return Err("unmatched DXBC else or endif".into());
            }
            18 | 21 | 31 => {
                label = b.selection(
                    (opcode, control),
                    &mut args,
                    &mut branches,
                    label,
                    &mut budget,
                )?;
            }
            88..=90 => b.declare(opcode, control, &mut args)?,
            156 if control == 3 && !b.d3d12 && b.pixel && code[0] == 0x50 => {
                let [0x11e000, slot @ 1..=7, 0x5555] = *args else {
                    return Err("unsupported DXBC pixel UAV".into());
                };
                if pixel_store.is_some()
                    || b.bindings.iter().any(|b| b.number >= 2 * STAGE_SLOTS)
                    || b.bindings.len() >= 32
                    || outputs.iter().any(|p| p.register >= slot)
                {
                    return Err("conflicting DXBC pixel UAV".into());
                }
                pixel_store = Some(b.pixel_storage(slot));
                args = &[];
            }
            158 if control == 0 && !b.d3d12 && b.pixel && code[0] == 0x50 => {
                let [0x11e000, slot @ 1..=7, stride @ 4..=2048] = *args else {
                    return Err("invalid DXBC structured UAV".into());
                };
                if pixel_store.is_some()
                    || !stride.is_multiple_of(4)
                    || outputs.iter().any(|p| p.register >= slot)
                {
                    return Err("conflicting or unaligned DXBC structured UAV".into());
                }
                dxil::storage_block(b, STAGE_SLOTS + slot, stride, true)?;
                args = &[];
            }
            168 | 173 | 180 if control == 0 && !b.d3d12 && b.pixel && code[0] == 0x50 => {
                label = b.pixel_memory(opcode, &mut args, declared_out, label, None)?;
            }
            164 if control == 0 => {
                let (slot, id, ty) = pixel_store.ok_or("missing DXBC pixel UAV")?;
                if target(&mut args)? != (30, slot as usize, 15) {
                    return Err("invalid DXBC pixel store".into());
                }
                let coord = b.typed_operand(&mut args, true)?.read(3)?;
                let data = b.source(&mut args, 15)?;
                let bits = b.op(124, BITS, &[coord]);
                let xy = [0, 1].map(|lane| b.op(81, UINT, &[bits, lane]));
                let image = b.op(61, ty, &[id]);
                label = b.store_bounded(image, b.math.fetch, xy, data);
            }
            162 if control == 0 && !b.d3d12 && structured => {
                let [0x107000, slot, stride @ 4..=2048] = *args else {
                    return Err("invalid DXBC structured buffer".into());
                };
                if !stride.is_multiple_of(4) {
                    return Err("invalid DXBC structured stride".into());
                }
                dxil::raw_buffer(b, slot, stride)?;
                args = &[];
            }
            167 if control == 0 && !b.d3d12 => {
                if b.pixel
                    && code[0] == 0x50
                    && args.len() >= 2
                    && args[args.len() - 2] & !0xff0 == 0x11e006
                {
                    label = b.pixel_memory(opcode, &mut args, declared_out, label, dimension)?;
                } else {
                    b.structured_load(&mut args, declared_out, dimension)?;
                }
            }
            106 if !b.d3d12 && stage == Stage::Vertex && control & !0x11 == 8 => {
                structured = true;
            }
            95 | 96 | 98..=101 | 103 => {
                let (file, reg, lanes) = target(&mut args)?;
                let input = matches!(opcode, 95 | 96 | 98..=100);
                let list = if input { inputs } else { outputs };
                let p = list
                    .iter()
                    .find(|p| p.slot() == reg && lanes & !p.mask == 0)
                    .ok_or("undeclared DXBC interface")?;
                if (!input && lanes != p.mask)
                    || file != if input { 1 } else { 2 }
                    || (matches!(opcode, 95 | 96) && stage != Stage::Vertex)
                    || (opcode == 96) != matches!(p.system, 6 | 8)
                    || (matches!(opcode, 98..=100) && stage != Stage::Pixel)
                    || (opcode == 99) != (input && p.system == 9)
                    || (opcode == 100) != (input && p.system == 1)
                    || control
                        != match opcode {
                            98 if p.integer_varying() => 1,
                            98 => 2,
                            99 => 1,
                            100 => 4,
                            _ => 0,
                        }
                    || (opcode == 103) != (!input && matches!(p.system, 1 | 4))
                    || (matches!(opcode, 96 | 99 | 100 | 103) && take(&mut args)? != p.system)
                {
                    return Err("DXBC declaration mismatch".into());
                }
                let mask = if input {
                    &mut b.input_masks[reg]
                } else {
                    declared_out |= 1 << reg;
                    &mut b.output_masks[reg]
                };
                if *mask & lanes != 0 {
                    return Err("duplicate DXBC declaration".into());
                }
                *mask |= lanes;
            }
            104 if control == 0 && b.temps.is_empty() => {
                let count = take(&mut args)?;
                if !(1..=4096).contains(&count) {
                    return Err("DXBC temporary count".into());
                }
                b.temps.resize(count as usize, Register::default());
            }
            105 if control == 0 => b.declare_indexed(&mut args)?,
            54 if control == 0 && args.first().is_some_and(|x| x & !0xf0 == 0x203002) => {
                b.indexed_literal(&mut args)?;
            }
            11 | 12 | 122..=125 if stage == Stage::Pixel && matches!(control, 0 | 4) => {
                b.arithmetic(opcode, &mut args, declared_out, control == 4, dimension)?;
            }
            13 if stage == Stage::Pixel && matches!(control, 0 | 128) => {
                label = b.discard(&mut args, control != 0)?;
            }
            32 | 33 | 35..=37 | 39 | 40 | 42 | 43 | 79 | 80 | 83..=85 | 140 if control == 0 => {
                b.integer_math(opcode, &mut args, declared_out)?
            }
            78 if control == 0 && !b.d3d12 => b.paired(opcode, &mut args, declared_out)?,
            38 | 77 if control == 0 => b.paired(opcode, &mut args, declared_out)?,
            109 | 126 if control == 0 && stage == Stage::Pixel && !b.d3d12 && code[0] == 0x50 => {
                b.arithmetic(opcode, &mut args, declared_out, false, dimension)?;
            }
            46 if stage == Stage::Pixel && !b.d3d12 && control == 0 => {
                let dest = target(&mut args)?;
                let value = b.fetch_ms11(&mut args, dimension)?;
                b.write(dest, value, declared_out)?;
            }
            61 if matches!(control, 0 | 2) => {
                b.resinfo_2d(&mut args, declared_out, control == 2, dimension)?;
            }
            48 if control == 0
                && args.is_empty()
                && stage == Stage::Pixel
                && !b.d3d12
                && matches!(instruction(&mut &stream[..])?, (49, 0, _, _)) =>
            {
                label = b.float_search(setup, &mut stream, &mut search_budget)?;
            }
            48 if control == 0 && args.is_empty() => {
                label = b.counted_loop(&mut stream, 0, branches.len(), &mut budget)?
            }
            76 if control == 0 && branches.is_empty() && !b.d3d12 => {
                b.return_switch(&mut args, &mut stream, declared_out)?;
                returned = true;
            }
            // Refactoring and skip-optimization flags require no extra shader capabilities.
            106 if control & !0x11 == 0 => {}
            62 if control == 0 && branches.len() == early_returns => {
                while let Some(branch) = branches.pop() {
                    label = b.end_selection(branch, label);
                }
                returned = true;
            }
            62 if control == 0 && branches.len() == early_returns + 1 => {
                // A top-level IF ending in RET, ENDIF runs the rest of main as its ELSE.
                if !matches!(instruction(&mut stream)?, (21, 0, None, [])) {
                    return Err("expected DXBC endif after return".into());
                }
                label = b.otherwise(branches.last_mut().unwrap(), label)?;
                early_returns += 1;
            }
            0..=1
            | 14..=17
            | 24..=30
            | 41
            | 45
            | 47
            | 49..=52
            | 54..=57
            | 59..=60
            | 64..=69
            | 71..=75
            | 86..=87
            | 129
                if matches!(control, 0 | 4) =>
            {
                b.arithmetic(opcode, &mut args, declared_out, control == 4, dimension)?;
            }
            _ => {
                return Err(format!(
                    "unsupported DXBC opcode {opcode}, flags {control:#x}"
                ));
            }
        }
        if opcode != 54 || control != 0 {
            setup = stream;
        }
        if !args.is_empty() {
            return Err("extra DXBC operands".into());
        }
        if b.body.len() > 1 << 20 {
            return Err("excessive DXBC program size".into());
        }
    }
    if !returned {
        return Err("DXBC missing return".into());
    }
    if inputs
        .iter()
        .any(|p| p.system == 9 && b.input_masks[p.slot()] != 1)
    {
        return Err("missing DXBC face declaration".into());
    }
    if outputs
        .iter()
        .any(|p| b.written[p.slot()] & p.mask != p.mask)
    {
        return Err("unwritten DXBC output components".into());
    }
    Ok(())
}

#[cfg(test)]
#[path = "dxbc/integer_tests.rs"]
mod integer_tests;
