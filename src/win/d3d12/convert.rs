//! Threads that turn closed command lists into commands. Neither the program,
//! which goes on with its next list, nor the queue has to do that then. They
//! have no device, so what needs one stays as it was recorded for whoever runs
//! the list, see `Steps`.
use super::*;
use crate::hash::Numbers;
use crate::trial;
use batch::Sought;
use pipeline::Steps;
use std::collections::VecDeque;
use std::ops::{Range, RangeInclusive};
use std::sync::{
    Arc, Condvar, LazyLock, Mutex, MutexGuard, PoisonError, RwLock,
    atomic::{AtomicBool, AtomicU32, Ordering},
};
use stock::Depot;

/// How many vectors of each kind wait for their next use.
const SPARES: usize = 32;
/// How many root tables and pipeline states of lists that ended wait for their
/// next use. A frame of a large game needs a few thousand of each.
const TABLES: usize = 8192;
const STATES: usize = 4096;
/// How many lists that ended wake up a thread. Fewer wait for the next recording.
const LEFT: usize = 8;
/// The list that these threads and those who run the result record into. No
/// program can have this address.
pub(super) const LIST: u64 = 1 << 63 | 1;

/// How many threads there are, and how many commands make a list worth it. A
/// shorter one is ready before a thread wakes up for it.
fn limits() -> (usize, usize) {
    static LIMITS: LazyLock<(usize, usize)> = LazyLock::new(|| {
        let text = std::env::var("BLACK_CONVERT12").unwrap_or_default();
        let mut numbers = text.split(':').map(|n| n.parse().ok());
        let mut next = |usual| numbers.next().flatten().unwrap_or(usual);
        (next(2).min(4), next(16))
    });
    *LIMITS
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What recorded handles and addresses mean. Whoever has the device keeps it up
/// to date. Nothing leaves it while a list that may name it still waits here.
#[derive(Default)]
pub(super) struct Index {
    pub(super) roots: roots::Shared,
    pub(super) buffers: memory::Addresses,
    signatures: RwLock<Numbers<u64, indirect::Signature>>,
}

impl Index {
    pub(super) fn signature(&self, ptr: u64) -> Option<indirect::Signature> {
        let known = self
            .signatures
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        known.get(&ptr).cloned()
    }

    pub(super) fn know_signature(&self, ptr: u64, signature: Option<indirect::Signature>) {
        let mut known = self
            .signatures
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        match signature {
            Some(signature) => known.insert(ptr, signature),
            None => known.remove(&ptr),
        };
    }
}

/// A recording from Reset to Close.
#[derive(Default)]
pub(super) struct Source {
    pub(super) kind: u32,
    pub(super) pso: u64,
    pub(super) packets: Vec<Packet>,
}

/// What became of it. Without steps the packets are still to be applied, also
/// because one of them is wrong and the device has to say so.
#[derive(Default)]
struct Converted {
    source: Source,
    failed: bool,
    steps: Option<Steps>,
    ranges: Vec<Range<u64>>,
}

pub(super) struct Finished {
    pub(super) commands: Vec<Command>,
    pub(super) ranges: Vec<Range<u64>>,
    pub(super) target: u64,
}

enum Stage {
    Closed(Source),
    // A thread is at it. Others can only look.
    Busy(Arc<Source>),
    Ready(Converted),
    Gone,
}

/// A closed list on its way to the device.
pub(super) struct Draft {
    stage: Mutex<Stage>,
    ready: Condvar,
    looks: AtomicU32,
}

impl Draft {
    /// Takes the list as far as it is. Waits only for a thread that is at it.
    fn take(&self) -> Converted {
        let mut stage = lock(&self.stage);
        loop {
            match std::mem::replace(&mut *stage, Stage::Gone) {
                Stage::Closed(source) => {
                    return Converted {
                        source,
                        ..Default::default()
                    };
                }
                Stage::Ready(converted) => return converted,
                Stage::Gone => return Converted::default(),
                Stage::Busy(source) => {
                    *stage = Stage::Busy(source);
                    stage = self
                        .ready
                        .wait(stage)
                        .unwrap_or_else(PoisonError::into_inner);
                }
            }
        }
    }

    /// Whether the list can mean what is sought, or was searched too often to say.
    fn mentions(&self, sought: &Sought) -> bool {
        if self.looks.fetch_add(1, Ordering::Relaxed) >= batch::LOOKS {
            return true;
        }
        let stage = lock(&self.stage);
        let source = match &*stage {
            Stage::Closed(source) | Stage::Ready(Converted { source, .. }) => source,
            Stage::Busy(source) => source,
            Stage::Gone => return false,
        };
        source.packets.iter().any(|packet| packet.mentions(sought))
    }

    fn convert(&self, gpu: &mut Graphics) {
        let source = {
            let mut stage = lock(&self.stage);
            match std::mem::replace(&mut *stage, Stage::Gone) {
                Stage::Closed(source) => {
                    let source = Arc::new(source);
                    *stage = Stage::Busy(Arc::clone(&source));
                    source
                }
                other => {
                    *stage = other;
                    return;
                }
            }
        };
        // Whoever waits for the list must not wait forever.
        let result =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| gpu.convert(&source)));
        let (steps, ranges) = match result {
            Ok(Ok((steps, ranges))) => (Some(steps), ranges),
            _ => (None, Vec::new()),
        };
        crate::timeline::note(
            "converted",
            u64::from(steps.is_some()),
            source.packets.len() as u64,
        );
        let mut stage = lock(&self.stage);
        // This leaves one owner.
        *stage = Stage::Gone;
        *stage = Stage::Ready(Converted {
            source: Arc::into_inner(source).expect("only the stage shares it"),
            failed: steps.is_none(),
            steps,
            ranges,
        });
        drop(stage);
        self.ready.notify_all();
    }
}

