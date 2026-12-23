//! Command lists are recorded in translated code, without the device. What a
//! list holds until its Close lies beside it, so a program can go on with it on
//! any thread. Closed lists wait for the device in the same place.
use super::*;
use std::cell::UnsafeCell;
use std::ops::{Deref, DerefMut};
use std::sync::{
    Arc, PoisonError, RwLock,
    atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, Ordering},
};

/// What one guest thread needs to record. It never waits for the device.
#[derive(Default)]
pub(crate) struct Recorder {
    pub(super) device: Option<flight::Shared>,
    board: Board,
    // Where the last list is among those known.
    current: usize,
}

/// What the device shares with all threads, also while someone has it.
#[derive(Default, Clone)]
pub(super) struct Board {
    known: Arc<Known>,
    pipelines: Arc<roots::PsoTable>,
    pending: Arc<defer::Busy>,
    order: Arc<AtomicU64>,
    directory: Arc<directory::Directory>,
    gate: Arc<Gate>,
    converter: Arc<convert::Converter>,
}

/// Lets a thread ask the device for something without having it. Closed once
/// the device ends.
#[derive(Default)]
pub(super) struct Gate(RwLock<bool>);

impl Gate {
    pub(super) fn close(&self) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = true;
    }

    pub(super) fn pass(&self, ask: impl FnOnce()) {
        // Only the end of the device takes it for itself.
        if let Ok(closed) = self.0.try_read()
            && !*closed
        {
            ask();
        }
    }
}

/// The lists and allocators that exist, sorted by handle. Each change makes a
/// new copy.
#[derive(Default)]
pub(super) struct Known {
    lists: Vec<(u64, u32, Arc<Slot>)>,
    pools: Vec<(u64, u32, Arc<Bin>)>,
    // The back buffers.
    targets: Vec<u64>,
}

fn find<T>(known: &[(u64, u32, T)], handle: u64) -> Option<usize> {
    known.binary_search_by_key(&handle, |object| object.0).ok()
}

/// Most calls find what they had before. Counting the same owner again would
/// only move one cache line between all threads.
fn share<T: ?Sized>(local: &mut Arc<T>, current: &Arc<T>) {
    if !Arc::ptr_eq(local, current) {
        local.clone_from(current);
    }
}

/// What the program did with an allocator, which the device may not know yet.
#[derive(Default)]
pub(super) struct Bin {
    // The list that records into it, or `GONE`.
    writer: AtomicU64,
    // Its next list starts it anew.
    reset: AtomicBool,
}

/// No list has this handle.
const GONE: u64 = u64::MAX;

impl Bin {
    pub(super) fn busy(&self) -> bool {
        self.writer.load(Ordering::Acquire) != 0
    }

    pub(super) fn retire(&self) {
        self.writer.store(GONE, Ordering::Release);
    }

    fn leave(&self, list: u64) {
        let _ = (self.writer).compare_exchange(list, 0, Ordering::AcqRel, Ordering::Relaxed);
    }
}

struct Reset {
    // If the device already has the beginning of the previous recording, its
    // writer must be retired before the allocator starts anew. Keep just the rest.
    predecessor: Option<Box<Batch>>,
    allocator: u64,
    recycle: bool,
    pso: u64,
}

struct Batch {
    order: u64,
    list: u64,
    reset: Option<Reset>,
    packets: batch::Writer,
    // Has the packets instead.
    draft: Option<Arc<convert::Draft>>,
}

/// What the device has not received of a list that the program records.
#[derive(Default)]
struct Tape {
    open: bool,
    // The list ended. Another one can have its handle.
    gone: bool,
    // Whether nothing but the end of the recording is left to do at Close.
    closable: bool,
    allocator: u64,
    bin: Arc<Bin>,
    reset: Option<Reset>,
    packets: batch::Writer,
}

