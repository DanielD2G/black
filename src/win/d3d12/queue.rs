//! Submissions run on a thread of Black's own, so ExecuteCommandLists returns at
//! once as it does on Windows. Everything that a command queue orders goes through
//! `Queue` and runs in that order, except that compute queues do not wait behind
//! graphics that they do not depend on. Whatever a program may do in the meantime takes
//! the device between two commands, and the rest waits until the queue is empty.
pub(super) mod producer;
use super::*;
use crate::trial;
use crate::vm::{fast::Context, gate::Gate};
use crate::win::{load::frame::Stamp, xinput::BlackPad};
use flight::{Event, Operation, Owned, Shared as Lent};
use producer::Trace;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ops::Range;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

unsafe extern "C" {
    fn black_gpu_prior_fence12(raw: *mut c_void) -> *mut c_void;
    fn black_gpu_await12(
        raw: *mut c_void,
        fence: *mut c_void,
        limit: u64,
        elapsed: *mut u64,
    ) -> i32;
    fn black_gpu_behind12(raw: *mut c_void) -> u32;
    fn black_gpu_long_pass12(raw: *mut c_void) -> i32;
    fn black_gpu_passing12(raw: *mut c_void) -> i32;
    fn black_gpu_awaited12(raw: *mut c_void, elapsed: u64);
    fn black_gpu_hungry12(raw: *mut c_void, reserve: u32) -> i32;
}

/// Frames that a program may present before the queue reached the first of them.
const AHEAD: u32 = 1;
/// How long someone sleeps before looking at the device again.
const NAP: Duration = Duration::from_micros(300);
/// This many commands are worth a submission before the device is idle.
const SLICE: usize = 100;
/// Fewer are not worth one while another list comes at once.
const FEW: usize = 32;
/// After how many more commands a long list asks again.
const LOOK: usize = 16;
/// How long a wait for the device lasts at most, in nanoseconds.
pub(super) const PATIENCE: u64 = 5_000_000_000;
/// How often the queue looks at new work while the device has enough.
const GLANCE: Duration = Duration::from_micros(250);
/// For how many frames a compute queue counts as one that will come back.
const RECENT: u64 = 3;
/// A command takes less than this, and waking up takes longer.
pub(super) const SPIN: Duration = Duration::from_micros(60);
/// How long the queue respects a reservation. Its owner can be suspended.
const HOLD: u64 = 1_000_000;
/// How long someone waits for a device that is not here. The thread that took it
/// may have left it behind and sleep.
const GONE: Duration = Duration::from_millis(1);
/// The queue answers this many requests to stop with one more command, so it
/// always gets somewhere.
const TURN: u32 = 3;
/// How often an idle queue looks at the heaps, and how many times in a row.
const TICK: Duration = Duration::from_micros(700);
const TICKS: u32 = 128;

fn clock() -> u64 {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    START.elapsed().as_nanos() as u64
}

/// Whether compute queues may overtake graphics.
fn overtakes() -> bool {
    static ENABLED: LazyLock<bool> =
        LazyLock::new(|| std::env::var_os("BLACK_ASYNC12").is_none_or(|v| v != "0"));
    *ENABLED
}

/// Whether the device gets part of what was recorded before it runs out of work.
fn feeds() -> bool {
    static ENABLED: LazyLock<bool> =
        LazyLock::new(|| std::env::var_os("BLACK_FEED12").is_none_or(|v| v != "0"));
    *ENABLED
}

/// A short last batch may finish before the driver can submit the next one.
/// Keep an extra batch in flight when enough commands amortize the split.
fn feed_reserve(fresh: usize) -> u32 {
    if fresh < SLICE {
        0
    } else if trial::on(trial::EARLIER) {
        2
    } else {
        1
    }
}

/// Whether an idle queue already looks at what the program records.
fn looks_ahead() -> bool {
    static ENABLED: LazyLock<bool> =
        LazyLock::new(|| std::env::var_os("BLACK_AHEAD12").is_none_or(|v| v != "0"));
    *ENABLED
}

/// How many unfinished batches make graphics wait while a program also uses a
/// compute queue. What the device already has cannot be overtaken any more.
fn enough() -> Option<u32> {
    static ENOUGH: LazyLock<Option<u32>> = LazyLock::new(|| {
        let n = std::env::var("BLACK_PACE12")
            .ok()
            .and_then(|v| v.parse().ok());
        Some(n.unwrap_or(2)).filter(|&n| n != 0).map(|n| n.max(2))
    });
    *ENOUGH
}

/// How many released objects may wait for the queue.
const KEPT: usize = 1024;

pub(in crate::win) fn enabled() -> bool {
    static ENABLED: LazyLock<bool> =
        LazyLock::new(|| std::env::var_os("BLACK_QUEUE12").is_none_or(|v| v != "0"));
    *ENABLED
}

/// The commands of a closed list. The program can submit them again, or record
/// the list anew while an earlier submission still runs. Only the holder of the
/// device touches it.
#[derive(Default)]
pub(super) struct Recorded {
    commands: Vec<Command>,
    // Upload memory that its vertices and indices come from.
    ranges: Vec<Range<u64>>,
    // Holds both until the list starts.
    draft: Option<Arc<convert::Draft>>,
}

impl Recorded {
    fn is_empty(&self) -> bool {
        self.commands.is_empty() && self.draft.is_none()
    }
}

pub(super) type Shared = Rc<RefCell<Recorded>>;

/// The storage of a submission that finished, for the next recording.
pub(super) fn reuse(recorded: Shared) -> Option<Vec<Command>> {
    Some(Rc::try_unwrap(recorded).ok()?.into_inner().commands)
}

pub(super) struct Submission {
    origin: u64,
    pub(super) allocator: u64,
    // The back buffer it draws on, or zero.
    target: u64,
    recorded: Shared,
}

pub(super) enum Item {
    Execute(Submission),
    /// The end of the lists that one call submitted.
    End(u32, u64),
    Signal(u64, u64, u64),
    Present {
        origin: u64,
        interval: u32,
        flags: u32,
    },
    /// What compute queues ordered up to this number has to run first.
    Join(u64),
}

impl Item {
    fn origin(&self) -> u64 {
        match self {
            Item::Execute(from) => from.origin,
            Item::Present { origin, .. } | Item::Signal(_, _, origin) | Item::End(_, origin) => {
                *origin
            }
            Item::Join(_) => 0,
        }
    }
    /// Whether it draws on the back buffer or shows it.
    pub(super) fn frames(&self) -> bool {
        match self {
            Item::Execute(from) => from.target != 0,
            Item::Present { .. } => true,
            _ => false,
        }
    }
}

/// How orders will leave the back buffer: its state, and whether it is ready to
/// be shown.
#[derive(Clone, Copy)]
pub(super) struct Back {
    state: u32,
    shown: bool,
}

impl Back {
    pub(super) fn advance(&mut self) {
        self.state = PRESENT;
        self.shown = false;
    }
}

struct Running {
    from: Submission,
    body: Recorded,
    place: Place,
    start: Option<(Stamp, usize)>,
}

/// The calls that a compute queue gets each time it waits for graphics.
#[derive(Default)]
struct Round {
    // The value it waited for.
    value: u64,
    calls: u32,
    // How many there were the time before.
    usual: u32,
    // Graphics went on to a later value.
    over: bool,
}

#[derive(Default)]
pub(super) struct Queue {
    items: VecDeque<Item>,
    // What compute queues ordered, each with the number of `items` that has to
    // run before it.
    ahead: VecDeque<(u64, Item)>,
    // How many of each have run.
    taken: [u64; 2],
    // How many of `items` have to run before the next order of a compute queue.
    after: u64,
    // The fence that a compute queue waited for last, and what came since.
    link: u64,
    round: Round,
    // The lists of a compute queue run now.
    apart: bool,
    // The frame after the last one with work of a compute queue.
    used: u64,
    // The device may wait here until the GPU needs more.
    paced: bool,
    // Stopped between two commands.
    running: Option<Box<Running>>,
    // The thread that runs the queue has the device now.
    driving: bool,
    // The lists of the call that runs now need a submission, for the back buffer.
    commands: bool,
    rendering: bool,
    // Someone waits for what the device has not received yet.
    flush: bool,
    pub(super) presents: u32,
    // Commands of the batch that is still open.
    fresh: usize,
    // How many of them there were when the queue last asked whether the device
    // needs them.
    looked: usize,
    // The allocator of the running list while it may go in two batches.
    splits: Option<u64>,
    // How the back buffer will be left by what is queued: its state, and whether
    // it is ready to be shown.
    state: u32,
    shown: bool,
    // The older batch is being waited for without the device. Nobody else may
    // retire it.
    waiting: Arc<AtomicBool>,
    // A thread that waited for an empty queue found new work in it.
    impatient: bool,
    // Lists, frames, times someone came in between, waits for the older batch.
    counts: [u64; 4],
    drains: BTreeMap<String, u64>,
    pub(super) future_waits: u64,
    // Closed lists that came as steps, before a thread got to them, and those
    // with an error.
    pub(super) drafts: [u64; 3],
    // What the program released while commands that may name it were in here,
    // each with how many orders have to run before it can end.
    kept: VecDeque<(u64, [u64; 2])>,
}

impl Queue {
    // A notification can come from a later caller, and may wake no one.
    // Record the heads without replacing their actual submitting thread.
    fn trace_ready(&self, wake: &producer::Wake, why: u64) {
        if delivery::enabled() {
            delivery::event(
                if wake.armed() {
                    Mark::Notify
                } else {
                    Mark::NotifyUnarmed
                },
                why,
                self.items.len() as u64,
                self.ahead.len() as u64,
            );
            delivery::event(
                Mark::Heads,
                self.running.as_ref().map_or(0, |r| r.from.origin),
                self.items.front().map_or(0, Item::origin),
                self.ahead.front().map_or(0, |v| v.1.origin()),
            );
        }
    }
    pub(super) fn busy(&self) -> bool {
        self.running.is_some() || !self.items.is_empty() || !self.ahead.is_empty()
    }

