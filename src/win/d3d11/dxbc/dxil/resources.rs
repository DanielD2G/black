use super::super::{
    BITS, BOOL, CONDITIONS, DIRECTION, FLOAT, SAMPLED_VOLUME, UINT, UNIFORM_PTR, VOLUME, ZERO,
};
use super::super::{
    BUFFER_BASE, Binding, IMAGE, SAMPLED, SAMPLER, SAMPLER_BASE, STAGE_SLOTS, UV, VECTOR,
};
use super::{Builder, Function, Metadata, Result, Value, at, emit};

#[cfg(any(test, feature = "ssbo-dxil"))]
include!("ssbo.rs");
#[cfg(any(test, feature = "ssbo-dxil"))]
include!("scatter.rs");
include!("heap.rs");
#[cfg(all(feature = "guarded-dxil", feature = "ssbo-dxil", feature = "wave-dxil"))]
#[path = "sums.rs"]
mod sums;

const UINT4_TEXTURE: (u32, u32) = (2, (4 << 8) | 5);
const STRUCTURED: u32 = 12 | (2 << 8); // StructuredBuffer, four-byte base alignment.

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Class {
    Texture,
    Buffer,
    Sampler,
    Storage,
}

impl Class {
    fn decode(id: u32) -> Result<Self> {
        match id {
            0 => Ok(Self::Texture),
            1 => Ok(Self::Storage),
            2 => Ok(Self::Buffer),
            3 => Ok(Self::Sampler),
            _ => Err(format!("unsupported DXIL resource class {id}")),
        }
    }

    fn base(self) -> u32 {
        match self {
            Self::Texture => 0,
            Self::Buffer => BUFFER_BASE,
            Self::Sampler => SAMPLER_BASE,
            Self::Storage => STAGE_SLOTS,
        }
    }

