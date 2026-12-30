// Descriptors of shader model 6.6 heaps. The native side keeps the sets of each
// bound heap. This side follows the guest's writes, so a draw costs nothing more
// when the heap did not change.
use super::*;
use crate::hash::NumberSet;
use crate::win::DESCRIPTOR_BYTES12 as STRIDE;
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

pub(super) const CLASSES: u32 = 9;
const IMAGES: u32 = 0;
const SAMPLERS: u32 = 7;
const LIMIT: usize = 4;
/// Groups of descriptors to write before someone else may want the device.
const GLIMPSE: usize = 8;

pub(super) fn class(kind: u32, descriptor: u32) -> Option<u32> {
    Some(match (kind, descriptor) {
        (0, 2) => 0,
        (0, 4) => 1,
        (0, 7) => 2,
        (1, 3) => 3,
        (1, 5) => 4,
        (1, 7) => 5,
        (2, 6) => 6,
        (3, 0) => SAMPLERS,
        (4, 7) => 8,
        _ => return None,
    })
}

// A view can feed a data register and its counter.
fn classes(d: &[u32; 16], native_null: bool) -> [Option<(u32, u32, u32)>; 2] {
    let first = match d[0] {
        _ if d[0] != 4 && d[2] == 0 && d[3] == 0 && (native_null || !matches!(d[0], 1 | 2)) => None,
        2 if d[5] == 1 && matches!(d[4], 0 | 39) => Some((5, 1, 7)),
        2 if d[5] == 1 => Some((4, 1, 5)),
        1 if d[5] != 1 => Some((0, 0, 2)),
        1 if matches!(d[4], 0 | 39) => Some((2, 0, 7)),
        1 => Some((1, 0, 4)),
        2 if d[5] != 1 => Some((3, 1, 3)),
        3 => Some((6, 2, 6)),
        4 => Some((SAMPLERS, 3, 0)),
        5 => Some((5, 1, 7)),
        6..=8 => Some((4, 1, 5)),
        _ => None,
    };
    let counter = d[0] == 5 && (d[10] != 0 || d[11] != 0);
    [first, counter.then_some((8, 4, 7))]
}

/// Moves the linked heap arrays and their page maps to the shared layouts. The
/// one of the resources has the sampled images at the binding `images`, and the
/// samplers have a set of their own.
pub(super) fn relocate(
    words: &mut [u32],
    slots: &[Binding],
    maps: &[(u32, u32)],
    images: u32,
) -> Result<()> {
    let mut at = 5;
    let (mut shared, mut samplers) = (Vec::new(), Vec::new());
    for pass in 0..3 {
        at = 5;
        while at < words.len() {
            let n = (words[at] >> 16) as usize;
            if n == 0 || at + n > words.len() {
                return Err("truncated SPIR-V heap decoration".into());
            }
            match words[at] & 65535 {
                54 => break,
                71 if n == 4 && pass == 0 && words[at + 2] == 34 && words[at + 3] == 1 => {
                    shared.push(words[at + 1]);
                }
                71 if n == 4
                    && pass == 1
                    && words[at + 2] == 33
                    && shared.contains(&words[at + 1]) =>
                {
                    let binding = words[at + 3];
                    let (slot, base) = match maps.iter().find(|(_, map)| *map == binding) {
                        Some(&(slot, _)) => (slot, CLASSES),
                        None => (binding, 0),
                    };
                    let b = slots.get(slot as usize).ok_or("missing heap binding")?;
                    let class = class(b.kind, b.descriptor);
                    if class == Some(SAMPLERS) {
                        samplers.push(words[at + 1]);
                    }
                    words[at + 3] = match class {
                        Some(IMAGES) if base == 0 => images,
                        Some(class) => base + class,
                        None => return Err("unknown heap descriptor".into()),
                    };
                }
                71 if n == 4
                    && pass == 2
                    && words[at + 2] == 34
                    && samplers.contains(&words[at + 1]) =>
                {
                    words[at + 3] = 2;
                }
                _ => {}
            }
            at += n;
        }
    }
    debug_assert!(at >= 5);
    Ok(())
}