    /// Queues an order. Those of compute queues only follow each other and what
    /// their queue waits for.
    fn push(&mut self, item: Item, apart: bool) {
        if apart {
            self.used = self.counts[1] + 1;
            self.round.calls += u32::from(matches!(item, Item::End(_, _)));
            self.ahead.push_back((self.after, item));
        } else {
            self.items.push_back(item);
        }
    }

    /// Queues orders that were taken out of here, while it is empty.
    pub(super) fn restore(&mut self, items: Vec<Item>) {
        if delivery::enabled() {
            for item in &items {
                delivery::event(Mark::Restore, item.origin(), 0, 0);
            }
        }
        let frames = items.iter().filter(|i| matches!(i, Item::Present { .. }));
        self.presents += frames.count() as u32;
        self.items.extend(items);
    }

    /// Notes that a queue waits for a signal which is still in here.
    fn wait_for(&mut self, id: u64, value: u64, apart: bool) {
        if apart && (self.link != id || self.round.value < value) {
            self.link = id;
            // Several waits in a row are one.
            let usual = Some(self.round.calls).filter(|&n| n != 0);
            self.round = Round {
                value,
                usual: usual.unwrap_or(self.round.usual),
                ..Default::default()
            };
        }
        let brings = |item: &Item| matches!(item, Item::Signal(f, v, _) if *f == id && *v >= value);
        let graphics = self.items.iter().position(brings);
        let compute = self.ahead.iter().position(|(_, item)| brings(item));
        match (apart, graphics, compute) {
            (true, Some(at), None) => {
                let ordinal = self.taken[0] + at as u64 + 1;
                self.after = self.after.max(ordinal);
                delivery::event(
                    Mark::WaitGraphics,
                    self.items[at].origin(),
                    ordinal,
                    self.after,
                );
            }
            (false, None, Some(at)) => {
                delivery::event(
                    Mark::WaitCompute,
                    self.ahead[at].1.origin(),
                    self.taken[1] + at as u64 + 1,
                    0,
                );
                self.items
                    .push_back(Item::Join(self.taken[1] + at as u64 + 1));
            }
            _ => {}
        }
    }

    /// The next order, and whether it comes from a compute queue. `passing` tells
    /// that graphics go on with an open pass, which is not worth a cut.
    fn next(&mut self, passing: bool) -> Option<(Item, bool)> {
        let graphics = match self.items.front() {
            Some(Item::Join(n)) => *n <= self.taken[1],
            Some(_) => self.rendering || passing || !self.overtaking(),
            None => false,
        };
        let apart = self.apart || !graphics;
        let item = if apart {
            self.ahead.pop_front()?.1
        } else {
            self.items.pop_front()?
        };
        if let Item::Signal(id, value, _) = item {
            self.round.over |= id == self.link && value > self.round.value;
        }
        self.taken[usize::from(apart)] += 1;
        Some((item, apart))
    }

    fn put_back(&mut self, item: Item, apart: bool) {
        self.taken[usize::from(apart)] -= 1;
        if apart {
            self.ahead.push_front((0, item));
        } else {
            self.items.push_front(item);
        }
    }

    /// Whether a compute queue may soon order something that goes first. It will
    /// wait for the same fence as before, so not while graphics have to signal it,
    /// nor once it got as much as the last time.
    fn expects_compute(&self) -> bool {
        let round = &self.round;
        self.paced
            && self.used != 0
            && self.used + RECENT > self.counts[1]
            && (self.link == 0
                || round.over
                || round.calls < round.usual
                || !trial::on(trial::ROUND))
            && !(self.items.iter()).any(|i| matches!(i, Item::Signal(f, _, _) if *f == self.link))
    }

    /// Keeps a released object until all orders so far have run.
    fn keep(&mut self, id: u64) {
        let ends = [
            self.taken[0] + self.items.len() as u64,
            self.taken[1] + self.ahead.len() as u64,
        ];
        if self.kept.iter().all(|k| k.0 != id) {
            self.kept.push_back((id, ends));
        }
    }

    /// The next released object that no order names any more.
    pub(in crate::win) fn spent(&mut self) -> Option<u64> {
        let ends = self.kept.front()?.1;
        let ran = self.between() && self.taken[0] >= ends[0] && self.taken[1] >= ends[1];
        (ran || !self.busy()).then(|| self.kept.pop_front().unwrap().0)
    }

    /// How many released objects still wait.
    pub(super) fn late(&self) -> usize {
        self.kept.len()
    }

    /// Forgets everything that has not run.
    pub(super) fn clear(&mut self) {
        self.running = None;
        self.items.clear();
        self.ahead.clear();
        self.after = 0;
        self.apart = false;
        self.presents = 0;
        self.commands = false;
        self.rendering = false;
    }

    /// Whether the batch can end here, after a whole submission.
    pub(super) fn between(&self) -> bool {
        self.running.is_none() && !self.commands && !self.rendering
    }

    /// Lets the holder of the device end a batch between two submissions.
    pub(super) fn drives(&mut self, driving: bool) -> bool {
        std::mem::replace(&mut self.driving, driving)
    }

    fn ready(&self, open: bool) -> bool {
        self.busy() || self.flush && open
    }

    /// Whether a short batch is better off with the list that runs right after it.
    fn follows(&self) -> bool {
        if self.fresh >= FEW || !self.ahead.is_empty() || !trial::on(trial::GROUP) {
            return false;
        }
        let next = self.items.iter().find(|i| !matches!(i, Item::End(_, _)));
        matches!(next, Some(Item::Execute(from)) if !from.recorded.borrow().is_empty())
    }

    /// Whether a compute queue can go on before graphics do.
    fn overtaking(&self) -> bool {
        self.ahead.front().is_some_and(|a| a.0 <= self.taken[0])
    }

    /// Whether a queued signal will bring the fence to this value.
    pub(super) fn covers(&self, id: u64, value: u64) -> bool {
        let mut all = self.items.iter().chain(self.ahead.iter().map(|(_, i)| i));
        all.any(|item| matches!(item, Item::Signal(f, v, _) if *f == id && *v >= value))
    }

    /// Whether someone other than the thread that runs the queue has the device
    /// in the middle of it. No batch may end then.
    pub(super) fn interrupted(&self) -> bool {
        self.busy() && !self.driving
    }

    /// Whether the device needs what is recorded before the running list, of
    /// which `left` commands remain, comes to its end.
    pub(super) fn cuts(&mut self, raw: *mut c_void, left: usize) -> bool {
        let fresh = self.fresh.saturating_sub(left);
        if fresh < self.looked {
            self.looked = 0;
        }
        if self.splits.is_none() || !trial::on(trial::CUT) || fresh < SLICE.max(self.looked + LOOK)
        {
            return false;
        }
        self.looked = fresh;
        unsafe { black_gpu_hungry12(raw, feed_reserve(fresh)) != 0 }
    }

    pub(super) fn wants_flush(&mut self) {
        self.flush = true;
    }

    pub(super) fn report_frame(&self, frame: u32) {
        if (frame == 1 || frame.is_multiple_of(1000)) && *roots::stats::ENABLED {
            self.report();
        }
        asks::frame();
    }

    fn drain_for(&mut self, method: &str) {
        let count = match self.drains.get_mut(method) {
            Some(count) => count,
            None => self.drains.entry(method.to_owned()).or_default(),
        };
        *count += 1;
        if *count == 1 || *count >= 1024 && count.is_power_of_two() {
            eprintln!("compat D3D12 queue drain method={method} count={count}");
        }
    }

    fn report(&self) {
        let drains: u64 = self.drains.values().sum();
        let future = self.future_waits;
        let [lists, frames, yields, waits] = self.counts;
        let [steps, early, wrong] = self.drafts;
        let [shared, written, known, resolved, same] = pipeline::resident_counts();
        eprintln!(
            "D3D12 queue lists={lists} frames={frames} yields={yields} waits={waits} converted={steps} early={early} wrong={wrong} shared={shared} written={written} known={known} resolved={resolved} same={same} drains={drains} future_waits={future} {}",
            roots::stats::report()
        );
    }

    pub(super) fn waiting(&self) -> bool {
        self.waiting.load(Ordering::Acquire)
    }
}

#[test]
fn a_full_slice_can_run_before_either_of_two_short_batches_finishes() {
    assert_eq!(feed_reserve(SLICE - 1), 0);
    assert_eq!(feed_reserve(SLICE), 2);
    assert_eq!(feed_reserve(usize::MAX), 2);
}

#[test]
fn a_short_batch_waits_only_for_a_list_that_comes_at_once() {
    let list = |commands: usize| {
        let recorded = Recorded {
            commands: (0..commands).map(|_| Command::GlobalUav).collect(),
            ..Default::default()
        };
        Item::Execute(Submission {
            origin: 0,
            allocator: 0,
            target: 0,
            recorded: Rc::new(RefCell::new(recorded)),
        })
    };
    let queue = |fresh, items: Vec<Item>| Queue {
        fresh,
        items: items.into(),
        ..Default::default()
    };
    assert!(queue(1, vec![list(5)]).follows());
    assert!(queue(1, vec![Item::End(0, 0), list(5)]).follows());
    assert!(!queue(FEW, vec![list(5)]).follows());
    // Nothing comes, someone waits for a value, or a list brings no commands.
    assert!(!queue(1, vec![Item::End(0, 0)]).follows());
    assert!(!queue(1, vec![Item::Signal(1, 1, 0), list(5)]).follows());
    assert!(!queue(1, vec![list(0)]).follows());
    // A compute queue may go first.
    let mut both = queue(1, vec![list(5)]);
    both.push(Item::End(0, 0), true);
    assert!(!both.follows());
}

