use super::*;
use dxgi::jobs::{Backend, Job, Lane};

// One device owns the active group. A peer may drain it before the
// submitting pthread gets scheduled again, but must retry its own call.
// A receipt prevents the original caller from resubmitting that group.
#[derive(Default)]
pub(super) struct Groups {
    pub(super) prior: defer::Retirement,
    pending: Option<Group>,
    pub(super) allocators: Vec<u64>,
    finished: BTreeMap<u32, [u64; 3]>,
}

impl Groups {
    pub(super) fn uses_allocator(&self, allocator: u64) -> bool {
        self.allocators.contains(&allocator)
    }
}

struct Group {
    origin: u64,
    owner: u32,
    args: [u64; 3],
    kind: u32,
    lists: std::vec::IntoIter<u64>,
}

pub(super) enum Submit {
    Empty,
    Queue(bool),
    Swap,
    #[cfg(feature = "lab")]
    Remote,
}

impl Groups {
    pub(super) fn idle(&self) -> bool {
        self.pending.is_none() && self.finished.is_empty()
    }
}

impl Graphics {
    pub(super) fn finish_lists(&mut self, kind: u32) {
        self.memory.decay();
        self.surface_usage.finish(&mut self.surfaces, kind == 3);
    }

    pub(super) fn draw_count(&self) -> usize {
        self.commands
            .iter()
            .map(|cmd| match cmd {
                Command::Draw(call) => call.count(),
                Command::Surface(op) => usize::from(matches!(op.action, surfaces::Action::Draw(_))),
                _ => 0,
            })
            .sum()
    }
    pub(super) fn gather(&mut self, op: Submit, commands: &mut bool, rendering: &mut bool) {
        *rendering |= self.recorded_target != 0;
        if !matches!(op, Submit::Empty) {
            *commands = true;
            self.groups.allocators.push(self.pending_allocator);
        }
    }

    pub(super) fn submit_group(
        &mut self,
        rendering: bool,
        lane: Option<&mut Lane>,
    ) -> Result<Option<Job>> {
        let op = if self.hands_over(rendering) {
            Submit::Swap
        } else {
            Submit::Queue(rendering)
        };
        self.buffer_only = !rendering && (self.buffer_only || !self.open);
        self.submit(op, lane)
    }

    pub(super) fn submit(&mut self, op: Submit, lane: Option<&mut Lane>) -> Result<Option<Job>> {
        if matches!(op, Submit::Queue(_) | Submit::Swap) {
            self.pending = true;
        }
        match op {
            Submit::Empty => Ok(None),
            Submit::Swap => {
                // The lists that were still open go with the frame.
                self.open = false;
                self.swap.submit(self.raw, lane)
            }
            Submit::Queue(_) if self.merges() => {
                self.open = true;
                if !self.groups.uses_allocator(self.pending_allocator) {
                    self.groups.allocators.push(self.pending_allocator);
                }
                Ok(None)
            }
            Submit::Queue(rendering) => {
                let gpu = Backend(self.raw);
                let run = move || {
                    vk(
                        unsafe { black_gpu_submit12(gpu.raw(), i32::from(rendering)) },
                        "submit",
                    )
                };
                if let Some(lane) = lane {
                    return Ok(Some(lane.start(true, move || {
                        let result = run();
                        move |_: &mut System| result
                    })));
                }
                run()?;
                Ok(None)
            }
            #[cfg(feature = "lab")]
            Submit::Remote => self.swap.remote.as_mut().unwrap().submit(lane),
        }
    }

    pub(super) fn retire_submission(&mut self) {
        self.groups.prior.reset();
        crate::timeline::note("retire-all", 0, 0);
        // The next submission may start within the same call, so these ranges
        // reach the program before it can see the fences.
        self.memory.hold_readbacks();
        self.memory.settle_all_readbacks();
        self.pending = false;
        self.open = false;
        self.buffer_only = false;
        self.pending_allocator = 0;
        self.submission.clear();
        self.groups.allocators.clear();
        for f in self.fences.values_mut() {
            // defer() only queues signals without registered waiters. Who asks for a
            // queued value waits for it instead of enrolling itself.
            if let Some(value) = f.queued.take() {
                f.reach(value);
            }
        }
    }

    pub(super) fn local_lists(&self) -> bool {
        #[cfg(feature = "lab")]
        if self.swap.remote.is_some() {
            return false;
        }
        true
    }

    fn wait_job(&mut self, lane: &mut Lane) -> Result<Option<Job>> {
        self.flush_open()?;
        if !self.buffer_only {
            return self.swap.wait_job(self.raw, lane);
        }
        let gpu = Backend(self.raw);
        Ok(Some(lane.start(false, move || {
            let status = unsafe { black_gpu_complete(gpu.raw(), 1) };
            move |sys: &mut System| {
                vk(status, "fence")?;
                sys.gpu12.retire_submission();
                Ok(())
            }
        })))
    }
}

