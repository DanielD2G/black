// Recognize a draw that only copies one image to the back buffer, texel by
// texel. The pixel shader is checked once per pipeline. The vertices come from
// guest memory, so the vertex shader runs here on the few corners of each draw.
// Anything this does not understand is an ordinary draw.
use super::*;
use crate::dxil_spirv::Shader;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{
    LazyLock, Mutex,
    atomic::{AtomicU32, Ordering::Relaxed},
};

mod module;
use module::{Fault, Io, Module, Scalar};

type Vertex = [(u32, [f32; 4]); 16];
type Covers = std::result::Result<(), &'static str>;

// A game draws the same quad every frame. The answer depends on the vertices,
// the culling and the constants that the shader read, and on nothing else.
#[derive(Default)]
struct Last(Mutex<Option<Answer>>);

struct Answer {
    vertices: Vec<Vertex>,
    raster: (bool, u32, bool),
    reads: Vec<(u32, u32, Option<u32>)>,
    result: Covers,
}

impl PartialEq for Last {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

#[derive(PartialEq)]
pub(super) struct Copy {
    vertex: Module,
    constants: Vec<(u32, u32)>,
    pub(super) image: u32,
    pub(super) sampler: u32,
    uv: [(u32, u32); 2],
    last: Last,
}

pub(super) struct Quad<'a> {
    pub(super) vertices: &'a [Vertex],
    pub(super) strip: bool,
    pub(super) cull: u32,
    pub(super) ccw: bool,
}

impl Copy {
    // Bindings are numbered in stage order, as in spirv::link.
    pub(super) fn new(modules: &[(u32, Shader)]) -> Option<Self> {
        let [(1, vs), (0, ps)] = modules else {
            return None;
        };
        let pixel = Module::parse(&ps.words).ok()?;
        if !pixel.plain_inputs() {
            return None;
        }
        let mut out = HashMap::new();
        pixel.run(&|_, _| None, &|_, _, _| None, &mut out).ok()?;
        let mut found = None;
        for c in 0..4 {
            let Some(Scalar::Texel {
                image,
                sampler,
                uv,
                component,
            }) = out.remove(&(Io::Location(0), c))
            else {
                return None;
            };
            if component != c || found.is_some_and(|f| f != (image, sampler, uv)) {
                return None;
            }
            found = Some((image, sampler, uv));
        }
        if !out.is_empty() {
            return None;
        }
        let (image, sampler, uv) = found?;
        let slot = |binding, kind| {
            let i = ps
                .bindings
                .iter()
                .position(|b| b.binding == binding && b.kind == kind && b.count == 1)?;
            Some((vs.bindings.len() + i) as u32)
        };
        Some(Self {
            image: slot(image, 0)?,
            sampler: slot(sampler, 3)?,
            uv,
            last: Last::default(),
            vertex: Module::parse(&vs.words).ok()?,
            constants: vs
                .bindings
                .iter()
                .enumerate()
                .map(|(i, b)| (b.binding, i as u32))
                .collect(),
        })
    }

    // Every pixel center must read the texel with its own coordinates, and the
    // triangles must cover the whole target exactly once.
    pub(super) fn covers(
        &self,
        quad: &Quad<'_>,
        constants: &dyn Fn(u32) -> Option<*const [u8]>,
    ) -> Covers {
        let load = |binding, offset: u32| {
            let slot = self.constants.iter().find(|c| c.0 == binding)?.1;
            // The callback lends bound guest memory for this call only.
            let data = unsafe { &*constants(slot)? };
            let bytes = data.get(offset as usize..offset as usize + 4)?;
            Some(u32::from_le_bytes(bytes.try_into().unwrap()))
        };
        let raster = (quad.strip, quad.cull, quad.ccw);
        let mut last = self.last.0.lock().unwrap();
        if let Some(old) = &*last
            && old.raster == raster
            && old.vertices == quad.vertices
            && old.reads.iter().all(|r| load(r.0, r.1) == r.2)
        {
            return old.result;
        }
        let reads = RefCell::new(Vec::new());
        let result = self.evaluate(quad, &|binding, offset| {
            let value = load(binding, offset);
            reads.borrow_mut().push((binding, offset, value));
            value
        });
        *last = Some(Answer {
            vertices: quad.vertices.to_vec(),
            raster,
            reads: reads.into_inner(),
            result,
        });
        result
    }

