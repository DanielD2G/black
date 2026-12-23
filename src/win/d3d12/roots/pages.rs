use super::*;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

// Values stay in guest memory. Each summary bit skips 64 uninitialized
// descriptors. Bits only transition to initialized during the heap lifetime.
pub(in crate::win::d3d12) struct Written {
    bits: Box<[AtomicU64]>,
    summary: Box<[AtomicU64]>,
    // Writers count after the data is in place. A reader that meets a write
    // halfway sees a new count next time.
    counts: Box<[AtomicU32]>,
    // Those that began. Both are equal while nobody writes to the group.
    begun: Box<[AtomicU32]>,
    // One count for each summary word, raised after those of its groups.
    blocks: Box<[AtomicU32]>,
    version: AtomicU64,
}

/// The counts a reader met on its last look.
#[derive(Default)]
pub(in crate::win::d3d12) struct Seen {
    blocks: Vec<u32>,
    groups: Vec<u32>,
}

fn counts(len: u32) -> Box<[AtomicU32]> {
    (0..len.div_ceil(64)).map(|_| AtomicU32::new(0)).collect()
}
fn words(len: u32) -> Box<[AtomicU64]> {
    (0..len.div_ceil(64)).map(|_| AtomicU64::new(0)).collect()
}
fn mask(first: u32, end: u32) -> u64 {
    (u64::MAX << (first % 64)) & (u64::MAX >> (63 - ((end - 1) % 64)))
}
fn set_bits(bits: &[AtomicU64], first: u32, end: u32) -> impl Iterator<Item = u32> + '_ {
    (first / 64..end.div_ceil(64)).flat_map(move |word| {
        let base = word * 64;
        let mut pending =
            bits[word as usize].load(Ordering::Acquire) & mask(first.max(base), end.min(base + 64));
        std::iter::from_fn(move || {
            if pending == 0 {
                return None;
            }
            let bit = pending.trailing_zeros();
            pending &= pending - 1;
            Some(base + bit)
        })
    })
}

