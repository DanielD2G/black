// Transfer the live device to its submitting pthread for one native run.
// A slow graphics import can recover it between submissions, cancelling only
// the fast route. The recorder continues to own its open packet streams.
use super::*;
use crate::win::{load::frame::Stamp, xinput::BlackPad};
use queue::Device as Home;
use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::Ordering;

pub(super) type Shared = Arc<Home>;

unsafe extern "C" {
    pub(super) fn black_record_draw12(gpu: *mut c_void, owner: usize, instances: u32);
}

pub(super) fn record(device: &Shared, owner: usize, instances: u32) {
    // Never wait for a different recording thread or a busy submitter.
    if let Some(slot) = device.try_lock()
        && let Some(owned) = slot.as_ref()
    {
        unsafe { black_record_draw12(owned.gpu.raw, owner, instances) };
    }
}

pub(super) struct Owned {
    pub(super) gpu: Box<Graphics>,
    pub(super) chain: u64,
    replay: bool,
    pub(super) measured: bool,
    pub(super) events: Vec<Event>,
    pub(super) error: Option<String>,
}

pub(super) enum Event {
    Execute(Stamp, Stamp, usize, usize),
    Present(
        Option<BlackPad>,
        Option<(Stamp, Stamp, Option<dxgi::present::Sample>)>,
    ),
}

// Creation checks that there is no outstanding backend job, remote display,
// frame semaphore or fence callback linked to the scheduler. The remaining
// native handles and internal reference graphs move together, exclusively.
// Independent recorders retain only immutable PSOs and publication slots.
unsafe impl Send for Owned {}

#[derive(Default)]
pub(crate) struct Flight {
    private: Arc<dxgi::Data>,
    copies: Option<Arc<roots::Copies>>,
    active: Option<Shared>,
    // The call that the device failed, and why. The dispatcher answers it.
    refused: RefCell<Option<Refusal>>,
}

/// The arguments of a failed call, and the cause.
pub(in crate::win) type Refusal = ([u64; 3], String);

fn arguments(cpu: &Cpu) -> [u64; 3] {
    [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]]
}

#[derive(Clone, Copy)]
pub(crate) enum Operation {
    Execute,
    Present,
    Present1,
    Index,
    Signal,
    QueueWait,
    FenceSignal,
    Completed,
    Wait,
    Count,
    PollAllocator,
    Residency,
    Heap(bool),
    Address,
    Descriptor(&'static str),
    RenderTarget,
    DepthTarget,
}

impl Operation {
    /// Whether a queue runs it in its order.
    fn submits(self) -> bool {
        use Operation::*;
        matches!(self, Execute | Present | Present1 | Signal | QueueWait)
    }

    fn name(self) -> &'static str {
        match self {
            Self::Execute => "ExecuteCommandLists",
            Self::Present => "Present",
            Self::Present1 => "Present1",
            Self::Index => "GetCurrentBackBufferIndex",
            Self::Signal => "QueueSignal",
            Self::QueueWait => "QueueWait",
            Self::FenceSignal => "FenceSignal",
            Self::Completed => "GetCompletedValue",
            Self::Wait => "SetEventOnCompletion",
            Self::Count => "GetLastPresentCount",
            Self::PollAllocator => "ResetAllocator",
            Self::Residency => "MakeResident",
            Self::Heap(_) => "GetDescriptorHandleForHeapStart",
            Self::Address => "GetGPUVirtualAddress",
            Self::Descriptor(method) => method,
            Self::RenderTarget => "CreateRenderTargetView",
            Self::DepthTarget => "CreateDepthStencilView",
        }
    }
}

impl Graphics {
    pub(super) fn copy_directory(&self) -> Option<Arc<roots::Copies>> {
        let device = self.objects[Device as usize];
        if device.refs == 0 || !Flight::copies_enabled() {
            return None;
        }
        self.roots.copies(device.address)
    }
}

