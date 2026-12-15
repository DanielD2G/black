use super::*;

#[derive(Clone, Copy)]
pub(in crate::win::d3d12) struct BufferLimits {
    pub alignment: u64,
    pub bytes: u64,
    pub slots: usize,
}

#[derive(Clone, Copy)]
pub(in crate::win::d3d12) struct BufferRequest {
    pub binding: d3d11::Binding,
    pub counter: bool,
    pub encoded: [u8; 64],
}

pub(in crate::win::d3d12) struct StorageRange {
    pub binding: u32,
    pub heap: u64,
    pub start: u64,
    pub bytes: u64,
    reference: Reference,
}

const NON_PIXEL_SHADER_RESOURCE: u32 = 0x40;

impl StorageRange {
    fn read_only(&self) -> bool {
        self.binding < d3d11::SAMPLER_BASE
    }
}

impl Memory {
    #[cfg(feature = "ssbo-dxil")]
    pub(in crate::win::d3d12) fn storage_ptr(&self, range: &StorageRange) -> Result<*const c_void> {
        let ptr = self.blocks[&range.heap].raw;
        if ptr.is_null() {
            return Err("missing D3D12 storage buffer heap".into());
        }
        Ok(ptr)
    }

    fn writable_range(
        &self,
        binding: u32,
        reference: Reference,
        offset: u64,
        bytes: u64,
        limits: BufferLimits,
    ) -> Result<StorageRange> {
        let region = self.writable_buffer(reference.handle)?;
        if reference.serial == 0
            || reference.serial != region.serial
            || !region.range(offset, bytes)
            || !matches!(region.state, 0 | 8)
        {
            return Err("stale D3D12 buffer UAV or incompatible state".into());
        }
        self.storage_range(binding, reference, region, offset, bytes, limits)
    }

    fn storage_range(
        &self,
        binding: u32,
        reference: Reference,
        region: &Region,
        offset: u64,
        bytes: u64,
        limits: BufferLimits,
    ) -> Result<StorageRange> {
        let start = region
            .offset
            .checked_add(offset)
            .ok_or("D3D12 placed buffer view offset")?;
        let block = &self.blocks[&region.block];
        if !start.is_multiple_of(limits.alignment)
            || bytes > limits.bytes
            || start
                .checked_add(bytes)
                .is_none_or(|end| end > block.desc.size)
        {
            return Err("D3D12 buffer view cannot be represented by a Vulkan storage range".into());
        }
        Ok(StorageRange {
            binding,
            heap: region.block,
            start,
            bytes,
            reference,
        })
    }

    fn srv_range(&self, req: &BufferRequest, limits: BufferLimits) -> Result<StorageRange> {
        let b = req.binding;
        let read = |i| u64::from_le_bytes(req.encoded.as_chunks::<8>().0[i]);
        let handle = read(1);
        let serial = read(7);
        let mut view = [0; 10];
        for (word, src) in view.iter_mut().zip(req.encoded[16..56].as_chunks::<4>().0) {
            *word = u32::from_le_bytes(*src);
        }
        let compatible = match b.layers {
            d3d11::Binding::FLOAT_BUFFER => {
                b.number == 0 && b.vectors == 2 && view[0] == 16 && view[7] == 0 && view[8] == 0
            }
            d3d11::Binding::RAW => matches!(view[0], 0 | 39) && view[7] / 4 == b.vectors,
            _ => false,
        };
        if read(0) != 1
            || handle == 0
            || serial == 0
            || req.counter
            || view[2] != 5768
            || !compatible
        {
            return Err("D3D12 buffer SRV binding mismatch".into());
        }
        let (region, offset, bytes) = self.srv_region(handle, &view)?;
        if region.serial != serial
            || self.blocks[&region.block].desc.props[0] != DEFAULT
            || region.state & !GENERIC_READ != 0
            || region.state != 0
                && region.state & NON_PIXEL_SHADER_RESOURCE == 0
                && !region.promoted
        {
            return Err("stale D3D12 buffer SRV or incompatible heap or state".into());
        }
        self.storage_range(
            b.number,
            Reference { handle, serial },
            region,
            offset,
            bytes,
            limits,
        )
    }

