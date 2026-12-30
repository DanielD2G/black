pub(crate) const STAGE_SLOTS: u32 = 160;
pub(crate) const CS_UAVS: usize = 64;
pub(crate) const SAMPLER_BASE: u32 = 128;
pub(crate) const BUFFER_BASE: u32 = 144;

// One OpLoad and one OpImageQuerySizeLod in the entry block per base-level SRV.
#[derive(Clone, Copy)]
struct BaseFetch {
    pointer: u32,
    ty: u32,
    image: u32,
    size: u32,
    direct: u32,
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Binding {
    pub number: u32,
    pub vectors: u32,
    pub layers: u32,
}

impl Binding {
    // A 2D sampled image with four unsigned lanes uses vectors=4 instead of zero.
    pub(crate) const UINT4_LANES: u32 = 4;
    // Storage-image atomics require an exact format, unlike formatless integer stores.
    pub(crate) const ATOMIC_R32_UINT: u32 = 3;
    pub(crate) const TEXTURE1D: u32 = u32::MAX - 2;
    pub(crate) const SCATTER: u32 = u32::MAX - 7;
    pub(crate) const FLOAT_BUFFER: u32 = u32::MAX - 6;
    // Storage buffers use vectors for the structure stride in words, zero for byte addresses.
    pub(crate) const RAW: u32 = u32::MAX - 3;
    pub(crate) const COMPARISON: u32 = u32::MAX - 4;
    pub(crate) const MSAA_BASE: u32 = u32::MAX - 16;
    pub(crate) const CUBE_COMPARISON: u32 = u32::MAX - 5;
}

const UINT: u32 = 9;
const UV: u32 = 10;
const IMAGE: u32 = 11;
const SAMPLER: u32 = 12;
const SAMPLED: u32 = 13;
const IMAGE_PTR: u32 = 14;
const SAMPLER_PTR: u32 = 15;
const UNIFORM_PTR: u32 = 16;
const ZERO: u32 = 17;

const DIRECTION: u32 = 18;
const CUBE: u32 = 19;
const SAMPLED_CUBE: u32 = 20;
const CUBE_PTR: u32 = 21;

const ARRAY: u32 = GLSL + 1;
const SAMPLED_ARRAY: u32 = ARRAY + 1;
const ARRAY_PTR: u32 = SAMPLED_ARRAY + 1;

const VOLUME: u32 = LAYER_PTR + 1;
const SAMPLED_VOLUME: u32 = VOLUME + 1;
const VOLUME_PTR: u32 = SAMPLED_VOLUME + 1;

fn resource_types(
    words: &mut Vec<u32>,
    cubes: bool,
    arrays: bool,
    volumes: bool,
    comparison: bool,
) {
    // Depth=2 allows ordinary and depth-reference samples of the same image type.
    emit(
        words,
        25,
        &[IMAGE, FLOAT, 1, if comparison { 2 } else { 0 }, 0, 0, 1, 0],
    );
    emit(words, 26, &[SAMPLER]);
    emit(words, 27, &[SAMPLED, IMAGE]);
    emit(words, 32, &[IMAGE_PTR, 0, IMAGE]);
    emit(words, 32, &[SAMPLER_PTR, 0, SAMPLER]);
    emit(words, 32, &[UNIFORM_PTR, 2, VECTOR]);
    emit(words, 43, &[UINT, ZERO, 0]);
    if cubes {
        emit(
            words,
            25,
            &[CUBE, FLOAT, 3, if comparison { 2 } else { 0 }, 0, 0, 1, 0],
        );
        emit(words, 27, &[SAMPLED_CUBE, CUBE]);
        emit(words, 32, &[CUBE_PTR, 0, CUBE]);
    }
    if arrays {
        emit(words, 25, &[ARRAY, FLOAT, 1, 0, 1, 0, 1, 0]);
        emit(words, 27, &[SAMPLED_ARRAY, ARRAY]);
        emit(words, 32, &[ARRAY_PTR, 0, ARRAY]);
    }
    if volumes {
        emit(words, 25, &[VOLUME, FLOAT, 2, 0, 0, 0, 1, 0]);
        emit(words, 27, &[SAMPLED_VOLUME, VOLUME]);
        emit(words, 32, &[VOLUME_PTR, 0, VOLUME]);
    }
}

impl Builder {
    fn uint(&mut self, value: u32) -> u32 {
        if value == 0 {
            self.math.uint = true;
            self.math.uint_zero = true;
            return ZERO;
        }
        let id = self.id();
        emit(&mut self.constants, 43, &[UINT, id, value]);
        id
    }

