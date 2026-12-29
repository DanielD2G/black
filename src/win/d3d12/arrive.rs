//! Sets the events that a program registered with a fence. On Windows a signal
//! goes into the queue whether or not someone waits for it, and the event is set
//! once the device gets there. A thread of its own waits for that here, so
//! neither the program nor the queue has to stop until the device is empty.
use super::*;
use dxgi::jobs::Backend;
use queue::{Device as Home, SPIN};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, PoisonError};
use sync::Parker;

unsafe extern "C" {
    fn black_gpu_mark12(raw: *mut c_void) -> *mut c_void;
    fn black_gpu_unmark12(raw: *mut c_void, fence: *mut c_void);
    fn black_gpu_watch12(raw: *mut c_void, at: u32) -> *mut c_void;
    fn black_gpu_await12(
        raw: *mut c_void,
        fence: *mut c_void,
        limit: u64,
        elapsed: *mut u64,
    ) -> i32;
}

/// VK_TIMEOUT.
const TIMEOUT: i32 = 2;

pub(super) fn enabled() -> bool {
    static ENABLED: LazyLock<bool> =
        LazyLock::new(|| std::env::var_os("BLACK_ARRIVE12").is_none_or(|v| v != "0"));
    *ENABLED
}

/// Whether an event waits for the batch that brings its value, and not for all
/// that was submitted until someone asked.
fn prompt() -> bool {
    static ENABLED: LazyLock<bool> =
        LazyLock::new(|| std::env::var_os("BLACK_PROMPT12").is_none_or(|v| v != "0"));
    *ENABLED && crate::trial::on(crate::trial::PROMPT)
}

/// A point in the queue, and the fence values that the device has reached there.
pub(super) struct Mark {
    gpu: Backend,
    fence: Backend,
    targets: Vec<(u64, u64)>,
}

/// What the device's thread for events shares with everyone else.
#[derive(Default)]
pub(super) struct Watch {
    marks: Mutex<VecDeque<Mark>>,
    more: Condvar,
    // The device will set another event, even if no guest thread runs.
    expecting: AtomicBool,
    // Whoever sleeps while a wait depends on the dispatcher to look at it.
    sleepers: Mutex<Vec<Arc<Parker>>>,
    pub(super) thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

fn guard<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Watch {
    fn next(&self, stop: &dyn Fn() -> bool) -> Option<Mark> {
        let mut marks = self
            .more
            .wait_while(guard(&self.marks), |marks| marks.is_empty() && !stop())
            .unwrap_or_else(PoisonError::into_inner);
        if stop() { None } else { marks.pop_front() }
    }

    pub(super) fn wake(&self) {
        drop(guard(&self.marks));
        self.more.notify_all();
    }

    fn ring(&self) {
        for parker in std::mem::take(&mut *guard(&self.sleepers)) {
            parker.notify();
        }
    }
}

impl Graphics {
    /// Registers an event that the device sets on its own. Returns false if the
    /// fence has no room left for it.
    fn expect(&mut self, id: u64, value: u64, event: sync::Signal) -> bool {
        let Some(fence) = self.fences.get_mut(&id) else {
            return false;
        };
        if !fence.expect(value, event) {
            return false;
        }
        self.expected += 1;
        true
    }

    /// Whether the device still has to set events.
    pub(super) fn expecting(&self) -> bool {
        self.expected != 0 && (self.queue.busy() || self.busy())
            || self.swap.turn.is_some() && self.queue.presents != 0
    }

    /// Whether an event waits for what was signalled up to here.
    pub(super) fn wanted(&self) -> bool {
        self.expected != 0 && self.fences.values().any(Timeline::unwatched)
    }

    /// Has a thread wait for the batches that bring what events wait for, as far
    /// as the device has them.
    fn attend_prior(&mut self) {
        let gone = self.unsettled();
        let prior = &self.groups.prior;
        let mut found: BTreeMap<usize, Vec<(u64, u64)>> = BTreeMap::new();
        for (&id, fence) in &mut self.fences {
            fence.watch_each(&mut |value| {
                // One more than the place of its batch, or zero.
                let at = prior.until(id, value);
                if at <= gone {
                    return false;
                }
                found.entry(at - gone - 1).or_default().push((id, value));
                true
            });
        }
        for (at, targets) in found {
            let fence = Backend(unsafe { black_gpu_watch12(self.raw, at as u32) });
            // Whoever waits for that batch already sets all its events.
            if !fence.raw().is_null() {
                crate::timeline::note("watch", at as u64, targets.len() as u64);
                self.marks.push(Mark {
                    gpu: Backend(self.raw),
                    fence,
                    targets,
                });
            }
        }
    }

