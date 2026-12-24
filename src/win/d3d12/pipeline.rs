use super::*;
mod commands;
mod compute;
mod copy;
mod draft;
mod draws;
mod dxil;
#[path = "../../dxil/specialize.rs"]
mod fixed;
mod gather;
mod geometry;
mod instances;
mod legacy;
pub(super) use instances::BATCH;
mod record;
#[cfg(all(test, black_mac_vulkan))]
mod replay;
pub(super) mod spirv;
pub(super) use spirv::resident::counts as resident_counts;
pub(super) use draft::Draft;
use draft::ShaderIndex;
use draws::Draws;
#[cfg(feature = "lab")]
pub(in crate::win) mod lab;
mod pass;
pub(super) use gather::gather;
pub(super) use pass::PassAhead;
pub(super) use steps::Steps;
pub(super) mod sampling;
mod state;
mod steps;
mod tessellation;
pub(super) use compute::{Dispatch, Kernel, clear_rects};
use d3d11::{Attribute, Index, STREAMS, Stream};
use sampling::Bound12;
pub(super) use sampling::Execution;
use sampling::Samples;
use state::Stencil;
use std::{ops::Range, sync::Arc};
use tessellation::{Patch, Tessellation};

const LOCAL: u32 = u32::MAX;
// A program ID also indexes MRT render passes, bounded by MAX_PROGRAMS12 in native/draw.h.
const MAX_PROGRAMS: usize = 1 << 17;
const MAX_SPIRV: usize = 512 << 20;
const MAX_SOURCE: usize = 512 << 20;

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

// Shared with native/draw.h: Raster::lines selects a triangle strip.
const TRIANGLE_STRIP: u32 = 2;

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
    bias_clamp: f32,
}

unsafe extern "C" {
    fn black_gpu_pass12(raw: *mut c_void, discard: u32);
    fn black_gpu_topology12(raw: *mut c_void, topology: u32, strip: u32) -> i32;
    fn black_gpu_pass_ahead12(
        raw: *mut c_void,
        depth: *mut c_void,
        unwritten: u32,
        dead: *mut c_void,
    );
    fn black_gpu_pass_colors12(raw: *mut c_void, touched: u32);
    fn black_target_extent12(raw: *const c_void, size: *mut u32);
    fn black_final_copy12(raw: *mut c_void, surface: *mut c_void) -> i32;
    fn black_final_copied12(raw: *mut c_void, surface: *mut c_void);
    fn black_gpu_hold_upload12(
        raw: *mut c_void,
        id: u32,
        capacity: u32,
        end: u32,
        fresh: *mut i32,
    ) -> i32;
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
    fn black_vertex_error12() -> *const std::ffi::c_char;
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
        blend: *const u32,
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
    instances: std::sync::OnceLock<Option<d3d11::Program>>,
    samples: u32,
    format: u32,
    depth_format: u32,
    signature: roots::InputSignature,
    plan: roots::SamplingPlan,
    shaders: d3d11::Program,
    tessellation: Option<Box<Tessellation>>,
    native: Option<dxil::Native>,
    // The general form of a DXBC pair, built once a descriptor needs it.
    general: std::sync::OnceLock<Result<dxil::Native>>,
    registers: Option<Box<[(u32, u32)]>>,
    raster: Raster,
    stencil: Stencil,
    slots: u32,
    #[cfg(feature = "lab")]
    source: Option<[Box<[u8]>; 2]>,
}

impl Program {
    // The same test as the native pipeline. Any stencil operation counts.
    fn writes_depth(&self) -> bool {
        self.raster.depth & 16 != 0 || self.stencil.ops != 0
    }

    /// A bit for each color target that it writes, and `DEPTH_TOUCHED12`.
    fn touches(&self) -> u32 {
        let mrt = &self.raster.mrt;
        let colors = if mrt.count == 0 {
            u32::from(self.raster.color & 15 != 0)
        } else {
            let written = (0..8).filter(|&i| mrt.writes[i] & 15 != 0);
            written.fold(0, |mask, i| mask | 1 << i)
        };
        colors | u32::from(self.raster.depth > 1 || self.stencil.ops != 0) << 8
    }

    fn parse(
        signature: &roots::Named,
        img: &dyn Guest,
        ptr: u64,
        raw: *mut c_void,
        caps: &features::Caps,
    ) -> Result<(Self, Option<spirv::Blueprint>)> {
        // Windows x64 D3D12_GRAPHICS_PIPELINE_STATE_DESC. Padding and inactive render targets are undefined.
        let desc = img.bytes(ptr, 656)?;
        let fixed = state::State::read(desc);
        let parse =
            |tokens| Self::parse_desc(signature, img, ptr, raw, caps, &fixed, desc, tokens);
        let (mut program, blueprint) = parse(false)
            .or_else(|error| {
                let vs = img.read64(ptr + 8)?;
                let len = img.read64(ptr + 16)? as usize;
                let bytes = img.bytes(vs, len).map_err(|_| error.clone())?;
                if cfg!(feature = "lab") && std::env::var_os("BLACK_LAB_DIR").is_some()
                    || !crate::dxil::convertible(bytes)
                {
                    return Err(error);
                }
                parse(true).map_err(|general| format!("{error} | converted: {general}"))
            })
            .inspect_err(|_| eprintln!("compat {}", fixed.record(desc)))?;
        if let Some(native) = &mut program.native {
            native.pipeline.record = Some(fixed.record(desc).into());
        }
        Ok((program, blueprint))
    }