#[derive(Default)]
pub(super) struct Slot {
    // The last closed recording, older than all on the tape. No references into
    // it escape. Either the device or the next Reset takes sole ownership.
    batch: AtomicPtr<Batch>,
    // A program records a list on one thread at a time, so hardly anyone waits.
    busy: AtomicU32,
    tape: UnsafeCell<Tape>,
}

// Whoever set `busy` has the tape for itself. It holds plain values only.
unsafe impl Send for Slot {}
unsafe impl Sync for Slot {}

/// The tape of a list, until this is dropped.
struct Held<'a>(&'a Slot);

impl Deref for Held<'_> {
    type Target = Tape;
    fn deref(&self) -> &Tape {
        unsafe { &*self.0.tape.get() }
    }
}

impl DerefMut for Held<'_> {
    fn deref_mut(&mut self) -> &mut Tape {
        unsafe { &mut *self.0.tape.get() }
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        self.0.busy.store(0, Ordering::Release);
    }
}

impl Slot {
    #[inline]
    fn try_lock(&self) -> Option<Held<'_>> {
        let free = self
            .busy
            .compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed);
        // Its drop frees the tape, so there may be none without it.
        free.is_ok().then(|| Held(self))
    }

    /// None if another thread has the tape for longer than one call takes.
    #[inline]
    fn lock(&self) -> Option<Held<'_>> {
        self.try_lock().or_else(|| {
            (0..4096).find_map(|_| {
                std::hint::spin_loop();
                self.try_lock()
            })
        })
    }

    /// For the holder of the device, which nobody with a tape waits for.
    fn wait(&self) -> Held<'_> {
        loop {
            if let Some(tape) = self.lock() {
                return tape;
            }
            std::thread::yield_now();
        }
    }

    fn publish(&self, batch: Batch) -> std::result::Result<(), Batch> {
        let ptr = Box::into_raw(Box::new(batch));
        match self.batch.compare_exchange(
            std::ptr::null_mut(),
            ptr,
            Ordering::Release,
            Ordering::Relaxed,
        ) {
            Ok(_) => Ok(()),
            // The failed exchange never exposed our allocation.
            Err(_) => Err(unsafe { *Box::from_raw(ptr) }),
        }
    }

    fn take(&self) -> Option<Batch> {
        if self.batch.load(Ordering::Acquire).is_null() {
            return None;
        }
        let ptr = self.batch.swap(std::ptr::null_mut(), Ordering::AcqRel);
        // Only the winner can get a non-null pointer, paired with into_raw above.
        (!ptr.is_null()).then(|| unsafe { *Box::from_raw(ptr) })
    }

    /// Ends a list that threads may still know.
    pub(super) fn retire(&self, handle: u64) {
        let mut tape = self.wait();
        (tape.open, tape.closable, tape.gone) = (false, false, true);
        tape.bin.leave(handle);
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        drop(self.take());
    }
}

impl Recorder {
    /// Learns what the device or its stand-in knows.
    pub(crate) fn prepare(&mut self, gpu: &Graphics) {
        let board = &mut self.board;
        // Before the first device there is nothing to know.
        if gpu.directory.live() {
            share(&mut board.directory, &gpu.directory);
        }
        share(&mut board.known, &gpu.known);
        share(&mut board.pipelines, &gpu.roots.pipelines);
        share(&mut board.pending, &gpu.submission);
        share(&mut board.order, &gpu.order);
        share(&mut board.gate, &gpu.gate);
        share(&mut board.converter, &gpu.converter);
    }

    pub(crate) fn directory(&self) -> &directory::Directory {
        &self.board.directory
    }

    fn bin(&self, handle: u64) -> Option<&(u64, u32, Arc<Bin>)> {
        let pools = &self.board.known.pools;
        Some(&pools[find(pools, handle)?])
    }

    pub(crate) fn reset_allocator(&self, handle: u64) -> Option<()> {
        let bin = &self.bin(handle)?.2;
        if bin.busy() || self.board.pending.contains(handle) {
            return None;
        }
        bin.reset.store(true, Ordering::Release);
        Some(())
    }