impl Flight {
    pub(crate) fn direct_present_enabled() -> bool {
        static ENABLED: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
            std::env::var_os("BLACK_DIRECT_PRESENT12").is_none_or(|v| v != "0")
        });
        *ENABLED
    }

    pub(crate) fn copies_enabled() -> bool {
        static ENABLED: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
            std::env::var_os("BLACK_FAST_COPY_DESCRIPTORS").is_none_or(|v| v != "0")
        });
        *ENABLED
    }

    pub(crate) fn private(&self, cpu: &mut Cpu, name: bool) -> Option<()> {
        cpu.gpr[0] = if name {
            self.private.name(cpu)?
        } else {
            self.private.get(cpu)?
        };
        Some(())
    }

    pub(crate) fn copy_descriptors(&self, cpu: &Cpu) -> Option<()> {
        self.copies.as_ref()?.copy(cpu)
    }

    pub(crate) fn copy_ranges(&self, cpu: &Cpu) -> Option<()> {
        self.copies.as_ref()?.copy_ranges(cpu)
    }

    pub(crate) fn prepare(&mut self, r: &mut Recorder, sys: &mut System, image: &Image) {
        if !Arc::ptr_eq(&self.private, &sys.dxgi.private) {
            self.private.clone_from(&sys.dxgi.private);
        }
        let tid = image.tid;
        r.guest_tid = tid;
        self.active = None;
        if sys.dxgi.held && queue::enabled() {
            // Waiting for the queue with the world lock would never end.
            if let Err(cause) = sys.reclaim12() {
                sys.gpu12.failure = Some(cause);
            }
            r.device = None;
            r.prepare(&sys.gpu12);
            self.copies = sys.gpu12.copy_directory();
            return;
        }
        // A failure here shows again when the general path needs the device.
        let _ = sys.lend12(image);
        r.device.clone_from(&sys.gpu12.active);
        r.prepare(&sys.gpu12);
        if let Some(active) = &sys.gpu12.active {
            // Descriptor copies are independent of the submitter lock.
            self.copies.clone_from(&sys.gpu12.active_copies);
            if active.queued() {
                self.active = Some(active.clone());
            }
            return;
        }
        let g = &sys.gpu12;
        self.copies = g.copy_directory();
        if g.submitter != Some(tid)
            || g.queues.is_empty()
            || !sys.dxgi.devices[1].idle()
            || !g.groups.idle()
            || !g.swap.local_flight()
            || g.fences.values().any(|f| !f.events.is_empty())
        {
            return;
        }
        // Replay normally hides the chain to ensure a dispatcher boundary
        // after every published frame. The D3D12 owner supplies its own exit.
        let replay = sys.load.as_ref().is_some_and(|load| load.replay.is_some());
        let chain = if replay && Self::direct_present_enabled() && g.presenting12() {
            sys.dxgi.swap_handle()
        } else {
            sys.native_swap_handle()
        };
        let rest = sys.gpu12.stand_in();
        let owned = Owned {
            gpu: Box::new(std::mem::replace(&mut sys.gpu12, rest)),
            measured: sys.load.is_some(),
            chain,
            replay,
            events: Vec::new(),
            error: None,
        };
        let slot = Home::new(owned);
        sys.gpu12.active_copies = self.copies.clone();
        sys.gpu12.active = Some(slot.clone());
        r.device = Some(slot.clone());
        self.active = Some(slot);
    }

    pub(crate) fn finish(&mut self, sys: &mut System, tid: u32) -> Result<()> {
        if let Some(refusal) = self.refused.get_mut().take() {
            sys.dxgi.refused.insert(tid, refusal);
        }
        if let Some(active) = self.active.take()
            && !active.queued()
            && sys
                .gpu12
                .active
                .as_ref()
                .is_some_and(|slot| Arc::ptr_eq(slot, &active))
        {
            sys.reclaim12()?;
        }
        Ok(())
    }

    pub(crate) fn pads(&self, publish: &mut impl FnMut(Option<BlackPad>)) {
        let Some(active) = &self.active else {
            return;
        };
        if active.queued() {
            return active.pads(publish);
        }
        if let Some(owner) = active.lock().as_ref() {
            for event in &owner.events {
                if let Event::Present(pad, _) = event {
                    publish(*pad);
                }
            }
        }
    }

    /// Answers without the device, so it never waits for a thread that owns it.
    fn answer(&self, cpu: &mut Cpu, op: Operation, r: &Recorder) -> Option<()> {
        let views = &r.directory().views;
        match op {
            Operation::QueueWait => return r.directory().ready_wait(cpu),
            Operation::Descriptor(method) => {
                self.copies.as_ref()?.write(cpu, views, method)?;
                cpu.gpr[0] = 0;
            }
            Operation::RenderTarget | Operation::DepthTarget => {
                let method = if matches!(op, Operation::RenderTarget) {
                    "CreateRenderTargetView"
                } else {
                    "CreateDepthStencilView"
                };
                self.copies.as_ref()?.write(cpu, views, method)?;
                cpu.gpr[0] = 0;
            }
            Operation::Address => cpu.gpr[0] = views.address(cpu.gpr[1])?,
            Operation::Heap(gpu) => {
                let start = views.heap_start(cpu.gpr[1], gpu)?;
                let dst = cpu.fast.write(cpu.gpr[2], 8)?;
                unsafe { dst.cast::<u64>().write_unaligned(start) };
                cpu.gpr[0] = cpu.gpr[2];
            }
            _ => return None,
        }
        Some(())
    }

    pub(crate) fn call(&self, cpu: &mut Cpu, op: Operation, r: &Recorder) -> Option<()> {
        if self.answer(cpu, op, r).is_some() {
            return Some(());
        }
        let device = self.active.as_ref()?;
        let caller = asks::Caller::new(op.name());
        if device.queued() && matches!(op, Operation::Wait) {
            if cpu.gpr[8] != 0 && arrive::enabled() {
                crate::timeline::note("wait-event", cpu.gpr[1], cpu.gpr[2]);
                // The dispatcher knows the event. The device sets it later.
                return None;
            }
            let until = queue::Until::Value(cpu.gpr[1], cpu.gpr[2]);
            let what = ["wait-null", "wait-event"][usize::from(cpu.gpr[8] != 0)];
            crate::timeline::note(what, cpu.gpr[1], cpu.gpr[2]);
            let done = device.wait(&until, &|| cpu.interrupt.load(Ordering::Relaxed) != 0);
            crate::timeline::note("waited", cpu.gpr[8], done.into());
            // The dispatcher signals an event, at once now.
            if !done || cpu.gpr[8] != 0 {
                return None;
            }
        }
        match op {
            Operation::Execute => crate::timeline::note("execute", cpu.gpr[1], cpu.gpr[2]),
            Operation::Signal => {
                crate::timeline::note("signal-on", cpu.gpr[1], cpu.gpr[8]);
                crate::timeline::note("signal", cpu.gpr[2], cpu.gpr[8]);
            }
            Operation::QueueWait => {
                crate::timeline::note("queue-wait", cpu.gpr[1], cpu.gpr[2]);
                crate::timeline::note("queue-for", cpu.gpr[2], cpu.gpr[8]);
            }
            Operation::Present | Operation::Present1 => crate::timeline::note("present", 0, 0),
            _ => {}
        }
        let mut slot = device.lent(&|| cpu.interrupt.load(Ordering::Relaxed) != 0)?;
        if op.submits() {
            delivery::event(Mark::Acquired, 0, 0, 0);
        }
        let using = caller.uses();
        let owner = slot.as_mut().filter(|owner| owner.error.is_none())?;
        if op.submits() && (owner.gpu.removed || !owner.gpu.held.is_empty()) {
            return None;
        }
        if cpu.interrupt.load(Ordering::Relaxed) != 0 {
            return None;
        }
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<_> {
            let result = if device.queued() {
                owner.enqueue(cpu, op, r)?
            } else {
                owner.invoke(cpu, op, r)?
            };
            let g = &mut owner.gpu;
            if result.is_some() {
                g.attend()?;
                let settled = g.settled();
                g.memory.publish_native(g.raw, &cpu.fast, settled)?;
                if g.arrive() {
                    device.ring();
                }
            }
            if result.is_some() {
                match op {
                    Operation::Completed => g.publish_answer("GetCompletedValue", cpu.gpr[1]),
                    Operation::FenceSignal => g.publish_answer("FenceSignal", cpu.gpr[1]),
                    _ => {}
                }
            }
            Ok(result)
        }));
        if device.queued() {
            device.submitted(owner);
        }
        match result {
            Ok(Ok(Some(value))) => {
                if owner.replay
                    && matches!(op, Operation::Present | Operation::Present1)
                    && cpu.gpr[8] as u32 != 1
                {
                    // Commit the call first, then advance replay, pads and
                    // frame limits before executing the guest continuation.
                    cpu.end_present_flight();
                }
                if op.submits() {
                    delivery::event(Mark::Accepted, 0, 0, 0);
                }
                drop(slot);
                drop(using);
                if matches!(op, Operation::Present | Operation::Present1) {
                    device.hold_back(&|| cpu.interrupt.load(Ordering::Relaxed) != 0);
                    crate::timeline::note("presented", 0, 0);
                }
                cpu.gpr[0] = value;
                Some(())
            }
            Ok(Ok(None)) => None,
            Ok(Err(cause)) if imports::surveying() => {
                // The general path repeats the call, names what Black refuses in it and goes on. What the
                // driver refused is gone, and a second try would find nothing left to fail.
                if cause.contains("Vulkan") {
                    self.refused.replace(Some((arguments(cpu), cause)));
                }
                None
            }
            Ok(Err(error)) => {
                owner.error = Some(error);
                None
            }
            Err(_) => {
                owner.error = Some("D3D12 device operation panicked".into());
                None
            }
        }
    }
}