    /// Direct3D 11 holds a pair of stages to the 64 bindings of one descriptor set when it
    /// links them.
    fn full(&self) -> bool {
        self.bindings.len() >= if self.d3d12 { 32 } else { 64 }
    }

    fn declare_uint4(&mut self, slot: u32) -> Result<()> {
        if self.uint_image == 0 {
            self.uint_image = self.id();
            self.uint_pointer = self.id();
            emit(
                &mut self.constants,
                25,
                &[self.uint_image, UINT, 1, 0, 0, 0, 1, 0],
            );
            emit(
                &mut self.constants,
                32,
                &[self.uint_pointer, 0, self.uint_image],
            );
        }
        if self.math.fetch == 0 {
            self.math.fetch = self.id();
            emit(&mut self.constants, 23, &[self.math.fetch, UINT, 2]);
        }
        self.bind_resource(slot, self.uint_pointer, 0, 3)
    }

    fn declare(&mut self, opcode: u32, control: u32, src: &mut &[u32]) -> Result<()> {
        let operand = take(src)?;
        let reg = take(src)?;
        let (slot, pointer, vectors) = match (opcode, control, operand) {
            (88, 2, 0x107000) if self.d3d12 && reg < 128 && take(src)? == 0x5555 => {
                self.lines |= 1u128 << reg;
                (reg, IMAGE_PTR, 0)
            }
            (88, 68 | 132 | 260, 0x107000)
                if self.pixel && !self.d3d12 && reg < 128 && take(src)? == 0x5555 =>
            {
                if self.ms_image == 0 {
                    self.ms_image = self.id();
                    self.ms_pointer = self.id();
                    emit(
                        &mut self.constants,
                        25,
                        &[self.ms_image, FLOAT, 1, 0, 0, 1, 1, 0],
                    );
                    emit(
                        &mut self.constants,
                        32,
                        &[self.ms_pointer, 0, self.ms_image],
                    );
                }
                self.ms_textures |= 1u128 << reg;
                (reg, self.ms_pointer, 0)
            }
            (88, 3, 0x107000) if reg < 128 && !self.d3d12 && src.first() == Some(&0x4444) => {
                take(src)?;
                self.uint_textures |= 1u128 << reg;
                return self.declare_uint4(reg);
            }
            // Normalized views convert texels to floats before filtering.
            (88, 3, 0x107000) if reg < 128 && matches!(take(src)?, 0x1111 | 0x2222 | 0x5555) => {
                (reg, IMAGE_PTR, 0)
            }
            (88, 5, 0x107000) if reg < 128 && take(src)? == 0x5555 => {
                self.volumes |= 1u128 << reg;
                (reg, VOLUME_PTR, 0)
            }
            (88, 6, 0x107000) if reg < 128 && take(src)? == 0x5555 => {
                self.cubes |= 1u128 << reg;
                (reg, CUBE_PTR, 0)
            }
            (88, 8, 0x107000) if reg < 128 && take(src)? == 0x5555 => {
                self.arrays |= 1u128 << reg;
                (reg, ARRAY_PTR, 0)
            }
            (90, 0, 0x106000) if reg < 16 => (SAMPLER_BASE + reg, SAMPLER_PTR, 0),
            (90, 1, 0x106000)
                if reg < 16 && (self.pixel || self.compute_group.is_some()) && !self.d3d12 =>
            {
                self.comparison_samplers |= 1 << reg;
                (SAMPLER_BASE + reg, SAMPLER_PTR, 0)
            }
            (89, 0 | 1, 0x208e46) if reg < 14 => {
                let size = take(src)?;
                if !(1..=4096).contains(&size) {
                    return Err("invalid DXBC constant buffer size".into());
                }
                let length = self.uint(size);
                self.dynamic_buffers |= (control as u16) << reg;
                let array = self.id();
                let block = self.id();
                let pointer = self.id();
                emit(&mut self.constants, 28, &[array, VECTOR, length]);
                emit(&mut self.constants, 30, &[block, array]);
                emit(&mut self.constants, 32, &[pointer, 2, block]);
                emit(&mut self.annotations, 71, &[array, 6, 16]);
                emit(&mut self.annotations, 71, &[block, 2]);
                emit(&mut self.annotations, 72, &[block, 0, 35, 0]);
                (BUFFER_BASE + reg, pointer, size)
            }
            _ => return Err("unsupported DXBC resource declaration".into()),
        };
        self.bind_resource(slot, pointer, vectors, control)
    }