unsafe extern "C" {
    fn black_resident_support12(gpu: *mut c_void) -> i32;
    fn black_resident_skew12(gpu: *mut c_void) -> i32;
    fn black_resident_map12(gpu: *mut c_void) -> i32;
    fn black_resident_samplers12(gpu: *mut c_void) -> i32;
    fn black_resident_images12(gpu: *mut c_void, largest: u32) -> u32;
    fn black_resident_binding12(gpu: *mut c_void) -> u32;
    fn black_resident_state12(gpu: *mut c_void, out: *mut u64) -> i32;
    fn black_resident_open12(gpu: *mut c_void, side: u32, count: u32, out: *mut *mut c_void)
    -> i32;
    fn black_resident_close12(gpu: *mut c_void, heap: *mut c_void) -> i32;
    fn black_resident_ahead12(gpu: *mut c_void, heap: *mut c_void, on: i32) -> i32;
    fn black_resident_stale12(heap: *mut c_void, out: *mut *const u32, count: *mut u32) -> i32;
    fn black_resident_write12(
        gpu: *mut c_void,
        heap: *mut c_void,
        class: u32,
        index: u32,
        item: *const Bound12,
        key: *const Descriptor,
        element: *mut u32,
    ) -> i32;
    fn black_resident_reuse12(
        gpu: *mut c_void,
        heap: *mut c_void,
        class: u32,
        index: u32,
        key: *const Descriptor,
    ) -> i32;
}

pub(super) fn supported(raw: *mut c_void) -> bool {
    unsafe { black_resident_support12(raw) != 0 }
}

/// Whether map entries carry the elements before an unaligned buffer view.
pub(super) fn skewed(raw: *mut c_void) -> bool {
    unsafe { black_resident_skew12(raw) != 0 }
}

/// Where a shader finds the array element of a heap index.
pub(super) fn lookup(raw: *mut c_void) -> pages::Lookup {
    match unsafe { black_resident_map12(raw) } {
        0 => pages::Lookup::Paged,
        1 => pages::Lookup::Clamped,
        _ => pages::Lookup::Flat,
    }
}

/// Whether the heap index of a sampler is its array element.
pub(super) fn direct_samplers(raw: *mut c_void) -> bool {
    unsafe { black_resident_samplers12(raw) != 0 }
}

/// How many elements a shader selects with the heap index of a sampled image,
/// or zero if it needs the map. The heaps that exist at the first call decide.
pub(super) fn direct_images(raw: *mut c_void) -> u32 {
    unsafe { black_resident_images12(raw, roots::LARGEST_HEAP.load(Relaxed)) }
}

pub(super) fn image_binding(raw: *mut c_void) -> u32 {
    unsafe { black_resident_binding12(raw) }
}

/// The sets of the resource heap and of the sampler heap.
pub(super) type Sets = [*mut c_void; 2];

type Descriptor = [u32; 16];
const _: () = assert!(std::mem::size_of::<Descriptor>() as u64 == STRIDE);

/// The descriptors of one group, as last written to the set.
struct Page {
    held: u64,
    items: [Descriptor; 64],
}

#[derive(Default)]
struct Side {
    groups: roots::Seen,
    pages: Vec<Option<Box<Page>>>,
}

impl Side {
    fn get(&self, index: u32) -> Option<&Descriptor> {
        let page = self.pages.get(index as usize / 64)?.as_ref()?;
        (page.held >> (index % 64) & 1 != 0).then(|| &page.items[index as usize % 64])
    }

    fn insert(&mut self, index: u32, d: Descriptor) -> Option<Descriptor> {
        let old = self.get(index).copied();
        let at = index as usize / 64;
        if self.pages.len() <= at {
            self.pages.resize_with(at + 1, || None);
        }
        let page = self.pages[at].get_or_insert_with(|| {
            Box::new(Page {
                held: 0,
                items: [[0; 16]; 64],
            })
        });
        page.held |= 1 << (index % 64);
        page.items[index as usize % 64] = d;
        old
    }

    fn compare(&self, first: u32, bits: u64, data: &[u8], out: &mut Vec<(u32, Descriptor)>) {
        compare(&self.pages, first, bits, data, out);
    }

