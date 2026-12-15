use super::*;
#[cfg(any(test, feature = "ssbo-dxil"))]
pub(super) mod resolve;

const BUFFER_UAV: u64 = 5;
const FLOAT_UAV: u64 = 6;
const FLOAT_PAIR_UAV: u64 = 7;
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
            (1, 16, 0, 0)
                if cfg!(all(
                    feature = "ssbo-dxil",
                    feature = "guarded-dxil",
                    feature = "wave-dxil"
                )) && counter == 0 =>
            {
                8
            }
            (1, 41, 0, 0)
                if cfg!(all(feature = "ssbo-dxil", feature = "guarded-dxil")) && counter == 0 =>
            {
                4
            }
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
                    dirty: None,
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
    assert!(m.transition(1, 0, 8).is_ok());
    assert!(m.transition(3, 0, 8).is_err());
    assert!(m.transition(4, 0, 8).is_err());
    Ok(())
}
