use super::*;

#[repr(C)]
#[derive(Copy, Clone, Eq, Ord, PartialEq, PartialOrd)]
pub(in crate::win::d3d12) struct Span {
    pub start: u32,
    pub count: u32,
    pub width: u32,
}

#[repr(C)]
struct Indices {
    span: Span,
    min: u32,
    max: u32,
}

unsafe extern "C" {
    fn black_heap_input12(
        raw: *mut c_void,
        heap: *mut c_void,
        slot: u32,
        start: u32,
        end: u32,
        indices: *const Indices,
    ) -> i32;
}

#[derive(Default)]
pub(super) struct Checks(Vec<(Span, Option<[u32; 2]>)>);

impl Checks {
    fn register(&mut self, span: Span) -> Result<()> {
        if let Err(i) = self.0.binary_search_by_key(&span, |r| r.0) {
            // Ranges past the limit stay unknown to the CPU.
            if self.0.len() < 512 {
                self.0.insert(i, (span, None));
            }
        }
        Ok(())
    }

    // Inspect only the submitted UPLOAD bytes. No DEFAULT mapping or GPU readback.
    pub(super) fn write(&mut self, start: u64, len: u64, data: Option<&[u8]>) {
        let end = start + len;
        let mut budget = 64 << 20;
        for (span, cached) in &mut self.0 {
            let left = u64::from(span.start);
            if left >= end {
                break;
            }
            let bytes = u64::from(span.count) * u64::from(span.width);
            let right = left + bytes;
            if right <= start {
                continue;
            }
            *cached = None;
            if let Some(src) = data
                && left >= start
                && right <= end
                && bytes <= budget
            {
                let slice = &src[(left - start) as usize..(right - start) as usize];
                let fold = |[lo, hi]: [u32; 2], v| [lo.min(v), hi.max(v)];
                let init = [u32::MAX, 0];
                *cached = Some(if span.width == 2 {
                    slice
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|v| u32::from(u16::from_le_bytes(*v)))
                        .fold(init, fold)
                } else {
                    slice
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|v| u32::from_le_bytes(*v))
                        .fold(init, fold)
                });
                budget -= bytes;
            }
        }
    }

    fn indices(&self, span: Span) -> Result<Indices> {
        let [min, max] = self
            .0
            .binary_search_by_key(&span, |r| r.0)
            .ok()
            .and_then(|i| self.0[i].1)
            .ok_or("unverified D3D12 DEFAULT index range")?;
        Ok(Indices { span, min, max })
    }
}

impl Memory {
    pub(in crate::win::d3d12) fn input(
        &self,
        addr: u64,
        size: u32,
        align: u32,
    ) -> Option<(Reference, u32)> {
        let (base, handle) = self.address_range(addr, size.into())?;
        let r = self.regions.get(&handle)?;
        let off = addr - base;
        if self.blocks[&r.block].desc.props[0] != DEFAULT
            || !addr.is_multiple_of(u64::from(align))
            || !r.range(off, u64::from(size))
        {
            return None;
        }
        Some((
            Reference {
                handle,
                serial: r.serial,
            },
            (r.offset + off) as u32,
        ))
    }

    pub(in crate::win::d3d12) fn request(&mut self, id: Reference, span: Span) -> Result<()> {
        let r = self
            .regions
            .get_mut(&id.handle)
            .filter(|r| r.serial == id.serial)
            .ok_or("released D3D12 index buffer")?;
        r.checks.register(span)
    }

    pub(in crate::win::d3d12) fn bind(
        &mut self,
        raw: *mut c_void,
        id: Reference,
        slot: usize,
        index: Option<Span>,
    ) -> Result<()> {
        let state = if index.is_some() { 2 } else { 1 };
        let (h, r) = self.access(id, state, state, false)?;
        let indices = index.map(|span| {
            // The GPU can fill an index buffer. An empty range tells the draw
            // to rely on robust access instead of the CPU's check.
            r.checks.indices(span).unwrap_or(Indices {
                span,
                min: 1,
                max: 0,
            })
        });
        vk(
            unsafe {
                black_heap_input12(
                    raw,
                    h.raw,
                    slot as u32,
                    r.offset as u32,
                    (r.offset + r.len) as u32,
                    indices
                        .as_ref()
                        .map_or(std::ptr::null(), std::ptr::from_ref),
                )
            },
            "DEFAULT input",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_exact_ranges_and_invalidates_overlaps() {
        let mut checks = Checks::default();
        let short = Span {
            start: 102,
            count: 3,
            width: 2,
        };
        let wide = Span {
            start: 100,
            count: 2,
            width: 4,
        };
        checks.register(short).unwrap();
        checks.register(wide).unwrap();
        checks.register(short).unwrap();
        assert_eq!(checks.0.len(), 2);
        assert!(checks.indices(short).is_err());
        checks.write(100, 8, Some(&[0, 0, 3, 0, 2, 0, 4, 0]));
        let a = checks.indices(short).unwrap();
        let b = checks.indices(wide).unwrap();
        assert_eq!((a.min, a.max), (2, 4));
        assert_eq!((b.min, b.max), (3 << 16, (4 << 16) + 2));
        checks.write(98, 4, None);
        assert!(checks.indices(wide).is_err());
        assert_eq!(checks.indices(short).unwrap().max, 4);
        checks.write(106, 2, Some(&[0, 0]));
        assert!(checks.indices(short).is_err());
        checks.write(102, 6, Some(&[1, 0, 2, 0, 5, 0]));
        assert_eq!(checks.indices(short).unwrap().max, 5);
        checks.write(102, 6, None);
        assert!(checks.indices(short).is_err());
    }
}

#[test]
fn buffer_uav_invalidates_only_overlapping_indices_after_preflight() -> Result<()> {
    let mut m = Memory::uav_fixture();
    let a = Span {
        start: 64,
        count: 2,
        width: 4,
    };
    let other = Span { start: 128, ..a };
    let c = Span { start: 4096, ..a };
    for (id, span) in [(1, a), (1, other), (2, c)] {
        m.request(m.reference(id)?, span)?;
        let checks = &mut m.regions.get_mut(&id).unwrap().checks;
        checks.write(u64::from(span.start), 8, Some(&[0; 8]));
        checks.indices(span)?;
    }
    let req = BufferRequest {
        binding: d3d11::Binding {
            number: 161,
            vectors: 2,
            layers: d3d11::Binding::RAW,
        },
        encoded: m.buffer_uav(1, 2, [0, 1, 8, 0, 8, 8, 4096, 0, 0, 0])?,
        counter: true,
    };
    let limits = BufferLimits {
        alignment: 64,
        bytes: 256,
        slots: 2,
    };
    let mut read = req;
    read.binding.number = 0;
    read.counter = false;
    let fields = [
        1,
        1,
        1 << 32,
        5768,
        8,
        8 | (8 << 32),
        0,
        m.regions[&1].serial,
    ];
    for (dst, word) in read.encoded.as_chunks_mut::<8>().0.iter_mut().zip(fields) {
        *dst = word.to_le_bytes();
    }
    m.resolve_buffer_uavs(&[read], limits)?;
    m.regions[&1].checks.indices(a)?;
    m.decay();
    assert!(m.resolve_buffer_uavs(&[req, req], limits).is_err());
    m.regions[&1].checks.indices(a)?;
    m.regions[&2].checks.indices(c)?;
    m.resolve_buffer_uavs(&[req], limits)?;
    assert!(m.regions[&1].checks.indices(a).is_err());
    assert!(m.regions[&2].checks.indices(c).is_err());
    m.regions[&1].checks.indices(other)?;
    Ok(())
}
