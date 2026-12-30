use super::*;
use std::cell::{Cell, OnceCell};
use std::sync::{
    Arc, PoisonError, RwLock,
    atomic::{AtomicU64, Ordering},
};

struct Buffer {
    len: u64,
    // Where its heap ends.
    end: u64,
    kind: u32,
    serial: u64,
    // The upload slot, or zero.
    upload: u32,
}

impl Buffer {
    fn input(&self, handle: u64, local: u32) -> Option<(u32, Reference)> {
        match self.kind {
            UPLOAD => Some((self.upload, Reference::default())),
            DEFAULT => Some((
                local,
                Reference {
                    handle,
                    serial: self.serial,
                },
            )),
            _ => None,
        }
    }
}

const REGIONS: usize = 256;
const REGION: u64 = 64 << 20;
// Two recent placements per set. Vertex streams and indices often alternate
// between colliding pages. Keep the table private and allocate it off the stack.
const SETS: usize = 2048;

/// The buffers by GPU address, for threads that do not have the device.
pub(in crate::win::d3d12) struct Addresses {
    buffers: RwLock<BTreeMap<(u64, u64), Buffer>>,
    // One generation per group of placement bases. Collisions only cause misses.
    regions: Arc<[AtomicU64; REGIONS]>,
}

impl Default for Addresses {
    fn default() -> Self {
        Self {
            buffers: RwLock::default(),
            regions: Arc::new(std::array::from_fn(|_| AtomicU64::new(0))),
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Entry {
    base: u64,
    end: u64,
    last: u64,
    generation: u64,
    local: u32,
    slot: u32,
    binding: Reference,
}

struct Cache {
    regions: Arc<[AtomicU64; REGIONS]>,
    entries: Box<[[Cell<Entry>; 2]]>,
}

/// Private to the thread converting lists. The device itself never allocates it.
#[derive(Default)]
pub(in crate::win::d3d12) struct Inputs(OnceCell<Cache>);

impl Inputs {
    #[inline]
    fn lookup(
        &self,
        addresses: &Addresses,
        start: u64,
        end: u64,
        local: u32,
        common: bool,
    ) -> Option<(u64, u32, Reference)> {
        let cache = self.0.get_or_init(|| Cache {
            regions: addresses.regions.clone(),
            entries: vec![[Cell::default(), Cell::default()]; SETS].into_boxed_slice(),
        });
        let same = Arc::ptr_eq(&cache.regions, &addresses.regions);
        let probe = if common { end - 1 } else { start };
        // Probe the page used by the tree search. For a shared view that is
        // the last byte, often also in the page of the preceding index view.
        let pair = &cache.entries[bucket(probe)];
        for cell in pair {
            let hit = cell.get();
            if same
                && probe >= hit.base
                && probe <= hit.last
                && (common || end <= hit.end)
                && local == hit.local
                && hit.generation != u64::MAX
                && hit.generation == addresses.generation(hit.base)
            {
                // Only a first candidate is cached. If the shared view starts
                // before it or runs out of room, the tree would reject it too.
                // A single view can still fit an older, longer alias.
                return (start >= hit.base && end <= hit.end).then_some((
                    hit.base,
                    hit.slot,
                    hit.binding,
                ));
            }
        }
        let buffers = addresses
            .buffers
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        for (rank, (&(base, id), buffer)) in buffers.range(..=(probe, u64::MAX)).rev().enumerate() {
            if start < base || start >= buffer.end {
                return None;
            }
            if end - base > buffer.len {
                if common {
                    return None;
                }
                continue;
            }
            let (slot, binding) = buffer.input(id, local)?;
            // No placement between this base and the probe may win instead.
            // Certify only the first candidate, with both ends in one region:
            // any alias that can supersede it must then change that generation.
            if same && rank == 0 && base / REGION == probe / REGION {
                let generation = addresses.generation(base);
                // A region with only aligned bases has no further placements
                // before the next alignment boundary. Bit zero records exceptions.
                let last = if generation & 1 == 0 {
                    probe | (ALIGN - 1)
                } else {
                    probe
                };
                pair[1].set(pair[0].get());
                pair[0].set(Entry {
                    base,
                    end: base + buffer.len,
                    last,
                    generation,
                    local,
                    slot,
                    binding,
                });
            }
            return Some((base, slot, binding));
        }
        None
    }

    pub(in crate::win::d3d12) fn input(
        &self,
        addresses: &Addresses,
        addr: u64,
        size: u32,
        align: u32,
        local: u32,
    ) -> Option<(u32, u32, Reference)> {
        if size == 0 || !addr.is_multiple_of(u64::from(align)) {
            return None;
        }
        let (base, slot, binding) = self.lookup(
            addresses,
            addr,
            addr.checked_add(size.into())?,
            local,
            false,
        )?;
        Some((slot, (addr - base) as u32, binding))
    }

    pub(in crate::win::d3d12) fn common_input(
        &self,
        addresses: &Addresses,
        start: u64,
        end: u64,
        local: u32,
    ) -> Option<(u64, u32, Reference)> {
        if start >= end {
            return None;
        }
        let result = self.lookup(addresses, start, end, local, true)?;
        (end - result.0 <= u32::MAX.into()).then_some(result)
    }
}

fn bucket(address: u64) -> usize {
    ((address / ALIGN).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> (64 - SETS.ilog2())) as usize
}

impl Addresses {
    fn generation(&self, base: u64) -> u64 {
        self.regions[(base / REGION) as usize % REGIONS].load(Ordering::Acquire)
    }

    fn invalidate(&self, base: u64) {
        let generation = &self.regions[(base / REGION) as usize % REGIONS];
        // The write lock serializes all publishers.
        // Keep bit zero set once an unaligned placement has appeared.
        let next = generation.load(Ordering::Relaxed).saturating_add(2)
            | u64::from(!base.is_multiple_of(ALIGN));
        generation.store(next, Ordering::Release);
    }

    /// Finds the buffer that holds a range, like `Memory::address_range`.
    fn find<R>(
        &self,
        addr: u64,
        len: u64,
        found: impl FnOnce(u64, u64, &Buffer) -> R,
    ) -> Option<R> {
        let buffers = self.buffers.read().unwrap_or_else(PoisonError::into_inner);
        for (&(base, id), buffer) in buffers.range(..=(addr, u64::MAX)).rev() {
            if addr >= buffer.end {
                break;
            }
            let offset = addr - base;
            if len != 0 && offset <= buffer.len && len <= buffer.len - offset {
                return Some(found(offset, id, buffer));
            }
        }
        None
    }

    pub(in crate::win::d3d12) fn locate(&self, addr: u64, len: u64, align: u64) -> bool {
        addr.is_multiple_of(align)
            && self.find(addr, len, |_, _, buffer| buffer.kind != READBACK) == Some(true)
    }

    pub(super) fn immediate(&self, addr: u64) -> Option<(Reference, u64)> {
        self.find(addr, 4, |offset, handle, buffer| {
            let dst = Reference {
                handle,
                serial: buffer.serial,
            };
            (buffer.kind != UPLOAD).then_some((dst, offset))
        })?
    }

    /// The bytes from an address to the end of its buffer.
    pub(in crate::win::d3d12) fn room(&self, addr: u64) -> Option<u64> {
        self.find(addr, 1, |offset, _, buffer| buffer.len - offset)
    }

    pub(super) fn add(&self, gpu: u64, id: u64, block: &Block, region: &Region, upload: u32) {
        let buffer = Buffer {
            len: region.len,
            end: block.gpu + block.desc.size,
            kind: block.desc.props[0],
            serial: region.serial,
            upload,
        };
        let mut buffers = self.buffers.write().unwrap_or_else(PoisonError::into_inner);
        buffers.insert((gpu, id), buffer);
        self.invalidate(gpu);
    }

    pub(super) fn remove(&self, gpu: u64, id: u64) {
        let mut buffers = self.buffers.write().unwrap_or_else(PoisonError::into_inner);
        buffers.remove(&(gpu, id));
        self.invalidate(gpu);
    }
}

#[test]
fn shared_vertex_ranges_preserve_aliases_and_upload_slots() {
    let m = Memory::uav_fixture();
    let buffers = Addresses::default();
    let inputs = Inputs::default();
    let base = m.blocks[&1].gpu;
    let local = u32::MAX;
    let range = || inputs.common_input(&buffers, base + 32, base + 8192, local);
    buffers.add(base, 1, &m.blocks[&1], &m.regions[&1], 0);
    let (start, slot, binding) = range().unwrap();
    assert_eq!(
        (start, slot, binding.handle, binding.serial),
        (base, local, 1, m.regions[&1].serial)
    );
    assert!(
        inputs
            .common_input(&buffers, base, base + 8193, local)
            .is_none()
    );

    // A shorter alias wins for just one stream, even at the same base.
    for alias in [base, base + 1024] {
        buffers.add(alias, 2, &m.blocks[&1], &m.regions[&2], 0);
        assert!(range().is_none());
        assert_eq!(
            inputs
                .input(&buffers, alias, 32, 1, local)
                .unwrap()
                .2
                .handle,
            2
        );
        assert_eq!(
            inputs
                .input(&buffers, base + 8000, 32, 1, local)
                .unwrap()
                .2
                .handle,
            1
        );
        buffers.remove(alias, 2);
        assert!(range().is_some());
    }
    let upload = m.blocks[&4].gpu;
    buffers.add(upload, 4, &m.blocks[&4], &m.regions[&4], 7);
    let (start, slot, binding) = inputs
        .common_input(&buffers, upload + 16, upload + 64, local)
        .unwrap();
    assert_eq!((start, slot, binding.handle), (upload, 7, 0));
    assert!(
        inputs
            .common_input(&buffers, base, upload + 64, local)
            .is_none()
    );
}

#[test]
fn cached_inputs_track_replacements_regions_and_unaligned_aliases() {
    let mut m = Memory::uav_fixture();
    let buffers = Addresses::default();
    let inputs = Inputs::default();
    let base = REGION - ALIGN;
    let block = m.blocks.get_mut(&1).unwrap();
    block.gpu = base;
    block.desc.size = 2 * ALIGN;
    let r = m.regions.get_mut(&1).unwrap();
    r.len = 2 * ALIGN;
    buffers.add(base, 1, block, r, 0);
    let read = |addr| inputs.input(&buffers, addr, 4, 4, 42).unwrap().2;
    assert_eq!(read(base).handle, 1);
    assert!(inputs.input(&buffers, base + 1, 4, 4, 42).is_none());
    assert_eq!(read(REGION).handle, 1);
    let serial = r.serial + 1;
    r.serial = serial;
    buffers.add(base, 1, block, r, 0);
    assert_eq!(read(base).serial, serial);

    for alias in [REGION, base + 256] {
        buffers.add(alias, 2, block, &m.regions[&2], 0);
        assert_eq!(read(base).handle, 1);
        assert_eq!(read(alias).handle, 2);
        assert_eq!(read(alias + 5000).handle, 1);
        assert_eq!(read(alias).handle, 2);
        buffers.remove(alias, 2);
        assert_eq!(read(alias).handle, 1);
    }
    buffers.remove(base, 1);
    assert!(inputs.input(&buffers, base, 4, 1, 42).is_none());
    m.blocks.get_mut(&4).unwrap().gpu = base;
    for slot in [7, 13] {
        buffers.add(base, 1, &m.blocks[&4], &m.regions[&4], slot);
        assert_eq!(inputs.input(&buffers, base, 4, 1, 42).unwrap().0, slot);
    }
}

#[test]
fn converters_observe_each_published_owner() {
    let buffers = Addresses::default();
    let barrier = std::sync::Barrier::new(3);
    let base = ALIGN;
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                let inputs = Inputs::default();
                let mut valid = true;
                for serial in 1..=100 {
                    barrier.wait();
                    let result = inputs.input(&buffers, base, 32, 1, 0);
                    barrier.wait();
                    valid &= result.is_some_and(|(_, _, binding)| binding.serial == serial);
                }
                assert!(valid);
            });
        }
        let mut m = Memory::uav_fixture();
        for serial in 1..=100 {
            let r = m.regions.get_mut(&1).unwrap();
            r.serial = serial;
            buffers.add(base, 1, &m.blocks[&1], r, 0);
            barrier.wait();
            barrier.wait();
        }
    });
}

