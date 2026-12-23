use super::*;
use d3d11::lab::{
    receiver::{black_gpu_buffered, initial_input, pad_feedback},
    word,
};
use std::collections::HashMap;

unsafe extern "C" {
    fn black_lab_geometry12(
        gpu: *mut c_void,
        id: u32,
        capacity: u32,
        src: *const u8,
        offset: u32,
        size: u32,
    ) -> i32;
}

#[cfg(black_mac_vulkan)]
unsafe extern "C" {
    fn black_gpu_staging_bytes(gpu: *mut c_void, bytes: usize) -> i32;
    fn black_gpu_copy(gpu: *mut c_void) -> i32;
    fn black_gpu_readback(gpu: *mut c_void, out: *mut u8, len: usize) -> i32;
}

fn display_colors(
    b: &[u8],
    header: usize,
    count: u32,
    x4: bool,
    depth_only: bool,
    depth: u32,
    color: u32,
) -> Result<(usize, state::Colors)> {
    if count == 0 {
        return Ok((header, state::Colors::default()));
    }
    if !(2..=8).contains(&count) || depth_only || x4 || b.len() < header + 4 + 8 * count as usize {
        return Err("invalid D3D12 display color count".into());
    }
    let mut mrt = state::Colors {
        count,
        depth: word(b, header),
        ..Default::default()
    };
    if (depth == 0) != (mrt.depth == 0) || !matches!(mrt.depth, 0 | 20 | 40) {
        return Err("invalid display depth format".into());
    }
    for i in 0..count as usize {
        mrt.formats[i] = word(b, header + 4 + i * 8);
        mrt.writes[i] = word(b, header + 8 + i * 8);
        if !state::color_format(mrt.formats[i])
            || !state::valid_color(mrt.writes[i])
            || (i == 0 && mrt.writes[i] != color)
        {
            return Err("invalid D3D12 display color attachment".into());
        }
    }
    Ok((header + 4 + 8 * count as usize, mrt))
}

fn raster_mode(packed: u32, x4: bool) -> Result<(u32, u32, u32)> {
    let (cull, lines, depth_clamp) = (packed & 3, (packed >> 2) & 1, packed >> 3);
    if cull > 2 || depth_clamp > 1 || (lines != 0 && x4) {
        return Err("invalid D3D12 display raster mode".into());
    }
    Ok((cull, lines, depth_clamp))
}

struct Device {
    #[cfg(black_mac_vulkan)]
    capture: Option<(std::path::PathBuf, Vec<u8>)>,
    gpu: Graphics,
    size: [u32; 2],
    programs: HashMap<usize, (d3d11::Program, Raster, Stencil, bool)>,
    kernels: HashMap<usize, d3d11::ComputeShader>,
    budget: ShaderBudget,
    buffers: [u32; MAX_BUFFERS],
    sequence: u32,
    frames: u32,
    textures: textures::Textures,
    readback: readback::Staging,
    items: Vec<Bound12>,
}

use super::validate::{draw_bounds, slot};

fn take<'a>(data: &mut &'a [u8], len: usize) -> Result<&'a [u8]> {
    let (first, rest) = data
        .split_at_checked(len)
        .ok_or("incomplete D3D12 display command")?;
    *data = rest;
    Ok(first)
}

fn next(data: &mut &[u8]) -> Result<u32> {
    Ok(word(take(data, 4)?, 0))
}

fn color(data: &mut &[u8]) -> Result<[f32; 4]> {
    let bytes = take(data, 16)?;
    let rgba = [0, 4, 8, 12].map(|i| f32::from_bits(word(bytes, i)));
    if !rgba.iter().all(|v| v.is_finite()) {
        return Err("invalid D3D12 display clear".into());
    }
    Ok(rgba)
}

fn regions(data: &mut &[u8], [w, h]: [u32; 2]) -> Result<Vec<[u32; 4]>> {
    let count = next(data)? as usize;
    if count > 4096 {
        return Err("too many D3D12 display rectangles".into());
    }
    let bytes = take(data, 16 * count)?;
    let mut rects = Vec::with_capacity(count);
    for r in bytes.as_chunks::<16>().0 {
        let rect @ [l, t, x, y] = [0, 4, 8, 12].map(|i| word(r, i));
        if l >= x || t >= y || x > w || y > h {
            return Err("invalid D3D12 display rectangle".into());
        }
        rects.push(rect);
    }
    Ok(rects)
}