    fn bind_resource(&mut self, slot: u32, pointer: u32, vectors: u32, control: u32) -> Result<()> {
        if self.resources.contains_key(&slot) || self.full() {
            return Err("duplicate or excessive DXBC binding".into());
        }
        let id = self.id();
        let number = slot + if self.pixel { STAGE_SLOTS } else { 0 };
        let storage = if vectors == 0 { 0 } else { 2 };
        emit(&mut self.annotations, 71, &[id, 34, 0]);
        emit(&mut self.annotations, 71, &[id, 33, number]);
        emit(&mut self.variables, 59, &[pointer, id, storage]);
        let layers = match pointer {
            ptr if ptr == self.ms_pointer => Binding::MSAA_BASE + (control >> 5),
            IMAGE_PTR if control == 2 => Binding::TEXTURE1D,
            SAMPLER_PTR if control == 1 => Binding::COMPARISON,
            ptr if ptr == self.uint_pointer => 1,
            IMAGE_PTR => 1,
            CUBE_PTR => 6,
            ARRAY_PTR => u32::MAX,
            VOLUME_PTR => u32::MAX - 1,
            _ => 0,
        };
        self.bindings.push(Binding {
            number,
            vectors: if pointer == self.uint_pointer {
                Binding::UINT4_LANES
            } else {
                vectors
            },
            layers,
        });
        self.resources.insert(slot, (id, vectors));
        Ok(())
    }

    fn constant(&mut self, src: &mut &[u32]) -> Result<u32> {
        let slot = take(src)?;
        let index = take(src)?;
        if slot >= 14 {
            return Err("invalid DXBC constant slot".into());
        }
        let &(id, vectors) = self
            .resources
            .get(&(BUFFER_BASE + slot))
            .ok_or("undeclared DXBC constant buffer")?;
        if index >= vectors {
            return Err("DXBC constant out of range".into());
        }
        let element = self.uint(index);
        let ptr = self.op(65, UNIFORM_PTR, &[id, ZERO, element]);
        Ok(self.op(61, VECTOR, &[ptr]))
    }

    fn dynamic_constant(&mut self, src: &mut &[u32], offset: bool) -> Result<Register> {
        let slot = take(src)?;
        if slot >= 14 || self.dynamic_buffers & (1 << slot) == 0 {
            return Err("DXBC constant buffer lacks dynamic indexing".into());
        }
        let &(id, vectors) = self
            .resources
            .get(&(BUFFER_BASE + slot))
            .ok_or("undeclared DXBC constant buffer")?;
        let add = if offset { take(src)? } else { 0 };
        let (mut index, uniform, highest) = self.relative_index(src)?;
        if add != 0 {
            let offset = self.uint(add);
            index = self.op(128, UINT, &[index, offset]);
        }
        let register = |value| Register {
            uniform: if uniform { 15 } else { 0 },
            ..Register::all(value)
        };
        if self.uniform_zero || within(highest, add, vectors) {
            let ptr = self.op(65, UNIFORM_PTR, &[id, ZERO, index]);
            return Ok(register(self.op(61, VECTOR, &[ptr])));
        }
        // Never expose memory beyond the declared cbuffer, even on GPUs without robust access.
        self.math.masks = true;
        let count = self.uint(vectors);
        let valid = self.op(176, BOOL, &[index, count]);
        let safe = self.op(169, UINT, &[valid, index, ZERO]);
        let ptr = self.op(65, UNIFORM_PTR, &[id, ZERO, safe]);
        let value = self.op(61, VECTOR, &[ptr]);
        let mask = self.op(80, CONDITIONS, &[valid; 4]);
        let zero = self.literal([0; 4]);
        let value = self.op(169, VECTOR, &[mask, value, zero]);
        Ok(register(value))
    }