    #[allow(clippy::too_many_arguments)]
    fn parse_desc(
        signature: &roots::Named,
        img: &dyn Guest,
        ptr: u64,
        raw: *mut c_void,
        caps: &features::Caps,
        fixed: &state::State,
        desc: &[u8],
        tokens: bool,
    ) -> Result<(Self, Option<spirv::Blueprint>)> {
        let elements = words::<1>(img, ptr + 560)?[0];
        let signature = signature.graphics(elements != 0)?;
        let depth_format = fixed.depth_format();
        if fixed.no_color() && std::env::var_os("BLACK_LOG").is_some() {
            eprintln!(
                "compat depth_pass12 ps_present={} ps_bytes={} {}",
                u8::from(img.read64(ptr + 24)? != 0),
                img.read64(ptr + 32)?,
                fixed.record(desc)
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
            .validate_colors(&fixed.colors(desc))
            .map_err(|errors| format!("Unsupported D3D12 graphics pipeline state {errors:?}"))?;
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
        // The depth clip switch is optional on Vulkan. Preserve rasterization
        // and the depth test when the host can only clip to the depth range.
        let depth_clamp = depth_clamp && caps.depth_clamp();
        let pixel = if format == 0 && img.read64(ptr + 24)? == 0 && img.read64(ptr + 32)? == 0 {
            None
        } else {
            Some(ptr + 24)
        };
        let stages = dxil::Stages::read(img, ptr, raw, elements, tokens)?;
        if stages.is_none() && fixed.0[2] != 0 {
            return Err("geometry shaders require DXIL".into());
        }
        let tessellation = (patches && stages.is_none())
            .then(|| Tessellation::parse(img, ptr))
            .transpose()?;
        let mut registers = d3d11::Registers12::default();
        enum Compiled {
            Dxil(dxil::Stages),
            Legacy(d3d11::Program),
        }
        let compiled = match stages {
            #[cfg(feature = "lab")]
            Some(stages) if std::env::var_os("BLACK_LAB_DIR").is_some() => {
                Compiled::Legacy(stages.display(&mut registers)?)
            }
            Some(stages) => Compiled::Dxil(stages),
            None => Compiled::Legacy(d3d11::Program::compile(
                img,
                ptr + 8,
                pixel,
                (img.read64(ptr + 552)?, elements, patches),
                raw,
                &mut registers,
            )?),
        };
        let shaders = match &compiled {
            Compiled::Dxil(stages) => &stages.layout,
            Compiled::Legacy(program) => program,
        };
        // An absent fragment output leaves the corresponding Vulkan color value undefined.
        let color = if mrt.count > 0 {
            for (write, output) in mrt.writes.iter_mut().zip(shaders.color_masks) {
                if *write & output == 0 {
                    *write = 0;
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
        let raster = Raster {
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
            bias_clamp: 0.,
        };
        let slots12 = std::mem::take(&mut registers.slots);
        let general = registers.heaps.is_empty().then(|| slots12.clone().into());
        registers.slots = slots12;
        let (shaders, plan, native, blueprint) = match compiled {
            Compiled::Dxil(stages) => {
                let (layout, native, blueprint) = stages.draft(
                    raw,
                    &signature,
                    raster,
                    (format, depth_format),
                    samples,
                    stencil,
                )?;
                let plan = native.pipeline.plan();
                (layout, plan, Some(native), Some(blueprint))
            }
            Compiled::Legacy(legacy) => {
                let plan = if !registers.heaps.is_empty() {
                    signature.heap_sampling(&legacy.bindings, &registers)?
                } else if registers.slots.is_empty() {
                    signature.sampling(legacy.bindings.iter().map(|b| (b.number, 0)))?
                } else {
                    signature.sampling(registers.slots.into_iter())?
                };
                (legacy, plan, None, None)
            }
        };
        let program = Self {
            instances: Default::default(),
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
            native,
            general: Default::default(),
            registers: general,
            raster,
        };
        Ok((program, blueprint))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Output {
    Primary(u64),
    Surface(surfaces::Reference, u32, u32, u32),
}

#[derive(Clone)]
pub(super) enum Pso {
    Graphics(Arc<Program>),
    Compute(Arc<Kernel>),
}

impl Pso {
    /// Has the device pipeline built, if only its shaders are there. Any thread
    /// may ask while the device lives, and none waits.
    pub(super) fn warm(&self) {
        let native = match self {
            Self::Graphics(program) => program.native.as_ref().map(|native| &native.pipeline),
            Self::Compute(kernel) => kernel.native(),
        };
        if let Some(native) = native {
            native.warm();
        }
    }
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
    pass: Option<pass::Pass>,
    target: Option<Output>,
    extras: Vec<(surfaces::Reference, u32)>,
    depth: Option<surfaces::DepthView>,
    stencil_ref: u8,
    blend: Option<[u32; 4]>,
}

impl State {
    fn strip(&self) -> bool {
        matches!(self.topology, 3 | 5)
    }

    /// Direct3D 12 leaves alone the bound targets that the pipeline does not
    /// declare. Returns the state without them when there are any.
    fn declared(&self) -> Option<State> {
        let program = self.graphics()?;
        let mut colors = program.raster.mrt.count as usize;
        if colors < 2 {
            colors = usize::from(program.format != 0);
        }
        let bound = usize::from(self.target.is_some()) + self.extras.len();
        let depth = program.depth_format == 0 && self.depth.is_some();
        // A pipeline without attachments still needs the native raster path.
        if colors >= bound && !depth || colors == 0 && depth && program.native.is_none() {
            return None;
        }
        let mut state = self.clone();
        if colors == 0 {
            state.target = None;
        }
        state.extras.truncate(colors.saturating_sub(1));
        if depth {
            state.depth = None;
        }
        Some(state)
    }

    // Direct3D numbers lists and strips from one, Vulkan from zero.
    fn vulkan_topology(&self) -> u32 {
        const PATCH_LIST: u32 = 10;
        if self.topology > 32 {
            PATCH_LIST
        } else {
            self.topology - 1
        }
    }
}

#[derive(Default)]
pub(super) struct Recording {
    state: Arc<State>,
    ranges: Vec<Range<u64>>,
}
impl Recording {
    pub(super) fn in_pass(&self) -> bool {
        self.state.pass.is_some()
    }
}
#[derive(Default)]
pub(super) struct Pipeline {
    programs: Vec<Arc<Program>>,
    kernels: Vec<Arc<Kernel>>,
    graphics_index: ShaderIndex,
    compute_index: ShaderIndex,
    budget: ShaderBudget,
    state: Arc<State>,
    // The last state with undeclared targets, and the one its draws use.
    declared: Option<[Arc<State>; 2]>,
    ranges: Vec<Range<u64>>,
    uploaded: Vec<Range<u64>>,
    selected: Vec<Range<u64>>,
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
        img: &'a dyn Guest,
        uploads: &'a Uploads,
    ) -> Execution<'a> {
        self.samples.prepare(roots, img, uploads)
    }
    /// Writes the descriptors that a program put into its heaps, before the
    /// lists that use them come.
    pub(super) fn look_ahead(
        &mut self,
        gpu: *mut c_void,
        roots: &roots::Roots,
        image: &dyn Guest,
        uploads: &Uploads,
        (surfaces, memory): (&surfaces::Surfaces, &mut memory::Memory),
        stop: &dyn Fn() -> bool,
    ) -> Result<bool> {
        let mut cx = spirv::resident::Context {
            image,
            uploads,
            surfaces,
            memory,
            stamp: 0,
        };
        self.samples.look_ahead(gpu, roots, &mut cx, stop)
    }
    /// Starts another command list.
    pub fn begin(&mut self) {
        self.samples.begin();
    }
    /// The state that a draw executes with.
    fn effective(&mut self) -> Arc<State> {
        if let Some([bound, declared]) = &self.declared
            && Arc::ptr_eq(bound, &self.state)
        {
            return Arc::clone(declared);
        }
        match self.state.declared() {
            Some(state) => {
                let state = Arc::new(state);
                self.declared = Some([Arc::clone(&self.state), Arc::clone(&state)]);
                state
            }
            None => Arc::clone(&self.state),
        }
    }

    pub fn swap_state(&mut self, other: &mut Recording) {
        std::mem::swap(&mut self.state, &mut other.state);
        std::mem::swap(&mut self.ranges, &mut other.ranges);
    }
    pub fn clear(&mut self) {
        self.ranges.clear();
    }

    pub fn reset(&mut self, roots: &roots::Roots, ptr: u64) -> Result<()> {
        let program = (ptr != 0).then(|| roots.pipeline(ptr)).transpose()?;
        self.clear();
        self.state = Arc::new(State {
            program,
            ..State::default()
        });
        Ok(())
    }

    pub fn empty(&self) -> bool {
        self.ranges.is_empty()
    }

    pub fn take_ranges(&mut self) -> Vec<Range<u64>> {
        std::mem::take(&mut self.ranges)
    }

    pub fn put_ranges(&mut self, ranges: Vec<Range<u64>>) {
        self.ranges = ranges;
    }

    pub fn swap_ranges(&mut self, ranges: &mut Vec<Range<u64>>) {
        std::mem::swap(&mut self.ranges, ranges);
    }

    /// A buffer or texture is gone.
    pub(super) fn forget(&mut self) {
        self.samples.forget();
    }

    pub fn invalidate(&mut self) {
        self.uploaded.clear();
    }

    pub fn upload(
        &mut self,
        raw: *mut c_void,
        img: &dyn Guest,
        buffers: &Uploads,
        commands: &[Command],
    ) -> Result<()> {
        #[cfg(feature = "lab")]
        self.upload_target(false);
        static TIGHT: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
            std::env::var_os("BLACK_TIGHT_UPLOADS").is_none_or(|v| v != "0")
        });
        let spans = if *TIGHT
            && self
                .ranges
                .iter()
                .any(|span| span.end - span.start >= 256 << 10)
            && geometry::select(&mut self.selected, commands, img, buffers)?
        {
            &mut self.selected
        } else {
            &mut self.ranges
        };
        Self::merge_ranges(spans);
        // The pages only have to reach as far as the list reads.
        let mut fresh = false;
        for of in spans.chunk_by(|a, b| a.start >> 32 == b.start >> 32) {
            let id = (of[0].start >> 32) as u32;
            let size = buffers.get(id)?.size;
            let end = of[of.len() - 1].end - (u64::from(id) << 32);
            if end > size as u64 {
                return Err("D3D12 buffer range outside allocation".into());
            }
            let mut moved = 0;
            let rc =
                unsafe { black_gpu_hold_upload12(raw, id, size as u32, end as u32, &mut moved) };
            vk(rc, "geometry page")?;
            fresh |= moved != 0;
        }
        if fresh {
            self.uploaded.clear();
        }
        Self::upload_with(
            spans,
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
        img: &dyn Guest,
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
            let data = img.bytes(buffer.address + u64::from(offset), len as usize)?;
            upload(id, buffer.size as u32, offset, data)?;
        }
        if buffers.mapped == 0 {
            uploaded.clone_from(spans);
        }
        Ok(())
    }

    fn draw(
        &mut self,
        roots: &mut roots::Roots,
        memory: &mut memory::Memory,
        args: Draws,
    ) -> Result<Option<Command>> {
        let state = self.effective();
        // No recorded draw holds a new state yet, only this list and this handle.
        let fresh = Arc::strong_count(&state) == 2;
        let Some(tables) = self.check_draw(roots, Some(memory), &state, fresh, &args)? else {
            return Ok(None);
        };
        state.draw(tables, args).map(Some)
    }

    /// Checks a draw against everything but its targets. Returns the root tables
    /// that it uses, or None if it draws nothing. Without `memory` the device
    /// itself has to keep to the vertex buffers.
    fn check_draw(
        &mut self,
        roots: &mut roots::Roots,
        memory: Option<&mut memory::Memory>,
        state: &State,
        fresh: bool,
        args: &Draws,
    ) -> Result<Option<Option<Arc<roots::Tables>>>> {
        let Some(program) = state.graphics() else {
            return Ok(None);
        };
        let expected = program
            .tessellation
            .as_ref()
            .map_or(if program.raster.lines == 1 { 2 } else { 4 }, |patch| {
                32 + patch.points
            });
        let expected = match &program.native {
            Some(n) if n.points != 0 => 32 + n.points,
            _ => expected,
        };
        // The pipeline fixes the primitive class. Each draw selects a list or a strip.
        let class = match state.topology {
            3 => 2,
            5 => 4,
            other => other,
        };
        if class != expected || (state.topology == 3 && program.native.is_none()) {
            return Err(format!(
                "D3D12 primitive topology {} incompatible with pipeline topology {expected}",
                state.topology
            ));
        }
        if !roots.matches(&program.signature, false) {
            return Err("Missing compatible D3D12 root signature".into());
        }
        if matches!(args, Draws::Direct(a) if a.count == 0 || a.instances == 0)
            || state.viewport[2] == 0.
            || state.scissor[2] == 0
            || state.scissor[3] == 0
        {
            return Ok(None);
        }
        if let Some(span) = args.index_span(state)? {
            if state.index.id == LOCAL {
                if let Some(memory) = memory {
                    memory.request(state.local[STREAMS], span)?;
                }
            } else {
                let base = (u64::from(state.index.id) << 32) + u64::from(span.start);
                self.ranges
                    .push(base..base + u64::from(span.width * span.count));
            }
        }
        if fresh {
            let mut slots = program.slots & !state.local_slots;
            while slots != 0 {
                let i = slots.trailing_zeros() as usize;
                let stream = state.streams[i];
                if stream.id == 0 {
                    // The backend binds nothing there and the shader reads zero.
                    if program.native.is_none() {
                        return Err(format!(
                            "Missing D3D12 vertex buffer view: slot={i} slots={:#x}",
                            program.slots
                        ));
                    }
                    slots &= slots - 1;
                    continue;
                }
                let base = u64::from(stream.id) << 32;
                self.ranges
                    .push(base + u64::from(stream.offset)..base + u64::from(state.limits[i]));
                slots &= slots - 1;
            }
        }
        roots.tables(&program.plan).map(Some)
    }
}

impl State {
    /// The command for a draw that passed all checks.
    fn draw(self: &Arc<Self>, tables: Option<Arc<roots::Tables>>, args: Draws) -> Result<Command> {
        let call = Call {
            instances: None,
            discard: 0,
            end_discard: false,
            tables,
            state: Arc::clone(self),
            args,
        };
        Ok(match self.target {
            Some(Output::Surface(key, _, _, _)) => key.draw(call),
            Some(Output::Primary(_)) => Command::Draw(call),
            None if self.depth.is_none()
                && self.graphics().is_some_and(|program| {
                    program.native.is_some() && program.format == 0 && program.depth_format == 0
                }) =>
            {
                Command::Draw(call)
            }
            None => self
                .depth
                .ok_or("missing D3D12 depth attachment")?
                .key
                .draw(call),
        })
    }
}

#[derive(Clone, Copy, PartialEq)]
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
    instances: Option<Box<instances::Block>>,
    discard: u32,
    end_discard: bool,
    tables: Option<Arc<roots::Tables>>,
    state: Arc<State>,
    args: Draws,
}

impl Call {
    pub(super) fn depth_only(&self) -> bool {
        self.state.target.is_none() && self.state.depth.is_some()
    }

    pub(super) fn attachmentless(&self) -> bool {
        self.state.target.is_none() && self.state.depth.is_none()
    }

    pub fn execute(
        &self,
        raw: *mut c_void,
        memory: &mut memory::Memory,
        surface: *mut c_void,
        surfaces: &surfaces::Surfaces,
        samples: &mut sampling::Execution<'_>,
    ) -> Result<()> {
        if self.discard != 0 {
            unsafe { black_gpu_pass12(raw, self.discard) };
        }
        let result = if let Some(block) = &self.instances {
            self.emit_block(raw, memory, surfaces, samples, block)
        } else {
            self.execute_draw(
                raw,
                memory,
                surface,
                surfaces,
                samples,
                self.tables.as_ref(),
            )
        };
        if self.end_discard || result.is_err() {
            unsafe { black_gpu_pass12(raw, 0) };
        }
        result
    }

    fn execute_draw(
        &self,
        raw: *mut c_void,
        memory: &mut memory::Memory,
        surface: *mut c_void,
        surfaces: &surfaces::Surfaces,
        samples: &mut sampling::Execution<'_>,
        tables: Option<&Arc<roots::Tables>>,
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
        let by_slice = program.native.as_ref().is_some_and(|n| n.pipeline.by_slice);
        let mut attachments = surfaces::Attachments::new(raw);
        let depth = match state.depth {
            Some(view) if view.layers > 1 && !by_slice => {
                attachments.join(surfaces, view.key, view.layers, view.format)?
            }
            _ => depth,
        };
        let surface = match state.target {
            Some(Output::Surface(key, format, _, layers)) if layers > 1 && !by_slice => {
                for (dst, &(key, fmt)) in extra.iter_mut().zip(&state.extras) {
                    *dst = attachments.join(surfaces, key, layers, fmt)?;
                }
                attachments.join(surfaces, key, layers, format)?
            }
            None if self.depth_only() => depth,
            _ => surface,
        };
        let mut slots = state.local_slots & program.slots;
        while slots != 0 {
            let i = slots.trailing_zeros() as usize;
            memory.bind(raw, state.local[i], i, None)?;
            slots &= slots - 1;
        }
        if state.index.id == LOCAL {
            let span = match &self.args {
                Draws::Direct(args) if args.indexed => Some(args.span(state.index)),
                Draws::Device { indexed: true } => Some(Draws::index_view(state)),
                _ => None,
            };
            if span.is_some() {
                memory.bind(raw, state.local[STREAMS], STREAMS, span)?;
            }
        }
        let native = program.native.as_ref().or_else(|| {
            let general = program.general.get()?;
            general.as_ref().ok()
        });
        if let Some(native) = native {
            let mut copied = None;
            if let Some(copy) = &native.copy
                && matches!(state.target, Some(Output::Primary(_)))
            {
                let mut size = [0; 2];
                unsafe { black_target_extent12(raw, size.as_mut_ptr()) };
                let image =
                    self.final_copy(native, copy, tables, surfaces, memory, samples, size)?;
                if let Ok(image) = image {
                    let traded = unsafe { black_final_copy12(raw, image) };
                    if traded < 0 {
                        vk(traded, "final copy")?;
                    }
                    copied = Some(image);
                    copy::report(Ok(traded == 1));
                    if traded == 1 {
                        samples.transition();
                        return Ok(());
                    }
                } else {
                    copy::report(image.map(|_| false));
                }
            }
            // State and tables are held by the command list throughout this
            // execution. Direct SM 6.6 indices depend only on the heaps, even
            // when root constants or fixed tables change on every draw.
            let key = tables
                .filter(|_| native.pipeline.retain_indexed)
                .map(|tables| (Arc::as_ptr(state), tables.heap_ids()));
            let slices = match state.target {
                Some(Output::Surface(_, _, _, layers)) if by_slice => layers,
                None if by_slice => state.depth.map_or(1, |view| view.layers),
                _ => 1,
            };
            let (mut color, mut z) = (surface, depth);
            for slice in 0..slices {
                if slice > 0 {
                    if let Some(mut view) = state.depth {
                        view.key = view.key.relative(slice);
                        view.layers = 1;
                        z = view.resolve_draw(
                            surfaces,
                            program.raster.depth,
                            program.stencil.writes(),
                        )?;
                    }
                    if let Some(Output::Surface(first, ..)) = state.target {
                        color = extra_target(surfaces, first.relative(slice))?.draw_target()?;
                        for (dst, &(key, _)) in extra.iter_mut().zip(&state.extras) {
                            *dst = extra_target(surfaces, key.relative(slice))?.draw_target()?;
                        }
                    } else if self.depth_only() {
                        color = z;
                    }
                }
                let keep_indexed = key.is_some() && key == samples.indexed;
                native.pipeline.bind_graphics(
                    raw,
                    tables.map(Arc::as_ref),
                    samples,
                    surfaces,
                    memory,
                    &state.streams,
                    (color, z, extra),
                    program.raster,
                    keep_indexed,
                    slice,
                )?;
                samples.indexed = key;
                vk(
                    unsafe {
                        black_gpu_topology12(raw, state.vulkan_topology(), state.strip().into())
                    },
                    "primitive topology",
                )?;
                self.args.visit(state, memory, samples.image, |args| {
                    Self::issue(raw, state, args, &program.shaders, program.stencil)
                })?;
            }
            if let Some(image) = copied {
                unsafe { black_final_copied12(raw, image) };
            }
            return Ok(());
        }
        samples.end_draw_run();
        let resolved = samples
            .resolve(
                tables.map(Arc::as_ref),
                &program.shaders.bindings,
                surfaces,
                surface,
            )
            .map(|_| ());
        if let Err(cause) = resolved {
            if let Err(error) = program.general(raw) {
                return Err(format!("{cause}; {error}"));
            }
            return self.execute_draw(raw, memory, surface, surfaces, samples, tables);
        }
        let mut bound = false;
        self.args.visit(state, memory, samples.image, |args| {
            if bound {
                return Self::issue(raw, state, args, &program.shaders, program.stencil);
            }
            bound = true;
            Self::draw(
                raw,
                &program.shaders,
                (
                    Raster {
                        lines: if state.topology == 5 {
                            TRIANGLE_STRIP
                        } else {
                            program.raster.lines
                        },
                        ..program.raster
                    },
                    program.stencil,
                    program.tessellation.as_deref(),
                ),
                state,
                args,
                (surface, depth, extra),
                samples.resolve(
                    tables.map(Arc::as_ref),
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
        Self::issue(raw, state, args, shaders, stencil)
    }
    fn issue(
        raw: *mut c_void,
        state: &State,
        args: &Args,
        shaders: &d3d11::Program,
        stencil: Stencil,
    ) -> Result<()> {
        let mut shifted;
        let (streams, first, base) = if let Some(slots) = shaders.vertex_id_streams {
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
        // The DXBC vertex emitter already negates clip Y. DXIL preserves
        // Direct3D coordinates through the final vertex-processing stage.
        let mut viewport = state.viewport;
        if shaders.flip_viewport {
            viewport[1] += viewport[3];
            viewport[3] = -viewport[3];
        }
        let code = unsafe {
            black_gpu_draw_instanced(
                raw,
                viewport.as_ptr(),
                streams.as_ptr(),
                first,
                args.count,
                index.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
                state.limits.as_ptr(),
                state.scissor.as_ptr(),
                args.instances,
                args.instance_start,
                stencil.dynamic(state.stencil_ref),
                state
                    .blend
                    .as_ref()
                    .unwrap_or(&[1f32.to_bits(); 4])
                    .as_ptr(),
            )
        };
        match code {
            -20001 => Err("D3D12 index buffer out of range".into()),
            -20002 => Err("D3D12 unsupported or negative vertex index".into()),
            -20003 => {
                let reason = unsafe { std::ffi::CStr::from_ptr(black_vertex_error12()) };
                Err(format!(
                    "D3D12 unusable vertex buffer view: {}",
                    reason.to_string_lossy()
                ))
            }
            _ => vk(code, "draw"),
        }
    }
}

fn extra_target(
    surfaces: &surfaces::Surfaces,
    key: surfaces::Reference,
) -> Result<&surfaces::Surface> {
    surfaces
        .get(&key.handle)
        .filter(|s| s.key == key && s.desc[12] & 1 != 0)
        .ok_or_else(|| "inactive D3D12 secondary render target".into())
}

impl Graphics {
    pub(super) fn bind_outputs(&mut self, views: Outputs) -> Result<()> {
        if self.in_pass() {
            return Err("cannot rebind targets inside a D3D12 render pass".into());
        }
        let (target, depth) = self.first_output(views.colors.first().copied(), views.depth)?;
        let extras = self.extra_outputs(target, &views)?;
        let state = Arc::make_mut(&mut self.pipeline.state);
        state.target = target;
        state.extras = extras;
        state.depth = depth;
        Ok(())
    }
    fn extra_outputs(
        &self,
        first: Option<Output>,
        views: &Outputs,
    ) -> Result<Vec<(surfaces::Reference, u32)>> {
        let count = views.colors.len();
        if count < 2 {
            return Ok(Vec::new());
        }
        if views.contiguous {
            self.roots
                .rtv_range(views.colors[0].handle, count as u32)?
                .for_each(drop);
        }
        let Some(Output::Surface(key, _, 1, layers)) = first else {
            return Err("D3D12 multiple render targets require offscreen 2D surfaces".into());
        };
        let base = &self.surfaces[&key.handle];
        if base.desc[0] != 3 {
            return Err("invalid D3D12 first color target".into());
        }
        let mut extras = Vec::with_capacity(count - 1);
        for &view in &views.colors[1..] {
            self.roots.rtv(view.handle)?;
            let (next, format, count) = self.color_attachment(view)?;
            let s = &self.surfaces[&next.handle];
            let overlaps =
                |other: surfaces::Reference| other.serial.abs_diff(next.serial) < u64::from(layers);
            if s.desc[0] != 3
                || count != layers
                || s.desc[9] != 1
                || s.desc[4..7] != base.desc[4..7]
                || overlaps(key)
                || extras.iter().any(|&(k, _)| overlaps(k))
            {
                return Err(format!(
                    "duplicate or incompatible D3D12 color target: {:?} layers={count} after {:?} layers={layers} overlap={}",
                    s.desc,
                    base.desc,
                    overlaps(key) || extras.iter().any(|&(k, _)| overlaps(k))
                ));
            }
            extras.push((next, format));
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
        let read = |ptr| batch_args::View::load(img, img.read64(ptr)?);
        self.first_output(
            (count == 1).then(|| read(c)).transpose()?,
            (dsv != 0).then(|| read(dsv)).transpose()?,
        )
    }
    fn first_output(
        &self,
        color: Option<batch_args::View>,
        depth: Option<batch_args::View>,
    ) -> Result<(Option<Output>, Option<surfaces::DepthView>)> {
        let depth = depth.map(|v| self.depth_view(v)).transpose()?;
        let target = if let Some(view) = color {
            self.roots.rtv(view.handle)?;
            let resource = view.resource;
            if let Some(surface) = self.surfaces.get(&resource) {
                let (key, format, layers) = self.color_attachment(view)?;
                Some(Output::Surface(key, format, surface.desc[9], layers))
            } else if self.is(Target, resource) {
                Some(Output::Primary(resource))
            } else {
                return Err("Inactive D3D12 render target view".into());
            }
        } else {
            None
        };
        if let (Some(target), Some(depth)) = (target, depth) {
            let (samples, layers) = match target {
                Output::Primary(_) => (1, 1),
                Output::Surface(_, _, samples, layers) => (samples, layers),
            };
            if depth.layers != layers {
                return Err("D3D12 color and depth layer counts differ".into());
            }
            if depth.samples != samples {
                return Err("D3D12 color and depth sample counts differ".into());
            }
        }
        Ok((target, depth))
    }

    fn input(&self, va: u64, size: u32, align: u32) -> Option<(u32, u32, memory::Reference)> {
        if let Some(shared) = &self.roots.index {
            return shared.index.buffers.input(va, size, align, LOCAL);
        }
        if let Some((id, offset)) = self.uploads.locate(va, u64::from(size), u64::from(align)) {
            return Some((id, offset, memory::Reference::default()));
        }
        let (binding, offset) = self.memory.input(va, size, align)?;
        Some((LOCAL, offset, binding))
    }

    pub(super) fn set_state(&mut self, method: Method, b: u64) -> Result<()> {
        match method {
            Method::SetPipelineState => {
                // Without a pipeline Direct3D 12 drops the work that needs one.
                Arc::make_mut(&mut self.pipeline.state).program = if b == 0 {
                    imports::note("null D3D12 pipeline state");
                    None
                } else {
                    Some(self.roots.pipeline(b)?)
                };
            }
            Method::IASetPrimitiveTopology if matches!(b as u32, 2..=5 | 33..=64) => {
                Arc::make_mut(&mut self.pipeline.state).topology = b as u32;
            }
            Method::OMSetStencilRef => {
                Arc::make_mut(&mut self.pipeline.state).stencil_ref = b as u8;
            }

            _ => return Err(format!("Invalid D3D12 {method:?} arguments: {b:#x}")),
        }
        Ok(())
    }

    pub(super) fn viewport(&mut self, vp: [f32; 6]) -> Result<()> {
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
        Arc::make_mut(&mut self.pipeline.state).viewport = if h == 0. { [0.; 6] } else { vp };

        Ok(())
    }

    pub(super) fn scissor(&mut self, rect: [i32; 4]) -> Result<()> {
        let [left, top, right, bottom] = rect;
        if right < left || bottom < top {
            return Err("Invalid D3D12 scissor rectangle".into());
        }
        let x = left.max(0) as u32;
        let y = top.max(0) as u32;
        Arc::make_mut(&mut self.pipeline.state).scissor =
            [x, y, (right.max(0) as u32) - x, (bottom.max(0) as u32) - y];

        Ok(())
    }

    pub(super) fn direct_draw(
        &mut self,
        [count, instances, first]: [u32; 3],
        indexed: bool,
        base: i32,
        instance_start: u32,
    ) -> Result<()> {
        let args = Args {
            count,
            instances,
            first,
            indexed,
            base,
            instance_start,
        };
        if self.repeat_draw(args)? {
            return Ok(());
        }
        self.check_attachments()?;
        self.record_draw(Draws::Direct(args))
    }

    fn record_draw(&mut self, args: Draws) -> Result<()> {
        if let Some(cmd) = self
            .pipeline
            .draw(&mut self.roots, &mut self.memory, args)?
        {
            self.record(cmd)?;
        }

        Ok(())
    }

    /// Records indirect draws whose arguments the CPU can read.
    pub(super) fn uploaded_draws(&mut self, call: &indirect::Call) -> Result<()> {
        self.check_attachments()?;
        if let Some(draws) = Draws::indirect(self, call)? {
            self.record_draw(draws)?;
        }
        Ok(())
    }

    pub(super) fn graphics_command(
        &mut self,
        img: &Image,
        cpu: &Cpu,
        method: Method,
    ) -> Result<()> {
        let [b, c, d] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let sp = cpu.gpr[4];
        match method {
            Method::SetPipelineState | Method::IASetPrimitiveTopology | Method::OMSetStencilRef => {
                self.set_state(method, b)?
            }
            Method::OMSetBlendFactor => {
                Arc::make_mut(&mut self.pipeline.state).blend =
                    if b == 0 { None } else { Some(words(img, b)?) };
            }
            Method::OMSetRenderTargets if b as u32 <= 8 => {
                let count = b as u32;
                let contiguous = d as u32 != 0;
                let mut colors = Vec::with_capacity(count as usize);
                if contiguous && count > 0 {
                    for handle in self.roots.rtv_range(img.read64(c)?, count)? {
                        colors.push(batch_args::View::load(img, handle)?);
                    }
                } else if count > 0 {
                    img.offset(c, count as usize * 8)?;
                    for n in 0..u64::from(count) {
                        colors.push(batch_args::View::load(img, img.read64(c + n * 8)?)?);
                    }
                }
                let dsv = img.read64(sp + 40)?;
                let depth = (dsv != 0)
                    .then(|| batch_args::View::load(img, img.read64(dsv)?))
                    .transpose()?;
                self.bind_outputs(Outputs {
                    colors,
                    depth,
                    contiguous,
                })?;
            }
            Method::IASetVertexBuffers => {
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
                    self.vertex_view(first + i, va, size, stride)?;
                }
            }
            Method::IASetIndexBuffer => {
                let [size, format] = if b == 0 { [0; 2] } else { words(img, b + 8)? };
                self.index_view(if b == 0 { 0 } else { img.read64(b)? }, size, format)?;
            }
            Method::RSSetViewports if b as u32 <= 1 => {
                let vp = if b as u32 == 0 {
                    [0.; 6]
                } else {
                    words::<6>(img, c)?.map(f32::from_bits)
                };
                self.viewport(vp)?;
            }
            Method::RSSetScissorRects if b as u32 <= 1 => {
                let rect = if b as u32 == 0 {
                    [0; 4]
                } else {
                    words::<4>(img, c)?.map(|v| v as i32)
                };
                self.scissor(rect)?;
            }
            Method::DrawInstanced | Method::DrawIndexedInstanced => {
                let indexed = method == Method::DrawIndexedInstanced;
                let (base, start) = if indexed {
                    let [base, _, start, _] = words(img, sp + 40)?;
                    (base as i32, start)
                } else {
                    (0, img.read64(sp + 40)? as u32)
                };
                self.direct_draw([b as u32, c as u32, d as u32], indexed, base, start)?;
            }
            _ => return Err(format!("Invalid D3D12 {method:?} arguments")),
        }
        Ok(())
    }
}