/// The display always gets the whole image, even with dirty or scrolling rectangles.
pub(super) fn present_parameters(guest: &dyn Guest, params: u64) -> bool {
    params != 0 && guest.bytes(params, 32).is_ok()
}

impl Owned {
    pub(super) fn new(gpu: Box<Graphics>, chain: u64, measured: bool) -> Self {
        Self {
            gpu,
            chain,
            replay: false,
            measured,
            events: Vec::new(),
            error: None,
        }
    }

    pub(super) fn invoke(&mut self, cpu: &Cpu, op: Operation, r: &Recorder) -> Result<Option<u64>> {
        let [this, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let g = &mut self.gpu;
        match op {
            Operation::Residency if g.is(Device, this) => {
                return Ok(Some(if g.resident_batch(&cpu.fast, b as u32, c) {
                    0
                } else {
                    dxgi::INVALID_ARG
                }));
            }
            Operation::Address if g.is(Resource, this) => return Ok(Some(g.memory.address(this))),
            Operation::Address if g.is(Target, this) || g.surfaces.contains_key(&this) => {
                return Ok(Some(0));
            }
            Operation::Heap(gpu) if g.roots.heap_references(this).is_some() => {
                let Some(dst) = cpu.fast.write(b, 8) else {
                    return Ok(None);
                };
                let address = g.roots.heap_start(this, gpu)?;
                unsafe {
                    dst.cast::<u64>().write_unaligned(address);
                }
                return Ok(Some(b));
            }
            Operation::Descriptor(method) if g.is(Device, this) => {
                let target = match method {
                    "CreateUnorderedAccessView" => {
                        let Some(ptr) = cpu.gpr[4]
                            .checked_add(40)
                            .and_then(|sp| cpu.fast.read(sp, 8))
                        else {
                            return Ok(None);
                        };
                        unsafe { ptr.cast::<u64>().read_unaligned() }
                    }
                    "CreateShaderResourceView" => d,
                    _ => c,
                };
                let Some(dst) = cpu
                    .fast
                    .write(target, crate::win::DESCRIPTOR_BYTES12 as usize)
                else {
                    return Ok(None);
                };
                let (address, encoded) = g.encode_descriptor(&cpu.fast, cpu, method)?;
                if address != target {
                    return Err("D3D12 descriptor destination changed".into());
                }
                unsafe {
                    dst.copy_from_nonoverlapping(encoded.as_ptr(), encoded.len());
                }
            }
            Operation::RenderTarget
                if g.is(Device, this)
                    && (g.is(Target, b) || g.swap.index(b).is_some())
                    && g.texture.render_target =>
            {
                let Some(dst) = cpu.fast.write(d, 8) else {
                    return Ok(None);
                };
                if c != 0 {
                    let desc = words::<6>(&cpu.fast, c)?;
                    if (desc[0] != 0 && desc[0] != g.swap.format())
                        || !matches!(desc, [_, 4, 0, 0, ..] | [_, 5, 0, 0, 1 | u32::MAX, 0])
                    {
                        return Ok(None);
                    }
                }
                g.roots.rtv(d)?;
                unsafe {
                    dst.cast::<u64>().write_unaligned(b);
                }
            }
            Operation::Execute if g.is(Queue, this) && (1..=4096).contains(&(b as u32)) => {
                let n = b as u32 as usize;
                let Some(ptr) = cpu.fast.read(c, n * 8) else {
                    return Ok(None);
                };
                let kind = g.queues[&this].1[0];
                let mut lists = Vec::with_capacity(n);
                for i in 0..n {
                    // Validated the entire array before any submission.
                    let list = unsafe { ptr.cast::<u64>().add(i).read_unaligned() };
                    if g.lists.get(&list).is_none_or(|entry| entry.kind != kind) || r.open(list) {
                        return Ok(None);
                    }
                    lists.push(list);
                }
                let start = g.swap.meter.start();
                g.drain_closed()?;
                let mut commands = false;
                let mut rendering = false;
                for list in lists {
                    g.select_list(list);
                    let _item = g.direct_span(list);
                    let stats = self
                        .measured
                        .then(|| (Stamp::now(), g.commands.len(), g.draw_count()));
                    let submit = g.execute(&cpu.fast)?;
                    if n > 1 {
                        g.gather(submit, &mut commands, &mut rendering);
                    } else {
                        g.submit(submit, None)?;
                    }
                    if let Some((start, count, draws)) = stats {
                        self.events
                            .push(Event::Execute(start, Stamp::now(), count, draws));
                    }
                }
                if commands {
                    g.submit_group(rendering, None)?;
                }
                g.finish_lists(kind);
                g.swap.meter.charge(start);
            }
            Operation::Count if this != 0 && this == self.chain && b != 0 => {
                let Some(dst) = cpu.fast.write(b, 4) else {
                    return Ok(None);
                };
                unsafe {
                    dst.cast::<u32>().write_unaligned(g.swap.frames);
                }
            }
            Operation::Index if this != 0 && this == self.chain => {
                return Ok(Some(g.swap.index_now()));
            }
            Operation::Present | Operation::Present1 if this != 0 && this == self.chain => {
                if !g.swap.valid_present(b as u32, c as u32)
                    || matches!(op, Operation::Present1) && !present_parameters(&cpu.fast, d)
                {
                    return Ok(None);
                }
                if c as u32 == 1 {
                    return Ok(Some(0));
                }
                if g.state != PRESENT || !g.swap.queued() {
                    return Ok(None);
                }
                let start = self.measured.then(Stamp::now);
                dxgi::present::policy(g.raw, b as u32, c as u32);
                let pad = g.swap.publish(g.raw, &mut g.memory)?;
                g.swap.advance();
                g.scan |= g.swap.shown(g.swap.frames);
                g.queue.report_frame(g.swap.frames);
                let timing = start.map(|s| (s, Stamp::now(), g.swap.meter.sample(s, g.raw)));
                self.events.push(Event::Present(pad, timing));
            }
            Operation::QueueWait
                if g.is(Queue, this)
                    && g.fences.get(&b).is_some_and(|f| {
                        f.progress.allows_wait(c) || g.busy() && f.queued.is_some_and(|v| v >= c)
                    }) =>
            {
                // Every logical queue submits to the same ordered VkQueue.
                // Never advance CPU-visible completion or accept a future signal.
                delivery::event(Mark::WaitCovered, this, b, c);
                return Ok(Some(0));
            }
            Operation::Signal if g.is(Queue, this) && g.fences.contains_key(&b) => {
                delivery::event(Mark::DirectSignal, this, b, c);
                if !g.direct_signal(b, c)? {
                    g.fences.get_mut(&b).unwrap().reach(c);
                }
            }
            // Its events are set by the device, right after this.
            Operation::FenceSignal
                if directory::enabled()
                    && !g.removed
                    && g.independent_signal(this)
                    && g.fences[&this].idle() =>
            {
                g.fences.get_mut(&this).unwrap().reach(b);
                delivery::event(Mark::CpuSignal, 2, this, b);
            }
            Operation::PollAllocator if g.groups.prior.holds(this) => {
                g.retire_prior(false)?;
                if g.groups.prior.holds(this) {
                    return Ok(Some(0x80004005));
                }
                if g.pending_allocator == this {
                    g.complete(false)?;
                    if g.pending {
                        return Ok(Some(0x80004005));
                    }
                }
            }
            Operation::PollAllocator
                if g.pending_allocator == this || g.groups.uses_allocator(this) =>
            {
                g.complete(false)?;
                if g.pending {
                    return Ok(Some(0x80004005));
                }
            }
            Operation::Wait if c == 0 && g.fences.contains_key(&this) => {
                if g.fences[&this].progress.completed() < b && g.fences[&this].queued.is_some() {
                    g.wait_value(this, b)?;
                }
                if g.fences[&this].progress.completed() < b {
                    return Ok(None);
                }
            }
            Operation::Completed if g.fences.contains_key(&this) => {
                if g.fences[&this].queued.is_some() {
                    g.poll_fence(this)?;
                }
                return Ok(Some(g.fences[&this].progress.current()));
            }
            _ => return Ok(None),
        }
        Ok(Some(0))
    }
}

impl System {
    pub(crate) fn reclaim12(&mut self) -> Result<()> {
        self.reclaim_for("reclaim")
    }

