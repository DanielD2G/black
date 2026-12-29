//! Answers that any guest thread can read without the device. The dispatcher
//! fills them in when it makes an object, or as it answers for the first time.
use super::*;
use crate::hash::Numbers;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;

mod views;
pub(super) use views::{Key, Use, Views, constants, padded, sampler};

/// A pending fence asks the driver again only after this long.
const RECHECK: u64 = 20_000;
/// While the queue still has lists, nothing completes before the next batch, and
/// every question would hold it up.
const QUEUED: u64 = 400_000;

/// What a guest may know about a fence. A signal makes it stale until the
/// dispatcher has published everything that the signal covers.
#[derive(Default)]
pub(super) struct Progress {
    // The value itself, and whether threads can change it without the device.
    truth: Mutex<(u64, bool)>,
    value: AtomicU64,
    settled: AtomicBool,
    checked: AtomicU64,
}

fn now() -> u64 {
    static START: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
    START.elapsed().as_nanos() as u64 + RECHECK
}

impl Progress {
    pub(super) fn at(value: u64) -> Arc<Self> {
        let truth = Mutex::new((value, false));
        Arc::new(Self {
            truth,
            ..Default::default()
        })
    }

    pub(super) fn current(&self) -> u64 {
        self.truth.lock().unwrap().0
    }

    /// The value for whoever decides something by it or waits for the next one. From
    /// here on the threads send their signals to the device.
    pub(super) fn completed(&self) -> u64 {
        let mut truth = self.truth.lock().unwrap();
        truth.1 = false;
        truth.0
    }

    /// A wait met at this instant stays met even if the CPU rewinds the fence.
    /// A future wait must instead exclude independent signals before the
    /// caller registers the dependency.
    pub(super) fn allows_wait(&self, value: u64) -> bool {
        let mut truth = self.truth.lock().unwrap();
        let met = truth.0 >= value;
        if !met || !crate::trial::on(crate::trial::CPU_WAIT) {
            truth.1 = false;
        }
        met
    }

    pub(super) fn reach(&self, value: u64) {
        self.truth.lock().unwrap().0 = value;
        self.disturb();
    }

    /// Lets threads signal, while nobody waits for the fence and no queue has it.
    fn open(&self) {
        self.truth.lock().unwrap().1 = true;
    }

    fn signal(&self, value: u64) -> Option<()> {
        let mut truth = self.truth.lock().unwrap();
        truth.1.then(|| {
            truth.0 = value;
            self.settle(value, 0, true);
        })
    }

    /// The dispatcher has to answer the next question, and to hear the next signal.
    pub(super) fn disturb(&self) {
        let mut truth = self.truth.lock().unwrap();
        truth.1 = false;
        self.settled.store(false, Ordering::Release);
        self.checked.store(0, Ordering::Release);
    }

    fn publish(&self, pending: bool, queued: bool) {
        let truth = self.truth.lock().unwrap();
        let checked = match (pending, queued) {
            (true, true) => now() + QUEUED - RECHECK,
            (true, false) => now(),
            _ => 0,
        };
        self.settle(truth.0, checked, !pending);
    }

    fn settle(&self, value: u64, checked: u64, settled: bool) {
        self.value.store(value, Ordering::Release);
        self.checked.store(checked, Ordering::Release);
        self.settled.store(settled, Ordering::Release);
    }

    fn read(&self) -> Option<u64> {
        if !self.settled.load(Ordering::Acquire) {
            let checked = self.checked.load(Ordering::Acquire);
            if checked == 0 || now().saturating_sub(checked) >= RECHECK {
                return None;
            }
        }
        Some(self.value.load(Ordering::Acquire))
    }
}

/// References that threads took by themselves, on top of those the device
/// knows. The low half counts them, the high half is what the device last said.
#[derive(Default)]
struct Held(AtomicU64);

impl Held {
    fn count(state: u64) -> u64 {
        (state >> 32) + u64::from(state as u32)
    }