/// Vectors that keep their storage from one list to the next.
struct Spares<T>(Mutex<Vec<Vec<T>>>);

impl<T> Default for Spares<T> {
    fn default() -> Self {
        Self(Mutex::default())
    }
}

impl<T> Spares<T> {
    fn take(&self) -> Vec<T> {
        lock(&self.0).pop().unwrap_or_default()
    }

    fn give(&self, mut spare: Vec<T>) {
        spare.clear();
        if spare.capacity() == 0 {
            return;
        }
        let mut spares = lock(&self.0);
        if spares.len() < SPARES {
            spares.push(spare);
        }
    }
}

/// What ended. The next lists can use most of it.
enum Waste {
    Commands(Vec<Command>),
    Packets(Vec<Packet>),
}

#[derive(Default)]
struct Work {
    drafts: VecDeque<Arc<Draft>>,
    waste: VecDeque<Waste>,
    // Lists that a thread is at.
    busy: usize,
    asleep: usize,
    // Someone waits until no list is left.
    awaited: usize,
    end: bool,
}

pub(super) struct Converter {
    on: AtomicBool,
    work: Mutex<Work>,
    news: Condvar,
    done: Condvar,
    threads: Mutex<Vec<std::thread::JoinHandle<()>>>,
    commands: Spares<Command>,
    packets: Spares<Packet>,
    tables: Arc<Depot<roots::Tables>>,
    states: Arc<Depot<pipeline::State>>,
    pub(super) index: Index,
}

impl Default for Converter {
    fn default() -> Self {
        Self {
            on: AtomicBool::default(),
            work: Mutex::default(),
            news: Condvar::default(),
            done: Condvar::default(),
            threads: Mutex::default(),
            commands: Spares::default(),
            packets: Spares::default(),
            tables: Arc::new(Depot::new(TABLES)),
            states: Arc::new(Depot::new(STATES)),
            index: Index::default(),
        }
    }
}

impl Converter {
    /// Begins to take lists. Without threads everything stays with the device.
    pub(super) fn start(self: &Arc<Self>) {
        let mut threads_now = lock(&self.threads);
        for i in 0..limits().0 {
            let own = Arc::clone(self);
            let thread = std::thread::Builder::new()
                .name(format!("black-lists-{i}"))
                .stack_size(4 << 20)
                .spawn(move || own.run());
            let Ok(thread) = thread else { break };
            threads_now.push(thread);
        }
        self.on.store(!threads_now.is_empty(), Ordering::Release);
    }

    /// Ends the threads, before the device ends.
    pub(super) fn close(&self) {
        self.on.store(false, Ordering::Release);
        let left = {
            let mut work = lock(&self.work);
            work.end = true;
            (
                std::mem::take(&mut work.drafts),
                std::mem::take(&mut work.waste),
            )
        };
        self.news.notify_all();
        self.done.notify_all();
        drop(left);
        for thread in std::mem::take(&mut *lock(&self.threads)) {
            let _ = thread.join();
        }
    }