    /// Sends off what events wait for, and leaves a mark behind it.
    pub(super) fn attend(&mut self) -> Result<()> {
        if !self.wanted() {
            return Ok(());
        }
        if prompt() {
            self.attend_prior();
            if !self.wanted() {
                return Ok(());
            }
        }
        if self.open {
            if !self.queue.between() {
                self.queue.wants_flush();
                return Ok(());
            }
            self.flush_open()?;
        }
        if !self.busy() {
            return Ok(());
        }
        let fence = Backend(unsafe { black_gpu_mark12(self.raw) });
        if fence.raw().is_null() {
            return Err("D3D12 Vulkan submit of a mark failed".into());
        }
        let targets = (self.fences.iter_mut())
            .filter_map(|(&id, fence)| Some((id, fence.watch()?)))
            .collect();
        crate::timeline::note("mark", 0, 0);
        let gpu = Backend(self.raw);
        self.marks.push(Mark {
            gpu,
            fence,
            targets,
        });
        Ok(())
    }

    /// Sets the events of every value reached, once the program can read what
    /// came with it. Returns whether the dispatcher has to look at its waits.
    pub(super) fn arrive(&mut self) -> bool {
        let mut scan = std::mem::take(&mut self.scan);
        if self.expected == 0 {
            return scan;
        }
        let mut set = 0;
        for fence in self.fences.values_mut() {
            fence.arrive(false, &mut |event| {
                set += 1;
                scan |= event.raise();
            });
        }
        self.expected -= set;
        scan
    }

    /// The device failed. Whoever waits comes and hears about it.
    fn dismiss(&mut self) {
        for fence in self.fences.values_mut() {
            fence.arrive(true, &mut |event| {
                event.raise();
            });
        }
        self.expected = 0;
    }

    /// The program let go of a fence before its events were set.
    pub(super) fn forget_events(&mut self, fence: &Timeline) {
        self.expected -= fence.expected();
    }

    /// Takes in the batches that the device finished, without cutting the one
    /// that is being recorded.
    fn collect(&mut self) -> Result<()> {
        self.retire_prior(false)?;
        if self.groups.prior.active()
            || !self.pending
            || self.open
            || (!self.local_lists() && self.swap.queued())
            || !self.queue.between()
        {
            return Ok(());
        }
        // A program can wait for a readback before Present. Completing a local
        // submission leaves the image and its display fence with the chain.
        let driving = self.queue.drives(true);
        let result = self.complete(false);
        self.queue.drives(driving);
        result
    }

    fn reached(&self, targets: &[(u64, u64)]) -> bool {
        targets.iter().all(|(id, value)| {
            self.fences
                .get(id)
                .is_none_or(|f| f.progress.completed() >= *value)
        })
    }

    /// Finishes here what nobody can wait for elsewhere.
    fn settle_events(&mut self, view: &crate::vm::fast::Context) -> Result<bool> {
        if self.busy() {
            self.complete(true)?;
        }
        let settled = self.settled();
        self.memory.publish_native(self.raw, view, settled)?;
        for mark in std::mem::take(&mut self.marks) {
            self.recycle(mark);
        }
        Ok(self.arrive())
    }

    /// Nobody waits for this mark any more, and the device got there.
    fn recycle(&mut self, mark: Mark) {
        let mut elapsed = 0;
        unsafe {
            black_gpu_await12(self.raw, mark.fence.raw(), queue::PATIENCE, &mut elapsed);
            black_gpu_unmark12(self.raw, mark.fence.raw());
        }
    }
}

impl Home {
    /// Hands over the marks of a device that is about to be let go.
    pub(super) fn follow(self: &Arc<Self>, owned: &mut flight::Owned) {
        let g = &mut owned.gpu;
        if owned.error.is_some() && (g.expected != 0 || g.swap.turn.is_some()) {
            g.dismiss();
            if let Some(turn) = &g.swap.turn {
                turn.release(u32::MAX);
            }
            self.watch.ring();
        }
        if !g.marks.is_empty() {
            self.start_watch();
            self.expect(g.marks.len());
            guard(&self.watch.marks).extend(g.marks.drain(..));
            self.watch.more.notify_one();
        }
        self.watch.expecting.store(g.expecting(), Ordering::Release);
    }

    pub(super) fn ring(&self) {
        self.watch.ring();
    }

    fn start_watch(self: &Arc<Self>) {
        let mut thread = guard(&self.watch.thread);
        if thread.is_none() {
            let device = self.clone();
            *thread = std::thread::Builder::new()
                .name("black-fence".into())
                .spawn(move || device.watch_marks())
                .ok();
        }
    }

