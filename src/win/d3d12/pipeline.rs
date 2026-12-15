use super::*;
mod compute;
mod draws;
use draws::Draws;
#[cfg(feature = "lab")]
pub(in crate::win) mod lab;
mod pass;
pub(super) mod sampling;
mod state;
mod tessellation;
pub(super) use compute::{Dispatch, Kernel, clear_rects};
use d3d11::{Attribute, Index, STREAMS, Stream};
use sampling::Bound12;
pub(super) use sampling::Execution;
use sampling::Samples;
use state::Stencil;
use std::{ops::Range, rc::Rc};
use tessellation::{Patch, Tessellation};

const LOCAL: u32 = u32::MAX;
// A program ID also indexes MRT render passes, bounded by MAX_VARIANTS in native/draw.h.
const MAX_PROGRAMS: usize = 4096;
const MAX_SPIRV: usize = 32 << 20;
const MAX_SOURCE: usize = 64 << 20;

#[derive(Default)]
struct ShaderIndex {
    heads: Vec<u16>,
    links: Vec<u16>,
}

impl ShaderIndex {
    const BUCKETS: usize = 1024;

    fn bucket(key: impl std::hash::Hash) -> usize {
        use std::hash::{DefaultHasher, Hasher};
        let mut hash = DefaultHasher::new();
        key.hash(&mut hash);
        hash.finish() as usize % Self::BUCKETS
    }

    fn find<'a, T>(
        &mut self,
        entries: &'a [Rc<T>],
        value: &T,
        bucket: impl Fn(&T) -> usize,
        same: impl Fn(&T) -> bool,
    ) -> Option<&'a Rc<T>> {
        if entries.len() <= 128 {
            return entries.iter().find(|item| same(item));
        }
        // Program IDs start at one and never move. Only index entries admitted by the budget.
        const { assert!(MAX_PROGRAMS <= u16::MAX as usize) };
        if self.heads.is_empty() {
            self.heads.resize(Self::BUCKETS, 0);
        }
        for item in &entries[self.links.len()..] {
            let head = &mut self.heads[bucket(item)];
            self.links.push(*head);
            *head = self.links.len() as u16;
        }
        let mut id = self.heads[bucket(value)];
        while id != 0 {
            let index = id as usize - 1;
            if same(&entries[index]) {
                return Some(&entries[index]);
            }
            id = self.links[index];
        }
        None
    }
}

#[test]
fn cache_index_confirms_collisions_and_indexes_late_insertions() {
    let mut index = ShaderIndex::default();
    let entries: Vec<_> = (0..MAX_PROGRAMS).map(Rc::new).collect();
    for len in [128, 129, MAX_PROGRAMS] {
        for value in [0, len / 2, len - 1, len] {
            let found = index.find(&entries[..len], &value, |_| 0, |&x| x == value);
            assert_eq!(found, entries[..len].get(value));
        }
        assert_eq!(index.links.len(), if len <= 128 { 0 } else { len });
    }
}

#[derive(Default)]
struct ShaderBudget {
    spirv: usize,
    source: usize,
}

impl ShaderBudget {
    fn reserve(&mut self, entries: usize, spirv: usize, source: usize) -> bool {
        if entries >= MAX_PROGRAMS
            || spirv > MAX_SPIRV - self.spirv
            || source > MAX_SOURCE - self.source
        {
            return false;
        }
        self.spirv += spirv;
        self.source += source;
        true
    }
}