    fn reclaim_for(&mut self, why: &str) -> Result<()> {
        if let Some(slot) = self.gpu12.active.take() {
            let owned = slot.lock().take().ok_or("missing D3D12 device")?;
            slot.operation(why, &owned.gpu);
            self.restore12(owned, slot);
        }
        self.hear12()
    }

    /// Fails a call that the device already failed for the same thread.
    pub(in crate::win) fn refused12(&mut self, cpu: &Cpu, image: &Image) -> Result<()> {
        if self.dxgi.refused.is_empty() {
            return Ok(());
        }
        match self.dxgi.refused.remove(&image.tid) {
            Some((args, cause)) if args == arguments(cpu) => Err(cause),
            _ => Ok(()),
        }
    }

    pub(in crate::win) fn try_reclaim12(&mut self, name: &str) -> Result<Option<dxgi::jobs::Job>> {
        let Some(active) = &self.gpu12.active else {
            if let Some(home) = &self.gpu12.home {
                home.operation(name, &self.gpu12);
            }
            return Ok(None);
        };
        let caller = asks::Caller::new(name);
        let Some(mut locked) = active.grab() else {
            let why = queue::producer::owners().then(|| name.to_owned());
            let active = active.clone();
            return Ok(Some(dxgi::jobs::Job::apart(move || {
                // The queue may not take it back before the world lock is here.
                let reserved = active.queued().then(|| active.reserve());
                drop(active.lock());
                move |sys: &mut System| {
                    let result = match reserved {
                        Some(_) => sys
                            .reclaim_for(why.as_deref().unwrap_or("reclaim"))
                            .map(|()| caller.took()),
                        None => Ok(()),
                    };
                    drop(reserved);
                    result
                }
            })));
        };
        let owned = locked.take().ok_or("missing D3D12 device")?;
        active.operation(name, &owned.gpu);
        drop(locked);
        let slot = self.gpu12.active.take().unwrap();
        self.restore12(owned, slot);
        caller.took();
        self.hear12().map(|()| None)
    }