#[test]
fn only_calls_that_need_a_busy_queue_to_drain_count() {
    let img = crate::tests::vm(&[0xc3]).image;
    let mut g = Graphics::default();
    let cpu = Cpu::default();
    assert!(!g.stops("ResizeBuffers", &cpu, &img));
    g.queue.items.push_back(Item::End(0, 0));
    assert!(!g.stops("CheckFeatureSupport", &cpu, &img));
    assert!(g.stops("ResizeBuffers", &cpu, &img));
    assert!(g.stops("FenceSignal", &cpu, &img));
    assert!(g.stops("FenceSignal", &cpu, &img));
    assert_eq!(g.queue.drains.len(), 2);
    assert_eq!(g.queue.drains["ResizeBuffers"], 1);
    assert_eq!(g.queue.drains["FenceSignal"], 2);
}

pub(super) enum Step {
    Idle,
    /// Someone wants the device.
    Yield,
    /// A fence or a frame made progress.
    Moved,
    /// The batch before the current one has to finish first.
    Wait,
    /// The device has enough to do. More can follow when that batch is done.
    Enough,
}

impl Graphics {
    /// Whether nothing remains to run or to finish.
    pub(super) fn settled(&self) -> bool {
        !self.pending && !self.queue.busy()
    }

    /// Takes back what an earlier submission kept, once the queue is empty.
    pub(super) fn recall_commands(&mut self) -> Result<()> {
        if self.recording || !self.commands.is_empty() {
            return Ok(());
        }
        let Some(list) = self.lists.get_mut(&self.current) else {
            return Ok(());
        };
        if let Some(recorded) = list.submitted.take() {
            if Rc::strong_count(&recorded) != 1 {
                list.submitted = Some(recorded);
                return Err("D3D12 list waits for a future signal".into());
            }
            let recorded = recorded.take();
            self.commands = recorded.commands;
            self.pipeline.put_ranges(recorded.ranges);
            list.draft = recorded.draft;
        }
        if let Some(draft) = list.draft.take() {
            let finished = self.finish_draft(&draft)?;
            self.commands = finished.commands;
            self.pipeline.put_ranges(finished.ranges);
            self.recorded_target = finished.target;
        }
        Ok(())
    }

    /// Queues closed lists, which find the back buffer as `back` says while the
    /// queue is empty. Returns false when the general path has to look at them,
    /// before anything changed.
    fn enqueue_lists(&mut self, lists: &[u64], kind: u32, back: Back) -> Result<bool> {
        self.drain_closed()?;
        if !self.queue.busy() {
            (self.queue.state, self.queue.shown) = (back.state, back.shown);
        }
        let (mut state, mut shown) = (self.queue.state, self.queue.shown);
        let mut rendering = false;
        for &id in lists {
            self.select_list(id);
            let list = &self.lists[&id];
            if self.recording
                || list.invalid
                || self
                    .allocators
                    .get(&list.allocator)
                    .is_none_or(|pool| pool.generation != list.generation)
            {
                return Ok(false);
            }
            if self.recorded_target == 0 {
                continue;
            }
            let target = self.target();
            let refused = shown && !self.local_lists();
            if target.refs == 0 || refused || self.recorded_target != target.address {
                return Ok(false);
            }
            rendering = true;
            if list.submitted.is_some() && self.queue.busy() {
                return Ok(false);
            }
            let held = list.submitted.as_ref().map(|s| s.borrow());
            let commands = held.as_ref().map_or(&self.commands, |r| &r.commands);
            for command in commands.iter().rev() {
                if let Command::Barrier { after, .. } = command {
                    state = *after;
                    break;
                }
            }
        }
        if rendering {
            shown = self.presenting12() && state == PRESENT;
        }
        (self.queue.state, self.queue.shown) = (state, shown);
        let apart = kind == 2 && !rendering && overtakes();
        for &id in lists {
            self.select_list(id);
            let commands = &mut self.commands;
            let pipeline = &mut self.pipeline;
            let list = self.lists.get_mut(&id).unwrap();
            let draft = &mut list.draft;
            let recorded = list.submitted.get_or_insert_with(|| {
                Rc::new(RefCell::new(Recorded {
                    commands: std::mem::take(commands),
                    ranges: pipeline.take_ranges(),
                    draft: draft.take(),
                }))
            });
            self.submission.queue(list.allocator);
            if crate::timeline::on() {
                let body = recorded.borrow();
                let dispatches = (body.commands.iter())
                    .filter(|c| matches!(c, Command::Dispatch(_)))
                    .count();
                let counts = [body.commands.len(), dispatches, draw_count(&body.commands)];
                let [all, dispatches, draws] = counts.map(|n| n as u64);
                let what = all * 1_000_000 + dispatches * 1000 + draws.min(999);
                crate::timeline::note("queued", kind.into(), what);
            }
            let origin = delivery::item(Work::List, id, apart as u64);
            delivery::event(Mark::Execute, id, list.close_event, origin);
            let submission = Submission {
                origin,
                allocator: list.allocator,
                target: self.recorded_target,
                recorded: recorded.clone(),
            };
            self.queue.push(Item::Execute(submission), apart);
        }
        let origin = delivery::item(Work::End, kind as u64, apart as u64);
        self.queue.push(Item::End(kind, origin), apart);
        delivery::event(Mark::Published, origin, lists.len() as u64, apart as u64);
        Ok(true)
    }

    pub(super) fn back(&self) -> Back {
        Back {
            state: self.state,
            shown: self.swap.queued(),
        }
    }

    /// Takes the lists of a call as orders, while the queue is empty. They find the
    /// back buffer as `back` says, or as it is. Returns None if only the general
    /// path can run them, before anything changed.
    pub(super) fn capture(
        &mut self,
        guest: &dyn Guest,
        queue: u64,
        [count, ptr]: [u64; 2],
        back: Option<Back>,
    ) -> Result<Option<(Vec<Item>, Back)>> {
        let kind = self.queues[&queue].1[0];
        let handles = guest.bytes(ptr, count as usize * 8)?;
        let lists = handles.as_chunks().0.iter().map(|&l| u64::from_le_bytes(l));
        let lists: Vec<_> = lists.collect();
        if (lists.iter()).any(|l| self.lists.get(l).is_none_or(|entry| entry.kind != kind)) {
            return Err("unknown D3D12 command list".into());
        }
        let back = back.unwrap_or_else(|| self.back());
        let queued = self.enqueue_lists(&lists, kind, back);
        let mut items = std::mem::take(&mut self.queue.items);
        items.extend(self.queue.ahead.drain(..).map(|(_, item)| item));
        let back = Back {
            state: self.queue.state,
            shown: self.queue.shown,
        };
        Ok(queued?.then(|| (items.into(), back)))
    }

