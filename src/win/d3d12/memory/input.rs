use super::*;

#[repr(C)]
#[derive(Copy, Clone, Eq, Ord, PartialEq, PartialOrd)]
pub(in crate::win::d3d12) struct Span {
    pub start: u32,
    pub count: u32,
    pub width: u32,
}

impl Span {
    // Recorded input views stay relative to the resource. A later alias
    // may have moved its bytes inside the Vulkan buffer.
    fn in_heap(mut self, offset: u64) -> Self {
        self.start += offset as u32;
        self
    }
}

#[repr(C)]
struct Indices {
    span: Span,
    values: Values,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
struct Values {
    min: u32,
    max: u32,
    // The highest one that does not cut a strip.
    strip: u32,
}

impl Values {
    fn new(indices: impl Iterator<Item = u32> + Clone, cut: u32) -> Self {
        let fold = |[lo, hi]: [u32; 2], v| [lo.min(v), hi.max(v)];
        let [min, max] = indices.clone().fold([u32::MAX, 0], fold);
        let strip = if max == cut {
            indices.filter(|&v| v != cut).max().unwrap_or(0)
        } else {
            max
        };
        Self { min, max, strip }
    }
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
pub(super) struct Checks(Vec<(Span, Option<Values>)>);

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

    // When a binding grows to the left the bytes move with their indices.
    pub(super) fn shift(&mut self, delta: u64) {
        for (span, _) in &mut self.0 {
            *span = span.in_heap(delta);
        }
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
                *cached = Some(if span.width == 2 {
                    let words = slice.as_chunks::<2>().0.iter();
                    Values::new(words.map(|v| u16::from_le_bytes(*v).into()), 0xffff)
                } else {
                    let words = slice.as_chunks::<4>().0.iter();
                    Values::new(words.map(|v| u32::from_le_bytes(*v)), u32::MAX)
                });
                budget -= bytes;
            }
        }
    }

    /// What the CPU has seen of these indices.
    fn indices(&self, span: Span) -> Option<Values> {
        let at = self.0.binary_search_by_key(&span, |r| r.0).ok()?;
        self.0[at].1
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
            off as u32,
        ))
    }

    pub(in crate::win::d3d12) fn request(&mut self, id: Reference, span: Span) -> Result<()> {
        let r = self
            .regions
            .get_mut(&id.handle)
            .filter(|r| r.serial == id.serial)
            .ok_or("released D3D12 index buffer")?;
        r.checks.register(span.in_heap(r.offset))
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
        let indices = index.map(|span| Indices {
            span,
            // The GPU can fill an index buffer. An empty range tells the draw
            // to rely on robust access instead of the CPU's check.
            values: r.checks.indices(span.in_heap(r.offset)).unwrap_or(Values {
                min: 1,
                max: 0,
                strip: 0,
            }),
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
    fn growing_a_binding_moves_pending_and_known_index_ranges() {
        let mut checks = Checks::default();
        let span = Span {
            start: 32,
            count: 2,
            width: 2,
        };
        checks.register(span).unwrap();
        checks.shift(ALIGN);
        let moved = span.in_heap(ALIGN);
        checks.write(moved.start.into(), 4, Some(&[2, 0, 5, 0]));
        assert_eq!(checks.indices(moved).unwrap().max, 5);
        checks.shift(ALIGN);
        assert_eq!(checks.indices(moved), None);
        assert_eq!(checks.indices(moved.in_heap(ALIGN)).unwrap().min, 2);
    }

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
        assert!(checks.indices(short).is_none());
        checks.write(100, 8, Some(&[0, 0, 3, 0, 2, 0, 4, 0]));
        let a = checks.indices(short).unwrap();
        let b = checks.indices(wide).unwrap();
        assert_eq!((a.min, a.max), (2, 4));
        assert_eq!((b.min, b.max), (3 << 16, (4 << 16) + 2));
        checks.write(98, 4, None);
        assert!(checks.indices(wide).is_none());
        assert_eq!(checks.indices(short).unwrap().max, 4);
        checks.write(106, 2, Some(&[0, 0]));
        assert!(checks.indices(short).is_none());
        checks.write(102, 6, Some(&[1, 0, 2, 0, 5, 0]));
        assert_eq!(checks.indices(short).unwrap().max, 5);
        checks.write(102, 6, None);
        assert!(checks.indices(short).is_none());
    }

    #[test]
    fn leaves_the_cuts_out_of_the_highest_index_of_a_strip() {
        let values = |v: &[u32], cut| {
            let Values { min, max, strip } = Values::new(v.iter().copied(), cut);
            (min, max, strip)
        };
        assert_eq!(values(&[3, 0xffff, 7], 0xffff), (3, 0xffff, 7));
        assert_eq!(values(&[3, 0xffff, 7], u32::MAX), (3, 0xffff, 0xffff));
        assert_eq!(values(&[u32::MAX; 2], u32::MAX), (u32::MAX, u32::MAX, 0));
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
        assert!(checks.indices(span).is_some());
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
    assert!(m.regions[&1].checks.indices(a).is_some());
    m.decay();
    assert!(m.resolve_buffer_uavs(&[req, req], limits).is_err());
    assert!(m.regions[&1].checks.indices(a).is_some());
    assert!(m.regions[&2].checks.indices(c).is_some());
    m.resolve_buffer_uavs(&[req], limits)?;
    assert!(m.regions[&1].checks.indices(a).is_none());
    assert!(m.regions[&2].checks.indices(c).is_none());
    assert!(m.regions[&1].checks.indices(other).is_some());
    Ok(())
}
