//! Ownership boundary between the serialized System allocator and native
//! workers. Only small heap blocks are transferred. The guest cannot
//! edit metadata. An atomic slot identifies the sole owner of each live block.
use super::*;
use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicU64, AtomicUsize, Ordering},
};

// The opt-out preserves the original table footprint.
// A 16 KiB aligned allocation also needs room for its alignment offset.
const MAX: u64 = 16384;
static LIMIT: std::sync::LazyLock<u64> = std::sync::LazyLock::new(|| {
    if std::env::var_os("BLACK_FAST_LARGE_BLOCKS").is_none_or(|v| v != "0") {
        32768
    } else {
        MAX
    }
});
#[inline(always)]
fn fits(bytes: u64) -> bool {
    bytes <= MAX || bytes <= *LIMIT
}
const SLOTS: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Block {
    pub base: u64,
    pub size: u64,
    pub bytes: u64,
    ptr: u64,
}

impl Block {
    #[inline(always)]
    pub fn layout(size: u64, align: u64, offset: u64) -> Option<u64> {
        if !align.is_power_of_two() || (offset != 0 && offset >= size) {
            return None;
        }
        let padding = if offset == 0 {
            align.saturating_sub(16)
        } else {
            align.max(8) - 1
        };
        size.max(1).checked_add(padding)
    }

    #[inline(always)]
    pub fn new(size: u64, align: u64, offset: u64) -> Option<Self> {
        let bytes = if align <= 16 && offset == 0 && align.is_power_of_two() {
            size
        } else {
            Self::layout(size, align, offset)?
        };
        fits(bytes).then_some(Self {
            base: 0,
            ptr: 0,
            size,
            bytes,
        })
    }

    #[inline(always)]
    pub fn place(&mut self, base: u64, align: u64, offset: u64) {
        self.base = base;
        self.ptr = base + ((base + offset).wrapping_neg() & (align.max(8) - 1));
    }

    #[inline(always)]
    pub fn class(self) -> u64 {
        capacity(self.bytes)
    }

    #[inline(always)]
    pub fn addr(self) -> u64 {
        self.ptr
    }

    // The backing position may change when an aligned allocation reuses a
    // normal block of the same class. Store the offset, not a host pointer.
    #[inline(always)]
    pub(crate) fn pack(self) -> u64 {
        ((self.addr() - self.base) << 32) | (self.bytes << 16) | (self.size + 1)
    }

    #[inline(always)]
    fn unpack(addr: u64, value: u64) -> Option<Self> {
        // Offset-aligned pointers need not be multiples of 16. The backing
        // always is, so its low four bits must vanish after subtraction.
        (value != 0 && (addr ^ (value >> 32)) & 15 == 0).then(|| Self {
            ptr: addr,
            base: addr - (value >> 32),
            bytes: (value >> 16) & 0xffff,
            size: (value & 0xffff) - 1,
        })
    }
}

type Page = OnceLock<Box<[AtomicU64; SLOTS]>>;
type Region = OnceLock<Box<[Page]>>;
const REGION_PAGES: usize = 4096;

pub(crate) struct Pool {
    pub handle: u64,
    // Process heap extensions can be anywhere in the guest arena, including
    // below the original handle. Only allocate pages for published blocks.
    origin: u64,
    page_count: usize,
    regions: Box<[Region]>,
    // Overflow from per-thread slots is accessible to every worker. Each
    // entry owns a complete block, so no intrusive links or ABA tags.
    returns: Box<[OnceLock<Returns>]>,
    extra_bytes: AtomicUsize,
}

impl Pool {
    fn new(handle: u64, origin: u64, pages: u64) -> Self {
        let page_count = pages as usize;
        Self {
            handle,
            origin,
            page_count,
            regions: (0..page_count.div_ceil(REGION_PAGES))
                .map(|_| OnceLock::new())
                .collect(),
            returns: (0..*LIMIT / 16).map(|_| OnceLock::new()).collect(),
            extra_bytes: AtomicUsize::new(64 << 20),
        }
    }

    #[inline(always)]
    fn index(index: usize) -> usize {
        // Spread adjacent blocks over separate ARM64 cache lines. The odd
        // multiplier permutes all slots within a page without collisions.
        index.wrapping_mul(41) % SLOTS
    }

