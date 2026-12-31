use super::super::{
    Attribute, Binding, Graphics, Index, STREAMS, Stream, black_gpu_clear, black_gpu_flush11,
    blend, check, draw, dxgi, geometry, material, state, swap::black_swap,
};
use super::*;
use dxbc::{Shader, Stage};
use std::collections::HashMap;

unsafe extern "C" {
    fn black_gpu_complete(gpu: *mut std::ffi::c_void, wait: i32) -> i32;
}

#[cfg(black_mac_vulkan)]
unsafe extern "C" {
    fn black_gpu_staging_bytes(gpu: *mut std::ffi::c_void, bytes: usize) -> i32;
    fn black_gpu_copy(gpu: *mut std::ffi::c_void) -> i32;
    fn black_gpu_readback(gpu: *mut std::ffi::c_void, out: *mut u8, len: usize) -> i32;
}

struct Pipeline {
    vs: u32,
    ps: u32,
    attrs: Vec<Attribute>,
    bindings: Vec<Binding>,
    pixel_store: bool,
}

#[derive(Default)]
struct Device {
    gpu: Graphics,
    shaders: HashMap<u32, (Stage, Shader)>,
    shader_words: usize,
    programs: HashMap<u32, Pipeline>,
    kernels: HashMap<u32, dxbc::ComputeShader>,
    latest: u32,
    active: u32,
    blend: Option<([u32; 8], [u32; 4])>,
    raster: Option<[u32; 3]>,
    stencil: [u32; 2],
    scissor: Option<[u32; 4]>,
    strides: [u32; STREAMS],
    resources: material::display::Resources,
    buffers: geometry::display::Buffers,
    draws: usize,
    markers: usize,
    initialized: bool,
    swap: bool,
    resume_frame: bool,
    #[cfg(black_mac_vulkan)]
    capture: Option<(std::path::PathBuf, Vec<u8>)>,
}

fn fields<const N: usize>(data: &[u8]) -> [u32; N] {
    std::array::from_fn(|i| word(data, 4 * i))
}

fn layout(
    bytes: &[u8],
    inputs: &[dxbc::Parameter],
    raw: *mut std::ffi::c_void,
) -> Result<Vec<Attribute>> {
    if inputs.len() > 32 || bytes.len() != 20 * inputs.len() {
        return Err("D3D11 display input count".into());
    }
    let mut attrs = Vec::with_capacity(inputs.len());
    let mut rates = [None; STREAMS];
    let mut seen = 0u32;
    for chunk in bytes.as_chunks::<20>().0 {
        let [location, offset, format, slot, rate] = fields(chunk);
        let size = Attribute::width(format).ok_or("display attribute format")?;
        if slot as usize >= STREAMS
            || rate > 1 && unsafe { draw::black_gpu_input_rate(raw, rate) } == 0
            || rates[slot as usize].is_some_and(|r| r != rate)
            || offset > 2048 - size
            || !offset.is_multiple_of(size.min(4))
            || location >= 32
            || seen & (1 << location) != 0
            || !inputs
                .iter()
                .any(|p| p.register == location && p.accepts_vertex_format(format))
        {
            return Err("D3D11 display input layout".into());
        }
        rates[slot as usize] = Some(rate);
        seen |= 1 << location;
        attrs.push(Attribute {
            location,
            offset,
            format,
            slot,
            rate,
        });
    }
    Ok(attrs)
}

