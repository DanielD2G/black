use super::*;
use crate::win::load::frame::Stamp;
use crate::win::xinput::BlackPad;
use d3d11::lab::{FINISH, INITIAL_INPUT, Link, MAX, append, publish, read_ack};
use dxgi::jobs::{Job, Lane};
use std::{ffi::OsStr, path::Path, time::Instant};

mod geometry;
mod readback;
#[cfg(feature = "apk")]
mod receiver;
mod resources;
#[cfg(feature = "apk")]
mod textures;
pub(in crate::win::d3d12) use resources::{Resources, Snapshot};
mod validate;
#[cfg(feature = "apk")]
pub(in crate::win) use receiver::render;

pub(in crate::win) const SETUP12: u32 = 12;
const PROGRAM: u32 = 13;
const UPLOAD: u32 = 14;
const WAIT: u32 = 16;
const PUBLISH: u32 = 17;
const TEXTURE: u32 = 18;
const TEXTURE_ROWS: u32 = TEXTURE | (1 << 11);
const DEPTH_UPLOAD: u32 = TEXTURE | (1 << 10);
const MAX_TEXTURES: usize = 1024;
const MAX_TEXTURE_BYTES: usize = 768 << 20;
const ALTERNATE_VIEW: u32 = 1 << 31;
const DROP_TEXTURE: u32 = 19;
const EXTENDED: u32 = 20;
const SURFACE: u32 = 21;
const COMPUTE_PROGRAM: u32 = 22;
const EXECUTE: u32 = 25;
const AUXILIARY: u32 = 26;
const READBACK: u32 = 27;
const EMPTY_TEXTURE: u32 = 28;
const DEPTH_PROGRAM: u32 = 29;
const EXTENDED_TEXTURE: u32 = 30;
const STENCIL_PROGRAM: u32 = 31;
const DEPTH_ONLY_PROGRAM: u32 = 32;
// Texture1D and a one-row Texture2D share storage, but cannot share a shader view.
const LINE: u32 = 1 << 8;
const LINE_TEXTURE: u32 = TEXTURE | LINE;
const LINE_MIPS: u32 = EXTENDED_TEXTURE | LINE;
const LINE_SURFACE: u32 = SURFACE | LINE;
const EMPTY_LINE: u32 = EMPTY_TEXTURE | LINE;
const X4: u32 = 1 << 9;
const MSAA_SURFACE: u32 = SURFACE | X4;
const VOLUME_SURFACE: u32 = SURFACE | (1 << 10);
const MIP_SURFACE: u32 = SURFACE | (1 << 11);
#[cfg(feature = "apk")]
const MSAA_PROGRAM: u32 = PROGRAM | X4;
#[cfg(feature = "apk")]
const MSAA_DEPTH_PROGRAM: u32 = DEPTH_PROGRAM | X4;
const OP_CLEAR: u32 = 1;
const OP_DRAW: u32 = 2;
const OP_DISPATCH: u32 = 3;
const OP_UAV: u32 = 4;
const OP_CLEAR_UAV: u32 = 5;
const OP_READBACK: u32 = 6;
const OP_CLEAR_DEPTH: u32 = 7;
const OP_RESOLVE: u32 = 8;
const OP_CLEAR_DS: u32 = 9;
const OP_COPY_DEPTH: u32 = 10;
const OP_COPY_COLOR: u32 = 11;
const OP_CLEAR_MIP: u32 = 12;
const OP_COPY_MIP: u32 = 13;
const OP_READ_MIP: u32 = 14;
const MAX_BATCH: usize = 8 << 20;
const HEADER: usize = 12;
const DRAW: usize = 84;
const MAX_SHADERS: usize = 256 << 10;
const MAX_BUFFERS: usize = 512;
const MAX_BUFFER_SIZE: u32 = 64 << 20;
const MAX_COMMANDS: usize = 32768;
const MAX_COMPUTE: usize = 1 << 20;

// A typeless resource may expose two views of the same GPU image.
fn views(format: u32) -> [u32; 2] {
    match format {
        27 => [28, 29],
        90 => [87, 91],
        48 => [49, 0],
        53 => [54, 0],
        60 => [61, 0],
        33 | 70 | 73 | 76 | 79 | 82 | 94 | 97 => [format + 1, format + 2],
        _ => [format, 0],
    }
}

fn view_bit(resource: u32, format: u32) -> u32 {
    if views(resource)[1] == format {
        ALTERNATE_VIEW
    } else {
        0
    }
}

#[derive(Clone, Copy)]
enum Pass {
    Compute(usize),
    Render,
}

