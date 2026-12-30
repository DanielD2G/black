use super::dxbc::{self, Parameter, Shader, Stage};
use super::geometry::{Geometry, Index, STREAMS, Stream};
use super::*;
use crate::hash::Numbers;

#[path = "prepared.rs"]
mod prepared;

#[derive(Clone, PartialEq)]
#[repr(C)]
pub(in crate::win) struct Attribute {
    pub(in crate::win) location: u32,
    pub(in crate::win) offset: u32,
    pub(in crate::win) format: u32,
    pub(in crate::win) slot: u32,
    pub(in crate::win) rate: u32,
}

impl Attribute {
    pub(in crate::win) fn end(&self) -> u32 {
        self.offset + Self::width(self.format).unwrap_or(16)
    }

    #[cfg(all(test, black_mac_vulkan))]
    pub(in crate::win) fn replay(location: u32, format: u32, offset: u32) -> Self {
        Self {
            location,
            format,
            offset,
            slot: 0,
            rate: 0,
        }
    }

    pub(in crate::win) fn width(format: u32) -> Option<u32> {
        match format {
            2..=4 => Some(16),
            6..=8 => Some(12),
            10..=14 | 16..=18 => Some(8),
            24..=26 | 28 | 30..=32 | 34..=38 | 41..=43 => Some(4),
            49..=52 | 54 | 56..=59 => Some(2),
            61..=64 => Some(1),
            _ => None,
        }
    }

    #[cfg(feature = "lab")]
    pub(in crate::win) fn wire(&self) -> Result<[u32; 3]> {
        if self.slot != 0 || self.rate != 0 {
            return Err("unsupported D3D12 display input stream".into());
        }
        Ok([self.location, self.offset, self.format])
    }
}

unsafe extern "C" {
    fn black_gpu_bgra_vertex12(gpu: *mut c_void) -> u32;
    fn black_gpu_draw_parameters12(gpu: *const c_void) -> i32;
    pub(super) fn black_gpu_input_rate(gpu: *mut c_void, rate: u32) -> i32;
    pub(super) fn black_gpu_layer_output(gpu: *mut c_void) -> i32;
    pub(super) fn black_gpu_retire11(gpu: *mut c_void, program: u32);
    fn black_gpu_prime_wanted11(gpu: *const c_void) -> u32;
    fn black_gpu_program11(
        gpu: *mut c_void,
        program: u32,
        flags: u32,
        cost: u32,
        first_cost: u32,
        split: *const u32,
        size: usize,
        alone: *const u32,
        alone_size: usize,
    ) -> i32;
    fn black_gpu_recipe11(
        gpu: *mut c_void,
        program: u32,
        hash: u64,
        operands: *const [u32; 3],
        count: u32,
    ) -> i32;
    fn black_gpu_faded11(
        gpu: *mut c_void,
        program: u32,
        by: *const dxbc::prime::recipe::faded::Faded,
        count: u32,
    ) -> i32;
    pub(super) fn black_gpu_pipeline(
        gpu: *mut c_void,
        vs: *const u32,
        vs_size: usize,
        ps: *const u32,
        ps_size: usize,
        attributes: *const Attribute,
        count: u32,
        streams: *const Stream,
        bindings: *const dxbc::Binding,
        binding_count: u32,
        program: u32,
        blend: *const u32,
        raster: *const u32,
        stencil_ops: u32,
        patch: *const patch::Patch,
    ) -> i32;
    pub(super) fn black_gpu_draw(
        gpu: *mut c_void,
        viewport: *const f32,
        streams: *const Stream,
        first: u32,
        count: u32,
        index: *const Index,
        instances: u32,
        instance_start: u32,
        factors: *const u32,
        scissor: *const u32,
        stencil_masks_ref: u32,
    ) -> i32;
}

pub(super) struct DrawRange {
    pub(super) first: u32,
    pub(super) count: u32,
    pub(super) base: Option<i32>,
    pub(super) instances: u32,
    pub(super) instance_start: u32,
}

struct Input {
    parameters: Vec<Parameter>,
    attributes: Vec<Attribute>,
}

enum Part {
    Vertex(Shader, patch::Source),
    Pixel(Shader, patch::Source),
    Control(patch::Source),
    Hull(patch::Source),
    Domain(patch::Source),
    Layout(Input),
    Compute(u32, dxbc::ComputeShader),
}

impl Part {
    fn kind(&self) -> usize {
        match self {
            Self::Vertex(..) | Self::Control(_) => VS,
            Self::Hull(_) => HS,
            Self::Domain(_) => DS,
            Self::Pixel(..) => PS,
            Self::Layout(_) => LAYOUT,
            Self::Compute(..) => CS,
        }
    }
}

struct Child {
    refs: u32,
    part: Part,
}

impl Child {
    fn retain(&mut self) -> Result<u64> {
        self.refs = self
            .refs
            .checked_add(1)
            .ok_or("D3D11 shader reference overflow")?;
        Ok(self.refs as u64)
    }
}

#[derive(Default)]
pub(super) struct Drawing {
    batch: Vec<NativeDraw>,
    #[cfg(feature = "lab")]
    pub(super) remote: Option<Box<lab::Client>>,
    objects: Numbers<u64, Child>,
    programs: retire::Programs,
    analyses: prepared::Analyses,
    serial: u32,
    bindings: Vec<dxbc::Binding>,
    bound: [u64; 5],
    compute: u64,
    viewport: Option<[f32; 6]>,
    topology: Topology,
    pub(super) render_target: bool,
    compiled: bool,
    vertex_id_streams: Option<u16>,
    /// The formats of the color views, and the format and sample count of the depth view, zero without one.
    pub(super) output: (u64, u32),
    /// The read-only flags of the bound depth view.
    pub(super) depth_read: u32,
    pipeline_output: (u64, u32),
    blend_targets: blend::Targets,
    #[cfg(feature = "lab")]
    scissor: Option<[u32; 4]>,
    raster: state::Raster,
    stencil: [u32; 2],
    #[cfg(feature = "lab")]
    blend_factors: [u32; 4],
    rejected: Option<Box<ShaderBatch>>,
}

/// What the vertices form, as the program sets it, and the class that the pipelines know.
#[derive(Clone, Copy, Default)]
struct Topology {
    set: u32,
    class: Option<u32>,
}

impl Topology {
    fn new(set: u32) -> Option<Self> {
        let class = match set {
            2 => Some(1),
            3 => Some(3),
            4 => Some(0),
            5 => Some(2),
            33..=64 => Some(0),
            // Points and adjacency.
            0 | 1 | 10..=13 => None,
            _ => return None,
        };
        Some(Self { set, class })
    }
}

const VS: usize = 0;
const PS: usize = 1;
const LAYOUT: usize = 2;
const HS: usize = 3;
const DS: usize = 4;
const CS: usize = 5;

struct ShaderBatch {
    file: std::fs::File,
    shaders: Vec<Box<[u8]>>,
    bytes: usize,
    attempts: u32,
}

impl ShaderBatch {
    const MAX_BYTES: usize = 128 << 10;
    const MAX_SHADERS: usize = 16;
    const MAX_ATTEMPTS: u32 = 32;

    fn open(dir: &std::path::Path) -> std::io::Result<Self> {
        use std::os::unix::fs::OpenOptionsExt;
        let file = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(dir.join("rejected.batch"))?;
        Ok(Self {
            file,
            shaders: Vec::new(),
            bytes: 0,
            attempts: 0,
        })
    }

    fn record(&mut self, code: &[u8]) -> bool {
        use std::io::Write;
        if self.attempts == Self::MAX_ATTEMPTS
            || self.shaders.len() == Self::MAX_SHADERS
            || self.bytes == Self::MAX_BYTES
        {
            return false;
        }
        self.attempts += 1;
        if self.shaders.iter().any(|s| s.as_ref() == code) {
            return true;
        }
        if code.len() > Self::MAX_BYTES - self.bytes {
            return false;
        }
        if self.file.write_all(code).is_err() {
            // A short last record would invalidate the entire concatenated stream.
            let _ = self.file.set_len(self.bytes as u64);
            self.attempts = Self::MAX_ATTEMPTS;
            return false;
        }
        self.shaders.push(code.into());
        self.bytes += code.len();
        true
    }
}