    fn evaluate(&self, quad: &Quad<'_>, load: &dyn Fn(u32, u32) -> Option<u32>) -> Covers {
        let mut corners = Vec::with_capacity(quad.vertices.len());
        for vertex in quad.vertices {
            let mut out = HashMap::new();
            let input = |io, c: u32| match io {
                Io::Location(l) => vertex
                    .iter()
                    .find(|v| v.0 == l)
                    .map(|v| v.1[c as usize].to_bits()),
                Io::Builtin(_) => None,
            };
            self.vertex
                .run(&input, &|b, offset, _| load(b, offset), &mut out)
                .map_err(|e| match e {
                    Fault::Unsupported => "vertex-op",
                    Fault::Limit => "vertex-steps",
                })?;
            let get = |key| match out.get(&key) {
                Some(Scalar::Bits(v)) => Some(f32::from_bits(*v)),
                _ => None,
            };
            let position = |c| get((Io::Builtin(0), c)).ok_or("position");
            let [x, y, z, w] = [position(0)?, position(1)?, position(2)?, position(3)?];
            let uv = |i: usize| get((Io::Location(self.uv[i].0), self.uv[i].1)).ok_or("uv");
            let [u, v] = [uv(0)?, uv(1)?];
            if w != 1.0 || !(0.0..=1.0).contains(&z) {
                return Err("depth");
            }
            // A 256th of a texel at 8192, below the filter's own precision.
            let near = |a: f32, b: f32| (a - b).abs() < 1.0 / (256.0 * 8192.0);
            if !near(u, (x + 1.0) / 2.0) || !near(v, (1.0 - y) / 2.0) {
                return Err("scale");
            }
            let corner = match (x, y) {
                _ if near(x, -1.0) && near(y, 1.0) => 0,
                _ if near(x, 1.0) && near(y, 1.0) => 1,
                _ if near(x, 1.0) && near(y, -1.0) => 2,
                _ if near(x, -1.0) && near(y, -1.0) => 3,
                _ => return Err("corner"),
            };
            corners.push(corner);
        }
        // Corners are numbered clockwise on screen.
        let triangles = match (corners.as_slice(), quad.strip) {
            (&[a, b, c, d], true) => [[a, b, c], [c, b, d]],
            (&[a, b, c, d, e, f], false) => [[a, b, c], [d, e, f]],
            _ => return Err("count"),
        };
        let mut missing = [0; 2];
        for (t, hole) in triangles.iter().zip(&mut missing) {
            let mask = t.iter().fold(0u32, |m, c| m | 1 << c);
            if mask.count_ones() != 3 {
                return Err("degenerate");
            }
            *hole = (!mask & 15).trailing_zeros();
            let next = |a: u32, b: u32| (b + 4 - a) % 4;
            let clockwise = next(t[0], t[1]) + next(t[1], t[2]) + next(t[2], t[0]) == 4;
            let front = clockwise != quad.ccw;
            // Vulkan's cull bits: one drops front faces, two drops back faces.
            if quad.cull & if front { 1 } else { 2 } != 0 {
                return Err("culled");
            }
        }
        // The two halves share a diagonal only when they lack opposite corners.
        if missing[0] ^ missing[1] != 2 {
            return Err("overlap");
        }
        Ok(())
    }
}