#[test]
fn shader_budget_enforces_entry_and_byte_limits_without_charging_failures() {
    let mut budget = ShaderBudget::default();
    assert!(budget.reserve(128, MAX_SPIRV - 4, MAX_SOURCE - 8));
    assert!(!budget.reserve(MAX_PROGRAMS, 4, 8));
    assert!(!budget.reserve(129, 8, 8));
    assert!(!budget.reserve(129, 4, 9));
    assert!(budget.reserve(MAX_PROGRAMS - 1, 4, 8));
    assert!(!budget.reserve(0, 4, 0));
    assert!(!budget.reserve(0, 0, usize::MAX));
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Raster {
    program: u32,
    cull: u32,
    ccw: u32,
    color: u32,
    depth: u32,
    lines: u32,
    bias: state::Bias,
    depth_clamp: u32,
    depth_only: u32,
    mrt: state::Colors,
}

unsafe extern "C" {
    fn black_gpu_upload_geometry(
        raw: *mut c_void,
        id: u32,
        capacity: u32,
        src: *const u8,
        offset: u32,
        size: u32,
    ) -> i32;
    fn black_gpu_pipeline12(
        raw: *mut c_void,
        vs: *const u32,
        vs_size: usize,
        ps: *const u32,
        ps_size: usize,
        attributes: *const Attribute,
        count: u32,
        streams: *const Stream,
        raster: Raster,
        surface: *mut c_void,
        bindings: *const d3d11::Binding,
        binding_count: u32,
        depth: *mut c_void,
        stencil: u32,
        extra: *const *mut c_void,
        patch: *const Patch,
    ) -> i32;
    fn black_gpu_bind12(raw: *mut c_void, items: *const Bound12, count: u32) -> i32;
    fn black_gpu_bind_error12(slot: *mut u32) -> *const std::ffi::c_char;
    fn black_gpu_draw_instanced(
        raw: *mut c_void,
        viewport: *const f32,
        streams: *const Stream,
        first: u32,
        count: u32,
        index: *const Index,
        limits: *const u32,
        scissor: *const u32,
        instances: u32,
        instance_start: u32,
        stencil_masks_ref: u32,
    ) -> i32;
}

#[cold]
fn bind_error(code: i32, bindings: &[d3d11::Binding], items: &[Bound12]) -> String {
    let mut slot = u32::MAX;
    // The native rejection path records a static reason on this thread.
    let reason = unsafe { std::ffi::CStr::from_ptr(black_gpu_bind_error12(&mut slot)) };
    let reason = reason.to_string_lossy();
    let mut message = format!("D3D12 Vulkan bind shader resources returned {code}: {reason}");
    use std::fmt::Write;
    if let Some(binding) = bindings.get(slot as usize) {
        let stage = if binding.number < d3d11::STAGE_SLOTS {
            "VS"
        } else {
            "PS"
        };
        let n = binding.number % d3d11::STAGE_SLOTS;
        let item = &items[slot as usize];
        write!(
            message,
            " slot={slot} stage={stage} binding={}",
            binding.number
        )
        .unwrap();
        if n < d3d11::SAMPLER_BASE {
            write!(
                message,
                " SRV dxgi={} layers={}",
                item.format, binding.layers
            )
            .unwrap();
        } else if n < d3d11::BUFFER_BASE {
            write!(
                message,
                " sampler filter={:#x} aniso={}",
                item.sampler[0], item.sampler[5]
            )
            .unwrap();
        } else {
            write!(
                message,
                " CBV bytes={} expected={}",
                item.format,
                binding.vectors * 16
            )
            .unwrap();
        }
    } else {
        write!(message, " count={}", items.len()).unwrap();
    }
    message
}

pub(super) struct Program {
    samples: u32,
    format: u32,
    depth_format: u32,
    signature: roots::InputSignature,
    plan: roots::SamplingPlan,
    shaders: d3d11::Program,
    tessellation: Option<Box<Tessellation>>,
    raster: Raster,
    stencil: Stencil,
    slots: u32,
    #[cfg(feature = "lab")]
    source: Option<[Box<[u8]>; 2]>,
}

impl Program {
    pub fn parse(
        roots: &roots::Roots,
        img: &Image,
        ptr: u64,
        raw: *mut c_void,
        caps: &features::Caps,
    ) -> Result<Self> {
        // Windows x64 D3D12_GRAPHICS_PIPELINE_STATE_DESC. Padding and inactive render targets are undefined.
        let start = img.offset(ptr, 656)?;
        let elements = words::<1>(img, ptr + 560)?[0];
        let signature = roots.input_signature(img.read64(ptr)?, elements != 0)?;
        let fixed = state::State::read(&img.mem[start..start + 656]);
        let depth_format = fixed.depth_format();
        if fixed.no_color() && std::env::var_os("BLACK_LOG").is_some() {
            eprintln!(
                "compat depth_pass12 ps_present={} ps_bytes={} {}",
                u8::from(img.read64(ptr + 24)? != 0),
                img.read64(ptr + 32)?,
                fixed.record(&img.mem[start..start + 656])
            );
        }
        let (
            state::Fixed {
                bias,
                samples,
                format,
                cull,
                lines,
                patches,
                depth_clamp,
                ccw,
                color,
                depth,
                stencil,
            },
            mut mrt,
        ) = fixed
            .validate_colors(&fixed.colors(&img.mem[start..start + 656]))
            .map_err(|errors| {
                if std::env::var_os("BLACK_LOG").is_some() {
                    eprintln!("compat {}", fixed.record(&img.mem[start..start + 656]));
                }
                format!("Unsupported D3D12 graphics pipeline state {errors:?}")
            })?;
        // Sample counts are checked at attachment creation and matched to the PSO at draw.
        let targets = mrt.formats.iter().zip(&mrt.writes).take(mrt.count as usize);
        for (&format, &color) in targets.chain((mrt.count == 0).then_some((&format, &color))) {
            if format == 10 && !caps.rgba16(true, false, color > 15) {
                return Err("D3D12 RGBA16_FLOAT render target or blend unsupported".into());
            }
            if matches!(
                format,
                R10G10B10A2_UNORM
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
                    | 61
            ) && !caps.color_target(format, color > 15)
            {
                return Err(format!(
                    "D3D12 render target or blend unsupported for format {format}"
                ));
            }
        }
        if depth_format == 20 && !caps.d32s8() {
            return Err("D3D12 D32_FLOAT_S8X24_UINT unsupported".into());
        }
        if depth_clamp && !caps.depth_clamp() {
            return Err("D3D12 depth clamp unavailable".into());
        }
        let pixel = if format == 0 && img.read64(ptr + 24)? == 0 && img.read64(ptr + 32)? == 0 {
            None
        } else {
            Some(ptr + 24)
        };
        let tessellation = patches.then(|| Tessellation::parse(img, ptr)).transpose()?;
        let mut registers = d3d11::Registers12::default();
        let shaders = d3d11::Program::compile(
            img,
            ptr + 8,
            pixel,
            (img.read64(ptr + 552)?, elements, patches),
            raw,
            &mut registers,
        )?;
        // An absent fragment output leaves the corresponding Vulkan color value undefined.
        let color = if mrt.count > 0 {
            for (write, output) in mrt.writes.iter_mut().zip(shaders.color_masks) {
                if *write & output == 0 {
                    *write = 0;
                } else if *write > 15 && output != 15 {
                    return Err("D3D12 MRT blending requires full pixel output".into());
                } else {
                    *write &= !15 | output;
                }
            }
            let independent = mrt.writes[..mrt.count as usize]
                .iter()
                .any(|&v| v != mrt.writes[0]);
            if !caps.mrt(mrt.count, independent) {
                return Err("D3D12 multiple render targets unsupported".into());
            }
            mrt.writes[0]
        } else if shaders.color_masks[0] != 0 {
            color
        } else {
            0
        };
        let slots = shaders
            .attributes
            .iter()
            .fold(0, |mask, a| mask | 1 << a.slot);
        let plan = if !registers.heaps.is_empty() {
            signature.heap_sampling(&shaders.bindings, &registers)?
        } else if registers.slots.is_empty() {
            signature.sampling(shaders.bindings.iter().map(|b| (b.number, 0)))?
        } else {
            signature.sampling(registers.slots.into_iter())?
        };
        Ok(Self {
            samples,
            format,
            depth_format,
            signature,
            plan,
            #[cfg(feature = "lab")]
            source: lab::source(img, ptr)?,
            shaders,
            tessellation,
            slots,
            stencil,
            raster: Raster {
                program: 0,
                mrt,
                cull: cull - 1,
                lines: u32::from(lines),
                depth_clamp: u32::from(depth_clamp),
                depth_only: u32::from(format == 0),
                bias,
                ccw,
                color,
                depth,
            },
        })
    }
}

#[derive(Clone, Copy)]
enum Output {
    Primary(u64),
    Surface(surfaces::Reference, u32, u32),
}

#[derive(Clone)]
pub(super) enum Pso {
    Graphics(Rc<Program>),
    Compute(Rc<Kernel>),
}

impl State {
    fn graphics(&self) -> Option<&Program> {
        match &self.program {
            Some(Pso::Graphics(program)) => Some(program),
            _ => None,
        }
    }
}

#[derive(Default, Clone)]
struct State {
    program: Option<Pso>,
    streams: [Stream; STREAMS],
    local: [memory::Reference; STREAMS + 1],
    local_slots: u32,
    limits: [u32; STREAMS],
    index: Index,
    index_count: u32,
    viewport: [f32; 6],
    scissor: [u32; 4],
    topology: u32,
    pass: bool,
    target: Option<Output>,
    extras: Vec<(surfaces::Reference, u32)>,
    depth: Option<surfaces::DepthView>,
    stencil_ref: u8,
}

#[derive(Default)]
pub(super) struct Recording {
    state: Rc<State>,
    ranges: Vec<Range<u64>>,
}
#[derive(Default)]
pub(super) struct Pipeline {
    programs: Vec<Rc<Program>>,
    kernels: Vec<Rc<Kernel>>,
    graphics_index: ShaderIndex,
    compute_index: ShaderIndex,
    budget: ShaderBudget,
    state: Rc<State>,
    ranges: Vec<Range<u64>>,
    uploaded: Vec<Range<u64>>,
    #[cfg(feature = "lab")]
    remote_uploaded: bool,
    samples: Samples,
}

impl Pipeline {
    pub(super) fn usage(&self) -> [usize; 4] {
        [
            self.programs.len(),
            self.kernels.len(),
            self.budget.spirv,
            self.budget.source,
        ]
    }

    pub fn prepare<'a>(
        &'a mut self,
        roots: &'a roots::Roots,
        img: &'a Image,
        uploads: &'a Uploads,
    ) -> Execution<'a> {
        self.samples.prepare(roots, img, uploads)
    }
    pub fn swap_state(&mut self, other: &mut Recording) {
        std::mem::swap(&mut self.state, &mut other.state);
        std::mem::swap(&mut self.ranges, &mut other.ranges);
    }
    pub fn cache(&mut self, mut program: Program) -> Option<Rc<Program>> {
        let bucket = |p: &Program| {
            ShaderIndex::bucket((
                &p.signature,
                p.format,
                p.depth_format,
                p.samples,
                &p.raster.mrt.formats,
                &p.raster.mrt.writes,
                p.raster.color,
                p.raster.depth,
                &p.shaders.vertex,
                &p.shaders.pixel,
                &p.tessellation,
            ))
        };
        if let Some(existing) = self
            .graphics_index
            .find(&self.programs, &program, bucket, |old| {
                old.format == program.format
                    && old.raster.color == program.raster.color
                    && old.depth_format == program.depth_format
                    && old.samples == program.samples
                    && old.raster.lines == program.raster.lines
                    && old.raster.depth_clamp == program.raster.depth_clamp
                    && old.raster.cull == program.raster.cull
                    && old.raster.ccw == program.raster.ccw
                    && old.raster.depth == program.raster.depth
                    && old.raster.bias == program.raster.bias
                    && old.stencil == program.stencil
                    && old.raster.mrt == program.raster.mrt
                    && old.signature == program.signature
                    && old.plan == program.plan
                    && old.shaders == program.shaders
                    && old.tessellation == program.tessellation
            })
        {
            return Some(Rc::clone(existing));
        }
        let bytes = (program.shaders.vertex.len() + program.shaders.pixel.len()) * 4
            + program
                .tessellation
                .as_ref()
                .map_or(0, |patch| patch.bytes());
        #[cfg(feature = "lab")]
        let source = program
            .source
            .as_ref()
            .map_or(0, |[vs, ps]| vs.len() + ps.len());
        #[cfg(not(feature = "lab"))]
        let source = 0;
        if !self.budget.reserve(self.programs.len(), bytes, source) {
            return None;
        }
        program.raster.program = self.programs.len() as u32 + 1;
        let entry = Rc::new(program);
        self.programs.push(Rc::clone(&entry));
        Some(entry)
    }

    pub fn clear(&mut self) {
        self.ranges.clear();
    }

    pub fn reset(&mut self, roots: &roots::Roots, ptr: u64) -> Result<()> {
        let program = (ptr != 0).then(|| roots.pipeline(ptr)).transpose()?;
        self.clear();
        self.state = Rc::new(State {
            program,
            ..State::default()
        });
        Ok(())
    }

    pub fn empty(&self) -> bool {
        self.ranges.is_empty()
    }

    pub fn invalidate(&mut self) {
        self.uploaded.clear();
    }

    pub fn upload(&mut self, raw: *mut c_void, img: &Image, buffers: &Uploads) -> Result<()> {
        #[cfg(feature = "lab")]
        self.upload_target(false);
        Self::upload_with(
            &mut self.ranges,
            &mut self.uploaded,
            img,
            buffers,
            |id, size, offset, data| {
                vk(
                    unsafe {
                        black_gpu_upload_geometry(
                            raw,
                            id,
                            size,
                            data.as_ptr(),
                            offset,
                            data.len() as u32,
                        )
                    },
                    "geometry upload",
                )
            },
        )
    }

    #[cfg(feature = "lab")]
    fn upload_target(&mut self, remote: bool) {
        if self.remote_uploaded != remote {
            self.invalidate();
            self.remote_uploaded = remote;
        }
    }
    fn merge_ranges(spans: &mut Vec<Range<u64>>) {
        spans.sort_unstable_by_key(|r| r.start);
        spans.dedup_by(|next, prev| {
            if next.start > prev.end {
                return false;
            }
            prev.end = prev.end.max(next.end);
            true
        });
    }

    fn upload_with(
        spans: &mut Vec<Range<u64>>,
        uploaded: &mut Vec<Range<u64>>,
        img: &Image,
        buffers: &Uploads,
        mut upload: impl FnMut(u32, u32, u32, &[u8]) -> Result<()>,
    ) -> Result<()> {
        // Guest memory remains mutable until submission, even after Close.
        Self::merge_ranges(spans);
        if buffers.mapped == 0 && spans == uploaded {
            return Ok(());
        }
        for span in spans.iter() {
            let id = (span.start >> 32) as u32;
            let offset = span.start as u32;
            let len = (span.end - span.start) as u32;
            let buffer = buffers.get(id)?;
            if u64::from(offset) + u64::from(len) > buffer.size as u64 {
                return Err("D3D12 buffer range outside allocation".into());
            }
            let p = img.offset(buffer.address + u64::from(offset), len as usize)?;
            upload(
                id,
                buffer.size as u32,
                offset,
                &img.mem[p..p + len as usize],
            )?;
        }
        if buffers.mapped == 0 {
            uploaded.clone_from(spans);
        }
        Ok(())
    }

    fn draw(
        &mut self,
        roots: &roots::Roots,
        memory: &mut memory::Memory,
        args: Draws,
    ) -> Result<Option<Command>> {
        let state = &self.state;
        let program = state.graphics().ok_or("Missing D3D12 graphics pipeline")?;
        let expected = program
            .tessellation
            .as_ref()
            .map_or(if program.raster.lines == 1 { 2 } else { 4 }, |patch| {
                32 + patch.points
            });
        if state.topology != expected {
            return Err("D3D12 primitive topology missing or incompatible with pipeline".into());
        }
        if !roots.matches(&program.signature, false) {
            return Err("Missing compatible D3D12 root signature".into());
        }
        if matches!(&args, Draws::Direct(a) if a.count == 0 || a.instances == 0)
            || state.viewport[2] == 0.
            || state.scissor[2] == 0
            || state.scissor[3] == 0
        {
            return Ok(None);
        }
        if let Some(span) = args.index_span(state)? {
            if state.index.id == LOCAL {
                memory.request(state.local[STREAMS], span)?;
            } else {
                let base = (u64::from(state.index.id) << 32) + u64::from(span.start);
                self.ranges
                    .push(base..base + u64::from(span.width * span.count));
            }
        }
        if Rc::strong_count(state) == 1 {
            let mut slots = program.slots & !state.local_slots;
            while slots != 0 {
                let i = slots.trailing_zeros() as usize;
                let stream = state.streams[i];
                if stream.id == 0 {
                    return Err("Missing D3D12 vertex buffer view".into());
                }
                let base = u64::from(stream.id) << 32;
                self.ranges
                    .push(base + u64::from(stream.offset)..base + u64::from(state.limits[i]));
                slots &= slots - 1;
            }
        }
        let call = Call {
            tables: roots.tables(&program.plan)?,
            state: Rc::clone(state),
            args,
        };
        Ok(Some(match state.target {
            Some(Output::Surface(key, _, _)) => key.draw(call),
            Some(Output::Primary(_)) => Command::Draw(call),
            None => state
                .depth
                .ok_or("missing D3D12 depth attachment")?
                .key
                .draw(call),
        }))
    }
}