    /// None while nobody has said how many the device knows.
    fn take(&self) -> Option<u64> {
        let last = (self.0)
            .try_update(Ordering::AcqRel, Ordering::Acquire, |state| {
                (state >> 32 != 0).then(|| state + 1)
            })
            .ok()?;
        Some(Self::count(last) + 1)
    }

    /// Returns one of them. The device has to end the others.
    fn give(&self) -> Option<u64> {
        let last = (self.0)
            .try_update(Ordering::AcqRel, Ordering::Acquire, |state| {
                (state as u32 != 0).then(|| state - 1)
            })
            .ok()?;
        Some(Self::count(last) - 1)
    }

    fn known(&self, refs: u64) {
        if self.0.load(Ordering::Acquire) >> 32 == refs {
            return;
        }
        let _ = (self.0).try_update(Ordering::AcqRel, Ordering::Acquire, |state| {
            Some(refs << 32 | u64::from(state as u32))
        });
    }

    /// Whether the device knows one and threads have none.
    fn single(&self) -> bool {
        self.0.load(Ordering::Acquire) == 1 << 32
    }

    /// The device will know one less.
    fn lose(&self) {
        let _ = (self.0).try_update(Ordering::AcqRel, Ordering::Acquire, |state| {
            state.checked_sub(1 << 32)
        });
    }

    /// Hands all of them to the device. Their number stays right meanwhile.
    fn drain(&self) -> u32 {
        let known = |state| Some(Self::count(state) << 32);
        (self.0)
            .try_update(Ordering::AcqRel, Ordering::Acquire, known)
            .map_or(0, |last| last as u32)
    }
}

/// What GetHeapProperties says of an object.
#[derive(Clone, Copy, Default)]
pub(super) enum Home {
    /// Only the dispatcher knows.
    #[default]
    Unknown,
    /// A reserved resource has no heap.
    Nowhere,
    Heap([u32; 5], u32),
}

/// The maps of upload buffers. Whoever sends their contents to the device asks here
/// if the program can have changed them.
#[derive(Default)]
pub(super) struct Writes {
    mapped: AtomicU32,
    turn: AtomicU64,
}

impl Writes {
    /// How many maps nobody has ended.
    pub(super) fn mapped(&self) -> u32 {
        self.mapped.load(Ordering::Acquire)
    }

    /// Changes with each map.
    pub(super) fn turn(&self) -> u64 {
        self.turn.load(Ordering::Acquire)
    }
}

/// How many times the program has a buffer mapped.
#[derive(Default)]
pub(super) struct Maps {
    count: AtomicU32,
    uploads: Option<Arc<Writes>>,
}

impl Maps {
    pub(super) fn new(uploads: Option<Arc<Writes>>) -> Self {
        Self {
            count: AtomicU32::new(0),
            uploads,
        }
    }

    pub(super) fn begin(&self) -> Option<()> {
        (self.count)
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_add(1))
            .ok()?;
        if let Some(all) = &self.uploads {
            // Both before the caller has the address.
            all.mapped.fetch_add(1, Ordering::AcqRel);
            all.turn.fetch_add(1, Ordering::AcqRel);
        }
        Some(())
    }

    /// None if the program has not mapped it.
    pub(super) fn end(&self) -> Option<()> {
        (self.count)
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| n.checked_sub(1))
            .ok()?;
        if let Some(all) = &self.uploads {
            all.mapped.fetch_sub(1, Ordering::AcqRel);
        }
        Some(())
    }

    #[cfg(test)]
    pub(super) fn count(&self) -> u32 {
        self.count.load(Ordering::Acquire)
    }
}

/// What Map and Unmap do with an object.
#[derive(Default)]
pub(super) enum Bytes {
    /// Only the dispatcher knows.
    #[default]
    Unknown,
    /// A buffer that the processor does not see.
    Hidden,
    Image,
    /// The address, the length and the maps of a buffer that only the program writes.
    Written(u64, u64, Arc<Maps>),
    /// The same of one that the program only reads. What the device wrote is there
    /// before a fence says that it is done.
    Read(u64, u64, Arc<Maps>),
}