type Source = [Box<[u8]>; 2];
pub(super) fn source(img: &dyn Guest, ptr: u64) -> Result<Option<Source>> {
    if std::env::var_os("BLACK_LAB_DIR").is_none() {
        return Ok(None);
    }
    let mut source = Source::default();
    for (shader, offset) in source.iter_mut().zip([8, 24]) {
        let len = img.read64(ptr + offset + 8)? as usize;
        if offset == 24 && len == 0 && img.read64(ptr + offset)? == 0 {
            continue;
        }
        if !(1..=MAX_SHADERS).contains(&len) {
            return Ok(None);
        }
        *shader = img.bytes(img.read64(ptr + offset)?, len)?.into();
    }
    Ok(Some(source))
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Idle,
    Auxiliary,
    Queued,
    Waiting,
    Ready,
    Publishing(Instant),
    Published(Option<BlackPad>),
}

unsafe extern "C" {
    fn black_lab_texture12(
        g: *mut c_void,
        surface: *mut c_void,
        heap: *mut c_void,
        base: usize,
        offset: usize,
        data: *const u8,
        len: usize,
        y: u32,
        rows: u32,
    ) -> i32;
}

#[derive(Default)]
struct Page {
    raw: *mut c_void,
    capacity: usize,
    cursor: usize,
    #[cfg(feature = "apk")]
    sequence: u32,
}

impl Page {
    #[cfg(feature = "apk")]
    fn frame(&mut self, sequence: u32) {
        if self.sequence != sequence {
            // The receiver waits for the prior GPU submission before accepting a new frame.
            self.sequence = sequence;
            self.cursor = 0;
        }
    }

    fn reserve(&mut self, gpu: *mut c_void, size: usize) -> Result<()> {
        self.cursor = self.cursor.next_multiple_of(16);
        if size > self.capacity - self.cursor {
            if !self.raw.is_null() {
                unsafe { memory::black_heap_release12(gpu, self.raw) };
                self.raw = std::ptr::null_mut();
            }
            self.cursor = 0;
            self.capacity = size
                .next_power_of_two()
                .max((self.capacity * 2).clamp(1 << 20, 64 << 20));
            vk(
                unsafe {
                    memory::black_heap_create12(gpu, 2, self.capacity as u64, 0, &mut self.raw)
                },
                "display texture upload heap",
            )?;
        }
        Ok(())
    }
}

fn needs_display(command: &Command) -> bool {
    use surfaces::Action;
    matches!(
        command,
        Command::Resolve(surfaces::Resolve { dst: Some(_), .. })
            | Command::Dispatch(_)
            | Command::GlobalUav
            | Command::Surface(surfaces::Operation {
                action: Action::Clear(..)
                    | Action::ClearDepth(..)
                    | Action::Draw(_)
                    | Action::ClearUav(..)
                    | Action::CopyImage { .. }
                    | Action::Transfer(memory::Operation::Texture { upload: false, .. }),
                ..
            })
    )
}

// Resource snapshots carry Rc references into the recording device. Only
// the transport and byte buffers may leave it for a blocking operation.
struct Transport(Option<Link>);

impl std::ops::Deref for Transport {
    type Target = Link;
    fn deref(&self) -> &Link {
        self.0.as_ref().expect("D3D12 link in use")
    }
}

impl std::ops::DerefMut for Transport {
    fn deref_mut(&mut self) -> &mut Link {
        self.0.as_mut().expect("D3D12 link in use")
    }
}

pub(in crate::win::d3d12) struct Client {
    link: Transport,
    sequence: u32,
    frames: u32,
    programs: Vec<bool>,
    kernels: Vec<bool>,
    pending_uav: bool,
    staging: Page,
    batch: Vec<u8>,
    resources: Vec<u8>,
    ranges: Vec<Range<u64>>,
    geometry_cache: geometry::GeometryCache,
    geometry_stats: Option<geometry::Stats>,
    stage: Stage,
    cooperative: bool,
    deferred: u32,
    first: Option<Instant>,
    cache: resources::Cache,
    readback: readback::Downloads,
}

fn send(link: &mut Link, data: &[u8]) -> Result<()> {
    let mut transmit = |bytes: &[u8]| {
        link.send(bytes)
            .map_err(|e| format!("D3D12 display send: {e}"))
    };
    if data.len() <= MAX {
        return transmit(data);
    }
    if data.len() > MAX_BATCH {
        return Err("D3D12 display message too large".into());
    }
    let mut header = [0u8; 12];
    header[..4].copy_from_slice(&EXTENDED.to_le_bytes());
    header[4..8].copy_from_slice(&data[4..8]);
    header[8..].copy_from_slice(&(data.len() as u32).to_le_bytes());
    transmit(&header)?;
    for block in data.chunks(MAX) {
        transmit(block)?;
    }
    Ok(())
}