struct Args {
    count: u32,
    instances: u32,
    first: u32,
    indexed: bool,
    base: i32,
    instance_start: u32,
}

impl Args {
    fn shift_streams(&self, streams: &mut [Stream; STREAMS], mut slots: u16) -> Result<()> {
        let start = if self.indexed {
            u32::try_from(self.base).map_err(|_| "negative D3D12 vertex base with SV_VertexID")?
        } else {
            self.first
        };
        while slots != 0 {
            let stream = &mut streams[slots.trailing_zeros() as usize];
            stream.offset = stream
                .stride
                .checked_mul(start)
                .and_then(|n| stream.offset.checked_add(n))
                .ok_or("D3D12 vertex stream offset overflow")?;
            slots &= slots - 1;
        }
        Ok(())
    }

    fn span(&self, index: Index) -> memory::Span {
        let width = if index.format == 57 { 2 } else { 4 };
        memory::Span {
            start: index.offset + self.first * width,
            count: self.count,
            width,
        }
    }
}

#[test]
fn vertex_id_offsets_only_per_vertex_streams() {
    let mut streams = [Stream {
        id: 1,
        offset: 8,
        stride: 16,
    }; STREAMS];
    let mut args = Args {
        first: 3,
        indexed: false,
        base: 0,
        count: 3,
        instances: 2,
        instance_start: 4,
    };
    args.shift_streams(&mut streams, 0x8001).unwrap();
    assert_eq!(
        (streams[0].offset, streams[1].offset, streams[15].offset),
        (56, 8, 56)
    );
    args.indexed = true;
    args.base = 2;
    args.shift_streams(&mut streams, 1).unwrap();
    assert_eq!(streams[0].offset, 88);
    args.base = -1;
    assert!(args.shift_streams(&mut streams, 1).is_err());
    args.base = i32::MAX;
    assert!(args.shift_streams(&mut streams, 1).is_err());
}