/// What is known of an object that lives.
#[derive(Default)]
struct Card {
    // None for those that answer for their interfaces in another way.
    kind: Option<Kind>,
    held: Held,
    desc: [u32; 14],
    words: u8,
    home: Home,
    bytes: Bytes,
    // The memory that goes with it, if a thread may end it.
    weight: Option<u64>,
}

/// Objects without references that the device still has. The next call that has the
/// device ends them, in the order in which the program released them.
#[derive(Default)]
struct Parted {
    objects: VecDeque<(u64, u64)>,
    bytes: u64,
}

impl Parted {
    /// More of them would make that call long, or keep memory that others need.
    const MOST: usize = 64;
    const BYTES: u64 = 32 << 20;
}

#[derive(Default)]
pub(crate) struct Directory {
    device: AtomicU64,
    parted: Mutex<Parted>,
    // Its references. They change with every child, so they are not on a card.
    owned: Held,
    cards: RwLock<Numbers<u64, Card>>,
    fences: RwLock<Numbers<u64, Arc<Progress>>>,
    // The formats of the images with several samples.
    samples: RwLock<Numbers<u64, u32>>,
    last_resolve: AtomicU64,
    pub(super) views: Views,
}

pub(super) fn enabled() -> bool {
    static ENABLED: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var_os("BLACK_DIRECTORY12").is_none_or(|v| v != "0"));
    *ENABLED
}

impl Directory {
    pub(super) fn live(&self) -> bool {
        self.device.load(Ordering::Acquire) != 0
    }

    /// Forgets an address before another object can take it.
    pub(super) fn forget(&self, handle: u64) {
        self.replace(handle, None);
    }

    /// A new object has this address, and the program its only reference.
    pub(super) fn admit(&self, handle: u64, kind: Kind) {
        let held = Held::default();
        held.known(1);
        let card = Card {
            kind: Some(kind),
            held,
            ..Default::default()
        };
        self.replace(handle, enabled().then_some(card));
    }

    fn replace(&self, handle: u64, card: Option<Card>) {
        {
            let mut cards = self.cards.write().unwrap();
            match card {
                Some(card) => drop(cards.insert(handle, card)),
                None => drop(cards.remove(&handle)),
            }
        }
        self.fences.write().unwrap().remove(&handle);
        {
            let mut samples = self.samples.write().unwrap();
            if samples.remove(&handle).is_some() {
                self.last_resolve.store(0, Ordering::Release);
            }
        }
        self.views.forget(handle);
    }

    /// What an object says of itself for as long as it lives.
    pub(super) fn describe(&self, handle: u64, desc: &[u32], home: Home, bytes: Bytes) {
        if let Some(card) = self.cards.write().unwrap().get_mut(&handle) {
            card.desc[..desc.len()].copy_from_slice(desc);
            card.words = desc.len() as u8;
            card.home = home;
            card.bytes = bytes;
        }
    }

    /// The last reference to this object can go on any thread. `weight` is the memory
    /// that stays until the device ends it.
    pub(super) fn loosen(&self, handle: u64, weight: u64) {
        if let Some(card) = self.cards.write().unwrap().get_mut(&handle) {
            card.weight = Some(weight);
        }
    }

    /// The end of this object runs code of the program.
    pub(super) fn tie(&self, handle: u64) {
        if let Some(card) = self.cards.write().unwrap().get_mut(&handle) {
            card.weight = None;
        }
    }

    /// Drops the only reference. No other thread has one, so nobody asks for it now.
    fn part(&self, handle: u64) -> Option<()> {
        let mut cards = self.cards.write().ok()?;
        let card = cards.get(&handle)?;
        let weight = card.weight.filter(|_| card.held.single())?;
        let mut parted = self.parted.lock().ok()?;
        if parted.objects.len() == Parted::MOST || parted.bytes + weight > Parted::BYTES {
            return None;
        }
        cards.remove(&handle);
        parted.objects.push_back((handle, weight));
        parted.bytes += weight;
        self.owned.lose();
        Some(())
    }