impl Client {
    pub fn requires_display(
        &mut self,
        commands: &[Command],
        rendering: bool,
        storage: bool,
    ) -> Result<bool> {
        if !storage {
            return Ok(rendering || commands.iter().any(needs_display));
        }
        let mut global = false;
        for cmd in commands {
            match cmd {
                Command::Dispatch(d) if d.storage() => {}
                Command::Memory(op) if !op.texture() => {}
                Command::Surface(surfaces::Operation {
                    action:
                        surfaces::Action::Transition(..)
                        | surfaces::Action::Transfer(memory::Operation::Texture { upload: true, .. }),
                    ..
                }) => {}
                Command::GlobalUav => global = true,
                _ => return Err("mixed D3D12 buffer dispatch and display commands".into()),
            }
        }
        // Local storage and remote images never alias. Preserve global barriers on both queues.
        self.pending_uav |= global;
        // The previous local submission has completed before this list starts.
        self.staging.cursor = 0;
        Ok(false)
    }

    pub fn open(folder: &OsStr) -> Result<Box<Self>> {
        let link =
            publish(Path::new(folder)).map_err(|e| format!("Black display authorization: {e}"))?;
        Ok(Box::new(Self {
            link: Transport(Some(link)),
            sequence: 1,
            frames: 0,
            programs: vec![false; MAX_PROGRAMS],
            kernels: vec![false; MAX_PROGRAMS],
            pending_uav: false,
            staging: Page::default(),
            batch: Vec::with_capacity(HEADER + DRAW),
            resources: Vec::new(),
            ranges: Vec::new(),
            geometry_cache: geometry::GeometryCache::default(),
            geometry_stats: std::env::var_os("BLACK_LOAD_STATS")
                .is_some_and(|s| s == "1")
                .then(geometry::Stats::default),
            stage: Stage::Idle,
            cooperative: std::env::var_os("BLACK_LAB_COOPERATIVE12").is_some_and(|v| v == "1"),
            deferred: 0,
            first: None,
            cache: resources::Cache::default(),
            readback: readback::Downloads::default(),
        }))
    }
    pub fn start(&mut self, w: u32, h: u32, count: u32) -> Result<Option<BlackPad>> {
        append(&mut self.resources, [SETUP12, w, h, count, INITIAL_INPUT]);
        send(&mut self.link, &self.resources)?;
        read_ack(&mut self.link, 0)
    }
    pub fn queued(&self) -> bool {
        matches!(self.stage, Stage::Queued | Stage::Waiting | Stage::Ready)
    }
    fn control(&mut self, op: u32) -> Result<()> {
        self.resources.clear();
        append(&mut self.resources, [op, self.sequence]);
        send(&mut self.link, &self.resources)
    }
    fn program(&mut self, p: &Program) -> Result<()> {
        let r = p.raster;
        let sent = self
            .programs
            .get_mut(r.program.wrapping_sub(1) as usize)
            .ok_or("D3D12 display pipeline limit")?;
        if *sent {
            return Ok(());
        }
        let [vs, ps] = p.source.as_ref().ok_or("unsupported D3D12 lab shaders")?;
        self.resources.clear();
        append(
            &mut self.resources,
            [
                (if p.format == 0 {
                    DEPTH_ONLY_PROGRAM
                } else if p.stencil.ops != 0 {
                    STENCIL_PROGRAM
                } else if r.depth == 0 {
                    PROGRAM
                } else {
                    DEPTH_PROGRAM
                }) | if p.samples == 4 { X4 } else { 0 },
                self.sequence,
                r.program,
                r.cull | (r.lines << 2) | (r.depth_clamp << 3) | (r.mrt.count << 4),
                r.ccw,
                r.color,
                vs.len() as u32,
                ps.len() as u32,
                p.shaders.attributes.len() as u32,
            ],
        );
        if r.depth != 0 {
            append(&mut self.resources, [r.depth]);
        }
        if p.format == 0 {
            append(&mut self.resources, [r.bias.constant as u32, r.bias.slope]);
        } else if p.stencil.ops != 0 {
            append(&mut self.resources, [p.stencil.ops, p.stencil.masks]);
        }
        if r.mrt.count != 0 {
            append(&mut self.resources, [r.mrt.depth]);
            for i in 0..r.mrt.count as usize {
                append(&mut self.resources, [r.mrt.formats[i], r.mrt.writes[i]]);
            }
        }
        for attr in &p.shaders.attributes {
            append(&mut self.resources, attr.wire()?);
        }
        self.resources.extend_from_slice(vs);
        self.resources.extend_from_slice(ps);
        send(&mut self.link, &self.resources)?;
        *sent = true;
        Ok(())
    }
    fn dispatch(&mut self, d: &Dispatch, ctx: &Resources) -> Result<()> {
        let k = &d.kernel;
        if k.shader.window.is_some() {
            d.check_window(ctx.roots, ctx.image, ctx.uploads)?;
        }
        let sent = &mut self.kernels[k.id as usize - 1];
        if !*sent {
            let source = k
                .source
                .as_deref()
                .filter(|s| s.len() <= MAX_COMPUTE)
                .ok_or("missing D3D12 display compute shader")?;
            self.resources.clear();
            append(&mut self.resources, [COMPUTE_PROGRAM, self.sequence, k.id]);
            self.resources.extend_from_slice(source);
            send(&mut self.link, &self.resources)?;
            *sent = true;
        }
        let start = self.batch.len();
        append(&mut self.batch, [OP_DISPATCH, k.id]);
        append(&mut self.batch, d.groups);
        self.bind(
            ctx,
            Some(&d.tables),
            &k.shader.bindings,
            Pass::Compute(start),
        )
    }