    fn run(self: Arc<Self>) {
        // It stands in for the one with the device, whose code it uses.
        let mut gpu = Graphics::default();
        gpu.roots.index = Some(Arc::clone(&self));
        gpu.use_spares(&self);
        gpu.lists.insert(LIST, CommandList::default());
        gpu.current = LIST;
        #[cfg(target_os = "android")]
        let mut place = crate::native::affinity::Helper::new();
        let mut work = lock(&self.work);
        while !work.end {
            if let Some(draft) = work.drafts.pop_front() {
                work.busy += 1;
                drop(work);
                // The list was reset if nobody else has it.
                if Arc::strong_count(&draft) > 1 {
                    draft.convert(&mut gpu);
                }
                drop(draft);
                #[cfg(target_os = "android")]
                place.sample();
                work = lock(&self.work);
                work.busy -= 1;
                if work.awaited != 0 && work.busy == 0 && work.drafts.is_empty() {
                    self.done.notify_all();
                }
            } else if let Some(waste) = work.waste.pop_front() {
                drop(work);
                match waste {
                    Waste::Commands(mut commands) => {
                        gpu.salvage(&mut commands);
                        self.commands.give(commands);
                    }
                    Waste::Packets(packets) => self.packets.give(packets),
                }
                work = lock(&self.work);
            } else {
                work.asleep += 1;
                work = self.news.wait(work).unwrap_or_else(PoisonError::into_inner);
                work.asleep -= 1;
            }
        }
    }

    pub(super) fn on(&self) -> bool {
        self.on.load(Ordering::Relaxed) && trial::on(trial::CONVERT)
    }

    fn add(&self, add: impl FnOnce(&mut Work)) {
        let mut work = lock(&self.work);
        if work.end {
            return;
        }
        add(&mut work);
        let wake = work.asleep != 0;
        drop(work);
        if wake {
            self.news.notify_one();
        }
    }

    /// Leaves something for whenever a thread is awake. Waking one costs the
    /// queue more than most of these lists.
    fn leave(&self, waste: Waste) {
        let mut work = lock(&self.work);
        if work.end {
            return;
        }
        work.waste.push_back(waste);
        let wake = work.asleep != 0 && work.waste.len() >= LEFT;
        drop(work);
        if wake {
            self.news.notify_one();
        }
    }

    /// Takes a closed list unless it is not worth it. `targets` are the back
    /// buffers: whoever submits needs to know what a list does with those.
    pub(super) fn offer(
        &self,
        kind: u32,
        pso: u64,
        packets: &mut Vec<Packet>,
        targets: &[u64],
    ) -> Option<Arc<Draft>> {
        if !self.on()
            || kind == 1
            || packets.len() < limits().1
            || packets.iter().any(|packet| packet.stays(targets))
        {
            return None;
        }
        let source = Source {
            kind,
            pso,
            packets: std::mem::take(packets),
        };
        let draft = Arc::new(Draft {
            stage: Mutex::new(Stage::Closed(source)),
            ready: Condvar::new(),
            looks: AtomicU32::new(0),
        });
        self.add(|work| work.drafts.push_back(Arc::clone(&draft)));
        Some(draft)
    }

    /// Waits until no list needs the index any more.
    pub(super) fn settle(&self) {
        let mut work = lock(&self.work);
        work.awaited += 1;
        while !work.end && (work.busy != 0 || !work.drafts.is_empty()) {
            work = self.done.wait(work).unwrap_or_else(PoisonError::into_inner);
        }
        work.awaited -= 1;
    }

    /// Storage for the next recording.
    pub(super) fn paper(&self) -> Vec<Packet> {
        self.packets.take()
    }

    pub(super) fn give_paper(&self, packets: Vec<Packet>) {
        self.packets.give(packets);
    }

    /// Storage for the commands of a list.
    pub(super) fn sheets(&self) -> Vec<Command> {
        self.commands.take()
    }

    /// Frees what a list recorded before.
    pub(super) fn clear(&self, commands: &mut Vec<Command>) {
        if commands.is_empty() || !self.on() {
            commands.clear();
            return;
        }
        let old = std::mem::take(commands);
        self.leave(Waste::Commands(old));
    }
}

impl Packet {
    /// Whether whoever submits the list has to see this first.
    fn stays(&self, targets: &[u64]) -> bool {
        self.names(|id| targets.contains(&id))
    }
}

impl Graphics {
    /// Draws take their objects from what `salvage` left, here or elsewhere.
    pub(super) fn use_spares(&mut self, converter: &Converter) {
        self.roots.spare = converter.tables.open();
        self.pipeline.spare = converter.states.open();
    }