fn descriptor(
    gpu: *mut c_void,
    textures: &mut textures::Textures,
    b: &d3d11::Binding,
    data: &mut &[u8],
) -> Result<Bound12> {
    let slot = b.number % d3d11::STAGE_SLOTS;
    if slot < d3d11::SAMPLER_BASE && b.layers == d3d11::Binding::RAW {
        let size = next(data)?;
        if size == 0 || !size.is_multiple_of(4) || b.vectors > 512 {
            return Err("invalid D3D12 display RAW size".into());
        }
        let bytes = take(data, size as usize)?;
        Ok(Bound12 {
            resource: bytes.as_ptr().cast(),
            format: size,
            sampler: [0; 13],
        })
    } else if slot < d3d11::SAMPLER_BASE {
        if b.vectors == d3d11::Binding::UINT4_LANES {
            return Err("unsupported D3D12 display unsigned texture".into());
        }
        let id = word(take(data, 4)?, 0);
        let (resource, format) = textures.sample(gpu, id, b.layers)?;
        Ok(Bound12 {
            resource,
            format,
            sampler: [0; 13],
        })
    } else if slot < d3d11::BUFFER_BASE {
        let bytes = take(data, 52)?;
        let sampler = std::array::from_fn(|i| word(bytes, i * 4));
        roots::validate_sampler(&sampler)?;
        Ok(Bound12 {
            resource: std::ptr::null(),
            format: 0,
            sampler,
        })
    } else {
        let size = b.vectors * 16;
        let bytes = take(data, size as usize)?;
        Ok(Bound12 {
            resource: bytes.as_ptr().cast(),
            format: size,
            sampler: [0; 13],
        })
    }
}

impl Device {
    fn start(record: &[u8]) -> Result<Self> {
        if !(record.len() == 16 || record.len() == 20 && word(record, 16) == INITIAL_INPUT)
            || word(record, 0) != SETUP12
        {
            return Err("invalid D3D12 display setup".into());
        }
        let [w, h, count] = [4, 8, 12].map(|i| word(record, i));
        if !(1..=4096).contains(&w) || !(1..=4096).contains(&h) || !(2..=3).contains(&count) {
            return Err("invalid D3D12 display dimensions".into());
        }
        let mut gpu = Graphics::default();
        if !dxgi::Catalog::default().device(0, &mut gpu.raw)? {
            return Err("missing display GPU".into());
        }
        unsafe { black_gpu_buffered((count == 3) as i32) };
        gpu.swap.start(gpu.raw, w, h, count)?;
        #[cfg(black_mac_vulkan)]
        let capture = if let Some(path) = std::env::var_os("BLACK_LAB_CAPTURE") {
            let len = (w * h * 4) as usize;
            vk(
                unsafe { black_gpu_staging_bytes(gpu.raw, len) },
                "display capture buffer",
            )?;
            Some((std::path::PathBuf::from(path), vec![0; len]))
        } else {
            None
        };
        Ok(Self {
            #[cfg(black_mac_vulkan)]
            capture,
            gpu,
            size: [w, h],
            programs: HashMap::new(),
            kernels: HashMap::new(),
            budget: ShaderBudget::default(),
            buffers: [0; MAX_BUFFERS],
            sequence: 1,
            frames: 0,
            textures: textures::Textures::default(),
            readback: readback::Staging::default(),
            items: Vec::new(),
        })
    }
    fn pipeline(&mut self, b: &[u8]) -> Result<()> {
        if b.len() < 36 {
            return Err("truncated D3D12 display pipeline".into());
        }
        let [program, mode, ccw, color] = [8, 12, 16, 20].map(|i| word(b, i));
        let x4 = word(b, 0) & X4 != 0;
        let (cull, lines, depth_clamp) = raster_mode(mode & 15, x4)?;
        let count = mode >> 4;
        let [vs, ps] = [24, 28].map(|i| word(b, i) as usize);
        let elements = word(b, 32) as usize;
        let (header, depth) = if matches!(
            word(b, 0),
            DEPTH_PROGRAM | MSAA_DEPTH_PROGRAM | STENCIL_PROGRAM | DEPTH_ONLY_PROGRAM
        ) {
            if b.len() < 40 || !matches!(word(b, 36), 1..=9 | 18..=25) {
                return Err("invalid D3D12 display depth mode".into());
            }
            (40, word(b, 36))
        } else {
            (36, 0)
        };
        let (header, stencil) = if word(b, 0) == STENCIL_PROGRAM {
            if b.len() < 48 {
                return Err("truncated D3D12 display stencil state".into());
            }
            let stencil = Stencil {
                ops: word(b, 40),
                masks: word(b, 44),
            };
            if !stencil.valid() {
                return Err("invalid D3D12 display stencil state".into());
            }
            (48, stencil)
        } else {
            (header, Stencil::default())
        };
        let depth_only = word(b, 0) == DEPTH_ONLY_PROGRAM;
        let (header, bias) = if depth_only {
            if b.len() < 48 || !(18..=25).contains(&depth) || color != 0 || lines != 0 {
                return Err("invalid D3D12 depth-only pipeline".into());
            }
            (
                48,
                state::Bias {
                    constant: word(b, 40) as i32,
                    slope: word(b, 44),
                },
            )
        } else {
            (header, state::Bias::default())
        };
        let (header, mrt) = display_colors(b, header, count, x4, depth_only, depth, color)?;
        let start = header + 12 * elements;
        let dest = slot(program, MAX_PROGRAMS)?;
        if self.programs.contains_key(&dest)
            || ccw > 1
            || !state::valid_color(color)
            || !(1..=MAX_SHADERS).contains(&vs)
            || !bias.valid()
            || ps > MAX_SHADERS
            || (!depth_only && ps == 0)
            || elements > 16
            || b.len() != start + vs + ps
        {
            return Err("invalid D3D12 display pipeline".into());
        }
        let (vertex, pixel) = b[start..].split_at(vs);
        let layout = &b[header..start];
        let shaders = if crate::dxil::selected(vertex) {
            dxil::Stages::receive(self.gpu.raw, vertex, pixel, layout)?
        } else {
            d3d11::Program::lab_compile12(self.gpu.raw, vertex, pixel, layout)?
        };
        if !shaders.writes_color && color != 0 {
            return Err("D3D12 color writes without a shader output".into());
        }
        if mrt
            .writes
            .iter()
            .zip(shaders.color_masks)
            .any(|(&write, output)| write & 15 & !output != 0 || write > 15 && output != 15)
            || (mrt.count == 0 && shaders.color_masks[0] == 0 && color != 0)
        {
            return Err("unwritten D3D12 display color output".into());
        }
        let bytes = (shaders.vertex.len() + shaders.pixel.len()) * 4;
        if !self.budget.reserve(self.programs.len(), bytes, 0) {
            return Err("D3D12 display shader cache full".into());
        }
        self.programs.insert(
            dest,
            (
                shaders,
                Raster {
                    program,
                    depth_clamp,
                    depth_only: u32::from(depth_only),
                    mrt,
                    cull,
                    lines,
                    bias,
                    ccw,
                    color,
                    depth,
                    bias_clamp: 0.,
                },
                stencil,
                x4,
            ),
        );
        Ok(())
    }
    fn upload(&mut self, b: &[u8]) -> Result<()> {
        if b.len() <= 20 {
            return Err("empty D3D12 display upload".into());
        }
        let [id, size, offset] = [8, 12, 16].map(|i| word(b, i));
        let data = &b[20..];
        let len = data.len() as u32;
        let capacity = &mut self.buffers[slot(id, MAX_BUFFERS)?];
        if size > MAX_BUFFER_SIZE || offset > size || len > size - offset {
            return Err("invalid D3D12 display upload".into());
        }
        let raw = self.gpu.raw;
        if *capacity != size {
            if *capacity != 0 {
                unsafe { black_gpu_buffer_release(raw, id) }
            }
            *capacity = size;
        }
        vk(
            unsafe { black_lab_geometry12(raw, id, size, data.as_ptr(), offset, len) },
            "display geometry upload",
        )
    }
    fn kernel(&mut self, b: &[u8]) -> Result<()> {
        if !(13..=12 + MAX_COMPUTE).contains(&b.len()) {
            return Err("invalid D3D12 compute shader length".into());
        }
        let dest = slot(word(b, 8), MAX_PROGRAMS)?;
        if self.kernels.contains_key(&dest) {
            return Err("duplicate D3D12 compute shader".into());
        }
        let shader = compute::compile(&b[12..])?;
        if !self
            .budget
            .reserve(self.kernels.len(), shader.words.len() * 4, 0)
        {
            return Err("D3D12 display shader cache full".into());
        }
        self.kernels.insert(dest, shader);
        Ok(())
    }