    fn sample(
        &mut self,
        coordinate: Register,
        opcode: u32,
        src: &mut &[u32],
        dimension: Option<u32>,
    ) -> Result<u32> {
        let texture = take(src)?;
        let t = take(src)?;
        let sampler = take(src)?;
        let s = take(src)?;
        let component = match (opcode, sampler) {
            (109, selector) if selector & !0x30 == 0x10600a => (selector >> 4) & 3,
            (126, 0x10600a) | (_, 0x106000) => 0,
            _ => return Err("unsupported DXBC sampler selector".into()),
        };
        if texture & !0xff0 != 0x107006
            || t >= 128
            || (self.ms_textures | self.uint_textures) & (1u128 << t) != 0
            || s >= 16
            || !(self.pixel
                || matches!(opcode, 72 | 73)
                || opcode == 71 && self.compute_group.is_some())
        {
            return Err("unsupported DXBC sample operands".into());
        }
        let &(image, 0) = self.resources.get(&t).ok_or("undeclared DXBC texture")? else {
            return Err("DXBC texture expected".into());
        };
        let &(state, _) = self
            .resources
            .get(&(SAMPLER_BASE + s))
            .ok_or("undeclared DXBC sampler")?;
        let (dim, image_type, sampled_type) = if self.cubes & (1u128 << t) != 0 {
            (6, CUBE, SAMPLED_CUBE)
        } else if self.volumes & (1u128 << t) != 0 {
            (5, VOLUME, SAMPLED_VOLUME)
        } else if self.arrays & (1u128 << t) != 0 {
            (8, ARRAY, SAMPLED_ARRAY)
        } else if self.lines & (1u128 << t) != 0 {
            (2, IMAGE, SAMPLED)
        } else {
            (3, IMAGE, SAMPLED)
        };
        if dimension.is_some_and(|d| d != dim) {
            return Err("DXBC sample dimension mismatch".into());
        }
        if opcode == 109 && !matches!(dim, 3 | 6 | 8) {
            return Err("unsupported DXBC gather dimension".into());
        }
        let comparison = matches!(opcode, 71 | 126);
        if (self.comparison_samplers & (1 << s) != 0) != comparison
            || comparison && !matches!(dim, 3 | 6)
            || opcode == 71 && texture != 0x107006
        {
            return Err("unsupported DXBC comparison sampler or dimension".into());
        }
        let bit = 1u128 << t;
        if comparison {
            if self.depth_samples & bit == 0 {
                let binding = self
                    .bindings
                    .iter_mut()
                    .find(|b| b.number == if self.pixel { STAGE_SLOTS + t } else { t })
                    .ok_or("undeclared DXBC comparison texture")?;
                binding.layers = if dim == 6 {
                    Binding::CUBE_COMPARISON
                } else {
                    Binding::COMPARISON
                };
                self.depth_samples |= bit;
            }
        } else {
            self.plain_samples |= bit;
        }
        if self.plain_samples & self.depth_samples != 0 {
            return Err("mixed DXBC comparison and ordinary sampling on one texture".into());
        }
        let coordinate = coordinate.read(match dim {
            2 => 1,
            3 => 3,
            _ => 7,
        })?;
        let image = self.op(61, image_type, &[image]);
        let state = self.op(61, SAMPLER, &[state]);
        let uv = match dim {
            2 => {
                // The Vulkan image has one row. Its center also avoids border taps with linear filters.
                let half = self.literal([0.5f32.to_bits(); 4]);
                self.op(79, UV, &[coordinate, half, 0, 4])
            }
            3 => self.op(79, UV, &[coordinate, coordinate, 0, 1]),
            _ => self.op(79, DIRECTION, &[coordinate, coordinate, 0, 1, 2]),
        };
        let pair = self.op(86, sampled_type, &[image, state]);
        let value = match opcode {
            69 => self.op(87, VECTOR, &[pair, uv]),
            109 => {
                let channel = self.uint(component);
                self.op(96, VECTOR, &[pair, uv, channel])
            }
            71 | 126 => {
                if !src
                    .first()
                    .is_some_and(|v| v & 0x7fff_ffff == 0x4001 || v & 15 == 10)
                {
                    return Err("expected scalar DXBC comparison reference".into());
                }
                let reference = self.source(src, 1)?;
                let reference = self.op(81, FLOAT, &[reference, 0]);
                if opcode == 126 {
                    let value = self.op(97, VECTOR, &[pair, uv, reference]);
                    return Ok(self.swizzle(texture, Register::all(value))?.value);
                }
                let level = self.id();
                emit(&mut self.constants, 43, &[FLOAT, level, 0]);
                let pass = self.op(90, FLOAT, &[pair, uv, reference, 2, level]);
                return Ok(self.op(80, VECTOR, &[pass; 4]));
            }
            72 | 74 => {
                let level = self.source(src, 1)?;
                let level = self.op(81, FLOAT, &[level, 0]);
                if opcode == 72 {
                    self.op(88, VECTOR, &[pair, uv, 2, level]) // Lod
                } else {
                    self.op(87, VECTOR, &[pair, uv, 1, level]) // Bias
                }
            }
            73 => {
                // For arrays the layer is a coordinate, but never a derivative.
                let mut gradient = || -> Result<u32> {
                    if dim == 2 {
                        let v = self.source(src, 1)?;
                        let zero = self.literal([0; 4]);
                        Ok(self.op(79, UV, &[v, zero, 0, 4]))
                    } else if matches!(dim, 5 | 6) {
                        let v = self.source(src, 7)?;
                        Ok(self.op(79, DIRECTION, &[v, v, 0, 1, 2]))
                    } else {
                        let v = self.source(src, 3)?;
                        Ok(self.op(79, UV, &[v, v, 0, 1]))
                    }
                };
                let dx = gradient()?;
                let dy = gradient()?;
                self.op(88, VECTOR, &[pair, uv, 4, dx, dy])
            }
            _ => return Err("unsupported DXBC sample mode".into()),
        };
        Ok(self.swizzle(texture, Register::all(value))?.value)
    }
}

impl Builder {
    fn structured_load(
        &mut self,
        src: &mut &[u32],
        declared: u64,
        dimension: Option<u32>,
    ) -> Result<()> {
        let dst = target(src)?;
        let index = self.typed_operand(src, true)?.read(1)?;
        let [0x4001, field, token, slot] = **src else {
            return Err("unsupported DXBC structured address".into());
        };
        *src = &[];
        if slot >= SAMPLER_BASE {
            return Err("invalid DXBC structured slot".into());
        }
        let number = slot + if self.pixel { STAGE_SLOTS } else { 0 };
        let binding = self
            .bindings
            .iter()
            .find(|b| b.number == number && b.layers == Binding::RAW)
            .ok_or("undeclared DXBC structured buffer")?;
        let stride = binding.vectors * 4;
        let lanes = (0..4)
            .filter(|&i| dst.2 & (1 << i) != 0)
            .map(|i| 1 + ((token >> (4 + 2 * i)) & 3))
            .max()
            .unwrap_or(0);
        if token & !0xff0 != 0x107006
            || dimension.is_some_and(|d| d != 12 | (stride << 5))
            || !field.is_multiple_of(4)
            || field >= stride
            || lanes * 4 > stride - field
        {
            return Err("invalid DXBC structured access".into());
        }
        let (buffer, pointer) = self.resources[&slot];
        let index = self.op(81, FLOAT, &[index, 0]);
        let index = self.op(124, UINT, &[index]);
        let value = dxil::raw_load(self, buffer, pointer, index, lanes, Some((stride, field)));
        let value = self.swizzle(token, Register::all(value))?.value;
        self.write(dst, value, declared)
    }