    /// Keeps the tables and states of commands that ended.
    fn salvage(&mut self, commands: &mut Vec<Command>) {
        use surfaces::{Action, Operation};
        for command in commands.drain(..) {
            match command {
                Command::Draw(call)
                | Command::Surface(Operation {
                    action: Action::Draw(call),
                    ..
                }) => call.salvage(&mut self.pipeline, &mut self.roots),
                Command::Dispatch(dispatch) => dispatch.salvage(&mut self.roots),
                _ => {}
            }
        }
    }

    /// The commands of a closed list, the upload memory that they read and the
    /// back buffer that they draw on, or zero.
    pub(super) fn finish_draft(&mut self, draft: &Draft) -> Result<Finished> {
        let Converted {
            mut source,
            failed,
            steps,
            ranges,
        } = draft.take();
        let outcome = if failed { 2 } else { usize::from(steps.is_none()) };
        self.queue.drafts[outcome] += 1;
        crate::timeline::note(
            "draft",
            outcome as u64,
            source.packets.len() as u64,
        );
        let previous = self.current;
        let list = CommandList {
            kind: source.kind,
            late: true,
            ..Default::default()
        };
        self.lists.insert(LIST, list);
        self.select_list(LIST);
        self.commands = self.converter.sheets();
        self.recording = true;
        let result = if let Some(steps) = steps {
            self.pipeline.put_ranges(ranges);
            self.follow(steps, &mut source.packets)
        } else {
            self.pipeline
                .reset(&self.roots, source.pso)
                .and_then(|()| self.replay(LIST, source.packets.drain(..)))
        };
        self.schedule_buffer_copies(LIST);
        self.apply_discards(LIST);
        self.recording = false;
        let finished = Finished {
            commands: std::mem::take(&mut self.commands),
            ranges: self.pipeline.take_ranges(),
            target: self.recorded_target,
        };
        self.select_list(previous);
        self.lists.remove(&LIST);
        let packets = source.packets;
        self.converter.leave(Waste::Packets(packets));
        result.map(|()| finished)
    }

    /// All that recordings can call this object by, if it is a buffer or an image.
    /// Other objects can be behind what they say about something else.
    pub(super) fn sought(&self, handle: u64) -> Option<Sought> {
        let Some(image) = self.surfaces.get(&handle) else {
            return Some(Sought {
                handle,
                slices: 0..0,
                addresses: self.memory.addresses_of(handle)?,
            });
        };
        let second = image.key.relative(1).handle;
        Some(Sought {
            handle,
            slices: second..second + u64::from(image.layers) - 1,
            addresses: RangeInclusive::new(1, 0),
        })
    }

    /// Leaves no list that may still name an object, which any can if it is not
    /// one to look for. Those that were submitted keep it on their own, unless it
    /// is one that only the index has.
    pub(super) fn finish_drafts(&mut self, kept: bool, sought: Option<&Sought>) -> Result<()> {
        if sought.is_none() {
            self.converter.settle();
        }
        if kept {
            return Ok(());
        }
        let mentions = |draft: &Arc<Draft>| sought.is_none_or(|sought| draft.mentions(sought));
        let waiting: Vec<_> = (self.lists.iter())
            .filter(|(_, list)| list.draft.as_ref().is_some_and(mentions))
            .map(|(&id, _)| id)
            .collect();
        for id in waiting {
            self.select_list(id);
            self.recall_commands()?;
        }
        Ok(())
    }
}