impl Drawing {
    #[cold]
    fn rejected11(&mut self, code: &[u8], stage: u32, reason: String) -> Result<()> {
        if std::env::var_os("BLACK_SHADER_BATCH").as_deref() == Some(std::ffi::OsStr::new("1"))
            && let Some(dir) = std::env::var_os("BLACK_SHADER_FAILURE_DIR")
            && !dir.is_empty()
            && code.len() <= ShaderBatch::MAX_BYTES
            && dxbc::shader_stage11(code) == Some(stage)
        {
            if self.rejected.is_none() {
                self.rejected = ShaderBatch::open(std::path::Path::new(&dir))
                    .ok()
                    .map(Box::new);
            }
            if let Some(batch) = self.rejected.as_mut()
                && batch.record(code)
            {
                let detail = reason.lines().next().unwrap_or_default();
                eprintln!(
                    "compat shader11 batch rejected stage={stage} unique={} attempts={} bytes={} reason={detail:.120}",
                    batch.shaders.len(),
                    batch.attempts,
                    batch.bytes
                );
                return Ok(());
            }
        }
        save_rejection("rejected.dxbc", &[(code, stage)]);
        let digest = <sha1::Sha1 as sha1::Digest>::digest(code);
        let name: String = digest[..6].iter().map(|b| format!("{b:02x}")).collect();
        Err(format!("{reason} (shader {name})"))
    }
}

struct Diagnostics12 {
    file: std::fs::File,
    keys: Vec<((u32, u64), [u8; 32])>,
    bytes: usize,
    compute_mask: Option<u64>,
}

impl Diagnostics12 {
    const MAX_BYTES: usize = 256 << 10;
    const MAX_KEYS: usize = 16;

    fn open(dir: &std::path::Path) -> std::io::Result<Self> {
        let compute_mask = std::env::var_os("BLACK_CS_MASK12")
            .map(|v| {
                v.to_str()
                    .and_then(|s| u64::from_str_radix(s, 16).ok())
                    .ok_or(std::io::ErrorKind::InvalidInput)
            })
            .transpose()?;
        Self::open_filtered(dir, compute_mask)
    }

    fn open_filtered(dir: &std::path::Path, compute_mask: Option<u64>) -> std::io::Result<Self> {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let parent = dir.symlink_metadata()?;
        if !parent.is_dir() || parent.permissions().mode() & 0o077 != 0 {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
        Ok(Self {
            file: std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(dir.join("diagnostics12.batch"))?,
            keys: Vec::new(),
            bytes: 0,
            compute_mask,
        })
    }

    fn record(&mut self, code: &[u8], key: (u32, u64)) -> bool {
        use sha2::{Digest, Sha256};
        use std::io::Write;
        if self.keys.len() == Self::MAX_KEYS || code.len() + 32 > Self::MAX_BYTES - self.bytes {
            return false;
        }
        let capacity = if let Some(mask) = self.compute_mask {
            if key != (5, mask) {
                return false;
            }
            Self::MAX_KEYS
        } else if matches!(key, (5, 0 | 0x06000000)) {
            4
        } else {
            1
        };
        if self.keys.iter().filter(|(k, _)| *k == key).count() >= capacity {
            return false;
        }
        let digest = Sha256::digest(code).into();
        if self.keys.contains(&(key, digest)) {
            return false;
        }
        // A SHA-256 prefix protects each complete container before it leaves the runtime.
        if self
            .file
            .write_all(&digest)
            .and_then(|()| self.file.write_all(code))
            .is_err()
        {
            let _ = self.file.set_len(self.bytes as u64);
            self.bytes = Self::MAX_BYTES;
            return false;
        }
        self.keys.push((key, digest));
        self.bytes += 32 + code.len();
        true
    }
}

impl Program {
    #[cold]
    pub(in crate::win) fn diagnostic12(code: &[u8], stage: u32) {
        use std::sync::Mutex;
        static BATCH: Mutex<Option<Diagnostics12>> = Mutex::new(None);
        if code.len() + 32 > Diagnostics12::MAX_BYTES
            || std::env::var_os("BLACK_SHADER_BATCH").as_deref() != Some(std::ffi::OsStr::new("1"))
        {
            return;
        }
        let Some(dir) = std::env::var_os("BLACK_SHADER_FAILURE_DIR").filter(|d| !d.is_empty())
        else {
            return;
        };
        let Some(mask) = dxbc::diagnostic_mask12(code, stage) else {
            return;
        };
        if stage != 5
            && std::env::var_os("BLACK_CS_ONLY").as_deref() == Some(std::ffi::OsStr::new("1"))
        {
            return;
        }
        let Ok(mut slot) = BATCH.lock() else { return };
        if slot.is_none() {
            *slot = Diagnostics12::open(std::path::Path::new(&dir)).ok();
        }
        if let Some(batch) = slot.as_mut()
            && batch.record(code, (stage, mask))
        {
            eprintln!(
                "compat shader12 diagnostic stage={stage} mask={mask:#018x} count={} bytes={}",
                batch.keys.len(),
                batch.bytes
            );
        }
    }
}

#[cold]
fn failed_pair12(vertex: &[u8], pixel: &[u8]) {
    Program::diagnostic12(vertex, 1);
    Program::diagnostic12(pixel, 0);
    save_rejection("rejected.pair", &[(vertex, 1), (pixel, 0)]);
}

#[cold]
fn save_rejection(name: &str, shaders: &[(&[u8], u32)]) {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    let Some(dir) = std::env::var_os("BLACK_SHADER_FAILURE_DIR") else {
        return;
    };
    for &(shader, stage) in shaders {
        if dxbc::shader_stage(shader) != Some(stage) {
            return;
        }
    }
    let path = std::path::Path::new(&dir).join(name);
    let Ok(mut file) = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(&path)
    else {
        return;
    };
    for &(shader, _) in shaders {
        if file.write_all(shader).is_err() {
            let _ = std::fs::remove_file(path);
            return;
        }
    }
    if shaders.len() == 1 {
        eprintln!("compat shader11 saved");
    }
}

fn bytes(img: &dyn d3d12::Guest, ptr: u64, len: u64) -> Result<&[u8]> {
    if len == 0 || len > 1 << 20 {
        return Err("invalid DXBC byte length".into());
    }
    img.bytes(ptr, len as usize)
}

fn layout(
    img: &dyn d3d12::Guest,
    ptr: u64,
    count: usize,
    inputs: &[Parameter],
    raw: *mut c_void,
    dxil: bool,
) -> Result<Vec<Attribute>> {
    let mut attrs = Vec::with_capacity(inputs.len());
    img.bytes(ptr, count * 32)?;
    let mut streams = [(0u32, None); STREAMS];
    let mut bound = 0u32;
    for i in 0..count {
        let elem = ptr + i as u64 * 32;
        let name = img.string(img.read64(elem)?)?;
        let [index, format, slot, offset, rate, step] = d3d12::words(img, elem + 8)?;
        let (next, previous_rate) = streams
            .get_mut(slot as usize)
            .ok_or("D3D input stream index")?;
        let size = Attribute::width(if dxil && format == 87 { 28 } else { format })
            .ok_or_else(|| format!("unsupported D3D input format {format}"))?;
        let offset = if offset == u32::MAX {
            (*next).next_multiple_of(size.min(4))
        } else {
            offset
        };
        if !matches!((rate, step), (0, 0) | (1, _))
            || previous_rate.is_some_and(|r| r != (rate, step))
            || offset > 2048 - size
            || !offset.is_multiple_of(size.min(4))
        {
            return Err(format!(
                "unsupported D3D input element slot={slot} format={format} offset={offset} rate={rate} step={step} previous_rate={previous_rate:?}"
            ));
        }
        // Even an unused element advances D3D11_APPEND_ALIGNED_ELEMENT in its own stream.
        *previous_rate = Some((rate, step));
        *next = offset + size;
        let Some(param) = inputs
            .iter()
            .find(|p| p.index == index && p.name.eq_ignore_ascii_case(&name))
        else {
            continue;
        };
        // A u32 draw can never reach instance UINT_MAX, so its divisor also represents step zero.
        let rate = if rate == 0 {
            0
        } else if step == 0 {
            u32::MAX
        } else {
            step
        };
        if rate > 1 && unsafe { black_gpu_input_rate(raw, rate) } == 0 {
            return Err(format!(
                "unsupported D3D instance divisor slot={slot} step={step}"
            ));
        }
        if !param.accepts_vertex_format(format) {
            return Err("incompatible D3D vertex input type".into());
        }
        let bit = 1u32
            .checked_shl(param.register)
            .ok_or("invalid D3D input register")?;
        if bound & bit != 0 {
            return Err("duplicate D3D input element".into());
        }
        bound |= bit;
        attrs.push(Attribute {
            location: param.register,
            offset,
            format,
            slot,
            rate,
        });
    }
    if attrs.len() != inputs.len() {
        let missing = inputs
            .iter()
            .find(|p| bound & (1u32 << p.register) == 0)
            .ok_or("D3D input semantic mismatch")?;
        return Err(format!(
            "D3D input semantic mismatch: missing {}{}",
            missing.name, missing.index
        ));
    }
    Ok(attrs)
}

#[derive(PartialEq)]
pub(in crate::win) struct Program {
    pub vertex: Vec<u32>,
    pub pixel: Vec<u32>,
    pub writes_color: bool,
    pub color_masks: [u32; 8],
    pub attributes: Vec<Attribute>,
    pub vertex_id_streams: Option<u16>,
    /// The vertex shader reads SV_InstanceID, which excludes the start instance.
    pub instance_id: bool,
    pub flip_viewport: bool,
    pub bindings: Vec<Binding>,
}

#[derive(Default)]
pub(crate) struct Registers12 {
    pub slots: Vec<(u32, u32)>,
    pub heaps: Vec<dxbc::HeapBinding>,
}

impl Program {
    pub fn dxil_layout(
        img: &dyn d3d12::Guest,
        vs: &[u8],
        elements: u64,
        count: u32,
        raw: *mut c_void,
    ) -> Result<(Vec<Attribute>, bool, u32)> {
        let (inputs, [vertex_id, instance_id]) = dxbc::vertex_inputs12(vs)?;
        // The converted shader subtracts the base vertex of the draw.
        if vertex_id && unsafe { black_gpu_draw_parameters12(raw) } == 0 {
            return Err("D3D12 vertex IDs need the base vertex of the draw".into());
        }
        if count > 32 {
            return Err("D3D12 input layout too large".into());
        }
        let mut attrs = if count == 0 && inputs.is_empty() {
            Vec::new()
        } else {
            layout(img, elements, count as usize, &inputs, raw, true)?
        };
        let mut swizzle = 0;
        for a in attrs.iter_mut().filter(|a| a.format == 87) {
            match unsafe { black_gpu_bgra_vertex12(raw) } {
                87 => (),
                28 => {
                    a.format = 28;
                    swizzle |= 1 << a.location;
                }
                _ => return Err("D3D12 BGRA vertex format unavailable".into()),
            }
        }
        Ok((attrs, instance_id, swizzle))
    }