    #[inline]
    fn select(&mut self, handle: u64) -> Option<&(u64, u32, Arc<Slot>)> {
        let lists = &self.board.known.lists;
        if lists.get(self.current).is_none_or(|list| list.0 != handle) {
            self.current = find(lists, handle)?;
        }
        Some(&lists[self.current])
    }

    pub(crate) fn reset(&mut self, handle: u64, allocator: u64, pso: u64) -> Option<()> {
        self.select(handle)?;
        let (_, kind, slot) = &self.board.known.lists[self.current];
        let (_, pool, bin) = self.bin(allocator)?;
        if pool != kind || pso != 0 && !self.board.pipelines.contains_key(&pso) {
            return None;
        }
        let mut tape = slot.lock()?;
        if tape.open
            || tape.gone
            || (bin.writer)
                .compare_exchange(0, handle, Ordering::AcqRel, Ordering::Relaxed)
                .is_err()
        {
            return None;
        }
        let recycle = bin.reset.swap(false, Ordering::AcqRel);
        // The new recording takes the memory of the last one, which ends before
        // it could be submitted. Reuse its packets too.
        let mut predecessor = None;
        if recycle
            && tape.allocator == allocator
            && let Some(mut old) = slot.take()
        {
            if let Some(reset) = old.reset {
                predecessor = reset.predecessor;
                old.packets.ops.clear();
                old.packets.instances = 0;
                tape.packets = old.packets;
            } else {
                predecessor = Some(Box::new(old));
            }
        }
        if tape.packets.ops.capacity() == 0 {
            tape.packets.ops = self.board.converter.paper();
        }
        if pso != 0 {
            self.expect(pso);
        }
        tape.reset = Some(Reset {
            predecessor,
            allocator,
            recycle,
            pso,
        });
        tape.allocator = allocator;
        tape.bin.clone_from(bin);
        tape.packets.bundle = *kind == 1;
        (tape.open, tape.closable) = (true, true);
        Some(())
    }

    /// The device will draw with this pipeline, once it gets to the list.
    #[inline]
    pub(crate) fn expect(&self, pso: u64) {
        if let Some(pso) = self.board.pipelines.get(pso)
            && crate::trial::on(crate::trial::WARM)
        {
            self.board.gate.pass(|| pso.warm());
        }
    }

    /// Lets `add` record into an open list.
    #[inline]
    pub(crate) fn record<R>(
        &mut self,
        handle: u64,
        add: impl FnOnce(&mut batch::Writer) -> Option<R>,
    ) -> Option<R> {
        let mut tape = self.select(handle)?.2.lock()?;
        if !tape.open || tape.packets.ops.len() >= 65536 {
            return None;
        }
        add(&mut tape.packets)
    }

    pub(crate) fn close(&mut self, handle: u64) -> Option<()> {
        self.select(handle)?;
        let known = &self.board.known;
        let (_, kind, slot) = &known.lists[self.current];
        let mut tape = slot.lock()?;
        if !tape.open || !tape.closable {
            return None;
        }
        if let Some(device) = self.device.as_ref().filter(|d| !d.queued())
            && tape.packets.instances != 0
        {
            flight::record(device, Arc::as_ptr(slot) as usize, tape.packets.instances);
        }
        // Only a whole recording can be turned into commands without the device,
        // and nobody else fills an empty slot.
        let draft = match &tape.reset {
            Some(reset) if slot.batch.load(Ordering::Acquire).is_null() => {
                let (pso, converter) = (reset.pso, &self.board.converter);
                converter.offer(*kind, pso, &mut tape.packets.ops, &known.targets)
            }
            _ => None,
        };
        let order = &self.board.order;
        let batch = Batch {
            order: order.fetch_add(1, Ordering::Relaxed),
            list: handle,
            reset: tape.reset.take(),
            packets: std::mem::take(&mut tape.packets),
            draft,
        };
        if let Err(batch) = slot.publish(batch) {
            tape.reset = batch.reset;
            tape.packets = batch.packets;
            return None;
        }
        // Bumped again now that the list is visible, so a device that drained
        // between the two steps looks once more.
        order.fetch_add(1, Ordering::Release);
        (tape.open, tape.closable) = (false, false);
        tape.bin.leave(handle);
        Some(())
    }