    fn fetch_ms11(&mut self, src: &mut &[u32], dimension: Option<u32>) -> Result<u32> {
        let coord = self.typed_operand(src, true)?.read(3)?;
        let texture = take(src)?;
        let t = take(src)?;
        if t >= 128
            || self.ms_textures & (1u128 << t) == 0
            || texture & !0xff0 != 0x107006
            || dimension.is_some_and(|d| d != 4)
            || !src.first().is_some_and(|&v| v == 0x4001 || v & 15 == 10)
        {
            return Err("invalid DXBC multisample load".into());
        }
        let &(image, _) = self
            .resources
            .get(&t)
            .ok_or("undeclared multisample texture")?;
        self.math.masks = true;
        if self.math.fetch == 0 {
            self.math.fetch = self.id();
            emit(&mut self.constants, 23, &[self.math.fetch, UINT, 2]);
        }
        let image = self.op(61, self.ms_image, &[image]);
        let size = self.op(104, self.math.fetch, &[image]);
        let samples = self.op(107, UINT, &[image]);
        let index = self.typed_operand(src, true)?.read(1)?;
        let bits = self.op(124, BITS, &[index]);
        let index = self.op(81, UINT, &[bits, 0]);
        let valid = self.op(176, BOOL, &[index, samples]);
        let sample = self.op(169, UINT, &[valid, index, ZERO]);
        let bits = self.op(124, BITS, &[coord]);
        let xy = [0, 1].map(|lane| self.op(81, UINT, &[bits, lane]));
        let value =
            self.fetch_bounded::<VECTOR, 2>(image, [64, sample], size, xy, Some(valid), None);
        Ok(self.swizzle(texture, Register::all(value))?.value)
    }

