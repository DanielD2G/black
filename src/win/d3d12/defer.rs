use super::*;
use std::{
    collections::VecDeque,
    sync::{LazyLock, Mutex},
};

static ENABLED: LazyLock<bool> =
    LazyLock::new(|| std::env::var_os("BLACK_DEFER_GPU").is_none_or(|v| v != "0"));

unsafe extern "C" {
    fn black_gpu_defer12(raw: *mut c_void) -> i32;
    fn black_gpu_open12(raw: *mut c_void) -> i32;
    fn black_gpu_prior12(raw: *mut c_void, wait: i32) -> i32;
    fn black_gpu_held12(raw: *mut c_void) -> u32;
    fn black_gpu_full12(raw: *mut c_void) -> i32;
    fn black_gpu_pressure12(raw: *mut c_void) -> i32;
}

static MERGE: LazyLock<bool> =
    LazyLock::new(|| std::env::var_os("BLACK_MERGE_SUBMITS").is_none_or(|v| v != "0"));

#[derive(Default)]
struct Allocators {
    last: Vec<u64>,
    /// Those of the submitted batches, oldest first.
    held: VecDeque<Vec<u64>>,
    /// Those of lists that wait in the queue, once for each list.
    queued: Vec<u64>,
}

/// Allocators the GPU may still read, visible to recorders without the device.
/// Every batch in flight is listed, so resetting any other one stays local.
#[derive(Default)]
pub(super) struct Busy(Mutex<Allocators>);

impl Busy {
    fn lists(&self) -> std::sync::MutexGuard<'_, Allocators> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn add(&self, allocator: u64) {
        let last = &mut self.lists().last;
        if !last.contains(&allocator) {
            last.push(allocator);
        }
    }

    pub(super) fn queue(&self, allocator: u64) {
        self.lists().queued.push(allocator);
    }

    /// A queued list starts to run.
    pub(super) fn start(&self, allocator: u64) {
        let queued = &mut self.lists().queued;
        if let Some(at) = queued.iter().position(|&a| a == allocator) {
            queued.swap_remove(at);
        }
    }

    /// The last batch makes room for another one.
    fn hold(&self) {
        let lists = &mut *self.lists();
        lists.held.push_back(std::mem::take(&mut lists.last));
    }

    /// The oldest batch is over.
    fn release(&self) {
        self.lists().held.pop_front();
    }

    pub(super) fn clear(&self) {
        let lists = &mut *self.lists();
        lists.last.clear();
        lists.held.clear();
    }

    pub(super) fn contains(&self, allocator: u64) -> bool {
        let lists = self.lists();
        let mut all = lists.held.iter().chain([&lists.last, &lists.queued]);
        all.any(|list| list.contains(&allocator))
    }
}

#[derive(Default)]
struct Held {
    allocators: Vec<u64>,
    signals: Vec<(u64, u64)>,
}

/// The submissions that the GPU may still run while the next one records,
/// oldest first.
#[derive(Default)]
pub(super) struct Retirement(VecDeque<Held>);

impl Retirement {
    pub(super) fn reset(&mut self) {
        self.0.clear();
    }

    pub(super) fn active(&self) -> bool {
        !self.0.is_empty()
    }

    pub(super) fn holds(&self, allocator: u64) -> bool {
        self.0.iter().any(|b| b.allocators.contains(&allocator))
    }

    /// The newest of these batches is the last work before a signal.
    pub(super) fn owe(&mut self, id: u64, value: u64) {
        if self.0.is_empty() {
            self.0.push_back(Held::default());
        }
        self.0.back_mut().unwrap().signals.push((id, value));
    }

    pub(super) fn forget(&mut self, id: u64) {
        for batch in &mut self.0 {
            batch.signals.retain(|&(f, _)| f != id);
        }
    }

    pub(super) fn covers(&self, id: u64, value: u64) -> bool {
        self.until(id, value) != 0
    }

    /// How many batches have to finish before the fence reaches this value,
    /// or zero if none of them brings it there.
    pub(super) fn until(&self, id: u64, value: u64) -> usize {
        let reaches = |b: &Held| b.signals.iter().any(|&(f, v)| f == id && v >= value);
        self.0.iter().position(reaches).map_or(0, |at| at + 1)
    }
}