    fn watch_marks(self: Arc<Self>) {
        while let Some(mark) = self.watch.next(&|| self.ended()) {
            let mut elapsed = 0;
            // The device layer gives up after a while, and the program may end.
            while unsafe {
                black_gpu_await12(
                    mark.gpu.raw(),
                    mark.fence.raw(),
                    queue::PATIENCE,
                    &mut elapsed,
                )
            } == TIMEOUT
                && !self.ended()
            {}
            crate::timeline::note("arrived", 0, elapsed / 1000);
            let left = self.land(mark);
            self.expect_less();
            if let Some(mark) = left {
                // The program ended. Whoever takes the device back frees it.
                guard(&self.watch.marks).push_front(mark);
                return;
            }
        }
    }

    /// Brings the fences to what the device reached and sets their events.
    fn land(self: &Arc<Self>, mark: Mark) -> Option<Mark> {
        loop {
            // The program's memory stays in place while results go there.
            let Some((inside, view)) = self.enter() else {
                return Some(mark);
            };
            let mut slot = self.lock();
            let Some(owned) = slot.as_mut() else {
                drop((slot, inside));
                if self.ended() {
                    return Some(mark);
                }
                std::thread::sleep(SPIN);
                continue;
            };
            let result = if owned.error.is_some() {
                Ok(true)
            } else {
                owned.land(&view, &mark.targets)
            };
            let done = result.unwrap_or_else(|cause| {
                owned.error.get_or_insert(cause);
                true
            });
            if owned.gpu.arrive() {
                self.ring();
            }
            if done {
                owned.gpu.recycle(mark);
                self.follow(owned);
                drop((slot, inside));
                self.progress();
                return None;
            }
            drop((slot, inside));
            self.nap();
        }
    }

    pub(super) fn left_marks(&self) -> VecDeque<Mark> {
        std::mem::take(&mut *guard(&self.watch.marks))
    }
}

impl flight::Owned {
    fn land(&mut self, view: &crate::vm::fast::Context, targets: &[(u64, u64)]) -> Result<bool> {
        let g = &mut self.gpu;
        g.collect()?;
        let settled = g.settled();
        g.memory.publish_native(g.raw, view, settled)?;
        g.publish_fences();
        Ok(g.reached(targets))
    }
}

impl System {
    fn home12(&self) -> Option<&flight::Shared> {
        let g = &self.gpu12;
        g.active.as_ref().filter(|a| a.queued()).or(g.home.as_ref())
    }

    /// Whether the device can set events on its own.
    pub(super) fn arrives12(&self) -> bool {
        enabled() && (self.gpu12.home.is_some() || self.queues12())
    }

    /// Registers an event without waiting for what the queue still holds.
    pub(super) fn expect12(&mut self, id: u64, value: u64, event: u64) -> Result<u64> {
        let fence = &self.gpu12.fences[&id];
        if fence.progress.completed() >= value {
            self.sync.signal(event, true);
            return Ok(0);
        }
        let Some(event) = self.sync.event_signal(event) else {
            return Ok(dxgi::INVALID_ARG);
        };
        let g = &mut self.gpu12;
        Ok(if g.expect(id, value, event) {
            0
        } else {
            0x8007000e
        })
    }

    /// After every call that the dispatcher answers.
    pub(super) fn attend12(&mut self, image: &Image) -> Result<()> {
        if self.gpu12.expected != 0 && !self.arrives12() {
            return self.settle_events12(image);
        }
        self.gpu12.attend()?;
        self.sync.wake |= self.gpu12.arrive();
        Ok(())
    }

    /// The device stays with the dispatcher from now on.
    pub(super) fn settle_events12(&mut self, image: &Image) -> Result<()> {
        if self.gpu12.expected != 0 || !self.gpu12.marks.is_empty() {
            let view = crate::vm::fast::Context::view(image);
            self.sync.wake |= self.gpu12.settle_events(&view)?;
        }
        Ok(())
    }

    /// Whether an event will be set although no guest thread runs. Ask before
    /// looking at the waits: the events are set first.
    pub(crate) fn expecting12(&self) -> bool {
        self.gpu12.expecting()
            || self
                .home12()
                .is_some_and(|home| home.watch.expecting.load(Ordering::Acquire))
    }

    /// Threads that go to sleep while others wait for something that only the
    /// dispatcher looks at. They come back when such an event is set.
    pub(crate) fn listen12(&self, anew: bool, parkers: impl Iterator<Item = Arc<Parker>>) {
        if let Some(home) = self.home12() {
            let mut sleepers = guard(&home.watch.sleepers);
            if anew {
                sleepers.clear();
            }
            if sleepers.is_empty() {
                sleepers.extend(parkers);
            }
        }
    }
}
