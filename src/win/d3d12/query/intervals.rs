use super::*;

unsafe extern "C" {
    fn black_query_read12(
        gpu: *mut c_void,
        pool: *mut c_void,
        first: u32,
        count: u32,
        values: *mut u64,
    ) -> i32;
    fn black_heap_immediate12(
        gpu: *mut c_void,
        heap: *mut c_void,
        offset: u64,
        data: *const u8,
        size: u32,
        mode: u32,
    ) -> i32;
}

// Prefix sums keep both memory and work linear even for deeply nested queries.
// The scratch pool is owned by the results, so replays and heap release can
// replace individual slots without invalidating another heap's intervals.
pub(super) struct Series {
    pub(super) gpu: *mut c_void,
    pub(super) raw: *mut c_void,
    prefix: RefCell<Prefix>,
}

struct Prefix {
    samples: Vec<u64>,
    visible: Vec<u32>,
}

impl Prefix {
    fn accumulate(&mut self, first: usize) {
        for i in first + 1..self.samples.len() {
            // Imprecise counters can return any nonzero value. Even if their
            // sum wraps to zero, the logical binary query is still visible.
            self.visible
                .push(self.visible[i - 1] + u32::from(self.samples[i] != 0));
            self.samples[i] = self.samples[i].wrapping_add(self.samples[i - 1]);
        }
    }

    fn value(&self, first: usize, end: usize, binary: bool) -> u64 {
        if binary {
            u64::from(self.visible[first] != self.visible[end])
        } else {
            self.samples[end].wrapping_sub(self.samples[first])
        }
    }
}

impl Drop for Series {
    fn drop(&mut self) {
        unsafe { black_query_release12(self.gpu, self.raw) };
    }
}

pub(super) struct Run {
    pub(super) series: Rc<Series>,
    pub(super) active: BTreeMap<(u64, u32), u32>,
    pub(super) next: u32,
    pub(super) precise: u32,
    pub(super) open: bool,
}

impl Run {
    pub(super) fn new(gpu: *mut c_void, count: u32, op: &Operation) -> Result<Self> {
        let mut raw = std::ptr::null_mut();
        vk(
            unsafe { black_query_pool12(gpu, 0, count, &mut raw) },
            "create occlusion intervals",
        )?;
        Ok(Self {
            series: Rc::new(Series {
                gpu,
                raw,
                prefix: RefCell::new(Prefix {
                    samples: vec![0],
                    visible: vec![0],
                }),
            }),
            active: BTreeMap::from([((op.serial, op.first), 0)]),
            next: 0,
            open: false,
            precise: u32::from(!op.binary),
        })
    }

    pub(super) fn pause(&mut self) -> Result<()> {
        if !self.open {
            return Ok(());
        }
        self.open = false;
        let s = &self.series;
        vk(
            unsafe { black_query_end12(s.gpu, s.raw, self.next - 1) },
            "EndQuery interval",
        )
    }
}

pub(super) struct Interval {
    pub(super) series: Rc<Series>,
    pub(super) start: u32,
    pub(super) end: u32,
}

impl Interval {
    fn value(&self, binary: bool) -> Result<u64> {
        if self.start == self.end {
            return Ok(0);
        }
        let s = &self.series;
        let mut prefix = s.prefix.borrow_mut();
        let first = prefix.samples.len() - 1;
        let end = self.end as usize;
        if end > first {
            prefix.samples.resize(end + 1, 0);
            let rc = unsafe {
                black_query_read12(
                    s.gpu,
                    s.raw,
                    first as u32,
                    (end - first) as u32,
                    prefix.samples[first + 1..].as_mut_ptr(),
                )
            };
            if rc != 0 {
                prefix.samples.truncate(first + 1);
                vk(rc, "read occlusion intervals")?;
            }
            prefix.accumulate(first);
        }
        Ok(prefix.value(self.start as usize, end, binary))
    }
}

impl Pool {
    pub(super) fn resolve(&self, op: &Operation, heap: *mut c_void, base: u64) -> Result<()> {
        let end = op.first + op.count;
        let mut first = op.first;
        while first < end {
            let offset = base + u64::from(first - op.first) * 8;
            if self.ranges.contains_key(&first) {
                let mut values = [0u64; 256];
                let mut n = 0;
                while n < values.len() && first < end {
                    let Some(range) = self.ranges.get(&first) else {
                        break;
                    };
                    values[n] = range.value(op.binary)?;
                    first += 1;
                    n += 1;
                }
                vk(
                    unsafe {
                        black_heap_immediate12(
                            self.gpu,
                            heap,
                            offset,
                            values.as_ptr().cast(),
                            n as u32 * 8,
                            0,
                        )
                    },
                    "resolve occlusion intervals",
                )?;
            } else {
                let next = self
                    .ranges
                    .range(first..end)
                    .next()
                    .map_or(end, |(&index, _)| index);
                let rc = unsafe {
                    black_query_resolve12(
                        self.gpu,
                        self.raw,
                        first,
                        next - first,
                        i32::from(op.binary),
                        heap,
                        offset,
                    )
                };
                if rc == 1 {
                    return Err("D3D12 ResolveQueryData before EndQuery".into());
                }
                vk(rc, "ResolveQueryData")?;
                first = next;
            }
        }
        Ok(())
    }
}

#[test]
fn binary_intervals_survive_wrapped_samples_and_partial_resolves() {
    let mut sums = Prefix {
        samples: vec![0, u64::MAX, 1],
        visible: vec![0],
    };
    sums.accumulate(0);
    assert_eq!(sums.value(0, 2, true), 1);
    sums.samples.extend([0, 1152, 1152]);
    sums.accumulate(2);
    assert_eq!(sums.value(2, 3, true), 0);
    assert_eq!(sums.value(2, 5, true), 1);
    assert_eq!(sums.value(3, 5, false), 2304);
    assert_eq!(sums.value(4, 5, false), 1152);
}
