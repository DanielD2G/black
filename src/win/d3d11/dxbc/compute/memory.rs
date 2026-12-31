use super::*;

impl Kernel {
    /// Select the view types before emitting declarations. Image atomics require R32ui,
    /// even in a shader whose other image types leave conversion to the bound view.
    pub(super) fn scan_images(&mut self, mut stream: &[u32]) -> Result<()> {
        while !stream.is_empty() {
            if self.b.starts_constants(stream) {
                let words = stream.get(1).map_or(0, |&n| n as usize);
                stream = stream
                    .get(words.max(2)..)
                    .ok_or("truncated DXBC constants")?;
                continue;
            }
            let (op, _, _, args) = instruction(&mut stream)?;
            match (op, args) {
                (156, [_, _, kind]) => self.formatless |= *kind != 0x5555,
                (173 | 176 | 177, [0x11e000, slot, ..])
                | (180 | 184 | 185, [_, _, 0x11e000, slot, ..]) => {
                    self.atomics |= 1u64.checked_shl(*slot).unwrap_or(0);
                }
                (163, [.., slot]) => {
                    self.formatless = true;
                    self.loaded |= 1u64.checked_shl(*slot).unwrap_or(0);
                }
                _ => {}
            }
            // The size of an image comes from the vector type that this module declares.
            if matches!(op, 45 | 163) {
                self.b.math.fetch = U2;
            }
        }
        Ok(())
    }

    pub(super) fn storage_image(&mut self, flags: u32, args: &mut &[u32]) -> Result<()> {
        let operand = take(args)?;
        let slot = take(args)?;
        let kind = take(args)?;
        let (component, vector) = match kind {
            0x1111 | 0x2222 | 0x5555 => (FLOAT, VECTOR),
            0x4444 => (UINT, BITS),
            0x3333 => (SINT, SIGNED),
            _ => return Err("unsupported DXBC compute image type".into()),
        };
        if operand != 0x11e000
            || slot as usize >= CS_UAVS
            || self.storage[slot as usize].id != 0
            || self.b.full()
        {
            return Err("invalid, duplicate or excessive DXBC compute image binding".into());
        }
        let dimension = flags & 31;
        let volume = dimension == 5;
        let atomic = self.atomics & (1 << slot) != 0;
        if atomic {
            if volume || component != UINT {
                return Err("expected an unsigned 2D image for DXBC atomics".into());
            }
            self.b.math.fetch = U2;
        }
        let (id, ty) = if self.formatless {
            self.typed_image(slot, volume, component, atomic)
        } else {
            self.b.storage_binding(slot, dimension, 4)
        };
        if flags & 0x20 != 0 {
            emit(&mut self.b.annotations, 71, &[id, 23]); // Coherent
        }
        self.storage[slot as usize] = Image {
            id,
            ty,
            vector,
            volume,
        };
        Ok(())
    }

    /// The view converts what a formatless store writes, and names the format of a load.
    fn typed_image(&mut self, slot: u32, volume: bool, component: u32, atomic: bool) -> (u32, u32) {
        let b = &mut self.b;
        let same = self
            .images
            .iter()
            .find(|x| x.0 == (component, volume, atomic));
        let (ty, pointer) = if let Some(&(_, ty, pointer)) = same {
            (ty, pointer)
        } else {
            let ty = b.id();
            let pointer = b.id();
            let dimension = 1 + u32::from(volume);
            emit(
                &mut b.constants,
                25,
                &[
                    ty,
                    component,
                    dimension,
                    0,
                    0,
                    0,
                    2,
                    if atomic { 33 } else { 0 },
                ], // R32ui or Unknown
            );
            emit(&mut b.constants, 32, &[pointer, 0, ty]);
            self.images.push(((component, volume, atomic), ty, pointer));
            (ty, pointer)
        };
        let id = b.id();
        let number = STAGE_SLOTS + slot;
        if !atomic && self.loaded & 1 << slot == 0 {
            emit(&mut b.annotations, 71, &[id, 25]); // NonReadable
        }
        emit(&mut b.annotations, 71, &[id, 34, 0]);
        emit(&mut b.annotations, 71, &[id, 33, number]);
        emit(&mut b.variables, 59, &[pointer, id, 0]);
        b.bindings.push(Binding {
            number,
            vectors: if atomic {
                Binding::ATOMIC_R32_UINT
            } else if component == FLOAT {
                0
            } else {
                Binding::UINT4_LANES
            },
            layers: if volume { u32::MAX - 1 } else { 1 },
        });
        (id, ty)
    }