    #[cfg(all(feature = "lab", feature = "apk"))]
    pub fn lab_compile12(raw: *mut c_void, vs: &[u8], ps: &[u8], layout: &[u8]) -> Result<Self> {
        let vertex = dxbc::compile12_with_heap(vs, Stage::Vertex, &mut Vec::new())?;
        // Heap indices were resolved to ordinary bindings before recording the display packet.
        let pixel = if ps.is_empty() {
            None
        } else {
            Some(dxbc::compile12_with_heap(
                ps,
                Stage::Pixel,
                &mut Vec::new(),
            )?)
        };
        if vertex.words.len() > 32768 || pixel.as_ref().is_some_and(|p| p.words.len() > 32768) {
            return Err("unsupported D3D12 display shader".into());
        }
        let attributes = Self::display_attributes(&vertex.inputs, layout)?;
        Self::linked12(raw, vertex, pixel, attributes)
    }

    #[cfg(all(feature = "lab", feature = "apk"))]
    pub fn display_dxil_layout(vs: &[u8], layout: &[u8]) -> Result<Vec<Attribute>> {
        let (inputs, _) = dxbc::vertex_inputs12(vs)?;
        Self::display_attributes(&inputs, layout)
    }

    #[cfg(all(feature = "lab", feature = "apk"))]
    fn display_attributes(inputs: &[dxbc::Parameter], layout: &[u8]) -> Result<Vec<Attribute>> {
        if layout.len() != inputs.len() * 12 || inputs.len() > 32 {
            return Err("unsupported D3D12 display shader".into());
        }
        let mut attributes = Vec::with_capacity(inputs.len());
        for entry in layout.as_chunks::<12>().0 {
            let [location, offset, format] = [0, 4, 8].map(|i| lab::word(entry, i));
            if !inputs
                .iter()
                .any(|p| p.register == location && p.accepts_vertex_format(format))
                || attributes
                    .iter()
                    .any(|a: &Attribute| a.location == location)
                || Attribute::width(format).is_none_or(|width| {
                    !offset.is_multiple_of(width.min(4)) || offset > 2048 - width
                })
            {
                return Err("invalid D3D12 display input layout".into());
            }
            attributes.push(Attribute {
                location,
                offset,
                format,
                slot: 0,
                rate: 0,
            });
        }
        Ok(attributes)
    }

    pub fn compile(
        img: &dyn d3d12::Guest,
        vs: u64,
        ps: Option<u64>,
        (elements, count, patches): (u64, u32, bool),
        raw: *mut c_void,
        registers: &mut Registers12,
    ) -> Result<Self> {
        let shader = |ptr: u64| bytes(img, img.read64(ptr)?, img.read64(ptr + 8)?);
        let vs = shader(vs)?;
        let ps = ps.map(shader).transpose()?;
        let vertex = dxbc::compile12_with_heap(vs, Stage::Vertex, &mut registers.heaps).map_err(
            |reason| {
                let Some(ps) = ps else {
                    Self::diagnostic12(vs, 1);
                    return format!("vertex shader: {reason}");
                };
                failed_pair12(vs, ps);
                if std::env::var_os("BLACK_LOG").is_some()
                    && let Err(pixel) = dxbc::compile12(ps, Stage::Pixel)
                {
                    return format!("vertex shader: {reason} | pixel shader: {pixel}");
                }
                format!("vertex shader: {reason}")
            },
        )?;
        let pixel = ps
            .map(|ps| {
                dxbc::compile12_with_heap(ps, Stage::Pixel, &mut registers.heaps).map_err(
                    |reason| {
                        failed_pair12(vs, ps);
                        format!("pixel shader: {reason}")
                    },
                )
            })
            .transpose()?;
        if patches
            && (vertex.writes_layer() || pixel.as_ref().is_some_and(|p| !p.inputs.is_empty()))
        {
            return Err("D3D12 patch requires position-only stage links".into());
        }
        if count > 32 || count as usize != vertex.inputs.len() {
            return Err("D3D12 input layout does not match the vertex shader".into());
        }
        let attributes = if count == 0 {
            Vec::new()
        } else {
            layout(img, elements, count as usize, &vertex.inputs, raw, false)?
        };
        if !vertex.registers.is_empty() || pixel.as_ref().is_some_and(|p| !p.registers.is_empty()) {
            let registers = &mut registers.slots;
            registers
                .reserve(vertex.bindings.len() + pixel.as_ref().map_or(0, |p| p.bindings.len()));
            for stage in std::iter::once(&vertex).chain(pixel.as_ref()) {
                if stage.registers.is_empty() {
                    registers.extend(stage.bindings.iter().map(|b| (b.number, 0)));
                } else {
                    registers.extend_from_slice(&stage.registers);
                }
            }
        }
        Self::linked12(raw, vertex, pixel, attributes)
    }

    fn linked12(
        raw: *mut c_void,
        mut vertex: Shader,
        mut pixel: Option<Shader>,
        attributes: Vec<Attribute>,
    ) -> Result<Self> {
        if vertex.writes_layer() && unsafe { black_gpu_layer_output(raw) } == 0 {
            return Err("D3D12 layered rendering unsupported".into());
        }
        if let Some(pixel) = &mut pixel {
            pixel.link_graphics(&mut vertex)?;
        }
        let mut bindings = vertex.bindings;
        let color_masks = pixel.as_ref().map_or([0; 8], Shader::color_masks12);
        let writes_color = pixel.as_ref().is_some_and(Shader::writes_color);
        let words = if let Some(pixel) = pixel {
            bindings.extend(pixel.bindings);
            pixel.words
        } else {
            Vec::new()
        };
        if bindings.iter().any(|b| {
            let slot = b.number % STAGE_SLOTS;
            slot < SAMPLER_BASE
                && b.layers != 1
                && b.layers != u32::MAX - 1
                && b.layers != Binding::TEXTURE1D
                && b.layers != Binding::RAW
        }) {
            return Err("unsupported D3D12 texture dimension".into());
        }
        let vertex_id_streams = vertex.vertex_id.then(|| {
            attributes
                .iter()
                .filter(|a| a.rate == 0)
                .fold(0u16, |mask, a| mask | 1 << a.slot)
        });
        // OpDecorate BuiltIn InstanceIndex.
        let instance_id = vertex
            .words
            .windows(4)
            .any(|w| w[0] == (4 << 16 | 71) && w[2..] == [11, 43]);
        Ok(Self {
            instance_id,
            vertex: vertex.words,
            pixel: words,
            writes_color,
            color_masks,
            attributes,
            vertex_id_streams,
            flip_viewport: false,
            bindings,
        })
    }
}

impl Drawing {
    pub(super) fn live(&self) -> bool {
        !self.objects.is_empty()
    }

