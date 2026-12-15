use super::dxbc::{self, Parameter, Shader, Stage};
use super::geometry::{Geometry, Index, STREAMS, Stream};
use super::*;
use std::collections::HashMap;

#[derive(PartialEq)]
#[repr(C)]
pub(in crate::win) struct Attribute {
    pub(super) location: u32,
    pub(super) offset: u32,
    pub(super) format: u32,
    pub(in crate::win) slot: u32,
    pub(super) rate: u32,
}

impl Attribute {
    pub(in crate::win) fn width(format: u32) -> Option<u32> {
        match format {
            2 => Some(16),
            6 => Some(12),
            10 | 13 | 16 | 17 => Some(8),
            24 | 28 | 34 | 35 | 41 | 42 => Some(4),
            49 | 51 | 54 | 56 | 58 => Some(2),
            61 => Some(1),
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
    pub(super) fn black_gpu_input_rate(gpu: *mut c_void, rate: u32) -> i32;
    pub(super) fn black_gpu_layer_output(gpu: *mut c_void) -> i32;
    pub(super) fn black_gpu_retire11(gpu: *mut c_void, program: u32);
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
    Vertex(Shader),
    Pixel(Shader),
    Layout(Input),
    Compute(u32, dxbc::ComputeShader),
}

impl Part {
    fn kind(&self) -> usize {
        match self {
            Self::Vertex(_) => VS,
            Self::Pixel(_) => PS,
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
    #[cfg(feature = "lab")]
    pub(super) remote: Option<Box<lab::Client>>,
    objects: HashMap<u64, Child>,
    programs: HashMap<[u64; 3], u32>,
    serial: u32,
    bindings: Vec<dxbc::Binding>,
    bound: [u64; 3],
    compute: u64,
    viewport: Option<[f32; 6]>,
    triangles: bool,
    pub(super) render_target: bool,
    compiled: bool,
    vertex_id_streams: Option<u16>,
    pub(super) output: (u32, bool),
    pipeline_output: (u32, bool),
    blend_target: [u32; 8],
    #[cfg(feature = "lab")]
    scissor: Option<[u32; 4]>,
    raster: [u32; 3],
    stencil: [u32; 2],
    #[cfg(feature = "lab")]
    blend_factors: [u32; 4],
    rejected: Option<Box<ShaderBatch>>,
}

const VS: usize = 0;
const PS: usize = 1;
const LAYOUT: usize = 2;
const CS: usize = 3;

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
        Err(reason)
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

fn bytes(img: &Image, ptr: u64, len: u64) -> Result<&[u8]> {
    if len == 0 || len > 1 << 20 {
        return Err("invalid DXBC byte length".into());
    }
    let p = img.offset(ptr, len as usize)?;
    Ok(&img.mem[p..p + len as usize])
}

fn layout(
    img: &Image,
    ptr: u64,
    count: usize,
    inputs: &[Parameter],
    raw: *mut c_void,
) -> Result<Vec<Attribute>> {
    let mut attrs = Vec::with_capacity(inputs.len());
    img.offset(ptr, count * 32)?;
    let mut streams = [(0u32, None); STREAMS];
    let mut bound = 0u32;
    for i in 0..count {
        let elem = ptr + i as u64 * 32;
        let name = string(img, img.read64(elem)?, false)?;
        let [index, format, slot, offset, rate, step] = words(img, elem + 8)?;
        let (next, previous_rate) = streams
            .get_mut(slot as usize)
            .ok_or("D3D input stream index")?;
        let size = Attribute::width(format)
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
    pub bindings: Vec<Binding>,
}

#[derive(Default)]
pub(crate) struct Registers12 {
    pub slots: Vec<(u32, u32)>,
    pub heaps: Vec<dxbc::HeapBinding>,
}

impl Program {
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
        if vertex.words.len() > 32768
            || pixel.as_ref().is_some_and(|p| p.words.len() > 32768)
            || layout.len() != vertex.inputs.len() * 12
            || vertex.inputs.len() > 16
        {
            return Err("unsupported D3D12 display shader".into());
        }
        let mut attributes = Vec::with_capacity(vertex.inputs.len());
        for entry in layout.as_chunks::<12>().0 {
            let [location, offset, format] = [0, 4, 8].map(|i| lab::word(entry, i));
            if !vertex
                .inputs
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
        Self::linked12(raw, vertex, pixel, attributes)
    }

    pub fn compile(
        img: &Image,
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
        if count > 16 || count as usize != vertex.inputs.len() {
            return Err("D3D12 input layout does not match the vertex shader".into());
        }
        let attributes = if count == 0 {
            Vec::new()
        } else {
            layout(img, elements, count as usize, &vertex.inputs, raw)?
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
        vertex: Shader,
        mut pixel: Option<Shader>,
        attributes: Vec<Attribute>,
    ) -> Result<Self> {
        if vertex.writes_layer() && unsafe { black_gpu_layer_output(raw) } == 0 {
            return Err("D3D12 layered rendering unsupported".into());
        }
        if let Some(pixel) = &mut pixel {
            pixel.link(&vertex)?;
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
        Ok(Self {
            vertex: vertex.words,
            pixel: words,
            writes_color,
            color_masks,
            attributes,
            vertex_id_streams,
            bindings,
        })
    }
}

impl Drawing {
    pub(super) fn live(&self) -> bool {
        !self.objects.is_empty()
    }

    fn parts(
        objects: &mut HashMap<u64, Child>,
        bound: [u64; 3],
    ) -> Result<(&Shader, &mut Shader, &Input)> {
        let [
            Some(Child {
                part: Part::Vertex(vs),
                ..
            }),
            Some(Child {
                part: Part::Pixel(ps),
                ..
            }),
            layout,
        ] = objects.get_disjoint_mut([&bound[VS], &bound[PS], &bound[LAYOUT]])
        else {
            return Err("D3D11 missing pipeline object".into());
        };
        static EMPTY: Input = Input {
            parameters: Vec::new(),
            attributes: Vec::new(),
        };
        let input = if vs.vertex_id && vs.inputs.is_empty() {
            &EMPTY
        } else if let Some(Child {
            part: Part::Layout(input),
            ..
        }) = layout
        {
            input
        } else {
            return Err("D3D11 missing input layout".into());
        };
        Ok((vs, ps, input))
    }
    fn draw(
        &mut self,
        (raw, img): (*mut c_void, &Image),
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
        let Some(viewport) = self.viewport else {
            return Ok(());
        };
        if viewport[2] == 0. || viewport[3] == 0. {
            return Ok(());
        }
        let depth_only = self.output == (u32::MAX, true);
        if !self.triangles
            || !(self.render_target || depth_only)
            || self.bound[VS] == 0
            || self.bound[PS] == 0
        {
            return Err("incomplete D3D11 draw state".into());
        }
        let raster = state.render()?;
        let scissor = state.scissor();
        if let Some([left, top, right, bottom]) = scissor
            && (right <= left || bottom <= top)
        {
            return Ok(());
        }
        let stencil = if self.output.1 {
            state.stencil()
        } else {
            [0; 2]
        };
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
            client.record(lab::RASTER, &raster, &[])?;
            self.raster = raster;
        }
        let color_count = material.color_count();
        blend.check_outputs(color_count)?;
        let (target, factors) = blend.render();
        #[cfg(feature = "lab")]
        if let Some(client) = self.remote.as_mut()
            && (self.blend_target != target || self.blend_factors != factors)
        {
            let mut args = [0; 12];
            args[..8].copy_from_slice(&target);
            args[8..].copy_from_slice(&factors);
            client.record(lab::BLEND, &args, &[])?;
            self.blend_factors = factors;
            self.blend_target = target;
        }
        if !self.compiled
            || geometry.strides_dirty
            || self.raster != raster
            || self.stencil[0] != stencil[0]
            || self.blend_target != target
            || self.output != self.pipeline_output
        {
            let (vs, ps, input) = Self::parts(&mut self.objects, self.bound)?;
            if input.parameters != vs.inputs {
                return Err("D3D11 incompatible vertex signature".into());
            }
            if !self.compiled {
                self.vertex_id_streams = vs.vertex_id.then(|| {
                    input
                        .attributes
                        .iter()
                        .filter(|a| a.rate == 0)
                        .fold(0u16, |mask, a| mask | 1 << a.slot)
                });
                ps.link(vs)?;
                self.bindings.clear();
                material.invalidate_bindings();
                self.bindings.extend_from_slice(&vs.bindings);
                self.bindings.extend_from_slice(&ps.bindings);
            }
            let program = match self.programs.entry(self.bound) {
                std::collections::hash_map::Entry::Occupied(entry) => *entry.get(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    self.serial = self.serial.checked_add(1).ok_or("D3D11 program overflow")?;
                    #[cfg(feature = "lab")]
                    if let Some(client) = self.remote.as_mut() {
                        client.program(self.serial, self.bound, &input.attributes)?;
                    }
                    *entry.insert(self.serial)
                }
            };
            #[cfg(feature = "lab")]
            if let Some(client) = self.remote.as_mut() {
                client.select(program);
            }
            #[cfg(feature = "lab")]
            let local = self.remote.is_none();
            #[cfg(not(feature = "lab"))]
            let local = true;
            if local {
                let mut target = target;
                target[7] &= ps.color_mask(color_count)?;
                check(
                    unsafe {
                        black_gpu_pipeline(
                            raw,
                            vs.words.as_ptr(),
                            vs.words.len() * 4,
                            ps.words.as_ptr(),
                            ps.words.len() * 4,
                            input.attributes.as_ptr(),
                            input.attributes.len() as u32,
                            geometry.streams.as_ptr(),
                            self.bindings.as_ptr(),
                            self.bindings.len() as u32,
                            program,
                            target.as_ptr(),
                            raster.as_ptr(),
                            stencil[0],
                        )
                    },
                    "graphics pipeline",
                )?;
            }
            self.pipeline_output = self.output;
            self.raster = raster;
            self.stencil = stencil;
            self.blend_target = target;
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
        let rc = unsafe {
            black_gpu_draw(
                raw,
                viewport.as_ptr(),
                streams.as_ptr(),
                range.first,
                count,
                index.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
                instances,
                instance_start,
                factors.as_ptr(),
                scissor.as_ref().map_or(std::ptr::null(), |r| r.as_ptr()),
                stencil[1],
            )
        };
        check_draw(rc)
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

    fn release_draw11(&mut self, ptr: u64) -> Result<u64> {
        let draw = &mut self.gpu.draw;
        let child = draw.objects.get_mut(&ptr).ok_or("D3D11 pipeline release")?;
        child.refs -= 1;
        if child.refs != 0 {
            return Ok(child.refs as u64);
        }
        let raw = self.gpu.raw;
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
            draw.programs.retain(|key, program| {
                if key.contains(&ptr) {
                    #[cfg(feature = "lab")]
                    if let Some(client) = draw.remote.as_mut() {
                        if result.is_ok() {
                            result = client.drop_program(*program);
                        }
                        return false;
                    }
                    unsafe {
                        black_gpu_retire11(raw, *program);
                    }
                    false
                } else {
                    true
                }
            });
            #[cfg(feature = "lab")]
            if let Some(client) = draw.remote.as_mut() {
                result?;
                client.drop_shader(ptr)?;
            }
        }
        if !self.gpu.metadata.is_empty() {
            self.gpu.metadata.retain(|&(key, _), _| key != ptr);
        }
        self.free(ptr);
        Ok(0)
    }

    fn bind_draw11(&mut self, kind: usize, ptr: u64) -> Result<()> {
        let draw = &mut self.gpu.draw;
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
        for kind in [VS, PS, LAYOUT, CS] {
            self.bind_draw11(kind, 0)?;
        }
        self.gpu.draw.triangles = false;
        self.set_outputs11(&[], 0)?;
        self.gpu.draw.viewport = None;
        Ok(())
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
                    0x69498ed3de1f01bd495ec2bd4f5b196e,
                ][child.part.kind()];
                if !matches!(iid, dxgi::IUNKNOWN | DEVICE_CHILD) && iid != own {
                    img.put64(c, 0)?;
                    return Ok(0x80004002);
                }
                img.put64(c, this)?;
                child.retain()?;
            }
            "Release" => return self.release_draw11(this),
            "CreateVertexShader" | "CreatePixelShader" if device && d == 0 => {
                let (stage, kind) = if method == "CreateVertexShader" {
                    (Stage::Vertex, VS)
                } else {
                    (Stage::Pixel, PS)
                };
                let code = bytes(img, b, c)?;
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
                    Part::Vertex(shader)
                } else {
                    Part::Pixel(shader)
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
                    Ok(shader) => shader,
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
            "CSSetShader" if ctx && d as u32 == 0 => self.bind_draw11(CS, b)?,
            "Dispatch" if ctx => {
                let groups = [b as u32, c as u32, d as u32];
                if groups.contains(&0) {
                    return Ok(0);
                }
                let Some(Child {
                    part: Part::Compute(program, shader),
                    ..
                }) = draw.objects.get(&draw.compute)
                else {
                    return Err("D3D11 dispatch without compute shader".into());
                };
                g.material.prepare_target_reads(
                    &shader.bindings,
                    g.raw,
                    g.width,
                    g.height,
                    #[cfg(feature = "lab")]
                    draw.remote.as_deref_mut(),
                )?;
                shader.dispatch(
                    g.raw,
                    *program,
                    &g.material,
                    groups,
                    #[cfg(feature = "lab")]
                    draw.remote.as_deref_mut(),
                )?;
            }
            "CreateInputLayout" if device && (1..=32).contains(&(c as u32)) => {
                let inputs = dxbc::inputs(bytes(img, d, img.read64(sp + 40)?)?)?;
                let attrs = layout(img, b, c as u32 as usize, &inputs, g.raw)?;
                return self.make_draw_object(
                    img,
                    Part::Layout(Input {
                        parameters: inputs,
                        attributes: attrs,
                    }),
                    img.read64(sp + 48)?,
                );
            }
            "VSSetShader" | "PSSetShader" if ctx && c == 0 && d as u32 == 0 => {
                self.bind_draw11(if method == "VSSetShader" { VS } else { PS }, b)?;
            }
            "IASetInputLayout" if ctx => self.bind_draw11(LAYOUT, b)?,
            "IASetPrimitiveTopology" if ctx && matches!(b as u32, 0 | 4) => {
                draw.triangles = b as u32 == 4
            }
            "IAGetPrimitiveTopology" if ctx => {
                let p = img.writable(b, 4)?;
                img.mem[p..p + 4]
                    .copy_from_slice(&(if draw.triangles { 4u32 } else { 0 }).to_le_bytes());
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
            "RSSetViewports" if ctx && b as u32 == 0 => draw.viewport = None,
            "RSSetViewports" if ctx && b as u32 == 1 => {
                let vp = words::<6>(img, c)?.map(f32::from_bits);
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
                draw.viewport = Some(vp);
            }
            "OMSetRenderTargets" | "OMSetRenderTargetsAndUnorderedAccessViews" if ctx => {
                let mut views = [0; 4];
                let combined = method != "OMSetRenderTargets";
                let keep = combined && b as u32 == u32::MAX;
                let count = if keep { 0 } else { b as u32 as usize };
                if count > views.len() {
                    return Err("D3D11 RTV count".into());
                }
                for (i, view) in views[..count].iter_mut().enumerate() {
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
                    self.gpu.material.color_count()
                } else {
                    count
                };
                self.set_pixel_uavs11(img, colors, start, n, ptr)?;
                if !keep {
                    self.set_outputs11(&views[..count], d)?;
                }
            }
            "Draw" | "DrawIndexed" | "DrawInstanced" | "DrawIndexedInstanced" if ctx => {
                let (first, base, instances, instance_start) = match method {
                    "DrawIndexedInstanced" => (
                        d,
                        Some(img.read64(sp + 40)? as i32),
                        c,
                        img.read64(sp + 48)?,
                    ),
                    "DrawInstanced" => (d, None, c, img.read64(sp + 40)?),
                    "DrawIndexed" => (c, Some(d as i32), 1, 0),
                    _ => (c, None, 1, 0),
                };
                draw.draw(
                    (g.raw, img),
                    DrawRange {
                        first: first as u32,
                        count: b as u32,
                        base,
                        instances: instances as u32,
                        instance_start: instance_start as u32,
                    },
                    &mut g.material,
                    &mut g.geometry,
                    &g.blend,
                    &g.state,
                )?;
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