    #[inline(always)]
    fn slot<const INIT: bool>(&self, addr: u64) -> Option<&AtomicU64> {
        let offset = addr.checked_sub(self.origin)?;
        let index = (offset / 16) as usize;
        let number = index / SLOTS;
        let region = self.regions.get(number / REGION_PAGES)?;
        let pages = if INIT {
            region.get_or_init(|| {
                let left = self.page_count - number / REGION_PAGES * REGION_PAGES;
                (0..left.min(REGION_PAGES))
                    .map(|_| OnceLock::new())
                    .collect()
            })
        } else {
            region.get()?
        };
        let page = pages.get(number % REGION_PAGES)?;
        let entries = if INIT {
            page.get_or_init(|| Box::new([const { AtomicU64::new(0) }; SLOTS]))
        } else {
            page.get()?
        };
        Some(&entries[Self::index(index)])
    }

    // A solo JIT flight can reuse an existing metadata slot. The pool
    // owns each page for its entire lifetime, even when a block is freed.
    pub(crate) fn live_slot(&self, addr: u64) -> Option<&AtomicU64> {
        self.slot::<false>(addr)
    }

    #[inline(always)]
    pub fn get(&self, addr: u64) -> Option<Block> {
        Block::unpack(addr, self.slot::<false>(addr)?.load(Ordering::Acquire))
    }

    #[inline(always)]
    pub fn recycle(&self, ptr: u64, cache: &Cache) -> Option<()> {
        let live = self.slot::<false>(ptr)?;
        let value = live.load(Ordering::Acquire);
        let block = Block::unpack(ptr, value)?;
        let slot = cache.slot(block.class())?;
        live.compare_exchange(value, 0, Ordering::AcqRel, Ordering::Acquire)
            .ok()?;
        if slot.load(Ordering::Relaxed) == 0 {
            slot.store(block.base, Ordering::Release);
            return Some(());
        }
        if self.offer(block.class(), block.base) {
            return Some(());
        }
        // No slot available. Restore ownership before replay in System.
        live.store(value, Ordering::Release);
        None
    }

    fn bin(&self, class: u64) -> &Returns {
        self.returns[(class / 16 - 1) as usize]
            .get_or_init(|| Returns::new(class as usize, &self.extra_bytes))
    }

    fn offer(&self, class: u64, base: u64) -> bool {
        self.bin(class).push(base)
    }

    // The old allocation remains live until all checked views are available.
    // Make room for it by spilling the previous free block, if any.
    pub(crate) fn make_room(&self, class: u64, slot: &AtomicU64) -> bool {
        let base = slot.swap(0, Ordering::Acquire);
        if base == 0 || self.offer(class, base) {
            return true;
        }
        slot.store(base, Ordering::Release);
        false
    }

    #[cold]
    pub(crate) fn refill(&self, class: u64, cache: &Cache) -> Option<u64> {
        let local = cache.slot(class)?;
        // A serialized in-place growth can drain this run concurrently.
        if let Some(run) = cache.run(class)
            && let Ok(old) = run.try_update(Ordering::AcqRel, Ordering::Acquire, |packed| {
                (packed != 0).then(|| {
                    if packed & 15 == 1 {
                        0
                    } else {
                        packed + class - 1
                    }
                })
            })
        {
            let base = old & !15;
            local.store(base, Ordering::Release);
            return Some(base);
        }
        let base = self.returns[(class / 16 - 1) as usize].get()?.pop()?;
        local.store(base, Ordering::Release);
        Some(base)
    }

    fn visit_returns(&self, take: bool, visit: &mut impl FnMut(u64, u64)) {
        for (i, bin) in self.returns.iter().enumerate() {
            if let Some(bin) = bin.get() {
                let mut slots = bin.slots.lock().unwrap();
                for &base in slots.iter() {
                    visit(base, (i as u64 + 1) * 16);
                }
                if take {
                    slots.clear();
                    bin.len.store(0, Ordering::Relaxed);
                }
            }
        }
    }