    fn parts(
        objects: &mut Numbers<u64, Child>,
        bound: [u64; 5],
    ) -> Result<(&mut Shader, Option<&mut Shader>, &Input)> {
        let [
            Some(Child {
                part: Part::Vertex(vs, _),
                ..
            }),
            pixel,
            layout,
        ] = objects.get_disjoint_mut([&bound[VS], &bound[PS], &bound[LAYOUT]])
        else {
            return Err("D3D11 missing pipeline object".into());
        };
        let ps = match pixel {
            Some(Child {
                part: Part::Pixel(ps, _),
                ..
            }) => Some(ps),
            None if bound[PS] == 0 => None,
            _ => return Err("D3D11 missing pipeline object".into()),
        };
        static EMPTY: Input = Input {
            parameters: Vec::new(),
            attributes: Vec::new(),
        };
        let input = if vs.inputs.is_empty() {
            &EMPTY
        } else if let Some(Child {
            part: Part::Layout(input),
            ..
        }) = layout
        {
            input
        } else {
            return Err("unsupported D3D11 draw without an input layout".into());
        };
        Ok((vs, ps, input))
    }
    pub(super) fn set_viewport(
        &mut self,
        count: u32,
        address: u64,
        img: &dyn d3d12::Guest,
    ) -> Result<()> {
        if count == 0 {
            self.viewport = None;
            return Ok(());
        }
        let vp = d3d12::words::<6>(img, address)?.map(f32::from_bits);
        let [x, y, w, h, near, far] = vp;
        if !vp.iter().all(|v| v.is_finite())
            || x < 0.
            || y < 0.
            || w < 0.
            || h < 0.
            || x + w > 4096.
            || y + h > 4096.
            || near < 0.
            || far > 1.
            || near > far
        {
            return Err(format!("D3D11 viewport bounds {vp:?}"));
        }
        self.viewport = Some(vp);
        Ok(())
    }

    /// Direct3D accepts a draw without a vertex shader, a primitive or an output, and draws nothing.
    #[cold]
    fn skipped(&self, material: &material::Material) -> Result<()> {
        let output = self.render_target || self.output.1 != 0;
        if self.bound[VS] == 0 || self.topology.set == 0 {
            return Ok(());
        }
        let cause = if self.topology.class.is_none() && output {
            format!("unsupported D3D11 primitive topology {}", self.topology.set)
        } else if !output && self.bound[PS] != 0 && material.pixel_uavs11() {
            "unsupported D3D11 draw that only writes unordered views".into()
        } else {
            return Ok(());
        };
        imports::skip("D3D11 draw", cause)
    }

    fn patch_pipeline(
        &mut self,
        raw: *mut c_void,
        geometry: &Geometry,
        material: &mut material::Material,
        targets: blend::Targets,
        raster: state::Raster,
        stencil: u32,
    ) -> Result<()> {
        let part = |kind: usize| self.objects.get(&self.bound[kind]).map(|c| &c.part);
        let (
            Some(Part::Control(vertex) | Part::Vertex(_, vertex)),
            Some(Part::Hull(hull)),
            Some(Part::Domain(domain)),
        ) = (part(VS), part(HS), part(DS))
        else {
            return Err("missing D3D11 patch shader".into());
        };
        let (pixel, masks) = match part(PS) {
            Some(Part::Pixel(shader, source)) => (Some(source), shader.color_masks12()),
            None if self.bound[PS] == 0 => (None, [0; 8]),
            _ => return Err("missing D3D11 patch pixel shader".into()),
        };
        let patch = patch::pipeline(vertex, hull, domain, pixel, self.topology.set - 32)?;
        let (inputs, vertex_id) = vertex.inputs()?;
        let attrs = match part(LAYOUT) {
            _ if inputs.is_empty() => &[][..],
            Some(Part::Layout(input)) if input.parameters == inputs => input.attributes.as_slice(),
            _ => return Err("D3D11 patch input layout mismatch".into()),
        };
        let vs = vertex.module(1)?;
        let ps = pixel.map(|p| p.module(0)).transpose()?;
        let words = ps.map_or(&[][..], |p| p.words.as_slice());
        if !self.compiled {
            self.vertex_id_streams = vertex_id.then(|| {
                attrs
                    .iter()
                    .filter(|a| a.rate == 0)
                    .fold(0u16, |mask, a| mask | 1 << a.slot)
            });
            self.bindings.clear();
            material.invalidate_bindings();
            for module in [vs, hull.module(3)?, domain.module(4)?]
                .into_iter()
                .chain(ps)
            {
                self.bindings.extend_from_slice(&module.bindings);
            }
        }
        let (program, _) = self.programs.get_or_create(self.bound, || {
            self.serial = self.serial.checked_add(1).ok_or("D3D11 program overflow")?;
            Ok(self.serial)
        })?;
        let targets = blend::Blend::masked(targets, &masks);
        check(
            unsafe {
                black_gpu_pipeline(
                    raw,
                    vs.words.as_ptr(),
                    vs.words.len() * 4,
                    words.as_ptr(),
                    words.len() * 4,
                    attrs.as_ptr(),
                    attrs.len() as u32,
                    geometry.streams.as_ptr(),
                    self.bindings.as_ptr(),
                    self.bindings.len() as u32,
                    program,
                    targets.as_flattened().as_ptr(),
                    raster.as_ptr(),
                    stencil,
                    &patch,
                )
            },
            "patch pipeline",
        )
    }