    fn dispatch(&mut self, data: &mut &[u8]) -> Result<()> {
        let program = next(data)?;
        let groups = [next(data)?, next(data)?, next(data)?];
        let shader = self
            .kernels
            .get(&slot(program, MAX_PROGRAMS)?)
            .ok_or("unknown D3D12 compute pipeline")?;
        d3d11::validate_dispatch(shader.threads, groups)?;
        if groups.contains(&0) {
            return Err("empty D3D12 display dispatch".into());
        }
        if let Some(offsets) = shader.window {
            let mut args = *data;
            let len = next(&mut args)? as usize;
            let bytes = take(&mut args, len)?;
            let base = next(&mut args)?;
            compute::check_window(offsets, shader.threads, groups, bytes, base)?;
        }
        let mut outputs = [0; 8];
        self.items.clear();
        for b in &shader.bindings {
            let item = if b.number >= d3d11::STAGE_SLOTS {
                let id = next(data)?;
                let (resource, format, _) = self.textures.output(id, 4)?;
                if outputs.contains(&id) {
                    return Err("duplicate D3D12 display storage image".into());
                }
                *outputs
                    .get_mut((b.number - d3d11::STAGE_SLOTS) as usize)
                    .ok_or("invalid D3D12 UAV register")? = id;
                Bound12 {
                    resource,
                    format,
                    sampler: [0; 13],
                }
            } else {
                descriptor(self.gpu.raw, &mut self.textures, b, data)?
            };
            self.items.push(item);
        }
        compute::issue(self.gpu.raw, program, shader, &self.items, groups)?;
        for id in outputs {
            if id != 0 {
                self.textures.written(id)?;
            }
        }
        Ok(())
    }

