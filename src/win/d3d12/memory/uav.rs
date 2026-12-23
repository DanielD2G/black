use super::*;
#[cfg(any(test, feature = "ssbo-dxil"))]
pub(super) mod resolve;

const BUFFER_UAV: u64 = 5;
const FLOAT_UAV: u64 = 6;
const FLOAT_PAIR_UAV: u64 = 7;
const TYPED_UAV: u64 = 8;
const COUNTER_ALIGNMENT: u64 = 4096;

impl Memory {
    fn writable_buffer(&self, handle: u64) -> Result<&Region> {
        self.regions
            .get(&handle)
            .filter(|r| r.desc[12] == 4 && self.blocks[&r.block].desc.props[0] == DEFAULT)
            .ok_or_else(|| "D3D12 UAV requires a DEFAULT buffer allowing unordered access".into())
    }

    pub(in crate::win::d3d12) fn buffer_uav(
        &self,
        handle: u64,
        counter: u64,
        desc: [u32; 10],
    ) -> Result<[u8; 64]> {
        let [
            format,
            dimension,
            lo,
            hi,
            count,
            stride,
            counter_lo,
            counter_hi,
            flags,
            _,
        ] = desc;
        let width = match (dimension, format, stride, flags) {
            (1, format, 0, 0) if counter == 0 => u64::from(
                layout::buffer_element_size(format).ok_or("invalid typed D3D12 UAV format")?,
            ),
            (1, 39, 0, 1) if lo.is_multiple_of(4) && counter == 0 => 4,
            (1, 0, 4..=2048, 0) if stride.is_multiple_of(4) => u64::from(stride),
            _ => {
                return Err(format!(
                    "unsupported D3D12 buffer UAV format={format} dimension={dimension} stride={stride} flags={flags}"
                ));
            }
        };
        let data = self.writable_buffer(handle)?;
        let first = u64::from(lo) | u64::from(hi) << 32;
        let offset = first
            .checked_mul(width)
            .ok_or("D3D12 buffer UAV offset overflow")?;
        let bytes = u64::from(count) * width;
        if !data.range(offset, bytes) {
            return Err("D3D12 buffer UAV outside resource".into());
        }
        let counter_offset = u64::from(counter_lo) | u64::from(counter_hi) << 32;
        let counter_serial = if counter == 0 {
            if counter_offset != 0 {
                return Err("D3D12 UAV counter offset without resource".into());
            }
            0
        } else {
            let storage = self.writable_buffer(counter)?;
            if !counter_offset.is_multiple_of(COUNTER_ALIGNMENT)
                || !storage.range(counter_offset, 4)
                || handle == counter
                    && counter_offset < offset + bytes
                    && offset < counter_offset + 4
            {
                return Err("invalid or overlapping D3D12 buffer UAV counter".into());
            }
            storage.serial
        };
        // Descriptor creation does not require UAV state. Keep both generations and
        // resource-relative byte ranges distinct from the executable texture tag.
        let fields = [
            if format == 16 {
                FLOAT_PAIR_UAV
            } else if format == 41 {
                FLOAT_UAV
            } else if format != 0 && format != 39 {
                TYPED_UAV | u64::from(format) << 32
            } else {
                BUFFER_UAV | u64::from(stride) << 32
            },
            handle,
            data.serial,
            offset,
            bytes,
            counter,
            counter_serial,
            counter_offset,
        ];
        let mut encoded = [0; 64];
        for (dst, word) in encoded.as_chunks_mut::<8>().0.iter_mut().zip(fields) {
            *dst = word.to_le_bytes();
        }
        Ok(encoded)
    }

    #[cfg(test)]
    pub(in crate::win::d3d12) fn uav_fixture() -> Self {
        let mut memory = Self::default();
        for (id, kind, flags, len) in [
            (1, DEFAULT, 4, 8192),
            (2, DEFAULT, 4, 4100),
            (3, DEFAULT, 0, 8192),
            (4, UPLOAD, 0, 8192),
            (5, READBACK, 0, 8192),
        ] {
            let mut desc = [0; 13];
            desc[0] = 1;
            desc[4] = len as u32;
            desc[12] = flags;
            memory.blocks.insert(
                id,
                Block {
                    desc: Description::committed(len, [kind, 0, 0, 1, 1], 0).unwrap(),
                    raw: std::ptr::null_mut(),
                    gpu: id * ALIGN,
                    guest: 0,
                    refs: 1,
                    children: 1,
                    dirty: Default::default(),
                },
            );
            memory.regions.insert(
                id,
                Region {
                    block: id,
                    offset: 0,
                    len,
                    desc,
                    refs: 1,
                    maps: 0,
                    serial: (id << 32) | 7,
                    state: initial_state(kind, flags, 0).unwrap(),
                    promoted: false,
                    touched: false,
                    checks: input::Checks::default(),
                },
            );
        }
        memory
    }
}