    fn draw(
        &mut self,
        (raw, img, batch): (*mut c_void, &dyn d3d12::Guest, bool),
        range: DrawRange,
        material: &mut material::Material,
        geometry: &mut Geometry,
        blend: &blend::Blend,
        state: &state::States,
    ) -> Result<()> {
        let DrawRange {
            first: _,
            count,
            base,
            instances,
            instance_start,
        } = range;
        if count == 0 || instances == 0 {
            return Ok(());
        }
        if u64::from(count) * u64::from(instances) > 1 << 26
            || instance_start.checked_add(instances - 1).is_none()
        {
            return Err("D3D11 draw exceeds execution limits".into());
        }
        geometry.ready(base.is_some())?;
        let Some(mut viewport) = self.viewport else {
            return Ok(());
        };
        if viewport[2] == 0. || viewport[3] == 0. {
            return Ok(());
        }
        let depth_only = self.output.0 == u64::MAX && self.output.1 != 0;
        let Some(lines) = self.topology.class else {
            return self.skipped(material);
        };
        if !(self.render_target || depth_only)
            || self.bound[VS] == 0
            || self.bound[PS] == 0 && self.output.1 == 0
        {
            return self.skipped(material);
        }
        let patches = self.topology.set >= 33;
        if (self.bound[HS] != 0) != patches || (self.bound[DS] != 0) != patches {
            return Err("D3D11 topology and patch stages disagree".into());
        }
        if patches {
            // The final domain shader preserves Direct3D clip coordinates.
            viewport[1] += viewport[3];
            viewport[3] = -viewport[3];
        }
        let mut raster = state.render()?;
        raster[7] = lines;
        let scissor = state.scissor();
        if let Some([left, top, right, bottom]) = scissor
            && (right <= left || bottom <= top)
        {
            return Ok(());
        }
        let mut stencil = if self.output.1 != 0 {
            state.stencil()
        } else {
            [0; 2]
        };
        // A read-only view drops the writes that the state still asks for.
        if self.depth_read & 1 != 0 {
            raster[2] &= !16;
        }
        if self.depth_read & 2 != 0 {
            stencil[1] &= !0xff00;
        } else if self.depth_read != 0 && stencil[0] & 0x1f_f1ff != 0 && stencil[1] & 0xff00 != 0 {
            return Err("D3D11 stencil writes with read-only depth".into());
        }
        #[cfg(feature = "lab")]
        if let Some(client) = self.remote.as_mut()
            && self.stencil != stencil
        {
            client.record(lab::STENCIL, &stencil, &[])?;
            self.stencil = stencil;
        }
        #[cfg(feature = "lab")]
        if let Some(client) = self.remote.as_mut()
            && self.scissor != scissor
        {
            client.record(lab::SCISSOR, scissor.as_slice().as_flattened(), &[])?;
            self.scissor = scissor;
        }
        #[cfg(feature = "lab")]
        if let Some(client) = self.remote.as_mut()
            && self.raster != raster
        {
            if raster[3..] != [0; 5] {
                return Err("D3D11 depth bias, clamp, lines or strips on the display lab".into());
            }
            client.record(lab::RASTER, &raster[..3], &[])?;
            self.raster = raster;
        }
        let (targets, factors) = blend.render();
        #[cfg(feature = "lab")]
        if let Some(client) = self.remote.as_mut()
            && (self.blend_targets != targets || self.blend_factors != factors)
        {
            let count = material.color_count();
            if targets[1..count].iter().any(|t| *t != targets[0]) {
                return Err("independent D3D11 color blending on the display lab".into());
            }
            let mut args = [0; 12];
            args[..8].copy_from_slice(&targets[0]);
            args[8..].copy_from_slice(&factors);
            client.record(lab::BLEND, &args, &[])?;
            self.blend_factors = factors;
            self.blend_targets = targets;
        }
        if !self.compiled
            || geometry.strides_dirty
            || self.raster != raster
            || self.stencil[0] != stencil[0]
            || self.blend_targets != targets
            || self.output != self.pipeline_output
        {
            if patches {
                self.patch_pipeline(raw, geometry, material, targets, raster, stencil[0])?;
            } else {
                let (vs, mut ps, input) = Self::parts(&mut self.objects, self.bound)?;
                #[cfg(feature = "lab")]
                if ps.is_none() && self.remote.is_some() {
                    return Err("D3D11 draw without a pixel shader on the display lab".into());
                }
                if input.parameters != vs.inputs {
                    return Err("unsupported D3D11 input layout of another vertex shader".into());
                }
                if !self.compiled {
                    self.vertex_id_streams = vs.vertex_id.then(|| {
                        input
                            .attributes
                            .iter()
                            .filter(|a| a.rate == 0)
                            .fold(0u16, |mask, a| mask | 1 << a.slot)
                    });
                    if let Some(ps) = &mut ps {
                        ps.link11(vs)?;
                    }
                    self.bindings.clear();
                    material.invalidate_bindings();
                    self.bindings.extend_from_slice(&vs.bindings);
                    if let Some(ps) = &ps {
                        self.bindings.extend_from_slice(&ps.bindings);
                    }
                }
                let (program, fresh) = self.programs.get_or_create(self.bound, || {
                    self.serial = self.serial.checked_add(1).ok_or("D3D11 program overflow")?;
                    #[cfg(feature = "lab")]
                    if let Some(client) = self.remote.as_mut() {
                        client.program(
                            self.serial,
                            [self.bound[VS], self.bound[PS], self.bound[LAYOUT]],
                            &input.attributes,
                        )?;
                    }
                    Ok(self.serial)
                })?;
                #[cfg(feature = "lab")]
                if let Some(client) = self.remote.as_mut() {
                    client.select(program);
                }
                #[cfg(feature = "lab")]
                let local = self.remote.is_none();
                #[cfg(not(feature = "lab"))]
                let local = true;
                if local {
                    if fresh
                        && let Some(ps) = &mut ps
                        && unsafe { black_gpu_prime_wanted11(raw) } != 0
                    {
                        let prepared = self.analyses.prepare(vs, ps);
                        let study = &prepared.study;
                        check(
                            unsafe {
                                black_gpu_program11(
                                    raw,
                                    program,
                                    study.flags,
                                    study.cost,
                                    study.first_cost,
                                    study.split.as_ptr(),
                                    study.split.len() * 4,
                                    study.alone.as_ptr(),
                                    study.alone.len() * 4,
                                )
                            },
                            "shader study",
                        )?;
                        for (hash, operands) in &prepared.recipes {
                            let count = operands.len() as u32;
                            let of = operands.as_ptr();
                            check(
                                unsafe { black_gpu_recipe11(raw, program, *hash, of, count) },
                                "shader recipe",
                            )?;
                        }
                        let faded = &prepared.faded;
                        let count = faded.len() as u32;
                        check(
                            unsafe { black_gpu_faded11(raw, program, faded.as_ptr(), count) },
                            "faded draws",
                        )?;
                    }
                    let (words, masks) = match &ps {
                        Some(ps) => (ps.words.as_slice(), ps.color_masks12()),
                        None => (&[][..], [0; 8]),
                    };
                    let targets = blend::Blend::masked(targets, &masks);
                    check(
                        unsafe {
                            black_gpu_pipeline(
                                raw,
                                vs.words.as_ptr(),
                                vs.words.len() * 4,
                                words.as_ptr(),
                                words.len() * 4,
                                input.attributes.as_ptr(),
                                input.attributes.len() as u32,
                                geometry.streams.as_ptr(),
                                self.bindings.as_ptr(),
                                self.bindings.len() as u32,
                                program,
                                targets.as_flattened().as_ptr(),
                                raster.as_ptr(),
                                stencil[0],
                                std::ptr::null(),
                            )
                        },
                        "graphics pipeline",
                    )?;
                }
            }
            self.pipeline_output = self.output;
            self.raster = raster;
            self.stencil = stencil;
            self.blend_targets = targets;
            self.compiled = true;
            geometry.strides_dirty = false;
        }
        let mut range = range;
        let mut shifted;
        let mut streams = &geometry.streams;
        if let Some(mut slots) = self.vertex_id_streams {
            let start = match range.base.as_mut() {
                Some(base) => std::mem::take(base) as i64,
                None => i64::from(std::mem::take(&mut range.first)),
            };
            if slots != 0 && start != 0 {
                let start = u32::try_from(start)
                    .map_err(|_| "negative D3D11 vertex base with SV_VertexID")?;
                shifted = *streams;
                while slots != 0 {
                    let stream = &mut shifted[slots.trailing_zeros() as usize];
                    stream.offset = stream
                        .stride
                        .checked_mul(start)
                        .and_then(|n| stream.offset.checked_add(n))
                        .ok_or("D3D11 vertex stream offset overflow")?;
                    slots &= slots - 1;
                }
                streams = &shifted;
            }
        }
        material.prepare_buffers(
            raw,
            img,
            &self.bindings,
            #[cfg(feature = "lab")]
            self.remote.as_deref_mut(),
        )?;
        #[cfg(feature = "lab")]
        if let Some(client) = self.remote.as_mut() {
            return client.draw(
                viewport,
                (streams, geometry.index),
                &self.bindings,
                material,
                range,
            );
        }
        material.bind(raw, &self.bindings)?;
        let index = range.base.map(|base| Index {
            base,
            ..geometry.index
        });
        let command = NativeDraw {
            viewport,
            streams: *streams,
            first: range.first,
            count,
            index,
            instances,
            instance_start,
            factors,
            scissor,
            stencil: stencil[1],
        };
        if batch {
            self.batch.push(command);
            Ok(())
        } else {
            command.execute(raw)
        }
    }
}

// Only consecutive draws can share a batch. A state change, readback,
// resource release, or DXGI call must first retire the previous commands.
// At this point all stack arguments and vertex/index views have been copied.
struct NativeDraw {
    viewport: [f32; 6],
    streams: [Stream; STREAMS],
    first: u32,
    count: u32,
    index: Option<Index>,
    instances: u32,
    instance_start: u32,
    factors: [u32; 4],
    scissor: Option<[u32; 4]>,
    stencil: u32,
}

impl NativeDraw {
    fn execute(&self, raw: *mut c_void) -> Result<()> {
        check_draw(unsafe {
            black_gpu_draw(
                raw,
                self.viewport.as_ptr(),
                self.streams.as_ptr(),
                self.first,
                self.count,
                self.index
                    .as_ref()
                    .map_or(std::ptr::null(), std::ptr::from_ref),
                self.instances,
                self.instance_start,
                self.factors.as_ptr(),
                self.scissor
                    .as_ref()
                    .map_or(std::ptr::null(), |r| r.as_ptr()),
                self.stencil,
            )
        })
    }
}

impl Graphics {
    pub(super) fn context_inner11(
        &mut self,
        method: Method,
        cpu: &Cpu,
        img: &dyn d3d12::Guest,
        parallel: bool,
    ) -> Result<u64> {
        let [this, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        if this == 0 || self.raw.is_null() {
            return Err("missing D3D11 object".into());
        }
        if this != self.context {
            return Err(format!(
                "unsupported D3D11 call {method:?} or invalid arguments"
            ));
        }
        let sp = cpu.gpr[4];
        let g = &mut *self;
        if g.submitted
            && matches!(
                method,
                Method::Draw
                    | Method::DrawIndexed
                    | Method::DrawInstanced
                    | Method::DrawIndexedInstanced
                    | Method::Dispatch
            )
        {
            g.resume(false)?;
        }
        let draw = &mut g.draw;
        match method {
            Method::CSSetShader if d as u32 == 0 => self.bind_draw11(CS, b)?,
            Method::Dispatch => {
                self.dispatch_groups11(img, [b as u32, c as u32, d as u32])?;
            }
            Method::VSSetShader | Method::PSSetShader if c == 0 && d as u32 == 0 => {
                self.bind_draw11(
                    if method == Method::VSSetShader {
                        VS
                    } else {
                        PS
                    },
                    b,
                )?;
            }
            Method::HSSetShader | Method::DSSetShader if d as u32 == 0 => {
                self.bind_draw11(
                    if method == Method::HSSetShader {
                        HS
                    } else {
                        DS
                    },
                    b,
                )?;
            }
            Method::IASetInputLayout => self.bind_draw11(LAYOUT, b)?,
            Method::IASetPrimitiveTopology => {
                // Patches share the triangle raster class, but not the assembly state.
                if draw.topology.set != b as u32 && (draw.topology.set >= 33 || b as u32 >= 33) {
                    draw.compiled = false;
                }
                draw.topology = Topology::new(b as u32)
                    .ok_or_else(|| format!("D3D11 topology {}", b as u32))?;
            }
            Method::RSSetViewports if b as u32 == 0 => draw.viewport = None,
            Method::RSSetViewports if b as u32 == 1 => {
                draw.set_viewport(1, c, img)?;
            }
            Method::OMSetRenderTargets | Method::OMSetRenderTargetsAndUnorderedAccessViews => {
                let mut views = [0; 8];
                let combined = method != Method::OMSetRenderTargets;
                let keep = combined && b as u32 == u32::MAX;
                let count = if keep { 0 } else { b as u32 as usize };
                if count > views.len() {
                    return Err("D3D11 RTV count".into());
                }
                for (i, view) in views.iter_mut().enumerate().take(count) {
                    *view = img.read64(
                        c.checked_add(i as u64 * 8)
                            .ok_or("D3D11 RTV array overflow")?,
                    )?;
                }
                let (start, n, ptr) = if combined {
                    (
                        img.read64(sp + 40)? as u32,
                        img.read64(sp + 48)? as u32,
                        img.read64(sp + 56)?,
                    )
                } else {
                    (count as u32, 0, 0)
                };
                if keep && n == u32::MAX {
                    return Err("D3D11 invalid KEEP flags".into());
                }
                let colors = if keep {
                    self.material.color_count()
                } else {
                    count
                };
                self.set_pixel_uavs11(img, colors, start, n, ptr)?;
                if !keep {
                    // A null slot past the last view is the same as no slot.
                    let used = views.iter().rposition(|v| *v != 0).map_or(0, |i| i + 1);
                    self.set_outputs11(&views[..used], d)?;
                }
            }
            Method::Draw
            | Method::DrawIndexed
            | Method::DrawInstanced
            | Method::DrawIndexedInstanced => {
                g.draw_range(method, cpu, img, parallel)?;
            }

            Method::CSSetShaderResources
            | Method::CSSetUnorderedAccessViews
            | Method::CSSetSamplers
            | Method::CSSetConstantBuffers
            | Method::HSSetConstantBuffers
            | Method::HSSetShaderResources
            | Method::HSSetSamplers
            | Method::DSSetConstantBuffers
            | Method::DSSetShaderResources
            | Method::DSSetSamplers
            | Method::VSSetConstantBuffers
            | Method::PSSetConstantBuffers
            | Method::VSSetShaderResources
            | Method::PSSetShaderResources
            | Method::VSSetSamplers
            | Method::PSSetSamplers => self.set_material11(img, method, b as u32, c as u32, d)?,
            _ => {
                return Err(format!(
                    "unsupported D3D11 call {method:?} or invalid arguments"
                ));
            }
        }
        Ok(0)
    }

    fn dispatch_groups11(&mut self, img: &dyn d3d12::Guest, groups: [u32; 3]) -> Result<()> {
        let g = self;
        if groups.contains(&0) {
            return Ok(());
        }
        let Some(Child {
            part: Part::Compute(program, shader),
            ..
        }) = g.draw.objects.get(&g.draw.compute)
        else {
            // Direct3D accepts it and runs nothing.
            return Ok(());
        };
        if !g.material.compute_outputs(&shader.bindings) {
            compute::validate_dispatch(shader.threads, groups)?;
            return Ok(());
        }
        g.material.prepare_target_reads(
            &shader.bindings,
            g.raw,
            g.width,
            g.height,
            #[cfg(feature = "lab")]
            g.draw.remote.as_deref_mut(),
        )?;
        shader.dispatch(
            g.raw,
            img,
            *program,
            &mut g.material,
            groups,
            #[cfg(feature = "lab")]
            g.draw.remote.as_deref_mut(),
        )?;

        Ok(())
    }

    pub(super) fn indirect11(
        &mut self,
        method: &str,
        img: &dyn d3d12::Guest,
        ptr: u64,
        offset: u32,
    ) -> Result<()> {
        let range = match method {
            "DispatchIndirect" => {
                let groups = self.material.arguments(self.raw, img, ptr, offset)?;
                return self.dispatch_groups11(img, groups);
            }
            "DrawInstancedIndirect" => {
                let [count, instances, first, instance_start] =
                    self.material.arguments(self.raw, img, ptr, offset)?;
                DrawRange {
                    count,
                    instances,
                    first,
                    instance_start,
                    base: None,
                }
            }
            "DrawIndexedInstancedIndirect" => {
                let [count, instances, first, base, instance_start] =
                    self.material.arguments(self.raw, img, ptr, offset)?;
                DrawRange {
                    count,
                    instances,
                    first,
                    instance_start,
                    base: Some(base as i32),
                }
            }
            _ => return Err("unknown D3D11 indirect command".into()),
        };
        self.draw.draw(
            (self.raw, img, false),
            range,
            &mut self.material,
            &mut self.geometry,
            &self.blend,
            &self.state,
        )
    }

    pub(super) fn draw_range(
        &mut self,
        method: Method,
        cpu: &Cpu,
        img: &dyn d3d12::Guest,
        batch: bool,
    ) -> Result<()> {
        let [b, c, d, sp] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9], cpu.gpr[4]];
        let (first, base, instances, instance_start) = match method {
            Method::DrawIndexedInstanced => (
                d,
                Some(img.read64(sp.checked_add(40).ok_or("D3D11 draw stack overflow")?)? as i32),
                c,
                img.read64(sp.checked_add(48).ok_or("D3D11 draw stack overflow")?)?,
            ),
            Method::DrawInstanced => (
                d,
                None,
                c,
                img.read64(sp.checked_add(40).ok_or("D3D11 draw stack overflow")?)?,
            ),
            Method::DrawIndexed => (c, Some(d as i32), 1, 0),
            _ => (c, None, 1, 0),
        };
        self.draw.draw(
            (self.raw, img, batch),
            DrawRange {
                first: first as u32,
                count: b as u32,
                base,
                instances: instances as u32,
                instance_start: instance_start as u32,
            },
            &mut self.material,
            &mut self.geometry,
            &self.blend,
            &self.state,
        )?;
        Ok(())
    }