    fn live(&self) -> impl Iterator<Item = (u32, Descriptor)> + '_ {
        let pages = self.pages.iter().zip((0..).step_by(64));
        pages
            .filter_map(|(p, first)| Some((p.as_ref()?, first)))
            .flat_map(|(page, first)| {
                (0..64)
                    .filter(|bit| page.held >> bit & 1 != 0)
                    .map(move |bit| (first + bit, page.items[bit as usize]))
            })
    }
}

/// Adds the descriptors of a group whose bytes differ from the held ones.
fn compare(
    pages: &[Option<Box<Page>>],
    first: u32,
    bits: u64,
    data: &[u8],
    out: &mut Vec<(u32, Descriptor)>,
) {
    let page = pages.get(first as usize / 64).and_then(|p| p.as_ref());
    let mut pending = bits;
    while pending != 0 {
        let bit = pending.trailing_zeros() as usize;
        pending &= pending - 1;
        let Some(new) = data.as_chunks::<64>().0.get(bit) else {
            return;
        };
        let d: Descriptor =
            std::array::from_fn(|i| u32::from_le_bytes(new[i * 4..i * 4 + 4].try_into().unwrap()));
        if page.is_none_or(|p| p.held >> bit & 1 == 0 || p.items[bit] != d) {
            out.push((first + bit as u32, d));
        }
    }
}

// Table arrays follow groups of 64, the granularity of the heap's write
// counters. A direct heap access makes the whole side visible permanently.
#[derive(Default)]
struct Watch {
    whole: bool,
    groups: Vec<Range<u32>>,
}

impl Watch {
    fn include(&mut self, seen: &mut roots::Seen, whole: bool, ranges: &[Range<u32>]) -> bool {
        if self.whole {
            return false;
        }
        if whole {
            self.whole = true;
            *seen = roots::Seen::default();
            return true;
        }
        let mut changed = false;
        for range in ranges {
            let mut span = range.start / 64..range.end.div_ceil(64);
            let at = self.groups.partition_point(|r| r.end < span.start);
            if self
                .groups
                .get(at)
                .is_some_and(|r| r.start <= span.start && r.end >= span.end)
            {
                continue;
            }
            let mut next = span.start;
            let mut end = at;
            while let Some(r) = self.groups.get(end).filter(|r| r.start <= span.end) {
                seen.revisit(next..r.start);
                next = r.end;
                span.start = span.start.min(r.start);
                span.end = span.end.max(r.end);
                end += 1;
            }
            seen.revisit(next..span.end);
            self.groups.splice(at..end, [span]);
            changed = true;
        }
        changed
    }

    fn contains(&self, first: u32) -> bool {
        let group = first / 64;
        self.whole
            || self
                .groups
                .get(self.groups.partition_point(|r| r.end <= group))
                .is_some_and(|r| r.start <= group)
    }
}

struct Resident {
    raw: *mut c_void,
    gpu: *mut c_void,
    side: usize, // 0 for resources, 1 for samplers
    key: (u64, u64),
    used: u64,
    epoch: u64,
    batch: u64,
    list: u64,
    items: Side,
    watch: Watch,
    // Upload memory is copied for each batch and command list that reads it.
    uploads: BTreeMap<u32, ()>,
    // Descriptors of resources whose memory the host has not created yet.
    // While a program still records, also those that need an open batch.
    unbacked: NumberSet<u32>,
    // Constant buffer views name only an address, where a buffer may appear
    // later without another write to the heap.
    missing: NumberSet<u32>,
    buffers: u64,
    ahead: bool,
    native_null: bool,
    windows: [Vec<[u32; 2]>; 2],
    clamps: BTreeMap<u32, lod::Clamp>,
    counts: [u64; 2],
}

/// Sets of the heaps bound lately, kept across command lists.
#[derive(Default)]
pub(in crate::win::d3d12) struct Cache {
    list: Vec<Resident>,
    clock: u64,
    lists: u64,
    copies: Option<bool>,
    changed: Vec<(u32, Descriptor)>,
    pub(super) known: known::Known,
}