    /// Whether the program has not closed the list.
    pub(super) fn open(&self, handle: u64) -> bool {
        let lists = &self.board.known.lists;
        find(lists, handle).is_some_and(|i| lists[i].2.lock().is_none_or(|tape| tape.open))
    }

    #[cfg(test)]
    pub(crate) fn test_list(&mut self, handle: u64) {
        let slot = Slot::default();
        slot.wait().open = true;
        self.board.known = Arc::new(Known {
            lists: vec![(handle, 0, Arc::new(slot))],
            ..Default::default()
        });
    }
}

impl Pool {
    /// Whether no list records into it, as far as the program knows.
    pub(super) fn free(&self) -> bool {
        self.writer == 0 && !self.bin.busy()
    }
}

impl Graphics {
    /// Tells all threads which lists and allocators there are.
    pub(super) fn announce(&mut self) {
        let lists = self.lists.iter();
        let pools = self.allocators.iter();
        self.known = Arc::new(Known {
            lists: lists.map(|(&id, l)| (id, l.kind, l.slot.clone())).collect(),
            pools: pools.map(|(&id, p)| (id, p.kind, p.bin.clone())).collect(),
            targets: self.targets(),
        });
    }

    /// What stays at the dispatcher while someone else has the device. Threads
    /// learn from it what there is.
    pub(super) fn stand_in(&self) -> Self {
        let mut rest = Self::default();
        rest.known.clone_from(&self.known);
        rest.submission.clone_from(&self.submission);
        rest.order.clone_from(&self.order);
        rest.directory.clone_from(&self.directory);
        rest.gate.clone_from(&self.gate);
        rest.converter.clone_from(&self.converter);
        rest.roots.pipelines.clone_from(&self.roots.pipelines);
        rest.kit.clone_from(&self.kit);
        rest
    }

    /// Takes what threads recorded of an open list, before the dispatcher goes on
    /// with it.
    pub(super) fn adopt(&mut self, list: u64) -> Result<()> {
        let Some(entry) = self.lists.get(&list) else {
            return Ok(());
        };
        let slot = entry.slot.clone();
        let mut tape = slot.wait();
        if tape.reset.is_none() && tape.packets.is_empty() {
            return Ok(());
        }
        // An earlier recording may still wait for the device. Nobody can close
        // the list before this has its beginning, or the end would be taken first.
        self.drain_closed()?;
        let (reset, packets) = (tape.reset.take(), std::mem::take(&mut tape.packets));
        tape.packets.bundle = packets.bundle;
        drop(tape);
        crate::timeline::note("adopt", list, packets.ops.len() as u64);
        if let Some(reset) = reset {
            self.begin_batch(list, reset)?;
        }
        if packets.is_empty() {
            return Ok(());
        }
        self.replay(list, packets.ops.into_iter())
    }

    /// Takes all that threads recorded, before this object ends.
    pub(super) fn adopt_all(&mut self, object: u64) -> Result<()> {
        self.drain_closed()?;
        let known = self.known.clone();
        (known.lists.iter()).try_for_each(|&(list, ..)| self.adopt(list))?;
        // Commands keep the pipelines and layouts that they use.
        let kept = self.roots.owns(object) && self.roots.heap_references(object).is_none();
        self.finish_drafts(kept)
    }