    fn checked_texel(b: &mut Builder, image: Image, address: Register) -> Result<(u32, u32, u32)> {
        let (size, lanes) = if image.volume { (U3, 3) } else { (U2, 2) };
        let address = address.read((1 << lanes) - 1)?;
        let bits = b.op(124, BITS, &[address]);
        let texels = b.op(61, image.ty, &[image.id]);
        let extent = b.op(104, size, &[texels]);
        let mut place = Vec::with_capacity(3);
        let mut inside = 0;
        for lane in 0..lanes {
            let x = b.op(81, UINT, &[bits, lane]);
            let length = b.op(81, UINT, &[extent, lane]);
            let valid = b.op(176, BOOL, &[x, length]);
            inside = if lane == 0 {
                valid
            } else {
                b.op(167, BOOL, &[inside, valid])
            };
            place.push(x);
        }
        let place = b.op(80, size, &place);
        Ok((texels, place, inside))
    }

    pub(super) fn interlocked(&mut self, op: u32, args: &mut &[u32]) -> Result<()> {
        let start = if matches!(op, 180 | 184 | 185) { 2 } else { 0 };
        let image = args
            .get(start + 1)
            .and_then(|&s| self.storage.get(s as usize))
            .filter(|i| i.id != 0)
            .copied();
        let Some(image) = image else {
            self.label = self.b.structured_memory(op, args, 0, self.label, None)?;
            return Ok(());
        };
        let dst = if start != 0 {
            let dst = target(args)?;
            if dst.0 != 0 || !dst.2.is_power_of_two() {
                return Err("expected scalar DXBC image atomic destination".into());
            }
            Some(dst)
        } else {
            None
        };
        if take(args)? != 0x11e000 || image.vector != BITS || image.volume {
            return Err("invalid DXBC atomic image".into());
        }
        take(args)?;
        let b = &mut self.b;
        let coord = b.typed_operand(args, true)?;
        let compare = (op == 185).then(|| b.unsigned(args)).transpose()?;
        let value = b.unsigned(args)?;
        let (_, xy, inside) = Self::checked_texel(b, image, coord)?;
        if self.texel_ptr == 0 {
            self.texel_ptr = b.id();
            emit(&mut b.constants, 32, &[self.texel_ptr, 11, UINT]);
        }
        // Never redirect an out-of-view atomic to an in-bounds texel.
        let active = b.id();
        let done = b.id();
        emit(&mut b.body, 247, &[done, 0]);
        emit(&mut b.body, 250, &[inside, active, done]);
        emit(&mut b.body, 248, &[active]);
        let ptr = b.op(60, self.texel_ptr, &[image.id, xy, ZERO]);
        let old = b.atomic_word(op, ptr, value, compare)?;
        emit(&mut b.body, 249, &[done]);
        emit(&mut b.body, 248, &[done]);
        if let Some(dst) = dst {
            let result = b.op(245, UINT, &[old, active, ZERO, self.label]);
            let value = word_vector(b, [result; 4]);
            b.write(dst, value, 0)?;
        }
        self.label = done;
        Ok(())
    }

    /// Reads texels of the view. Anything outside it is zero.
    pub(super) fn image_load(&mut self, args: &mut &[u32], dimension: Option<u32>) -> Result<()> {
        let dst = target(args)?;
        let address = self.b.typed_operand(args, true)?;
        let (token, slot) = (take(args)?, take(args)? as usize);
        let image = *self
            .storage
            .get(slot)
            .filter(|image| image.id != 0)
            .ok_or("undeclared DXBC UAV")?;
        let declared = if image.volume { 5 } else { 3 };
        if token & !0xff0 != 0x11e006 || dimension.is_some_and(|d| d != declared) {
            return Err("invalid DXBC typed UAV read".into());
        }
        let b = &mut self.b;
        let (texels, place, inside) = Self::checked_texel(b, image, address)?;
        let read = b.id();
        let done = b.id();
        let before = self.label;
        // Redirecting a failed read to texel zero could race another invocation's store.
        emit(&mut b.body, 247, &[done, 0]);
        emit(&mut b.body, 250, &[inside, read, done]);
        emit(&mut b.body, 248, &[read]);
        let data = b.op(98, image.vector, &[texels, place]);
        let data = if image.vector == VECTOR {
            data
        } else {
            b.op(124, VECTOR, &[data])
        };
        emit(&mut b.body, 249, &[done]);
        emit(&mut b.body, 248, &[done]);
        self.label = done;
        let zero = b.literal([0; 4]);
        let value = b.op(245, VECTOR, &[data, read, zero, before]);
        let value = b.swizzle(token, Register::all(value))?.value;
        b.write(dst, value, 0)
    }