    /// Queues what the program submits. Returns false for the general path,
    /// before anything changed.
    fn enqueue(
        &mut self,
        cpu: &Cpu,
        op: Operation,
        guest: &dyn Guest,
        chain: u64,
        open: &dyn Fn(u64) -> bool,
    ) -> Result<bool> {
        let [this, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        match op {
            Operation::Execute if self.is(Queue, this) && (1..=4096).contains(&(b as u32)) => {
                let Ok(handles) = guest.bytes(c, b as u32 as usize * 8) else {
                    return Ok(false);
                };
                let kind = self.queues[&this].1[0];
                let lists: Vec<_> = handles
                    .as_chunks()
                    .0
                    .iter()
                    .map(|&list| u64::from_le_bytes(list))
                    .collect();
                let known = |list| self.lists.get(list).is_some_and(|l| l.kind == kind);
                if !lists.iter().all(|list| known(list) && !open(*list)) {
                    return Ok(false);
                }
                self.enqueue_lists(&lists, kind, self.back())
            }
            Operation::QueueWait if self.is(Queue, this) => Ok(self.enqueue_wait(this, b, c)),
            Operation::Present | Operation::Present1 if this != 0 && this == chain => {
                if !self.swap.valid_present(b as u32, c as u32)
                    || matches!(op, Operation::Present1) && !flight::present_parameters(guest, d)
                {
                    return Ok(false);
                }
                // DXGI_PRESENT_TEST shows nothing.
                Ok(c as u32 == 1 || self.enqueue_present(b as u32, c as u32))
            }
            Operation::Signal if self.is(Queue, this) => {
                if !self.queue.busy() || !self.fences.get(&b).is_some_and(Timeline::idle) {
                    return Ok(false);
                }
                let apart = self.computes(this);
                // A signal of the processor may not pass this one.
                self.fences[&b].progress.completed();
                let origin = delivery::item(Work::Signal, b, c);
                self.queue.push(Item::Signal(b, c, origin), apart);
                delivery::event(Mark::Published, origin, 0, apart as u64);
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// Whether the queue has the device.
    pub(in crate::win) fn away(&self) -> bool {
        self.active.is_some()
    }

    /// Whether a queue takes its orders apart from graphics.
    fn computes(&self, queue: u64) -> bool {
        overtakes() && self.queues.get(&queue).is_some_and(|q| q.1[0] == 2)
    }

    /// Makes a queue wait for a signal. Returns false for the general path.
    fn enqueue_wait(&mut self, queue: u64, id: u64, value: u64) -> bool {
        let apart = self.computes(queue);
        self.queue.wait_for(id, value, apart);
        if self.queue.covers(id, value) {
            delivery::event(Mark::WaitCovered, queue, id, value);
            return true;
        }
        // Everything recorded so far runs before what follows.
        let recorded =
            |f: &Timeline| f.progress.allows_wait(value) || f.queued.is_some_and(|v| v >= value);
        let valid =
            self.queue.busy() && self.local_lists() && self.fences.get(&id).is_some_and(recorded);
        if valid {
            delivery::event(Mark::WaitCovered, queue, id, value);
        }
        valid
    }

    fn enqueue_present(&mut self, interval: u32, flags: u32) -> bool {
        if !self.queue.busy() {
            return false;
        }
        self.queue.state = PRESENT;
        self.queue.shown = false;
        self.queue.presents += 1;
        let origin = delivery::item(Work::Present, interval.into(), flags.into());
        self.queue.items.push_back(Item::Present {
            interval,
            flags,
            origin,
        });
        delivery::event(Mark::Published, origin, 0, 0);
        self.swap.advance();
        true
    }

    /// Whether the batch before the current one keeps a list from starting.
    fn crowded(&mut self) -> Result<bool> {
        if self.open && !self.pressed() {
            return Ok(false);
        }
        self.flush_open()?;
        if !self.can_rotate() {
            return Ok(false);
        }
        self.retire_prior(false)?;
        Ok(self.prior_full())
    }

    /// Runs the queue until `stop` asks for the device.
    fn drive(
        &mut self,
        image: &dyn Guest,
        events: &mut Vec<Event>,
        measured: bool,
        stop: &dyn Fn() -> bool,
        trace: &mut Trace,
    ) -> Result<Step> {
        self.queue.driving = true;
        let step = self.drive_from(image, events, measured, stop, trace);
        self.queue.driving = false;
        match step {
            Ok(Step::Yield) => self.queue.counts[2] += 1,
            Ok(Step::Wait | Step::Enough) => self.queue.counts[3] += 1,
            _ => {}
        }
        step
    }

    fn drive_from(
        &mut self,
        image: &dyn Guest,
        events: &mut Vec<Event>,
        measured: bool,
        stop: &dyn Fn() -> bool,
        trace: &mut Trace,
    ) -> Result<Step> {
        loop {
            if stop() {
                return Ok(Step::Yield);
            }
            if let Some(run) = self.queue.running.take() {
                let _span = self.delivery_turn(run.from.origin, Mark::Continue);
                if !self.continue_list(run, image, events, stop)? {
                    return Ok(Step::Yield);
                }
                self.feed()?;
            }
            // Whoever submits what threads closed meanwhile finds it ready.
            self.drain_closed()?;
            let passing = unsafe { black_gpu_passing12(self.raw) != 0 };
            let Some((item, apart)) = self.queue.next(passing) else {
                if std::mem::take(&mut self.queue.flush) {
                    self.flush_open()?;
                }
                return Ok(Step::Idle);
            };
            if apart && !self.queue.apart {
                // The lists of graphics before it can go on their own.
                self.split_group()?;
            }
            match item {
                Item::Join(_) => {}
                Item::Execute(from) => {
                    let empty = from.recorded.borrow().is_empty();
                    if !empty && self.crowded()? {
                        self.queue.put_back(Item::Execute(from), apart);
                        return Ok(Step::Wait);
                    }
                    if !(apart || passing) && self.enough()? {
                        self.queue.put_back(Item::Execute(from), apart);
                        return Ok(Step::Enough);
                    }
                    let _span = self.delivery_turn(from.origin, Mark::Start);
                    self.queue.apart = apart;
                    if empty {
                        self.submission.start(from.allocator);
                    } else {
                        self.start_list(from, image, measured, trace)?;
                    }
                }
                Item::End(kind, origin) => {
                    let _span = self.delivery_turn(origin, Mark::Start);
                    self.queue.apart = false;
                    let rendering = std::mem::take(&mut self.queue.rendering);
                    if std::mem::take(&mut self.queue.commands) {
                        self.submit_group(rendering, None)?;
                    }
                    self.finish_lists(kind);
                }
                Item::Signal(id, value, origin) => {
                    let _span = self.delivery_turn(origin, Mark::Start);
                    self.signal_in_order(id, value);
                    if std::mem::take(&mut self.queue.flush) {
                        self.flush_open()?;
                    }
                    return Ok(Step::Moved);
                }
                Item::Present {
                    interval,
                    flags,
                    origin,
                } => {
                    let _span = self.delivery_turn(origin, Mark::Start);
                    trace.end("record");
                    self.queue.presents -= 1;
                    self.finish_back_buffer(image)?;
                    let start = measured.then(Stamp::now);
                    dxgi::present::policy(self.raw, interval, flags);
                    let pad = self.swap.publish(self.raw, &mut self.memory)?;
                    self.scan |= self.swap.shown(self.swap.reached.wrapping_add(1));
                    crate::timeline::shown();
                    self.queue.counts[1] += 1;
                    self.queue.report_frame(self.swap.reached);
                    if !measured {
                        // Only the last pad state matters.
                        events.clear();
                    }
                    let timing =
                        start.map(|s| (s, Stamp::now(), self.swap.meter.sample(s, self.raw)));
                    events.push(Event::Present(pad, timing));
                    trace.end("present");
                    return Ok(Step::Moved);
                }
            }
        }
    }

    // A list can finish while the GPU still has enough to do. If the next
    // list is late, feed() has no new list on which to reconsider that choice.
    // Reuse an idle tick, after reacquiring the gate and device, so the next
    // arrival can still merge with a short batch in the usual case.
    fn idle_batch(&self) -> bool {
        self.open
            && self.buffer_only
            && !self.queue.busy()
            && !self.queue.commands
            && !self.queue.rendering
            && !self.queries.running()
            && self.can_rotate()
    }

    /// Prepares what the program has written so far, while nothing runs. Returns
    /// whether there is more of it already.
    fn look_ahead(
        &mut self,
        image: &dyn Guest,
        stop: &dyn Fn() -> bool,
        tick: bool,
        trace: &mut Trace,
    ) -> Result<bool> {
        if self.raw.is_null() || !self.local_lists() {
            return Ok(false);
        }
        if tick
            && self.idle_batch()
            && feeds()
            && trial::on(trial::IDLE_FEED)
            && !stop()
            && unsafe { black_gpu_hungry12(self.raw, 0) } != 0
        {
            crate::timeline::note("idle-feed", 0, self.queue.fresh as u64);
            self.flush_open()?;
            trace.end("idle_submit");
        }
        self.drain_closed()?;
        let owned = (&self.surfaces, &mut self.memory);
        (self.pipeline).look_ahead(self.raw, &self.roots, image, &self.uploads, owned, stop)
    }

    /// Sends off what is recorded when the device is about to run out of work.
    /// Nobody waits then for the lists that still follow.
    fn feed(&mut self) -> Result<()> {
        let recorded = self.queue.commands || self.open;
        // What draws on the back buffer goes with its frame.
        if !feeds() || !recorded || self.queue.rendering || self.queue.follows() || !self.merges() {
            return Ok(());
        }
        let fresh = self.queue.fresh;
        if unsafe { black_gpu_hungry12(self.raw, feed_reserve(fresh)) } == 0 {
            return Ok(());
        }
        self.split_group()?;
        self.queue.fresh = 0;
        crate::timeline::note("feed", 0, fresh as u64);
        self.flush_open()
    }

    /// Sends the first part of the running list, of which `left` commands remain.
    /// The rest goes to another batch.
    pub(super) fn cut_list(&mut self, left: usize) -> Result<()> {
        let allocator = self.queue.splits.unwrap_or_default();
        crate::timeline::note("cut", allocator, (self.queue.fresh - left) as u64);
        (self.queue.fresh, self.queue.looked) = (left, 0);
        self.queue.commands = false;
        self.pending_allocator = allocator;
        self.submit_group(false, None)?;
        self.flush_open()?;
        self.prepare_frame()
    }

    /// Ends the submission of the lists that ran so far, though the call that
    /// brought them has more.
    fn split_group(&mut self) -> Result<()> {
        if std::mem::take(&mut self.queue.commands) {
            self.submit_group(false, None)?;
        }
        Ok(())
    }

    /// Whether graphics can wait, so that a compute queue may still come first.
    fn enough(&mut self) -> Result<bool> {
        let Some(enough) =
            enough().filter(|_| trial::on(trial::PACE) && self.queue.expects_compute())
        else {
            return Ok(false);
        };
        self.retire_prior(false)?;
        if unsafe { black_gpu_behind12(self.raw) } < enough {
            // What is recorded goes first.
            self.feed()?;
        }
        Ok(unsafe { black_gpu_behind12(self.raw) } >= enough)
    }

    fn start_list(
        &mut self,
        mut from: Submission,
        image: &dyn Guest,
        measured: bool,
        trace: &mut Trace,
    ) -> Result<()> {
        self.queue.counts[0] += 1;
        trace.end("record");
        self.prepare_frame()?;
        trace.end("prepare");
        let mut body = from.recorded.take();
        if let Some(draft) = body.draft.take() {
            let finished = self.finish_draft(&draft)?;
            trace.end("draft");
            (body.commands, body.ranges) = (finished.commands, finished.ranges);
            from.target = finished.target;
        }
        if from.target != 0 {
            self.draw_back_buffer()?;
        }
        crate::timeline::note("list", from.allocator, body.commands.len() as u64);
        #[cfg(not(feature = "apk"))]
        self.swap.record_capture(&body.commands);
        pipeline::gather(&mut body.commands, &self.surfaces, &self.roots, image);
        if !self.open && !self.queue.commands {
            self.queue.fresh = 0;
        }
        self.queue.fresh += body.commands.len();
        let start = measured.then(|| (Stamp::now(), draw_count(&body.commands)));
        self.queue.running = Some(Box::new(Running {
            from,
            body,
            place: Place::default(),
            start,
        }));
        Ok(())
    }

    /// Returns whether the list ended.
    fn continue_list(
        &mut self,
        mut run: Box<Running>,
        image: &dyn Guest,
        events: &mut Vec<Event>,
        stop: &dyn Fn() -> bool,
    ) -> Result<bool> {
        // The selected list has upload ranges of its own.
        self.pipeline.swap_ranges(&mut run.body.ranges);
        // What it uploads belongs to the batch that it begins in, and what draws
        // on the back buffer goes with its frame.
        let whole = run.from.target != 0
            || self.queue.rendering
            || !feeds()
            || !self.pipeline.empty()
            || !self.merges()
            || self.swap.queued();
        self.queue.splits = (!whole).then_some(run.from.allocator);
        let result = self.execute_until(image, &run.body.commands, &mut run.place, None, stop);
        self.queue.splits = None;
        self.pipeline.swap_ranges(&mut run.body.ranges);
        if matches!(result, Ok(false)) {
            self.queue.running = Some(run);
            return Ok(false);
        }
        let Running {
            from,
            body,
            place,
            start,
        } = *run;
        if let Some((start, draws)) = start {
            events.push(Event::Execute(
                start,
                Stamp::now(),
                body.commands.len(),
                draws,
            ));
        }
        if result.is_err() {
            self.leave_back_buffer(&body.commands[place.next..]);
        }
        *from.recorded.borrow_mut() = body;
        match result {
            Err(cause) if imports::ends_device(&cause) => return Err(cause),
            Err(cause) => imports::skip("D3D12 execution", cause)?,
            Ok(_) => {}
        }
        let rendering = from.target != 0;
        self.queue.rendering |= rendering;
        if !matches!(
            self.executed(from.allocator, rendering, place.submitted),
            Submit::Empty
        ) {
            self.queue.commands = true;
            self.groups.allocators.push(from.allocator);
        }
        crate::timeline::note("listed", from.allocator, 0);
        // The batch has it now.
        self.submission.start(from.allocator);
        Ok(true)
    }

    /// The direct path has no queue worker to feed the GPU between lists.
    /// Submit a long pass at its signal so later work can overlap it. The
    /// signal still belongs to this batch until its real fence retires.
    pub(super) fn direct_signal(&mut self, id: u64, value: u64) -> Result<bool> {
        if !self.queue_signal(id, value) {
            return Ok(false);
        }
        if self.idle_batch() && unsafe { black_gpu_long_pass12(self.raw) != 0 } {
            self.flush_open()?;
            // Reuse a completed slot before allocating another set of
            // command pools and uploads. Never wait for a busy slot here.
            self.retire_prior(false)?;
        }
        Ok(true)
    }

    fn signal_in_order(&mut self, id: u64, value: u64) {
        delivery::event(Mark::OrderedSignal, 0, id, value);
        crate::timeline::note("signalled", id, value);
        if self.queue_signal(id, value) {
            // Whoever registered an event gets it without waiting for more work.
            self.queue.flush |= self.wanted();
            return;
        }
        let busy = self.busy();
        let Some(fence) = self.fences.get_mut(&id) else {
            return;
        };
        // Whoever waits for a later value is told by the signal of that value,
        // which takes the general path.
        if !busy {
            fence.reach(value);
            return;
        }
        fence.progress.disturb();
        fence.queued = Some(value);
        if !self.pending {
            self.groups.prior.owe(id, value);
        }
    }

    /// Lets threads read the fences that a retired batch completed.
    pub(super) fn publish_fences(&self) {
        for (&id, fence) in &self.fences {
            if fence.queued.is_none() {
                self.publish_answer("GetCompletedValue", id);
            }
        }
    }

    /// Whether this call needs an empty queue and there is still work in it.
    pub(in crate::win) fn stops(&mut self, method: &str, cpu: &Cpu, image: &Image) -> bool {
        if !self.queue.busy() || self.passes(method, cpu, image) {
            return false;
        }
        self.queue.drain_for(method);
        true
    }

    // Publishing may resume held submissions. They must never be restored
    // into a running queue, nor can we pass an earlier signal on this fence.
    pub(super) fn independent_signal(&self, fence: u64) -> bool {
        self.held.is_empty()
            && self.fences.get(&fence).is_some_and(|f| f.queued.is_none())
            && !self.queue.covers(fence, 0)
    }

    /// Whether the program can go on with this call while the queue runs. The
    /// call then sees the device between two commands.
    pub(super) fn passes(&self, method: &str, cpu: &Cpu, image: &Image) -> bool {
        let [this, b] = [cpu.gpr[1], cpu.gpr[2]];
        match method {
            "Release" => !self.releases(this) || self.postpones(this),
            "ResetAllocator" => !self.submission.contains(this),
            // Its event is set later, by the device.
            "SetEventOnCompletion" if cpu.gpr[8] != 0 && arrive::enabled() => true,
            "SetEventOnCompletion" => self.fences.get(&this).is_some_and(|f| {
                f.progress.completed() >= b
                    || f.queued.is_none_or(|v| v < b) && !self.queue.covers(this, b)
            }),
            "GetCompletedValue" | "AddRef" | "QueryInterface" | "Close" | "ResetList"
            | "ListType" | "SetName" | "Map" | "Unmap" => true,
            "GetFrameLatencyWaitableObject" | "SetMaximumFrameLatency" => true,
            "LoadGraphicsPipeline"
            | "LoadComputePipeline"
            | "LoadPipeline"
            | "StorePipeline"
            | "Serialize"
            | "MakeResident"
            | "Evict"
            | "SetResidencyPriority" => true,
            "SetMarker" | "BeginEvent" | "EndEvent" => self.is(Queue, this),
            "FenceSignal" => self.independent_signal(this),
            "EnqueueMakeResident" => cpu.gpr[4]
                .checked_add(40)
                .and_then(|at| image.read64(at).ok())
                .is_some_and(|fence| self.independent_signal(fence)),
            "CreateSwapChainForHwnd" | "CreateSwapChain" => false,
            _ => {
                [
                    "Create",
                    "Get",
                    "Check",
                    "Enum",
                    "D3D12Serialize",
                    "CopyDescriptors",
                ]
                .iter()
                .any(|start| method.starts_with(start))
                    || method.starts_with("SetPrivateData")
            }
        }
    }

    /// Whether this can be the last reference to something that commands name.
    fn releases(&self, ptr: u64) -> bool {
        if self.is(List, ptr) || self.is(Allocator, ptr) || self.lists.contains_key(&ptr) {
            return false;
        }
        if let Some(refs) = self.memory.references(ptr) {
            return refs < 2;
        }
        if let Some(surface) = self.surfaces.get(&ptr) {
            return surface.references() < 2;
        }
        if let Some(refs) = self.roots.heap_references(ptr) {
            return refs < 2;
        }
        // Commands keep the pipelines and layouts they use.
        !self.roots.owns(ptr)
    }

    /// Whether this may be the last reference to something that a recording
    /// names which the device has not received.
    pub(super) fn ends(&self, ptr: u64) -> bool {
        self.releases(ptr) || self.roots.names(ptr)
    }

    /// Whether the object can stay until the queue has passed its last use.
    fn postpones(&self, ptr: u64) -> bool {
        trial::on(trial::KEEP)
            && self.queue.kept.len() < KEPT
            && (self.memory.references(ptr).is_some()
                || self.surfaces.contains_key(&ptr)
                || self.roots.heap_references(ptr).is_some())
    }

    /// How many children of the device the program has released before their end.
    pub(super) fn late(&self) -> u32 {
        (self.queue.late() + self.directory.parting()) as u32
    }

    /// The next object that a thread released, if it can end or wait for the queue.
    pub(in crate::win) fn parted(&mut self) -> Option<u64> {
        let free = !self.queue.busy() && self.held.is_empty();
        (free || trial::on(trial::KEEP) && self.queue.kept.len() < KEPT)
            .then(|| self.directory.parted())?
    }

    /// Ends the last reference to an object later, if queued commands may still
    /// name it.
    pub(in crate::win) fn puts_off(&mut self, method: &str, ptr: u64) -> bool {
        let late = method == "Release"
            && (self.queue.busy() || !self.held.is_empty())
            && self.releases(ptr)
            && self.postpones(ptr);
        if late {
            self.queue.keep(ptr);
        }
        late
    }
}

fn draw_count(commands: &[Command]) -> usize {
    commands
        .iter()
        .map(|cmd| match cmd {
            Command::Draw(call) => call.count(),
            Command::Surface(op) => usize::from(matches!(op.action, surfaces::Action::Draw(_))),
            _ => 0,
        })
        .sum()
}

/// Where the device lives while translated code runs.
#[derive(Default)]
pub(super) struct Device {
    slot: Mutex<Option<Owned>>,
    // Threads that need the device. The queue lets them in between commands.
    wanted: AtomicU32,
    // A single caller may park here. Others still poll for an interrupt.
    borrowing: AtomicBool,
    available: crate::win::sync::Parker,
    // Threads that wait for the world lock and need the device then, and until
    // when the queue leaves it to them.
    reserved: AtomicU32,
    until: AtomicU64,
    presents: AtomicU32,
    // Threads that wait for the queue or for a fence, without the world lock.
    waiters: AtomicU32,
    // Those that need the queue to be empty.
    hurried: AtomicU32,
    // A compute queue ordered something that can run now. The queue may sleep
    // on the lock beside it while the device has enough to do.
    news: AtomicBool,
    called: (Mutex<()>, Condvar),
    // The queue looks at what the program writes, though it has no work.
    looking: AtomicBool,
    work: Condvar,
    wake: producer::Wake,
    holder: producer::Holder,
    moved: (Mutex<()>, Condvar),
    pad: Mutex<Option<Option<BlackPad>>>,
    // None when a guest thread runs its own submissions.
    gate: Option<Arc<Gate>>,
    stop: AtomicBool,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
    pub(super) watch: arrive::Watch,
}

/// What an idle queue left to do when it last looked ahead.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rest {
    Done,
    More,
    /// Someone else has the device.
    Away,
}

/// Keeps the queue from taking the device back until this is dropped.
pub(super) struct Reserved(Lent);

impl Drop for Reserved {
    fn drop(&mut self) {
        self.0.reserved.fetch_sub(1, Ordering::Release);
    }
}

pub(super) type Slot<'a> = MutexGuard<'a, Option<Owned>>;

pub(super) enum Until {
    Idle,
    Value(u64, u64),
}

impl Device {
    pub(super) fn new(owned: Owned) -> Lent {
        Arc::new(Self {
            slot: Mutex::new(Some(owned)),
            ..Self::default()
        })
    }

    fn start(gate: &Arc<Gate>) -> Result<Lent> {
        let device = Arc::new(Self {
            gate: Some(gate.clone()),
            ..Self::default()
        });
        let runs = device.clone();
        let thread = std::thread::Builder::new()
            .name("black-gpu".into())
            .stack_size(8 << 20)
            .spawn(move || {
                #[cfg(target_os = "android")]
                let mut place = crate::native::affinity::Helper::graphics();
                runs.run(&mut || {
                    #[cfg(target_os = "android")]
                    place.sample();
                });
            })
            .map_err(|e| format!("D3D12 queue thread: {e}"))?;
        *device.thread.lock().unwrap() = Some(thread);
        Ok(device)
    }

    pub(super) fn queued(&self) -> bool {
        self.gate.is_some()
    }

    pub(super) fn try_lock(&self) -> Option<Slot<'_>> {
        match self.slot.try_lock() {
            Ok(slot) => Some(slot),
            Err(std::sync::TryLockError::Poisoned(e)) => Some(e.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => None,
        }
    }

    /// Takes the device, between two commands if the queue is running.
    pub(super) fn lock(&self) -> Slot<'_> {
        if let Some(slot) = self.try_lock() {
            return slot;
        }
        self.wanted.fetch_add(1, Ordering::AcqRel);
        let slot = self
            .poll()
            .unwrap_or_else(|| self.slot.lock().unwrap_or_else(PoisonError::into_inner));
        self.wanted.fetch_sub(1, Ordering::Release);
        slot
    }

    /// A flight must leave for a stop even if the device is in the driver.
    fn flight_lock(&self, stop: &dyn Fn() -> bool) -> Option<Slot<'_>> {
        if let Some(slot) = self.try_lock() {
            return (!stop() && !self.ended()).then_some(slot);
        }
        self.wanted.fetch_add(1, Ordering::AcqRel);
        let start = Instant::now();
        let direct = self.queued() && trial::on(trial::WAKE_CALLER);
        let result = loop {
            if stop() || self.ended() {
                break None;
            }
            if let Some(slot) = self.try_lock() {
                break (!stop() && !self.ended()).then_some(slot);
            }
            if start.elapsed() < SPIN {
                if direct {
                    std::hint::spin_loop();
                } else {
                    std::thread::yield_now();
                }
            } else if direct && !self.borrowing.swap(true, Ordering::AcqRel) {
                // The queue may have yielded just before registration.
                let slot = self.try_lock();
                if slot.is_none() {
                    self.available.park(Some(Instant::now() + SPIN / 2));
                }
                self.borrowing.store(false, Ordering::Release);
                if let Some(slot) = slot {
                    break (!stop() && !self.ended()).then_some(slot);
                }
            } else {
                std::thread::sleep(SPIN / 2);
            }
        };
        self.wanted.fetch_sub(1, Ordering::Release);
        result
    }

    fn poll(&self) -> Option<Slot<'_>> {
        if !self.queued() {
            return None;
        }
        let start = Instant::now();
        while start.elapsed() < SPIN {
            if let Some(slot) = self.try_lock() {
                return Some(slot);
            }
            std::hint::spin_loop();
        }
        None
    }

