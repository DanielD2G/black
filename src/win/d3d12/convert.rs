//! Threads that turn closed command lists into commands. Neither the program,
//! which goes on with its next list, nor the queue has to do that then. They
//! have no device, so what needs one stays as it was recorded for whoever runs
//! the list, see `Steps`.
use super::*;
use crate::hash::Numbers;
use crate::trial;
use pipeline::Steps;
use std::collections::VecDeque;
use std::ops::Range;
use std::sync::{
    Arc, Condvar, LazyLock, Mutex, MutexGuard, PoisonError, RwLock,
    atomic::{AtomicBool, Ordering},
};

/// How many vectors of each kind wait for their next use.
const SPARES: usize = 32;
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
    Busy,
    Ready(Converted),
    Gone,
}

/// A closed list on its way to the device.
pub(super) struct Draft {
    stage: Mutex<Stage>,
    ready: Condvar,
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
                Stage::Busy => {
                    *stage = Stage::Busy;
                    stage = self
                        .ready
                        .wait(stage)
                        .unwrap_or_else(PoisonError::into_inner);
                }
            }
        }
    }

    fn convert(&self, gpu: &mut Graphics) {
        let source = {
            let mut stage = lock(&self.stage);
            match std::mem::replace(&mut *stage, Stage::Busy) {
                Stage::Closed(source) => source,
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
        *lock(&self.stage) = Stage::Ready(Converted {
            source,
            failed: steps.is_none(),
            steps,
            ranges,
        });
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

/// What ended and only has to be freed.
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

#[derive(Default)]
pub(super) struct Converter {
    on: AtomicBool,
    work: Mutex<Work>,
    news: Condvar,
    done: Condvar,
    threads: Mutex<Vec<std::thread::JoinHandle<()>>>,
    commands: Spares<Command>,
    packets: Spares<Packet>,
    pub(super) index: Index,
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
                    Waste::Commands(commands) => self.commands.give(commands),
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
        self.add(|work| work.waste.push_back(Waste::Commands(old)));
    }
}

impl Packet {
    /// Whether whoever submits the list has to see this first.
    fn stays(&self, targets: &[u64]) -> bool {
        let named = |id: u64| targets.contains(&id);
        match self {
            Self::Outputs(views) => {
                (views.colors.iter().chain(&views.depth)).any(|view| named(view.resource))
            }
            Self::Clear(clear) => named(clear.0.resource),
            Self::Barrier(kind, handle, [layer, before, _]) => {
                // An aliasing barrier names a second resource in the other fields.
                named(*handle)
                    || *kind == 1 && named(u64::from(*layer) | u64::from(*before) << 32)
            }
            Self::Copy(dst, src, _) => named(*dst) || named(*src),
            Self::Texture(copy) => named(copy.dst.handle) || named(copy.src.handle),
            _ => false,
        }
    }
}

impl Graphics {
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
        (self.converter).add(|work| work.waste.push_back(Waste::Packets(packets)));
        result.map(|()| finished)
    }

    /// Leaves no list that may still name an object. Those that were submitted
    /// keep it on their own, unless it is one that only the index has.
    pub(super) fn finish_drafts(&mut self, kept: bool) -> Result<()> {
        self.converter.settle();
        if kept {
            return Ok(());
        }
        let waiting: Vec<_> = (self.lists.iter())
            .filter(|(_, list)| list.draft.is_some())
            .map(|(&id, _)| id)
            .collect();
        for id in waiting {
            self.select_list(id);
            self.recall_commands()?;
        }
        Ok(())
    }
}