    fn pixel_storage(&mut self, slot: u32) -> (u32, u32, u32) {
        self.math.masks = true;
        if self.math.fetch == 0 {
            self.math.fetch = self.id();
            emit(&mut self.constants, 23, &[self.math.fetch, UINT, 2]);
        }
        let ty = self.id();
        let ptr = self.id();
        let id = self.id();
        let number = 2 * STAGE_SLOTS + slot;
        emit(&mut self.constants, 25, &[ty, FLOAT, 1, 0, 0, 0, 2, 4]);
        emit(&mut self.constants, 32, &[ptr, 0, ty]);
        emit(&mut self.annotations, 71, &[id, 25]); // NonReadable
        emit(&mut self.annotations, 71, &[id, 34, 0]);
        emit(&mut self.annotations, 71, &[id, 33, number]);
        emit(&mut self.variables, 59, &[ptr, id, 0]);
        self.bindings.push(Binding {
            number,
            vectors: 0,
            layers: 1,
        });
        (slot, id, ty)
    }

    fn texture_2d(
        &mut self,
        src: &mut &[u32],
        dimension: Option<u32>,
        allow_array: bool,
    ) -> Result<(u32, u32, u32, u32)> {
        let token = take(src)?;
        let t = take(src)?;
        let array = t < 128 && self.arrays & (1u128 << t) != 0;
        if token & !0xff0 != 0x107006
            || t >= 128
            || array && (!allow_array || self.d3d12)
            || dimension.is_some_and(|d| d != if array { 8 } else { 3 })
            || (self.lines | self.cubes | self.volumes | self.ms_textures) & (1u128 << t) != 0
        {
            return Err("unsupported DXBC Texture2D query or load".into());
        }
        let &(image, 0) = self.resources.get(&t).ok_or("undeclared DXBC texture")? else {
            return Err("DXBC texture expected".into());
        };
        self.math.masks = true;
        if self.math.fetch == 0 {
            self.math.fetch = self.id();
            emit(&mut self.constants, 23, &[self.math.fetch, UINT, 2]);
        }
        let ty = if array {
            if self.math.array_fetch == 0 {
                self.math.array_fetch = self.id();
                emit(&mut self.constants, 23, &[self.math.array_fetch, UINT, 3]);
            }
            ARRAY
        } else if self.uint_textures & (1u128 << t) != 0 {
            self.uint_image
        } else {
            IMAGE
        };
        Ok((token, t, ty, image))
    }