pub(super) fn decode(format: u32, bytes: &[u8]) -> Option<[f32; 4]> {
    let float = |i: usize| {
        Some(f32::from_le_bytes(
            bytes.get(i * 4..i * 4 + 4)?.try_into().ok()?,
        ))
    };
    let half = |i: usize| {
        let v = u16::from_le_bytes(bytes.get(i * 2..i * 2 + 2)?.try_into().ok()?);
        let (sign, exp, frac) = (
            u32::from(v >> 15),
            u32::from(v >> 10 & 31),
            u32::from(v & 1023),
        );
        let magnitude = match exp {
            0 => frac as f32 * 2f32.powi(-24),
            31 => return None,
            _ => f32::from_bits((exp + 112) << 23 | frac << 13),
        };
        Some(if sign == 0 { magnitude } else { -magnitude })
    };
    let norm = |i: usize| Some(f32::from(*bytes.get(i)?) / 255.0);
    Some(match format {
        2 => [float(0)?, float(1)?, float(2)?, float(3)?],
        6 => [float(0)?, float(1)?, float(2)?, 1.0],
        16 => [float(0)?, float(1)?, 0.0, 1.0],
        41 => [float(0)?, 0.0, 0.0, 1.0],
        10 => [half(0)?, half(1)?, half(2)?, half(3)?],
        34 => [half(0)?, half(1)?, 0.0, 1.0],
        28 => [norm(0)?, norm(1)?, norm(2)?, norm(3)?],
        _ => return None,
    })
}

// The first reasons a candidate is refused, for BLACK_GPU_STATS.
pub(super) fn report(result: std::result::Result<bool, &'static str>) {
    static ENABLED: LazyLock<bool> =
        LazyLock::new(|| std::env::var("BLACK_GPU_STATS").is_ok_and(|v| v == "1"));
    static LEFT: AtomicU32 = AtomicU32::new(16);
    if *ENABLED && LEFT.load(Relaxed) != 0 && LEFT.fetch_sub(1, Relaxed) != 0 {
        eprintln!(
            "compat final_copy result={}",
            result.map_or_else(|e| e, |traded| if traded { "traded" } else { "exact" })
        );
    }
}