impl Written {
    pub(super) fn new(count: u32) -> Self {
        Self {
            bits: words(count),
            summary: words(count.div_ceil(64)),
            counts: counts(count),
            begun: counts(count),
            blocks: counts(count.div_ceil(64)),
            version: AtomicU64::new(0),
        }
    }
    /// Announces a write, for those who read before the program is done.
    fn begin(&self, first: u32, end: u32) {
        for count in &self.begun[(first / 64) as usize..end.div_ceil(64) as usize] {
            count.fetch_add(1, Ordering::Relaxed);
        }
        std::sync::atomic::fence(Ordering::Release);
    }
    fn insert(&self, first: u32, end: u32) {
        for index in first / 64..end.div_ceil(64) {
            let base = index * 64;
            let new = mask(first.max(base), end.min(base + 64));
            let word = &self.bits[index as usize];
            if word.load(Ordering::Relaxed) & new != new {
                word.fetch_or(new, Ordering::Release);
            }
            let summary = &self.summary[(index / 64) as usize];
            let bit = 1 << (index % 64);
            if summary.load(Ordering::Relaxed) & bit == 0 {
                summary.fetch_or(bit, Ordering::Release);
            }
            self.counts[index as usize].fetch_add(1, Ordering::Release);
        }
        for block in first / 4096..end.div_ceil(4096) {
            self.blocks[block as usize].fetch_add(1, Ordering::Release);
        }
        self.version.fetch_add(1, Ordering::Release);
    }
    fn holds(&self, first: u32, end: u32) -> bool {
        (first / 64..end.div_ceil(64)).all(|index| {
            let base = index * 64;
            let want = mask(first.max(base), end.min(base + 64));
            self.bits[index as usize].load(Ordering::Acquire) & want == want
        })
    }
    pub(in crate::win::d3d12) fn version(&self) -> u64 {
        self.version.load(Ordering::Acquire)
    }
    /// Visits every group written since `seen`: its first index, then one bit
    /// for each initialized descriptor.
    pub(in crate::win::d3d12) fn changed(&self, seen: &mut Seen, mut visit: impl FnMut(u32, u64)) {
        self.visit(seen, |first, bits| {
            visit(first, bits);
            true
        });
    }
    /// Copies a group while the program may still write to the heap. Returns
    /// false if someone did meanwhile.
    pub(in crate::win::d3d12) fn read(&self, first: u32, from: &[u8], to: &mut [u8]) -> bool {
        let group = first as usize / 64;
        let count = self.counts[group].load(Ordering::Acquire);
        if self.begun[group].load(Ordering::Relaxed) != count {
            return false;
        }
        // SAFETY: both have this length. Bytes that change meanwhile are not used.
        unsafe {
            std::ptr::copy_nonoverlapping(from.as_ptr(), to.as_mut_ptr(), from.len().min(to.len()))
        };
        std::sync::atomic::fence(Ordering::Acquire);
        self.begun[group].load(Ordering::Relaxed) == count
    }
    /// Like `changed`, but a group for which `visit` returns false comes again.
    pub(in crate::win::d3d12) fn visit(
        &self,
        seen: &mut Seen,
        mut visit: impl FnMut(u32, u64) -> bool,
    ) {
        seen.blocks.resize(self.blocks.len(), 0);
        seen.groups.resize(self.counts.len(), 0);
        for (block, last) in seen.blocks.iter_mut().enumerate() {
            let count = self.blocks[block].load(Ordering::Acquire);
            let count_before = std::mem::replace(last, count);
            if count_before == count {
                continue;
            }
            let first = 64 * block as u32;
            for word in set_bits(&self.summary, first, first + 64) {
                let count = self.counts[word as usize].load(Ordering::Acquire);
                if seen.groups[word as usize] != count {
                    let bits = self.bits[word as usize].load(Ordering::Acquire);
                    if visit(64 * word, bits) {
                        seen.groups[word as usize] = count;
                    } else {
                        *last = count_before;
                    }
                }
            }
        }
    }
    pub(super) fn indices(&self, first: u32, count: u32) -> impl Iterator<Item = u32> {
        let end = first + count;
        set_bits(&self.summary, first / 64, end.div_ceil(64))
            .flat_map(move |word| {
                set_bits(&self.bits, first.max(64 * word), end.min(64 * word + 64))
            })
            .map(move |index| index - first)
    }
}

// Pinned by native callers, including recording threads which do not own
// the device. Heap creation and release revoke the previous directory.
pub(in crate::win::d3d12) struct Copies {
    device: u64,
    live: AtomicBool,
    heaps: Vec<(ShaderHeap, Option<Arc<Written>>)>,
}
impl Copies {
    fn lookup(&self, addr: u64, n: u32, kind: u32) -> Option<&(ShaderHeap, Option<Arc<Written>>)> {
        let i = self
            .heaps
            .partition_point(|(heap, _)| heap.base <= addr)
            .checked_sub(1)?;
        let item = &self.heaps[i];
        (item.0.kind == kind && item.0.range(addr, n)).then_some(item)
    }

    pub(in crate::win::d3d12) fn copy(&self, cpu: &Cpu) -> Option<()> {
        if cpu.gpr[1] != self.device || !self.live.load(Ordering::Acquire) {
            return None;
        }
        let n = cpu.gpr[2] as u32;
        if n == 0 {
            return Some(());
        }
        let addr = cpu.gpr[4].checked_add(40)?;
        let kind = unsafe { cpu.fast.read(addr, 8)?.cast::<u64>().read_unaligned() } as u32;
        let (to, from) = (cpu.gpr[8], cpu.gpr[9]);
        let (heap, written) = self.lookup(to, n, kind)?;
        if self.lookup(from, n, kind)?.0.visible {
            return None;
        }
        let bytes = n as usize * STRIDE as usize;
        let src = cpu.fast.read(from, bytes)?;
        let dst = cpu.fast.write(to, bytes)?;
        // Both spans are checked against the pinned guest page/permission
        // tables. Just as on the dispatcher, CPU-only ranges may overlap.
        unsafe { store(src, dst, bytes, heap, written.as_deref(), to) };
        Some(())
    }