impl Graphics {
    pub(super) fn can_rotate(&self) -> bool {
        *ENABLED && self.pending && self.local_lists() && !self.swap.queued()
    }

    pub(super) fn merges(&self) -> bool {
        *MERGE && self.local_lists()
    }

    /// Whether the GPU may still run something.
    pub(super) fn busy(&self) -> bool {
        self.pending || self.groups.prior.active()
    }

    /// Submits the lists that wait for more work.
    pub(super) fn flush_open(&mut self) -> Result<()> {
        if !std::mem::take(&mut self.open) {
            return Ok(());
        }
        crate::timeline::note("submit", 0, 0);
        {
            let _open = self.delivery_turn(0, Mark::Flush);
            vk(unsafe { black_gpu_open12(self.raw) }, "submit")?;
        }
        vk(
            unsafe { black_gpu_submit12(self.raw, i32::from(!self.buffer_only)) },
            "submit",
        )
    }

    pub(super) fn wait_value(&mut self, id: u64, value: u64) -> Result<()> {
        if !self.groups.prior.covers(id, value) {
            return self.complete(true);
        }
        while self.groups.prior.covers(id, value)
            && self
                .fences
                .get(&id)
                .is_some_and(|f| f.progress.completed() < value)
        {
            self.retire_prior(true)?;
        }
        Ok(())
    }

    /// Refreshes a fence without cutting the open batch for a value that the
    /// older one still owes. A caller that insists gets the submission.
    pub(super) fn poll_fence(&mut self, id: u64) -> Result<()> {
        if self.groups.prior.covers(id, 0) {
            self.retire_prior(false)
        } else if self.queue.busy() {
            // Its batch is not complete yet. Send it off with the next signal.
            self.queue.wants_flush();
            Ok(())
        } else {
            self.complete(false)
        }
    }

    /// Queues a signal behind the last work of the device. Returns false when
    /// nothing is left or a waiter has to see the value at once.
    pub(super) fn queue_signal(&mut self, id: u64, value: u64) -> bool {
        if !self.busy() || !self.fences.get_mut(&id).is_some_and(|f| f.defer(value)) {
            return false;
        }
        if !self.pending {
            self.groups.prior.owe(id, value);
        }
        true
    }

    /// Waits for the oldest batch, or retires those that are already over.
    pub(super) fn retire_prior(&mut self, wait: bool) -> Result<()> {
        if !self.groups.prior.active() {
            return Ok(());
        }
        while self.queue.waiting() {
            if !wait {
                return Ok(());
            }
            std::thread::sleep(queue::SPIN);
        }
        if self.settle_prior() && wait {
            return Ok(());
        }
        while self.groups.prior.active() {
            let rc = unsafe { black_gpu_prior12(self.raw, i32::from(wait)) };
            if !wait && rc == 1 {
                break;
            }
            vk(rc, "prior frame fence")?;
            self.settle_prior();
            if wait {
                break;
            }
        }
        Ok(())
    }

    /// How many batches the device layer retired without a word here.
    pub(super) fn unsettled(&self) -> usize {
        let held = unsafe { black_gpu_held12(self.raw) } as usize;
        self.groups.prior.0.len().saturating_sub(held)
    }

    /// Releases the batches that the device layer retired, also on its own.
    fn settle_prior(&mut self) -> bool {
        let gone = self.unsettled();
        for _ in 0..gone {
            self.release_prior();
        }
        gone != 0
    }

    /// Whether another batch has to wait for the oldest one.
    pub(super) fn prior_full(&self) -> bool {
        self.groups.prior.active() && unsafe { black_gpu_full12(self.raw) != 0 }
    }

    /// Waits for the oldest batches without holding the emulated system, up to
    /// the one that brings the fence to a value.
    pub(super) fn prior_job(
        &self,
        lane: &mut dxgi::jobs::Lane,
        signal: Option<(u64, u64)>,
    ) -> dxgi::jobs::Job {
        let gpu = dxgi::jobs::Backend(self.raw);
        let count = signal.map_or(1, |(id, value)| self.groups.prior.until(id, value));
        lane.start(false, move || {
            let status = (0..count)
                .map(|_| unsafe { black_gpu_prior12(gpu.raw(), 1) })
                .find(|&rc| rc != 0)
                .unwrap_or(0);
            move |sys: &mut System| {
                sys.gpu12.settle_prior();
                vk(status, "prior frame fence")
            }
        })
    }