    pub(super) fn reserve(self: &Arc<Self>) -> Reserved {
        self.until.store(clock() + HOLD, Ordering::Release);
        self.reserved.fetch_add(1, Ordering::AcqRel);
        Reserved(self.clone())
    }

    /// Whether someone else should have the device now.
    fn asked(&self) -> bool {
        self.wanted.load(Ordering::Acquire) != 0
            || self.reserved.load(Ordering::Acquire) != 0
                && clock() < self.until.load(Ordering::Acquire)
    }

    /// The device for the holder of the world lock, or None if that takes long.
    pub(super) fn grab(&self) -> Option<Slot<'_>> {
        self.try_lock().or_else(|| {
            self.wanted.fetch_add(1, Ordering::AcqRel);
            let slot = self.poll();
            self.wanted.fetch_sub(1, Ordering::Release);
            slot
        })
    }

    /// Waits a moment for the dispatcher to hand the device back.
    pub(super) fn lent(&self, stop: &dyn Fn() -> bool) -> Option<Slot<'_>> {
        let start = Instant::now();
        loop {
            let slot = self.flight_lock(stop)?;
            if slot.is_some() || !self.queued() || start.elapsed() > 4 * SPIN {
                return Some(slot);
            }
            if stop() {
                return None;
            }
            drop(slot);
            std::thread::yield_now();
        }
    }

    /// Tells the queue about work that a call may have left.
    pub(super) fn submitted(self: &Arc<Self>, owned: &mut Owned) {
        self.follow(owned);
        let queue = &owned.gpu.queue;
        self.presents.store(queue.presents, Ordering::Release);
        self.tell(queue.overtaking());
        if queue.ready(owned.gpu.open) {
            queue.trace_ready(&self.wake, 1);
            self.wake.ready();
            self.work.notify_one();
        }
    }

    /// Wakes a queue that sleeps because the device has enough to do.
    fn tell(&self, news: bool) {
        if news {
            self.news.store(true, Ordering::Release);
            self.called.1.notify_one();
        }
    }

    pub(super) fn put(self: &Arc<Self>, mut owned: Owned) {
        self.follow(&mut owned);
        let ready = owned.gpu.queue.ready(owned.gpu.open);
        let notify = ready || self.looking();
        self.presents
            .store(owned.gpu.queue.presents, Ordering::Release);
        self.tell(owned.gpu.queue.overtaking());
        let mut slot = self.lock();
        let segment = self.holder.change(None, &owned.gpu);
        *slot = Some(owned);
        if ready {
            if let Some(obj) = slot.as_ref() {
                obj.gpu.queue.trace_ready(&self.wake, 2);
            }
            self.wake.ready();
        }
        drop(slot);
        asks::gave();
        crate::timeline::note("given", 0, 0);
        if notify {
            self.work.notify_one();
        }
        self.progress();
        if let Some(span) = segment {
            span.emit();
        }
    }

    pub(super) fn pads(&self, publish: &mut impl FnMut(Option<BlackPad>)) {
        if let Ok(pad) = self.pad.lock()
            && let Some(pad) = *pad
        {
            publish(pad);
        }
    }

    /// Lets a thread of Black's own at the program's memory. None at the end.
    pub(super) fn enter(&self) -> Option<(crate::vm::gate::Inside<'_>, Context)> {
        self.gate.as_ref()?.enter()
    }

    /// Someone outside needs the device soon, so it may not stay away.
    pub(super) fn expect(&self, count: usize) {
        self.waiters.fetch_add(count as u32, Ordering::AcqRel);
    }

    pub(super) fn expect_less(&self) {
        self.waiters.fetch_sub(1, Ordering::Release);
    }

    pub(super) fn progress(&self) {
        drop(self.moved.0.lock());
        self.moved.1.notify_all();
    }

    pub(super) fn nap(&self) {
        if let Ok(guard) = self.moved.0.try_lock() {
            drop(self.moved.1.wait_timeout(guard, NAP));
        } else {
            std::thread::yield_now();
        }
    }

    /// Whether the program ended. Nothing in the queue moves any more.
    pub(super) fn ended(&self) -> bool {
        self.stop.load(Ordering::Acquire) || self.gate.as_ref().is_some_and(|g| g.ended())
    }

    /// Whether the queue has a use for the device without any work.
    fn looking(&self) -> bool {
        self.looking.load(Ordering::Acquire) && trial::on(trial::CHASE)
    }

    /// Whether a thread waits here for what only the device can tell.
    fn awaited(&self) -> bool {
        self.waiters.load(Ordering::Acquire) != 0
    }

    /// Whether the device has been away since `gone` for too long.
    fn lost(&self, gone: &mut Option<Instant>) -> bool {
        match self.try_lock() {
            Some(slot) if slot.is_none() => gone.get_or_insert_with(Instant::now).elapsed() > GONE,
            _ => {
                *gone = None;
                false
            }
        }
    }

    /// Lets the queue run at most `AHEAD` frames behind the program.
    pub(super) fn hold_back(&self, stop: &dyn Fn() -> bool) {
        let mut gone = None;
        self.waiters.fetch_add(1, Ordering::AcqRel);
        while self.presents.load(Ordering::Acquire) > AHEAD
            && !stop()
            && !self.ended()
            && !self.lost(&mut gone)
        {
            self.nap();
        }
        self.waiters.fetch_sub(1, Ordering::Release);
    }

    /// Returns false when `stop` came first, the device cannot get there or it is
    /// not here. The general path then finds out which.
    pub(super) fn wait(&self, until: &Until, stop: &dyn Fn() -> bool) -> bool {
        let hurried = u32::from(matches!(until, Until::Idle));
        self.waiters.fetch_add(1, Ordering::AcqRel);
        self.hurried.fetch_add(hurried, Ordering::AcqRel);
        if hurried != 0 {
            self.called.1.notify_one();
        }
        let done = self.wait_here(until, stop);
        self.hurried.fetch_sub(hurried, Ordering::Release);
        self.waiters.fetch_sub(1, Ordering::Release);
        done
    }

    fn wait_here(&self, until: &Until, stop: &dyn Fn() -> bool) -> bool {
        let mut gone = None;
        loop {
            let Some(mut slot) = self.flight_lock(stop) else {
                return false;
            };
            if let Some(owned) = slot.as_mut() {
                match owned.reached(until) {
                    Ok(Some(done)) => return done,
                    Ok(None) => {}
                    Err(cause) => {
                        owned.error.get_or_insert(cause);
                        return false;
                    }
                }
                if owned.gpu.queue.ready(owned.gpu.open) {
                    owned.gpu.queue.trace_ready(&self.wake, 3);
                    self.wake.ready();
                    self.work.notify_one();
                }
            }
            drop(slot);
            if stop() || self.ended() || self.lost(&mut gone) {
                return false;
            }
            self.nap();
        }
    }

    /// Lets in whoever asked for the device.
    fn breathe(&self, trace: &mut Trace) {
        if self.borrowing.load(Ordering::Acquire) {
            self.available.notify();
        }
        if self.breathe_with(Instant::now) {
            trace.end("yield");
        }
    }

    fn breathe_with(&self, mut now: impl FnMut() -> Instant) -> bool {
        if !self.asked() || self.ended() {
            return false;
        }
        let start = now();
        loop {
            // Notice a handoff on every spin, but sample the two deadlines together.
            for _ in 0..8 {
                std::hint::spin_loop();
                if self.wanted.load(Ordering::Acquire) == 0
                    && self.reserved.load(Ordering::Acquire) == 0
                {
                    return true;
                }
            }
            if !self.asked() || self.ended() {
                return true;
            }
            if now().duration_since(start) >= SPIN {
                std::thread::sleep(SPIN / 2);
            }
        }
    }

    /// Waits for a batch without the device, or only until something else can
    /// run first. The result shows again when the batch retires.
    fn await_batch(&self, gpu: &dxgi::jobs::Backend, fence: *mut c_void, interrupted: bool) -> u64 {
        crate::timeline::note(["full", "enough"][usize::from(interrupted)], 0, 0);
        let start = Instant::now();
        // A driver spins through a wait that is shorter than its timer, so look
        // at the fence now and then and sleep in between.
        let glances = interrupted && trial::on(trial::SLEEP);
        let limit = match (interrupted, glances) {
            (false, _) => PATIENCE,
            (_, true) => 0,
            (_, false) => GLANCE.as_nanos() as u64,
        };
        loop {
            let mut elapsed = 0;
            // VK_TIMEOUT
            let late = unsafe { black_gpu_await12(gpu.raw(), fence, limit, &mut elapsed) } == 2;
            if !interrupted
                || !late
                || self.news.load(Ordering::Acquire)
                || self.hurried.load(Ordering::Acquire) != 0
                || self.ended()
            {
                break;
            }
            if glances {
                let calls = self.called.0.lock().unwrap_or_else(PoisonError::into_inner);
                drop(self.called.1.wait_timeout(calls, GLANCE));
            }
        }
        let total = start.elapsed().as_nanos() as u64;
        crate::timeline::note("room", 0, total / 1000);
        total
    }

    /// Uses a moment without work. Returns what the program left to do, or nothing
    /// at its end.
    fn look_ahead(self: &Arc<Self>, gate: &Gate, tick: bool, trace: &mut Trace) -> Option<Rest> {
        crate::timeline::note("ahead", 0, 0);
        let entered = gate.enter();
        trace.end("gate");
        let (_inside, view) = entered?;
        let mut rest = Rest::Away;
        let mut slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
        trace.end("lock");
        if let Some(owned) = slot.as_mut().filter(|o| o.error.is_none()) {
            let stop = || gate.closing() || self.asked();
            match owned.gpu.look_ahead(&view, &stop, tick, trace) {
                Ok(more) => rest = if more { Rest::More } else { Rest::Done },
                Err(cause) => {
                    self.fail(owned, cause);
                    rest = Rest::Done;
                    drop(slot);
                    self.progress();
                }
            }
        }
        crate::timeline::note("ahead-done", 0, rest as u64);
        if trial::on(trial::CHASE) {
            Some(rest)
        } else {
            Some(Rest::Done)
        }
    }

    /// Ends all work after an error, and lets everyone know.
    fn fail(self: &Arc<Self>, owned: &mut Owned, cause: String) {
        owned.error.get_or_insert(cause);
        owned.gpu.queue.clear();
        // Whoever polls a fence has to come and hear about this.
        for fence in owned.gpu.fences.values() {
            fence.progress.disturb();
        }
        self.presents.store(0, Ordering::Release);
        self.follow(owned);
    }

    fn run(self: &Arc<Self>, sample: &mut dyn FnMut()) {
        let gate = self.gate.as_ref().unwrap();
        let (mut ticks, mut rest) = (TICKS, Rest::Done);
        let mut stopped = None;
        let mut trace = Trace::new();
        while !self.stop.load(Ordering::Acquire) {
            trace.flush();
            let slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
            trace.end("lock");
            let idle = |slot: &mut Option<Owned>| {
                !self.stop.load(Ordering::Acquire)
                    && !slot
                        .as_ref()
                        .is_some_and(|o| o.error.is_none() && o.gpu.queue.ready(o.gpu.open))
            };
            let mut waiting = |slot: &mut Option<Owned>| {
                let wait = idle(slot);
                if wait {
                    trace.park(&self.wake, slot.as_ref());
                }
                wait
            };
            // Nothing here can hold up a change of the memory map.
            if ticks < TICKS && looks_ahead() && trial::on(trial::AHEAD) {
                let pause = [Duration::ZERO, TICK][usize::from(rest != Rest::More)];
                let away = |slot: &mut Option<Owned>| rest != Rest::Away || slot.is_none();
                let wait =
                    (self.work).wait_timeout_while(slot, pause, |slot| away(slot) && waiting(slot));
                let (mut slot, late) = wait.unwrap_or_else(PoisonError::into_inner);
                trace.woke(&self.wake);
                let still = idle(&mut slot);
                drop(slot);
                if still {
                    stopped = None;
                    let tick = rest != Rest::More && late.timed_out();
                    ticks += u32::from(tick);
                    self.looking.store(ticks < TICKS, Ordering::Release);
                    let Some(left) = self.look_ahead(gate, tick, &mut trace) else {
                        return;
                    };
                    trace.end("ahead");
                    rest = left;
                    self.breathe(&mut trace);
                    continue;
                }
            } else {
                let slot = self
                    .work
                    .wait_while(slot, waiting)
                    .unwrap_or_else(PoisonError::into_inner);
                trace.woke(&self.wake);
                drop(slot);
            }
            (ticks, rest) = (0, Rest::Done);
            self.looking.store(looks_ahead(), Ordering::Release);
            let entered = gate.enter();
            trace.end("gate");
            let Some((inside, view)) = entered else {
                return;
            };
            let mut slot = self.slot.lock().unwrap_or_else(PoisonError::into_inner);
            trace.end("lock");
            let Some(owned) = slot.as_mut().filter(|o| o.error.is_none()) else {
                continue;
            };
            let asked = Cell::new(0);
            let stop = || {
                gate.closing()
                    || self.asked() && {
                        asked.set(asked.get() + 1);
                        asked.get() > TURN
                    }
            };
            self.news.store(false, Ordering::Release);
            owned.gpu.queue.paced = self.hurried.load(Ordering::Acquire) == 0;
            asks::stood(stopped.take());
            let step = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                owned.step(&view, &stop, &mut trace)
            }))
            .unwrap_or_else(|_| Err("D3D12 queue panicked".into()));
            owned.gpu.queue.paced = false;
            if owned.gpu.arrive() {
                self.ring();
            }
            if step.is_ok() {
                self.follow(owned);
            }
            self.presents
                .store(owned.gpu.queue.presents, Ordering::Release);
            if let Some(Event::Present(pad, _)) = owned.events.last()
                && matches!(step, Ok(Step::Moved))
                && let Ok(mut last) = self.pad.lock()
            {
                *last = Some(*pad);
            }
            match step {
                Ok(Step::Idle | Step::Moved) => {
                    drop((slot, inside));
                    self.progress();
                }
                Ok(Step::Yield) => {
                    stopped = asks::stops();
                    drop((slot, inside));
                }
                Ok(step @ (Step::Wait | Step::Enough)) => {
                    let g = &mut owned.gpu;
                    let gpu = dxgi::jobs::Backend(g.raw);
                    let fence = unsafe { black_gpu_prior_fence12(g.raw) };
                    let waiting = g.queue.waiting.clone();
                    waiting.store(true, Ordering::Release);
                    drop((slot, inside));
                    let paced = matches!(step, Step::Enough);
                    trace.end("finish");
                    let elapsed = self.await_batch(&gpu, fence, paced);
                    waiting.store(false, Ordering::Release);
                    trace.end(if paced { "pace" } else { "full" });
                    if let Some(owned) = self.lock().as_mut() {
                        unsafe { black_gpu_awaited12(owned.gpu.raw, elapsed) };
                    }
                    trace.end("lock");
                }
                Err(cause) => {
                    self.fail(owned, cause);
                    drop((slot, inside));
                    self.progress();
                }
            }
            sample();
            trace.end("finish");
            self.breathe(&mut trace);
        }
    }

    /// Ends the thread. The device keeps what it has not run.
    fn finish(&self) {
        self.stop.store(true, Ordering::Release);
        if let Some(gate) = &self.gate {
            gate.end();
        }
        drop(self.slot.lock());
        self.work.notify_all();
        self.watch.wake();
        self.progress();
        for thread in [&self.thread, &self.watch.thread] {
            let thread = thread.lock().unwrap_or_else(PoisonError::into_inner).take();
            if let Some(thread) = thread {
                let _ = thread.join();
            }
        }
    }
}