    fn limit(self) -> u32 {
        match self {
            Self::Texture => 128,
            Self::Buffer => 14,
            Self::Sampler => 16,
            Self::Storage => 8,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Register {
    class: Class,
    slot: u32,
    space: u32,
}

impl Register {
    pub(super) const T0: Self = Self {
        class: Class::Texture,
        slot: 0,
        space: 0,
    };

    fn new(class: Class, slot: u32, space: u32) -> Result<Self> {
        let limit = if class == Class::Buffer {
            STAGE_SLOTS - BUFFER_BASE
        } else {
            class.limit()
        };
        if slot >= limit || space >= 0xfffffff0 {
            return Err(format!(
                "unsupported DXIL register slot={slot} space={space}"
            ));
        }
        Ok(Self { class, slot, space })
    }
}

#[derive(Clone, Copy)]
pub(super) struct Resource {
    reg: Register,
    range: Option<u32>,
    physical: u32,
    properties: (u32, u32),
}

pub(super) fn aggregate(values: &[Value], fields: &[u64], binding: bool) -> Result<Value> {
    let int = |i| -> Result<u32> {
        match *at(values, i)? {
            Value::Int(n) | Value::Byte(n) => Ok(n),
            _ => Err("DXIL resource aggregate field".into()),
        }
    };
    match (binding, fields) {
        (true, &[lo, hi, space, class]) if int(lo)? == int(hi)? => Ok(Value::Binding(
            Register::new(Class::decode(int(class)?)?, int(lo)?, int(space)?)?,
        )),
        (false, &[kind, data]) => Ok(Value::Properties(int(kind)?, int(data)?)),
        _ => Err("unsupported DXIL resource properties or range".into()),
    }
}

pub(in super::super) fn raw_buffer(b: &mut Builder, slot: u32, stride: u32) -> Result<()> {
    if slot >= SAMPLER_BASE {
        return Err("invalid DXIL raw buffer slot".into());
    }
    #[cfg(any(test, feature = "ssbo-dxil"))]
    if b.ssbo {
        b.ssbo_srvs = true;
    }
    storage_block(b, slot, stride, false)
}

pub(in super::super) fn storage_block(
    b: &mut Builder,
    slot: u32,
    stride: u32,
    writable: bool,
) -> Result<()> {
    if b.resources.contains_key(&slot) || b.full() {
        return Err("invalid or duplicate DXIL raw buffer binding".into());
    }
    // SPIR-V 1.0 represents a storage buffer as a Uniform decorated with BufferBlock.
    let array = b.id();
    let block = b.id();
    let block_ptr = b.id();
    let word_ptr = b.id();
    let id = b.id();
    let number = slot + if b.pixel { STAGE_SLOTS } else { 0 };
    let ty = if writable || b.guarded_heap || b.ssbo_srvs {
        UINT
    } else {
        FLOAT
    };
    emit(&mut b.constants, 29, &[array, ty]);
    emit(&mut b.constants, 30, &[block, array]);
    emit(&mut b.constants, 32, &[block_ptr, 2, block]);
    emit(&mut b.constants, 32, &[word_ptr, 2, ty]);
    emit(&mut b.annotations, 71, &[array, 6, 4]);
    emit(&mut b.annotations, 71, &[block, 3]);
    emit(&mut b.annotations, 72, &[block, 0, 35, 0]);
    if !writable {
        emit(&mut b.annotations, 72, &[block, 0, 24]); // NonWritable
    }
    emit(&mut b.annotations, 71, &[id, 34, 0]);
    emit(&mut b.annotations, 71, &[id, 33, number]);
    emit(&mut b.variables, 59, &[block_ptr, id, 2]);
    b.bindings.push(Binding {
        number,
        vectors: stride / 4,
        layers: Binding::RAW,
    });
    b.resources.insert(slot, (id, word_ptr));
    Ok(())
}

pub(in super::super) fn raw_load(
    b: &mut Builder,
    buffer: u32,
    pointer: u32,
    address: u32,
    lanes: u32,
    element: Option<(u32, u32)>,
) -> u32 {
    let mut values = raw_words(b, buffer, pointer, address, lanes, element);
    if b.guarded_heap {
        values = values.map(|id| b.op(124, FLOAT, &[id]));
    }
    b.op(80, VECTOR, &values)
}

#[derive(Clone, Copy)]
pub(in super::super) struct ElementAccess {
    key: (u32, u32, u32),
    base: u32,
    valid: u32,
}

fn raw_words(
    b: &mut Builder,
    buffer: u32,
    pointer: u32,
    address: u32,
    lanes: u32,
    element: Option<(u32, u32)>,
) -> [u32; 4] {
    b.math.condition = true;
    let (first, in_bounds, length) = if let Some((stride, field)) = element {
        let key = (buffer, address, stride);
        let access = if let Some(last) = b.last_element
            && last.key == key
        {
            last
        } else {
            // Validate the element index before multiplication so overflow cannot alias element zero.
            let length = b.op(68, UINT, &[buffer, 0]);
            let words = b.uint(stride / 4);
            let count = b.op(134, UINT, &[length, words]);
            let valid = b.op(176, BOOL, &[address, count]);
            let base = b.op(132, UINT, &[address, words]);
            let access = ElementAccess { key, base, valid };
            if b.heap_flags != 0 && !b.pixel && b.compute_group.is_none() {
                b.last_element = Some(access);
            }
            access
        };
        let first = if field == 0 {
            access.base
        } else {
            let offset = b.uint(field / 4);
            b.op(128, UINT, &[access.base, offset])
        };
        (first, Some(access.valid), 0)
    } else {
        let length = b.op(68, UINT, &[buffer, 0]);
        let shift = b.uint(2);
        (b.op(194, UINT, &[address, shift]), None, length)
    };
    let (ty, zero) = if b.guarded_heap {
        (UINT, ZERO)
    } else {
        (FLOAT, b.op(124, FLOAT, &[ZERO]))
    };
    let mut values = [zero; 4];
    for lane in 0..lanes {
        let index = if lane == 0 {
            first
        } else {
            let offset = b.uint(lane);
            b.op(128, UINT, &[first, offset])
        };
        // A load can straddle the end of the view. Never dereference an out-of-range word.
        let valid = in_bounds.unwrap_or_else(|| b.op(176, BOOL, &[index, length]));
        let safe = b.op(169, UINT, &[valid, index, ZERO]);
        let ptr = b.op(65, pointer, &[buffer, ZERO, safe]);
        let word = b.op(61, ty, &[ptr]);
        values[lane as usize] = b.op(169, ty, &[valid, word, zero]);
    }
    values
}

impl Metadata<'_> {
    pub(super) fn resources(&self, b: &mut Builder, id: u64) -> Result<Vec<Resource>> {
        let mut resources = Vec::<Resource>::new();
        if id == 0 {
            return Ok(resources);
        }
        let &[textures, storage, buffers, samplers] = self.node(id, 3)? else {
            return Err("unsupported DXIL resources".into());
        };
        for (class, list) in [
            (Class::Texture, textures),
            (Class::Storage, storage),
            (Class::Buffer, buffers),
            (Class::Sampler, samplers),
        ] {
            if list == 0 {
                continue;
            }
            let entries = self.node(list, 3)?;
            if entries.is_empty()
                || entries.len() > class.limit() as usize
                || entries.len() + resources.len() > 32
            {
                return Err("DXIL resource count".into());
            }
            resources.reserve(entries.len());
            let mut used = 0u128;
            for (index, &entry) in entries.iter().enumerate() {
                let &[range, ptr, name, space, slot, count, ref info @ ..] = self.node(entry, 3)?
                else {
                    return Err("DXIL resource metadata".into());
                };
                self.node(name, 1)?;
                let reg = Register::new(class, self.int(slot)?, self.int(space)?)?;
                let Value::ResourcePtr(lanes) = self.value(ptr)? else {
                    return Err("DXIL resource pointer".into());
                };
                if self.int(range)? as usize != index
                    || self.int(count)? != 1
                    || resources.iter().any(|r| r.reg == reg)
                {
                    return Err(format!(
                        "unsupported DXIL resource range slot={} space={} count={}",
                        reg.slot,
                        reg.space,
                        self.int(count)?
                    ));
                }
                // Vulkan uses a single descriptor set. Keep each D3D register distinct across spaces.
                let physical = if reg.slot < class.limit() && used & (1 << reg.slot) == 0 {
                    reg.slot
                } else {
                    used.trailing_ones()
                };
                used |= 1 << physical;
                let properties = match (class, info) {
                    (Class::Buffer, &[size, 0]) => {
                        let bytes = self.int(size)?;
                        if bytes == 0 || !bytes.is_multiple_of(4) {
                            return Err(format!("unsupported DXIL cbuffer size {bytes}"));
                        }
                        b.declare(89, 0, &mut &[0x208e46, physical, bytes.div_ceil(16)][..])?;
                        (13, bytes)
                    }
                    (Class::Texture, &[shape, samples, 0])
                        if self.int(shape)? == 11 && self.int(samples)? == 0 =>
                    {
                        raw_buffer(b, physical, 0)?;
                        (11, 0)
                    }
                    (Class::Texture, &[shape, samples, props])
                        if self.int(shape)? == 12 && self.int(samples)? == 0 =>
                    {
                        let &[key, stride] = self.node(props, 3)? else {
                            return Err("DXIL structured buffer metadata".into());
                        };
                        let stride = self.int(stride)?;
                        if self.int(key)? != 1
                            || !(4..=2048).contains(&stride)
                            || !stride.is_multiple_of(4)
                        {
                            return Err("DXIL structured buffer stride".into());
                        }
                        raw_buffer(b, physical, stride)?;
                        (STRUCTURED, stride)
                    }
                    (Class::Texture, &[shape, samples, props]) if self.int(samples)? == 0 => {
                        let shape = self.int(shape)?;
                        let dimension = match shape {
                            1 => 2, // Texture1D
                            2 => 3, // Texture2D
                            4 => 5, // Texture3D
                            _ => return Err(format!("unsupported DXIL texture shape {shape}")),
                        };
                        let &[key, ty] = self.node(props, 3)? else {
                            return Err("DXIL texture component metadata".into());
                        };
                        if self.int(key)? != 0 || self.int(ty)? != 9 || !(1..=4).contains(&lanes) {
                            return Err("unsupported DXIL texture component".into());
                        }
                        b.declare(88, dimension, &mut &[0x107000, physical, 0x5555][..])?;
                        (shape, 9 | (lanes << 8))
                    }
                    #[cfg(any(test, feature = "ssbo-dxil"))]
                    (Class::Storage, _) if b.ssbo => self.ssbo(b, reg, info)?,
                    (Class::Storage, &[shape, coherent, counter, rov, props])
                        if b.compute_group.is_some()
                            && b.heap_flags == 0
                            && self.int(shape)? == 2 =>
                    {
                        let &[key, ty] = self.node(props, 3)? else {
                            return Err("DXIL storage component metadata".into());
                        };
                        if self.int(key)? != 0
                            || self.int(ty)? != 9
                            || !matches!(lanes, 1 | 2 | 4)
                            || self.value(coherent)? != Value::Bool(false)
                            || self.value(counter)? != Value::Bool(false)
                            || self.value(rov)? != Value::Bool(false)
                        {
                            return Err("unsupported DXIL storage texture".into());
                        }
                        b.compute_storage(physical, lanes)?;
                        (4098, 9 | (lanes << 8))
                    }
                    (Class::Sampler, &[kind, 0]) if self.int(kind)? == 0 => {
                        b.declare(90, 0, &mut &[0x106000, physical][..])?;
                        (14, 0)
                    }
                    _ => return Err("unsupported DXIL resource description".into()),
                };
                resources.push(Resource {
                    reg,
                    range: Some(index as u32),
                    physical,
                    properties,
                });
            }
        }
        Ok(resources)
    }
}

impl Function<'_> {
    pub(super) fn registers(&self) -> Vec<(u32, u32)> {
        if self
            .resources
            .iter()
            .all(|r| r.range.is_some() && r.reg.space == 0 && r.reg.slot == r.physical)
        {
            return Vec::new();
        }
        let stage = if self.b.pixel { STAGE_SLOTS } else { 0 };
        self.resources
            .iter()
            .map(|r| (stage + r.reg.class.base() + r.reg.slot, r.reg.space))
            .collect()
    }

    fn handle(&self, arg: u64, class: Class) -> Result<Resource> {
        if let Value::Handle(id) = self.values[self.index(arg)?]
            && let Some(&resource) = self.resources.get(id)
            && resource.reg.class == class
        {
            return Ok(resource);
        }
        Err("DXIL resource handle class".into())
    }

    fn constant_offset(&mut self, dx: u64, dy: u64, ty: Option<u32>) -> Result<u32> {
        let mut offsets = [0; 2];
        for (slot, arg) in offsets.iter_mut().zip([dx, dy]) {
            if !(-8..=7).contains(&(self.int(arg)? as i32)) {
                return Err("DXIL texture offset range".into());
            }
            *slot = self.integer(arg, true)?;
        }
        let ty = ty.unwrap_or_else(|| {
            if self.types.sample_offset == 0 {
                self.types.sample_offset = self.b.id();
                emit(
                    &mut self.b.constants,
                    23,
                    &[self.types.sample_offset, self.signed, 2],
                );
            }
            self.types.sample_offset
        });
        let id = self.b.id();
        emit(&mut self.b.constants, 44, &[ty, id, offsets[0], offsets[1]]);
        Ok(id)
    }

    pub(super) fn structured_vertex_load(&self, args: &[u64]) -> Result<bool> {
        if self.vertex_heap()
            && let [handle, ..] = args
        {
            return Ok(self.handle(*handle, Class::Texture)?.properties.0 == STRUCTURED);
        }
        Ok(false)
    }

    fn uint4_image(&mut self, handle: u64) -> Result<(u32, u32)> {
        let tex = self.handle(handle, Class::Texture)?;
        if tex.properties != UINT4_TEXTURE || !self.b.pixel {
            return Err("expected DXIL Texture2D<uint4>".into());
        }
        // Pixel heap operations are confined to the entry block before discard.
        if let Some((slot, image, size)) = self.b.last_uint_view
            && slot == tex.physical
        {
            return Ok((image, size));
        }
        let image = self.b.resources[&tex.physical].0;
        let image = self.b.op(61, self.b.uint_image, &[image]);
        let size = self.b.op(103, self.b.math.fetch, &[image, ZERO]);
        self.b.last_uint_view = Some((tex.physical, image, size));
        Ok((image, size))
    }

    pub(super) fn load_uint4(&mut self, args: &[u64]) -> Result<u32> {
        let &[handle, mip, x, y, z, ox, oy, oz] = args else {
            return Err("DXIL integer texture load operands".into());
        };
        if self.int(mip)? != 0 {
            return Err("unsupported DXIL integer texture mip".into());
        }
        for arg in [z, ox, oy, oz] {
            if self.values[self.index(arg)?] != Value::Undef {
                return Err("unsupported DXIL integer texture coordinate or offset".into());
            }
        }
        let xy = [self.integer(x, false)?, self.integer(y, false)?];
        let (image, size) = self.uint4_image(handle)?;
        self.b.math.masks = true;
        Ok(self
            .b
            .fetch_bounded::<BITS, 2>(image, [2, ZERO], size, xy, None, None))
    }

    pub(super) fn resource_op(&mut self, opcode: u32, args: &[u64]) -> Result<Value> {
        let value = |arg| -> Result<Value> { Ok(self.values[self.index(arg)?]) };
        match (opcode, args) {
            (57, &[class, range, index, uniform]) => {
                let class = Class::decode(self.int(class)?)?;
                let range = self.int(range)?;
                let id = self
                    .resources
                    .iter()
                    .position(|r| r.reg.class == class && r.range == Some(range))
                    .ok_or("undeclared DXIL resource range")?;
                if self.int(index)? != self.resources[id].reg.slot
                    || value(uniform)? != Value::Bool(false)
                {
                    return Err("unsupported DXIL resource handle".into());
                }
                Ok(Value::Handle(id))
            }
            (217, &[binding, index, uniform]) => {
                let Value::Binding(reg) = value(binding)? else {
                    return Err("DXIL resource binding".into());
                };
                let id = self
                    .resources
                    .iter()
                    .position(|r| r.reg == reg && r.range.is_some())
                    .ok_or("undeclared DXIL resource binding")?;
                if self.int(index)? != reg.slot || value(uniform)? != Value::Bool(false) {
                    return Err("unsupported DXIL binding index".into());
                }
                Ok(Value::Unannotated(id))
            }
            (218, &[index, sampler, uniform]) => {
                let (Value::HeapIndex(index), Value::Bool(sampler), Value::Bool(nonuniform)) =
                    (value(index)?, value(sampler)?, value(uniform)?)
                else {
                    return Err("unsupported DXIL heap index or uniformity".into());
                };
                // A vertex HeapIndex is a fixed CBV word plus an offset into a draw-wide upload.
                if nonuniform && !self.vertex_heap() {
                    return Err("unsupported DXIL nonuniform heap index".into());
                }
                // Guarded kernels require every mapped resource to resolve before dispatch,
                // including resources used only on a conditional path.
                if !self.b.heap_words
                    && self
                        .flow
                        .as_ref()
                        .is_some_and(|flow| !flow.resolves_descriptor())
                {
                    return Err("conditional DXIL heap descriptor".into());
                }
                if self.b.heap_flags & heap_flag(sampler) == 0 {
                    return Err("missing DXIL descriptor heap flag".into());
                }
                Ok(Value::HeapHandle(index, sampler))
            }
            (216, &[handle, props]) => {
                let Value::Properties(kind, data) = value(props)? else {
                    return Err("DXIL resource annotation".into());
                };
                let id = match value(handle)? {
                    Value::HeapHandle(index, sampler) => {
                        if !self.b.heap_words
                            && self
                                .flow
                                .as_ref()
                                .is_some_and(|flow| !flow.resolves_descriptor())
                        {
                            return Err("conditional DXIL heap annotation".into());
                        }
                        return self.heap_resource(index, sampler, (kind, data));
                    }
                    Value::Unannotated(id) => id,
                    _ => return Err("DXIL resource annotation".into()),
                };
                #[cfg(any(test, feature = "ssbo-dxil"))]
                let kind = if self.b.ssbo
                    && (matches!(kind, 4108 | 36876) || self.b.ssbo_srvs && kind == 12)
                {
                    kind | 512
                } else {
                    kind
                };
                if self.resources[id].properties != (kind, data) {
                    return Err(format!(
                        "DXIL resource property mismatch kind={kind} data={data}"
                    ));
                }
                Ok(Value::Handle(id))
            }
            (72, &[handle, mip]) if self.b.pixel && self.int(mip)? == 0 => {
                Ok(Value::Dimensions(self.uint4_image(handle)?.1))
            }
            (72, &[handle, mip]) if self.b.compute_group.is_some() && self.int(mip)? == 0 => {
                if self.b.guarded_heap
                    && self.b.wave_requested
                    && let Ok(view) = self.handle(handle, Class::Texture)
                    && matches!(view.properties, (2, 265 | 1033))
                {
                    let image = self.b.resources[&view.physical].0;
                    let image = self.b.op(61, IMAGE, &[image]);
                    return Ok(Value::Dimensions(self.b.op(
                        103,
                        self.b.math.fetch,
                        &[image, ZERO],
                    )));
                }
                let view = self.handle(handle, Class::Storage)?;
                let &(id, ty) = self
                    .b
                    .resources
                    .get(&(STAGE_SLOTS + view.physical))
                    .ok_or("missing DXIL storage image")?;
                let image = self.b.op(61, ty, &[id]);
                Ok(Value::Dimensions(self.b.op(
                    104,
                    self.b.math.fetch,
                    &[image],
                )))
            }
            (73, &[texture, sampler, x, y, z, w, dx, dy, component])
                if self.b.guarded_heap && self.b.wave_requested =>
            {
                let image = self.handle(texture, Class::Texture)?;
                let sampler = self.handle(sampler, Class::Sampler)?;
                let channel = self.int(component)?;
                if !matches!(image.properties, (2, 265 | 1033))
                    || channel >= image.properties.1 >> 8
                    || value(z)? != Value::FloatUndef
                    || value(w)? != Value::FloatUndef
                    || self.types.grid_offset.is_none()
                        && (self.int(dx)? != 0 || self.int(dy)? != 0)
                {
                    return Err("unsupported DXIL texture gather".into());
                }
                let x = self.scalar(self.index(x)?)?;
                let y = self.scalar(self.index(y)?)?;
                let uv = self.b.op(80, UV, &[x, y]);
                let image = self.b.op(61, IMAGE, &[self.b.resources[&image.physical].0]);
                let state = self.b.op(
                    61,
                    SAMPLER,
                    &[self.b.resources[&(SAMPLER_BASE + sampler.physical)].0],
                );
                let pair = self.b.op(86, SAMPLED, &[image, state]);
                let c = self.b.uint(channel);
                let gather = if let Some(ty) = self.types.grid_offset {
                    let id = self.constant_offset(dx, dy, Some(ty))?;
                    self.b.op(96, VECTOR, &[pair, uv, c, 8, id])
                } else {
                    self.b.op(96, VECTOR, &[pair, uv, c])
                };
                Ok(Value::Row(gather, 4))
            }
            (93..=95, &[component]) => {
                let lane = self.int(component)?;
                Ok(Value::Integer(self.b.dxil_thread_id(opcode, lane)?, false))
            }
            (96, &[]) => Ok(Value::Integer(self.b.dxil_thread_id(opcode, 0)?, false)),
            (66, &[handle, mip, x, y, z, ox, oy, oz]) if self.b.compute_group.is_some() => {
                if self.b.typed_read
                    && let Ok(tex) = self.handle(handle, Class::Storage)
                {
                    if tex.properties != (4098, 521)
                        || [mip, z, ox, oy, oz]
                            .iter()
                            .any(|&i| !matches!(value(i), Ok(Value::Undef)))
                    {
                        return Err("invalid DXIL typed UAV read".into());
                    }
                    let xy = [self.integer(x, false)?, self.integer(y, false)?];
                    let (pixels, tail) = self.b.compute_read(tex.physical, xy)?;
                    if let Some(flow) = &mut self.flow {
                        flow.set_tail(tail);
                    }
                    self.b.typed_loaded = true;
                    return Ok(Value::Row(pixels, 2));
                }
                let tex = self.handle(handle, Class::Texture)?;
                if !(tex.properties == (2, 1033)
                    || (self.b.typed_read
                        || self.b.guarded_heap && self.b.wave_requested
                        || self.b.window.is_some())
                        && tex.properties == (2, 265))
                    || self.int(mip)? != 0
                    || [z, ox, oy, oz]
                        .iter()
                        .any(|&i| !matches!(value(i), Ok(Value::Undef)))
                {
                    return Err("unsupported DXIL compute texture load".into());
                }
                let xy = [self.integer(x, false)?, self.integer(y, false)?];
                let image = self
                    .b
                    .resources
                    .get(&tex.physical)
                    .ok_or("missing DXIL compute texture")?
                    .0;
                let image = self.b.op(61, IMAGE, &[image]);
                let size = self.b.op(103, self.b.math.fetch, &[image, ZERO]);
                let result =
                    self.b
                        .fetch_bounded::<VECTOR, 2>(image, [2, ZERO], size, xy, None, None);
                Ok(Value::Row(result, tex.properties.1 >> 8))
            }
            (59, &[handle, row]) => {
                let res = self.handle(handle, Class::Buffer)?;
                let (_, bytes) = res.properties;
                if let Value::Int(index) = value(row)? {
                    let vector = self.b.constant(&mut &[res.physical, index][..])?;
                    return Ok(Value::Row(vector, (bytes / 4 - index * 4).min(4)));
                }
                let index = self.integer(row, false)?;
                let &(buffer, count) = self
                    .b
                    .resources
                    .get(&(BUFFER_BASE + res.physical))
                    .ok_or("undeclared DXIL constant buffer")?;
                let limit = self.b.uint(count);
                self.b.math.masks = true;
                // DXIL out-of-bounds reads yield zero. The access itself must also be in bounds.
                let valid = self.b.op(176, BOOL, &[index, limit]);
                let safe = self.b.op(169, UINT, &[valid, index, ZERO]);
                let ptr = self.b.op(65, UNIFORM_PTR, &[buffer, ZERO, safe]);
                let loaded = self.b.op(61, VECTOR, &[ptr]);
                let mut lanes = [valid; 4];
                let tail = (bytes / 4 % 4) as usize;
                if tail != 0 {
                    let full = self.b.uint(count - 1);
                    lanes[tail..].fill(self.b.op(176, BOOL, &[index, full]));
                }
                let mask = self.b.op(80, CONDITIONS, &lanes);
                let zero = self.b.literal([0; 4]);
                Ok(Value::Row(self.b.op(169, VECTOR, &[mask, loaded, zero]), 4))
            }
            (139, &[handle, index, offset, mask, alignment]) => {
                let res = self.handle(handle, Class::Texture)?;
                let Value::Byte(mask @ (1 | 3 | 7 | 15)) = value(mask)? else {
                    return Err("unsupported DXIL raw buffer load mask".into());
                };
                if value(alignment)? != Value::Int(4) {
                    return Err("unsupported DXIL raw buffer view, offset or alignment".into());
                }
                let (buffer, pointer) = *self
                    .b
                    .resources
                    .get(&res.physical)
                    .ok_or("undeclared DXIL raw buffer")?;
                let lanes = mask.count_ones();
                let (address, element) = match (res.properties, value(offset)?) {
                    ((11, 0), Value::Undef) => {
                        let address = match value(index)? {
                            Value::HeapAddress(cb, word, delta) => {
                                if self.b.guarded_heap
                                    && (self.b.wave_requested || self.b.window.is_some())
                                    && lanes >= 2
                                {
                                    self.b.heap_words = true;
                                }
                                self.raw_address(cb, word, delta)?
                            }
                            _ if self.b.guarded_heap => {
                                return Err("unproven guarded RAW address".into());
                            }
                            Value::Int(n) if !n.is_multiple_of(4) => {
                                return Err("unaligned DXIL byte address".into());
                            }
                            _ => self.integer(index, false)?,
                        };
                        (address, None)
                    }
                    ((STRUCTURED, stride), Value::Int(field))
                        if field.is_multiple_of(4)
                            && field <= stride
                            && lanes * 4 <= stride - field =>
                    {
                        (self.integer(index, false)?, Some((stride, field)))
                    }
                    _ => return Err("unsupported DXIL raw buffer view or offset".into()),
                };
                Ok(Value::Row(
                    raw_load(self.b, buffer, pointer, address, lanes, element),
                    lanes,
                ))
            }
            (60 | 62, &[texture, sampler, u, v, z, w, dx, dy, dz, lod])
                if self.b.pixel
                    || opcode == 62 && (self.b.compute_group.is_some() || self.vertex_heap()) =>
            {
                let tex = self.handle(texture, Class::Texture)?;
                let sampler = self.handle(sampler, Class::Sampler)?;
                let offsets = self.vertex_heap() && tex.properties.0 == 2;
                if tex.properties == UINT4_TEXTURE
                    || !self.b.pixel && tex.properties.0 != 2
                    || value(w)? != Value::FloatUndef
                    || !offsets && self.int(dx)? != 0
                    || (opcode == 60 && value(lod)? != Value::FloatUndef)
                {
                    return Err("unsupported DXIL Sample coordinates, offset or clamp".into());
                }
                let (image_type, sampled_type, uv) = match tex.properties.0 {
                    1 if value(v)? == Value::FloatUndef
                        && value(z)? == Value::FloatUndef
                        && value(dy)? == Value::Undef
                        && value(dz)? == Value::Undef =>
                    {
                        let x = self.scalar(self.index(u)?)?;
                        // D3D12 stores a line in one Vulkan row. Sample exactly at its center.
                        if self.line_center == 0 {
                            self.line_center = self.b.id();
                            emit(
                                &mut self.b.constants,
                                43,
                                &[FLOAT, self.line_center, 0.5f32.to_bits()],
                            );
                        }
                        (IMAGE, SAMPLED, self.b.op(80, UV, &[x, self.line_center]))
                    }
                    2 if value(z)? == Value::FloatUndef
                        && (offsets || self.int(dy)? == 0)
                        && value(dz)? == Value::Undef =>
                    {
                        let xy = match (value(u)?, value(v)?) {
                            (Value::Input(a, x), Value::Input(b, y)) if a == b => {
                                self.b.op(79, UV, &[a, a, x, y])
                            }
                            _ => {
                                let x = self.scalar(self.index(u)?)?;
                                let y = self.scalar(self.index(v)?)?;
                                self.b.op(80, UV, &[x, y])
                            }
                        };
                        (IMAGE, SAMPLED, xy)
                    }
                    4 if self.int(dy)? == 0 && self.int(dz)? == 0 => {
                        let xyz = match (value(u)?, value(v)?, value(z)?) {
                            (Value::Input(a, x), Value::Input(b, y), Value::Input(c, z))
                                if a == b && b == c =>
                            {
                                self.b.op(79, DIRECTION, &[a, a, x, y, z])
                            }
                            _ => {
                                let x = self.scalar(self.index(u)?)?;
                                let y = self.scalar(self.index(v)?)?;
                                let z = self.scalar(self.index(z)?)?;
                                self.b.op(80, DIRECTION, &[x, y, z])
                            }
                        };
                        (VOLUME, SAMPLED_VOLUME, xyz)
                    }
                    _ => return Err("unsupported DXIL Sample dimensions or offset".into()),
                };
                let image = self.b.resources[&tex.physical].0;
                let state = self.b.resources[&(SAMPLER_BASE + sampler.physical)].0;
                let image = self.b.op(61, image_type, &[image]);
                let state = self.b.op(61, SAMPLER, &[state]);
                let pair = self.b.op(86, sampled_type, &[image, state]);
                let sample = if opcode == 62 {
                    let level = self.scalar(self.index(lod)?)?;
                    if offsets && (self.int(dx)? != 0 || self.int(dy)? != 0) {
                        let id = self.constant_offset(dx, dy, None)?;
                        self.b.op(88, VECTOR, &[pair, uv, 10, level, id])
                    } else {
                        self.b.op(88, VECTOR, &[pair, uv, 2, level])
                    }
                } else {
                    self.b.op(87, VECTOR, &[pair, uv])
                };
                Ok(Value::Row(sample, tex.properties.1 >> 8))
            }
            _ => Err(format!("unsupported DXIL resource operation {opcode}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn static_storage_requires_ordinary_float_compute_views() -> Result<()> {
        for (lanes, flags, compute, heap, expected) in [
            (1, [6; 3], true, 0, true),
            (4, [6; 3], true, 0, true),
            (2, [6; 3], true, 0, true),
            (3, [6; 3], true, 0, false),
            (4, [7, 6, 6], true, 0, false),
            (4, [6, 7, 6], true, 0, false),
            (4, [6, 6, 7], true, 0, false),
            (4, [6; 3], false, 0, false),
            (4, [6; 3], true, RESOURCE_HEAP, false),
        ] {
            let data = [1, 5, 8, 1, 1, 2, 3, flags[0], flags[1], flags[2], 9];
            let metadata = Metadata {
                values: &[
                    Value::Int(0),
                    Value::Int(1),
                    Value::Int(2),
                    Value::Int(9),
                    Value::ResourcePtr(lanes),
                    Value::Bool(false),
                    Value::Bool(true),
                ],
                nodes: vec![
                    (2, &[0, 0]),
                    (2, &[0, 1]),
                    (2, &[0, 2]),
                    (2, &[0, 3]),
                    (2, &[0, 4]),
                    (2, &[0, 5]),
                    (2, &[0, 6]),
                    (1, &[]),
                    (3, &[1, 4]),
                    (3, &data),
                    (3, &[10]),
                    (3, &[0, 11, 0, 0]),
                ],
            };
            let mut b = Builder {
                compute_group: compute.then_some([8, 8, 1]),
                heap_flags: heap,
                ..Builder::default()
            };
            let resources = metadata.resources(&mut b, 12);
            assert_eq!(resources.is_ok(), expected);
            if expected {
                assert_eq!(resources?[0].properties, (4098, 9 | (lanes << 8)));
                assert_eq!(b.bindings[0].vectors, if lanes == 4 { 0 } else { lanes });
            }
        }
        Ok(())
    }

    fn pixel(b: &mut Builder) -> Result<Function<'_>> {
        b.bound = 64;
        b.pixel = true;
        b.d3d12 = true;
        // A raw t1 in space 1, plus b14 and b0 in space 0.
        let metadata = Metadata {
            values: &[
                Value::Int(0),
                Value::Int(1),
                Value::Int(8),
                Value::Int(11),
                Value::Int(14),
                Value::ResourcePtr(0),
            ],
            nodes: vec![
                (2, &[0, 0]),
                (2, &[0, 1]),
                (2, &[0, 2]),
                (2, &[0, 3]),
                (2, &[0, 4]),
                (2, &[0, 5]),
                (1, &[]),
                (3, &[1, 6, 7, 2, 2, 2, 4, 1, 0]),
                (3, &[1, 6, 7, 1, 5, 2, 3, 0]),
                (3, &[2, 6, 7, 1, 1, 2, 3, 0]),
                (3, &[8]),
                (3, &[9, 10]),
                (3, &[11, 0, 12, 0]),
            ],
        };
        let resources = metadata.resources(b, 13)?;
        let address = b.uint(20);
        Ok(Function {
            b,
            resources,
            values: vec![
                Value::Handle(0),
                Value::Integer(address, false),
                Value::Undef,
                Value::Byte(15),
                Value::Int(4),
            ],
            booleans: [0; 2],
            clamp: [0; 2],
            line_center: 0,
            last_raw_base: None,
            types: Default::default(),
            signed: 0,
            flow: None,
            discarded: false,
        })
    }

    #[test]
    fn remaps_high_constants_without_losing_space_or_register() -> Result<()> {
        let mut b = Builder::default();
        let mut f = pixel(&mut b)?;
        assert_eq!(f.registers(), [(161, 1), (318, 0), (304, 0)]);
        let bindings: Vec<_> =
            f.b.bindings
                .iter()
                .map(|b| (b.number, b.vectors, b.layers))
                .collect();
        assert_eq!(bindings, [(161, 0, Binding::RAW), (304, 1, 0), (305, 1, 0)]);
        assert!(raw_buffer(f.b, 1, 0).is_err());
        f.resources.remove(0);
        assert_eq!(f.registers(), [(318, 0), (304, 0)]);
        f.values = vec![Value::Handle(0), Value::Int(0)];
        assert!(matches!(f.resource_op(59, &[2, 1])?, Value::Row(_, 2)));
        Ok(())
    }

    #[test]
    fn heap_indices_preserve_the_physical_bindings_and_require_exact_annotations() -> Result<()> {
        let mut b = Builder::default();
        let mut f = pixel(&mut b)?;
        f.b.heap_flags = RESOURCE_HEAP | SAMPLER_HEAP;
        f.values = vec![Value::Handle(1), Value::Int(0)];
        assert!(matches!(
            f.heap_constant(2, 1)?,
            Value::HeapConstantRow(304, 0, 2)
        ));
        for (sampler, offset, number, kind, data) in
            [(true, 32, 288, 14, 0), (false, 0, 160, 2, 1033)]
        {
            f.values = vec![Value::HeapAddress(304, 0, 0), Value::Int(offset)];
            let address = f.heap_add(2, 1)?.unwrap();
            assert!(f.heap_add(1, 2)? == Some(address));
            f.values = vec![
                Value::Handle(0),
                address,
                Value::Undef,
                Value::Byte(1),
                Value::Int(4),
            ];
            let Value::HeapRawRow(index) = f.heap_raw(&[5, 4, 3, 2, 1])? else {
                unreachable!()
            };
            f.values = vec![
                Value::HeapIndex(index),
                Value::Bool(sampler),
                Value::Bool(false),
            ];
            let handle = f.resource_op(218, &[3, 2, 1])?;
            f.values = vec![handle, Value::Properties(kind, data)];
            assert!(matches!(f.resource_op(216, &[2, 1])?, Value::Handle(_)));
            assert_eq!(
                f.b.heaps.last(),
                Some(&HeapBinding {
                    number,
                    raw: 161,
                    constant: 304,
                    word: 0,
                    offset,
                })
            );
        }
        assert_eq!(
            f.registers(),
            [(161, 1), (318, 0), (304, 0), (288, 0), (160, 0)]
        );
        assert!(f.b.body.is_empty());
        f.validate_heaps()?;
        for r in &mut f.resources {
            r.reg.space = 0;
            r.reg.slot = r.physical;
        }
        assert_eq!(f.registers().len(), f.b.bindings.len());
        f.b.heap_flags = RESOURCE_HEAP;
        assert!(f.validate_heaps().is_err());
        // A synthetic heap slot must never satisfy a statically bound t0.
        f.values = vec![
            Value::Binding(Register::T0),
            Value::Int(0),
            Value::Bool(false),
        ];
        assert!(f.resource_op(217, &[3, 2, 1]).is_err());
        Ok(())
    }

    #[test]
    fn heap_loads_reject_unproven_addresses_and_incompatible_views() -> Result<()> {
        let mut b = Builder::default();
        let mut f = pixel(&mut b)?;
        f.b.heap_flags = RESOURCE_HEAP;
        for bad in [
            Value::Int(1),
            Value::Int(u32::MAX),
            Value::Integer(77, false),
        ] {
            f.values = vec![Value::Handle(1), bad];
            assert!(f.heap_constant(2, 1).is_err());
        }
        f.values = vec![
            Value::HeapAddress(304, 0, 4),
            Value::Int(3),
            Value::Int(u32::MAX - 3),
        ];
        assert!(f.heap_add(3, 2).is_err());
        assert!(f.heap_add(3, 1).is_err());
        f.values = vec![
            Value::Handle(0),
            Value::HeapAddress(304, 0, 0),
            Value::Undef,
            Value::Byte(1),
            Value::Int(4),
        ];
        for (i, bad) in [
            (0, Value::Handle(1)),
            (1, Value::Integer(77, false)),
            (2, Value::Int(0)),
            (3, Value::Byte(3)),
            (4, Value::Int(2)),
        ] {
            let saved = std::mem::replace(&mut f.values[i], bad);
            assert!(f.heap_raw(&[5, 4, 3, 2, 1]).is_err());
            f.values[i] = saved;
        }
        let Value::HeapRawRow(index) = f.heap_raw(&[5, 4, 3, 2, 1])? else {
            unreachable!()
        };
        for (src, sampler, nonuniform) in [
            (Value::HeapIndex(index), false, true),
            (Value::HeapIndex(index), true, false),
            (Value::Integer(77, false), false, false),
        ] {
            f.values = vec![src, Value::Bool(sampler), Value::Bool(nonuniform)];
            assert!(f.resource_op(218, &[3, 2, 1]).is_err());
        }
        for (kind, data) in [(14, 0), (2, 265), (4098, 1033), (11, 0)] {
            f.values = vec![
                Value::HeapHandle(index, false),
                Value::Properties(kind, data),
            ];
            assert!(f.resource_op(216, &[2, 1]).is_err());
        }
        assert!(f.b.heaps.is_empty());
        Ok(())
    }

    #[test]
    fn typed_texture_annotations_match_the_declared_float_width() -> Result<()> {
        for lanes in 0..=5 {
            let mut b = Builder::default();
            let mut f = pixel(&mut b)?;
            let metadata = Metadata {
                values: &[
                    Value::Int(0),
                    Value::Int(1),
                    Value::Int(2),
                    Value::Int(9),
                    Value::ResourcePtr(lanes),
                ],
                nodes: vec![
                    (2, &[0, 0]),
                    (2, &[0, 1]),
                    (2, &[0, 2]),
                    (2, &[0, 3]),
                    (2, &[0, 4]),
                    (1, &[]),
                    (3, &[1, 4]),
                    (3, &[1, 5, 6, 1, 1, 2, 3, 1, 7]),
                    (3, &[8]),
                    (3, &[9, 0, 0, 0]),
                ],
            };
            let resources = metadata.resources(f.b, 10);
            if !(1..=4).contains(&lanes) {
                assert!(resources.is_err());
                continue;
            }
            f.resources = resources?;
            for width in 0..=5 {
                f.values = vec![
                    Value::Unannotated(0),
                    Value::Properties(2, 9 | (width << 8)),
                ];
                assert_eq!(f.resource_op(216, &[2, 1]).is_ok(), width == lanes);
            }
            for (kind, data) in [
                (1, 9 | (lanes << 8)),
                (2, 8 | (lanes << 8)),
                (2, 0x10009 | (lanes << 8)),
            ] {
                f.values = vec![Value::Unannotated(0), Value::Properties(kind, data)];
                assert!(f.resource_op(216, &[2, 1]).is_err());
            }
            let sampler = f.heap_resource(
                HeapIndex {
                    raw: 161,
                    constant: 304,
                    word: 0,
                    offset: 0,
                },
                true,
                (14, 0),
            )?;
            f.values = vec![
                Value::Handle(0),
                sampler,
                Value::Float(30),
                Value::Float(31),
                Value::FloatUndef,
                Value::Int(0),
                Value::Undef,
                Value::Float(32),
            ];
            for (op, lod) in [(60, 4), (62, 1)] {
                let row = f.resource_op(op, &[8, 7, 6, 5, 4, 4, 3, 3, 2, lod])?;
                assert!(matches!(row, Value::Row(_, n) if n==lanes));
            }
        }
        Ok(())
    }

    #[test]
    fn uint4_texture_load_checks_view_and_reuses_dimensions() -> Result<()> {
        let mut b = Builder::default();
        let mut f = pixel(&mut b)?;
        f.b.heap_flags = RESOURCE_HEAP;
        let index = HeapIndex {
            raw: 161,
            constant: 304,
            word: 0,
            offset: 0,
        };
        let uint = f.heap_resource(index, false, UINT4_TEXTURE)?;
        assert_eq!(f.b.bindings.last().unwrap().vectors, Binding::UINT4_LANES);
        let float = f.heap_resource(HeapIndex { offset: 4, ..index }, false, (2, 1033))?;
        f.values = vec![uint, Value::Int(0), Value::Int(1), Value::Undef, float];
        let args = [5, 4, 3, 4, 2, 2, 2, 2];
        assert!(matches!(f.resource_op(72, &[5, 4])?, Value::Dimensions(_)));
        let len = f.b.body.len();
        f.resource_op(72, &[5, 4])?;
        assert_eq!(f.b.body.len(), len);
        f.load_uint4(&args)?;
        for (i, bad) in [
            (0, 1),
            (1, 3),
            (2, 2),
            (3, 2),
            (4, 4),
            (5, 3),
            (6, 3),
            (7, 3),
        ] {
            let mut invalid = args;
            invalid[i] = bad;
            assert!(f.load_uint4(&invalid).is_err());
        }
        assert!(f.resource_op(72, &[5, 3]).is_err());
        assert!(f.resource_op(72, &[1, 4]).is_err());
        Ok(())
    }

    #[test]
    fn sample_level_uses_explicit_float_lod_and_rejects_offsets_or_clamps() -> Result<()> {
        let mut b = Builder::default();
        let mut f = pixel(&mut b)?;
        f.b.heap_flags = RESOURCE_HEAP | SAMPLER_HEAP;
        let index = HeapIndex {
            raw: 161,
            constant: 304,
            word: 0,
            offset: 0,
        };
        let texture = f.heap_resource(index, false, (2, 1033))?;
        let sampler = f.heap_resource(
            HeapIndex {
                offset: 32,
                ..index
            },
            true,
            (14, 0),
        )?;
        f.values = vec![
            texture,
            sampler,
            Value::Float(30),
            Value::Float(31),
            Value::FloatUndef,
            Value::FloatUndef,
            Value::Int(0),
            Value::Int(0),
            Value::Undef,
            Value::Float(32),
        ];
        let args = [10, 9, 8, 7, 6, 5, 4, 3, 2, 1];
        let Value::Row(result, 4) = f.resource_op(62, &args)? else {
            unreachable!()
        };
        let sample = f.b.body.last_chunk::<7>().unwrap();
        assert_eq!(sample[..3], [7 << 16 | 88, VECTOR, result]);
        assert_eq!(sample[5..], [2, 32]);
        assert!(f.resource_op(60, &args).is_err());
        for (i, invalid) in [
            (4, Value::Float(30)),
            (6, Value::Int(1)),
            (7, Value::Int(u32::MAX)),
            (8, Value::Int(0)),
            (9, Value::FloatUndef),
            (9, Value::Int(1)),
        ] {
            let original = std::mem::replace(&mut f.values[i], invalid);
            assert!(f.resource_op(62, &args).is_err());
            f.values[i] = original;
        }
        f.values[9] = Value::FloatUndef;
        let Value::Row(result, 4) = f.resource_op(60, &args)? else {
            unreachable!()
        };
        assert_eq!(
            f.b.body.last_chunk::<5>().unwrap()[..3],
            [5 << 16 | 87, VECTOR, result]
        );
        f.b.pixel = false;
        f.b.compute_group = Some([8, 8, 1]);
        assert!(f.resource_op(60, &args).is_err());
        assert!(f.resource_op(62, &args).is_err());
        f.values[9] = Value::Float(32);
        assert!(matches!(f.resource_op(62, &args)?, Value::Row(_, 4)));
        Ok(())
    }

    #[test]
    fn vertex_heap_offsets_and_structured_indices_are_checked() -> Result<()> {
        let mut b = Builder::default();
        let mut f = pixel(&mut b)?;
        f.b.pixel = false;
        f.b.heap_flags = RESOURCE_HEAP;
        let index = HeapIndex {
            raw: 1,
            constant: 144,
            word: 0,
            offset: 0,
        };
        f.values = vec![
            Value::HeapIndex(index),
            Value::Bool(false),
            Value::Bool(true),
        ];
        assert!(f.resource_op(218, &[3, 2, 1]).is_ok());
        f.values[0] = Value::Integer(91, false);
        assert!(f.resource_op(218, &[3, 2, 1]).is_err());
        for stride in [0, 5, 2052] {
            assert!(f.heap_resource(index, false, (STRUCTURED, stride)).is_err());
        }
        let view = f.heap_resource(index, false, (STRUCTURED, 96))?;
        f.values = vec![
            view,
            Value::Integer(91, false),
            Value::Int(0),
            Value::Byte(1),
            Value::Int(4),
        ];
        let args = [5, 4, 3, 2, 1];
        f.resource_op(139, &args)?;
        let base = f.b.last_element.unwrap().base;
        f.values[2] = Value::Int(92);
        f.resource_op(139, &args)?;
        assert_eq!(f.b.last_element.unwrap().base, base);
        f.values[1] = Value::Integer(92, false);
        f.resource_op(139, &args)?;
        assert_ne!(f.b.last_element.unwrap().base, base);
        f.values = vec![Value::Int((-8i32) as u32), Value::Int(7)];
        f.constant_offset(2, 1, None)?;
        for bad in [
            Value::Int(8),
            Value::Int((-9i32) as u32),
            Value::Integer(77, false),
        ] {
            f.values[1] = bad;
            assert!(f.constant_offset(2, 1, None).is_err());
        }
        Ok(())
    }

    #[test]
    fn raw_float_reads_share_the_cbv_word_without_losing_heap_provenance() -> Result<()> {
        let mut b = Builder::default();
        let mut f = pixel(&mut b)?;
        f.b.heap_flags = RESOURCE_HEAP;
        f.values[1] = Value::HeapAddress(304, 1, 48);
        f.values[3] = Value::Byte(1);
        let args = [5, 4, 3, 2, 1];
        assert!(f.b.body.is_empty());
        assert!(matches!(f.resource_op(139, &args)?, Value::Row(_, 1)));
        assert!(matches!(
            f.heap_raw(&args)?,
            Value::HeapRawRow(HeapIndex {
                word: 1,
                offset: 48,
                ..
            })
        ));
        let base = f.raw_address(304, 1, 0)?;
        let before = f.b.body.len();
        let shifted = f.raw_address(304, 1, 64)?;
        assert_eq!(f.b.body.len(), before + 5);
        assert_eq!(
            f.b.body[before..before + 4],
            [5 << 16 | 128, UINT, shifted, base]
        );
        assert_ne!(f.raw_address(304, 0, 0)?, base);
        assert!(f.raw_address(303, 0, 0).is_err());
        assert!(f.raw_address(304, 4, 0).is_err());
        Ok(())
    }

    #[test]
    fn structured_loads_require_whole_fields_within_the_element() -> Result<()> {
        let mut b = Builder::default();
        let mut f = pixel(&mut b)?;
        f.resources[0].properties = (STRUCTURED, 32);
        let args = [5, 4, 3, 2, 1];
        for offset in [
            Value::Undef,
            Value::Int(2),
            Value::Int(20),
            Value::Int(u32::MAX),
        ] {
            f.values[2] = offset;
            assert!(f.resource_op(139, &args).is_err());
        }
        for mask in [1u32, 3, 7, 15] {
            f.values[3] = Value::Byte(mask);
            f.values[2] = Value::Int(32 - mask.count_ones() * 4);
            assert!(
                matches!(f.resource_op(139, &args)?, Value::Row(_, lanes) if lanes == mask.count_ones())
            );
        }
        Ok(())
    }

    #[test]
    fn every_raw_load_checks_the_word_before_forming_the_pointer() -> Result<()> {
        for (mask, lanes) in [(1, 1), (3, 2), (7, 3), (15, 4)] {
            let mut b = Builder::default();
            let mut f = pixel(&mut b)?;
            f.values[3] = Value::Byte(mask);
            assert!(
                matches!(f.resource_op(139, &[5, 4, 3, 2, 1])?, Value::Row(_, n) if n == lanes)
            );
            let mut words = b.body.as_slice();
            let mut ops = Vec::new();
            while let Some(&first) = words.first() {
                let (op, rest) = words.split_at((first >> 16) as usize);
                ops.push((first & 65535, &op[1..]));
                words = rest;
            }
            assert_eq!(ops[0].0, 68);
            assert_eq!(ops[1].0, 194);
            let length = ops[0].1[1];
            let mut reads = 0;
            for group in ops.windows(5).filter(|ops| ops[2].0 == 65) {
                let [cmp, guard, ptr, load, result] = group else {
                    unreachable!()
                };
                assert_eq!((cmp.0, guard.0, load.0, result.0), (176, 169, 61, 169));
                assert_eq!(cmp.1[3], length);
                assert_eq!(&guard.1[2..], &[cmp.1[1], cmp.1[2], ZERO]);
                assert_eq!(ptr.1[4], guard.1[1]);
                assert_eq!(load.1[2], ptr.1[1]);
                assert_eq!(&result.1[2..], &[cmp.1[1], load.1[1], ops[2].1[1]]);
                reads += 1;
            }
            assert_eq!(reads, lanes);
        }
        Ok(())
    }

    #[test]
    fn raw_load_rejects_non_raw_views_and_unsupported_operands() -> Result<()> {
        let mut b = Builder::default();
        let mut f = pixel(&mut b)?;
        for (index, bad) in [
            (0, Value::Handle(1)),
            (1, Value::Int(2)),
            (2, Value::Int(0)),
            (3, Value::Byte(5)),
            (3, Value::Byte(0)),
            (4, Value::Int(1)),
        ] {
            let saved = std::mem::replace(&mut f.values[index], bad);
            assert!(f.resource_op(139, &[5, 4, 3, 2, 1]).is_err());
            f.values[index] = saved;
        }
        f.resources[0].properties = (2, 1033);
        assert!(f.resource_op(139, &[5, 4, 3, 2, 1]).is_err());
        Ok(())
    }
}