pub(in crate::win::d3d12) struct Context<'a, 'b> {
    pub image: &'a dyn Guest,
    pub uploads: &'a Uploads,
    pub surfaces: &'a surfaces::Surfaces,
    pub memory: &'b mut memory::Memory,
    /// Names the bytes that the current command list reads from upload memory.
    pub stamp: u64,
}

/// Lists of every device share one count, because devices can share a GPU.
static LISTS: AtomicU64 = AtomicU64::new(0);

/// Descriptors that found their element in the set, and those that needed one.
/// Then those of tables that an earlier command had resolved, and the others.
/// The last are arguments that a command left as the one before it had them.
static COUNTS: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

pub(in crate::win::d3d12) fn counts() -> [u64; 5] {
    [0, 1, 2, 3, 4].map(|i| COUNTS[i].load(Relaxed))
}

impl Cache {
    /// Upload memory may have changed since the previous command list. A list
    /// that waits while another one starts takes the later number, which is also
    /// valid: whatever is copied from then on was fixed before both started.
    pub(in crate::win::d3d12) fn begin(&mut self) {
        self.lists = LISTS.fetch_add(1, Relaxed) + 1;
        for (total, n) in COUNTS[2..].iter().zip(&mut self.known.counts) {
            total.fetch_add(std::mem::take(n), Relaxed);
        }
        self.copies
            .get_or_insert_with(|| std::env::var("BLACK_UPLOAD_STAMP12").as_deref() != Ok("0"));
    }

    /// Commands with the same stamp share the copies of upload memory. Zero
    /// makes each one compare the bytes.
    pub(super) fn stamp(&self) -> u64 {
        if self.copies == Some(true) {
            self.lists
        } else {
            0
        }
    }

    /// A resource that descriptors name is gone.
    pub(in crate::win::d3d12) fn forget(&mut self) {
        self.known.forget();
    }

    pub(super) fn clamps(&self, heap: *mut c_void, out: &mut Vec<lod::Clamp>) {
        if let Some(r) = self.list.iter().find(|r| r.raw == heap) {
            out.extend(r.clamps.values());
        }
    }

    pub(super) fn windows(&self, heap: *mut c_void) -> [&[[u32; 2]]; 2] {
        self.list
            .iter()
            .find(|r| r.raw == heap)
            .map_or([&[], &[]], |r| [&r.windows[0], &r.windows[1]])
    }

    pub(super) fn bind(
        &mut self,
        gpu: *mut c_void,
        tables: &roots::Tables,
        roots: &roots::Roots,
        whole: [bool; 2],
        wants: &[Range<u32>],
        cx: &mut Context<'_, '_>,
    ) -> Result<Sets> {
        self.clock += 1;
        let mut state = [0; 2];
        vk(
            unsafe { black_resident_state12(gpu, state.as_mut_ptr()) },
            "open D3D12 heap batch",
        )?;
        let [resources, samplers] = tables.heap_ids();
        Ok([
            self.update(gpu, (0, resources), state, roots, (whole[0], wants), cx)?,
            self.update(gpu, (1, samplers), state, roots, (whole[1], &[]), cx)?,
        ])
    }