impl Owned {
    fn step(&mut self, view: &Context, stop: &dyn Fn() -> bool, trace: &mut Trace) -> Result<Step> {
        let g = &mut self.gpu;
        let start = g.swap.meter.start();
        let step = g.drive(view, &mut self.events, self.measured, stop, trace)?;
        trace.end("record");
        g.swap.meter.charge(start);
        g.attend()?;
        g.memory.publish_native(g.raw, view, g.settled())?;
        g.publish_fences();
        Ok(step)
    }

    /// What the program submits, in its order. None sends the call to the
    /// dispatcher, as if it had never been here.
    pub(super) fn enqueue(
        &mut self,
        cpu: &Cpu,
        op: Operation,
        r: &Recorder,
    ) -> Result<Option<u64>> {
        let g = &mut self.gpu;
        let queued = match op {
            Operation::Execute => true,
            Operation::Present | Operation::Present1 => g.queue.busy(),
            // Only the dispatcher can set the events of those who wait.
            Operation::Signal if g.fences.get(&cpu.gpr[2]).is_some_and(|f| !f.idle()) => {
                return Ok(None);
            }
            Operation::Signal => g.queue.busy(),
            Operation::PollAllocator if g.queue.busy() => return Ok(None),
            Operation::Wait => {
                let [id, value, event] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
                let done = event == 0
                    && g.fences
                        .get(&id)
                        .is_some_and(|f| f.progress.completed() >= value);
                return Ok(done.then_some(0));
            }
            Operation::QueueWait
                if g.is(Queue, cpu.gpr[1])
                    && g.enqueue_wait(cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]) =>
            {
                return Ok(Some(0));
            }
            _ => false,
        };
        if queued {
            let open = |list| r.open(list);
            Ok(g.enqueue(cpu, op, &cpu.fast, self.chain, &open)?
                .then_some(0))
        } else {
            self.invoke(cpu, op, r)
        }
    }

    /// Whether the device got there, or None to look again later.
    fn reached(&mut self, until: &Until) -> Result<Option<bool>> {
        if self.error.is_some() {
            return Ok(Some(false));
        }
        let g = &mut self.gpu;
        let &Until::Value(id, value) = until else {
            return Ok((!g.queue.busy()).then_some(true));
        };
        loop {
            let Some(fence) = g.fences.get(&id) else {
                return Ok(Some(false));
            };
            if fence.progress.completed() >= value {
                return Ok(Some(true));
            }
            if fence.queued.is_none_or(|v| v < value) && !g.queue.covers(id, value) {
                return Ok(Some(false));
            }
            let before = fence.progress.completed();
            g.poll_fence(id)?;
            if g.fences[&id].progress.completed() == before {
                return Ok(None);
            }
        }
    }
}