    fn base_fetch(&mut self, slot: u32, ty: u32, pointer: u32) -> BaseFetch {
        if let Some(fetch) = self.base_fetches.iter().find(|f| f.pointer == pointer) {
            return *fetch;
        }
        let fetch = BaseFetch {
            pointer,
            ty,
            image: self.id(),
            size: self.id(),
            direct: self.id(),
        };
        // native/fetch11.h only sets this for robustImageAccess2 and four-channel views.
        // A missing alpha otherwise reads as 1 outside the image, where D3D requires 0.
        emit(&mut self.annotations, 71, &[fetch.direct, 1, 0x100 + slot]);
        emit(&mut self.constants, 49, &[BOOL, fetch.direct]); // OpSpecConstantFalse
        self.base_fetches.push(fetch);
        fetch
    }

    pub(super) fn resinfo_2d(
        &mut self,
        src: &mut &[u32],
        declared: u64,
        integer: bool,
        dimension: Option<u32>,
    ) -> Result<()> {
        let dst = target(src)?;
        let mip = match src.first() {
            Some(0x4001) => {
                take(src)?;
                self.uint(take(src)?)
            }
            Some(op) if op & 15 == 10 => {
                let source = self.typed_operand(src, true)?.read(1)?;
                let bits = self.op(124, BITS, &[source]);
                self.op(81, UINT, &[bits, 0])
            }
            _ => return Err("expected scalar DXBC resinfo mip".into()),
        };
        let (token, _, ty, pointer) = self.texture_2d(src, dimension, false)?;
        let image = self.op(61, ty, &[pointer]);
        let levels = self.op(106, UINT, &[image]);
        let valid = (mip != ZERO).then(|| self.op(176, BOOL, &[mip, levels]));
        let mip = valid.map_or(mip, |ok| self.op(169, UINT, &[ok, mip, ZERO]));
        let size = self.op(103, self.math.fetch, &[image, mip]);
        let mut info = [ZERO, ZERO, ZERO, levels];
        for (lane, component) in info[..2].iter_mut().enumerate() {
            let size = self.op(81, UINT, &[size, lane as u32]);
            *component = valid.map_or(size, |ok| self.op(169, UINT, &[ok, size, ZERO]));
        }
        let result = self.op(80, BITS, &info);
        let value = self.op(if integer { 124 } else { 112 }, VECTOR, &[result]);
        let value = self.swizzle(token, Register::all(value))?.value;
        self.write(dst, value, declared)
    }

    fn fetch_2d(
        &mut self,
        coordinate: Register,
        src: &mut &[u32],
        dimension: Option<u32>,
    ) -> Result<u32> {
        let (token, slot, ty, pointer) = self.texture_2d(src, dimension, true)?;
        let position = coordinate.read(if ty == ARRAY { 15 } else { 11 })?;
        let base = coordinate.ceiling.lane(3) == 0;
        let fixed = (self.pixel && !self.d3d12 && base && ty != ARRAY)
            .then(|| self.base_fetch(slot, ty, pointer));
        let image = fixed.map_or_else(|| self.op(61, ty, &[pointer]), |fetch| fetch.image);
        let bits = self.op(124, BITS, &[position]);
        // Every image has a level 0, and the size of an unbound one is already zero.
        let (mip, valid) = if base {
            (ZERO, None)
        } else {
            let mip = self.op(81, UINT, &[bits, 3]);
            let levels = self.op(106, UINT, &[image]);
            let valid = self.op(176, BOOL, &[mip, levels]);
            (self.op(169, UINT, &[valid, mip, ZERO]), Some(valid))
        };
        if ty == ARRAY {
            let size = self.op(103, self.math.array_fetch, &[image, mip]);
            let xyz = [0, 1, 2].map(|lane| self.op(81, UINT, &[bits, lane]));
            let value = self.fetch_bounded::<VECTOR, 3>(image, [2, mip], size, xyz, valid, None);
            return Ok(self.swizzle(token, Register::all(value))?.value);
        }
        let size = fixed.map_or_else(|| self.op(103, self.math.fetch, &[image, mip]), |f| f.size);
        let direct = fixed.map(|f| f.direct);
        let xy = [0, 1].map(|lane| self.op(81, UINT, &[bits, lane]));
        let value = if ty == self.uint_image {
            let bits = self.fetch_bounded::<BITS, 2>(image, [2, mip], size, xy, valid, direct);
            self.op(124, VECTOR, &[bits])
        } else {
            self.fetch_bounded::<VECTOR, 2>(image, [2, mip], size, xy, valid, direct)
        };
        Ok(self.swizzle(token, Register::all(value))?.value)
    }