    fn resolve_view(
        &self,
        req: &BufferRequest,
        limits: BufferLimits,
        ranges: &mut Vec<StorageRange>,
    ) -> Result<()> {
        if req.binding.number < d3d11::SAMPLER_BASE {
            ranges.push(self.srv_range(req, limits)?);
            return Ok(());
        }
        let mut fields = [0; 8];
        for (word, src) in fields.iter_mut().zip(req.encoded.as_chunks::<8>().0) {
            *word = u64::from_le_bytes(*src);
        }
        let [tag, handle, serial, offset, bytes, counter, generation, at] = fields;
        let b = req.binding;
        let base = d3d11::STAGE_SLOTS;
        if b.layers == d3d11::Binding::FLOAT_BUFFER {
            let width = match (b.vectors, tag) {
                (1, FLOAT_UAV) => 4,
                (2, FLOAT_PAIR_UAV) => 8,
                _ => return Err("D3D12 float buffer UAV mismatch".into()),
            };
            if b.number != base
                || req.counter
                || counter != 0
                || generation != 0
                || at != 0
                || !offset.is_multiple_of(width)
                || !bytes.is_multiple_of(width)
            {
                return Err("D3D12 float buffer UAV mismatch".into());
            }
            ranges.push(self.writable_range(
                b.number,
                Reference { handle, serial },
                offset,
                bytes,
                limits,
            )?);
            return Ok(());
        }
        if !(base..base + 8).contains(&b.number)
            || b.layers != d3d11::Binding::RAW
            || b.vectors > 512
            || req.counter != (counter != 0)
        {
            return Err("D3D12 buffer UAV binding mismatch".into());
        }
        let stride = b.vectors * 4;
        let width = u64::from(stride.max(4));
        if tag != BUFFER_UAV | (u64::from(stride) << 32)
            || !offset.is_multiple_of(if stride == 0 { 16 } else { width })
            || !bytes.is_multiple_of(width)
        {
            return Err("D3D12 UAV stride or element mismatch".into());
        }
        ranges.push(self.writable_range(
            b.number,
            Reference { handle, serial },
            offset,
            bytes,
            limits,
        )?);
        if req.counter {
            if stride == 0 || !at.is_multiple_of(COUNTER_ALIGNMENT) {
                return Err("D3D12 counter requires aligned structured UAV".into());
            }
            ranges.push(self.writable_range(
                b.number + 8,
                Reference {
                    handle: counter,
                    serial: generation,
                },
                at,
                4,
                limits,
            )?);
        } else if generation != 0 || at != 0 {
            return Err("unexpected D3D12 UAV counter metadata".into());
        }
        Ok(())
    }

    #[cfg(test)]
    pub(in crate::win::d3d12) fn resolve_buffer_uavs(
        &mut self,
        views: &[BufferRequest],
        limits: BufferLimits,
    ) -> Result<Vec<StorageRange>> {
        let mut ranges = Vec::new();
        self.resolve_into(views, limits, &mut ranges)?;
        Ok(ranges)
    }