#[test]
fn colliding_input_pages_keep_independent_owners() {
    let mut m = Memory::uav_fixture();
    let buffers = Addresses::default();
    let inputs = Inputs::default();
    let base = m.blocks[&1].gpu;
    let other = (2..)
        .map(|page| page * ALIGN)
        .find(|&addr| bucket(addr) == bucket(base) && addr / REGION != base / REGION)
        .unwrap();
    m.blocks.get_mut(&4).unwrap().gpu = other;
    buffers.add(base, 1, &m.blocks[&1], &m.regions[&1], 0);
    buffers.add(other, 4, &m.blocks[&4], &m.regions[&4], 7);
    let read = |addr| inputs.input(&buffers, addr, 4, 4, 42).unwrap();
    assert_eq!(read(base).2.handle, 1);
    assert_eq!(read(other).0, 7);
    let pair = &inputs.0.get().unwrap().entries[bucket(base)];
    assert_eq!(pair[1].get().base, base);
    assert_eq!(read(base).2.handle, 1);

    // The second entry must see removal, a new serial and a shorter alias.
    buffers.remove(base, 1);
    assert!(inputs.input(&buffers, base, 4, 4, 42).is_none());
    m.regions.get_mut(&1).unwrap().serial += 1;
    buffers.add(base, 1, &m.blocks[&1], &m.regions[&1], 0);
    assert_eq!(read(base).2.serial, m.regions[&1].serial);
    buffers.add(base + 128, 2, &m.blocks[&1], &m.regions[&2], 0);
    assert_eq!(read(base + 128).2.handle, 2);
    assert!(
        inputs
            .common_input(&buffers, base, base + 132, 42)
            .is_none()
    );
    assert_eq!(
        inputs
            .input(&buffers, base + 128, 5000, 4, 42)
            .unwrap()
            .2
            .handle,
        1
    );
    assert_eq!(read(other).0, 7);
}