impl Call {
    // The image whose texels this draw would copy to the back buffer unchanged.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn final_copy(
        &self,
        native: &dxil::Native,
        copy: &Copy,
        tables: Option<&Arc<roots::Tables>>,
        surfaces: &surfaces::Surfaces,
        memory: &mut memory::Memory,
        samples: &mut sampling::Execution<'_>,
        [width, height]: [u32; 2],
    ) -> Result<std::result::Result<*mut c_void, &'static str>> {
        let state = &self.state;
        let program = state.graphics().unwrap();
        if samples.counting {
            return Ok(Err("query"));
        }
        if native.pipeline.resident {
            return Ok(Err("heap"));
        }
        let Draws::Direct(args) = &self.args else {
            return Ok(Err("indirect"));
        };
        if state.depth.is_some() || !state.extras.is_empty() {
            return Ok(Err("attachments"));
        }
        let size = [width as f32, height as f32];
        if state.viewport != [0.0, 0.0, size[0], size[1], 0.0, 1.0]
            || state.scissor[..2] != [0, 0]
            || state.scissor[2] < width
            || state.scissor[3] < height
        {
            return Ok(Err("viewport"));
        }
        if args.instances != 1 || !matches!(args.count, 4 | 6) || !matches!(state.topology, 4 | 5) {
            return Ok(Err("primitives"));
        }
        let mut vertices = [[(u32::MAX, [0f32; 4]); 16]; 6];
        let vertices = &mut vertices[..args.count as usize];
        if let Err(reason) = self.fetch(args, vertices, samples)? {
            return Ok(Err(reason));
        }
        native
            .pipeline
            .resolve_copy(tables.map(Arc::as_ref), samples, surfaces, memory)?;
        let quad = Quad {
            vertices,
            strip: state.topology == 5,
            cull: program.raster.cull,
            ccw: program.raster.ccw != 0,
        };
        let covers = copy.covers(&quad, &|slot| samples.host_bytes(slot));
        if let Err(reason) = covers {
            return Ok(Err(reason));
        }
        Ok(samples.copied_image(copy.image, copy.sampler, program.format, [width, height]))
    }

    fn fetch(
        &self,
        args: &Args,
        vertices: &mut [[(u32, [f32; 4]); 16]],
        samples: &sampling::Execution<'_>,
    ) -> Result<std::result::Result<(), &'static str>> {
        let state = &self.state;
        let program = state.graphics().unwrap();
        let read = |id: u32, offset: u64, len: usize| -> Option<&[u8]> {
            let buffer = samples.uploads.get(id).ok()?;
            (id != LOCAL && offset + len as u64 <= buffer.size as u64)
                .then(|| samples.image.bytes(buffer.address + offset, len).ok())?
        };
        for (i, vertex) in vertices.iter_mut().enumerate() {
            let i = u64::from(args.first) + i as u64;
            let index = if args.indexed {
                let width = if state.index.format == 57 { 2 } else { 4 };
                let at = u64::from(state.index.offset) + i * width as u64;
                let Some(bytes) = read(state.index.id, at, width) else {
                    return Ok(Err("index-memory"));
                };
                let mut word = [0; 4];
                word[..width].copy_from_slice(bytes);
                i64::from(u32::from_le_bytes(word))
                    + i64::from(state.index.base)
                    + i64::from(args.base)
            } else {
                i as i64
            };
            if program.shaders.attributes.len() > vertex.len() {
                return Ok(Err("attributes"));
            }
            for (dst, a) in vertex.iter_mut().zip(&program.shaders.attributes) {
                let stream = state.streams[a.slot as usize];
                let size = d3d11::Attribute::width(a.format);
                let (Ok(index), Some(size), 0) = (u64::try_from(index), size, a.rate) else {
                    return Ok(Err("attribute"));
                };
                let at = u64::from(stream.offset) + index * u64::from(stream.stride);
                let Some(bytes) = read(stream.id, at + u64::from(a.offset), size as usize) else {
                    return Ok(Err(if stream.id == LOCAL {
                        "vertex-local"
                    } else {
                        "vertex-memory"
                    }));
                };
                let Some(value) = decode(a.format, bytes) else {
                    return Ok(Err("vertex-format"));
                };
                *dst = (a.location, value);
            }
        }
        Ok(Ok(()))
    }
}

fn plain_view(view: &[u32; 13], target: u32) -> std::result::Result<(), &'static str> {
    // A 2D view of the only level, read with the format it is written with.
    if view[..6] != [target, 4, 0, 1, 0, 1] {
        return Err("view");
    }
    // Another mapping hands the shader other channels than the image holds.
    if view[8] != 0 {
        return Err("mapping");
    }
    Ok(())
}

impl sampling::Execution<'_> {
    fn host_bytes(&self, slot: u32) -> Option<*const [u8]> {
        let item = self.scratch.item(slot)?;
        // Host pointers mark uploads and root constants, never device memory.
        (!item.resource.is_null() && item.sampler[3] == 0).then(|| {
            std::ptr::slice_from_raw_parts(item.resource.cast::<u8>(), item.format as usize)
        })
    }

    fn copied_image(
        &self,
        image: u32,
        sampler: u32,
        target: u32,
        size: [u32; 2],
    ) -> std::result::Result<*mut c_void, &'static str> {
        let (Some(image), Some(sampler)) = (self.scratch.item(image), self.scratch.item(sampler))
        else {
            return Err("descriptors");
        };
        if image.resource.is_null() {
            return Err("empty");
        }
        // Comparison and minimum or maximum filters do not return a texel.
        if sampler.sampler[0] >= 0x80 {
            return Err("filter");
        }
        plain_view(&image.sampler, target)?;
        unsafe extern "C" {
            fn black_surface_extent12(surface: *const c_void, size: *mut u32);
        }
        let mut extent = [0; 2];
        unsafe { black_surface_extent12(image.resource, extent.as_mut_ptr()) };
        if extent != size {
            return Err("extent");
        }
        Ok(image.resource.cast_mut())
    }
}

#[cfg(test)]
mod tests;
