use super::super::HeapBinding;
use super::{RESOURCE_HEAP, SAMPLER_HEAP};

#[derive(Clone, Copy, PartialEq)]
pub(super) struct HeapIndex {
    raw: u32,
    constant: u32,
    word: u32,
    offset: u32,
}

fn heap_flag(sampler: bool) -> u64 {
    if sampler { SAMPLER_HEAP } else { RESOURCE_HEAP }
}

const HEAP_STRUCTURED_UAV: u32 = STRUCTURED | 4096;

impl Function<'_> {
    // Only a static CBV word plus an aligned immediate may address the index buffer.
    // Keeping that provenance symbolic avoids duplicate, unused loads in the shader.
    pub(super) fn heap_constant(&self, handle: u64, row: u64) -> Result<Value> {
        let res = self.handle(handle, Class::Buffer)?;
        let ((13, bytes), Value::Int(row)) = (res.properties, self.values[self.index(row)?]) else {
            return Err("unsupported DXIL heap constant source".into());
        };
        let first = row.checked_mul(4).ok_or("DXIL heap constant overflow")?;
        if first >= bytes / 4 {
            return Err("DXIL heap constant outside CBV".into());
        }
        Ok(Value::HeapConstantRow(
            self.binding_base() + BUFFER_BASE + res.physical,
            first,
            (bytes / 4 - first).min(4),
        ))
    }

    pub(super) fn heap_add(&self, lhs: u64, rhs: u64) -> Result<Option<Value>> {
        let pair = (self.values[self.index(lhs)?], self.values[self.index(rhs)?]);
        let (constant, word, offset, delta) = match pair {
            (Value::HeapAddress(c, w, o), Value::Int(d))
            | (Value::Int(d), Value::HeapAddress(c, w, o)) => (c, w, o, d),
            (Value::HeapAddress(..), _) | (_, Value::HeapAddress(..)) => {
                return Err("unsupported DXIL heap offset expression".into());
            }
            _ => return Ok(None),
        };
        let offset = offset
            .checked_add(delta)
            .ok_or("DXIL heap offset overflow")?;
        if !offset.is_multiple_of(4) {
            return Err("unaligned DXIL heap offset".into());
        }
        Ok(Some(Value::HeapAddress(constant, word, offset)))
    }

    // A CBV word may drive both CPU descriptor resolution and GPU raw data reads.
    // Materialize the address only where shader data is actually consumed.
    fn raw_address(&mut self, cb: u32, word: u32, delta: u32) -> Result<u32> {
        if self.b.guarded_heap && (cb != 144 || word != 0 || !delta.is_multiple_of(4)) {
            return Err("unsupported guarded DXIL address".into());
        }
        let base = match self.last_raw_base {
            Some((c, w, id)) if c == cb && w == word => id,
            _ => {
                let slot = cb
                    .checked_sub(self.binding_base() + BUFFER_BASE)
                    .ok_or("invalid DXIL raw address source")?;
                let row = self.b.constant(&mut &[slot, word / 4][..])?;
                let bits = self.b.op(81, FLOAT, &[row, word % 4]);
                let id = self.b.op(124, UINT, &[bits]);
                self.last_raw_base = Some((cb, word, id));
                id
            }
        };
        if delta == 0 {
            return Ok(base);
        }
        let offset = self.b.uint(delta);
        Ok(self.b.op(128, UINT, &[base, offset]))
    }

    pub(super) fn heap_words(&mut self, index: HeapIndex, lanes: u32) -> Result<[u32; 4]> {
        let &(buffer, pointer) = self
            .b
            .resources
            .get(&index.raw)
            .ok_or("unknown DXIL RAW binding")?;
        let address = self.raw_address(index.constant, index.word, index.offset)?;
        Ok(raw_words(self.b, buffer, pointer, address, lanes, None))
    }

    pub(super) fn heap_raw(&mut self, args: &[u64]) -> Result<Value> {
        let &[handle, address, offset, mask, alignment] = args else {
            return Err("DXIL integer raw load operands".into());
        };
        let raw = self.handle(handle, Class::Texture)?;
        let Value::HeapAddress(constant, word, delta) = self.values[self.index(address)?] else {
            return Err("unsupported DXIL heap address".into());
        };
        if raw.properties != (11, 0)
            || self.values[self.index(offset)?] != Value::Undef
            || self.values[self.index(alignment)?] != Value::Int(4)
        {
            return Err("unsupported DXIL heap raw load".into());
        }
        let index = HeapIndex {
            raw: self.binding_base() + raw.physical,
            constant,
            word,
            offset: delta,
        };
        match self.values[self.index(mask)?] {
            Value::Byte(1) => Ok(Value::HeapRawRow(index)),
            Value::Byte(mask @ (3 | 7 | 15)) if self.b.guarded_heap => {
                let words = self.heap_words(index, mask.count_ones())?;
                self.b.heap_words = true;
                Ok(Value::HeapWords(words, mask.count_ones()))
            }
            _ => Err("unsupported DXIL heap raw load".into()),
        }
    }

    fn heap_resource(
        &mut self,
        index: HeapIndex,
        sampler: bool,
        properties: (u32, u32),
    ) -> Result<Value> {
        let class = match (sampler, properties) {
            (false, (STRUCTURED, stride @ 4..=2048))
                if (self.b.scatter.is_some() || self.vertex_heap()) && stride.is_multiple_of(4) => Class::Texture,
            (false, (HEAP_STRUCTURED_UAV, stride @ 4..=2048))
                if self.b.scatter.is_some() && stride.is_multiple_of(4) => Class::Storage,
            (false, (4106, 265)) if self.b.linear.is_some() => Class::Storage,
            (false, (4098, 265 | 521 | 1033)) if self.b.compute_group.is_some() => Class::Storage,
            (false, (2, 265)) if self.vertex_heap() || self.b.typed_read || self.b.guarded_heap && self.b.wave_requested
                || self.b.window.is_some() || self.b.linear.is_some() => Class::Texture,
            (false, UINT4_TEXTURE) if self.b.pixel => Class::Texture,
            (false, (2, 1033)) => Class::Texture,
            (true, (14, 0)) => Class::Sampler,
            _ => return Err("unsupported DXIL heap resource annotation".into()),
        };
        if (self.b.typed_read || self.types.grid_offset.is_some())
            && let Some(link) = self.b.heaps.iter().find(|link| {
                (link.raw, link.constant, link.word, link.offset)
                    == (index.raw, index.constant, index.word, index.offset)
            })
        {
            let id = self
                .resources
                .iter()
                .position(|r| {
                    r.range.is_none()
                        && r.reg.class == class
                        && class.base() + r.physical == link.number
                        && r.properties == properties
                })
                .ok_or("conflicting typed DXIL heap views")?;
            return Ok(Value::Handle(id));
        }
        let base = class.base();
        let physical = (0..class.limit())
            .find(|&i| !self.b.resources.contains_key(&(base + i)))
            .ok_or("too many DXIL heap bindings")?;
        if matches!(properties.0,STRUCTURED | HEAP_STRUCTURED_UAV) {
            storage_block(self.b, base + physical, properties.1, class == Class::Storage)?;
            if class == Class::Storage {
                self.b.bindings.last_mut().unwrap().layers = Binding::SCATTER;
            }
        } else if properties == (4106, 265) {
            storage_block(self.b, STAGE_SLOTS + physical, 4, true)?;
            self.b.bindings.last_mut().unwrap().layers = Binding::FLOAT_BUFFER;
        } else if class == Class::Storage {
            self.b.compute_storage(physical, properties.1 >> 8)?;
        } else if properties == UINT4_TEXTURE {
            self.b.declare_uint4(physical)?;
        } else if sampler {
            self.b.declare(90, 0, &mut &[0x106000, physical][..])?;
        } else {
            self.b
                .declare(88, 3, &mut &[0x107000, physical, 0x5555][..])?;
        }
        self.b.heaps.push(HeapBinding {
            number: self.binding_base() + base + physical,
            raw: index.raw,
            constant: index.constant,
            word: index.word,
            offset: index.offset,
        });
        let id = self.resources.len();
        self.resources.push(Resource {
            reg: Register {
                class,
                slot: physical,
                space: 0,
            },
            range: None,
            physical,
            properties,
        });
        Ok(Value::Handle(id))
    }

    fn binding_base(&self) -> u32 {
        if self.b.pixel { STAGE_SLOTS } else { 0 }
    }

    pub(super) fn compute_store(&mut self,args:&[u64]) -> Result<()> {
        let &[handle,x,y,z,r,g,b,a,mask]=args else {return Err("DXIL compute store operands".into())};
        let tex=self.handle(handle,Class::Storage)?;
        if self.b.compute_group.is_none() || !matches!(tex.properties, (4098, 265 | 521 | 1033))
            || self.values[self.index(z)?]!=Value::Undef || self.values[self.index(mask)?]!=Value::Byte(15) {
            return Err("unsupported DXIL compute store".into());
        }
        let mut xy = [self.integer(x,false)?,self.integer(y,false)?];
        let mut rgba=[0;4];
        for (out,src) in rgba.iter_mut().zip([r,g,b,a]){
            *out=self.scalar(self.index(src)?)?;
        }
        if self.b.quad_writer {
            if tex.properties != (4098, 1033) {
                return Err("unsupported quad output format".into());
            }
            // A proven 2x2 reduction shares one destination. Keep every invocation
            // alive for the barriers and suppress other writes via the bounds check.
            let x = self.b.dxil_thread_id(93, 0)?;
            let y = self.b.dxil_thread_id(93, 1)?;
            let parity = self.b.op(197, UINT, &[x, y]);
            let one = self.b.uint(1);
            let bit = self.b.op(199, UINT, &[parity, one]);
            let zero = self.b.uint(0);
            let z = self.b.dxil_thread_id(93, 2)?;
            let selector = self.b.op(197, UINT, &[bit, z]);
            let leader = self.b.op(170, BOOL, &[selector, zero]);
            let skip = self.b.uint(u32::MAX);
            xy[0] = self.b.op(169, UINT, &[leader, xy[0], skip]);
        }
        let tail = self.b.compute_store(tex.physical, xy, rgba)?;
        self.b.heap_store = true;
        if let Some(flow) = &mut self.flow {
            flow.set_tail(tail);
        }
        Ok(())
    }

    pub(super) fn validate_heaps(&self) -> Result<()> {
        let mut used = 0;
        for entry in &self.b.heaps {
            used |= heap_flag((SAMPLER_BASE..BUFFER_BASE).contains(&(entry.number % STAGE_SLOTS)));
        }
        if used != self.b.heap_flags {
            return Err("DXIL heap usage disagrees with SFI0".into());
        }
        Ok(())
    }
}