    /// Brings the set of one heap up to date.
    fn update(
        &mut self,
        gpu: *mut c_void,
        (side, key): (usize, (u64, u64)),
        [epoch, batch]: [u64; 2],
        roots: &roots::Roots,
        (whole, ranges): (bool, &[Range<u32>]),
        cx: &mut Context<'_, '_>,
    ) -> Result<*mut c_void> {
        let same = |r: &Resident| (r.side, r.key, r.gpu) == (side, key, gpu);
        let at = match self.list.iter().position(same) {
            Some(at) => at,
            None => self.open(gpu, side, key, roots)?,
        };
        let r = &mut self.list[at];
        r.used = self.clock;
        // D3D12 fixes the descriptors that a list uses when the list executes, so
        // one look at the heap serves every command of the list.
        let added = r.watch.include(&mut r.items.groups, whole, ranges);
        let settled = !added && (epoch, batch, self.lists) == (r.epoch, r.batch, r.list);
        if !settled && key.0 != 0 {
            let (base, count, written) = roots.shader_heap(key, side as u32)?;
            if added || written.pending(&r.items.groups) {
                // A new view may get the handle that a released one had.
                let again = if side == 0 { r.stale()? } else { Vec::new() };
                r.unbacked.extend(again);
                self.changed.clear();
                let (seen, changed) = (&mut r.items.groups, &mut self.changed);
                let mut groups = Vec::new();
                written.changed(seen, |first, bits| {
                    if r.watch.contains(first) {
                        groups.push((first, bits));
                    }
                });
                for (first, bits) in groups {
                    let n = count.saturating_sub(first).min(64) as usize;
                    let data = cx
                        .image
                        .bytes(base + u64::from(first) * STRIDE, n * STRIDE as usize)?;
                    r.items.compare(first, bits, data, changed);
                }
                crate::timeline::note(
                    ["heap-changed", "sampler-changed"][side],
                    key.0,
                    changed.len() as u64,
                );
                for &(index, d) in &self.changed {
                    r.write(index, d, cx)?;
                }
            }
        }
        if side == 0 {
            r.refresh(epoch, settled, cx)?;
        }
        r.epoch = epoch;
        r.batch = batch;
        r.list = self.lists;
        r.count();
        Ok(r.raw)
    }

    /// Writes descriptors that the program has put into its heaps while it still
    /// records, so that the device does not wait for them later. D3D12 lets
    /// nobody change those that submitted work uses. Returns whether it left some
    /// that can follow at once.
    pub(in crate::win::d3d12) fn look_ahead(
        &mut self,
        gpu: *mut c_void,
        roots: &roots::Roots,
        cx: &mut Context<'_, '_>,
        stop: &dyn Fn() -> bool,
    ) -> Result<bool> {
        let mut more = false;
        let mut bytes = [0; 64 * STRIDE as usize];
        for r in &mut self.list {
            let Ok((base, count, written)) = roots.shader_heap(r.key, r.side as u32) else {
                continue;
            };
            if r.gpu != gpu || r.batch == 0 || !written.pending(&r.items.groups) {
                continue;
            }
            if unsafe { black_resident_ahead12(gpu, r.raw, 1) } == 0 {
                continue;
            }
            if r.side == 0 {
                let again = r.stale()?;
                r.unbacked.extend(again);
            }
            self.changed.clear();
            let (seen, changed) = (&mut r.items.groups, &mut self.changed);
            let mut groups = Vec::new();
            let mut fault = Ok(());
            let (mut pending, mut stopped) = (0, 0);
            written.visit(seen, |first, bits| {
                if !r.watch.contains(first) {
                    return true;
                }
                pending += 1;
                let halt = stop();
                stopped += u64::from(halt);
                let n = count.saturating_sub(first).min(64) as usize * STRIDE as usize;
                let taken = groups.len() < GLIMPSE
                    && !halt
                    && match cx.image.bytes(base + u64::from(first) * STRIDE, n) {
                        Ok(data) => written.read(first, data, &mut bytes[..n]),
                        Err(cause) => {
                            fault = Err(cause);
                            false
                        }
                    };
                if taken {
                    groups.push(first);
                    compare(&r.items.pages, first, bits, &bytes[..n], changed);
                }
                taken
            });
            fault?;
            crate::timeline::note("look", pending, stopped << 32 | groups.len() as u64);
            more |= groups.len() == GLIMPSE || stopped != 0;
            if !changed.is_empty() {
                crate::timeline::note("heap-ahead", r.key.0, changed.len() as u64);
            }
            r.ahead = true;
            let done = (self.changed.iter()).try_for_each(|&(index, d)| r.write(index, d, cx));
            r.ahead = false;
            r.count();
            unsafe { black_resident_ahead12(gpu, r.raw, 0) };
            done?;
        }
        Ok(more)
    }