    fn draw(
        &mut self,
        call: &Call,
        ctx: &Resources,
        surface: Option<&surfaces::Surface>,
    ) -> Result<()> {
        call.args.visit(&call.state, ctx.memory, ctx.image, |args| {
            self.draw_one(call, args, ctx, surface)
        })
    }
    fn draw_one(
        &mut self,
        call: &Call,
        args: &Args,
        ctx: &Resources,
        surface: Option<&surfaces::Surface>,
    ) -> Result<()> {
        let state = &call.state;
        let program = state.graphics().ok_or("missing D3D12 pipeline")?;
        if program.tessellation.is_some() {
            return Err("D3D12 display protocol cannot transmit tessellation shaders".into());
        }
        let (mut stream, limit) = if program.slots == 0 {
            (Stream::default(), 0)
        } else {
            (state.streams[0], state.limits[0])
        };
        if stream.id == LOCAL || (args.indexed && state.index.id == LOCAL) {
            return Err("unsupported D3D12 display device-local geometry".into());
        }
        if program.slots != 0 && !(4..=2048).contains(&stream.stride) {
            return Err(format!(
                "unsupported D3D12 display vertex stride {}",
                stream.stride
            ));
        }
        if args.instances != 1 || args.instance_start != 0 {
            return Err(format!(
                "unsupported D3D12 display instancing count={} first={}",
                args.instances, args.instance_start
            ));
        }
        if !validate::valid_draw_count(args.count, program.raster.lines) {
            return Err(format!(
                "unsupported D3D12 display draw count {}",
                args.count
            ));
        }
        if self.batch.len() + DRAW > MAX_BATCH {
            return Err("D3D12 display batch too large".into());
        }
        let [width, height] = surface.map_or(ctx.display, |s| [s.desc[4], s.desc[6]]);
        let [x, y, w, h] = state.scissor;
        if x >= width || y >= height {
            return Ok(());
        }
        geometry::record(
            &mut self.ranges,
            state,
            args,
            program.slots,
            ctx.image,
            ctx.uploads,
        )?;
        // Record upload ranges in guest coordinates first. The receiver
        // issues Vulkan draws directly, so apply the same SV_VertexID
        // adjustment as Call::issue when encoding the draw packet.
        let mut args = *args;
        if let Some(slots) = program.shaders.vertex_id_streams {
            if slots != 0 {
                let mut streams = state.streams;
                args.shift_streams(&mut streams, slots)?;
                stream = streams[0];
            }
            args.base = 0;
            if !args.indexed {
                args.first = 0;
            }
        }
        let id = match surface {
            Some(s) if call.depth_only() => self.output(s, program.depth_format, false)?,
            Some(s) => self.output(s, program.format, false)?,
            None => 0,
        };
        self.program(program)?;
        append(&mut self.batch, [OP_DRAW, id]);
        let ib = if args.indexed {
            state.index
        } else {
            Index::default()
        };
        append(
            &mut self.batch,
            [
                program.raster.program,
                stream.id,
                stream.offset,
                limit,
                ib.id,
                ib.offset,
                ib.format,
                args.base as u32,
                args.first,
                args.count,
            ],
        );
        append(&mut self.batch, state.viewport.map(f32::to_bits));
        append(&mut self.batch, [x, y, w.min(width - x), h.min(height - y)]);
        append(&mut self.batch, [stream.stride]);
        for &(key, format) in state.extras.iter() {
            let id = self.output(extra_target(ctx.surfaces, key)?, format, false)?;
            append(&mut self.batch, [id]);
        }
        if program.raster.depth != 0 {
            let depth = state.depth.ok_or("missing D3D12 display DSV")?;
            if depth.locked(program.raster.depth, program.stencil.writes()) != 0 {
                return Err("read-only D3D12 display DSV".into());
            }
            depth.resolve_draw(ctx.surfaces, program.stencil.writes())?;
            if !call.depth_only() {
                let id = self.output(&ctx.surfaces[&depth.key.handle], depth.format, false)?;
                append(&mut self.batch, [id]);
            }
            if program.stencil.ops != 0 {
                append(&mut self.batch, [state.stencil_ref as u32]);
            }
        }
        self.bind(
            ctx,
            call.tables.as_deref(),
            &program.shaders.bindings,
            Pass::Render,
        )
    }