    #[inline(always)]
    pub fn claim(&self, block: Block) -> bool {
        self.slot::<false>(block.addr())
            .unwrap()
            .compare_exchange(block.pack(), 0, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    fn take(&self, addr: u64) -> Option<Block> {
        let block = self.get(addr)?;
        self.claim(block).then_some(block)
    }

    #[inline(always)]
    pub fn put(&self, block: Block) -> &AtomicU64 {
        // All cached bases originated here. Publishing the backing required
        // that the whole size class, including alignment padding, fit.
        let live = self.slot::<true>(block.addr()).unwrap();
        live.store(block.pack(), Ordering::Release);
        live
    }
}

// Spare blocks of one class. A collector can release tens of thousands of
// objects in one go and then take them back, so both directions have to stay
// constant time: no scan, whether the bin is full or empty. The byte budget
// bounds what a class withholds from the serialized allocator.
struct Returns {
    len: AtomicUsize,
    slots: Mutex<Vec<u64>>,
    limit: usize,
    misses: AtomicUsize,
}

impl Returns {
    fn new(class: usize, extra_bytes: &AtomicUsize) -> Self {
        // Every class may keep 32 KiB. Draw the rest from the shared pool
        // once, when the class first spills.
        let base = (32768 / class).min(1024);
        let extra = (BIN / class).max(32).saturating_sub(base);
        let granted = extra_bytes
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |left| {
                left.checked_sub(extra * class)
            })
            .is_ok();
        Self {
            len: AtomicUsize::new(0),
            slots: Mutex::default(),
            limit: base + if granted { extra } else { 0 },
            misses: AtomicUsize::new(0),
        }
    }

    fn push(&self, base: u64) -> bool {
        let mut slots = self.slots.lock().unwrap();
        if slots.len() == self.limit {
            return false;
        }
        slots.push(base);
        self.len.store(slots.len(), Ordering::Relaxed);
        true
    }

    // Hand over a prefix of `count` blocks, pushed in reverse so that the
    // class keeps serving them in ascending order. Returns how many fit.
    fn extend(&self, count: usize, block: impl Fn(usize) -> u64) -> usize {
        let mut slots = self.slots.lock().unwrap();
        let count = count.min(self.limit - slots.len());
        slots.extend((0..count).rev().map(block));
        self.len.store(slots.len(), Ordering::Relaxed);
        count
    }

    fn pop(&self) -> Option<u64> {
        // A stale zero only sends one request to the serialized allocator.
        if self.len.load(Ordering::Relaxed) == 0 {
            return None;
        }
        let mut slots = self.slots.lock().unwrap();
        let base = slots.pop();
        self.len.store(slots.len(), Ordering::Relaxed);
        base
    }

    // Each serialized allocation of a class asks for one more neighbor than
    // the last, so a growing population crosses the dispatcher rarely while
    // an occasional allocation reserves nothing.
    fn batch(&self, class: u64) -> u64 {
        let misses = self.misses.fetch_add(1, Ordering::Relaxed) as u64;
        misses.min(64).min(16384 / class)
    }
}

const BIN: usize = 1 << 20;

// Exactly one producer (this guest thread). Serialized growth may steal
// a cached neighbor. Reserve only sixteen slots for larger classes so a
// worker cannot retain a full 8 MiB set of blocks up to MAX.
const CLASSES: usize = 128;
pub(crate) struct Cache(
    [AtomicU64; CLASSES],
    [AtomicU64; 8],
    [OnceLock<(u64, AtomicU64)>; 16],
);

impl Default for Cache {
    fn default() -> Self {
        Self(
            [const { AtomicU64::new(0) }; CLASSES],
            [const { AtomicU64::new(0) }; 8],
            [const { OnceLock::new() }; 16],
        )
    }
}

impl Cache {
    fn run(&self, class: u64) -> Option<&AtomicU64> {
        self.1.get((class / 16 - 1) as usize)
    }

    fn visit(&self, take: bool, visit: &mut impl FnMut(u64, u64)) {
        let read = |slot: &AtomicU64| {
            if take {
                slot.swap(0, Ordering::Acquire)
            } else {
                slot.load(Ordering::Acquire)
            }
        };
        for (i, slot) in self.0.iter().enumerate() {
            let addr = read(slot);
            if addr != 0 {
                visit(addr, (i as u64 + 1) * 16);
            }
        }
        for (class, slot) in self.2.iter().filter_map(OnceLock::get) {
            let addr = read(slot);
            if addr != 0 {
                visit(addr, *class);
            }
        }
        for (i, slot) in self.1.iter().enumerate() {
            let packed = read(slot);
            let class = (i as u64 + 1) * 16;
            for j in 0..(packed & 15) {
                visit((packed & !15) + j * class, class);
            }
        }
    }