pub(super) struct Call {
    tables: Option<Rc<roots::Tables>>,
    state: Rc<State>,
    args: Draws,
}

impl Call {
    pub(super) fn depth_only(&self) -> bool {
        self.state.target.is_none()
    }

    pub fn execute(
        &self,
        raw: *mut c_void,
        memory: &mut memory::Memory,
        surface: *mut c_void,
        surfaces: &BTreeMap<u64, surfaces::Surface>,
        samples: &mut sampling::Execution<'_>,
    ) -> Result<()> {
        let state = &self.state;
        let program = state.graphics().unwrap();
        let depth = match state.depth {
            Some(view) => {
                view.resolve_draw(surfaces, program.raster.depth, program.stencil.writes())?
            }
            None => std::ptr::null_mut(),
        };
        let mut extra = [std::ptr::null_mut(); 7];
        for (dst, &(key, _)) in extra.iter_mut().zip(&state.extras) {
            *dst = extra_target(surfaces, key)?.draw_target()?;
        }
        let mut slots = state.local_slots & program.slots;
        while slots != 0 {
            let i = slots.trailing_zeros() as usize;
            memory.bind(raw, state.local[i], i, None)?;
            slots &= slots - 1;
        }
        if let Draws::Direct(args) = &self.args
            && args.indexed
            && state.index.id == LOCAL
        {
            memory.bind(
                raw,
                state.local[STREAMS],
                STREAMS,
                Some(args.span(state.index)),
            )?;
        }
        let mut bound = false;
        self.args.visit(state, memory, samples.image, |args| {
            if bound {
                return Self::issue(
                    raw,
                    state,
                    args,
                    program.shaders.vertex_id_streams,
                    program.stencil,
                );
            }
            bound = true;
            Self::draw(
                raw,
                &program.shaders,
                (
                    program.raster,
                    program.stencil,
                    program.tessellation.as_deref(),
                ),
                state,
                args,
                (surface, depth, extra),
                samples.resolve(
                    self.tables.as_deref(),
                    &program.shaders.bindings,
                    surfaces,
                    surface,
                )?,
            )
        })
    }
    fn draw(
        raw: *mut c_void,
        shaders: &d3d11::Program,
        (raster, stencil, tessellation): (Raster, Stencil, Option<&Tessellation>),
        state: &State,
        args: &Args,
        (surface, depth, extra): (*mut c_void, *mut c_void, [*mut c_void; 7]),
        items: &[Bound12],
    ) -> Result<()> {
        if shaders.bindings.len() != items.len() {
            return Err("incomplete D3D12 shader bindings".into());
        }
        let patch = tessellation.map(Tessellation::patch);
        vk(
            unsafe {
                black_gpu_pipeline12(
                    raw,
                    shaders.vertex.as_ptr(),
                    shaders.vertex.len() * 4,
                    shaders.pixel.as_ptr(),
                    shaders.pixel.len() * 4,
                    shaders.attributes.as_ptr(),
                    shaders.attributes.len() as u32,
                    state.streams.as_ptr(),
                    raster,
                    surface,
                    shaders.bindings.as_ptr(),
                    shaders.bindings.len() as u32,
                    depth,
                    stencil.ops,
                    extra.as_ptr(),
                    patch.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
                )
            },
            "graphics pipeline",
        )?;
        if !items.is_empty() {
            let code = unsafe { black_gpu_bind12(raw, items.as_ptr(), items.len() as u32) };
            if code != 0 {
                return Err(bind_error(code, &shaders.bindings, items));
            }
        }
        Self::issue(raw, state, args, shaders.vertex_id_streams, stencil)
    }
    fn issue(
        raw: *mut c_void,
        state: &State,
        args: &Args,
        vertex_id_streams: Option<u16>,
        stencil: Stencil,
    ) -> Result<()> {
        let mut shifted;
        let (streams, first, base) = if let Some(slots) = vertex_id_streams {
            // D3D excludes StartVertexLocation and BaseVertexLocation from SV_VertexID.
            let streams = if slots != 0 && (args.base != 0 || !args.indexed && args.first != 0) {
                shifted = state.streams;
                args.shift_streams(&mut shifted, slots)?;
                &shifted
            } else {
                &state.streams
            };
            (streams, if args.indexed { args.first } else { 0 }, 0)
        } else {
            (&state.streams, args.first, args.base)
        };
        let index = args.indexed.then_some(Index {
            base,
            ..state.index
        });
        let code = unsafe {
            black_gpu_draw_instanced(
                raw,
                state.viewport.as_ptr(),
                streams.as_ptr(),
                first,
                args.count,
                index.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
                state.limits.as_ptr(),
                state.scissor.as_ptr(),
                args.instances,
                args.instance_start,
                stencil.dynamic(state.stencil_ref),
            )
        };
        match code {
            -20001 => Err("D3D12 index buffer out of range".into()),
            -20002 => Err("D3D12 unsupported or negative vertex index".into()),
            -20003 => Err("D3D12 vertex buffer view out of range".into()),
            _ => vk(code, "draw"),
        }
    }
}