    /// The next object that a thread has released.
    pub(super) fn parted(&self) -> Option<u64> {
        let mut parted = self.parted.lock().unwrap();
        let (handle, weight) = parted.objects.pop_front()?;
        parted.bytes -= weight;
        Some(handle)
    }

    pub(super) fn parting(&self) -> usize {
        self.parted.lock().unwrap().objects.len()
    }

    pub(super) fn learn_samples(&self, handle: u64, format: u32) {
        let mut samples = self.samples.write().unwrap();
        if samples.insert(handle, format).is_some() {
            self.last_resolve.store(0, Ordering::Release);
        }
    }

    /// Whether this image is known to be one that resolves in this format.
    pub(super) fn resolves(&self, handle: u64, format: u32) -> bool {
        // A single word keeps the handle and the accepted format together.
        // Wider values take the full lookup without truncation.
        let key = (handle << 8) | u64::from(format);
        let fits = handle < 1 << 56 && format <= 255 && key != 0;
        if fits && self.last_resolve.load(Ordering::Acquire) == key {
            return true;
        }
        let samples = self.samples.read().unwrap();
        let valid = samples
            .get(&handle)
            .is_some_and(|&source| surfaces::resolves(source, format));
        if fits && valid {
            // Publish before releasing the read lock so forget always wins.
            self.last_resolve.store(key, Ordering::Release);
        }
        valid
    }

    pub(crate) fn completed(&self, cpu: &mut Cpu) -> Option<()> {
        let value = self.fences.read().ok()?.get(&cpu.gpr[1])?.read()?;
        cpu.gpr[0] = value;
        Some(())
    }