    fn surface(&mut self, op: &surfaces::Operation, ctx: &mut Resources) -> Result<()> {
        use surfaces::Action;
        if matches!(op.action, Action::CopyImage { .. }) {
            if ctx
                .surfaces
                .get(&op.key.handle)
                .is_some_and(|s| s.desc[8] == 40)
            {
                let (src, dst, from, to) = op.copy_pair(ctx.surfaces)?;
                if src.desc[8] != 40 || (from, to) != (0, 0) {
                    return Err("invalid D3D12 display depth copy".into());
                }
                let source = self.output(src, 40, false)?;
                let target = self.output(dst, 40, true)?;
                append(&mut self.batch, [OP_COPY_DEPTH, source, target]);
                return Ok(());
            }
            let (src, dst, from, to) = op.copy_pair(ctx.surfaces)?;
            let format = dst.desc[8];
            if matches!(format, 10 | RGBA32_FLOAT)
                && src.desc[8] == format
                && [src, dst].iter().all(|s| {
                    s.desc[0] == 3
                        && s.desc[7] == 0x10001
                        && s.desc[9] == 1
                        && matches!(s.desc[12], 1 | 5)
                })
                && (from, to) == (0, 0)
            {
                let target = self.output(dst, format, true)?;
                append(&mut self.batch, [OP_COPY_COLOR]);
                self.texture(src, format)?;
                append(&mut self.batch, [target]);
                return Ok(());
            }
            return op.copy_images(None, ctx.surfaces);
        }
        let s = ctx
            .surfaces
            .get_mut(&op.key.handle)
            .filter(|s| s.key == op.key)
            .ok_or("expired D3D12 display surface")?;
        if let Action::Transition(before, after) = op.action
            && s.transition(before, after)
        {
            return Ok(());
        }
        if let Action::Transfer(copy) = &op.action {
            if s.desc[9] != 1 {
                return Err("D3D12 display transfer requires a single sample".into());
            }
            if s.desc[12] & 2 != 0 && s.desc[8] != 40 {
                return Err("unsupported D3D12 display depth copy".into());
            }
            s.copy_state(copy)?;
            if let Some((data, pitch, mip)) = ctx.memory.texture_data(ctx.image, copy)? {
                return self.replace_upload(s, data, pitch, mip);
            }
            if self.readback.size() == 0
                && let Some(image) = s.snapshot.as_deref()
                && image.copy_cpu(ctx.memory, copy)?
            {
                return Ok(());
            }
            if surfaces::float_mips(&s.desc)
                && let memory::Operation::Texture { mip, .. } = *copy
                && s.snapshot.as_ref().is_some_and(|image| image.remote())
            {
                if mip >= s.desc[7] >> 16 {
                    return Err("invalid D3D12 display readback mip".into());
                }
                let format = surfaces::mip_format(&s.desc);
                let id = self.output(s, format, false)?;
                let extent = [
                    (s.desc[4] >> mip).max(1),
                    (s.desc[6] >> mip).max(1),
                    1,
                    format,
                ];
                self.readback.register(ctx.memory, *copy, extent)?;
                append(&mut self.batch, [OP_READ_MIP, id, mip]);
                return Ok(());
            }
            if s.desc[7] >> 16 != 1 || (s.desc[0] != 4 && s.desc[7] != 0x10001) {
                return Err("unsupported D3D12 display texture readback".into());
            }
            let format = match s.desc[8] {
                9 => 10,
                27 => 28,
                90 => 87,
                f if layout::sample_family(f).is_some_and(|(base, _)| base == f) => f + 1,
                f => f,
            };
            let depth = s.desc[7] & 65535;
            self.readback
                .register(ctx.memory, *copy, [s.desc[4], s.desc[6], depth, format])?;
            if format == 40 {
                let id = self.output(s, format, false)?;
                append(&mut self.batch, [OP_READBACK, id]);
                return Ok(());
            }
            append(&mut self.batch, [OP_READBACK]);
            return self.texture(s, format);
        }
        let s = &ctx.surfaces[&op.key.handle];
        match &op.action {
            Action::ClearDepth(flags, value, reference)
                if s.state == 0x10 && matches!(s.desc[8], 19 | 20) =>
            {
                let id = self.output(s, 20, *flags == 3)?;
                append(
                    &mut self.batch,
                    [OP_CLEAR_DS, id, *flags, value.to_bits(), *reference as u32],
                );
            }
            Action::ClearDepth(1, value, _) if s.state == 0x10 && matches!(s.desc[8], 39 | 40) => {
                let id = self.output(s, 40, true)?;
                append(&mut self.batch, [OP_CLEAR_DEPTH, id, value.to_bits()]);
            }
            Action::Clear(format, color) if s.state == RENDER_TARGET => {
                let id = self.output(s, *format, true)?;
                append(
                    &mut self.batch,
                    [OP_CLEAR, id | view_bit(s.desc[8], *format)],
                );
                append(&mut self.batch, color.map(f32::to_bits));
            }
            Action::Draw(call)
                if s.state == RENDER_TARGET || (s.state == 0x10 && call.depth_only()) =>
            {
                self.draw(call, ctx, Some(s))?
            }
            Action::Uav if s.state == surfaces::UAV => (),
            Action::ClearUav(view, color, rects) => {
                s.check_clear_target(view.desc[0])?;
                if view.desc[1] == 8 && (view.desc[2] != 0 || view.desc[3] != s.desc[7] & 65535) {
                    return Err("partial volume clears require local D3D12 execution".into());
                }
                if surfaces::float_mips(&s.desc) {
                    if !rects.is_empty() {
                        return Err("unsupported D3D12 display mip rectangles".into());
                    }
                    let id = self.output(s, view.desc[0], false)?;
                    append(&mut self.batch, [OP_CLEAR_MIP, id, view.mip()]);
                    append(&mut self.batch, color.map(f32::to_bits));
                    return Ok(());
                }
                let id = self.output(s, view.desc[0], rects.is_empty())?;
                append(&mut self.batch, [OP_CLEAR_UAV, id]);
                append(&mut self.batch, color.map(f32::to_bits));
                append(&mut self.batch, [rects.len() as u32]);
                for rect in rects {
                    append(&mut self.batch, *rect);
                }
            }
            _ => return Err("unsupported D3D12 display surface operation or state".into()),
        }
        Ok(())
    }
    pub fn execute(
        &mut self,
        pipeline: &mut Pipeline,
        mut ctx: Resources,
        commands: &[Command],
        mut state: u32,
        rendering: bool,
    ) -> Result<bool> {
        if state != PRESENT || self.stage != Stage::Idle {
            return Err("invalid D3D12 lab target".into());
        }
        self.ranges.clear();
        self.batch.clear();
        append(
            &mut self.batch,
            [
                if rendering { EXECUTE } else { AUXILIARY },
                self.sequence,
                0,
            ],
        );
        let mut cleared = false;
        if commands.len() + usize::from(self.pending_uav) > MAX_COMMANDS {
            return Err("too many D3D12 display commands".into());
        }
        if self.pending_uav {
            append(&mut self.batch, [OP_UAV]);
            self.pending_uav = false;
        }
        for cmd in commands {
            if self.batch.len() > MAX_BATCH {
                return Err("D3D12 display batch too large".into());
            }
            match cmd {
                Command::Barrier { before, after }
                    if *before == state
                        && matches!(
                            *after,
                            PRESENT | RENDER_TARGET | COPY_SOURCE | RESOLVE_DEST
                        ) =>
                {
                    state = *after
                }
                Command::Clear(rgba) if state == RENDER_TARGET => {
                    cleared = true;
                    append(&mut self.batch, [OP_CLEAR, 0]);
                    append(&mut self.batch, rgba.map(f32::to_bits));
                }
                Command::Draw(call) if state == RENDER_TARGET => {
                    // FLIP_DISCARD can start with a blit. Never expose stale pixels outside its coverage.
                    if !cleared {
                        append(&mut self.batch, [OP_CLEAR, 0, 0, 0, 0, 0]);
                        cleared = true;
                    }
                    self.draw(call, &ctx, None)?
                }
                Command::Memory(copy) if state == COPY_SOURCE && cleared => {
                    self.readback.register(
                        ctx.memory,
                        *copy,
                        [ctx.display[0], ctx.display[1], 1, RGBA8],
                    )?;
                    append(&mut self.batch, [OP_READBACK, 0]);
                }
                Command::Resolve(op) => {
                    if op.subresource != 0 {
                        return Err(
                            "nonzero resolve subresources require local D3D12 execution".into()
                        );
                    }
                    let (src, dst) = op.validate(ctx.surfaces, state)?;
                    let source = self.output(src, op.format, false)?;
                    let target = match dst {
                        Some(s) if s.desc[12] & 1 != 0 => self.output(s, op.format, true)?,
                        Some(_) => return Err("display resolve requires a render target".into()),
                        None if rendering => {
                            cleared = true;
                            0
                        }
                        None => return Err("display resolve in auxiliary batch".into()),
                    };
                    append(&mut self.batch, [OP_RESOLVE, source, target, op.format]);
                }
                Command::Surface(op) => self.surface(op, &mut ctx)?,
                Command::Dispatch(d) => self.dispatch(d, &ctx)?,
                Command::GlobalUav => append(&mut self.batch, [OP_UAV]),
                _ => return Err("unsupported D3D12 lab command or resource state".into()),
            }
        }
        if cleared != rendering || state != PRESENT || self.batch.len() > MAX_BATCH {
            return Err("incomplete D3D12 lab command list".into());
        }
        if self.batch.len() == HEADER {
            return Ok(false);
        }
        if !self.ranges.is_empty() {
            self.upload_geometry(pipeline, &ctx)?;
        }
        self.batch[8..12].copy_from_slice(&self.readback.size().to_le_bytes());
        self.stage = if rendering {
            Stage::Queued
        } else {
            Stage::Auxiliary
        };
        Ok(true)
    }
    pub fn submit(&mut self, lane: Option<&mut Lane>) -> Result<Option<Job>> {
        let start = self.geometry_stats.as_ref().map(|_| Stamp::now());
        let Some(lane) = lane else {
            send(&mut self.link, &self.batch)?;
            self.sent(start);
            return Ok(None);
        };
        let mut link = self.link.0.take().ok_or("missing D3D12 transport")?;
        let batch = std::mem::take(&mut self.batch);
        Ok(Some(lane.start(true, move || {
            let result = send(&mut link, &batch);
            move |sys: &mut System| {
                let client = sys
                    .gpu12
                    .swap
                    .remote
                    .as_mut()
                    .ok_or("missing D3D12 display")?;
                client.link.0 = Some(link);
                client.batch = batch;
                result?;
                client.sent(start);
                Ok(())
            }
        })))
    }