fn extra_target(
    surfaces: &BTreeMap<u64, surfaces::Surface>,
    key: surfaces::Reference,
) -> Result<&surfaces::Surface> {
    surfaces
        .get(&key.handle)
        .filter(|s| s.key == key && s.state == RENDER_TARGET)
        .ok_or_else(|| "inactive D3D12 secondary render target".into())
}

impl Graphics {
    fn extra_outputs(
        &self,
        img: &Image,
        first: Option<Output>,
        count: u32,
        ptr: u64,
        contiguous: bool,
    ) -> Result<Vec<(surfaces::Reference, u32)>> {
        if count < 2 {
            return Ok(Vec::new());
        }
        let Some(Output::Surface(key, _, 1)) = first else {
            return Err("D3D12 multiple render targets require offscreen 2D surfaces".into());
        };
        let base = &self.surfaces[&key.handle];
        if base.desc[0] != 3 || base.layers != 1 {
            return Err("invalid D3D12 first color target".into());
        }
        let mut extras = Vec::with_capacity(count as usize - 1);
        let mut push = |handle| {
            let s = self
                .surfaces
                .get(&img.read64(handle)?)
                .ok_or("missing D3D12 color target")?;
            if s.desc[0] != 3
                || s.layers != 1
                || s.desc[9] != 1
                || s.desc[4..7] != base.desc[4..7]
                || s.key == key
                || extras.iter().any(|&(k, _)| k == s.key)
            {
                return Err("duplicate or incompatible D3D12 color target".to_string());
            }
            extras.push((s.key, s.rtv_format(img, handle)?));
            Ok(())
        };
        if contiguous {
            for handle in self.roots.rtv_range(img.read64(ptr)?, count)?.skip(1) {
                push(handle)?;
            }
        } else {
            img.offset(ptr, count as usize * 8)?;
            for i in 1..u64::from(count) {
                push(self.roots.rtv(img.read64(ptr + i * 8)?)?)?;
            }
        }
        Ok(extras)
    }