impl System {
    pub(in crate::win) fn command_job12(
        &mut self,
        method: &str,
        cpu: &Cpu,
        image: &Image,
    ) -> Result<Option<Job>> {
        let [this, b, c] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
        let g = &self.gpu12;
        if !g.held.is_empty() {
            return Ok(None);
        }
        if Self::library_load12(method) {
            return Ok(self.load_job12(method, cpu, image));
        }
        let execute = method == "ExecuteCommandLists"
            && g.is(Queue, this)
            && (1..=4096).contains(&(b as u32));
        // Waiting for the older batch does not have to stop the newer one.
        let arrives = c != 0 && self.arrives12();
        let owed = method == "SetEventOnCompletion"
            && !arrives
            && g.groups.prior.covers(this, b)
            && g.fences
                .get(&this)
                .is_some_and(|f| f.progress.completed() < b);
        if owed || execute && !g.open && g.can_rotate() && g.prior_full() {
            let signal = owed.then_some((this, b));
            return Ok(Some(g.prior_job(&mut self.dxgi.devices[1], signal)));
        }
        if g.busy()
            && ((execute && g.pending && !g.open && !g.can_rotate())
                || match method {
                    "SetEventOnCompletion" => {
                        (c == 0 || !arrives && self.sync.is_event(c))
                            && g.fences.get(&this).is_some_and(|f| {
                                f.progress.completed() < b && f.queued.is_some_and(|v| v >= b)
                            })
                    }
                    "SetEventOnMultipleFenceCompletion" => {
                        g.is(Device, this) && self.wait_for_group(cpu, image)?
                    }
                    "QueueWait" => {
                        !g.local_lists()
                            && g.is(Queue, this)
                            && g.fences.get(&b).is_some_and(|f| {
                                f.progress.completed() < c && f.queued.is_some_and(|v| v >= c)
                            })
                    }
                    "QueueSignal" => {
                        g.is(Queue, this) && g.fences.get(&b).is_some_and(Timeline::has_waiters)
                    }
                    _ => false,
                })
        {
            return self.gpu12.wait_job(&mut self.dxgi.devices[1]);
        }
        if !execute {
            return Ok(self.allocation_job12(method, cpu, image));
        }
        if b as u32 > 1 && !g.local_lists() {
            let kind = g.queues[&this].1[0];
            let count = b as u32;
            image.offset(c, count as usize * 8)?;
            let mut lists = Vec::with_capacity(count as usize);
            for n in 0..count {
                let list = image.read64(c + 8 * u64::from(n))?;
                if g.lists.get(&list).is_none_or(|entry| entry.kind != kind) {
                    return Err("unknown D3D12 command list".into());
                }
                lists.push(list);
            }
            self.gpu12.groups.pending = Some(Group {
                origin: delivery::current_call(),
                owner: image.tid,
                args: [this, b, c],
                kind,
                lists: lists.into_iter(),
            });
            return self.continue_group12(method, cpu, image);
        }
        let job = self.execute_lists12(image, this, b as u32, c, true)?;
        // Empty lists and pure state changes still consume the import.
        Ok(Some(job.unwrap_or_else(|| {
            self.dxgi.devices[1].start(true, || |_: &mut System| Ok(()))
        })))
    }

    pub(in crate::win) fn continue_group12(
        &mut self,
        method: &str,
        cpu: &Cpu,
        image: &Image,
    ) -> Result<Option<Job>> {
        let args = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
        let execute = method == "ExecuteCommandLists";
        if execute && self.gpu12.groups.finished.remove(&image.tid) == Some(args) {
            return Ok(Some(
                self.dxgi.devices[1].start(true, || |_: &mut System| Ok(())),
            ));
        }
        let Some(mut group) = self.gpu12.groups.pending.take() else {
            return Ok(None);
        };
        let _origin = delivery::resume(group.origin);
        let owner = execute && group.owner == image.tid && group.args == args;
        while group.lists.len() != 0 {
            if self.gpu12.pending
                && !self.gpu12.open
                && let Some(job) = self.gpu12.wait_job(&mut self.dxgi.devices[1])?
            {
                self.gpu12.groups.pending = Some(group);
                return Ok(Some(job.advance(false)));
            }
            let list = group.lists.next().unwrap();
            if let Some(job) = self.encode_list12(image, list, true)? {
                self.gpu12.groups.pending = Some(group);
                return Ok(Some(job.advance(false)));
            }
        }
        self.gpu12.finish_lists(group.kind);
        if !owner {
            self.gpu12.groups.finished.insert(group.owner, group.args);
        }
        Ok(Some(
            self.dxgi.devices[1].start(owner, || |_: &mut System| Ok(())),
        ))
    }