    fn clear(&mut self, data: &mut &[u8], uav: bool) -> Result<bool> {
        let id = next(data)?;
        let rgba = color(data)?;
        let gpu = self.gpu.raw;
        if uav {
            let (dest, format, size) = self.textures.clear_output(id)?;
            let rects = regions(data, size)?;
            if format != RGBA8 && (!surfaces::float_volume(format) || !rects.is_empty()) {
                return Err("unsupported D3D12 display UAV clear format".into());
            }
            if rects.is_empty() {
                vk(
                    unsafe { surfaces::black_gpu_clear_uav12(gpu, dest, rgba.as_ptr(), 0) },
                    "display UAV clear",
                )?;
            } else {
                clear_rects(gpu, dest, &rgba, &rects)?;
            }
        } else if id == 0 {
            vk(
                unsafe { black_gpu_clear(gpu, rgba.as_ptr()) },
                "display clear",
            )?;
            return Ok(true);
        } else {
            self.textures.clear_color(gpu, id, &rgba)?;
        }
        self.textures.written(id & !ALTERNATE_VIEW)?;
        Ok(false)
    }

    fn draw(&mut self, data: &mut &[u8], target: u32, remaining: &mut u32) -> Result<()> {
        let b = take(data, DRAW)?;
        let stride = word(b, 80);
        let [
            program,
            id,
            offset,
            limit,
            indices,
            index_offset,
            format,
            base,
            first,
            count,
        ] = [0, 4, 8, 12, 16, 20, 24, 28, 32, 36].map(|i| word(b, i));
        *remaining = remaining
            .checked_sub(count)
            .ok_or("too many D3D12 display vertices")?;
        let (shaders, raster, stencil, x4) = self
            .programs
            .get(&slot(program, MAX_PROGRAMS)?)
            .ok_or("unknown D3D12 display pipeline")?;
        let depth_only = raster.depth_only != 0;
        let (surface, size) = if depth_only {
            let (dest, format, size) = self.textures.output(target, 2)?;
            if !matches!(format, 39 | 40) {
                return Err("D3D12 depth-only display target requires D32".into());
            }
            (dest, size)
        } else if target == 0 {
            (std::ptr::null_mut(), self.size)
        } else {
            let (dest, _, size) = self.textures.output(target, 1)?;
            (dest, size)
        };
        self.textures.check_samples(target, *x4)?;
        let mrt = raster.mrt;
        let mut ids = [0u32; 7];
        let mut extra = [std::ptr::null_mut(); 7];
        if mrt.count != 0 {
            if self.textures.output(target, 1)?.1 != mrt.formats[0] {
                return Err("D3D12 display color format mismatch".into());
            }
            for i in 0..mrt.count as usize - 1 {
                let id = next(data)?;
                let (ptr, format, dims) = self.textures.output(id, 1)?;
                self.textures.check_samples(id, false)?;
                if dims != size
                    || format != mrt.formats[i + 1]
                    || id == target
                    || ids[..i].contains(&id)
                {
                    return Err("duplicate or incompatible display render target".into());
                }
                ids[i] = id;
                extra[i] = ptr;
            }
        }
        let mut stencil_ref = 0;
        let depth = if raster.depth == 0 {
            std::ptr::null_mut()
        } else {
            let id = if depth_only { target } else { next(data)? };
            if mrt.count != 0 {
                let format = self.textures.output(id, 2)?.1;
                if format != mrt.depth && (format, mrt.depth) != (39, 40) {
                    return Err("D3D12 display depth format mismatch".into());
                }
            }
            if stencil.ops != 0 {
                if self.textures.output(id, 2)?.1 != 20 {
                    return Err("D3D12 display stencil needs D32S8".into());
                }
                stencil_ref = u8::try_from(next(data)?).map_err(|_| "invalid stencil reference")?;
            }
            self.textures.prepare_depth(self.gpu.raw, id, size, *x4)?
        };
        for attribute in &shaders.attributes {
            let [_, offset, format] = attribute.wire()?;
            let size =
                d3d11::Attribute::width(format).ok_or("invalid D3D12 display attribute format")?;
            if offset + size > stride {
                return Err("D3D12 display attribute exceeds stride".into());
            }
        }
        let viewport = [40, 44, 48, 52, 56, 60].map(|i| f32::from_bits(word(b, i)));
        let scissor = [64, 68, 72, 76].map(|i| word(b, i));
        draw_bounds(
            &self.buffers,
            size,
            [
                id,
                offset,
                limit,
                indices,
                index_offset,
                format,
                base,
                first,
                count,
            ],
            (stride, !shaders.attributes.is_empty()),
            raster.lines,
            viewport,
            scissor,
        )?;
        let mut state = State {
            stencil_ref,
            viewport,
            scissor,
            index: Index {
                id: indices,
                offset: index_offset,
                format,
                base: 0,
            },
            ..Default::default()
        };
        state.streams[0] = Stream { id, offset, stride };
        state.limits[0] = limit;
        let args = Args {
            first,
            count,
            base: base as i32,
            indexed: indices != 0,
            instances: 1,
            instance_start: 0,
        };
        self.items.clear();
        for binding in &shaders.bindings {
            let item = descriptor(self.gpu.raw, &mut self.textures, binding, data)?;
            if !item.resource.is_null()
                && (item.resource == surface
                    || extra.contains(&item.resource.cast_mut())
                    || (item.resource == depth && raster.depth & 16 != 0))
            {
                return Err("aliased D3D12 display attachment".into());
            }
            self.items.push(item);
        }
        if target != 0 && !depth_only {
            self.textures.prepare_draw(self.gpu.raw, target)?;
        }
        for id in ids.into_iter().take_while(|&v| v != 0) {
            self.textures.prepare_draw(self.gpu.raw, id)?;
        }
        Call::draw(
            self.gpu.raw,
            shaders,
            (*raster, *stencil, None),
            &state,
            &args,
            (surface, depth, extra),
            &self.items,
        )?;
        if target != 0 {
            self.textures.written(target)?;
            for id in ids.into_iter().take_while(|&v| v != 0) {
                self.textures.written(id)?;
            }
        }
        Ok(())
    }
    fn execute(&mut self, b: &[u8], rendering: bool) -> Result<()> {
        self.textures.ready()?;
        if !(HEADER + 4..=MAX_BATCH).contains(&b.len()) {
            return Err("invalid D3D12 display batch".into());
        }
        self.readback.begin(word(b, 8))?;
        let mut data = &b[HEADER..];
        let mut count = 0;
        // Preserve the previous aggregate budget while allowing larger individual draws.
        let mut remaining = 1 << 29;
        let mut cleared = false;
        while !data.is_empty() {
            count += 1;
            if count > MAX_COMMANDS {
                return Err("too many D3D12 display commands".into());
            }
            match next(&mut data)? {
                OP_CLEAR => {
                    if !rendering && data.len() >= 4 && word(data, 0) == 0 {
                        return Err("display clear in auxiliary batch".into());
                    }
                    cleared |= self.clear(&mut data, false)?;
                }
                OP_CLEAR_UAV => {
                    self.clear(&mut data, true)?;
                }
                OP_CLEAR_DS => {
                    let id = next(&mut data)?;
                    let flags = next(&mut data)?;
                    let value = f32::from_bits(next(&mut data)?);
                    let stencil = next(&mut data)?;
                    let (depth, format, _) = self.textures.output(id, 2)?;
                    if format != 20
                        || !(1..=3).contains(&flags)
                        || !(0.0..=1.0).contains(&value)
                        || stencil > 255
                    {
                        return Err("invalid D3D12 display stencil clear".into());
                    }
                    vk(
                        unsafe {
                            surfaces::black_surface_clear_depth_stencil12(
                                self.gpu.raw,
                                depth,
                                flags,
                                value,
                                stencil,
                            )
                        },
                        "display depth stencil clear",
                    )?;
                    self.textures.written(id)?;
                }
                OP_CLEAR_DEPTH => {
                    let id = next(&mut data)?;
                    let value = f32::from_bits(next(&mut data)?);
                    if !(0.0..=1.0).contains(&value) {
                        return Err("invalid D3D12 display depth clear".into());
                    }
                    let (depth, _, _) = self.textures.output(id, 2)?;
                    vk(
                        unsafe {
                            surfaces::black_surface_clear_depth12(self.gpu.raw, depth, value)
                        },
                        "display depth clear",
                    )?;
                    self.textures.written(id)?;
                }
                OP_DRAW => {
                    let target = next(&mut data)?;
                    if target == 0 && !cleared {
                        return Err("uncleared D3D12 display target".into());
                    }
                    self.draw(&mut data, target, &mut remaining)?;
                }
                OP_DISPATCH => self.dispatch(&mut data)?,
                OP_RESOLVE => {
                    let source = next(&mut data)?;
                    let target = next(&mut data)?;
                    let format = next(&mut data)?;
                    if target == 0 && !rendering {
                        return Err("D3D12 display resolve in auxiliary batch".into());
                    }
                    self.textures
                        .resolve(self.gpu.raw, source, target, format, self.size)?;
                    cleared |= target == 0;
                }
                OP_CLEAR_MIP => {
                    let id = next(&mut data)?;
                    let mip = next(&mut data)?;
                    let rgba = color(&mut data)?;
                    let (dst, _) = self.textures.mip(id, mip, false)?;
                    vk(
                        unsafe {
                            surfaces::black_gpu_clear_uav12(self.gpu.raw, dst, rgba.as_ptr(), mip)
                        },
                        "display mip clear",
                    )?;
                    self.textures.written(id)?;
                }
                OP_COPY_MIP => {
                    let id = next(&mut data)?;
                    let mip = next(&mut data)?;
                    let src = next(&mut data)?;
                    self.textures.copy_mip(self.gpu.raw, id, mip, src)?;
                }
                OP_READ_MIP => {
                    let id = next(&mut data)?;
                    let mip = next(&mut data)?;
                    let (src, extent) = self.textures.mip(id, mip, true)?;
                    self.readback.copy_level(self.gpu.raw, src, extent, mip)?;
                }
                OP_COPY_COLOR => {
                    let source = next(&mut data)?;
                    let target = next(&mut data)?;
                    self.textures.copy_color(self.gpu.raw, source, target)?;
                }
                OP_COPY_DEPTH => {
                    let source = next(&mut data)?;
                    let target = next(&mut data)?;
                    self.textures.copy_depth(self.gpu.raw, source, target)?;
                }
                OP_READBACK => {
                    let id = next(&mut data)?;
                    let (src, format, [w, h, depth]) = if id == 0 && cleared {
                        (std::ptr::null_mut(), RGBA8, [self.size[0], self.size[1], 1])
                    } else {
                        self.textures.image(id)?
                    };
                    self.readback
                        .copy(self.gpu.raw, src, [w, h, depth, format])?;
                }
                OP_UAV => vk(
                    unsafe { black_gpu_global_uav12(self.gpu.raw) },
                    "display global UAV barrier",
                )?,
                _ => return Err("invalid D3D12 display command".into()),
            }
        }
        self.readback.ready()?;
        if !rendering {
            vk(
                unsafe { black_gpu_submit12(self.gpu.raw, 0) },
                "display auxiliary submission",
            )?;
            return vk(
                unsafe { black_gpu_complete(self.gpu.raw, 1) },
                "display auxiliary fence",
            );
        }
        if !cleared {
            return Err("missing D3D12 display target".into());
        }
        #[cfg(black_mac_vulkan)]
        if self.capture.is_some() {
            vk(
                unsafe { black_gpu_copy(self.gpu.raw) },
                "display capture copy",
            )?;
        }
        self.gpu.swap.submit(self.gpu.raw, None).map(drop)
    }
    fn wait(&mut self) -> Result<()> {
        vk(
            self.gpu
                .swap
                .complete(self.gpu.raw, true, &mut self.gpu.memory)?,
            "display fence",
        )?;
        #[cfg(black_mac_vulkan)]
        if let Some((dir, bytes)) = self.capture.as_mut() {
            vk(
                unsafe { black_gpu_readback(self.gpu.raw, bytes.as_mut_ptr(), bytes.len()) },
                "display capture read",
            )?;
            let file = dir.join(format!("frame-{}.rgba", self.frames + 1));
            let mut out = std::fs::File::create_new(file).map_err(|e| e.to_string())?;
            std::io::Write::write_all(&mut out, bytes).map_err(|e| e.to_string())?;
        }
        Ok(())
    }
    fn advance(&mut self) -> Result<()> {
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or("D3D12 display sequence")?;
        Ok(())
    }
    fn reply(&mut self, link: &mut Link) -> Result<()> {
        self.readback.send(link, self.sequence)?;
        send(link, &pad_feedback(self.sequence, 0, BlackPad::default()))
    }
    fn present_reply(&mut self, link: &mut Link, _pad: Option<BlackPad>) -> Result<()> {
        self.readback.send(link, self.sequence)?;
        // A queued swap has no release fence on its first frame and stale input afterwards.
        #[cfg(target_os = "android")]
        let ack = d3d11::lab::receiver::current_input(self.sequence);
        #[cfg(black_mac_vulkan)]
        let ack = pad_feedback(
            self.sequence,
            _pad.is_some() as i32,
            _pad.unwrap_or_default(),
        );
        send(link, &ack)
    }
}