    /// Lets threads go on with a list as the dispatcher left it.
    pub(super) fn show(&self, list: u64) {
        let Some(entry) = self.lists.get(&list) else {
            return;
        };
        let active = list == self.current;
        let open = [entry.recording, self.recording][usize::from(active)];
        let in_pass = if active {
            self.in_pass()
        } else {
            entry.pipeline.in_pass()
        };
        let pool = self.allocators.get(&entry.allocator);
        let mut tape = entry.slot.wait();
        tape.open = open;
        tape.closable = open
            && !entry.invalid
            && entry.occlusion.is_none()
            && !in_pass
            && pool.is_some_and(|p| p.writer == list);
        tape.allocator = entry.allocator;
        tape.packets.bundle = entry.kind == 1;
        if let Some(pool) = pool {
            tape.bin.clone_from(&pool.bin);
            if open {
                pool.bin.writer.store(list, Ordering::Release);
            } else {
                pool.bin.leave(list);
            }
        }
    }

    /// Starts an allocator anew if a thread asked for that and no list did yet.
    pub(super) fn settle_pool(&mut self, handle: u64) -> Result<()> {
        let pool = self.allocators.get(&handle);
        if pool.is_some_and(|p| p.bin.reset.swap(false, Ordering::AcqRel)) {
            self.recycle_pool(handle)?;
        }
        Ok(())
    }

    fn recycle_pool(&mut self, handle: u64) -> Result<()> {
        let pool = self
            .allocators
            .get_mut(&handle)
            .ok_or("released D3D12 allocator")?;
        if pool.writer != 0
            || self.pending_allocator == handle
            || self.groups.uses_allocator(handle)
        {
            return Err("busy D3D12 command allocator".into());
        }
        self.serial += 1;
        pool.generation = self.serial;
        Ok(())
    }

    fn begin_batch(&mut self, list: u64, reset: Reset) -> Result<()> {
        if !self.lists.contains_key(&list) {
            return Err("released D3D12 command list".into());
        }
        if let Some(previous) = reset.predecessor {
            self.accept(*previous)?;
        }
        if reset.recycle {
            self.recycle_pool(reset.allocator)?;
        }
        self.select_list(list);
        self.reset_list(reset.allocator, reset.pso)
    }

    fn accept(&mut self, batch: Batch) -> Result<()> {
        if let Some(reset) = batch.reset {
            self.begin_batch(batch.list, reset)?;
        }
        match batch.draft {
            Some(draft) => self.lists.get_mut(&batch.list).unwrap().draft = Some(draft),
            None => {
                if self.commands.capacity() == 0 {
                    self.commands = self.converter.sheets();
                }
                self.replay(batch.list, batch.packets.ops.into_iter())?;
            }
        }
        self.close_recording(batch.list)
    }