    fn outputs(
        &self,
        img: &Image,
        count: u32,
        c: u64,
        dsv: u64,
    ) -> Result<(Option<Output>, Option<surfaces::DepthView>)> {
        let depth = if dsv == 0 {
            None
        } else {
            Some(self.depth_view(img, img.read64(dsv)?)?)
        };
        let target = if count == 1 {
            let handle = self.roots.rtv(img.read64(c)?)?;
            let resource = img.read64(handle)?;
            if let Some(surface) = self.surfaces.get(&resource) {
                Some(Output::Surface(
                    surface.key,
                    surface.rtv_format(img, handle)?,
                    surface.desc[9],
                ))
            } else if self.is(Target, resource) {
                Some(Output::Primary(resource))
            } else {
                return Err("Inactive D3D12 render target view".into());
            }
        } else {
            None
        };
        if let (Some(target), Some(depth)) = (target, depth) {
            let samples = match target {
                Output::Primary(_) => 1,
                Output::Surface(_, _, samples) => samples,
            };
            if depth.samples != samples {
                return Err("D3D12 color and depth sample counts differ".into());
            }
        }
        Ok((target, depth))
    }

    fn input(&self, va: u64, size: u32, align: u32) -> Option<(u32, u32, memory::Reference)> {
        if let Some((id, offset)) = self.uploads.locate(va, u64::from(size), u64::from(align)) {
            return Some((id, offset, memory::Reference::default()));
        }
        let (binding, offset) = self.memory.input(va, size, align)?;
        Some((LOCAL, offset, binding))
    }