#[test]
fn buffer_uav_uses_resource_bounds_and_rejects_invalid_access() -> Result<()> {
    let mut m = Memory::uav_fixture();
    let raw = [39, 1, 4, 0, 2044, 0, 0, 0, 1, u32::MAX];
    let view = m.buffer_uav(1, 0, raw)?;
    let fields = view
        .as_chunks::<8>()
        .0
        .iter()
        .copied()
        .map(u64::from_le_bytes)
        .collect::<Vec<_>>();
    assert_eq!(fields, [5, 1, 0x100000007, 16, 8176, 0, 0, 0]);
    for (index, value) in [
        (0, 41),
        (1, 4),
        (2, 1),
        (2, 8),
        (3, 1),
        (3, u32::MAX),
        (4, 0),
        (4, 2045),
        (5, 4),
        (6, 4096),
        (7, 1),
        (8, 0),
        (8, 2),
    ] {
        let mut bad = raw;
        bad[index] = value;
        assert!(m.buffer_uav(1, 0, bad).is_err());
    }
    assert!(m.buffer_uav(1, 2, raw).is_err());
    let structured = [0, 1, 2, 0, 3, 96, 4096, 0, 0, 7];
    for invalid in [3, 4, 5, 6] {
        assert!(m.buffer_uav(invalid, 2, structured).is_err());
        assert!(m.buffer_uav(1, invalid, structured).is_err());
    }
    assert!(m.buffer_uav(1, 0, structured).is_err());
    let encoded = m.buffer_uav(1, 2, structured)?;
    for (index, value) in [
        (0, 39),
        (2, u32::MAX),
        (4, u32::MAX),
        (5, 0),
        (5, 3),
        (5, 6),
        (5, 2052),
        (6, 4),
        (6, 8192),
        (7, 1),
        (8, 1),
    ] {
        let mut bad = structured;
        bad[index] = value;
        assert!(m.buffer_uav(1, 2, bad).is_err());
    }
    m.regions.get_mut(&2).unwrap().serial += 1;
    assert_ne!(encoded, m.buffer_uav(1, 2, structured)?);
    m.regions.get_mut(&2).unwrap().len -= 1;
    assert!(m.buffer_uav(1, 2, structured).is_err());
    m.regions.remove(&2);
    assert!(m.buffer_uav(1, 2, structured).is_err());
    Ok(())
}

#[test]
fn buffer_uav_same_resource_needs_disjoint_counter() -> Result<()> {
    let m = Memory::uav_fixture();
    for (first, count, at, ok) in [
        (0, 2, 4096, true),
        (0, 3, 4096, false),
        (1, 1, 0, true),
        (0, 1, 0, false),
        (2, 1, 4096, false),
    ] {
        assert_eq!(
            m.buffer_uav(1, 1, [0, 1, first, 0, count, 2048, at, 0, 0, 0])
                .is_ok(),
            ok
        );
    }
    assert!(
        m.buffer_uav(1, 0, [0, 1, 0, 0, 2048, 4, 0, 0, 0, 0])
            .is_ok()
    );
    assert!(m.transition(1, 0, 8)?.is_some());
    // Upload and readback heaps keep one access, whatever compatible state is named.
    assert!(m.transition(4, 0, 0x800)?.is_none());
    assert!(m.transition(5, 0, 0x400)?.is_none());
    assert!(m.transition(4, 0, 8).is_err());
    assert!(m.transition(5, 0, 8).is_err());
    Ok(())
}

#[test]
fn typed_uav_uses_the_same_element_size_as_srv() -> Result<()> {
    let memory = Memory::uav_fixture();
    for (format, size) in [(2, 16), (16, 8), (41, 4), (42, 4), (50, 2), (64, 1)] {
        let desc = [format, 1, 1, 0, 2, 0, 0, 0, 0, 0];
        let encoded = memory.buffer_uav(1, 0, desc)?;
        let word = |i: usize| u64::from_le_bytes(encoded.as_chunks::<8>().0[i]);
        let tag = match format {
            16 => FLOAT_PAIR_UAV,
            41 => FLOAT_UAV,
            _ => TYPED_UAV | u64::from(format) << 32,
        };
        assert_eq!((word(0), word(3), word(4)), (tag, size, 2 * size));
        assert!(memory.buffer_uav(1, 2, desc).is_err());
    }
    for format in [0, 9, 27, 29, 39, 40, 55, 71, 102, u32::MAX] {
        assert!(
            memory
                .buffer_uav(1, 0, [format, 1, 0, 0, 1, 0, 0, 0, 0, 0])
                .is_err()
        );
    }
    Ok(())
}