    #[inline(always)]
    pub fn slot(&self, class: u64) -> Option<&AtomicU64> {
        if let Some(slot) = self.0.get((class / 16 - 1) as usize) {
            return Some(slot);
        }
        self.large_slot(class)
    }

    fn large_slot(&self, class: u64) -> Option<&AtomicU64> {
        for entry in &self.2 {
            let (tag, slot) = entry.get_or_init(|| (class, AtomicU64::new(0)));
            if *tag == class {
                return Some(slot);
            }
        }
        None
    }
}

#[derive(Default)]
pub(in crate::win) struct Native {
    pub(super) epoch: u64,
    pool: Option<Arc<Pool>>,
    caches: Vec<(u32, Arc<Cache>)>,
}

impl System {
    pub(crate) fn attach_heap(&mut self, img: &Image, cache: &Arc<Cache>) -> Arc<Pool> {
        self.fast_heap.caches.push((img.tid, cache.clone()));
        self.fast_heap
            .pool
            .get_or_insert_with(|| {
                Arc::new(Pool::new(
                    img.process_heap(),
                    0,
                    img.jit_len() as u64 / PAGE,
                ))
            })
            .clone()
    }

    pub(super) fn drain_threads(&mut self) {
        self.fast_heap.drain(|addr, class| {
            self.recycled.entry(class).or_default().push(addr);
        });
    }

    pub(in crate::win) fn native_block(&self, addr: u64) -> Option<Block> {
        self.fast_heap.pool.as_ref()?.get(addr)
    }

    pub(in crate::win) fn adopt(&mut self, addr: u64) {
        if let Some(b) = self.fast_heap.pool.as_ref().and_then(|p| p.take(addr)) {
            self.allocations.insert(b.base, b.bytes as usize);
            if b.size != b.bytes {
                self.aligned.insert(addr, (b.base, b.size as usize));
            }
        }
    }

    pub(super) fn publish(&mut self, addr: u64, tid: u32) -> u64 {
        if let Some(pool) = &self.fast_heap.pool
            && addr != 0
        {
            let aligned = self.aligned.get(&addr).copied();
            let base = aligned.map_or(addr, |v| v.0);
            if let Some(&bytes) = self.allocations.get(&base)
                && fits(bytes as u64)
                && pool.slot::<true>(addr).is_some()
                && pool.slot::<true>(base + capacity(bytes as u64)).is_some()
            {
                let class = capacity(bytes as u64);
                if base + class == self.heap {
                    self.heap +=
                        self.fast_heap
                            .prime(tid, self.heap, class, self.heap_end - self.heap);
                } else if self.fast_heap.caches.len() >= 2
                    && let Some(free) = self.recycled.get_mut(&class)
                {
                    // The request reused a block. Its class has others that
                    // this thread would otherwise collect one miss at a time.
                    let bin = pool.bin(class);
                    let count = (bin.batch(class) as usize).min(free.len());
                    let last = free.len();
                    let taken = bin.extend(count, |i| free[last - 1 - i]);
                    free.truncate(last - taken);
                }
                self.allocations.remove(&base);
                self.aligned.remove(&addr);
                pool.put(Block {
                    ptr: addr,
                    base,
                    size: aligned.map_or(bytes, |v| v.1) as u64,
                    bytes: bytes as u64,
                });
            }
        }
        addr
    }
}

#[derive(Default)]
pub(crate) struct Private {
    epoch: u64,
    entries: Vec<(Arc<Pool>, Arc<Cache>)>,
}

impl Private {
    pub(crate) fn get(&self, handle: u64) -> Option<(&Pool, &Cache)> {
        let (pool, cache) = self
            .entries
            .iter()
            .find(|(pool, _)| pool.handle == handle)?;
        Some((pool, cache))
    }
}

impl System {
    pub(crate) fn prepare_private(&mut self, state: &mut Private, tid: u32) {
        if self.fast_heap.epoch == state.epoch {
            return;
        }
        state.epoch = self.fast_heap.epoch;
        state.entries.retain(|(pool, _)| {
            self.private_heaps
                .get(&pool.handle)
                .and_then(|heap| heap.native.pool.as_ref())
                .is_some_and(|current| Arc::ptr_eq(current, pool))
        });
        for (&handle, heap) in &mut self.private_heaps {
            if state.get(handle).is_some() {
                continue;
            }
            let pool = heap.native.pool.get_or_insert_with(|| {
                let pages = heap.committed.min(16 << 20) / PAGE + 1;
                Arc::new(Pool::new(handle, handle, pages))
            });
            let cache = Arc::<Cache>::default();
            heap.native.caches.push((tid, cache.clone()));
            state.entries.push((pool.clone(), cache));
        }
    }