    fn sent(&mut self, start: Option<Stamp>) {
        if let (Some(stats), Some(start)) = (&mut self.geometry_stats, start) {
            stats.batch.add(start, Stamp::now());
            stats.batch_bytes += self.batch.len() as u64;
        }
    }

    pub fn wait_job(&mut self, lane: &mut Lane) -> Result<Option<Job>> {
        self.feedback_job(lane, false, None)
    }

    pub fn present_job(&mut self, lane: &mut Lane, start: Option<Stamp>) -> Result<Option<Job>> {
        self.feedback_job(lane, true, start)
    }

    fn feedback_job(
        &mut self,
        lane: &mut Lane,
        present: bool,
        start: Option<Stamp>,
    ) -> Result<Option<Job>> {
        let mut link = self.link.0.take().ok_or("missing D3D12 transport")?;
        let mut downloads = std::mem::take(&mut self.readback);
        let sequence = self.sequence;
        let stage = self.stage;
        Ok(Some(lane.start(present, move || {
            let result = (|| {
                let control = |link: &mut Link, op| {
                    let mut header = Vec::with_capacity(8);
                    append(&mut header, [op, sequence]);
                    send(link, &header)
                };
                if !present && stage == Stage::Queued {
                    control(&mut link, WAIT)?;
                }
                if stage == Stage::Waiting
                    || !present && matches!(stage, Stage::Auxiliary | Stage::Queued)
                {
                    downloads.buffer(&mut link, sequence)?;
                    if read_ack(&mut link, sequence)?.is_some() {
                        return Err("unexpected D3D12 fence feedback".to_owned());
                    }
                }
                if !present {
                    return Ok(None);
                }
                control(&mut link, PUBLISH)?;
                if stage != Stage::Waiting {
                    downloads.buffer(&mut link, sequence)?;
                }
                read_ack(&mut link, sequence)
            })();
            move |sys: &mut System| {
                let g = &mut sys.gpu12;
                let client = g.swap.remote.as_mut().ok_or("missing D3D12 display")?;
                client.link.0 = Some(link);
                client.readback = downloads;
                let pad = result?;
                client.readback.apply(&mut g.memory)?;
                if present {
                    client.submit_stats();
                    client.commit_present()?;
                } else if stage == Stage::Auxiliary {
                    client.advance()?;
                } else if matches!(stage, Stage::Queued | Stage::Waiting) {
                    client.stage = Stage::Ready;
                }
                g.retire_submission();
                if present {
                    sys.finish_present12(start, pad);
                }
                Ok(())
            }
        })))
    }