    /// A direct queue has nothing to order for a completed CPU signal.
    /// Compute waits still track rounds. An enqueued GPU signal closes
    /// independent access before it enters either queue.
    pub(super) fn ready_wait(&self, cpu: &mut Cpu) -> Option<()> {
        if !crate::trial::on(crate::trial::CPU_WAIT | crate::trial::QUICK) {
            return None;
        }
        let cards = self.cards.read().ok()?;
        let queue = cards.get(&cpu.gpr[1])?;
        if queue.kind != Some(Queue) || queue.words != 4 || queue.desc[0] != 0 {
            return None;
        }
        let fences = self.fences.read().ok()?;
        let truth = fences.get(&cpu.gpr[2])?.truth.lock().ok()?;
        if !truth.1 || truth.0 < cpu.gpr[8] {
            return None;
        }
        delivery::event(Mark::WaitCovered, cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]);
        cpu.gpr[0] = 0;
        Some(())
    }

    /// A signal of the processor.
    pub(crate) fn signal(&self, cpu: &mut Cpu) -> Option<()> {
        if !crate::trial::on(crate::trial::QUICK) {
            return None;
        }
        let fences = self.fences.read().ok()?;
        fences.get(&cpu.gpr[1])?.signal(cpu.gpr[2])?;
        delivery::event(Mark::CpuSignal, 1, cpu.gpr[1], cpu.gpr[2]);
        cpu.gpr[0] = 0;
        Some(())
    }

    pub(crate) fn desc(&self, cpu: &mut Cpu) -> Option<()> {
        let cards = self.cards.read().ok()?;
        let card = cards.get(&cpu.gpr[1]).filter(|card| card.words != 0)?;
        put(cpu, cpu.gpr[2], &card.desc[..card.words.into()])?;
        cpu.gpr[0] = cpu.gpr[2];
        Some(())
    }

    pub(crate) fn home(&self, cpu: &mut Cpu) -> Option<()> {
        let home = self.cards.read().ok()?.get(&cpu.gpr[1])?.home;
        cpu.gpr[0] = match home {
            Home::Unknown => return None,
            Home::Nowhere => dxgi::INVALID_ARG,
            Home::Heap(props, flags) => {
                let [props_at, flags_at] = [cpu.gpr[2], cpu.gpr[8]];
                // Nothing is written if the dispatcher has to answer.
                if flags_at != 0 {
                    cpu.fast.write(flags_at, 4)?;
                }
                if props_at != 0 {
                    put(cpu, props_at, &props)?;
                }
                if flags_at != 0 {
                    put(cpu, flags_at, &[flags])?;
                }
                0
            }
        };
        Some(())
    }

    /// Map, and Unmap of what is mapped.
    pub(crate) fn map<const MAP: bool>(&self, cpu: &mut Cpu) -> Option<()> {
        if !crate::trial::on(crate::trial::QUICK) {
            return None;
        }
        let [this, part, range, out] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let cards = self.cards.read().ok()?;
        let done = match &cards.get(&this)?.bytes {
            Bytes::Image if MAP => {
                if out != 0 {
                    put(cpu, out, &[0; 2])?;
                }
                false
            }
            Bytes::Hidden => false,
            bytes @ (Bytes::Written(address, len, maps) | Bytes::Read(address, len, maps)) => {
                let mut valid = part as u32 == 0;
                if valid && range != 0 {
                    let range = cpu.fast.read(range, 16)?.cast::<[u64; 2]>();
                    let [start, end] = unsafe { range.read_unaligned() };
                    let wrote = !MAP && matches!(bytes, Bytes::Read(..)) && start != end;
                    valid = start <= end && end <= *len && !wrote;
                }
                if valid && MAP {
                    if out != 0 {
                        put(cpu, out, &[*address as u32, (address >> 32) as u32])?;
                    }
                    maps.begin()?;
                } else if valid {
                    maps.end()?;
                }
                valid
            }
            _ => return None,
        };
        cpu.gpr[0] = if done { 0 } else { dxgi::INVALID_ARG };
        Some(())
    }

    /// AddRef and Release.
    pub(crate) fn refer<const ADD: bool>(&self, cpu: &mut Cpu) -> Option<()> {
        if !crate::trial::on(crate::trial::QUICK) {
            return None;
        }
        let refer = |held: &Held| if ADD { held.take() } else { held.give() };
        cpu.gpr[0] = if self.is_device(cpu.gpr[1]) {
            refer(&self.owned)?
        } else {
            let refs = refer(&self.cards.read().ok()?.get(&cpu.gpr[1])?.held);
            match refs {
                None if !ADD => self.part(cpu.gpr[1]).map(|()| 0)?,
                refs => refs?,
            }
        };
        Some(())
    }

    /// QueryInterface, and GetDevice for what belongs to one.
    pub(crate) fn query<const DEVICE: bool>(&self, cpu: &mut Cpu) -> Option<()> {
        if !crate::trial::on(crate::trial::QUICK) {
            return None;
        }
        let [this, id, out] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
        let cards = self.cards.read().ok()?;
        let (kind, held, found) = if self.is_device(this) {
            (Device, &self.owned, this)
        } else {
            let card = cards.get(&this)?;
            let kind = card.kind?;
            if DEVICE {
                (Device, &self.owned, self.device.load(Ordering::Acquire))
            } else {
                (kind, &card.held, this)
            }
        };
        if id == 0 || out == 0 {
            cpu.gpr[0] = 0x80004003;
            return Some(());
        }
        // Both spans were checked. The program can keep them unaligned.
        let id = unsafe { cpu.fast.read(id, 16)?.cast::<u128>().read_unaligned() };
        let out = cpu.fast.write(out, 8)?.cast::<u64>();
        let found = if kind.supports(id) {
            held.take()?;
            found
        } else {
            0
        };
        unsafe { out.write_unaligned(found) };
        cpu.gpr[0] = if found != 0 { 0 } else { 0x80004002 };
        Some(())
    }

    pub(super) fn disown(&self, handle: u64) {
        self.cards.write().unwrap().remove(&handle);
    }

    /// The references that the device has to count from now on.
    pub(super) fn referred(&self, handle: u64) -> u32 {
        if self.is_device(handle) {
            return self.owned.drain();
        }
        (self.cards.read().unwrap().get(&handle)).map_or(0, |card| card.held.drain())
    }

    fn is_device(&self, handle: u64) -> bool {
        self.live() && self.device.load(Ordering::Acquire) == handle
    }

    pub(crate) fn device_call(
        &self,
        cpu: &mut Cpu,
        call: fn(&mut Cpu) -> Option<()>,
    ) -> Option<()> {
        self.is_device(cpu.gpr[1]).then(|| call(cpu))?
    }
}