unsafe extern "C" {
    fn black_heap_clear12(
        raw: *mut c_void,
        heap: *mut c_void,
        offset: u64,
        size: u64,
        values: *const u32,
        words: u32,
    ) -> i32;
}

#[derive(Clone, Copy)]
pub(in crate::win::d3d12) struct Fill {
    dst: Reference,
    offset: u64,
    bytes: u64,
    values: [u32; 4],
    count: u32,
}

impl Fill {
    pub(super) fn execute(self, raw: *mut c_void, memory: &mut Memory) -> Result<()> {
        let (block, region) = memory.access(self.dst, surfaces::UAV, surfaces::UAV, false)?;
        vk(
            unsafe {
                black_heap_clear12(
                    raw,
                    block.raw,
                    region.offset + self.offset,
                    self.bytes,
                    self.values.as_ptr(),
                    self.count,
                )
            },
            "clear buffer UAV",
        )
    }
}

impl Graphics {
    pub(in crate::win::d3d12) fn clear_buffer(
        &mut self,
        img: &Image,
        cpu: &Cpu,
        values: [u32; 4],
    ) -> Result<()> {
        let [gpu, host, handle] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let d = self.roots.clear_buffer_view(img, gpu, host)?;
        let wide = |i: usize| u64::from(d[i]) | u64::from(d[i + 1]) << 32;
        let dst = self.memory.reference(handle)?;
        if wide(2) != handle || wide(4) != dst.serial || !matches!(d[0], 5..=8) {
            return Err("D3D12 buffer clear descriptor mismatch".into());
        }
        let (mut pattern, mut count, width) = match (d[0], d[1]) {
            (5, stride) => (values, 1, stride.max(4)),
            (6, _) => (values, 1, 4),
            (7, _) => (values, 2, 8),
            (8, format) => {
                let width =
                    layout::buffer_element_size(format).ok_or("invalid UAV clear format")?;
                let bits = match format {
                    10..=14 | 34..=38 | 54..=59 => 16,
                    28..=32 | 49..=52 | 61..=64 => 8,
                    _ => 32,
                };
                let mut packed = [0; 4];
                for i in 0..4 {
                    let pos = (i * bits) % (8 * width as usize);
                    packed[pos / 32] |=
                        (values[pos / bits] & (u32::MAX >> (32 - bits))) << (pos % 32);
                }
                (packed, width.div_ceil(4), width)
            }
            _ => unreachable!(),
        };
        if width == 1 {
            pattern[0] *= 0x01010101;
        }
        if width == 2 {
            pattern[0] *= 0x10001;
        }
        if pattern[..count as usize].iter().all(|v| *v == pattern[0]) {
            count = 1;
        }
        let total = wide(8);
        let n = img.read64(cpu.gpr[4] + 48)? as u32;
        if n > 4096 {
            return Err("too many UAV clear rectangles".into());
        }
        let ptr = if n > 0 {
            img.read64(cpu.gpr[4] + 56)?
        } else {
            0
        };
        if n > 0 {
            img.offset(ptr, n as usize * 16)?;
        }
        for i in 0..n.max(1) {
            let (from, to) = if n == 0 {
                (0, total)
            } else {
                let [left, _, right, _] = words(img, ptr + u64::from(i) * 16)?;
                let clip =
                    |x: u32| (u64::from((x as i32).max(0) as u32) * u64::from(width)).min(total);
                (clip(left), clip(right))
            };
            if from >= to {
                continue;
            }
            let offset = wide(6) + from;
            let bytes = to - from;
            if !(offset | bytes).is_multiple_of(4)
                || !self.memory.regions[&handle].range(offset, bytes)
            {
                return Err("unaligned or invalid buffer clear range".into());
            }
            self.record(Command::Memory(Operation::Fill(Fill {
                dst,
                offset,
                bytes,
                values: pattern,
                count,
            })))?;
        }
        Ok(())
    }
}