    pub(super) fn publish_private(&mut self, handle: u64, ptr: u64, tid: u32) -> u64 {
        let heap = self.private_heaps.get_mut(&handle).unwrap();
        if let Some(pool) = heap.native.pool.as_ref()
            && !heap.large.contains_key(&ptr)
            && let Some(&size) = heap.live.get(&ptr)
            && let Some(mut block) = Block::new(size, 16, 0)
            && pool.slot::<true>(ptr).is_some()
            && pool.slot::<true>(ptr + block.class()).is_some()
        {
            heap.live.remove(&ptr);
            block.place(ptr, 16, 0);
            pool.put(block);
            let end = ptr + block.class();
            if let Some(&room) = heap.free.get(&end) {
                let extra = heap.native.prime(tid, end, block.class(), room);
                if extra != 0 {
                    heap.take(end, extra);
                }
            }
        }
        ptr
    }
}

impl Heap {
    pub(super) fn private_size(&self, ptr: u64) -> Option<u64> {
        self.live
            .get(&ptr)
            .copied()
            .or_else(|| self.native.pool.as_ref()?.get(ptr).map(|b| b.size))
    }

    pub(super) fn adopt_private(&mut self, ptr: u64) {
        if let Some(block) = self.native.pool.as_ref().and_then(|pool| pool.take(ptr)) {
            self.live.insert(ptr, block.size);
        }
    }

    // A fixed-size heap cannot grow past its reservation. Return cached
    // blocks to the free tree before deciding a request cannot fit.
    pub(super) fn drain_private(&mut self) {
        let mut blocks = Vec::new();
        self.native.drain(|addr, class| blocks.push((addr, class)));
        for (addr, class) in blocks {
            self.release(addr, class);
        }
    }
}

impl Native {
    fn local(&self, tid: u32) -> Option<(&Pool, &Cache)> {
        if self.caches.len() < 2 {
            return None;
        }
        let (_, cache) = self.caches.iter().rev().find(|(id, _)| *id == tid)?;
        Some((self.pool.as_deref()?, cache))
    }

    // A call site trains through the dispatcher before entering the JIT.
    // Keep ownership local across that transition too. Recycling into the
    // serialized free tree here would mix adjacent workers' hot blocks.
    pub(super) fn put_local(&self, tid: u32, ptr: u64) -> bool {
        let Some((pool, cache)) = self.local(tid) else {
            return false;
        };
        pool.get(ptr).is_some_and(|block| {
            block.bytes == block.size
                && block.base == ptr
                && cache
                    .slot(block.class())
                    .is_some_and(|slot| slot.load(Ordering::Relaxed) == 0)
                && pool.recycle(ptr, cache).is_some()
        })
    }

    pub(super) fn put_aligned_local(&self, tid: u32, ptr: u64) -> bool {
        self.local(tid)
            .is_some_and(|(pool, cache)| pool.recycle(ptr, cache).is_some())
    }

    pub(super) fn take_local(&self, image: &mut Image, size: u64) -> Option<u64> {
        self.take_aligned_local(image, size, 16, 0)
    }

    pub(super) fn take_aligned_local(
        &self,
        image: &mut Image,
        size: u64,
        align: u64,
        offset: u64,
    ) -> Option<u64> {
        let (pool, cache) = self.local(image.tid)?;
        let mut block = Block::new(size, align, offset)?;
        let slot = cache.slot(block.class())?;
        // Blocks reserved ahead serve calls that never left the dispatcher too.
        let ptr = match slot.load(Ordering::Acquire) {
            0 => pool.refill(block.class(), cache)?,
            ptr => ptr,
        };
        let p = image.writable(ptr, block.bytes as usize).ok()?;
        slot.compare_exchange(ptr, 0, Ordering::Acquire, Ordering::Relaxed)
            .ok()?;
        image.mem[p..p + block.bytes as usize].fill(0);
        block.place(ptr, align, offset);
        pool.put(block);
        Some(block.addr())
    }