    pub(super) fn image_store(&mut self, args: &mut &[u32]) -> Result<()> {
        let (30, slot, 15) = target(args)? else {
            return Err("expected a complete DXBC typed UAV write".into());
        };
        let image = *self
            .storage
            .get(slot)
            .filter(|image| image.id != 0)
            .ok_or("undeclared DXBC UAV")?;
        let b = &mut self.b;
        let coord = b.source(args, if image.volume { 7 } else { 3 })?;
        let rgba = b.typed_operand(args, image.vector != VECTOR)?.read(15)?;
        let bits = b.op(124, BITS, &[coord]);
        let location = if image.volume {
            b.op(79, U3, &[bits, bits, 0, 1, 2])
        } else {
            b.op(79, U2, &[bits, bits, 0, 1])
        };
        let texels = b.op(61, image.ty, &[image.id]);
        let data = if image.vector == VECTOR {
            rgba
        } else {
            b.op(124, image.vector, &[rgba])
        };
        emit(&mut b.body, 99, &[texels, location, data]);
        Ok(())
    }

    pub(super) fn group_array(&mut self, raw: bool, args: &mut &[u32]) -> Result<()> {
        let token = take(args)?;
        let slot = take(args)? as usize;
        let (stride, count) = if raw {
            let bytes = take(args)?;
            if !bytes.is_multiple_of(4) {
                return Err("unaligned DXBC raw group memory".into());
            }
            (4, bytes / 4)
        } else {
            (take(args)?, take(args)?)
        };
        // Direct3D 11 gives a group 32 KiB, twice the least that Vulkan does.
        if token != 0x11f000
            || !(4..=2048).contains(&stride)
            || !stride.is_multiple_of(4)
            || count == 0
            || count > ((32 << 10) - self.shared_bytes) / stride
            || slot >= self.shared.len()
            || self.shared[slot].id != 0
        {
            return Err("invalid DXBC shared array or size".into());
        }
        self.shared_bytes += stride * count;
        let words = stride / 4;
        let b = &mut self.b;
        let length = b.uint(count * words);
        let ty = b.id();
        let ptr = b.id();
        let id = b.id();
        emit(&mut b.constants, 28, &[ty, FLOAT, length]);
        emit(&mut b.constants, 32, &[ptr, 4, ty]);
        emit(&mut b.variables, 59, &[ptr, id, 4]);
        self.shared[slot] = Shared {
            id,
            length,
            count,
            words: if raw { 0 } else { words },
        };
        Ok(())
    }