impl System {
    /// Hands the device to the thread that runs the queue, unless something
    /// needs it here.
    pub(super) fn lend12(&mut self, image: &Image) -> Result<Option<Lent>> {
        if let Some(active) = &self.gpu12.active {
            return Ok(active.queued().then(|| active.clone()));
        }
        if !self.queues12() {
            return Ok(None);
        }
        let g = &mut self.gpu12;
        let device = match g.home.take() {
            Some(home) => home,
            None => {
                // Otherwise it opens, with this view, when the world lock is released.
                if !self.dxgi.gate.closing() {
                    self.dxgi.gate.show(Context::view(image));
                }
                Device::start(&self.dxgi.gate)?
            }
        };
        let copies = g.copy_directory();
        let chain = self.dxgi.swap_handle();
        let rest = self.gpu12.stand_in();
        let gpu = Box::new(std::mem::replace(&mut self.gpu12, rest));
        device.put(Owned::new(gpu, chain, self.load.is_some()));
        self.gpu12.active_copies = copies;
        self.gpu12.active = Some(device.clone());
        Ok(Some(device))
    }

    /// Whether submissions can go through the queue now.
    pub(super) fn queues12(&self) -> bool {
        let g = &self.gpu12;
        enabled()
            && self.dxgi.parallel
            && !g.queues.is_empty()
            && self.dxgi.devices[1].idle()
            && g.groups.idle()
            && g.swap.local_flight()
            && g.failure.is_none()
            && !self.load.as_ref().is_some_and(|load| load.replay.is_some())
    }