    /// Copies between lists of ranges, if nothing about them is unusual.
    pub(in crate::win::d3d12) fn copy_ranges(&self, cpu: &Cpu) -> Option<()> {
        const RANGES: usize = 16;
        if cpu.gpr[1] != self.device
            || !self.live.load(Ordering::Acquire)
            || !crate::trial::on(crate::trial::QUICK)
        {
            return None;
        }
        let quad = |addr| Some(unsafe { cpu.fast.read(addr, 8)?.cast::<u64>().read_unaligned() });
        let word = |addr| Some(unsafe { cpu.fast.read(addr, 4)?.cast::<u32>().read_unaligned() });
        let argument = |i: u64| quad(cpu.gpr[4].checked_add(8 * i)?);
        let kind = argument(8)? as u32;
        let lists = [
            (cpu.gpr[2] as u32 as usize, cpu.gpr[8], cpu.gpr[9]),
            (argument(5)? as u32 as usize, argument(6)?, argument(7)?),
        ];
        let mut ranges = [[(0u64, 0u32); RANGES]; 2];
        let mut total = [0u64; 2];
        for (list, &(n, starts, sizes)) in lists.iter().enumerate() {
            for (i, range) in ranges[list].get_mut(..n)?.iter_mut().enumerate() {
                let i = i as u64;
                let count = if sizes == 0 {
                    1
                } else {
                    word(sizes.checked_add(4 * i)?)?
                };
                *range = (quad(starts.checked_add(8 * i)?)?, count);
                if count == 0 {
                    continue;
                }
                let bytes = usize::try_from(u64::from(count) * STRIDE).ok()?;
                let heap = &self.lookup(range.0, count, kind)?.0;
                if list == 0 {
                    cpu.fast.write(range.0, bytes)?;
                } else {
                    if heap.visible {
                        return None;
                    }
                    cpu.fast.read(range.0, bytes)?;
                }
                total[list] += u64::from(count);
            }
        }
        if total[0] != total[1] {
            return None;
        }
        let mut source = (ranges[1][..lists[1].0].iter().copied()).filter(|r| r.1 != 0);
        let (mut from, mut left) = (0, 0);
        for &(mut to, mut count) in &ranges[0][..lists[0].0] {
            while count != 0 {
                if left == 0 {
                    (from, left) = source.next()?;
                }
                let n = left.min(count);
                let step = u64::from(n) * STRIDE;
                let (heap, written) = self.lookup(to, n, kind)?;
                let src = cpu.fast.read(from, step as usize)?;
                let dst = cpu.fast.write(to, step as usize)?;
                // Parts of spans that were all checked above.
                unsafe { store(src, dst, step as usize, heap, written.as_deref(), to) };
                (to, from) = (to + step, from + step);
                (count, left) = (count - n, left - n);
            }
        }
        Some(())
    }

    /// Writes one descriptor that the device has already checked.
    pub(in crate::win::d3d12) fn write(
        &self,
        cpu: &Cpu,
        views: &directory::Views,
        op: &str,
    ) -> Option<()> {
        if cpu.gpr[1] != self.device || !self.live.load(Ordering::Acquire) {
            return None;
        }
        let (kind, to, encoded) = views.encode(cpu, op)?;
        let (heap, written) = self.lookup(to, 1, kind)?;
        let dst = cpu.fast.write(to, encoded.len())?;
        // The span is checked against the pinned guest permission tables.
        unsafe {
            store(
                encoded.as_ptr(),
                dst,
                encoded.len(),
                heap,
                written.as_deref(),
                to,
            )
        };
        Some(())
    }
}