    /// Raw and structured loads and stores. The resource operand tells buffers
    /// from group memory: the first one of a store, the last one of a load.
    pub(super) fn buffer_access(
        &mut self,
        op: u32,
        args: &mut &[u32],
        dimension: Option<u32>,
    ) -> Result<()> {
        let store = matches!(op, 166 | 168);
        let structured = op >= 167;
        let operand = if store {
            args.first()
        } else {
            args.len().checked_sub(2).map(|i| &args[i])
        };
        let group = match (operand.map(|token| token >> 12 & 255), structured) {
            (Some(31), _) => {
                let at = if store { 1 } else { args.len() - 1 };
                let array = args
                    .get(at)
                    .and_then(|&slot| self.shared.get(slot as usize))
                    .filter(|array| array.id != 0)
                    .ok_or("undeclared DXBC shared array")?;
                if (array.words != 0) != structured {
                    return Err("DXBC group memory access does not match its declaration".into());
                }
                if array.words == 1 {
                    return self.shared_access(store, args);
                }
                Some(*array)
            }
            (Some(7), true) if !store && args.len() >= 4 && args[args.len() - 4] == 0x4001 => {
                return self.b.structured_load(args, 0, dimension);
            }
            (Some(7), _) if !store => None,
            (Some(30), _) => None,
            _ => return Err("unsupported DXBC compute memory operand".into()),
        };
        let dst = target(args)?;
        let address = self.b.unsigned(args)?;
        let field = if structured {
            Some(self.b.unsigned(args)?)
        } else {
            None
        };
        let (token, slot) = if store {
            (0, dst.1 as u32)
        } else {
            (take(args)?, take(args)?)
        };
        let unordered = group.is_none() && (store || token >> 12 & 255 == 30);
        let (expected, slots) = match group {
            Some(_) => (0x11f006, self.shared.len() as u32),
            None if unordered => (0x11e006, CS_UAVS as u32),
            None => (0x107006, SAMPLER_BASE),
        };
        if !store && token & !0xff0 != expected || slot >= slots {
            return Err("invalid DXBC compute memory operand".into());
        }
        let b = &mut self.b;
        let (buffer, pointer, stride, length) = if let Some(array) = group {
            (array.id, SHARED_PTR, array.words, array.length)
        } else {
            let number = slot + if unordered { STAGE_SLOTS } else { 0 };
            let stride = b
                .bindings
                .iter()
                .find(|b| b.number == number && b.layers == Binding::RAW)
                .ok_or("undeclared DXBC compute buffer")?
                .vectors;
            if (stride != 0) != structured {
                return Err("DXBC raw access to a structured buffer, or the reverse".into());
            }
            let (buffer, pointer) = b.resources[&number];
            let length = b.op(68, UINT, &[buffer, 0]);
            (buffer, pointer, stride, length)
        };
        // A buffer is the only member of its block. Group memory is the array itself.
        let place = |b: &mut Builder, index: u32| match group {
            Some(_) => b.op(65, pointer, &[buffer, index]),
            None => b.op(65, pointer, &[buffer, ZERO, index]),
        };
        let two = b.uint(2);
        let (first, inside) = if let Some(field) = field {
            // Check the element before the product, so an overflow cannot reach another one.
            let words = b.uint(stride);
            let count = match group {
                Some(array) => b.uint(array.count),
                None => b.op(134, UINT, &[length, words]),
            };
            let element = b.op(176, BOOL, &[address, count]);
            let field = b.op(194, UINT, &[field, two]);
            let start = b.op(132, UINT, &[address, words]);
            (
                b.op(128, UINT, &[start, field]),
                Some((element, field, words)),
            )
        } else {
            (b.op(194, UINT, &[address, two]), None)
        };
        let lanes = if store {
            u32::from(dst.2)
        } else {
            (0..4)
                .filter(|i| dst.2 & 1 << i != 0)
                .fold(0, |bits, i| bits | 1 << (token >> (4 + 2 * i) & 3))
        };
        let data = if store {
            let value = b.typed_operand(args, true)?.read(dst.2)?;
            Some(if group.is_some() {
                value
            } else {
                b.op(124, BITS, &[value])
            })
        } else {
            None
        };
        let word_type = if unordered { UINT } else { FLOAT };
        let mut values = [ZERO; 4];
        for lane in (0..4).filter(|i| lanes & 1 << i != 0) {
            let b = &mut self.b;
            let step = b.uint(lane);
            let index = b.op(128, UINT, &[first, step]);
            let mut valid = b.op(176, BOOL, &[index, length]);
            if let Some((element, field, words)) = inside {
                let word = b.op(128, UINT, &[field, step]);
                let within = b.op(176, BOOL, &[word, words]);
                valid = b.op(167, BOOL, &[valid, element]);
                valid = b.op(167, BOOL, &[valid, within]);
            }
            if let Some(data) = data {
                let value = b.op(81, word_type, &[data, lane]);
                let write = b.id();
                let next = b.id();
                emit(&mut b.body, 247, &[next, 0]);
                emit(&mut b.body, 250, &[valid, write, next]);
                emit(&mut b.body, 248, &[write]);
                let ptr = place(b, index);
                emit(&mut b.body, 62, &[ptr, value]);
                emit(&mut b.body, 249, &[next]);
                emit(&mut b.body, 248, &[next]);
                self.label = next;
            } else {
                let safe = b.op(169, UINT, &[valid, index, ZERO]);
                let ptr = place(b, safe);
                let word = if unordered {
                    b.op(61, UINT, &[ptr])
                } else {
                    let word = b.op(61, FLOAT, &[ptr]);
                    b.op(124, UINT, &[word])
                };
                values[lane as usize] = b.op(169, UINT, &[valid, word, ZERO]);
            }
        }
        if !store {
            let bits = word_vector(&mut self.b, values);
            let value = self.b.swizzle(token, Register::all(bits))?.value;
            self.b.write(dst, value, 0)?;
        }
        Ok(())
    }