    /// Submits from the general path, where threads go while the dispatcher has
    /// the device. The next thread that leaves it hands the device back.
    fn submit12(
        &mut self,
        method: &str,
        cpu: &Cpu,
        image: &Image,
    ) -> Result<Option<dxgi::jobs::Job>> {
        let op = match method {
            "ExecuteCommandLists" => Operation::Execute,
            "QueueSignal" => Operation::Signal,
            "QueueWait" => Operation::QueueWait,
            "Present" => Operation::Present,
            "Present1" => Operation::Present1,
            _ => return Ok(None),
        };
        if !self.queues12() || !self.gpu12.held.is_empty() || self.gpu12.removed {
            return Ok(None);
        }
        let chain = self.dxgi.swap_handle();
        if !self.gpu12.enqueue(cpu, op, image, chain, &|_| false)? {
            return Ok(None);
        }
        let device = self.lend12(image)?.ok_or("missing D3D12 queue")?;
        let present = matches!(op, Operation::Present | Operation::Present1);
        let job = dxgi::jobs::Job::apart(move || {
            if present {
                device.hold_back(&|| false);
            }
            |_: &mut System| Ok(())
        });
        Ok(Some(job.advance(true)))
    }

    /// Runs here what the queue still holds.
    pub(in crate::win) fn run_queue12(&mut self, image: &Image) -> Result<()> {
        let measured = self.load.is_some();
        let mut events = Vec::new();
        let mut trace = Trace::default();
        while self.gpu12.queue.busy() {
            while self.gpu12.queue.waiting() {
                std::thread::sleep(SPIN);
            }
            let step = self
                .gpu12
                .drive(image, &mut events, measured, &|| false, &mut trace)
                .inspect_err(|_| self.gpu12.queue = Queue::default())?;
            if matches!(step, Step::Wait | Step::Enough) {
                self.gpu12.retire_prior(true)?;
            }
        }
        self.sync.wake |= std::mem::take(&mut self.gpu12.scan);
        self.apply_events12(events);
        Ok(())
    }

    /// What a call has to wait for while the queue runs, or None if it can go on.
    pub(in crate::win) fn queue_job12(
        &mut self,
        name: &str,
        cpu: &Cpu,
        image: &Image,
    ) -> Result<Option<dxgi::jobs::Job>> {
        let method = name.split_once('!').map_or(name, |(_, method)| method);
        if let Some(job) = self.submit12(method, cpu, image)? {
            return Ok(Some(job));
        }
        let g = &self.gpu12;
        let [this, b] = [cpu.gpr[1], cpu.gpr[2]];
        let value = method == "SetEventOnCompletion"
            && (cpu.gpr[8] == 0 || !arrive::enabled())
            && g.home.is_some()
            && g.fences
                .get(&this)
                .is_some_and(|f| f.progress.completed() < b)
            && (g.fences[&this].queued.is_some_and(|v| v >= b) || g.queue.covers(this, b));
        if !value && !self.gpu12.stops(method, cpu, image) {
            return Ok(None);
        }
        let until = if value {
            Until::Value(this, b)
        } else {
            Until::Idle
        };
        // Other threads may keep the queue busy for ever. Wait for them once.
        let again = !value && std::mem::take(&mut self.gpu12.queue.impatient);
        let device = if again { None } else { self.lend12(image)? };
        let Some(device) = device else {
            self.run_queue12(image)?;
            return Ok(None);
        };
        crate::timeline::note(["slow-idle", "slow-value"][usize::from(value)], this, b);
        let caller = asks::Caller::new(name);
        Ok(Some(dxgi::jobs::Job::apart(move || {
            let done = device.wait(&until, &|| false);
            caller.drained();
            crate::timeline::note("slow-done", this, b);
            let reserved = device.reserve();
            move |sys: &mut System| {
                let result = sys.reclaim12();
                sys.gpu12.queue.impatient = done && !value && sys.gpu12.queue.busy();
                drop(reserved);
                result
            }
        })))
    }

    /// Hands the device back before the world lock is released, if the queue still
    /// has a use for it or someone waits for it. The thread that took it may not run
    /// translated code for long.
    pub(crate) fn resume_queue12(&mut self, image: &Image) {
        let g = &self.gpu12;
        let needed = |home: &Lent| g.queue.ready(g.open) || home.awaited() || home.looking();
        if g.active.is_none() && (!g.marks.is_empty() || g.home.as_ref().is_some_and(needed)) {
            let done = match self.lend12(image) {
                // It has to stay here from now on, like its work.
                Ok(None) if self.dxgi.devices[1].idle() && self.gpu12.failure.is_none() => self
                    .run_queue12(image)
                    .and_then(|_| self.settle_events12(image)),
                result => result.map(drop),
            };
            if let Err(cause) = done {
                self.gpu12.failure = Some(cause);
            }
        }
        if let Some(home) = &self.gpu12.home {
            home.operation("retained", &self.gpu12);
        }
    }

    /// Ends the thread that runs the queue and finishes its work here.
    pub(crate) fn finish_queue12(&mut self, image: &Image) -> Result<()> {
        let home = self.gpu12.active.as_ref().filter(|a| a.queued());
        if let Some(device) = home.or(self.gpu12.home.as_ref()).cloned() {
            device.finish();
            self.reclaim12()?;
            self.gpu12.home = None;
            self.gpu12.marks.extend(device.left_marks());
            self.run_queue12(image)?;
            self.settle_events12(image)?;
            if *roots::stats::ENABLED {
                self.gpu12.queue.report();
            }
            asks::finish();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