    pub(crate) fn drain_closed(&mut self) -> Result<()> {
        let mut batches = Vec::new();
        // A thread can close two lists during one look, the first behind it and
        // the second ahead of it. So look again until nobody closed any.
        loop {
            let published = self.order.load(Ordering::Acquire);
            if std::mem::replace(&mut self.drained, published) == published {
                break;
            }
            batches.extend(self.lists.values().filter_map(|entry| entry.slot.take()));
        }
        // Allocator generations must follow publication order even if two
        // different lists use the same allocator in reverse address order.
        batches.sort_unstable_by_key(|batch| batch.order);
        for batch in batches {
            self.accept(batch)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device() -> Graphics {
        let mut g = Graphics::default();
        for id in [1, 2] {
            g.lists.insert(id, CommandList::default());
            g.allocators.insert(id + 10, Pool::default());
        }
        g.announce();
        g
    }

    fn recorder(g: &Graphics) -> Recorder {
        let mut r = Recorder::default();
        r.prepare(g);
        r
    }

    fn barrier(r: &mut Recorder, list: u64) -> Option<()> {
        r.record(list, |packets| {
            packets.push(Packet::Barrier(2, 0, [0; 3]));
            Some(())
        })
    }

    fn storage(r: &mut Recorder, list: u64) -> (*const Packet, bool) {
        let look = |packets: &mut batch::Writer| Some((packets.as_ptr(), packets.is_empty()));
        r.record(list, look).unwrap()
    }

    #[test]
    fn lists_interleave_and_allocators_follow_them() -> Result<()> {
        let mut g = device();
        let mut r = recorder(&g);
        for id in [1, 2] {
            r.reset_allocator(id + 10).unwrap();
            r.reset(id, id + 10, 0).unwrap();
            assert!(r.reset_allocator(id + 10).is_none());
            assert!(r.reset(id, id + 10, 0).is_none());
            assert_eq!(g.allocators[&(id + 10)].writer, 0);
            assert!(!g.allocators[&(id + 10)].free());
            barrier(&mut r, id).unwrap();
        }
        r.close(1).unwrap();
        assert!(!r.open(1) && r.open(2));
        assert!(r.close(1).is_none());
        assert!(barrier(&mut r, 1).is_none());
        g.drain_closed()?;
        assert!(!g.recording);
        assert_eq!(g.commands.len(), 1);
        assert!(g.allocators[&11].free());
        g.adopt(2)?;
        assert_eq!(g.recording_list(), 2);
        assert_eq!(g.commands.len(), 1);
        assert_eq!(g.allocators[&12].writer, 2);
        assert_ne!(g.lists[&1].generation, g.lists[&2].generation);
        Ok(())
    }

    #[test]
    fn a_list_goes_from_thread_to_thread() -> Result<()> {
        let mut g = device();
        let (mut first, mut second) = (recorder(&g), recorder(&g));
        first.reset_allocator(11).unwrap();
        first.reset(1, 11, 0).unwrap();
        barrier(&mut first, 1).unwrap();
        barrier(&mut second, 1).unwrap();
        // The dispatcher takes what there is, and threads go on.
        assert!(!g.recording);
        g.adopt(1)?;
        g.show(1);
        assert_eq!((g.recording_list(), g.commands.len()), (1, 2));
        assert_eq!(g.allocators[&11].writer, 1);
        barrier(&mut first, 1).unwrap();
        assert!(second.reset_allocator(11).is_none());
        second.close(1).unwrap();
        // The one that began it can use both again before the device looks.
        first.reset_allocator(11).unwrap();
        first.reset(1, 11, 0).unwrap();
        barrier(&mut second, 1).unwrap();
        g.adopt(1)?;
        assert_eq!((g.recording_list(), g.commands.len()), (1, 1));
        assert_eq!(g.lists[&1].generation, g.allocators[&11].generation);
        first.close(1).unwrap();
        g.drain_closed()?;
        assert!(!g.recording);
        assert_eq!((g.allocators[&11].writer, g.commands.len()), (0, 1));
        Ok(())
    }

    #[test]
    fn a_list_reset_on_another_thread_applies_the_allocator_reset() -> Result<()> {
        let mut g = device();
        let (first, mut second) = (recorder(&g), recorder(&g));
        let old = g.allocators[&11].generation;
        first.reset_allocator(11).unwrap();
        second.reset(1, 11, 0).unwrap();
        barrier(&mut second, 1).unwrap();
        second.close(1).unwrap();
        // The device sees the list before the thread that reset its memory.
        g.drain_closed()?;
        assert_ne!(g.allocators[&11].generation, old);
        assert_eq!(g.lists[&1].generation, g.allocators[&11].generation);
        Ok(())
    }

    #[test]
    fn threads_record_what_the_dispatcher_began() -> Result<()> {
        let mut g = device();
        let mut r = recorder(&g);
        assert!(barrier(&mut r, 1).is_none());
        g.select_list(1);
        g.reset_list(11, 0)?;
        g.show(1);
        assert!(r.reset_allocator(11).is_none());
        assert!(r.reset(1, 11, 0).is_none() && r.reset(2, 11, 0).is_none());
        barrier(&mut r, 1).unwrap();
        // Close has more to do than to end the recording.
        g.lists.get_mut(&1).unwrap().invalid = true;
        g.show(1);
        assert!(r.open(1) && r.close(1).is_none());
        g.adopt(1)?;
        g.close_recording(1)?;
        g.show(1);
        assert!(!r.open(1));
        r.reset(2, 11, 0).unwrap();
        Ok(())
    }

    #[test]
    fn a_stand_in_knows_what_there_is() {
        let mut g = device();
        g.stand_in().announce();
        let mut r = recorder(&g.stand_in());
        r.reset(1, 11, 0).unwrap();
        let old = r.board.known.clone();
        // An object can take the address of another that ended.
        for (list, pool) in [(1, 11), (2, 12)] {
            g.lists.remove(&list).unwrap().slot.retire(list);
            g.allocators.remove(&pool).unwrap().bin.retire();
            g.lists.insert(list, CommandList::default());
            g.allocators.insert(pool, Pool::default());
        }
        g.announce();
        assert!(barrier(&mut r, 1).is_none() && r.close(1).is_none());
        assert!(r.reset_allocator(11).is_none() && r.reset(2, 12, 0).is_none());
        r.prepare(&g.stand_in());
        assert!(!Arc::ptr_eq(&old, &r.board.known));
        r.reset_allocator(11).unwrap();
        r.reset(1, 11, 0).unwrap();
    }

    #[test]
    fn a_list_that_ended_starts_no_recording() {
        let mut g = device();
        let mut r = recorder(&g);
        g.lists.remove(&1).unwrap().slot.retire(1);
        g.lists.insert(1, CommandList::default());
        g.announce();
        // The allocator lives on, and the thread still knows the old list.
        assert!(r.reset(1, 11, 0).is_none());
        r.prepare(&g);
        r.reset(1, 11, 0).unwrap();
    }

    #[test]
    fn lists_that_share_an_allocator_arrive_in_their_order() -> Result<()> {
        const LISTS: u64 = 1024;
        let mut g = Graphics::default();
        g.lists = (1..=LISTS).map(|id| (id, CommandList::default())).collect();
        g.allocators.insert(LISTS + 1, Pool::default());
        g.announce();
        let ids: Vec<_> = g.lists.keys().copied().collect();
        let mut r = recorder(&g);
        for round in 0..200 {
            // The first list is where a look begins, and the second near its end.
            let pair = [ids[round % 8], ids[ids.len() - 1 - round % 8]];
            std::thread::scope(|scope| -> Result<()> {
                let work = scope.spawn(|| {
                    r.reset_allocator(LISTS + 1).unwrap();
                    for id in pair {
                        r.reset(id, LISTS + 1, 0).unwrap();
                        r.close(id).unwrap();
                    }
                });
                while !work.is_finished() {
                    g.drained = u64::MAX;
                    g.drain_closed()?;
                }
                g.drain_closed()
            })?;
            let last = g.allocators[&(LISTS + 1)].generation;
            assert_eq!(pair.map(|id| g.lists[&id].generation), [last; 2]);
        }
        Ok(())
    }

    #[test]
    fn unsubmitted_reset_reuses_the_packet_storage() -> Result<()> {
        let mut g = device();
        let mut r = recorder(&g);
        r.reset_allocator(11).unwrap();
        r.reset(1, 11, 0).unwrap();
        barrier(&mut r, 1).unwrap();
        let (allocation, _) = storage(&mut r, 1);
        r.close(1).unwrap();
        r.reset_allocator(11).unwrap();
        r.reset(1, 11, 0).unwrap();
        assert_eq!(storage(&mut r, 1), (allocation, true));
        r.close(1).unwrap();
        g.drain_closed()?;
        assert!(g.commands.is_empty());
        Ok(())
    }

    #[test]
    fn a_split_recording_can_be_superseded_without_another_dispatch() -> Result<()> {
        let mut g = device();
        let mut r = recorder(&g);
        r.reset(1, 11, 0).unwrap();
        g.adopt(1)?;
        assert_eq!(g.allocators[&11].writer, 1);
        barrier(&mut r, 1).unwrap();
        r.close(1).unwrap();
        for _ in 0..8 {
            r.reset_allocator(11).unwrap();
            r.reset(1, 11, 0).unwrap();
            r.close(1).unwrap();
        }
        g.drain_closed()?;
        assert_eq!(g.allocators[&11].writer, 0);
        assert!(!g.recording);
        assert!(g.commands.is_empty());
        Ok(())
    }

    #[test]
    fn a_closed_list_stays_when_another_allocator_begins_the_next() -> Result<()> {
        let mut g = device();
        let mut r = recorder(&g);
        r.reset(1, 11, 0).unwrap();
        barrier(&mut r, 1).unwrap();
        r.close(1).unwrap();
        r.reset(1, 12, 0).unwrap();
        // Both do not fit beside the list, so the dispatcher sorts them out.
        assert!(r.close(1).is_none() && r.open(1));
        g.adopt(1)?;
        assert_eq!((g.recording_list(), g.commands.len()), (1, 0));
        assert_eq!((g.allocators[&11].writer, g.allocators[&12].writer), (0, 1));
        r.close(1).unwrap();
        g.drain_closed()
    }

    #[test]
    fn pool_recycle_invalidates_old_lists_and_pending_submission_falls_back() -> Result<()> {
        let mut g = device();
        let mut r = recorder(&g);
        g.submission.add(11);
        assert!(r.reset_allocator(11).is_none());
        g.submission.add(12);
        assert!(r.reset_allocator(12).is_none());
        g.submission.clear();
        for id in [1, 1, 2] {
            r.reset_allocator(11).unwrap();
            assert!(r.reset(id, 11, 42).is_none());
            r.reset(id, 11, 0).unwrap();
            r.close(id).unwrap();
        }
        g.drain_closed()?;
        assert_ne!(g.lists[&1].generation, g.allocators[&11].generation);
        assert_eq!(g.lists[&2].generation, g.allocators[&11].generation);
        assert_eq!(g.allocators[&11].writer, 0);
        // The dispatcher does what a thread asked of the allocator.
        r.reset_allocator(11).unwrap();
        g.settle_pool(11)?;
        g.settle_pool(11)?;
        assert_eq!(g.allocators[&11].generation, g.lists[&2].generation + 1);
        Ok(())
    }

    #[test]
    fn threads_add_whole_commands_while_the_dispatcher_takes_them() {
        let mut g = device();
        let mut r = recorder(&g);
        r.reset(1, 11, 0).unwrap();
        let writers = [recorder(&g), recorder(&g)];
        std::thread::scope(|scope| {
            for mut r in writers {
                scope.spawn(move || {
                    for _ in 0..2000 {
                        while barrier(&mut r, 1).is_none() {}
                    }
                });
            }
            for _ in 0..200 {
                g.adopt(1).unwrap();
            }
        });
        g.adopt(1).unwrap();
        assert_eq!(g.commands.len(), 4000);
    }

    #[test]
    fn a_list_closed_while_the_dispatcher_takes_it_ends_after_it_began() {
        let mut g = device();
        let mut r = recorder(&g);
        let ended = AtomicBool::new(false);
        let failed = std::thread::scope(|scope| {
            scope.spawn(|| {
                let live = || !ended.load(Ordering::Acquire);
                for _ in 0..300 {
                    while live() && r.reset(1, 11, 0).is_none() {}
                    while live() && barrier(&mut r, 1).is_none() {}
                    while live() && r.close(1).is_none() {}
                }
                ended.store(true, Ordering::Release);
            });
            let mut failed = None;
            while !ended.load(Ordering::Acquire) {
                failed = g.adopt(1).and_then(|()| g.drain_closed()).err();
                if failed.is_some() {
                    ended.store(true, Ordering::Release);
                }
            }
            failed
        });
        assert_eq!(failed, None);
        g.drain_closed().unwrap();
        assert!(!g.recording);
        assert_eq!(g.commands.len(), 1);
    }
}