    pub(super) fn release_prior(&mut self) {
        let Some(prior) = self.groups.prior.0.pop_front() else {
            return;
        };
        crate::timeline::note("retire", 0, self.groups.prior.0.len() as u64);
        for (id, value) in prior.signals {
            crate::timeline::note("reach", id, value);
            if let Some(fence) = self.fences.get_mut(&id) {
                fence.reach(value);
                if fence.queued == Some(value) {
                    fence.queued = None;
                }
            }
        }
        self.memory.settle_readbacks();
        self.submission.release();
    }

    /// Whether the open batch should not grow any further.
    pub(super) fn pressed(&self) -> bool {
        unsafe { black_gpu_pressure12(self.raw) != 0 }
    }

    /// Makes room for new work. The device has a few batches at most while the
    /// next one records, so the program never gets further ahead.
    pub(super) fn prepare_frame(&mut self) -> Result<()> {
        if self.open {
            // The lists of several calls share one command buffer until
            // something needs to know that the device finished them.
            if !self.pressed() {
                return Ok(());
            }
            self.flush_open()?;
        }
        if self.can_rotate() {
            if self.prior_full() {
                self.retire_prior(true)?;
            }
            if unsafe { black_gpu_defer12(self.raw) } == 1 {
                let groups = &mut self.groups;
                let mut held = Held {
                    allocators: std::mem::take(&mut groups.allocators),
                    // An older batch may owe the value that a fence still waits for.
                    signals: (self.fences.iter())
                        .filter_map(|(&id, f)| f.queued.map(|v| (id, v)))
                        .filter(|s| !groups.prior.0.iter().any(|b| b.signals.contains(s)))
                        .collect(),
                };
                if self.pending_allocator != 0 {
                    held.allocators.push(self.pending_allocator);
                }
                groups.prior.0.push_back(held);
                self.memory.hold_readbacks();
                self.submission.hold();
                self.pending = false;
                self.buffer_only = false;
                self.pending_allocator = 0;
                self.pipeline.invalidate();
                return Ok(());
            }
        }
        if self.pending {
            self.complete(true)?;
        }
        Ok(())
    }
}

#[test]
fn a_rotation_reserves_both_frames_and_leaves_other_allocators_free() {
    let busy = Busy::default();
    busy.add(11);
    assert!(busy.contains(11) && !busy.contains(12));
    busy.hold();
    busy.add(12);
    busy.add(13);
    assert!(busy.contains(11) && busy.contains(12) && busy.contains(13) && !busy.contains(14));
    busy.release();
    assert!(!busy.contains(11) && busy.contains(12) && busy.contains(13));
    busy.clear();
    assert!(!busy.contains(12) && !busy.contains(13));
}

#[test]
fn a_signal_after_an_empty_list_waits_for_the_older_batch() -> Result<()> {
    let mut g = Graphics::default();
    let fence = |queued| Timeline {
        flags: 0,
        refs: 1,
        queued,
        progress: directory::Progress::at(7),
        events: vec![],
    };
    g.fences.insert(5, fence(Some(8)));
    g.fences.insert(6, fence(None));
    assert!(!g.queue_signal(6, 9));
    g.groups.prior.0.push_back(Held {
        allocators: vec![3],
        signals: vec![(5, 8)],
    });
    // Nothing newer was submitted, so the older batch owes this value too.
    assert!(g.queue_signal(6, 9) && g.groups.prior.covers(6, 9));
    g.pending = true;
    assert!(g.queue_signal(5, 10) && !g.groups.prior.covers(5, 10));
    // A released fence owes nothing to the one that takes its address.
    g.groups.prior.owe(6, 12);
    g.groups.prior.forget(6);
    assert!(!g.groups.prior.covers(6, 0));
    g.groups.prior.owe(6, 9);
    assert!(g.groups.prior.holds(3) && !g.groups.prior.holds(4));
    g.release_prior();
    assert_eq!(
        [
            g.fences[&5].progress.completed(),
            g.fences[&6].progress.completed()
        ],
        [8, 9]
    );
    assert_eq!([g.fences[&5].queued, g.fences[&6].queued], [Some(10), None]);
    assert!(!g.groups.prior.active() && !g.groups.prior.holds(3));
    Ok(())
}