/// Copies whole descriptors and tells the readers of the heap. Programs write
/// the same views to the same place in every frame, which is no news to them.
///
/// # Safety
/// Both pointers must be valid for `bytes`.
unsafe fn store(
    src: *const u8,
    dst: *mut u8,
    bytes: usize,
    heap: &ShaderHeap,
    written: Option<&Written>,
    to: u64,
) {
    let Some(written) = written else {
        unsafe { std::ptr::copy(src, dst, bytes) };
        return;
    };
    let first = ((to - heap.base) / STRIDE) as u32;
    let end = first + (bytes as u64 / STRIDE) as u32;
    let same = unsafe {
        std::slice::from_raw_parts(src, bytes)
            == std::slice::from_raw_parts(dst.cast_const(), bytes)
    };
    if same && written.holds(first, end) {
        return;
    }
    written.begin(first, end);
    unsafe { std::ptr::copy(src, dst, bytes) };
    written.insert(first, end);
}

#[test]
fn an_identical_descriptor_is_not_a_change() {
    let heap = ShaderHeap {
        base: 0x1000,
        visible: true,
        serial: 1,
        kind: 0,
        count: 256,
        node: 0,
    };
    let w = Written::new(256);
    let mut memory = [0u8; 256 * STRIDE as usize];
    let mut put = |index: usize, byte: u8, n: usize| {
        let bytes = vec![byte; n * STRIDE as usize];
        let at = index * STRIDE as usize;
        let dst = memory[at..at + bytes.len()].as_mut_ptr();
        let to = heap.base + at as u64;
        unsafe { store(bytes.as_ptr(), dst, bytes.len(), &heap, Some(&w), to) };
        w.version()
    };
    // Zeros match fresh memory, but the first write still counts.
    assert_eq!([put(3, 0, 1), put(3, 0, 1)], [1, 1]);
    assert_eq!([put(3, 7, 1), put(3, 7, 1)], [2, 2]);
    // A range that adds one descriptor or changes one is new.
    assert_eq!([put(2, 7, 2), put(2, 7, 2), put(3, 1, 1)], [3, 3, 4]);
    assert_eq!([put(62, 0, 4), put(62, 0, 4)], [5, 5]);
    assert_eq!(memory[3 * STRIDE as usize], 1);
}

impl Drop for Roots {
    fn drop(&mut self) {
        self.invalidate_copies();
    }
}

impl Roots {
    pub(in crate::win::d3d12) fn copies(&self, device: u64) -> Option<Arc<Copies>> {
        if device == 0 || self.ranges.is_empty() {
            return None;
        }
        Some(
            self.copies
                .get_or_init(|| {
                    Arc::new(Copies {
                        device,
                        live: AtomicBool::new(true),
                        heaps: self
                            .ranges
                            .values()
                            .map(|h| (*h, self.written.get(&h.base).cloned()))
                            .collect(),
                    })
                })
                .clone(),
        )
    }
    pub(super) fn invalidate_copies(&mut self) {
        if let Some(index) = self.copies.take() {
            index.live.store(false, Ordering::Release);
        }
    }
    pub(super) fn destination(&mut self, kind: u32, addr: u64, count: u32) -> Result<()> {
        let heap = self.cpu_range(kind, addr, count)?;
        if let Some(written) = self.written.get(&heap.base) {
            let first = ((addr - heap.base) / STRIDE) as u32;
            // The device is here, so nobody reads until the descriptors follow.
            written.begin(first, first + count);
            written.insert(first, first + count);
        }
        Ok(())
    }
}

#[test]
fn sparse_ranges_merge_and_clip_at_table_start() {
    let w = Written::new(1_000_000);
    for (a, b) in [
        (999998, 1000000),
        (3, 6),
        (0, 1),
        (1, 3),
        (2, 4),
        (10, 15),
        (62, 66),
        (4095, 4097),
    ] {
        w.insert(a, b);
    }
    assert_eq!(w.indices(4, 8).collect::<Vec<_>>(), [0, 1, 6, 7]);
    assert_eq!(
        w.indices(400, 999600).collect::<Vec<_>>(),
        [3695, 3696, 999598, 999599]
    );
    assert_eq!(w.indices(6, 4).count(), 0);
    assert_eq!(w.indices(63, 2).collect::<Vec<_>>(), [0, 1]);
}