impl Device {
    fn target(&mut self, data: &[u8], swap: bool) -> Result<()> {
        let [w, h, count] = fields(data);
        if self.gpu.width != 0
            || !(1..=4096).contains(&w)
            || !(1..=4096).contains(&h)
            || (swap && !(2..=3).contains(&count))
            || (!swap && !matches!(count, 28 | 87))
        {
            return Err("invalid D3D11 display target".into());
        }
        self.gpu.width = w;
        self.gpu.height = h;
        self.swap = swap;
        if !swap {
            self.gpu.format = count;
            return check(
                unsafe { super::super::black_gpu_target11(self.gpu.raw, w, h, count) },
                "display offscreen target",
            );
        }
        self.gpu.format = 28;
        let api = unsafe { black_swap.as_ref() }.ok_or("no display presenter")?;
        unsafe {
            receiver::black_gpu_buffered(i32::from(count == 3));
        }
        check(
            unsafe { (api.create)(self.gpu.raw, w, h, count) },
            "display target",
        )?;
        #[cfg(black_mac_vulkan)]
        if let Some(path) = std::env::var_os("BLACK_LAB_CAPTURE") {
            let len = (w * h * 4) as usize;
            check(
                unsafe { black_gpu_staging_bytes(self.gpu.raw, len) },
                "display capture buffer",
            )?;
            self.capture = Some((path.into(), vec![0; len]));
        }
        Ok(())
    }
    fn shader(&mut self, data: &[u8]) -> Result<()> {
        let [id, kind] = fields(data);
        if id == 0
            || self.shaders.contains_key(&id)
            || self.shaders.len() >= 4096
            || data.len() > 8 + (1 << 20)
        {
            return Err("D3D11 display shader size or ID".into());
        }
        let stage = match kind {
            0 => Stage::Vertex,
            1 => Stage::Pixel,
            _ => return Err("invalid display shader stage".into()),
        };
        let shader = dxbc::compile(&data[8..], stage)?;
        if shader.words.len() > 1 << 18
            || self.shader_words + shader.words.len() > 1 << 24
            || (shader.writes_layer() && unsafe { draw::black_gpu_layer_output(self.gpu.raw) } == 0)
        {
            return Err("unsupported D3D11 display shader".into());
        }
        self.shader_words += shader.words.len();
        self.shaders.insert(id, (stage, shader));
        Ok(())
    }
    fn compute(&mut self, data: &[u8]) -> Result<()> {
        let id = word(data, 0);
        if id <= self.latest || self.kernels.len() >= 4096 || data.len() > 4 + (1 << 20) {
            return Err("invalid D3D11 display compute program".into());
        }
        let mut shader = dxbc::compile_compute(&data[4..])?;
        if material::storage::formatless(self.gpu.raw) {
            crate::win::d3d12::any_format(&mut shader.words)?;
        }
        if shader.words.len() > 1 << 18
            || self.shader_words + shader.words.len() > 1 << 24
            || !(1..=64).contains(&shader.bindings.len())
        {
            return Err("unsupported D3D11 display compute program".into());
        }
        self.shader_words += shader.words.len();
        self.kernels.insert(id, shader);
        self.latest = id;
        Ok(())
    }
    fn dispatch(&mut self, data: &[u8]) -> Result<()> {
        let [repeats, id, x, y, z] = fields(data);
        let kernel = self
            .kernels
            .get(&id)
            .ok_or("unknown D3D11 display compute program")?;
        let groups = [x, y, z];
        let count = kernel.bindings.len();
        if data.len() != 20 + count * 4 || repeats == 0 || groups.contains(&0) {
            return Err("invalid D3D11 display dispatch".into());
        }
        super::super::validate_dispatch(kernel.threads, groups)?;
        if repeats > repeat_limit(kernel.threads, groups) {
            return Err("excessive D3D11 display dispatch count".into());
        }
        let mut ids = [0; 64];
        for (dest, src) in ids.iter_mut().zip(data[20..].as_chunks::<4>().0) {
            *dest = u32::from_le_bytes(*src);
        }
        let ids = &ids[..count];
        self.resources
            .fill_sources(self.gpu.raw, &kernel.bindings, ids)?;
        self.resources.validate_compute(&kernel.bindings, ids)?;
        kernel.dispatch_ids(self.gpu.raw, id, ids, groups, repeats)?;
        self.resources.mark_outputs(&kernel.bindings, ids);
        Ok(())
    }
    fn program(&mut self, data: &[u8]) -> Result<()> {
        let [id, vs, ps] = fields(data);
        if id <= self.latest || self.programs.len() >= 4096 {
            return Err("invalid D3D11 display program".into());
        }
        let (Some((Stage::Vertex, v)), Some((Stage::Pixel, p))) =
            (self.shaders.get(&vs), self.shaders.get(&ps))
        else {
            return Err("missing D3D11 display shader".into());
        };
        if v.inputs.is_empty() && !v.vertex_id {
            return Err("D3D11 display shader requires vertex inputs".into());
        }
        let attrs = layout(&data[12..], &v.inputs, self.gpu.raw)?;
        let mut bindings = v.bindings.clone();
        bindings.extend_from_slice(&p.bindings);
        if bindings.len() > 64 {
            return Err("too many display descriptors".into());
        }
        self.programs.insert(
            id,
            Pipeline {
                vs,
                ps,
                attrs,
                pixel_store: p.bindings.iter().any(|b| b.number >= 2 * dxbc::STAGE_SLOTS),
                bindings,
            },
        );
        self.latest = id;
        Ok(())
    }
    fn clear(&mut self, rgba: [f32; 4]) -> Result<()> {
        if self.gpu.width == 0 || !rgba.iter().all(|v| v.is_finite()) {
            return Err("invalid display clear".into());
        }
        check(
            unsafe { black_gpu_clear(self.gpu.raw, rgba.as_ptr()) },
            "display clear",
        )?;
        self.initialized = true;
        Ok(())
    }
    fn draw(&mut self, data: &[u8]) -> Result<()> {
        let [
            id,
            mask,
            first,
            count,
            instances,
            instance_start,
            ib,
            offset,
            format,
            base,
        ] = fields(data);
        let viewport = fields::<6>(&data[40..]).map(f32::from_bits);
        let [x, y, w, h, near, far] = viewport;
        if self.draws >= MAX_DRAWS
            || mask >> STREAMS != 0
            || count == 0
            || instances == 0
            || u64::from(count) * u64::from(instances) > 1 << 26
            || first.checked_add(count - 1).is_none()
            || instance_start.checked_add(instances - 1).is_none()
            || !viewport.iter().all(|x| x.is_finite())
            || x < 0.
            || y < 0.
            || w <= 0.
            || h <= 0.
            || x + w > 4096.
            || y + h > 4096.
            || near < 0.
            || near > far
            || far > 1.
        {
            return Err("D3D11 display draw range or viewport".into());
        }
        if !self.initialized && !self.resources.auxiliary() {
            self.clear([0.; 4])?;
        }
        let program = self.programs.get(&id).ok_or("unknown display program")?;
        if mask == 0 && !program.attrs.is_empty()
            || data.len()
                != 4 * (DRAW_HEAD + 3 * mask.count_ones() as usize + program.bindings.len())
        {
            return Err("D3D11 display draw size".into());
        }
        let mut streams = [Stream::default(); STREAMS];
        let mut strides = [0; STREAMS];
        let mut pos = 4 * DRAW_HEAD;
        let mut bits = mask;
        while bits != 0 {
            let slot = bits.trailing_zeros() as usize;
            bits &= bits - 1;
            let [buffer, offset, stride] = fields(&data[pos..]);
            if stride > 2048 || !stride.is_multiple_of(4) || !offset.is_multiple_of(4) {
                return Err("invalid display stream".into());
            }
            streams[slot] = Stream {
                id: self.buffers.resolve(buffer, 1)?,
                offset,
                stride,
            };
            strides[slot] = stride;
            pos += 12;
        }
        let index = if ib != 0 {
            let size = match format {
                57 => 2,
                42 => 4,
                _ => return Err("invalid display index format".into()),
            };
            if !offset.is_multiple_of(size) {
                return Err("unaligned display index".into());
            }
            Some(Index {
                id: self.buffers.resolve(ib, 2)?,
                offset,
                format,
                base: base as i32,
            })
        } else {
            if offset | format | base != 0 {
                return Err("missing display index".into());
            }
            None
        };
        let raw = self.gpu.raw;
        let (target, factors) = self
            .blend
            .unwrap_or((blend::DEFAULT_RT, blend::DEFAULT_FACTORS));
        if self.active != id || self.strides != strides {
            self.resources
                .validate_depth(self.gpu.width, self.gpu.height)?;
            let [Some((_, vs)), Some((_, ps))] =
                self.shaders.get_disjoint_mut([&program.vs, &program.ps])
            else {
                return Err("retired D3D11 display shader".into());
            };
            ps.link11(vs)?;
            let targets = blend::Blend::masked([target; 8], &ps.color_masks12());
            let mut raster = state::DEFAULT_RASTER;
            if let Some(state) = self.raster {
                raster[..3].copy_from_slice(&state);
            }
            check(
                unsafe {
                    draw::black_gpu_pipeline(
                        raw,
                        vs.words.as_ptr(),
                        vs.words.len() * 4,
                        ps.words.as_ptr(),
                        ps.words.len() * 4,
                        program.attrs.as_ptr(),
                        program.attrs.len() as u32,
                        streams.as_ptr(),
                        program.bindings.as_ptr(),
                        program.bindings.len() as u32,
                        id,
                        targets.as_flattened().as_ptr(),
                        raster.as_ptr(),
                        self.stencil[0],
                        std::ptr::null(),
                    )
                },
                "display pipeline",
            )?;
            self.active = id;
            self.strides = strides;
        }
        let mut ids = [0; 64];
        if !program.bindings.is_empty() {
            for (out, chunk) in ids.iter_mut().zip(data[pos..].as_chunks::<4>().0) {
                *out = word(chunk, 0);
            }
            self.resources
                .bind(raw, &program.bindings, &ids[..program.bindings.len()])?;
        }
        self.draws += 1;
        draw::check_draw(unsafe {
            draw::black_gpu_draw(
                raw,
                viewport.as_ptr(),
                streams.as_ptr(),
                first,
                count,
                index.as_ref().map_or(std::ptr::null(), std::ptr::from_ref),
                instances,
                instance_start,
                factors.as_ptr(),
                self.scissor
                    .as_ref()
                    .map_or(std::ptr::null(), |r| r.as_ptr()),
                self.stencil[1],
            )
        })?;
        if program.pixel_store {
            self.resources.mark_outputs(&program.bindings, &ids);
        }
        self.resources.written();
        Ok(())
    }