    pub(super) fn shared_access(&mut self, store: bool, args: &mut &[u32]) -> Result<()> {
        let dst = target(args)?;
        let operand = self.b.operand(args)?;
        let value = operand.read(1)?;
        if take(args)? != 0x4001 || take(args)? != 0 {
            return Err("nonzero offset for scalar DXBC shared memory".into());
        }
        let slot = if store {
            if dst.0 != 31 || dst.2 != 1 {
                return Err("unsupported DXBC structured store".into());
            }
            dst.1
        } else {
            if take(args)? != 0x11f006 {
                return Err("unsupported DXBC structured load".into());
            }
            take(args)? as usize
        };
        let Shared {
            id: array,
            length,
            count,
            ..
        } = *self
            .shared
            .get(slot)
            .filter(|array| array.id != 0)
            .ok_or("undeclared DXBC shared array")?;
        let b = &mut self.b;
        // A flattened local index is bounded by the declared group size, even after MOVs.
        if operand.local_index & 1 != 0 && count >= self.threads.iter().product::<u32>() {
            let ptr = b.op(65, SHARED_PTR, &[array, self.local_index]);
            if store {
                let source = b.source(args, 1)?;
                let scalar = b.op(81, FLOAT, &[source, 0]);
                emit(&mut b.body, 62, &[ptr, scalar]);
            } else {
                let scalar = b.op(61, FLOAT, &[ptr]);
                let vec = b.op(80, VECTOR, &[scalar; 4]);
                b.write(dst, vec, 0)?;
            }
            return Ok(());
        }
        let x = b.op(81, FLOAT, &[value, 0]);
        let index = b.op(124, UINT, &[x]);
        let valid = b.op(176, BOOL, &[index, length]);
        if store {
            let value = b.source(args, 1)?;
            let scalar = b.op(81, FLOAT, &[value, 0]);
            let write = b.id();
            let next = b.id();
            emit(&mut b.body, 247, &[next, 0]);
            emit(&mut b.body, 250, &[valid, write, next]);
            emit(&mut b.body, 248, &[write]);
            let ptr = b.op(65, SHARED_PTR, &[array, index]);
            emit(&mut b.body, 62, &[ptr, scalar]);
            emit(&mut b.body, 249, &[next]);
            emit(&mut b.body, 248, &[next]);
            self.label = next;
        } else {
            // Clamp before creating the pointer, then discard an out-of-range load.
            let safe = b.op(169, UINT, &[valid, index, ZERO]);
            let ptr = b.op(65, SHARED_PTR, &[array, safe]);
            let scalar = b.op(61, FLOAT, &[ptr]);
            let zero = b.op(124, FLOAT, &[ZERO]);
            let value = b.op(169, FLOAT, &[valid, scalar, zero]);
            let vec = b.op(80, VECTOR, &[value; 4]);
            b.write(dst, vec, 0)?;
        }
        Ok(())
    }

    /// Orders group memory, and makes the invocations wait for each other if all of them arrive.
    pub(super) fn barrier(&mut self, control: bool) {
        if self.scope == 0 {
            self.scope = self.b.uint(2);
            self.semantics = self.b.uint(0x108); // AcquireRelease | WorkgroupMemory
        }
        let (opcode, operands) = if control {
            (224, &[self.scope, self.scope, self.semantics][..])
        } else {
            (225, &[self.scope, self.semantics][..])
        };
        emit(&mut self.b.body, opcode, operands);
    }
}

fn word_vector(b: &mut Builder, words: [u32; 4]) -> u32 {
    let bits = b.op(80, BITS, &words);
    b.op(124, VECTOR, &[bits])
}

impl Builder {
    fn unsigned(&mut self, args: &mut &[u32]) -> Result<u32> {
        let value = self.typed_operand(args, true)?.read(1)?;
        let bits = self.op(124, BITS, &[value]);
        Ok(self.op(81, UINT, &[bits, 0]))
    }