    pub(in crate::win) fn flush_before(&self, method: &str, cpu: &Cpu) -> bool {
        let n = self.draw.batch.len();
        n != 0
            && (n >= 256
                || cpu.gpr[1] != self.context
                || !matches!(
                    method,
                    "Draw" | "DrawIndexed" | "DrawInstanced" | "DrawIndexedInstanced"
                ))
    }

    /// Every call of the context comes here, and nearly all find no draws.
    #[inline]
    pub(in crate::win) fn flush_draws(&mut self) -> Result<()> {
        if self.draw.batch.is_empty() {
            return Ok(());
        }
        self.run_draws()
    }

    fn run_draws(&mut self) -> Result<()> {
        for cmd in self.draw.batch.drain(..) {
            cmd.execute(self.raw)?;
        }
        Ok(())
    }

    pub(in crate::win) fn draw_job(&mut self, lane: &mut dxgi::jobs::Lane) -> dxgi::jobs::Job {
        let mut batch = std::mem::take(&mut self.draw.batch);
        let gpu = dxgi::jobs::Backend(self.raw);
        lane.start(false, move || {
            let result = batch.drain(..).try_for_each(|cmd| cmd.execute(gpu.raw()));
            move |sys: &mut System| {
                sys.gpu.draw.batch = batch;
                result
            }
        })
    }
}

