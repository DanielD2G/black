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

impl Builder {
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