    // On a multithreaded miss, give this worker a short contiguous run.
    // This amortizes dispatch and separates small hot objects belonging to
    // different workers. The low nibble holds the number still available.
    fn prime(&self, tid: u32, start: u64, class: u64, room: u64) -> u64 {
        if self.caches.len() < 2 {
            return 0;
        }
        let Some(pool) = &self.pool else { return 0 };
        let mut used = 0;
        let count = 128u64.div_ceil(class);
        let bytes = count * class;
        if class <= 128
            && bytes <= room
            && let Some((_, cache)) = self.caches.iter().rev().find(|(id, _)| *id == tid)
            && let Some(run) = cache.run(class)
            && run.load(Ordering::Relaxed) == 0
            && pool.slot::<true>(start + bytes).is_some()
        {
            run.store(start | count, Ordering::Release);
            used = bytes;
        }
        let bin = pool.bin(class);
        let count = bin.batch(class).min((room - used) / class);
        if count != 0 && pool.slot::<true>(start + used + count * class).is_some() {
            let first = start + used;
            used += bin.extend(count as usize, |i| first + i as u64 * class) as u64 * class;
        }
        used
    }

    pub(super) fn next_live(&self, after: u64) -> Option<Block> {
        let pool = self.pool.as_ref()?;
        let first = (after.saturating_sub(pool.origin) / 16) as usize;
        let pages = pool
            .regions
            .iter()
            .enumerate()
            .skip(first / SLOTS / REGION_PAGES)
            .filter_map(|(i, region)| Some((i * REGION_PAGES, region.get()?)))
            .flat_map(|(start, pages)| {
                let skip = (first / SLOTS).saturating_sub(start);
                pages
                    .iter()
                    .enumerate()
                    .skip(skip)
                    .map(move |(i, page)| (start + i, page))
            });
        for (page, entries) in pages {
            let Some(entries) = entries.get() else {
                continue;
            };
            for i in first.max(page * SLOTS)..(page + 1) * SLOTS {
                let value = entries[Pool::index(i)].load(Ordering::Acquire);
                // The low nibble of an offset-aligned address is in the
                // packed displacement. One load gives a coherent snapshot.
                let addr = pool.origin + i as u64 * 16 + ((value >> 32) & 15);
                if addr > after
                    && let Some(block) = Block::unpack(addr, value)
                {
                    return Some(block);
                }
            }
        }
        None
    }

    pub(super) fn visit_cached(&self, mut visit: impl FnMut(u64, u64)) {
        let Some(pool) = &self.pool else { return };
        for (_, cache) in &self.caches {
            cache.visit(false, &mut visit);
        }
        pool.visit_returns(false, &mut visit);
    }