    fn fetch_bounded<const TY: u32, const N: usize>(
        &mut self,
        image: u32,
        operand: [u32; 2],
        size: u32,
        mut position: [u32; N],
        valid: Option<u32>,
        direct: Option<u32>,
    ) -> u32 {
        let checks = std::array::from_fn::<_, N, _>(|lane| {
            let x = &mut position[lane];
            let length = self.op(81, UINT, &[size, lane as u32]);
            let ok = self.op(176, BOOL, &[*x, length]);
            let ok = direct.map_or(ok, |gpu| self.op(166, BOOL, &[gpu, ok]));
            *x = self.op(169, UINT, &[ok, *x, ZERO]);
            ok
        });
        let inside = checks
            .into_iter()
            .reduce(|a, b| self.op(167, BOOL, &[a, b]))
            .unwrap();
        let inside = valid.map_or(inside, |mip_ok| self.op(167, BOOL, &[mip_ok, inside]));
        let ty = if N == 3 {
            self.math.array_fetch
        } else {
            self.math.fetch
        };
        let coord = self.op(80, ty, &position);
        let value = self.op(95, TY, &[image, coord, operand[0], operand[1]]);
        let zero = if TY == BITS {
            NO_BITS
        } else {
            self.literal([0; 4])
        };
        let mask = self.op(80, CONDITIONS, &[inside; 4]);
        self.op(169, TY, &[mask, value, zero])
    }
}

#[test]
fn sample_c_lz_requires_matching_declarations_and_scalar_reference() {
    let run = |dim, control, opcode, texture, reference, mixed| -> Result<Builder> {
        let mut b = Builder {
            pixel: true,
            bound: VOLUME_PTR + 1,
            ..Default::default()
        };
        b.declare(90, control, &mut &[0x106000, 2][..])?;
        b.declare(88, dim, &mut &[0x107000, 3, 0x5555][..])?;
        let uv = Register::all(b.literal([0; 4]));
        let args = [texture, 3, 0x106000, 2, reference, 0.5f32.to_bits()];
        b.sample(uv, opcode, &mut &args[..], Some(dim))?;
        if mixed {
            b.declare(90, 0, &mut &[0x106000, 1][..])?;
            b.sample(uv, 69, &mut &[0x107006, 3, 0x106000, 1][..], Some(dim))?;
        }
        Ok(b)
    };
    let b = run(3, 1, 71, 0x107006, 0x4001, false).unwrap();
    assert!(b.bindings.iter().all(|b| b.layers == Binding::COMPARISON));
    let dref = &b.body[b.body.len() - 15..];
    assert_eq!(dref[0], 8 << 16 | 90);
    assert_eq!(dref[1], FLOAT);
    assert_eq!(dref[6], 2);
    assert_eq!(&dref[11..], &[dref[2]; 4]);
    assert!(run(3, 0, 71, 0x107006, 0x4001, false).is_err());
    assert!(run(3, 1, 69, 0x107006, 0x4001, false).is_err());
    assert!(run(3, 1, 71, 0x107e46, 0x4001, false).is_err());
    assert!(run(3, 1, 71, 0x107006, 0x4002, false).is_err());
    let cube = run(6, 1, 71, 0x107006, 0x4001, false).unwrap();
    assert_eq!(cube.bindings[0].layers, Binding::COMPARISON);
    assert_eq!(cube.bindings[1].layers, Binding::CUBE_COMPARISON);
    assert!(run(6, 1, 71, 0x107006, 0x4001, true).is_err());
    assert!(run(5, 1, 71, 0x107006, 0x4001, false).is_err());
    assert!(run(3, 1, 71, 0x107006, 0x4001, true).is_err());
}