    pub fn complete(&mut self, wait: bool, mem: &mut memory::Memory) -> Result<i32> {
        if let Stage::Publishing(start) = self.stage {
            if let Some(stats) = &mut self.geometry_stats {
                stats.polls += 1;
            }
            let mut ack = [0; 24];
            if !self
                .link
                .receive_exact(&mut ack, wait)
                .map_err(|e| format!("D3D12 present: {e}"))?
            {
                if start.elapsed().as_secs() >= 5 {
                    return Err("D3D12 present timeout".into());
                }
                return Ok(1);
            }
            self.stage = Stage::Published(d3d11::lab::feedback(&ack, self.sequence)?);
            self.deferred += 1;
            if let Some(stats) = &mut self.geometry_stats {
                stats.overlap_us += start.elapsed().as_micros() as u64;
                stats.deferred += 1;
            }
        }
        if self.stage == Stage::Queued {
            self.control(WAIT)?;
            self.stage = Stage::Waiting;
        }
        if matches!(self.stage, Stage::Waiting | Stage::Auxiliary) {
            if !self
                .readback
                .receive(&mut self.link, self.sequence, mem, wait)?
                || (!wait && !self.link.feedback_ready().map_err(|e| e.to_string())?)
            {
                return Ok(1);
            }
            if read_ack(&mut self.link, self.sequence)?.is_some() {
                return Err("unexpected D3D12 fence feedback".into());
            }
            if self.stage == Stage::Auxiliary {
                self.advance()?;
            } else {
                self.stage = Stage::Ready;
            }
        }
        Ok(0)
    }
    fn advance(&mut self) -> Result<()> {
        self.sequence = self.sequence.checked_add(1).ok_or("D3D12 lab sequence")?;
        self.stage = Stage::Idle;
        Ok(())
    }