pub(super) fn check_draw(rc: i32) -> Result<()> {
    match rc {
        -20001 => Err("D3D11 index buffer range".into()),
        -20002 => Err("D3D11 unsupported or negative vertex index".into()),
        -20003 => Err("D3D11 vertex stream out of range".into()),
        _ => check(rc, "draw"),
    }
}

impl Graphics {
    fn release_draw11(&mut self, ptr: u64) -> Result<u64> {
        let draw = &mut self.draw;
        let child = draw.objects.get_mut(&ptr).ok_or("D3D11 pipeline release")?;
        child.refs -= 1;
        if child.refs != 0 {
            return Ok(child.refs as u64);
        }
        let raw = self.raw;
        if let Part::Compute(program, _) = draw.objects.remove(&ptr).unwrap().part {
            #[cfg(feature = "lab")]
            if let Some(client) = draw.remote.as_mut() {
                client.drop_compute(program)?;
            }
            #[cfg(feature = "lab")]
            let local = draw.remote.is_none();
            #[cfg(not(feature = "lab"))]
            let local = true;
            if local {
                unsafe { compute::black_gpu_retire_compute11(raw, program) };
            }
        } else {
            #[cfg(feature = "lab")]
            let mut result = Ok(());
            draw.programs.retire(ptr, |program| {
                #[cfg(feature = "lab")]
                if let Some(client) = draw.remote.as_mut() {
                    if result.is_ok() {
                        result = client.drop_program(program);
                    }
                    return;
                }
                unsafe { black_gpu_retire11(raw, program) };
            });
            #[cfg(feature = "lab")]
            if let Some(client) = draw.remote.as_mut() {
                result?;
                client.drop_shader(ptr)?;
            }
        }
        self.forget_metadata(ptr);
        self.trash.push(ptr);
        Ok(0)
    }

    fn bind_draw11(&mut self, kind: usize, ptr: u64) -> Result<()> {
        let draw = &mut self.draw;
        let slot = if kind == CS {
            &mut draw.compute
        } else {
            &mut draw.bound[kind]
        };
        if *slot == ptr {
            return Ok(());
        }
        if ptr != 0 {
            draw.objects
                .get_mut(&ptr)
                .filter(|c| c.part.kind() == kind)
                .ok_or("invalid D3D11 pipeline object")?
                .retain()?;
        }
        let old = std::mem::replace(slot, ptr);
        if kind != CS {
            draw.compiled = false;
        }
        if old != 0 {
            self.release_draw11(old)?;
        }
        Ok(())
    }

    pub(super) fn clear_draw11(&mut self) -> Result<()> {
        for kind in [VS, PS, LAYOUT, HS, DS, CS] {
            self.bind_draw11(kind, 0)?;
        }
        self.draw.topology = Topology::default();
        self.set_outputs11(&[], 0)?;
        self.draw.viewport = None;
        Ok(())
    }
}

impl System {
    fn make_draw_object(&mut self, img: &mut Image, part: Part, out: u64) -> Result<u64> {
        if out == 0 {
            return Ok(1);
        }
        let address = self.object(img)?;
        img.put64(out, address)?;
        self.gpu
            .draw
            .objects
            .insert(address, Child { refs: 1, part });
        Ok(0)
    }

    // This subset only reads guest memory. Use the same decoded operations
    // for the cached VM route and traced calls through System::d3d11.
    pub(crate) fn context_call11(&mut self, method: Method, cpu: &Cpu, img: &Image) -> Result<u64> {
        self.reclaim11()?;
        let start = self.gpu.chain.meter.start();
        self.gpu.submitter = Some(img.tid);
        let parallel = self.dxgi.parallel;
        let mut result = self.gpu.context_inner11(method, cpu, img, parallel);
        if result.is_err() {
            result = self.survey11(&format!("{method:?}"), result);
        }
        if let Err(cause) = &result
            && imports::surveying()
            && cause.starts_with("unsupported ")
        {
            imports::note(&format!("survey skipped D3D11 {method:?}: {cause}"));
            result = Ok(0);
        }
        self.gpu.chain.meter.charge(start);
        self.empty_trash11();
        result
    }