    fn drain(&mut self, mut release: impl FnMut(u64, u64)) {
        // Retain the last reference until any blocks owned by a retired
        // guest thread have made it back to the serialized allocator.
        self.caches.retain(|(_, cache)| {
            cache.visit(true, &mut release);
            Arc::strong_count(cache) > 1
        });
        if let Some(pool) = &self.pool {
            pool.visit_returns(true, &mut release);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untrained_calls_reuse_only_the_receiving_threads_free_block() -> Result<()> {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let private = sys.create_heap(&mut img, 0, 0, PAGE)?;
        let caches = [Arc::default(), Arc::default()];
        let mut views = [Private::default(), Private::default()];
        for (i, (cache, view)) in caches.iter().zip(&mut views).enumerate() {
            img.tid = i as u32 + 1;
            sys.attach_heap(&img, cache);
            sys.prepare_private(view, img.tid);
        }
        let mut cpu = Cpu::default();
        for handle in [img.process_heap(), private] {
            cpu.gpr[1] = handle;
            cpu.gpr[2] = 8;
            cpu.gpr[8] = 59;
            img.tid = 1;
            let a = sys.private_heap("HeapAlloc", &cpu, &mut img)?;
            img.put64(a, u64::MAX)?;
            cpu.gpr[8] = a;
            img.tid = 2;
            assert_eq!(sys.private_heap("HeapFree", &cpu, &mut img)?, 1);
            assert_eq!(sys.private_heap("HeapValidate", &cpu, &mut img)?, 0);
            cpu.gpr[8] = 60;
            img.tid = 1;
            assert_ne!(sys.private_heap("HeapAlloc", &cpu, &mut img)?, a);
            img.tid = 2;
            assert_eq!(sys.private_heap("HeapAlloc", &cpu, &mut img)?, a);
            cpu.gpr[8] = a;
            assert_eq!(img.read64(a)?, 0);
            assert_eq!(sys.private_heap("HeapSize", &cpu, &mut img)?, 60);
            assert_eq!(sys.private_heap("HeapValidate", &cpu, &mut img)?, 1);
        }
        Ok(())
    }

    #[test]
    fn cached_runs_drain_before_in_place_growth_and_after_worker_exit() -> Result<()> {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let private = sys.create_heap(&mut img, 0, 0, PAGE)?;
        let mut caches = [Arc::default(), Arc::default()];
        let mut views = [Private::default(), Private::default()];
        for (i, (cache, view)) in caches.iter_mut().zip(&mut views).enumerate() {
            img.tid = i as u32 + 1;
            sys.attach_heap(&img, cache);
            sys.prepare_private(view, img.tid);
        }
        let process = img.process_heap();
        let mut cpu = Cpu::default();
        for handle in [process, private] {
            cpu.gpr[1] = handle;
            cpu.gpr[2] = 0;
            cpu.gpr[8] = 64;
            img.tid = 1;
            let a = sys.private_heap("HeapAlloc", &cpu, &mut img)?;
            img.tid = 2;
            let b = sys.private_heap("HeapAlloc", &cpu, &mut img)?;
            assert_eq!(b, a + 192);
            let (pool, cache) = if handle == process {
                (sys.fast_heap.pool.as_deref().unwrap(), caches[0].as_ref())
            } else {
                views[0].get(handle).unwrap()
            };
            assert_eq!(pool.refill(64, cache), Some(a + 64));
            assert_eq!(
                cache.run(64).unwrap().load(Ordering::Acquire),
                (a + 128) | 1
            );
            img.put64(b, 0xfeed)?;
            cpu.gpr[2] = IN_PLACE.into();
            cpu.gpr[8] = a;
            cpu.gpr[9] = 192;
            assert_eq!(sys.private_heap("HeapReAlloc", &cpu, &mut img)?, a);
            assert_eq!(img.read64(b)?, 0xfeed);
            assert_eq!(sys.private_heap("HeapSize", &cpu, &mut img)?, 192);
        }
        drop(caches);
        drop(views);
        sys.drain_threads();
        assert!(sys.fast_heap.caches.is_empty());
        let heap = sys.private_heaps.get_mut(&private).unwrap();
        heap.drain_private();
        assert!(heap.native.caches.is_empty());
        assert_eq!(heap.best_fit(PAGE - 16 - 256), Some(private + 16 + 256));
        Ok(())
    }

    #[test]
    fn extended_heap_bursts_cross_threads_and_drain_exactly_once() -> Result<()> {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let first = Arc::default();
        let second = Arc::default();
        let pool = sys.attach_heap(&img, &first);
        img.tid += 1;
        sys.attach_heap(&img, &second);
        img.tid -= 1;
        sys.heap_end = sys.heap;
        let mut cpu = Cpu::default();
        cpu.gpr[1] = 24;
        cpu.gpr[2] = 16;
        let mut live = BTreeSet::new();
        for _ in 0..512 {
            let addr = sys.crt_heap(Op::AlignedAlloc, &cpu, &mut img)?;
            assert!(live.insert(addr));
            assert_eq!(pool.get(addr).unwrap().size, 24);
        }
        assert_eq!(
            sys.fast_heap.next_live(0).unwrap().addr(),
            *live.first().unwrap()
        );
        for &addr in &live {
            pool.recycle(addr, &first).unwrap();
        }
        assert!(sys.fast_heap.next_live(0).is_none());
        let mut reused = BTreeSet::new();
        for _ in 0..511 {
            let addr = pool.refill(32, &second).unwrap();
            assert_eq!(second.slot(32).unwrap().swap(0, Ordering::Acquire), addr);
            assert!(live.contains(&addr) && reused.insert(addr));
            let mut block = Block::new(24, 16, 0).unwrap();
            block.place(addr, 16, 0);
            pool.put(block);
        }
        // Whatever is left was reserved ahead and never handed out.
        let mut spare = Vec::new();
        while let Some(addr) = pool.refill(32, &second) {
            assert_eq!(second.slot(32).unwrap().swap(0, Ordering::Acquire), addr);
            assert!(!live.contains(&addr));
            spare.push(addr);
        }
        assert!(!spare.is_empty() && spare.len() < 64);
        assert_eq!(pool.bin(32).extend(spare.len(), |i| spare[i]), spare.len());
        for addr in reused {
            pool.recycle(addr, &second).unwrap();
        }
        let mut cached = BTreeSet::new();
        sys.fast_heap.visit_cached(|addr, class| {
            assert_eq!(class, 32);
            assert!(cached.insert(addr));
        });
        assert!(cached.is_superset(&live));
        sys.drain_threads();
        let drained = &sys.recycled[&32];
        assert_eq!(drained.len(), cached.len());
        assert_eq!(drained.iter().copied().collect::<BTreeSet<_>>(), cached);
        Ok(())
    }

    #[test]
    fn multi_page_burst_reserves_extra_capacity_once_and_rolls_back_on_full() {
        let pool = Pool::new(0x10000, 0x10000, 1024);
        let cache = Cache::default();
        let mut block = Block::new(4096, 64, 0).unwrap();
        let class = block.class();
        let limit = (BIN as u64 / class).max(32);
        // One more block fits in the private slot.
        for i in 0..limit + 2 {
            block.place(0x10010 + i * class, 64, 0);
            pool.put(block);
            assert_eq!(pool.recycle(block.addr(), &cache).is_some(), i <= limit);
        }
        assert_eq!(pool.get(block.addr()), Some(block));
        assert_eq!(
            pool.extra_bytes.load(Ordering::Relaxed),
            (64 << 20) - (limit - 32768 / class) as usize * class as usize
        );
        let mut seen = BTreeSet::new();
        let slot = cache.slot(class).unwrap();
        for _ in 0..=limit {
            let base = slot.swap(0, Ordering::Acquire);
            assert!(base != 0 && base != block.base && seen.insert(base));
            pool.refill(class, &cache);
        }
        assert_eq!(slot.load(Ordering::Acquire), 0);
    }

    #[test]
    fn only_one_thread_can_claim_an_offset_block() {
        let pool = Pool::new(0x10000, 0x10000, 2);
        let mut block = Block::new(37, 64, 3).unwrap();
        block.place(0x10010, 64, 3);
        let addr = block.addr();
        assert_eq!((addr + 3) & 63, 0);
        pool.put(block);
        assert_eq!(pool.take(addr - 1), None);
        assert_eq!(pool.get(addr), Some(block));
        let caches: [Cache; 8] = std::array::from_fn(|_| Cache::default());
        let start = std::sync::Barrier::new(caches.len());
        std::thread::scope(|scope| {
            let (start, pool) = (&start, &pool);
            for cache in &caches {
                scope.spawn(move || {
                    start.wait();
                    pool.recycle(addr, cache);
                });
            }
        });
        let cached = caches
            .iter()
            .map(|cache| cache.slot(block.class()).unwrap().load(Ordering::Acquire))
            .filter(|&ptr| ptr != 0)
            .collect::<Vec<_>>();
        assert_eq!(cached, [block.base]);
        assert_eq!(pool.get(addr), None);
    }
}

#[test]
fn large_aligned_metadata_retains_size_padding_and_base() {
    assert!(Block::new(*LIMIT + 1, 16, 0).is_none());
    for (size, align) in [(*LIMIT, 16), (*LIMIT - 16, 32), (16384, 32)] {
        let Some(mut block) = Block::new(size, align, 0) else {
            assert_eq!((*LIMIT, size, align), (MAX, 16384, 32));
            continue;
        };
        block.place(0x10010, align, 0);
        assert_eq!(Block::unpack(block.addr(), block.pack()), Some(block));
        assert_eq!(block.addr() % align, 0);
        assert!(block.addr() + size <= block.base + block.class());
    }
}