#[test]
fn shared_views_probe_the_last_page_and_respect_its_aliases() {
    let mut m = Memory::uav_fixture();
    let buffers = Addresses::default();
    let inputs = Inputs::default();
    let block = m.blocks.get_mut(&1).unwrap();
    block.desc.size = 2 * ALIGN;
    let base = block.gpu;
    let last = base + 2 * ALIGN;
    let region = m.regions.get_mut(&1).unwrap();
    region.len = 2 * ALIGN;
    buffers.add(base, 1, block, region, 0);
    let shared = || inputs.common_input(&buffers, base, last, 42);
    assert_eq!(shared().unwrap().2.handle, 1);
    assert_eq!(
        inputs.0.get().unwrap().entries[bucket(last - 1)][0]
            .get()
            .base,
        base
    );
    buffers.add(base + ALIGN, 2, block, &m.regions[&2], 0);
    assert_eq!(
        inputs
            .input(&buffers, base + ALIGN, 4, 4, 42)
            .unwrap()
            .2
            .handle,
        2
    );
    assert!(shared().is_none());
    assert_eq!(
        inputs.input(&buffers, last - 4, 4, 4, 42).unwrap().2.handle,
        1
    );
    buffers.remove(base + ALIGN, 2);
    assert_eq!(shared().unwrap().2.handle, 1);
    assert!(inputs.common_input(&buffers, base, last + 1, 42).is_none());
}