    fn open(
        &mut self,
        gpu: *mut c_void,
        side: usize,
        key: (u64, u64),
        roots: &roots::Roots,
    ) -> Result<usize> {
        while self.list.iter().filter(|r| r.side == side).count() >= LIMIT {
            let (at, _) = self
                .list
                .iter()
                .enumerate()
                .filter(|(_, r)| r.side == side)
                .min_by_key(|(_, r)| r.used)
                .unwrap();
            let old = &self.list[at];
            if old.gpu == gpu && unsafe { black_resident_close12(gpu, old.raw) } != 0 {
                break; // still in flight, so keep one more
            }
            self.list.swap_remove(at);
        }
        let count = match key.0 {
            0 => 1,
            _ => roots.shader_heap(key, side as u32)?.1,
        };
        direct_images(gpu); // the set follows the answer, even if no shader asked yet
        let mut raw = std::ptr::null_mut();
        vk(
            unsafe { black_resident_open12(gpu, side as u32, count, &mut raw) },
            "open D3D12 heap descriptors",
        )?;
        self.list.push(Resident {
            raw,
            gpu,
            side,
            key,
            used: 0,
            epoch: 0,
            batch: 0,
            list: 0,
            items: Side::default(),
            watch: Watch::default(),
            uploads: BTreeMap::new(),
            unbacked: NumberSet::default(),
            missing: NumberSet::default(),
            buffers: 0,
            ahead: false,
            native_null: unsafe { black_null_descriptors12(gpu) } != 0,
            windows: Default::default(),
            clamps: BTreeMap::new(),
            counts: [0; 2],
        });
        Ok(self.list.len() - 1)
    }
}

impl Resident {
    fn count(&mut self) {
        for (all, count) in COUNTS.iter().zip(&mut self.counts) {
            if *count != 0 {
                all.fetch_add(std::mem::take(count), Relaxed);
            }
        }
    }

    /// The indices whose descriptor names an object released since the last call.
    fn stale(&mut self) -> Result<Vec<u32>> {
        let (mut list, mut count) = (std::ptr::null(), 0);
        vk(
            unsafe { black_resident_stale12(self.raw, &mut list, &mut count) },
            "find released D3D12 descriptors",
        )?;
        if count == 0 {
            return Ok(Vec::new());
        }
        // SAFETY: the native list lives until the next call.
        Ok(unsafe { std::slice::from_raw_parts(list, count as usize) }.to_vec())
    }

    /// Writes the descriptors again that the guest did not touch, but whose
    /// object is another one now.
    fn refresh(&mut self, epoch: u64, settled: bool, cx: &mut Context<'_, '_>) -> Result<()> {
        let mut again = self.stale()?;
        if !settled {
            again.extend(self.unbacked.drain());
        }
        if std::mem::replace(&mut self.buffers, cx.memory.buffers_made()) != self.buffers {
            again.extend(self.missing.drain());
        }
        if epoch != self.epoch {
            again = self.items.live().map(|(index, _)| index).collect();
        } else if !settled {
            if again.is_empty() && self.uploads.len() >= 64 && cx.stamp != 0 {
                return self.refresh_uploads(cx);
            }
            again.extend(self.uploads.keys());
        }
        for index in again {
            if let Some(&d) = self.items.get(index) {
                self.write(index, d, cx)?;
            }
        }
        Ok(())
    }

    // Each index is already an upload and the guest descriptor is unchanged.
    // Resolve repeated views once within this refresh only. The native side
    // still updates every index and owns the copies for the current batch.
    #[inline(never)]
    fn refresh_uploads(&mut self, cx: &mut Context<'_, '_>) -> Result<()> {
        let mut recent = [None; 64];
        let indices: Vec<_> = self.uploads.keys().copied().collect();
        for index in indices {
            if let Some(&d) = self.items.get(index) {
                let hash = (d[2] ^ d[3] ^ d[8] ^ d[9] ^ d[10]).wrapping_mul(0x9e37_79b9);
                let slot = &mut recent[(hash >> 26) as usize];
                self.apply(index, d, cx, Some(slot))?;
            }
        }
        Ok(())
    }