    pub(super) fn draw_call(&mut self, method: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [this, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let sp = cpu.gpr[4];
        let g = &mut self.gpu;
        let ctx = this == g.context;
        let device = this == g.device;
        let draw = &mut g.draw;
        match method {
            "AddRef" | "QueryInterface" if draw.objects.contains_key(&this) => {
                let child = draw.objects.get_mut(&this).unwrap();
                if method == "AddRef" {
                    return child.retain();
                }
                if b == 0 || c == 0 {
                    return Ok(0x80004003);
                }
                let pos = img.offset(b, 16)?;
                let iid = u128::from_le_bytes(img.mem[pos..pos + 16].try_into().unwrap());
                let own = [
                    0xf3728b92f82297884289d6783b301d64,
                    0x8cae25917cdbd4934f3351dcea82e40d,
                    0xb7073e2ae85d26bd40254cf0e4819ddc,
                    0xddd5b35ce4bb64824c8e628a8e5c6061,
                    0xfa8c26ceee317799490c0f36f582c508,
                    0x69498ed3de1f01bd495ec2bd4f5b196e,
                ][child.part.kind()];
                if !matches!(iid, dxgi::IUNKNOWN | DEVICE_CHILD) && iid != own {
                    img.put64(c, 0)?;
                    return Ok(0x80004002);
                }
                img.put64(c, this)?;
                child.retain()?;
            }
            "Release" => return self.gpu.release_draw11(this),
            "CreateHullShader" | "CreateDomainShader" if device && d == 0 => {
                let out = img.read64(sp + 40)?;
                if out != 0 {
                    img.put64(out, 0)?;
                }
                #[cfg(feature = "lab")]
                if draw.remote.is_some() {
                    return Err("D3D11 patches on the display lab".into());
                }
                let hull = method == "CreateHullShader";
                let stage = if hull { 3 } else { 4 };
                let code = bytes(img, b, c)?;
                let source = match patch::Source::checked(code, stage) {
                    Ok(source) => source,
                    Err(reason) => {
                        draw.rejected11(code, stage, reason)?;
                        return Ok(0x80004001);
                    }
                };
                let part = if hull {
                    Part::Hull(source)
                } else {
                    Part::Domain(source)
                };
                return self.make_draw_object(img, part, out);
            }
            "CreateVertexShader" | "CreatePixelShader" if device && d == 0 => {
                let (stage, kind) = if method == "CreateVertexShader" {
                    (Stage::Vertex, VS)
                } else {
                    (Stage::Pixel, PS)
                };
                let code = bytes(img, b, c)?;
                if kind == VS && patch::control_vertex(code) {
                    let out = img.read64(sp + 40)?;
                    #[cfg(feature = "lab")]
                    if draw.remote.is_some() {
                        return Err("D3D11 control vertex on the display lab".into());
                    }
                    let source = match patch::Source::checked(code, 1) {
                        Ok(source) => source,
                        Err(reason) => {
                            if out != 0 {
                                img.put64(out, 0)?;
                            }
                            draw.rejected11(bytes(img, b, c)?, 1, reason)?;
                            return Ok(0x80004001);
                        }
                    };
                    return self.make_draw_object(img, Part::Control(source), out);
                }
                let shader = match dxbc::compile(code, stage) {
                    Ok(shader) => shader,
                    Err(reason) => {
                        draw.rejected11(code, u32::from(stage == Stage::Vertex), reason)?;
                        let out = img.read64(sp + 40)?;
                        if out != 0 {
                            img.put64(out, 0)?;
                        }
                        return Ok(0x80004001);
                    }
                };
                if shader.writes_layer() && unsafe { black_gpu_layer_output(g.raw) } == 0 {
                    return Err("D3D11 vertex layer output not available".into());
                }
                let part = if kind == VS {
                    Part::Vertex(shader, patch::Source::new(code))
                } else {
                    Part::Pixel(shader, patch::Source::new(code))
                };
                let out = img.read64(sp + 40)?;
                #[cfg(feature = "lab")]
                if draw.remote.is_some() && out != 0 {
                    let address = self.object(img)?;
                    let draw = &mut self.gpu.draw;
                    draw.remote
                        .as_mut()
                        .unwrap()
                        .shader(address, stage, bytes(img, b, c)?)?;
                    img.put64(out, address)?;
                    draw.objects.insert(address, Child { refs: 1, part });
                    return Ok(0);
                }
                return self.make_draw_object(img, part, out);
            }
            "CreateComputeShader" if device && d == 0 => {
                let out = img.read64(sp + 40)?;
                if out != 0 {
                    img.put64(out, 0)?;
                }
                let code = bytes(img, b, c)?;
                let shader = match dxbc::compile_compute(code) {
                    Ok(mut shader) => {
                        if material::storage::formatless(g.raw) {
                            d3d12::any_format(&mut shader.words)?;
                        }
                        shader
                    }
                    Err(reason) => {
                        draw.rejected11(code, 5, reason)?;
                        return Ok(0x80004001);
                    }
                };
                if out == 0 {
                    return Ok(1);
                }
                draw.serial = draw.serial.checked_add(1).ok_or("D3D11 program overflow")?;
                #[cfg(feature = "lab")]
                let shader = if let Some(client) = draw.remote.as_mut() {
                    client.compute(draw.serial, bytes(img, b, c)?)?;
                    dxbc::ComputeShader {
                        words: Vec::new(),
                        ..shader
                    }
                } else {
                    shader
                };
                let part = Part::Compute(draw.serial, shader);
                return self.make_draw_object(img, part, out);
            }
            "CreateInputLayout" if device && (1..=32).contains(&(c as u32)) => {
                let inputs = dxbc::inputs(bytes(img, d, img.read64(sp + 40)?)?)?;
                let attrs = layout(img, b, c as u32 as usize, &inputs, g.raw, false)?;
                return self.make_draw_object(
                    img,
                    Part::Layout(Input {
                        parameters: inputs,
                        attributes: attrs,
                    }),
                    img.read64(sp + 48)?,
                );
            }
            "OMGetRenderTargets" if ctx => g.get_outputs11(img, b as u32, c, d)?,
            "IAGetPrimitiveTopology" if ctx => {
                let p = img.writable(b, 4)?;
                img.mem[p..p + 4].copy_from_slice(&draw.topology.set.to_le_bytes());
            }
            "RSGetViewports" if ctx => {
                let [capacity] = words::<1>(img, b)?;
                let p = img.writable(b, 4)?;
                img.mem[p..p + 4]
                    .copy_from_slice(&u32::from(draw.viewport.is_some()).to_le_bytes());
                if c != 0
                    && capacity != 0
                    && let Some(vp) = draw.viewport
                {
                    let pos = img.writable(c, 24)?;
                    for (chunk, value) in img.mem[pos..pos + 24]
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(vp)
                    {
                        *chunk = value.to_le_bytes();
                    }
                }
            }
            _ => {
                return Err(format!(
                    "unsupported D3D11 call {method} or invalid arguments"
                ));
            }
        }
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::{Diagnostics12, ShaderBatch, dxbc};
    use std::fs;
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

    #[test]
    fn diagnostics12_are_private_distinct_checksums_with_hard_bounds() {
        use sha2::{Digest, Sha256};
        let dir = std::env::temp_dir().join(format!("black-diagnostics12-{}", std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let path = dir.join("diagnostics12.batch");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(Diagnostics12::open(&dir).is_err());
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        {
            let mut batch = Diagnostics12::open(&dir).unwrap();
            assert!(Diagnostics12::open(&dir).is_err());
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
            let mut expected = Vec::new();
            for i in 0..Diagnostics12::MAX_KEYS {
                let key = ([5, 0, 1][i % 3], 1 + i as u64 / 3);
                let code = dxbc::diagnostic_blob12(key.0, key.1);
                assert!(batch.record(&code, key));
                assert!(!batch.record(&code, key));
                expected.extend_from_slice(&Sha256::digest(code));
                expected.extend_from_slice(&code);
            }
            assert!(!batch.record(&dxbc::diagnostic_blob12(5, 99), (5, 99)));
            assert_eq!(fs::read(&path).unwrap(), expected);
        }
        fs::remove_file(&path).unwrap();
        {
            let mut batch = Diagnostics12::open(&dir).unwrap();
            for mask in [0, 0x06000000, 0x4000] {
                let mut code = dxbc::diagnostic_blob12(5, mask);
                for n in 0..5 {
                    code[4] = n;
                    let limit = if mask == 0x4000 { 1 } else { 4 };
                    assert_eq!(batch.record(&code, (5, mask)), n < limit);
                    assert!(!batch.record(&code, (5, mask)));
                }
            }
        }
        fs::remove_file(&path).unwrap();
        {
            let mut batch = Diagnostics12::open_filtered(&dir, Some(0x4000)).unwrap();
            for key in [(0, 0x4000), (5, 0x6004000)] {
                assert!(!batch.record(&dxbc::diagnostic_blob12(key.0, key.1), key));
            }
            let mut code = dxbc::diagnostic_blob12(5, 0x4000);
            for n in 0..=Diagnostics12::MAX_KEYS {
                code[4] = n as u8;
                assert_eq!(
                    batch.record(&code, (5, 0x4000)),
                    n < Diagnostics12::MAX_KEYS
                );
                assert!(!batch.record(&code, (5, 0x4000)));
            }
            assert_eq!(batch.bytes, (code.len() + 32) * Diagnostics12::MAX_KEYS);
        }
        fs::remove_file(&path).unwrap();
        {
            let mut batch = Diagnostics12::open(&dir).unwrap();
            let bulk = vec![0; Diagnostics12::MAX_BYTES - 31];
            assert!(!batch.record(&bulk, (0, 1)));
            assert!(batch.record(&bulk[1..], (0, 1)));
            assert!(!batch.record(&[1], (0, 2)));
            assert_eq!(
                fs::metadata(&path).unwrap().len(),
                Diagnostics12::MAX_BYTES as u64
            );
        }
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn shader_batch_is_private_unique_and_bounded() {
        let dir = std::env::temp_dir().join(format!("black-shader-batch-{}", std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let path = dir.join("rejected.batch");
        {
            let mut batch = ShaderBatch::open(&dir).unwrap();
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
            for _ in 0..ShaderBatch::MAX_ATTEMPTS {
                assert!(batch.record(b"same"));
            }
            assert!(!batch.record(b"other"));
            assert!(ShaderBatch::open(&dir).is_err());
            assert_eq!(fs::read(&path).unwrap(), b"same");
        }
        fs::remove_file(&path).unwrap();
        {
            let mut batch = ShaderBatch::open(&dir).unwrap();
            for i in 0..ShaderBatch::MAX_SHADERS {
                assert!(batch.record(&[i as u8]));
            }
            assert!(!batch.record(b"overflow"));
            let expected: Vec<_> = (0..ShaderBatch::MAX_SHADERS as u8).collect();
            assert_eq!(fs::read(&path).unwrap(), expected);
        }
        fs::remove_file(&path).unwrap();
        {
            let mut batch = ShaderBatch::open(&dir).unwrap();
            let bulk = vec![0; ShaderBatch::MAX_BYTES - 1];
            assert!(batch.record(&bulk));
            assert!(batch.record(&bulk));
            assert!(!batch.record(b"xx"));
            assert!(batch.record(b"x"));
            assert!(!batch.record(b"x"));
            assert_eq!(
                fs::metadata(&path).unwrap().len(),
                ShaderBatch::MAX_BYTES as u64
            );
        }
        fs::remove_file(&path).unwrap();
        {
            let mut batch = ShaderBatch::open(&dir).unwrap();
            assert!(batch.record(b"kept"));
            batch.file = fs::File::open(&path).unwrap();
            assert!(!batch.record(b"failed"));
            assert!(!batch.record(b"kept"));
            assert_eq!(fs::read(&path).unwrap(), b"kept");
        }
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