pub(in crate::win) fn render(link: &mut Link, data: &mut [u8], n: usize) -> Result<()> {
    let mut device = Device::start(&data[..n])?;
    if n == 20 {
        link.send(&initial_input()).map_err(|e| e.to_string())?;
    }
    let mut waited = false;
    let mut large = Vec::new();
    loop {
        let n = link.recv(data).map_err(|e| e.to_string())?;
        let b = &data[..n];
        if n < 8 || word(b, 4) != device.sequence {
            return Err("invalid D3D12 display sequence".into());
        }
        let b = if word(b, 0) == EXTENDED {
            if n != 12 || device.gpu.swap.queued() {
                return Err("invalid D3D12 extended record".into());
            }
            let len = word(b, 8) as usize;
            if !(MAX + 1..=MAX_BATCH).contains(&len) {
                return Err("invalid D3D12 extended length".into());
            }
            if len + 16 > large.len() {
                large.resize(len + 16, 0);
            }
            link.recv_bulk(&mut large[..len + 16])
                .map_err(|e| e.to_string())?;
            if word(&large, 4) != device.sequence
                || !matches!(
                    word(&large, 0),
                    PROGRAM
                        | STENCIL_PROGRAM
                        | DEPTH_ONLY_PROGRAM
                        | DEPTH_PROGRAM
                        | MSAA_PROGRAM
                        | MSAA_DEPTH_PROGRAM
                        | COMPUTE_PROGRAM
                        | EXECUTE
                        | AUXILIARY
                )
            {
                return Err("invalid D3D12 extended command".into());
            }
            &large[..len]
        } else {
            b
        };
        match (device.gpu.swap.queued(), word(b, 0)) {
            (false, DROP_TEXTURE) if n == 12 => {
                device
                    .textures
                    .release(device.gpu.raw, word(b, 8), device.sequence)?
            }
            (
                false,
                TEXTURE | EXTENDED_TEXTURE | LINE_TEXTURE | LINE_MIPS | DEPTH_UPLOAD | TEXTURE_ROWS,
            ) => device.textures.upload(device.gpu.raw, b)?,
            (
                false,
                SURFACE | MSAA_SURFACE | EMPTY_TEXTURE | LINE_SURFACE | EMPTY_LINE | VOLUME_SURFACE
                | MIP_SURFACE,
            ) => device.textures.create(device.gpu.raw, b)?,
            (false, COMPUTE_PROGRAM) => device.kernel(b)?,
            (
                false,
                PROGRAM | STENCIL_PROGRAM | DEPTH_PROGRAM | DEPTH_ONLY_PROGRAM | MSAA_PROGRAM
                | MSAA_DEPTH_PROGRAM,
            ) => device.pipeline(b)?,
            (false, UPLOAD) => device.upload(b)?,
            (false, EXECUTE) => device.execute(b, true)?,
            (false, AUXILIARY) => {
                device.execute(b, false)?;
                device.reply(link)?;
                device.advance()?;
            }
            (true, WAIT) if n == 8 && !waited => {
                device.wait()?;
                device.reply(link)?;
                waited = true;
            }
            (true, PUBLISH) if n == 8 => {
                let pad = device
                    .gpu
                    .swap
                    .publish(device.gpu.raw, &mut device.gpu.memory)?;
                if !waited {
                    device.wait()?;
                }
                device.present_reply(link, pad)?;
                device.advance()?;
                device.frames += 1;
                waited = false;
            }
            (false, FINISH) if n == 8 && device.frames > 0 => {
                device.textures.ready()?;
                device.gpu.swap.drain(device.gpu.raw)?;
                return device.reply(link);
            }
            _ => return Err("unexpected D3D12 display record".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(black_mac_vulkan)]
    #[test]
    fn uploaded_mips_and_volumes_require_matching_shader_dimensions() -> Result<()> {
        let mut gpu = Graphics::default();
        assert!(dxgi::Catalog::default().device(0, &mut gpu.raw)?);
        let mut textures = textures::Textures::default();
        let mut record = Vec::new();
        let chunk = (MAX - 36) & !3;
        for (id, depth, levels, size) in [(1, 0, 2, 81920), (2, 1, 1, 65536), (3, 2, 1, 131072)] {
            for offset in (0..size).step_by(chunk) {
                record.clear();
                append(
                    &mut record,
                    [
                        EXTENDED_TEXTURE,
                        1,
                        id,
                        128,
                        128,
                        27,
                        depth,
                        levels,
                        offset as u32,
                    ],
                );
                record.resize(36 + chunk.min(size - offset), id as u8);
                textures.upload(gpu.raw, &record)?;
                if offset + chunk < size {
                    assert!(textures.ready().is_err());
                }
            }
            textures.ready()?;
            let mut shader = d3d11::Binding {
                number: 0,
                vectors: 0,
                layers: 1,
            };
            let view = id.to_le_bytes();
            let alternate = (id | ALTERNATE_VIEW).to_le_bytes();
            let expected = if depth == 0 { 1 } else { u32::MAX - 1 };
            for layers in [0, 1, 2, u32::MAX - 1, u32::MAX] {
                shader.layers = layers;
                let item = descriptor(gpu.raw, &mut textures, &shader, &mut &view[..]);
                if layers == expected {
                    let linear = item?;
                    let srgb = descriptor(gpu.raw, &mut textures, &shader, &mut &alternate[..])?;
                    assert_eq!((linear.format, srgb.format), (28, 29));
                    assert_eq!(linear.resource, srgb.resource);
                    assert!(!linear.resource.is_null());
                } else {
                    assert!(item.is_err());
                }
            }
        }
        vk(
            unsafe { black_gpu_submit12(gpu.raw, 0) },
            "display texture submit",
        )?;
        vk(
            unsafe { black_gpu_complete(gpu.raw, 1) },
            "display texture fence",
        )?;
        for id in 1..=3 {
            textures.release(gpu.raw, id, 2)?;
        }
        Ok(())
    }

    #[test]
    fn display_colors_validate_cardinality_formats_depth_and_masks() {
        let mut data = Vec::new();
        append(&mut data, [20, 24, 7, 11, 3]);
        let parse = |data: &[u8], count| display_colors(data, 0, count, false, false, 1, 7);
        let (end, mrt) = parse(&data, 2).unwrap();
        assert_eq!(end, data.len());
        assert_eq!(mrt.writes, [7, 3, 0, 0, 0, 0, 0, 0]);
        assert_eq!(mrt.formats, [24, 11, 0, 0, 0, 0, 0, 0]);
        assert!(parse(&data[..19], 2).is_err());
        for n in [1, 3, 9, u32::MAX] {
            assert!(parse(&data, n).is_err());
        }
        for (offset, value) in [(0, 0), (4, 0), (8, 3), (12, 36), (16, 16)] {
            let mut invalid = data.clone();
            invalid[offset] = value;
            assert!(parse(&invalid, 2).is_err());
        }
        assert!(display_colors(&data, 0, 2, true, false, 1, 7).is_err());
        assert!(display_colors(&data, 0, 2, false, true, 1, 7).is_err());
    }

    #[test]
    fn raster_word_rejects_unknown_bits_and_multisampled_lines() {
        for cull in 0..=2 {
            for x4 in [false, true] {
                assert_eq!(raster_mode(cull, x4).unwrap(), (cull, 0, 0));
                assert_eq!(raster_mode(8 | cull, x4).unwrap(), (cull, 0, 1));
            }
            assert_eq!(raster_mode(4 | cull, false).unwrap(), (cull, 1, 0));
            assert_eq!(raster_mode(12 | cull, false).unwrap(), (cull, 1, 1));
            assert!(raster_mode(12 | cull, true).is_err());
            assert!(raster_mode(4 | cull, true).is_err());
        }
        for invalid in [3, 7, 11, 15, 16, 1 << 31, u32::MAX] {
            assert!(raster_mode(invalid, false).is_err());
        }
    }

    #[test]
    fn validates_clear_colors_and_clipped_rectangles_before_dispatch() {
        let mut b = Vec::new();
        append(&mut b, [1, 0, 1, 64, 32]);
        for n in 0..b.len() {
            assert!(regions(&mut &b[..n], [64, 32]).is_err());
        }
        assert_eq!(regions(&mut &b[..], [64, 32]).unwrap(), [[0, 1, 64, 32]]);
        for words in [
            [1, 0, 1, 65, 32],
            [1, 0, 0, 64, 33],
            [1, 1, 0, 1, 1],
            [1, 0, 2, 1, 1],
            [4097, 0, 0, 1, 1],
        ] {
            b.clear();
            append(&mut b, words);
            assert!(regions(&mut &b[..], [64, 32]).is_err());
        }
        for bad in [f32::NAN, f32::NEG_INFINITY, f32::INFINITY] {
            b.clear();
            append(&mut b, [0, 0, 0, bad.to_bits()]);
            assert!(color(&mut &b[..]).is_err());
        }
        assert!(color(&mut &[0; 15][..]).is_err());
        assert_eq!(color(&mut &[0; 16][..]).unwrap(), [0.; 4]);
    }

    #[test]
    fn descriptors_follow_shader_limits() {
        let mut textures = textures::Textures::default();
        let gpu = std::ptr::null_mut();
        let mut binding = d3d11::Binding {
            number: 0,
            vectors: 0,
            layers: 1,
        };
        let absent = 1u32.to_le_bytes();
        assert!(descriptor(gpu, &mut textures, &binding, &mut &absent[..]).is_err());
        binding.number = d3d11::STAGE_SLOTS + d3d11::SAMPLER_BASE;
        assert!(descriptor(gpu, &mut textures, &binding, &mut &[0; 52][..]).is_err());
        binding.number = d3d11::BUFFER_BASE;
        binding.vectors = 2;
        let bytes = [7u8; 36];
        for n in 0..32 {
            assert!(descriptor(gpu, &mut textures, &binding, &mut &bytes[..n]).is_err());
        }
        let mut data = &bytes[..];
        let cb = descriptor(gpu, &mut textures, &binding, &mut data).unwrap();
        assert_eq!(cb.format, 32);
        assert_eq!(cb.resource, bytes.as_ptr().cast());
        assert_eq!(data.len(), 4);
    }
}