    fn write(&mut self, index: u32, d: Descriptor, cx: &mut Context<'_, '_>) -> Result<()> {
        // A group at the edge of an image table may contain unrelated
        // buffers. Clear an old image without making those buffers resident.
        let d = if !self.watch.whole && self.side == 0 && !(matches!(d[0], 1 | 2) && d[5] != 1) {
            if self.items.get(index).is_none() {
                return Ok(());
            }
            [0; 16]
        } else {
            d
        };
        let native_null = self.native_null;
        let next = classes(&d, native_null);
        if !self.clamps.is_empty() {
            self.clamps.remove(&index);
        }
        let old = self.items.insert(index, d);
        for (class, ..) in old.iter().flat_map(|d| classes(d, native_null)).flatten() {
            if !next.iter().flatten().any(|c| c.0 == class) {
                self.put(class, index, None, None)?;
            }
        }
        self.apply(index, d, cx, None)
    }

    // A slot is supplied only for indices already in uploads. Cache successful
    // reads of copied buffers, never a writable resource or a shortened CBV.
    fn apply(
        &mut self,
        index: u32,
        d: Descriptor,
        cx: &mut Context<'_, '_>,
        mut previous: Option<&mut Option<(Descriptor, Bound12)>>,
    ) -> Result<()> {
        let next = classes(&d, self.native_null);
        let mut upload = false;
        for &(class, kind, descriptor) in next.iter().flatten() {
            let clamped =
                class == IMAGES && surfaces::Surface::min_lod(d[4..14].try_into().unwrap()) != 0;
            let reused = !clamped
                && class != SAMPLERS
                && unsafe { black_resident_reuse12(self.gpu, self.raw, class, index, &d) != 0 };
            self.counts[usize::from(!reused)] += 1;
            if reused {
                continue;
            }
            let b = Binding {
                stage: 5,
                kind,
                descriptor,
                heap: 1,
                count: u32::MAX,
                ..Default::default()
            };
            let item = if let Some(Some((key, item))) = previous.as_deref()
                && *key == d
            {
                Ok(*item)
            } else if matches!(d[0], 1 | 2) && d[2] == 0 && d[3] == 0 {
                zero_view(self.gpu, &b, &d)
            } else {
                descriptor_item(&b, &d, true, true, (65536, 0), cx)
            };
            let written = item.and_then(|mut item| {
                let buffer = !matches!(class, 0 | 3 | SAMPLERS);
                let copied = buffer && item.sampler[3] == 0;
                // A longer buffer can take the address of one that ends too early.
                let short = d[0] == 3 && item.format < d[4];
                if short {
                    self.missing.insert(index);
                }
                upload |= copied;
                let window = match class {
                    3 => Some(super::volumes::window(&mut item)),
                    IMAGES if matches!(item.sampler[1], 6 | 7) => Some([0, item.sampler[7]]),
                    _ => None,
                };
                let key = (!copied && !short && !clamped).then_some(&d);
                let element = self.put(class, index, Some(&item), key)? as usize;
                if let Some(slot) = previous.as_deref_mut()
                    && copied
                    && !short
                    && matches!(d[0], 1 | 3)
                {
                    *slot = Some((d, item));
                }
                if clamped {
                    let binding = image_binding(self.gpu);
                    let element = if direct_images(self.gpu) == 0 {
                        element as u32
                    } else {
                        index
                    };
                    self.clamps
                        .insert(index, lod::Clamp::new(binding | lod::HEAP, element, &item));
                }
                if let Some(window) = window {
                    let windows = &mut self.windows[usize::from(class == IMAGES)];
                    if windows.len() <= element {
                        windows.resize(element + 1, [0; 2]);
                    }
                    windows[element] = window;
                }
                Ok(())
            });
            if let Err(cause) = written {
                if self.ahead || cause == memory::UNBACKED {
                    self.unbacked.insert(index);
                } else if d[0] == 3 {
                    self.missing.insert(index);
                }
                if self.ahead {
                    continue;
                }
                imports::note(&format!(
                    "null heap descriptor kind={kind} type={descriptor} tag={} dimension={} format={}: {cause}",
                    d[0], d[5], d[4]
                ));
                self.put(class, index, None, None)?;
            }
        }
        if upload {
            if previous.is_none() {
                self.uploads.insert(index, ());
            }
        } else if self.side == 0 {
            self.uploads.remove(&index);
        }
        Ok(())
    }

