use super::*;
use stats::{Miss, miss};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

// Different list builders often upload to different parts of the same heap.
// Keep their release stores off one another's cache lines.
#[repr(align(128))]
#[derive(Default)]
struct Region(AtomicU64);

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
    blocks: Box<[Region]>,
    // Large heaps: one bit per 4096 entries. Only the reader that last
    // drained this hint may use it. Every reader has its own exact counts.
    dirty: Box<[AtomicU64]>,
    reader: AtomicU64,
}

/// The counts a reader met on its last look.
#[derive(Default)]
pub(in crate::win::d3d12) struct Seen {
    reader: u64,
    blocks: Vec<u64>,
    groups: Vec<u32>,
}

impl Seen {
    // A newly visible group can already contain descriptors, even though no
    // writer has touched the heap since the previous draw.
    pub(in crate::win::d3d12) fn revisit(&mut self, groups: std::ops::Range<u32>) {
        if !self.groups.is_empty() && !groups.is_empty() {
            self.reader = 0;
            self.blocks[groups.start as usize / 64..groups.end.div_ceil(64) as usize].fill(0);
            self.groups[groups.start as usize..groups.end as usize].fill(0);
        }
    }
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
            dirty: words(if count > 8 * 4096 {
                count.div_ceil(4096)
            } else {
                0
            }),
            reader: AtomicU64::new(2),
            bits: words(count),
            summary: words(count.div_ceil(64)),
            counts: counts(count),
            begun: counts(count),
            blocks: (0..count.div_ceil(4096))
                .map(|_| Region::default())
                .collect(),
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
            let version = &self.blocks[block as usize].0;
            if self.dirty.is_empty() {
                version.fetch_add(1, Ordering::Release);
            } else {
                // A reader clears the bit before loading the version. In
                // the SC order either it sees this increment or we see a
                // clear bit and publish it again.
                version.fetch_add(1, Ordering::SeqCst);
                let word = &self.dirty[block as usize / 64];
                let bit = 1 << (block % 64);
                if word.load(Ordering::SeqCst) & bit == 0 {
                    word.fetch_or(bit, Ordering::SeqCst);
                }
            }
        }
    }
    fn holds(&self, first: u32, end: u32) -> bool {
        (first / 64..end.div_ceil(64)).all(|index| {
            let base = index * 64;
            let want = mask(first.max(base), end.min(base + 64));
            self.bits[index as usize].load(Ordering::Acquire) & want == want
        })
    }
    // Readers already remember each region for retries and newly visible
    // ranges. Do not publish a second, shared sequence on every write.
    pub(in crate::win::d3d12) fn pending(&self, seen: &Seen) -> bool {
        if seen.reader != 0 && !self.dirty.is_empty() {
            let changed = self.dirty.iter().any(|w| w.load(Ordering::SeqCst) != 0);
            if self.reader.load(Ordering::SeqCst) == seen.reader {
                return changed;
            }
        }
        self.blocks.len() != seen.blocks.len()
            || self
                .blocks
                .iter()
                .zip(&seen.blocks)
                .any(|(region, &last)| region.0.load(Ordering::Acquire) != last)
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
        seen.reader = 0;
        if !self.dirty.is_empty() {
            // Odd while draining. A competing reader just uses the exact
            // counts. Invalidate prior readers before clearing any bits.
            let epoch = self.reader.load(Ordering::SeqCst);
            if epoch & 1 == 0
                && self
                    .reader
                    .compare_exchange(epoch, epoch + 1, Ordering::SeqCst, Ordering::SeqCst)
                    .is_ok()
            {
                for word in &self.dirty {
                    if word.load(Ordering::SeqCst) != 0 {
                        word.swap(0, Ordering::SeqCst);
                    }
                }
                seen.reader = epoch.wrapping_add(2);
                self.reader.store(seen.reader, Ordering::SeqCst);
            }
        }
        seen.blocks.resize(self.blocks.len(), 0);
        seen.groups.resize(self.counts.len(), 0);
        for (block, last) in seen.blocks.iter_mut().enumerate() {
            let count = self.blocks[block].0.load(Ordering::SeqCst);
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
                        seen.reader = 0;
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
#[derive(Clone, Copy, Default)]
struct Run {
    // Guest address for a destination, checked host address for a source.
    start: u64,
    bytes: usize,
}

#[derive(Clone, Copy)]
struct Pieces<'a> {
    runs: &'a [Run],
    offset: usize,
}

impl Pieces<'_> {
    /// The caller has checked both sides for the entire destination range.
    unsafe fn visit<const COPY: bool>(&mut self, dst: *mut u8, len: usize) -> bool {
        let mut at = 0;
        while at < len {
            while self.offset == self.runs[0].bytes {
                self.runs = &self.runs[1..];
                self.offset = 0;
            }
            let run = self.runs[0];
            let n = (run.bytes - self.offset).min(len - at);
            unsafe {
                let from = (run.start as *const u8).add(self.offset);
                let to = dst.add(at);
                if COPY {
                    std::ptr::copy(from, to, n);
                } else if std::slice::from_raw_parts(from, n) != std::slice::from_raw_parts(to, n) {
                    return false;
                }
            }
            at += n;
            self.offset += n;
        }
        true
    }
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
            return miss(Miss::Directory);
        }
        let n = cpu.gpr[2] as u32;
        if n == 0 {
            return Some(());
        }
        let addr = cpu.gpr[4].checked_add(40)?;
        let kind = unsafe {
            cpu.fast
                .read(addr, 8)
                .or_else(|| miss(Miss::Span))?
                .cast::<u64>()
                .read_unaligned()
        } as u32;
        let (to, from) = (cpu.gpr[8], cpu.gpr[9]);
        let (heap, written) = self.lookup(to, n, kind).or_else(|| miss(Miss::Span))?;
        if self
            .lookup(from, n, kind)
            .or_else(|| miss(Miss::Span))?
            .0
            .visible
        {
            return miss(Miss::Visible);
        }
        let bytes = n as usize * STRIDE as usize;
        let src = cpu.fast.read(from, bytes).or_else(|| miss(Miss::Span))?;
        let dst = cpu.fast.write(to, bytes).or_else(|| miss(Miss::Span))?;
        // Both spans are checked against the pinned guest page/permission
        // tables. Just as on the dispatcher, CPU-only ranges may overlap.
        unsafe { store(src, dst, bytes, heap, written.as_deref(), to) };
        stats::copied(1, n.into(), false);
        Some(())
    }

    /// Copies between lists of ranges, if nothing about them is unusual.
    pub(in crate::win::d3d12) fn copy_ranges(&self, cpu: &Cpu) -> Option<()> {
        if cpu.gpr[1] != self.device
            || !self.live.load(Ordering::Acquire)
            || !crate::trial::on(crate::trial::QUICK)
        {
            return miss(Miss::Directory);
        }
        // The four remaining arguments are adjacent on the x64 stack.
        // Check their entire span before reading any of them.
        let args = cpu
            .fast
            .read(cpu.gpr[4].checked_add(40)?, 32)
            .or_else(|| miss(Miss::Span))?;
        let [n, starts, sizes, kind] = unsafe { args.cast::<[u64; 4]>().read_unaligned() };
        let kind = kind as u32;
        let lists = [
            (cpu.gpr[2] as u32 as usize, cpu.gpr[8], cpu.gpr[9]),
            (n as u32 as usize, starts, sizes),
        ];
        let count = lists[0].0 + lists[1].0;
        if count <= 32 {
            return self.transfer(cpu, kind, lists, &mut [Run::default(); 32][..count]);
        }
        if lists.iter().any(|l| l.0 > 65536) {
            return miss(Miss::Limit);
        }
        thread_local! {
            #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
            static RUNS: std::cell::RefCell<Vec<Run>> = const { std::cell::RefCell::new(Vec::new()) };
        }
        RUNS.with_borrow_mut(|runs| {
            if runs.len() < count {
                runs.resize(count, Run::default());
            }
            self.transfer(cpu, kind, lists, &mut runs[..count])
        })
    }

    fn transfer(
        &self,
        cpu: &Cpu,
        kind: u32,
        lists: [(usize, u64, u64); 2],
        runs: &mut [Run],
    ) -> Option<()> {
        if lists[0].0 == 1 {
            self.transfer_to::<true>(cpu, kind, lists, runs)
        } else {
            self.transfer_to::<false>(cpu, kind, lists, runs)
        }
    }

    fn transfer_to<const SINGLE: bool>(
        &self,
        cpu: &Cpu,
        kind: u32,
        lists: [(usize, u64, u64); 2],
        runs: &mut [Run],
    ) -> Option<()> {
        let (dest, source) = runs.split_at_mut(lists[0].0);
        assert!(!SINGLE || dest.len() == 1);
        let mut totals = [0u64; 2];
        // Scatter/gather into one range only needs one directory search
        // and one permission check. Both stay pinned through this call.
        let mut single = None;
        for (side, ranges) in [&mut *dest, &mut *source].into_iter().enumerate() {
            let (n, starts, sizes) = lists[side];
            if n == 0 {
                continue;
            }
            let starts = cpu
                .fast
                .read(starts, 8 * n)
                .or_else(|| miss(Miss::Span))?
                .cast::<u64>();
            let sizes = if sizes == 0 {
                None
            } else {
                Some(
                    cpu.fast
                        .read(sizes, 4 * n)
                        .or_else(|| miss(Miss::Span))?
                        .cast::<u32>(),
                )
            };
            let mut last: Option<&(ShaderHeap, Option<Arc<Written>>)> = None;
            for (i, run) in ranges.iter_mut().enumerate() {
                // Both argument arrays were checked in full above.
                let count = sizes.map_or(1, |p| unsafe { p.add(i).read_unaligned() });
                run.bytes = count as usize * STRIDE as usize;
                if count == 0 {
                    continue;
                }
                let addr = unsafe { starts.add(i).read_unaligned() };
                if !last.is_some_and(|(heap, _)| heap.range(addr, count)) {
                    let heap = self
                        .lookup(addr, count, kind)
                        .or_else(|| miss(Miss::Span))?;
                    if side == 1 && heap.0.visible {
                        return miss(Miss::Visible);
                    }
                    last = Some(heap);
                }
                run.start = if side == 0 {
                    let dst = cpu
                        .fast
                        .write(addr, run.bytes)
                        .or_else(|| miss(Miss::Span))?;
                    if SINGLE {
                        single = Some((last?, dst));
                    }
                    addr
                } else {
                    cpu.fast
                        .read(addr, run.bytes)
                        .or_else(|| miss(Miss::Span))? as u64
                };
                totals[side] += u64::from(count);
            }
        }
        if totals[0] != totals[1] {
            return miss(Miss::Totals);
        }
        stats::copied(dest.len().max(source.len()), totals[0], false);
        let mut pieces = Pieces {
            runs: source,
            offset: 0,
        };
        for run in dest.iter().filter(|r| r.bytes != 0) {
            let to = run.start;
            let count = (run.bytes as u64 / STRIDE) as u32;
            let ((heap, written), dst) = match single {
                Some(checked) => checked,
                None => (
                    self.lookup(to, count, kind).or_else(|| miss(Miss::Span))?,
                    cpu.fast.write(to, run.bytes).or_else(|| miss(Miss::Span))?,
                ),
            };
            let first = ((to - heap.base) / STRIDE) as u32;
            let end = first + count;
            // The spans are pinned and totals agree. Never leave a write half announced.
            if let Some(w) = written {
                let mut check = pieces;
                if w.holds(first, end) && unsafe { check.visit::<false>(dst, run.bytes) } {
                    pieces = check;
                    continue;
                }
                w.begin(first, end);
            }
            unsafe { pieces.visit::<true>(dst, run.bytes) };
            if let Some(w) = written {
                w.insert(first, end);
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
        w.blocks[0].0.load(Ordering::Acquire)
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
    let version = w.blocks[0].0.load(Ordering::Acquire);
    assert_eq!(look(&w), [3, 4, 130]);
    assert_eq!(look(&w), []);
    w.insert(4, 5);
    assert_ne!(w.blocks[0].0.load(Ordering::Acquire), version);
    assert_eq!(look(&w), [3, 4]);
    w.insert(4095, 4097);
    assert_eq!(look(&w), [4095, 4096]);
    w.insert(9999, 10_000);
    assert_eq!(look(&w), [9999]);
    assert_eq!(look(&w), []);
    seen.revisit(63..65);
    let mut groups = Vec::new();
    w.changed(&mut seen, |first, _| groups.push(first));
    assert_eq!(groups, [4032, 4096]);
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

#[test]
fn native_ranges_publish_each_destination_once() {
    let mut cpu = Cpu::default();
    let mut memory = [0u8; 8192];
    let (sp, src, dst) = (4096, 5120, 9216);
    let mut roots = Roots::default();
    let written = Arc::new(Written::new(39));
    roots.written.insert(dst, written.clone());
    for (base, visible) in [(src, false), (dst, true)] {
        roots.ranges.insert(
            base,
            ShaderHeap {
                base,
                visible,
                kind: 0,
                count: 39,
                serial: 1,
                node: 0,
            },
        );
    }
    let directory = roots.copies(1).unwrap();
    cpu.fast.mem = memory.as_mut_ptr() as usize;
    cpu.fast.base = sp;
    cpu.fast.len = memory.len();
    cpu.gpr[1] = 1;
    cpu.gpr[4] = sp;
    let put =
        |m: &mut [u8], at: usize, word: u64| m[at..at + 8].copy_from_slice(&word.to_le_bytes());
    put(&mut memory, 80, 39);
    for i in 0..39 {
        memory[1024 + i * 64] = i as u8;
        put(&mut memory, 128 + i * 8, src + i as u64 * STRIDE);
        put(&mut memory, 512 + i * 8, dst + i as u64 * STRIDE);
    }
    cpu.gpr[8] = sp + 512;
    cpu.gpr[9] = sp + 80;
    cpu.gpr[2] = 1;
    put(&mut memory, 40, 39);
    put(&mut memory, 48, sp + 128);
    for _ in 0..2 {
        assert_eq!(directory.copy_ranges(&cpu), Some(()));
        assert_eq!(written.blocks[0].0.load(Ordering::Acquire), 1);
        assert_eq!(memory[5120..5120 + 39 * 64], memory[1024..1024 + 39 * 64]);
    }
    memory[1024..1024 + 39 * 64].fill(77);
    cpu.gpr[9] = 0;
    cpu.gpr[2] = 39;
    put(&mut memory, 40, 1);
    put(&mut memory, 56, sp + 80);
    for n in [38, 40, 39] {
        put(&mut memory, 80, n);
        assert_eq!(directory.copy_ranges(&cpu), (n == 39).then_some(()));
        assert_eq!(
            written.blocks[0].0.load(Ordering::Acquire),
            if n == 39 { 40 } else { 1 }
        );
    }
    assert_eq!(memory[5120..5120 + 39 * 64], [77; 39 * 64]);
    // One zero-length range, then a source straddling the two destinations.
    cpu.gpr[2] = 2;
    cpu.gpr[9] = sp + 88;
    put(&mut memory, 88, 19 | 20 << 32);
    put(&mut memory, 520, dst + 19 * STRIDE);
    put(&mut memory, 40, 3);
    put(&mut memory, 80, 20 << 32);
    put(&mut memory, 56, sp + 80);
    put(&mut memory, 136, src);
    put(&mut memory, 144, src + 20 * STRIDE);
    memory[1024..1024 + 39 * 64].fill(42);
    assert_eq!(directory.copy_ranges(&cpu), Some(()));
    assert_eq!(written.blocks[0].0.load(Ordering::Acquire), 42);
    assert_eq!(memory[5120..5120 + 39 * 64], [42; 39 * 64]);

    // A pinned destination must still wait for validation of the last
    // source. A failure cannot announce or partially copy the first one.
    cpu.gpr[2] = 1;
    cpu.gpr[9] = sp + 96; // The third source size still occupies sp + 88.
    put(&mut memory, 96, 39);
    put(&mut memory, 144, src + 21 * STRIDE);
    memory[1024..1024 + 39 * 64].fill(99);
    assert_eq!(directory.copy_ranges(&cpu), None);
    assert_eq!(written.blocks[0].0.load(Ordering::Acquire), 42);
    assert_eq!(memory[5120..5120 + 39 * 64], [42; 39 * 64]);

    put(&mut memory, 144, src + 20 * STRIDE);
    assert_eq!(directory.copy_ranges(&cpu), Some(()));
    assert_eq!(written.blocks[0].0.load(Ordering::Acquire), 43);
    assert_eq!(memory[5120..5120 + 39 * 64], [99; 39 * 64]);
}

#[test]
fn disjoint_writers_publish_to_independent_regions() {
    let w = Written::new(4 * 4096);
    let mut seen = Seen::default();
    w.changed(&mut seen, |_, _| unreachable!());
    assert!(!w.pending(&seen));
    std::thread::scope(|scope| {
        for block in 0..4 {
            let w = &w;
            scope.spawn(move || {
                let at = block * 4096;
                for _ in 0..1024 {
                    w.begin(at, at + 1);
                    w.insert(at, at + 1);
                }
            });
        }
    });
    assert!(w.pending(&seen));
    w.visit(&mut seen, |first, _| first != 4096);
    assert!(w.pending(&seen));
    let mut retry = Vec::new();
    w.changed(&mut seen, |first, _| retry.push(first));
    assert_eq!(retry, [4096]);
    assert_eq!(seen.blocks, [1024; 4]);
    assert!(!w.pending(&seen));
}

#[test]
fn readers_cannot_steal_writes_during_a_visit() {
    let w = Written::new(1_000_000);
    let (mut a, mut b) = (Seen::default(), Seen::default());
    w.changed(&mut a, |_, _| unreachable!());
    w.changed(&mut b, |_, _| unreachable!());
    w.insert(999_999, 1_000_000);
    w.visit(&mut b, |_, _| {
        w.insert(0, 1);
        true
    });
    assert!(w.pending(&a) && w.pending(&b));
    w.visit(&mut a, |first, _| first != 0);
    assert!(w.pending(&a) && w.pending(&b));
    let mut hits = 0;
    for seen in [&mut a, &mut b] {
        w.changed(seen, |first, _| {
            assert_eq!(first, 0);
            hits += 1;
        });
        assert!(!w.pending(seen));
    }
    assert_eq!(hits, 2);
    b.revisit(0..1);
    assert!(w.pending(&b));
}