#[test]
fn a_few_ended_lists_wake_nobody() {
    let converter = Arc::new(Converter::default());
    converter.start();
    let settled = |waste: usize| {
        for _ in 0..200 {
            let work = lock(&converter.work);
            if work.asleep == limits().0 && work.waste.len() == waste {
                return true;
            }
            drop(work);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        false
    };
    assert!(settled(0));
    for _ in 1..LEFT {
        converter.leave(Waste::Packets(Vec::with_capacity(4)));
    }
    std::thread::sleep(std::time::Duration::from_millis(20));
    assert!(settled(LEFT - 1));
    converter.leave(Waste::Packets(Vec::with_capacity(4)));
    assert!(settled(0));
    assert_eq!(lock(&converter.packets.0).len(), LEFT);
    converter.close();
}

#[test]
fn what_names_a_back_buffer_stays_with_whoever_submits() {
    let resolve = |dst, src| {
        Packet::Resolve(Box::new(batch_args::ResolveCall {
            dst: (dst, 0),
            src: (src, 0),
            format: 28,
            part: None,
        }))
    };
    for (packet, stays) in [
        (resolve(5, 6), false),
        (resolve(7, 6), true),
        (resolve(5, 8), true),
        (Packet::Copy(5, 8, None), true),
        (Packet::Copy(5, 6, None), false),
        (Packet::Discard(7, true), true),
        (Packet::Discard(5, true), false),
    ] {
        assert_eq!(packet.stays(&[7, 8]), stays);
    }
}

#[test]
fn a_bad_packet_costs_one_call_in_each_draft_path() -> Result<()> {
    let mut g = Graphics::default();
    // An unknown alias needs the device. A bad index format makes the
    // converter hand back the whole recording for replay.
    let alias = Packet::Barrier(1, 123, [0; 3]);
    for (outcome, bad) in [alias.clone(), alias, Packet::Index(1, [4, 28])]
        .into_iter()
        .enumerate()
    {
        let source = Source {
            packets: vec![
                Packet::Barrier(2, 0, [0; 3]),
                bad,
                Packet::Barrier(2, 0, [0; 3]),
            ],
            ..Default::default()
        };
        let draft = Draft {
            stage: Mutex::new(Stage::Closed(source)),
            ready: Condvar::new(),
            looks: AtomicU32::new(0),
        };
        if outcome != 1 {
            let mut worker = Graphics::default();
            worker.lists.insert(LIST, CommandList::default());
            worker.current = LIST;
            draft.convert(&mut worker);
        }
        let finished = g.finish_draft(&draft)?;
        assert!(matches!(
            &finished.commands[..],
            [Command::GlobalUav, Command::GlobalUav]
        ));
        assert_eq!(g.queue.drafts[outcome], 1);
    }
    Ok(())
}

#[test]
fn a_draft_waits_on_when_a_buffer_ends_that_it_does_not_mention() -> Result<()> {
    let source = |buffer| Source {
        packets: vec![Packet::Barrier(2, buffer, [0; 3])],
        ..Default::default()
    };
    let draft = |stage| {
        Arc::new(Draft {
            stage: Mutex::new(stage),
            ready: Condvar::new(),
            looks: AtomicU32::new(0),
        })
    };
    let mut g = Graphics::default();
    g.memory = memory::Memory::uav_fixture();
    let closed = |g: &mut Graphics, list, buffer| {
        let entry = CommandList {
            draft: Some(draft(Stage::Closed(source(buffer)))),
            ..Default::default()
        };
        g.lists.insert(list, entry);
    };
    closed(&mut g, 10, 3);
    closed(&mut g, 11, 2);
    let sought = g.sought(3).unwrap();
    let waits = |g: &Graphics, list| g.lists[&list].draft.is_some();
    for _ in 0..batch::LOOKS {
        g.finish_drafts(false, Some(&sought))?;
        assert!(!waits(&g, 10) && waits(&g, 11));
    }
    // Nobody looks for ever.
    g.finish_drafts(false, Some(&sought))?;
    assert!(!waits(&g, 11));
    // A memory heap has other names in lists.
    assert!(g.sought(90).is_none());
    closed(&mut g, 12, 2);
    g.finish_drafts(true, None)?;
    assert!(waits(&g, 12));
    g.finish_drafts(false, None)?;
    assert!(!waits(&g, 12));
    // Nobody has to wait for a thread that is at the list, nor for one that took it.
    for (buffer, named) in [(3, true), (2, false)] {
        let ready = Converted {
            source: source(buffer),
            ..Default::default()
        };
        let busy = Stage::Busy(Arc::new(source(buffer)));
        for stage in [Stage::Closed(source(buffer)), busy, Stage::Ready(ready)] {
            assert_eq!(draft(stage).mentions(&sought), named);
        }
    }
    assert!(!draft(Stage::Gone).mentions(&sought));
    Ok(())
}

#[test]
fn an_image_is_sought_by_all_of_its_slices() {
    let mut g = Graphics::default();
    let mut image = surfaces::test_texture(1, 4);
    image.layers = 3;
    let handle = image.key.handle;
    let slices = [0, 1, 2, 3].map(|slice| image.key.relative(slice).handle);
    g.surfaces.insert(handle, image);
    let sought = |g: &Graphics| {
        let sought = g.sought(handle).unwrap();
        slices.map(|slice| Packet::Discard(slice, true).mentions(&sought))
    };
    assert_eq!(sought(&g), [true, true, true, false]);
    g.surfaces.get_mut(&handle).unwrap().layers = 1;
    assert_eq!(sought(&g), [true, false, false, false]);
}