    /// Other indices can take the element of an item with a key as their own.
    fn put(
        &mut self,
        class: u32,
        index: u32,
        item: Option<&Bound12>,
        key: Option<&Descriptor>,
    ) -> Result<u32> {
        let mut element = 0;
        vk(
            unsafe {
                black_resident_write12(
                    self.gpu,
                    self.raw,
                    class,
                    index,
                    item.map_or(std::ptr::null(), std::ptr::from_ref),
                    key.map_or(std::ptr::null(), std::ptr::from_ref),
                    &mut element,
                )
            },
            "write D3D12 heap descriptor",
        )?;
        Ok(element)
    }
}

#[test]
fn heap_arrays_and_maps_move_to_shared_bindings() -> Result<()> {
    let slot = |binding, kind, descriptor, heap| Binding {
        kind,
        descriptor,
        binding,
        heap,
        count: if heap == 1 { u32::MAX } else { 1 },
        ..Default::default()
    };
    let slots = [
        slot(0, 2, 6, 0),
        slot(1, 0, 2, 1),
        slot(2, 1, 7, 1),
        slot(3, 3, 0, 1),
    ];
    let mut words = vec![0x07230203, 0x10300, 0, 20, 0];
    // Variables 10 to 13 are the slots, 14 to 16 the maps of slots 1 to 3.
    for (var, binding) in (10..).zip(0..7) {
        let set = u32::from(binding != 0);
        words.extend([4 << 16 | 71, var, 33, binding, 4 << 16 | 71, var, 34, set]);
    }
    for images in [0, 18] {
        let mut words = words.clone();
        relocate(&mut words, &slots, &[(1, 4), (2, 5), (3, 6)], images)?;
        let places: Vec<_> = words[5..].chunks(8).map(|c| (c[7], c[3])).collect();
        assert_eq!(
            places,
            [
                (0, 0),
                (1, images),
                (1, 5),
                (2, 7),
                (1, 9),
                (1, 14),
                (2, 16)
            ]
        );
    }
    Ok(())
}

#[test]
fn sides_report_only_descriptors_that_differ() {
    let mut side = Side::default();
    let bytes = |ds: &[Descriptor]| -> Vec<u8> {
        ds.iter().flatten().flat_map(|w| w.to_le_bytes()).collect()
    };
    let mut ds = vec![[1; 16], [2; 16], [3; 16]];
    let mut out = Vec::new();
    side.compare(128, 0b101, &bytes(&ds), &mut out);
    assert_eq!(out, [(128, [1; 16]), (130, [3; 16])]);
    for (i, d) in out.drain(..) {
        assert_eq!(side.insert(i, d), None);
    }
    side.compare(128, 0b111, &bytes(&ds), &mut out);
    assert_eq!(out, [(129, [2; 16])]);
    ds[2][15] = 9;
    out.clear();
    side.compare(128, 0b101, &bytes(&ds), &mut out);
    assert_eq!(out, [(130, ds[2])]);
    assert_eq!(side.insert(130, ds[2]), Some([3; 16]));
    assert_eq!((side.get(129), side.get(5000)), (None, None));
    assert_eq!(
        side.live().collect::<Vec<_>>(),
        [(128, ds[0]), (130, ds[2])]
    );
}

#[test]
fn moving_tables_follow_only_new_groups_until_direct_access() {
    let mut watch = Watch::default();
    let mut seen = roots::Seen::default();
    assert!(watch.include(&mut seen, false, &[63..65, 4096..4100]));
    assert!(watch.contains(0) && watch.contains(64) && watch.contains(4096));
    assert!(!watch.contains(128));
    assert!(!watch.include(&mut seen, false, &[0..65, 4096..4110]));
    assert!(watch.include(&mut seen, false, &[125..4096, 65..192]));
    assert_eq!(watch.groups.len(), 1);
    assert_eq!(watch.groups[0], 0..65);
    assert!(!watch.contains(4160));
    assert!(watch.include(&mut seen, true, &[]));
    assert!(watch.contains(4160));
    assert!(!watch.include(&mut seen, true, &[]));
}