    fn restore12(&mut self, owned: Owned, slot: Shared) {
        self.gpu12 = *owned.gpu;
        self.gpu12.home = slot.queued().then_some(slot);
        self.gpu12.failure = owned.error;
        self.apply_events12(owned.events);
    }

    pub(super) fn apply_events12(&mut self, events: Vec<Event>) {
        if events.is_empty() {
            return;
        }
        let mut presented = 0;
        for event in events {
            match event {
                Event::Execute(start, end, count, draws) => {
                    if let Some(load) = &mut self.load {
                        load.frame12.execute_at(start, end, count, draws);
                    }
                }
                Event::Present(pad, timing) => {
                    presented += 1;
                    if let (Some(load), Some((start, end, sample))) = (&mut self.load, timing) {
                        if let Some(sample) = sample {
                            sample.report(&mut load.frame12);
                        }
                        let elapsed = load.frame12.publish_at(start, end);
                        load.present12(elapsed);
                    }
                    self.present_feedback12(pad);
                }
            }
        }
        if let Some(load) = &mut self.load {
            load.world.present_batch(12, presented);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_residency_checks_each_object_without_reclaiming_the_device() -> Result<()> {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let g = &mut sys.gpu12;
        g.submitter = Some(image.tid);
        g.objects[Device as usize] = Object {
            address: 7,
            refs: 1,
        };
        g.objects[Target as usize] = Object {
            address: 8,
            refs: 1,
        };
        g.queues.insert(
            3,
            (
                Object {
                    address: 3,
                    refs: 1,
                },
                [0; 4],
            ),
        );
        let mut cpu = Cpu::default();
        let mut threads = crate::vm::fast::Threads::default();
        threads.prepare(&mut cpu, &mut sys, &mut image);
        let p = image.stack - 32;
        image.put64(p, 8)?;
        image.put64(p + 8, 0)?;
        for name in ["d3d12.dll!MakeResident", "d3d12.dll!Evict"] {
            let call = crate::vm::fast::resolve(name).unwrap();
            for (count, status) in [(0, 0), (1, 0), (2, dxgi::INVALID_ARG)] {
                [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]] = [7, count, p];
                assert_eq!(call(&mut cpu), 0);
                assert_eq!(cpu.gpr[0], status);
            }
            cpu.gpr[1] = 99;
            assert_eq!(call(&mut cpu), 1);
        }
        assert!(sys.gpu12.active.is_some());
        sys.reclaim12()
    }

    #[test]
    fn native_queue_wait_requires_a_known_ordered_signal() -> Result<()> {
        let image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let g = &mut sys.gpu12;
        g.submitter = Some(image.tid);
        g.queues.insert(
            3,
            (
                Object {
                    address: 3,
                    refs: 1,
                },
                [0; 4],
            ),
        );
        g.fences.insert(
            5,
            Timeline {
                flags: 0,
                refs: 1,
                queued: Some(11),
                progress: directory::Progress::at(7),
                events: vec![],
            },
        );
        g.pending = true;
        let mut flight = Flight::default();
        let mut r = Recorder::default();
        flight.prepare(&mut r, &mut sys, &image);
        let mut cpu = Cpu::default();
        for (queue, fence, value, accepted) in [
            (3, 5, 7, true),
            (3, 5, 11, true),
            (3, 5, 12, false),
            (3, 9, 0, false),
            (9, 5, 7, false),
        ] {
            [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]] = [queue, fence, value];
            cpu.gpr[0] = 88;
            assert_eq!(
                flight.call(&mut cpu, Operation::QueueWait, &r).is_some(),
                accepted
            );
            assert_eq!(cpu.gpr[0], if accepted { 0 } else { 88 });
        }
        flight.finish(&mut sys, 0)?;
        assert_eq!(sys.gpu12.fences[&5].progress.completed(), 7);
        assert_eq!(sys.gpu12.fences[&5].queued, Some(11));
        Ok(())
    }