    fn storage_binding(&mut self, slot: u32, dimension: u32, lanes: u32) -> (u32, u32) {
        let (ty, pointer) = if lanes == 1 {
            (STORAGE_R32, STORAGE_R32_PTR)
        } else if lanes == 2 {
            (STORAGE_RG32, STORAGE_RG32_PTR)
        } else if dimension == 3 {
            (STORAGE_2D, STORAGE_2D_PTR)
        } else {
            (STORAGE_3D, STORAGE_3D_PTR)
        };
        let id = self.id();
        let number = STAGE_SLOTS + slot;

        if !self.typed_read {
            emit(&mut self.annotations, 71, &[id, 25]); // NonReadable
        }
        emit(&mut self.annotations, 71, &[id, 34, 0]);
        emit(&mut self.annotations, 71, &[id, 33, number]);
        emit(&mut self.variables, 59, &[pointer, id, 0]);
        self.bindings.push(Binding {
            number,
            // Storage images use zero for Rgba8 and the channel count for R32f and Rg32f.
            vectors: if lanes == 4 { 0 } else { lanes },
            layers: if dimension == 3 { 1 } else { u32::MAX - 1 },
        });
        (id, ty)
    }

    pub(crate) fn compute_storage(&mut self, slot: u32, lanes: u32) -> Result<()> {
        let number = STAGE_SLOTS + slot;
        if slot >= 8
            || !matches!(lanes, 1 | 2 | 4)
            || self.bindings.len() >= 32
            || self.resources.contains_key(&number)
        {
            return Err("invalid DXIL storage binding".into());
        }
        let binding = self.storage_binding(slot, 3, lanes);
        self.resources.insert(number, binding);
        Ok(())
    }

    pub(crate) fn compute_read(&mut self, slot: u32, xy: [u32; 2]) -> Result<(u32, u32)> {
        let &(src, ty) = self
            .resources
            .get(&(STAGE_SLOTS + slot))
            .ok_or("missing DXIL storage binding")?;
        if !self.typed_read || ty != STORAGE_RG32 {
            return Err("invalid DXIL typed storage image".into());
        }
        let image = self.op(61, ty, &[src]);
        let inside = self.storage_bounds(image, U2, xy);
        let read = self.id();
        let skip = self.id();
        let done = self.id();
        let zero = self.literal([0; 4]);
        // Redirecting a failed read to texel zero could race another invocation's store.
        emit(&mut self.body, 247, &[done, 0]);
        emit(&mut self.body, 250, &[inside, read, skip]);
        emit(&mut self.body, 248, &[read]);
        let coord = self.op(80, U2, &xy);
        let data = self.op(98, VECTOR, &[image, coord]);
        emit(&mut self.body, 249, &[done]);
        emit(&mut self.body, 248, &[skip]);
        emit(&mut self.body, 249, &[done]);
        emit(&mut self.body, 248, &[done]);
        Ok((self.op(245, VECTOR, &[data, read, zero, skip]), done))
    }

    pub(crate) fn compute_store(&mut self, slot: u32, xy: [u32; 2], rgba: [u32; 4]) -> Result<u32> {
        let &(dest, ty) = self
            .resources
            .get(&(STAGE_SLOTS + slot))
            .ok_or("missing DXIL storage binding")?;
        let image = self.op(61, ty, &[dest]);
        let data = self.op(80, VECTOR, &rgba);
        Ok(self.store_bounded(image, U2, xy, data))
    }

    fn storage_bounds(&mut self, image: u32, u2: u32, xy: [u32; 2]) -> u32 {
        let size = self.op(104, u2, &[image]);
        let valid = [0, 1].map(|lane| {
            let length = self.op(81, UINT, &[size, lane]);
            self.op(176, BOOL, &[xy[lane as usize], length])
        });
        self.op(167, BOOL, &valid)
    }

    pub(crate) fn store_bounded(&mut self, image: u32, u2: u32, xy: [u32; 2], data: u32) -> u32 {
        let inside = self.storage_bounds(image, u2, xy);
        let store = self.id();
        let done = self.id();
        emit(&mut self.body, 247, &[done, 0]);
        emit(&mut self.body, 250, &[inside, store, done]);
        emit(&mut self.body, 248, &[store]);
        let coord = self.op(80, u2, &xy);
        emit(&mut self.body, 99, &[image, coord, data]);
        emit(&mut self.body, 249, &[done]);
        emit(&mut self.body, 248, &[done]);
        done
    }
}