    pub(in crate::win::d3d12) fn resolve_into(
        &mut self,
        views: &[BufferRequest],
        limits: BufferLimits,
        ranges: &mut Vec<StorageRange>,
    ) -> Result<()> {
        if !limits.alignment.is_power_of_two() || !(1..=8).contains(&views.len()) {
            return Err("invalid D3D12 storage limits or view count".into());
        }
        ranges.clear();
        ranges.reserve(views.len() * 2);
        for req in views {
            self.resolve_view(req, limits, ranges)?;
        }
        if ranges.len() > limits.slots {
            return Err("too many D3D12 storage buffers including counters".into());
        }
        for (i, next) in ranges.iter().enumerate() {
            if ranges[..i].iter().any(|prev| {
                // A buffer has one state even when its read and write ranges are disjoint.
                prev.binding == next.binding
                    || prev.reference.handle == next.reference.handle
                        && prev.read_only() != next.read_only()
                    || (!prev.read_only() || !next.read_only())
                        && prev.heap == next.heap
                        && prev.start < next.start + next.bytes
                        && next.start < prev.start + prev.bytes
            }) {
                return Err("duplicate or conflicting D3D12 storage buffer views".into());
            }
        }
        // Commit access only after the entire batch has passed. Index checks use heap-relative offsets.
        for range in ranges {
            if range.read_only() {
                self.access(
                    range.reference,
                    NON_PIXEL_SHADER_RESOURCE,
                    NON_PIXEL_SHADER_RESOURCE,
                    false,
                )?;
            } else {
                let (_, region) = self.access(range.reference, 8, 8, false)?;
                region.checks.write(range.start, range.bytes, None);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
fn request(m: &Memory, base: u32, counter: u64) -> Result<BufferRequest> {
    Ok(BufferRequest {
        binding: d3d11::Binding {
            number: 160 + base,
            layers: d3d11::Binding::RAW,
            vectors: 2,
        },
        counter: counter != 0,
        encoded: m.buffer_uav(
            1,
            counter,
            [
                0,
                1,
                8 * base,
                0,
                8,
                8,
                if counter == 0 { 0 } else { 4096 },
                0,
                0,
                0,
            ],
        )?,
    })
}

#[cfg(test)]
const LIMITS: BufferLimits = BufferLimits {
    alignment: 64,
    bytes: 8192,
    slots: 5,
};

#[test]
fn checks_all_uavs_before_state_changes_and_rejects_aliases() -> Result<()> {
    let mut m = Memory::uav_fixture();
    let a = request(&m, 0, 0)?;
    let b = request(&m, 1, 2)?;
    let c = request(&m, 2, 2)?;
    let mut overlap = request(&m, 3, 0)?;
    overlap.encoded[24..32].copy_from_slice(&0u64.to_le_bytes());
    for batch in [&[a, a][..], &[a, overlap], &[a, b, c], &[]] {
        assert!(m.resolve_buffer_uavs(batch, LIMITS).is_err());
    }
    for limits in [
        BufferLimits { slots: 2, ..LIMITS },
        BufferLimits {
            bytes: 63,
            ..LIMITS
        },
        BufferLimits {
            alignment: 128,
            ..LIMITS
        },
        BufferLimits {
            alignment: 0,
            ..LIMITS
        },
    ] {
        assert!(m.resolve_buffer_uavs(&[a, b], limits).is_err());
    }
    for i in [0, 4, 8, 16, 24, 32, 40, 48, 56] {
        let mut bad = b;
        bad.encoded[i] ^= 1;
        assert!(m.resolve_buffer_uavs(&[a, bad], LIMITS).is_err());
    }
    for id in [1, 2] {
        let region = m.regions.get_mut(&id).unwrap();
        region.serial += 1;
        assert!(m.resolve_buffer_uavs(&[a, b], LIMITS).is_err());
        let region = m.regions.get_mut(&id).unwrap();
        region.serial -= 1;
        region.state = COPY_DEST;
        assert!(m.resolve_buffer_uavs(&[a, b], LIMITS).is_err());
        m.regions.get_mut(&id).unwrap().state = 0;
    }
    assert!(m.touched.is_empty());
    m.regions.get_mut(&1).unwrap().offset = ALIGN;
    m.blocks.get_mut(&1).unwrap().desc.size = 2 * ALIGN;
    let ranges = m.resolve_buffer_uavs(&[a, b], LIMITS)?;
    assert_eq!(ranges.len(), 3);
    assert_eq!(
        (ranges[1].binding, ranges[1].start, ranges[1].bytes),
        (161, ALIGN + 64, 64)
    );
    assert_eq!(
        (ranges[2].binding, ranges[2].start, ranges[2].bytes),
        (169, 4096, 4)
    );
    assert_eq!(m.touched, [1, 2]);
    assert!(
        m.regions
            .values()
            .filter(|r| r.touched)
            .all(|r| r.state == 8)
    );
    m.resolve_buffer_uavs(&[a, b], LIMITS)?;
    assert_eq!(m.touched, [1, 2]);
    m.decay();
    assert!(m.touched.is_empty());
    assert!(m.regions[&1].state == 0 && m.regions[&2].state == 0);
    Ok(())
}

#[cfg(test)]
mod srv;

#[cfg(all(feature = "ssbo-dxil", feature = "guarded-dxil"))]
#[test]
fn float_buffer_view_keeps_typed_identity_and_offset() -> Result<()> {
    let mut m = Memory::uav_fixture();
    let desc = [41, 1, 64, 0, 512, 0, 0, 0, 0, 0];
    let view = BufferRequest {
        binding: d3d11::Binding {
            number: 160,
            vectors: 1,
            layers: d3d11::Binding::FLOAT_BUFFER,
        },
        counter: false,
        encoded: m.buffer_uav(1, 0, desc)?,
    };
    assert!(m.buffer_uav(1, 2, desc).is_err());
    let range = m.resolve_buffer_uavs(&[view], LIMITS)?;
    assert_eq!((range[0].start, range[0].bytes), (256, 2048));
    let mut bad = view;
    bad.binding.layers = d3d11::Binding::RAW;
    assert!(m.resolve_buffer_uavs(&[bad], LIMITS).is_err());
    for i in [0, 16, 24, 32, 40, 48, 56] {
        let mut bad = view;
        bad.encoded[i] ^= 1;
        assert!(m.resolve_buffer_uavs(&[bad], LIMITS).is_err());
    }
    m.regions.get_mut(&1).unwrap().state = 0x400;
    assert!(m.resolve_buffer_uavs(&[view], LIMITS).is_err());
    Ok(())
}