    fn execute(&mut self, op: u32, data: &[u8]) -> Result<()> {
        let raw = self.gpu.raw;
        match op {
            CREATE_QUERY if data.len() == 8 => {
                let [id, kind] = fields(data);
                return self.gpu.queries.create(raw, id, kind);
            }
            DROP_QUERY if data.len() == 4 => return self.gpu.queries.release(word(data, 0)),
            MARK_QUERY if data.len() == 8 => {
                let [id, begin] = fields(data);
                if self.markers >= MAX_DRAWS {
                    return Err("too many display query markers".into());
                }
                self.markers += 1;
                return self
                    .gpu
                    .queries
                    .mark(raw, id, begin, &mut self.gpu.submitted);
            }
            _ => (),
        }
        if self.gpu.submitted {
            self.gpu.resume(false)?;
        }
        match op {
            TARGET | OFFSCREEN if data.len() == 12 => self.target(data, op == TARGET),
            CLEAR if data.len() == 16 => self.clear(fields(data).map(f32::from_bits)),
            SHADER if data.len() > 8 => self.shader(data),
            PROGRAM if data.len() >= 12 => self.program(data),
            COMPUTE if data.len() > 4 => self.compute(data),
            DISPATCH if data.len() >= 20 => self.dispatch(data),
            DROP_COMPUTE if data.len() == 4 => {
                let id = word(data, 0);
                let shader = self
                    .kernels
                    .remove(&id)
                    .ok_or("unknown display compute shader")?;
                self.shader_words -= shader.words.len();
                unsafe {
                    super::super::compute::black_gpu_retire_compute11(raw, id);
                }
                Ok(())
            }
            SCISSOR if data.is_empty() => {
                self.scissor = None;
                Ok(())
            }
            SCISSOR if data.len() == 16 => {
                let rect @ [left, top, right, bottom] = fields(data);
                if left >= right || top >= bottom || right > 4096 || bottom > 4096 {
                    return Err("invalid D3D11 display scissor".into());
                }
                self.scissor = Some(rect);
                Ok(())
            }
            STENCIL if data.len() == 8 => {
                let next @ [ops, dynamic] = fields(data);
                if next != [0; 2] && (ops >> 24 != 1 || dynamic >> 24 != 0) {
                    return Err("invalid D3D11 display stencil state".into());
                }
                if self.stencil[0] != ops {
                    self.active = 0;
                }
                self.stencil = next;
                Ok(())
            }
            RASTER if data.len() == 12 => {
                let state @ [cull, ccw, depth] = fields(data);
                if cull > 2 || ccw > 1 || !matches!(depth, 1..=9 | 18..=25) {
                    return Err("invalid D3D11 display raster or depth state".into());
                }
                if self.raster != Some(state) {
                    self.active = 0;
                    self.raster = Some(state);
                }
                Ok(())
            }
            BLEND if data.len() == 48 => {
                let target = fields(data);
                let factors = fields::<4>(&data[32..]);
                if !blend::valid_target(target)
                    || factors.iter().any(|&v| !f32::from_bits(v).is_finite())
                {
                    return Err("invalid display blend state".into());
                }
                if self.blend.is_none_or(|(prev, _)| prev != target) {
                    self.active = 0;
                }
                self.blend = Some((target, factors));
                Ok(())
            }
            DRAW if data.len() >= 4 * DRAW_HEAD => self.draw(data),
            DROP_PROGRAM if data.len() == 4 => {
                let id = word(data, 0);
                self.programs
                    .remove(&id)
                    .ok_or("unknown D3D11 display program")?;
                if self.active == id {
                    self.active = 0;
                }
                unsafe {
                    draw::black_gpu_retire11(raw, id);
                }
                Ok(())
            }
            DROP_SHADER if data.len() == 4 => {
                let id = word(data, 0);
                if self.programs.values().any(|p| p.vs == id || p.ps == id) {
                    return Err("display shader in use".into());
                }
                let (_, shader) = self.shaders.remove(&id).ok_or("unknown display shader")?;
                self.shader_words -= shader.words.len();
                Ok(())
            }
            FLUSH if data.is_empty() => {
                let mut pending = 0;
                check(
                    unsafe { black_gpu_flush11(raw, &mut pending) },
                    "display flush",
                )?;
                self.markers = 0;
                self.gpu.submitted = pending != 0;
                self.resume_frame |= self.gpu.submitted && self.initialized;
                Ok(())
            }
            material::display::SET_DEPTH if matches!(data.len(), 4 | 8) => {
                let face = if data.len() == 8 { word(data, 4) } else { 0 };
                if self
                    .resources
                    .set_depth(&mut self.gpu, word(data, 0), face)?
                {
                    self.active = 0;
                }
                Ok(())
            }
            material::display::CLEAR_DEPTH => self.resources.clear_depth(&mut self.gpu, data),
            material::display::SET_COLOR
                if matches!(data.len(), 16..=64) && data.len().is_multiple_of(8) =>
            {
                let mut pairs = [[0; 2]; 8];
                for (pair, bytes) in pairs.iter_mut().zip(data.as_chunks::<8>().0.iter()) {
                    *pair = fields(bytes);
                }
                self.resources
                    .set_colors(&mut self.gpu, &pairs[..data.len() / 8])?;
                self.active = 0;
                Ok(())
            }
            material::display::SET_COLOR if data.len() == 8 => {
                let [id, format] = fields(data);
                if self
                    .resources
                    .set_color(&mut self.gpu, self.swap, id, format)?
                {
                    self.active = 0;
                }
                Ok(())
            }
            material::display::CLEAR_COLOR if data.len() == 24 => {
                let [id, format, r, g, b, a] = fields(data);
                self.resources.clear_color(
                    &mut self.gpu,
                    self.swap,
                    id,
                    format,
                    [r, g, b, a].map(f32::from_bits),
                )?;
                self.initialized |= id == u32::MAX;
                Ok(())
            }
            100..=110 => self
                .resources
                .execute(&self.gpu, &mut self.initialized, op, data),
            120..=122 => self.buffers.execute(raw, op, data),
            _ => Err(format!("invalid D3D11 display command {op}")),
        }
    }
    fn batch(&mut self, mut input: &[u8]) -> Result<()> {
        while !input.is_empty() {
            let (header, tail) = input.split_at_checked(8).ok_or("short display command")?;
            let [op, size] = fields(header);
            let (data, rest) = tail
                .split_at_checked(size as usize)
                .ok_or("truncated display command")?;
            self.execute(op, data)?;
            input = rest;
        }
        Ok(())
    }
    fn present(&mut self, link: &mut Link, sequence: u32, ids: &[u8]) -> Result<()> {
        if !self.swap {
            return Err("presentation without D3D11 swap chain".into());
        }
        if self.gpu.submitted || self.resume_frame {
            self.gpu.resume(self.initialized)?;
            self.resume_frame = false;
        }
        if !self.initialized {
            self.clear([0.; 4])?;
        }
        #[cfg(black_mac_vulkan)]
        if self.capture.is_some() {
            check(
                unsafe { black_gpu_copy(self.gpu.raw) },
                "display capture copy",
            )?;
        }
        let mut pad = BlackPad::default();
        let mut connected = 0;
        check(
            unsafe { ((*black_swap).flip)(self.gpu.raw, &mut pad, &mut connected) },
            "display present",
        )?;
        #[cfg(black_mac_vulkan)]
        if let Some((dir, bytes)) = self.capture.as_mut() {
            check(
                unsafe { black_gpu_readback(self.gpu.raw, bytes.as_mut_ptr(), bytes.len()) },
                "display capture read",
            )?;
            let mut out = fs::File::create_new(dir.join(format!("frame-{sequence}.rgba")))
                .map_err(|e| e.to_string())?;
            out.write_all(bytes).map_err(|e| e.to_string())?;
        }
        self.initialized = false;
        self.draws = 0;
        self.markers = 0;
        #[cfg(black_mac_vulkan)]
        if connected != 0 && (sequence - 1) & 8 != 0 {
            pad = BlackPad::default();
        }
        // With a queued frame the release fence can carry the previous frame's input.
        #[cfg(target_os = "android")]
        let ack = receiver::current_input(sequence);
        #[cfg(black_mac_vulkan)]
        let ack = receiver::pad_feedback(sequence, connected, pad);
        if ids.is_empty() {
            return link.send(&ack).map_err(|e| e.to_string());
        }
        // The reply carries the queries of a frame that the GPU may still be drawing.
        check(
            unsafe { black_gpu_complete(self.gpu.raw, 1) },
            "display queries",
        )?;
        let mut reply = [0; 24 + 16 * FRAME_QUERIES];
        reply[..24].copy_from_slice(&ack);
        let end = 24 + 4 * ids.len();
        for (key, out) in ids
            .as_chunks::<4>()
            .0
            .iter()
            .zip(reply[24..end].as_chunks_mut::<16>().0)
        {
            let (status, ticks) =
                self.gpu
                    .queries
                    .poll(self.gpu.raw, word(key, 0), 1, &mut self.gpu.submitted)?;
            if status != 0 {
                return Err("incomplete display query after presentation".into());
            }
            out[..8].copy_from_slice(&ticks[0].to_le_bytes());
            out[8..].copy_from_slice(&ticks[1].to_le_bytes());
        }
        link.send(&reply[..end]).map_err(|e| e.to_string())
    }
}