    pub(super) fn execute_lists12(
        &mut self,
        image: &Image,
        queue: u64,
        count: u32,
        ptr: u64,
        parallel: bool,
    ) -> Result<Option<Job>> {
        image.offset(ptr, count as usize * 8)?;
        let kind = self.gpu12.queues[&queue].1[0];
        let mut job = None;
        let batch = count > 1 && self.gpu12.local_lists();
        let mut commands = false;
        let mut rendering = false;
        for i in 0..count {
            let l = image.read64(ptr + u64::from(i) * 8)?;
            if self
                .gpu12
                .lists
                .get(&l)
                .is_none_or(|entry| entry.kind != kind)
            {
                return Err("unknown D3D12 command list".into());
            }
            if !batch {
                job = self.encode_list12(image, l, parallel)?;
                continue;
            }
            // Preserve list-local bindings and query order, but share one
            // command buffer and retire every contributing allocator together.
            let op = self.record_list12(image, l)?;
            let g = &mut self.gpu12;
            g.gather(op, &mut commands, &mut rendering);
        }
        if commands {
            job = self
                .gpu12
                .submit_group(rendering, parallel.then_some(&mut self.dxgi.devices[1]))?;
        }
        self.gpu12.finish_lists(kind);
        Ok(job)
    }

    fn encode_list12(&mut self, image: &Image, l: u64, parallel: bool) -> Result<Option<Job>> {
        let op = self.record_list12(image, l)?;
        self.gpu12
            .submit(op, parallel.then_some(&mut self.dxgi.devices[1]))
    }

    fn record_list12(&mut self, image: &Image, l: u64) -> Result<Submit> {
        let g = &mut self.gpu12;
        g.select_list(l);
        let _item = g.direct_span(l);
        g.submitter = Some(image.tid);
        let metrics = self
            .load
            .as_ref()
            .map(|_| (load::frame::Stamp::now(), g.draw_count()));
        let op = g.execute(image)?;
        if let (Some(load), Some((start, draws))) = (&mut self.load, metrics) {
            load.frame12.execute(start, g.commands.len(), draws);
        }
        Ok(op)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peer_finishes_group_without_replaying_or_advancing_its_own_import() -> Result<()> {
        let image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let mut cpu = Cpu::default();
        let args = [3, 2, image.gs + 0x400];
        [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]] = args;
        sys.gpu12.groups.pending = Some(Group {
            origin: 0,
            owner: image.tid,
            args,
            kind: 0,
            lists: Vec::new().into_iter(),
        });
        let peer = sys
            .prepare_graphics("d3d12.dll!QueueSignal", &cpu, &image)?
            .unwrap();
        assert!(!peer.run().finish(&mut sys)?);
        let submit = "d3d12.dll!ExecuteCommandLists";
        let owner = sys.prepare_graphics(submit, &cpu, &image)?.unwrap();
        assert!(owner.run().finish(&mut sys)?);
        assert!(sys.prepare_graphics(submit, &cpu, &image)?.is_none());
        Ok(())
    }

    #[test]
    fn recording_lists_do_not_wait_for_the_submission_device() -> Result<()> {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let mut cpu = Cpu::default();
        let barrier = image.gs + 0x400;
        image.put64(barrier, 2)?;
        image.put64(barrier + 8, 0)?;
        cpu.gpr[2] = 1;
        cpu.gpr[8] = barrier;
        for list in [11, 22] {
            sys.gpu12.lists.insert(
                list,
                CommandList {
                    recording: true,
                    ..CommandList::default()
                },
            );
        }
        let owner = sys.dxgi.devices[1].start(true, || {
            |sys: &mut System| {
                sys.gpu12.serial += 1;
                Ok(())
            }
        });
        for list in [11, 22, 11] {
            cpu.gpr[1] = list;
            assert!(
                sys.prepare_graphics("d3d12.dll!ResourceBarrier", &cpu, &image)?
                    .is_none()
            );
            assert!(
                sys.gpu12
                    .record_command(Method::ResourceBarrier, &cpu, &image)?
            );
        }
        assert_eq!(sys.gpu12.commands.len(), 2);
        assert_eq!(sys.gpu12.lists[&22].commands.len(), 1);
        assert!(
            sys.gpu12
                .commands
                .iter()
                .all(|c| matches!(c, Command::GlobalUav))
        );
        cpu.gpr[1] = 33;
        let peer = sys
            .prepare_graphics("d3d12.dll!ExecuteCommandLists", &cpu, &image)?
            .unwrap();
        let independent = sys.dxgi.devices[0].start(true, || |_: &mut System| Ok(()));
        assert!(independent.run().finish(&mut sys)?);
        let wait = std::thread::spawn(move || peer.run());
        let done = owner.run();
        // The submitting pthread may be suspended. A peer can apply the
        // result first and must retry its own import without advancing it.
        assert!(!wait.join().unwrap().finish(&mut sys)?);
        assert!(done.finish(&mut sys)?);
        assert_eq!(sys.gpu12.serial, 1);
        sys.drain_graphics()
    }

    #[test]
    fn shutdown_drains_completed_jobs_and_rejects_abandoned_work() {
        let image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let abandoned = sys.dxgi.devices[0].start(false, || |_: &mut System| Ok(()));
        let finished = sys.dxgi.devices[1].start(true, || {
            |sys: &mut System| {
                sys.gpu12.serial += 1;
                Ok(())
            }
        });
        drop(finished.run());
        drop(abandoned);
        assert_eq!(sys.drain_graphics().unwrap_err(), "graphics job cancelled");
        assert_eq!(sys.gpu12.serial, 1);
        assert!(sys.drain_graphics().is_ok());
    }
}