fn put(cpu: &Cpu, at: u64, words: &[u32]) -> Option<()> {
    let out = cpu.fast.write(at, words.len() * 4)?;
    // The whole span was validated against the pinned mapping.
    unsafe { std::ptr::copy_nonoverlapping(words.as_ptr().cast(), out, words.len() * 4) };
    Some(())
}

pub(crate) fn increment(cpu: &mut Cpu) -> Option<()> {
    cpu.gpr[0] = if cpu.gpr[2] as u32 <= 3 {
        crate::win::DESCRIPTOR_BYTES12
    } else {
        0
    };
    Some(())
}

impl Graphics {
    /// Runs last, once the readbacks behind a completed fence are visible.
    pub(super) fn publish_answer(&self, method: &str, this: u64) {
        if !enabled() {
            return;
        }
        let d = &self.directory;
        match method {
            "GetCompletedValue" => {
                if let Some(f) = self.fences.get(&this) {
                    f.progress.publish(f.queued.is_some(), self.queue.busy());
                }
            }
            "FenceSignal" | "SetEventOnCompletion" if self.independent_signal(this) => {
                let f = &self.fences[&this];
                f.progress.publish(false, false);
                if f.quiet() && !self.removed {
                    f.progress.open();
                }
            }
            "GetCPUDescriptorHandleForHeapStart" | "GetGPUDescriptorHandleForHeapStart" => {
                if let (Ok(cpu), Ok(gpu)) = (
                    self.roots.heap_start(this, false),
                    self.roots.heap_start(this, true),
                ) {
                    d.views.learn_heap(this, [cpu, gpu]);
                }
            }
            "GetGPUVirtualAddress" if self.is(Resource, this) => {
                d.views.learn_address(this, self.memory.address(this));
            }
            _ => {}
        }
    }

    /// Lets threads count their own references to an object that lives.
    pub(super) fn publish_references(&self, handle: u64, refs: u64) {
        if !enabled() || refs == 0 || refs > u64::from(u32::MAX) {
            return;
        }
        let d = &self.directory;
        if d.is_device(handle) {
            return;
        }
        if let Some(card) = d.cards.read().unwrap().get(&handle) {
            return card.held.known(refs);
        }
        let card = Card::default();
        card.held.known(refs);
        d.cards.write().unwrap().insert(handle, card);
    }

    /// Lets threads count references to the device too. Any call can change them.
    pub(super) fn publish_device(&mut self) {
        if !enabled() {
            return;
        }
        let d = &self.directory;
        let device = &mut self.objects[Device as usize];
        {
            // No thread adds to them until the number is right.
            let parted = d.parted.lock().unwrap();
            let late = (parted.objects.len() + self.queue.late()) as u64;
            d.owned.known(u64::from(device.refs).saturating_sub(late));
        }
        // The last child ended, but a thread may have got the device from it.
        if device.refs == 0 {
            device.refs = d.owned.drain();
        }
        let address = if device.refs != 0 { device.address } else { 0 };
        d.device.store(address, Ordering::Release);
    }

    pub(super) fn enroll_fence(&self, handle: u64) {
        if let Some(f) = self.fences.get(&handle) {
            self.directory
                .fences
                .write()
                .unwrap()
                .insert(handle, f.progress.clone());
            self.publish_answer("FenceSignal", handle);
        }
    }
}

#[cfg(test)]
mod tests;