#[test]
fn readers_visit_only_the_groups_written_since_their_last_look() {
    let w = Written::new(10_000);
    let mut seen = Seen::default();
    let mut look = |w: &Written| {
        let mut found = Vec::new();
        w.changed(&mut seen, |first, bits| {
            found.extend((0..64).filter(|i| bits >> i & 1 != 0).map(|i| first + i));
        });
        found
    };
    w.insert(3, 5);
    w.insert(130, 131);
    let version = w.version();
    assert_eq!(look(&w), [3, 4, 130]);
    assert_eq!(look(&w), []);
    w.insert(4, 5);
    assert_ne!(w.version(), version);
    assert_eq!(look(&w), [3, 4]);
    w.insert(4095, 4097);
    assert_eq!(look(&w), [4095, 4096]);
    w.insert(9999, 10_000);
    assert_eq!(look(&w), [9999]);
    assert_eq!(look(&w), []);
}

#[test]
fn native_copy_validates_both_ranges_and_retires_stale_heaps() {
    let mut cpu = Cpu::default();
    let mut bytes = [0u8; 9 * STRIDE as usize];
    let src = 4096 + STRIDE;
    let dst = src + 4 * STRIDE;
    for (i, byte) in bytes[STRIDE as usize..5 * STRIDE as usize]
        .iter_mut()
        .enumerate()
    {
        *byte = (i + 1) as u8;
    }
    let mut roots = Roots::default();
    for (base, visible) in [(src, false), (dst, true)] {
        roots.ranges.insert(
            base,
            ShaderHeap {
                base,
                visible,
                kind: 0,
                count: 4,
                serial: 1,
                node: 0,
            },
        );
    }
    let written = Arc::new(Written::new(4));
    roots.written.insert(dst, written.clone());
    let directory = roots.copies(1).unwrap();
    cpu.fast.mem = bytes.as_mut_ptr() as usize;
    cpu.fast.base = 4096;
    cpu.fast.len = bytes.len();
    cpu.gpr[1] = 1;
    cpu.gpr[2] = 2;
    cpu.gpr[4] = 4096;
    let original = bytes;
    for (to, from) in [
        (dst, dst),
        (dst + 1, src),
        (dst, src + 3 * STRIDE),
        (dst + 3 * STRIDE, src),
    ] {
        cpu.gpr[8] = to;
        cpu.gpr[9] = from;
        assert_eq!(directory.copy(&cpu), None);
        assert_eq!(bytes, original);
        assert_eq!(written.indices(0, 4).count(), 0);
    }
    cpu.gpr[8] = dst + STRIDE;
    cpu.gpr[9] = src;
    for _ in 0..2 {
        assert_eq!(directory.copy(&cpu), Some(()));
        assert_eq!(written.indices(0, 4).collect::<Vec<_>>(), [1, 2]);
        let n = STRIDE as usize;
        assert_eq!(bytes[6 * n..8 * n], original[n..3 * n]);
    }
    cpu.gpr[8] = src + STRIDE;
    assert_eq!(directory.copy(&cpu), Some(()));
    let n = STRIDE as usize;
    assert_eq!(bytes[2 * n..4 * n], original[n..3 * n]);
    roots.invalidate_copies();
    assert_eq!(directory.copy(&cpu), None);
    assert_eq!(roots.copies(1).unwrap().copy(&cpu), Some(()));
}

#[test]
fn an_early_reader_leaves_groups_that_someone_writes() {
    let w = Written::new(8192);
    let mut seen = Seen::default();
    let (from, mut to) = ([7; 8], [0; 8]);
    w.begin(0, 1);
    w.insert(0, 1);
    w.begin(5000, 5001);
    w.insert(5000, 5001);
    // A second write to the last group is halfway.
    w.begin(5001, 5002);
    let mut look = |w: &Written| {
        let mut found = Vec::new();
        w.visit(&mut seen, |first, _| {
            let whole = w.read(first, &from, &mut to);
            found.push((first, whole));
            whole
        });
        found
    };
    assert_eq!(look(&w), [(0, true), (4992, false)]);
    assert_eq!(look(&w), [(4992, false)]);
    w.insert(5001, 5002);
    assert_eq!(look(&w), [(4992, true)]);
    assert_eq!(look(&w), []);
    assert_eq!(to, from);
}