    pub(super) fn graphics_command(&mut self, img: &Image, cpu: &Cpu, method: &str) -> Result<()> {
        let [b, c, d] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let sp = cpu.gpr[4];
        match method {
            "SetPipelineState" => {
                Rc::make_mut(&mut self.pipeline.state).program = Some(self.roots.pipeline(b)?);
            }
            "IASetPrimitiveTopology" if matches!(b as u32, 2 | 4 | 33..=64) => {
                Rc::make_mut(&mut self.pipeline.state).topology = b as u32;
            }
            "OMSetStencilRef" => {
                Rc::make_mut(&mut self.pipeline.state).stencil_ref = b as u8;
            }
            "OMSetRenderTargets" if b as u32 <= 8 => {
                if self.in_pass() {
                    return Err("cannot rebind targets inside a D3D12 render pass".into());
                }
                let count = b as u32;
                let (target, depth) = self.outputs(img, count.min(1), c, img.read64(sp + 40)?)?;
                let extras = self.extra_outputs(img, target, count, c, d as u32 != 0)?;
                let state = Rc::make_mut(&mut self.pipeline.state);
                state.target = target;
                state.extras = extras;
                state.depth = depth;
            }
            "IASetVertexBuffers" => {
                let first = b as u32 as usize;
                let n = c as u32 as usize;
                if first > STREAMS || n > STREAMS - first {
                    return Err("D3D12 vertex slot range".into());
                }
                if n > 0 {
                    img.offset(d, n * 16)?;
                }
                for i in 0..n {
                    let addr = d + i as u64 * 16;
                    let va = img.read64(addr)?;
                    let [size, stride] = words(img, addr + 8)?;
                    let (stream, limit, binding) = if va == 0 && size == 0 {
                        (Stream::default(), 0, memory::Reference::default())
                    } else {
                        if size == 0 || !(4..=2048).contains(&stride) || !stride.is_multiple_of(4) {
                            return Err("Invalid D3D12 vertex buffer view".into());
                        }
                        let (id, offset, binding) = self
                            .input(va, size, 4)
                            .ok_or("Invalid D3D12 vertex buffer view")?;
                        (Stream { id, offset, stride }, offset + size, binding)
                    };
                    let state = Rc::make_mut(&mut self.pipeline.state);
                    let slot = first + i;
                    state.streams[slot] = stream;
                    state.limits[slot] = limit;
                    state.local[slot] = binding;
                    state.local_slots = (state.local_slots & !(1 << slot))
                        | (u32::from(stream.id == LOCAL) << slot);
                }
            }
            "IASetIndexBuffer" => {
                let (index, count, binding) = if b == 0 {
                    (Index::default(), 0, memory::Reference::default())
                } else {
                    let va = img.read64(b)?;
                    let [size, format] = words(img, b + 8)?;
                    let width = match format {
                        57 => 2,
                        42 => 4,
                        _ => return Err("D3D12 index format".into()),
                    };
                    if !size.is_multiple_of(width) {
                        return Err("Invalid D3D12 index buffer view".into());
                    }
                    let (id, offset, binding) = self
                        .input(va, size, width)
                        .ok_or("Invalid D3D12 index buffer view")?;
                    (
                        Index {
                            id,
                            offset,
                            format,
                            base: 0,
                        },
                        size / width,
                        binding,
                    )
                };
                let state = Rc::make_mut(&mut self.pipeline.state);
                state.index = index;
                state.index_count = count;
                state.local[STREAMS] = binding;
            }
            "RSSetViewports" if b as u32 <= 1 => {
                let vp = if b as u32 == 0 {
                    [0.; 6]
                } else {
                    words::<6>(img, c)?.map(f32::from_bits)
                };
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
                    return Err("D3D12 viewport bounds".into());
                }
                Rc::make_mut(&mut self.pipeline.state).viewport =
                    if h == 0. { [0.; 6] } else { vp };
            }
            "RSSetScissorRects" if b as u32 <= 1 => {
                let rect = if b as u32 == 0 {
                    [0; 4]
                } else {
                    words::<4>(img, c)?.map(|v| v as i32)
                };
                let [left, top, right, bottom] = rect;
                if right < left || bottom < top {
                    return Err("Invalid D3D12 scissor rectangle".into());
                }
                let x = left.max(0) as u32;
                let y = top.max(0) as u32;
                Rc::make_mut(&mut self.pipeline.state).scissor =
                    [x, y, (right.max(0) as u32) - x, (bottom.max(0) as u32) - y];
            }
            "DrawInstanced" | "DrawIndexedInstanced" | "ExecuteIndirect" => {
                let (format, samples) = match self.pipeline.state.target {
                    Some(Output::Primary(resource)) if self.is(Target, resource) => {
                        (self.swap.format(), 1)
                    }
                    Some(Output::Surface(_, format, samples)) => (format, samples),
                    None => (
                        0,
                        self.pipeline
                            .state
                            .depth
                            .ok_or("missing D3D12 attachment")?
                            .samples,
                    ),
                    _ => return Err("D3D12 draw requires the active render target view".into()),
                };
                if let Some(p) = self.pipeline.state.graphics() {
                    if p.samples != samples {
                        return Err("D3D12 pipeline and render target sample counts differ".into());
                    }
                    let mrt = p.raster.mrt;
                    if p.format != format
                        || self
                            .pipeline
                            .state
                            .extras
                            .iter()
                            .map(|&(_, format)| format)
                            .ne(mrt.formats.iter().take(mrt.count as usize).skip(1).copied())
                    {
                        return Err("D3D12 pipeline and render target formats differ".into());
                    }
                    if p.depth_format != self.pipeline.state.depth.map_or(0, |view| view.format) {
                        return Err("D3D12 pipeline and depth view formats differ".into());
                    }
                }
                let args = if method == "ExecuteIndirect" {
                    let Some(draws) = Draws::indirect(self, img, cpu)? else {
                        return Ok(());
                    };
                    draws
                } else {
                    let indexed = method == "DrawIndexedInstanced";
                    Draws::Direct(Args {
                        count: b as u32,
                        instances: c as u32,
                        first: d as u32,
                        indexed,
                        base: if indexed {
                            img.read64(sp + 40)? as i32
                        } else {
                            0
                        },
                        instance_start: img.read64(sp + if indexed { 48 } else { 40 })? as u32,
                    })
                };
                if let Some(cmd) = self.pipeline.draw(&self.roots, &mut self.memory, args)? {
                    self.record(cmd)?;
                }
            }
            _ => return Err(format!("Invalid D3D12 {method} arguments")),
        }
        Ok(())
    }
}