fn timed_frame(b: &[u8]) -> Result<(&[u8], &[u8])> {
    let (data, last) = b
        .split_last_chunk::<4>()
        .ok_or("missing frame query count")?;
    let n = word(last, 0) as usize;
    if !(1..=FRAME_QUERIES).contains(&n) || data.len() < 4 * n {
        return Err("invalid frame query count".into());
    }
    Ok(data.split_at(data.len() - 4 * n))
}

fn large_header(b: &[u8]) -> Result<(u32, usize, &[u8])> {
    let (header, args) = b.split_at_checked(8).ok_or("short display upload header")?;
    let [op, size] = fields(header);
    let size = size as usize;
    if !matches!(
        op,
        SHADER | COMPUTE | 104 | 105 | material::display::STAGE_COPY | 120 | 121
    ) || !args.len().is_multiple_of(4)
        || args.len() > 4 * MAX_ARGS
        || size > MAX_PAYLOAD
        || size + args.len() + 16 <= MAX
    {
        return Err("invalid display upload size or opcode".into());
    }
    Ok((op, size, args))
}

pub(super) fn run(link: &mut Link, data: &mut [u8], n: usize) -> Result<()> {
    if !matches!(n, 4 | 8) || word(data, 0) != SETUP || (n == 8 && word(data, 4) != INITIAL_INPUT) {
        return Err("invalid D3D11 display setup".into());
    }
    if n == 8 {
        link.send(&receiver::initial_input())
            .map_err(|e| e.to_string())?;
    }
    let mut device = Device::default();
    if !dxgi::Catalog::default().device(0, &mut device.gpu.raw)? {
        return Err("no D3D11 display device".into());
    }
    #[cfg(black_mac_vulkan)]
    let mut profile = profile::Profile::open();
    let mut sequence = 1u32;
    let mut large = Vec::new();
    let mut read = false;
    let mut queried = false;
    loop {
        let n = link.recv(data).map_err(|e| e.to_string())?;
        let (header, b) = data[..n].split_at_checked(8).ok_or("short display batch")?;
        let [tag, seq] = fields(header);
        if seq != sequence {
            return Err("invalid display sequence".into());
        }
        #[cfg(black_mac_vulkan)]
        let start = profile.as_ref().map(|_| Instant::now());
        match tag {
            BATCH if !b.is_empty() => {
                device.batch(b)?;
                #[cfg(black_mac_vulkan)]
                if let (Some(p), Some(start)) = (&mut profile, start) {
                    p.execute += start.elapsed();
                }
            }
            FRAME | TIMED_FRAME => {
                let (commands, ids) = if tag == FRAME {
                    (b, &[][..])
                } else {
                    timed_frame(b)?
                };
                device.batch(commands)?;
                #[cfg(black_mac_vulkan)]
                if let (Some(p), Some(start)) = (&mut profile, start) {
                    p.execute += start.elapsed();
                    p.draws += device.draws;
                }
                #[cfg(black_mac_vulkan)]
                let start = profile.as_ref().map(|_| Instant::now());
                device.present(link, seq, ids)?;
                #[cfg(black_mac_vulkan)]
                if let (Some(p), Some(start)) = (&mut profile, start) {
                    p.present += start.elapsed();
                    p.frame();
                }
                sequence = sequence.checked_add(1).ok_or("display sequence overflow")?;
            }
            RESET if !device.swap => {
                device.batch(b)?;
                if device.swap || device.gpu.queries.live() {
                    return Err("invalid display device reset".into());
                }
                device = Device::default();
                if !dxgi::Catalog::default().device(0, &mut device.gpu.raw)? {
                    return Err("D3D11 display device reset failed".into());
                }
            }
            POLL if b.len() >= 8 => {
                let (commands, args) = b.split_at(b.len() - 8);
                let [id, flags] = fields(args);
                device.batch(commands)?;
                let gpu = &mut device.gpu;
                let (status, ticks) = gpu.queries.poll(gpu.raw, id, flags, &mut gpu.submitted)?;
                if gpu.submitted {
                    device.resume_frame |= device.initialized;
                    device.markers = 0;
                }
                queried |= status == 0;
                let mut reply = [0; QUERY_REPLY];
                for (i, v) in [POLL, seq, id, status as u32].into_iter().enumerate() {
                    put(&mut reply, 4 * i, v);
                }
                reply[16..24].copy_from_slice(&ticks[0].to_le_bytes());
                reply[24..].copy_from_slice(&ticks[1].to_le_bytes());
                link.send(&reply).map_err(|e| e.to_string())?;
            }
            READBACK if b.len() == 12 => {
                let [id, wait, size] = fields(b);
                if wait > 1 || size == 0 || size as usize > MAX_PAYLOAD {
                    return Err("invalid display staging request".into());
                }
                large.resize(size as usize, 0);
                let ready = device
                    .resources
                    .read(&mut device.gpu, id, wait != 0, &mut large)?;
                device.resume_frame |= device.initialized;
                let mut reply = [0; 20];
                for (i, v) in [READBACK, seq, id, u32::from(ready), size]
                    .into_iter()
                    .enumerate()
                {
                    put(&mut reply, 4 * i, v);
                }
                link.send(&reply).map_err(|e| e.to_string())?;
                if ready {
                    read = true;
                    for part in large.chunks(MAX) {
                        link.send(part).map_err(|e| e.to_string())?;
                    }
                }
            }
            LARGE => {
                let (op, size, args) = large_header(b)?;
                large.clear();
                let len = args.len() + size;
                large.reserve(len + 16);
                large.extend_from_slice(args);
                large.resize(len + 16, 0);
                link.recv_bulk(&mut large[args.len()..])
                    .map_err(|e| e.to_string())?;
                #[cfg(black_mac_vulkan)]
                let start = profile.as_ref().map(|_| Instant::now());
                device.execute(op, &large[..len])?;
                #[cfg(black_mac_vulkan)]
                if let (Some(p), Some(start)) = (&mut profile, start) {
                    p.execute += start.elapsed();
                }
            }
            FINISH
                if b.is_empty()
                    && (seq > 1 || read || queried)
                    && (!device.swap || !device.initialized) =>
            {
                if device.gpu.submitted {
                    device.gpu.resume(false)?;
                }
                #[cfg(black_mac_vulkan)]
                if let Some(p) = &profile {
                    p.report("receiver", seq - 1);
                }
                if seq > 1 {
                    let (mut fps, mut queued) = (0., 0);
                    check(
                        unsafe { ((*black_swap).drain)(device.gpu.raw, &mut fps, &mut queued) },
                        "display drain",
                    )?;
                }
                return link
                    .send(&receiver::pad_feedback(seq, 0, BlackPad::default()))
                    .map_err(|e| e.to_string());
            }
            _ => return Err("invalid D3D11 display batch".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_trailers_are_bounded_and_separate_from_commands() {
        for len in 0..8 {
            assert!(timed_frame(&[0; 8][..len]).is_err());
        }
        let mut bytes = vec![0; 8 + FRAME_QUERIES * 4];
        append(&mut bytes, [FRAME_QUERIES as u32]);
        let (commands, ids) = timed_frame(&bytes).unwrap();
        assert_eq!(commands.len(), 8);
        assert_eq!(ids.len(), 4 * FRAME_QUERIES);
        let end = bytes.len() - 4;
        put(&mut bytes, end, FRAME_QUERIES as u32 + 1);
        assert!(timed_frame(&bytes).is_err());
        put(&mut bytes, end, 0);
        assert!(timed_frame(&bytes).is_err());
        put(&mut bytes, end, 2);
        assert!(timed_frame(&bytes[end - 4..]).is_err());
    }

    #[test]
    fn reject_invalid_query_lifetimes_before_touching_gpu() {
        let mut d = Device::default();
        let pair = |a, b| {
            let mut v = Vec::new();
            append(&mut v, [a, b]);
            v
        };
        for (id, kind) in [(0, 0), (1, 1), (1, 4), (1, u32::MAX)] {
            assert!(d.execute(CREATE_QUERY, &pair(id, kind)).is_err());
        }
        d.execute(CREATE_QUERY, &pair(7, 0)).unwrap();
        assert!(d.execute(CREATE_QUERY, &pair(7, 0)).is_err());
        assert!(d.execute(MARK_QUERY, &pair(7, 1)).is_err());
        assert!(d.execute(MARK_QUERY, &pair(7, 2)).is_err());
        assert!(d.execute(MARK_QUERY, &pair(8, 0)).is_err());
        assert!(d.gpu.queries.poll(d.gpu.raw, 7, 0, &mut false).is_err());
        d.execute(DROP_QUERY, &7u32.to_le_bytes()).unwrap();
        assert!(d.execute(DROP_QUERY, &7u32.to_le_bytes()).is_err());
        assert!(d.execute(MARK_QUERY, &pair(7, 0)).is_err());
    }

    #[test]
    fn invalid_compute_records_are_rejected_before_dispatch() {
        let mut d = Device::default();
        d.kernels.insert(
            3,
            dxbc::ComputeShader {
                partition: false,
                sum_pitch: None,
                scatter: None,
                linear: None,
                window: None,
                words: Vec::new(),
                bindings: vec![Binding {
                    number: 160,
                    vectors: 0,
                    layers: 1,
                }],
                threads: [8, 8, 1],
            },
        );
        let mut packet = Vec::new();
        append(&mut packet, [1, 3, 2, 4, 1, 0]);
        for n in 0..packet.len() {
            assert!(d.execute(DISPATCH, &packet[..n]).is_err());
        }
        for (offset, n) in [
            (0, 0),
            (0, 257),
            (4, 2),
            (8, 0),
            (12, u32::MAX),
            (16, 65536),
        ] {
            let mut bad = packet.clone();
            put(&mut bad, offset, n);
            assert!(d.execute(DISPATCH, &bad).is_err());
        }
        let mut expensive = Vec::new();
        append(&mut expensive, [2, 3, 1024, 1024, 1, 0]);
        assert!(
            d.execute(DISPATCH, &expensive)
                .unwrap_err()
                .contains("excessive")
        );
        assert!(
            d.execute(DISPATCH, &packet)
                .unwrap_err()
                .contains("missing D3D11 display material")
        );
        assert!(d.execute(DROP_COMPUTE, &5u32.to_le_bytes()).is_err());
        assert!(d.execute(COMPUTE, &[2, 0, 0, 0, 1]).is_err());
    }

    #[test]
    fn scissor_changes_keep_the_active_pipeline() {
        let mut device = Device {
            active: 42,
            ..Default::default()
        };
        let mut bytes = Vec::new();
        let rect = [20, 8, 120, 4096];
        append(&mut bytes, rect);
        device.execute(SCISSOR, &bytes).unwrap();
        assert!(device.execute(SCISSOR, &bytes[..12]).is_err());
        for invalid in [
            [3, 2, 3, 7],
            [0, 9, 4, 1],
            [0, 0, 4097, 3],
            [0, 0, 1, u32::MAX],
        ] {
            bytes.clear();
            append(&mut bytes, invalid);
            assert!(device.execute(SCISSOR, &bytes).is_err());
        }
        assert_eq!(device.scissor, Some(rect));
        assert_eq!(device.active, 42);
        device.execute(SCISSOR, &[]).unwrap();
        assert!(device.scissor.is_none());
        assert_eq!(device.active, 42);
    }

    #[test]
    fn stencil_reference_and_masks_do_not_reselect_the_pipeline() -> Result<()> {
        let mut device = Device::default();
        let record = |ops: u32, dynamic: u32| {
            let mut bytes = Vec::new();
            append(&mut bytes, [ops, dynamic]);
            bytes
        };
        let ops = (1 << 24) | 0x123456;
        device.execute(STENCIL, &record(ops, 0xffffff))?;
        device.active = 7;
        device.execute(STENCIL, &record(ops, 0xabc035))?;
        assert_eq!(device.active, 7);
        for bad in [
            record(0, 1),
            record(1, 0),
            record(2 << 24, 0),
            record(ops, 1 << 24),
            vec![0; 4],
        ] {
            assert!(device.execute(STENCIL, &bad).is_err());
        }
        assert_eq!(device.stencil, [ops, 0xabc035]);
        device.execute(STENCIL, &record(1 << 24, 0))?;
        assert_eq!(device.active, 0);
        device.active = 7;
        device.execute(STENCIL, &record(0, 0))?;
        assert_eq!(device.active, 0);
        Ok(())
    }

    #[test]
    fn raster_changes_invalidate_the_selected_variant_only_when_needed() {
        let mut device = Device::default();
        let mut data = Vec::new();
        append(&mut data, [2, 0, 19]);
        device.execute(RASTER, &data).unwrap();
        device.active = 42;
        device.execute(RASTER, &data).unwrap();
        assert_eq!(device.active, 42);
        for bad in [
            [3, 0, 19],
            [1, 2, 1],
            [0, 0, 0],
            [1, 0, 10],
            [1, 0, 17],
            [1, 0, 26],
        ] {
            let mut bytes = Vec::new();
            append(&mut bytes, bad);
            assert!(device.execute(RASTER, &bytes).is_err());
        }
        assert!(device.execute(RASTER, &data[..8]).is_err());
        assert_eq!(device.raster, Some([2, 0, 19]));
        assert_eq!(device.active, 42);
        put(&mut data, 4, 1);
        device.execute(RASTER, &data).unwrap();
        assert_eq!(device.active, 0);
    }

    #[test]
    fn truncated_and_unknown_commands_fail_before_dispatch() {
        let mut device = Device::default();
        let mut record = Vec::new();
        append(&mut record, [TARGET, 12, 64, 64, 2]);
        for n in 1..record.len() {
            assert!(device.batch(&record[..n]).is_err());
        }
        put(&mut record, 0, u32::MAX);
        assert!(device.batch(&record).is_err());
        put(&mut record, 4, u32::MAX);
        assert!(device.batch(&record).is_err());
        assert_eq!(device.gpu.width, 0);
    }

    #[test]
    fn split_uploads_are_bounded_and_must_need_multiple_records() {
        let mut data = Vec::new();
        append(&mut data, [121, (MAX - 16 - 8) as u32, 1, 0]);
        assert!(large_header(&data).is_err());
        put(&mut data, 4, (MAX - 16 - 8 + 1) as u32);
        assert_eq!(large_header(&data).unwrap().2, &data[8..]);
        put(&mut data, 4, (MAX_PAYLOAD + 1) as u32);
        assert!(large_header(&data).is_err());
        put(&mut data, 4, MAX as u32);
        put(&mut data, 0, DRAW);
        assert!(large_header(&data).is_err());
        put(&mut data, 0, 121);
        data.push(0);
        assert!(large_header(&data).is_err());
    }

    #[test]
    fn invalid_viewport_ranges_and_programs_do_not_reach_vulkan() {
        let mut device = Device {
            initialized: true,
            ..Device::default()
        };
        let mut packet = Vec::new();
        append(&mut packet, [1, 1, 0, 3, 1, 0, 0, 0, 0, 0]);
        append(&mut packet, [0f32, 0., 64., 64., 0., 1.].map(f32::to_bits));
        append(&mut packet, [1, 0, 32]);
        for (field, value) in [
            (1, 1 << STREAMS),
            (2, u32::MAX),
            (3, 0),
            (4, u32::MAX),
            (10, f32::NAN.to_bits()),
            (12, 0),
        ] {
            let mut invalid = packet.clone();
            put(&mut invalid, field * 4, value);
            assert!(
                device
                    .execute(DRAW, &invalid)
                    .unwrap_err()
                    .contains("range or viewport")
            );
        }
        assert!(
            device
                .execute(DRAW, &packet)
                .unwrap_err()
                .contains("unknown display program")
        );
        assert!(device.execute(PROGRAM, &[0; 12]).is_err());
        assert!(device.execute(DROP_SHADER, &[0; 4]).is_err());
        assert!(device.execute(DROP_PROGRAM, &[0; 4]).is_err());
        assert_eq!(device.draws, 0);
    }
}