    #[test]
    fn native_execute_validates_before_consuming_and_returns_device_once() -> Result<()> {
        let image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let g = &mut sys.gpu12;
        g.submitter = Some(image.tid);
        g.queues.insert(
            3,
            (
                Object {
                    address: 3,
                    refs: 1,
                },
                [0; 4],
            ),
        );
        g.allocators.insert(
            5,
            Pool {
                refs: 1,
                ..Default::default()
            },
        );
        g.lists.insert(7, CommandList::default());
        g.announce();
        let mut flight = Flight::default();
        let mut r = Recorder::default();
        flight.prepare(&mut r, &mut sys, &image);
        assert!(sys.gpu12.active.is_some());
        r.reset_allocator(5).unwrap();
        r.reset(7, 5, 0).unwrap();
        r.close(7).unwrap();
        let mut cpu = Cpu::default();
        let mut handles = [7u64, 99];
        cpu.fast.base = 4096;
        cpu.fast.mem = handles.as_mut_ptr() as usize;
        cpu.fast.len = std::mem::size_of_val(&handles);
        [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]] = [3, 2, 4097];
        cpu.gpr[0] = 88;
        assert!(flight.call(&mut cpu, Operation::Execute, &r).is_none());
        cpu.gpr[8] = 4096;
        assert!(flight.call(&mut cpu, Operation::Execute, &r).is_none());
        assert_eq!(cpu.gpr[0], 88);
        cpu.gpr[2] = 1;
        assert!(flight.call(&mut cpu, Operation::Execute, &r).is_some());
        assert_eq!(cpu.gpr[0], 0);
        let active = sys.gpu12.active.clone().unwrap();
        let running = active.lock();
        let wait = sys.try_reclaim12("")?.unwrap();
        drop(running);
        assert!(!wait.run().finish(&mut sys)?);
        assert!(sys.try_reclaim12("")?.is_none());
        assert!(flight.call(&mut cpu, Operation::Execute, &r).is_none());
        flight.finish(&mut sys, 0)?;
        assert_eq!(sys.gpu12.current, 7);
        assert_eq!(sys.gpu12.allocators[&5].writer, 0);
        assert_eq!(sys.gpu12.allocators[&5].generation, 1);
        assert!(!sys.gpu12.recording);
        Ok(())
    }
}
