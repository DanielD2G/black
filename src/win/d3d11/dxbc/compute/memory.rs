use super::*;

impl Kernel {
    pub(super) fn storage_image(&mut self, dimension: u32, args: &mut &[u32]) -> Result<()> {
        let operand = take(args)?;
        let slot = take(args)?;
        let b = &mut self.b;
        if take(args)? != 0x5555 || b.bindings.len() >= 32 {
            return Err("unsupported DXBC compute image type or binding count".into());
        }
        if operand != 0x11e000 || slot >= 8 || self.storage[slot as usize].0 != 0 {
            return Err("invalid or duplicate DXBC compute image binding".into());
        }
        self.storage[slot as usize] = b.storage_binding(slot, dimension, 4);
        Ok(())
    }

    pub(super) fn image_store(&mut self, args: &mut &[u32]) -> Result<()> {
        let (30, slot, 15) = target(args)? else {
            return Err("expected a complete DXBC typed UAV write".into());
        };
        let &(id, ty) = self
            .storage
            .get(slot)
            .filter(|&&(id, _)| id != 0)
            .ok_or("undeclared DXBC UAV")?;
        let b = &mut self.b;
        let coord = b.source(args, if ty == STORAGE_2D { 3 } else { 7 })?;
        let rgba = b.source(args, 15)?;
        let bits = b.op(124, BITS, &[coord]);
        let location = if ty == STORAGE_2D {
            b.op(79, U2, &[bits, bits, 0, 1])
        } else {
            b.op(79, U3, &[bits, bits, 0, 1, 2])
        };
        let image = b.op(61, ty, &[id]);
        emit(&mut b.body, 99, &[image, location, rgba]);
        Ok(())
    }

    pub(super) fn group_array(&mut self, args: &mut &[u32]) -> Result<()> {
        let token = take(args)?;
        let slot = take(args)? as usize;
        let stride = take(args)?;
        let count = take(args)?;
        if token != 0x11f000
            || stride != 4
            || count == 0
            || count > (16384 - self.shared_bytes) / 4
            || slot >= self.shared.len()
            || self.shared[slot].0 != 0
        {
            return Err("invalid DXBC shared array or size".into());
        }
        self.shared_bytes += 4 * count;
        let b = &mut self.b;
        let length = b.uint(count);
        let ty = b.id();
        let ptr = b.id();
        let id = b.id();
        emit(&mut b.constants, 28, &[ty, FLOAT, length]);
        emit(&mut b.constants, 32, &[ptr, 4, ty]);
        emit(&mut b.variables, 59, &[ptr, id, 4]);
        self.shared[slot] = (id, length, count);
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
        match (operand.map(|token| token >> 12 & 255), structured) {
            (Some(31), true) => return self.shared_access(store, args),
            (Some(7), true) if !store && args.len() >= 4 && args[args.len() - 4] == 0x4001 => {
                return self.b.structured_load(args, 0, dimension);
            }
            (Some(7), _) if !store => {}
            (Some(30), _) => {}
            _ => return Err("unsupported DXBC compute memory operand".into()),
        }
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
        let unordered = store || token >> 12 & 255 == 30;
        let expected = if unordered { 0x11e006 } else { 0x107006 };
        if !store && token & !0xff0 != expected || slot >= if unordered { 8 } else { SAMPLER_BASE }
        {
            return Err("invalid DXBC compute memory operand".into());
        }
        let b = &mut self.b;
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
        let two = b.uint(2);
        let (first, inside) = if let Some(field) = field {
            // Check the element before the product, so an overflow cannot reach another one.
            let words = b.uint(stride);
            let count = b.op(134, UINT, &[length, words]);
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
            Some(b.op(124, BITS, &[value]))
        } else {
            None
        };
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
                let value = b.op(81, UINT, &[data, lane]);
                let write = b.id();
                let next = b.id();
                emit(&mut b.body, 247, &[next, 0]);
                emit(&mut b.body, 250, &[valid, write, next]);
                emit(&mut b.body, 248, &[write]);
                let ptr = b.op(65, pointer, &[buffer, ZERO, index]);
                emit(&mut b.body, 62, &[ptr, value]);
                emit(&mut b.body, 249, &[next]);
                emit(&mut b.body, 248, &[next]);
                self.label = next;
            } else {
                let safe = b.op(169, UINT, &[valid, index, ZERO]);
                let ptr = b.op(65, pointer, &[buffer, ZERO, safe]);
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
        let &(array, length, count) = self
            .shared
            .get(slot)
            .filter(|&&(id, _, _)| id != 0)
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

    pub(super) fn barrier(&mut self) {
        if self.scope == 0 {
            self.scope = self.b.uint(2);
            self.semantics = self.b.uint(0x108); // AcquireRelease | WorkgroupMemory
        }
        emit(
            &mut self.b.body,
            224,
            &[self.scope, self.scope, self.semantics],
        );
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