    pub fn defer_present(&mut self) -> Result<bool> {
        if !self.cooperative || self.stage != Stage::Queued || self.readback.size() != 0 {
            return Ok(false);
        }
        self.control(PUBLISH)?;
        self.stage = Stage::Publishing(Instant::now());
        self.submit_stats();
        Ok(true)
    }

    pub fn wait_present(&self, delay: std::time::Duration) -> Result<bool> {
        if !matches!(self.stage, Stage::Publishing(_)) {
            return Ok(false);
        }
        self.link
            .wait_readable(delay)
            .map_err(|e| format!("D3D12 wait: {e}"))?;
        Ok(true)
    }

    pub fn take_present(&mut self) -> Result<Option<BlackPad>> {
        let Stage::Published(pad) = self.stage else {
            return Err("D3D12 present feedback missing".into());
        };
        self.commit_present()?;
        Ok(pad)
    }

    pub fn present(&mut self, mem: &mut memory::Memory) -> Result<Option<BlackPad>> {
        if self.stage == Stage::Waiting {
            self.complete(true, mem)?;
        }
        self.control(PUBLISH)?;
        self.readback
            .receive(&mut self.link, self.sequence, mem, true)?;
        let pad = read_ack(&mut self.link, self.sequence)?;
        self.submit_stats();
        self.commit_present()?;
        Ok(pad)
    }
    fn submit_stats(&mut self) {
        if let Some(stats) = &mut self.geometry_stats {
            stats.present(self.frames + 1, self.cache.bytes);
        }
    }
    fn commit_present(&mut self) -> Result<()> {
        self.advance()?;
        self.frames += 1;
        self.first.get_or_insert_with(Instant::now);
        Ok(())
    }
    pub fn finish(&mut self, mem: &mut memory::Memory) -> Result<String> {
        if self.stage == Stage::Auxiliary {
            self.complete(true, mem)?;
        }
        let n = self.frames;
        let first = self.first.ok_or("missing D3D12 lab frames")?;
        if self.stage != Stage::Idle {
            return Err("D3D12 lab ended without Present".into());
        }
        self.control(FINISH)?;
        read_ack(&mut self.link, self.sequence)?;
        self.readback.report();
        if self.cooperative {
            eprintln!("cooperative12 frames={n} deferred={}", self.deferred);
        }
        let fps = f64::from(n - 1) / first.elapsed().as_secs_f64();
        Ok(format!(
            "frames={n} fps={fps:.2} texture_uploads={} texture_bytes={}",
            self.cache.uploads, self.cache.bytes
        ))
    }
}
