mod fair;
use fair::Fair;
#[cfg(test)]
mod tests;
use super::*;
use crate::native::Invocation;
use crate::vm::gate::Gate;
use crate::win::files::{READERS, Reads};
use crate::win::sync::Parker;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicPtr, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::thread::{self, Scope};
use std::time::{Duration, Instant};

pub(in crate::vm) enum Boundary {
    Done(u64),
    Schedule,
    Jit,
    Tier2(crate::jit2::flow::Flight),
    Host(HostJob),
}

#[derive(Default)]
struct Host {
    parker: Arc<Parker>,
    admission: Arc<Parker>,
    #[cfg(target_os = "android")]
    policy: Option<crate::native::affinity::Policy>,
    // Non-null from publication under the world lock until the native return.
    running: AtomicPtr<AtomicU32>,
    // Held across native execution so a slow join can wait on its actual owner.
    #[cfg(target_os = "macos")]
    flight: std::sync::Mutex<()>,
    next: AtomicU64,
    // Hosts in native code, shared by every host of the scheduler.
    natives: Arc<AtomicUsize>,
    index: sync::Index,
}

impl Host {
    /// Returns how many hosts run native code, this one included.
    fn publish(&self, interrupt: *mut AtomicU32) -> usize {
        self.running.store(interrupt, Ordering::Release);
        self.natives.fetch_add(1, Ordering::Relaxed) + 1
    }

    fn retire(&self) {
        let previous = self.running.swap(std::ptr::null_mut(), Ordering::Release);
        if !previous.is_null() {
            self.natives.fetch_sub(1, Ordering::Relaxed);
        }
    }

    fn interrupt(&self) {
        let word = self.running.load(Ordering::Acquire);
        if !word.is_null() {
            // The world lock prevents retirement or replacement of this CPU.
            sync::atomic::interrupt(unsafe { &*word });
        }
    }

    #[cfg(target_os = "macos")]
    fn flight(&self) -> std::sync::MutexGuard<'_, ()> {
        self.flight.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// For a thread that was told to leave a moment ago.
    fn join_jit(&self, told: Instant) {
        while !self.running.load(Ordering::Acquire).is_null() {
            // One that slept needs some 10 us to start and leaves at once. On a
            // busy machine a turn given up here comes back after milliseconds,
            // and the world waits meanwhile.
            if told.elapsed() < PATIENCE {
                (0..16).for_each(|_| std::hint::spin_loop());
            } else {
                // A yield on macOS can leave both threads runnable but off CPU.
                // Always recheck running, including if the worker unwound.
                #[cfg(target_os = "macos")]
                drop(self.flight());
                #[cfg(not(target_os = "macos"))]
                thread::yield_now();
            }
        }
    }
}

const PATIENCE: Duration = Duration::from_micros(50);

type Hosts = BTreeMap<u32, Arc<Host>>;

fn stop(hosts: &Hosts) {
    let _trace = crate::recorder::span(60, 0, "");
    crate::timeline::note("stop", 0, 0);
    for host in hosts.values() {
        host.interrupt();
    }
    // Never wait for the owner to reacquire the world lock. It publishes
    // its exit (and the new PC) directly after leaving native code.
    let told = Instant::now();
    for host in hosts.values() {
        host.join_jit(told);
    }
}

#[derive(Default)]
pub(super) struct Parallel {
    pub(super) disabled: bool,
    // Even a program with one thread runs as if it had several, for tests.
    pub(super) forced: bool,
    hosts: Rc<RefCell<Hosts>>,
    gate: Arc<Gate>,
    peak: usize,
    natives: Arc<AtomicUsize>,
    invocations: u64,
}

impl Parallel {
    pub(super) fn new() -> Self {
        Self {
            disabled: std::env::var_os("BLACK_PARALLEL").is_some_and(|v| v == "0"),
            forced: std::env::var_os("BLACK_PARALLEL").is_some_and(|v| v == "2"),
            ..Self::default()
        }
    }

    // Finite sleeps can still make progress. An indefinite sleep removes
    // one participant, just like parking inside a native wait. If the last
    // active worker leaves here, move any blocked native waits back to the
    // scheduler for its normal idle and external-event checks.
    fn inactive(&self, active: &AtomicUsize) {
        if active.fetch_sub(1, Ordering::AcqRel) == 1 {
            for worker in self.hosts.borrow().values() {
                worker.interrupt();
            }
        }
    }

    pub(super) fn stop(&self) {
        stop(&self.hosts.borrow());
        self.gate.close();
    }

    /// Ends what `stop` began for the readers that are not guest threads.
    fn resume(&self, image: &Image) {
        self.gate.open(|| fast::Context::view(image));
    }

    pub(super) fn wake_thread(&self, tid: u32) {
        if let Some(host) = self.hosts.borrow().get(&tid) {
            host.parker.notify();
        }
    }

    pub(super) fn retire(&self, tid: u32) {
        if let Some(host) = self.hosts.borrow_mut().remove(&tid) {
            host.parker.notify();
        }
    }

    /// Ends a thread together with what it had asked for.
    pub(super) fn terminate(&self, tid: u32) {
        self.retire(tid);
        self.gate.evict();
    }
}

impl Vm<'_> {
    pub(in crate::vm) fn wait_service(&self) -> bool {
        self.services().contains(&true)
    }

    /// What threads must return to the dispatcher for now and then: some armed
    /// pool waits, sound without a server, streams with events.
    fn services(&self) -> [bool; 3] {
        [
            self.scheduler.pools.polled(),
            self.scheduler.server == 0 && self.sys.wave_playing(),
            self.sys.audio_active(),
        ]
    }

    pub(crate) fn disable_parallel(&mut self) {
        self.scheduler.parallel.disabled = true;
    }

    /// Whether the main program should start on pthreads at once.
    pub(crate) fn starts_parallel(&self) -> bool {
        let parallel = &self.scheduler.parallel;
        parallel.forced && !parallel.disabled && !self.scheduler.concurrent && self.depth == 0
    }

    pub(crate) fn report_parallel(&self) {
        let p = &self.scheduler.parallel;
        if p.invocations != 0 {
            println!(
                "parallel_invocations={} parallel_peak={}",
                p.invocations, p.peak
            );
        }
    }

    pub(crate) fn jit_stopper(&self) -> Rc<dyn Fn()> {
        let hosts = self.scheduler.parallel.hosts.clone();
        let gate = self.scheduler.parallel.gate.clone();
        Rc::new(move || {
            stop(&hosts.borrow());
            gate.close();
        })
    }

    /// For a job that uses the memory of the program without the world lock, which
    /// the caller still holds.
    pub(in crate::vm) fn memory_gate(&self) -> &Arc<Gate> {
        let gate = &self.scheduler.parallel.gate;
        // Otherwise it opens, with this view, when the world lock is released.
        if !gate.closing() {
            gate.show(fast::Context::view(&self.image));
        }
        gate
    }

    pub(crate) fn stop_jit(&mut self) {
        if self.scheduler.concurrent {
            self.scheduler.parallel.stop();
        }
    }

    pub(crate) fn retire_thread_links(&mut self) {
        for ctx in &mut self.scheduler.queue {
            if let Some(table) = &mut ctx.table {
                table.retire(&self.image);
            }
        }
        self.scheduler.pools.retire_links(&self.image);
    }

    pub(super) fn stop_thread(&mut self, index: usize) -> Result<()> {
        let ctx = &mut self.scheduler.queue[index];
        if let Some((budget, steps)) = ctx.flight.take() {
            let hosts = self.scheduler.parallel.hosts.borrow();
            let host = &hosts[&ctx.tid];
            host.interrupt();
            host.join_jit(Instant::now());
            let next = host.next.load(Ordering::Relaxed);
            if let Some(flow) = &mut ctx.tier2 {
                // Optimized traces hand their last dispatch slot back.
                let expired = ctx.cpu.remaining <= 1 && ctx.cpu.trap == 0;
                crate::vm::transitions::stop(ctx.ip, next, &ctx.cpu);
                if flow.active() {
                    flow.complete(ctx.tid, &mut ctx.cpu, next);
                } else if ctx.cpu.jit.calls != 0 && !crate::jit2::parallel() {
                    flow.native_successor(ctx.ip);
                    flow.native_successor(next);
                } else if !flow.native_import(ctx.ip) {
                    let runs = budget - ctx.cpu.remaining;
                    let executed = ctx.cpu.steps - steps;
                    flow.fallback(ctx.ip, next, &mut ctx.cpu, executed, runs);
                }
                if crate::jit2::parallel() {
                    let jit = &ctx.cpu.jit;
                    flow.lane_stop(expired.then_some(next), &jit.cold, jit.crossings);
                }
            }
            ctx.ip = next;
            self.blocks += budget - ctx.cpu.remaining;
            self.steps += ctx.cpu.steps - steps;
            #[cfg(any(target_os = "android", black_mac_vulkan, test))]
            self.samples
                .collect(self.blocks, ctx.tid, &mut ctx.cpu.sampled);
            ctx.cpu.interrupt.store(0, Ordering::Relaxed);
            // Publish also on suspension or termination, before another
            // guest can reuse the backing. The owner will train on resume.
            self.calls += std::mem::take(&mut ctx.cpu.jit.calls);
            Self::drain_imports(&mut ctx.cpu, &mut self.sys)?;
            drop(hosts);
            if let Some(mut worker) = ctx.publisher.take() {
                worker.finish(self);
                self.scheduler.queue[index].publisher = Some(worker);
            }
        }
        Ok(())
    }

    // Swap ownership of the two large allocations. No registers, guard
    // windows or link entries are copied on entry to the Rust dispatcher.
    fn exchange(&mut self, ctx: &mut Context) {
        use std::mem::swap;
        if ctx.table.is_none() {
            ctx.tier2 = crate::jit2::flow::Flow::configured();
        }
        swap(&mut self.tier2, &mut ctx.tier2);
        swap(&mut self.cpu, &mut ctx.cpu);
        swap(&mut self.table, ctx.table.get_or_insert_with(Dispatch::new));
        swap(&mut self.ip, &mut ctx.ip);
        swap(&mut self.depth, &mut ctx.depth);
        swap(&mut self.image.tid, &mut ctx.tid);
        swap(&mut self.image.teb, &mut ctx.teb);
        swap(&mut self.sys.apartment, &mut ctx.apartment);
    }

    fn refresh_thread(&mut self) {
        self.table.sync(&self.image);
        self.cpu.processor = u64::from(self.sys.sync.current_processor(self.image.tid));
        self.cpu.steps = self.steps;
    }

    pub(in crate::vm) fn dispatch_threads(&mut self) -> Result<u64> {
        self.image.mem.on_code_write = Some(self.jit_stopper());
        self.scheduler.parallel.gate.begin();
        #[cfg(any(target_os = "android", black_mac_vulkan))]
        self.sys.parallel_graphics(&self.scheduler.parallel.gate);
        self.sys.forward_audio();
        self.share_translations();
        self.scheduler.concurrent = true;
        self.fast.attach_heap(&mut self.sys, &mut self.image);
        self.scheduler.launch = true;
        let main = self.image.tid;
        let owner = Arc::new(Host {
            #[cfg(target_os = "android")]
            policy: crate::native::affinity::Policy::current(),
            natives: self.scheduler.parallel.natives.clone(),
            index: self.sys.sync.index.clone(),
            ..Host::default()
        });
        self.scheduler
            .parallel
            .hosts
            .borrow_mut()
            .insert(main, owner.clone());
        let stats = self.sys.load.as_ref().is_some_and(|load| load.turns);
        let active = self.sys.sync.active.clone();
        active.store(1, Ordering::Release);
        let state = Fair::new(World {
            servicing: self.wait_service(),
            checkpoint: if self.sys.is_child() {
                self.blocks.saturating_add(SLICE)
            } else {
                u64::MAX
            },
            idle_since: None,
            vm: self,
            slot: Some(Box::new(Context {
                table: Some(Dispatch::new()),
                ..Default::default()
            })),
            result: None,
            last: main,
        });
        thread::scope(|scope| {
            run(scope, &state, main, owner, Resume::Initial, stats, active);
        });
        let mut world = state.into_inner();
        let vm = world.vm;
        let stopped = (0..vm.scheduler.queue.len()).try_for_each(|i| vm.stop_thread(i));
        if world.slot.is_none()
            && let Some(mut ctx) = vm.scheduler.queue.pop_front()
        {
            // A host thread creation failure can occur after detaching the
            // current context, before the first guest instruction.
            vm.exchange(&mut ctx);
        }
        vm.scheduler.parallel.hosts.borrow_mut().clear();
        vm.image.mem.on_code_write = None;
        if let Some(load) = &mut vm.sys.load {
            load.world.report();
        }
        vm.scheduler.concurrent = false;
        vm.cpu.concurrent = 0;
        vm.cpu.steps = vm.steps;
        if !vm.scheduler.queue.is_empty() {
            vm.scheduler.until = vm.blocks;
        }
        #[cfg(any(target_os = "android", black_mac_vulkan))]
        let stopped = stopped.and(vm.sys.finish_graphics(&vm.image));
        // How the program ended matters more than what failed after that.
        let result = world.result.take().ok_or("no runnable guest thread")?;
        result.and_then(|status| stopped.map(|()| status))
    }
}

struct World<'vm, 'img> {
    vm: &'vm mut Vm<'img>,
    slot: Option<Box<Context>>,
    result: Option<Result<u64>>,
    last: u32,
    checkpoint: u64,
    idle_since: Option<Instant>,
    servicing: bool,
}

// The scoped pthreads cannot outlive the caller's exclusive loan. All Rust
// state, including Rc and RefCell owners, stays behind this one mutex. Only
// a Send job, Parker, or a pinned raw native call leaves the lock.
unsafe impl Send for World<'_, '_> {}

enum NativeCall {
    Baseline(Invocation),
    #[cfg(any(target_os = "android", black_mac_vulkan, test))]
    Sampled(Invocation, u64, u64),
    Tier2(crate::jit2::flow::Flight),
}

impl NativeCall {
    fn interrupt(&self) -> *mut AtomicU32 {
        match self {
            Self::Baseline(c) => c.interrupt(),
            #[cfg(any(target_os = "android", black_mac_vulkan, test))]
            Self::Sampled(c, ..) => c.interrupt(),
            Self::Tier2(c) => c.interrupt(),
        }
    }
    unsafe fn run(self) -> u64 {
        unsafe {
            match self {
                Self::Baseline(c) => c.run(),
                #[cfg(any(target_os = "android", black_mac_vulkan, test))]
                Self::Sampled(c, first, mut seed) => {
                    c.sample(first, || profile::pc::Samples::interval(&mut seed))
                }
                Self::Tier2(c) => c.run(),
            }
        }
    }
}

enum Outside {
    Jit(NativeCall, Option<translation::Source>),
    Host(HostJob),
    Park(Option<Instant>, &'static str),
    Yield,
    Retire,
}

enum Resume {
    Initial,
    Jit(bool),
    Host(HostCompletion),
    Wake,
}

// Per-pthread wall time. The owner alone updates it, including outside
// the mutex. Keep scheduling delays separate from guest CPU time.
struct WorkerTimes {
    start: Instant,
    last: Instant,
    wait: Duration,
    held: Duration,
    jit: Duration,
    host: Duration,
    park: Duration,
    blocks: u64,
    acquisitions: u64,
}

impl WorkerTimes {
    fn new() -> Self {
        let start = Instant::now();
        Self {
            start,
            last: start,
            wait: Duration::ZERO,
            held: Duration::ZERO,
            jit: Duration::ZERO,
            host: Duration::ZERO,
            park: Duration::ZERO,
            blocks: 0,
            acquisitions: 0,
        }
    }

    fn request(&mut self, resume: &Resume) {
        let now = Instant::now();
        let elapsed = now - self.last;
        match resume {
            Resume::Jit(_) => self.jit += elapsed,
            Resume::Host(_) => self.host += elapsed,
            Resume::Wake => self.park += elapsed,
            Resume::Initial => {}
        }
        self.last = now;
    }

    fn release(&mut self, at: Instant, tid: u32, blocks: u64, vm: &Vm) {
        self.acquisitions += 1;
        self.blocks += blocks;
        self.wait += at - self.last;
        let now = Instant::now();
        self.held += now - at;
        self.last = now;
        let elapsed = now - self.start;
        if elapsed >= Duration::from_secs(5) {
            eprintln!(
                "compat worker tid={tid} wall_us={} wait_us={} held_us={} jit_us={} host_us={} park_us={} blocks={} acquisitions={}",
                elapsed.as_micros(),
                self.wait.as_micros(),
                self.held.as_micros(),
                self.jit.as_micros(),
                self.host.as_micros(),
                self.park.as_micros(),
                self.blocks,
                self.acquisitions
            );
            // The owner has not started its next flight. Other threads can
            // only be inspected while parked with no outstanding flight.
            if tid == 1 {
                let armed = vm.scheduler.pools.armed.values();
                eprintln!(
                    "compat services now={:?} pool={}",
                    vm.services().map(u8::from),
                    armed
                        .map(|w| format!("{}/{}", w.diagnostic(), w.deadline().is_some()))
                        .collect::<Vec<_>>()
                        .join(",")
                );
            }
            for ctx in &vm.scheduler.queue {
                if ctx.tid != tid && !(tid == 1 && ctx.flight.is_none() && ctx.wait.is_some()) {
                    continue;
                }
                let site = |ip| {
                    vm.sys
                        .module_site(&vm.image, ip)
                        .map_or_else(|| format!("{ip:#x}"), |s| s.0)
                };
                let stack: Vec<_> = (0..96)
                    .filter_map(|i| vm.image.read64(ctx.cpu.gpr[4].checked_add(8 * i)?).ok())
                    .filter(|&ip| vm.image.code(ip).is_ok())
                    .take(8)
                    .map(site)
                    .collect();
                let wait = ctx
                    .wait
                    .as_ref()
                    .map_or_else(|| "none".into(), Wait::diagnostic);
                eprintln!(
                    "guest stack tid={} ip={} wait={wait} candidates={}",
                    ctx.tid,
                    site(ctx.ip),
                    stack.join(",")
                );
            }
            *self = Self::new();
        }
    }
}

fn run<'scope, 'env>(
    scope: &'scope Scope<'scope, 'env>,
    state: &'scope Fair<World<'_, '_>>,
    tid: u32,
    host: Arc<Host>,
    mut resume: Resume,
    stats: bool,
    active: Arc<AtomicUsize>,
) {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<()> {
        crate::native::faults::set_guest_tid(tid);
        #[cfg(target_os = "android")]
        let mut worker = if matches!(resume, Resume::Initial) {
            None
        } else {
            host.policy.and_then(crate::native::affinity::Worker::new)
        };
        let mut times = stats.then(WorkerTimes::new);
        loop {
            #[cfg(target_os = "android")]
            if let Some(worker) = &mut worker {
                worker.sample(matches!(resume, Resume::Wake));
            }
            if let Some(w) = &mut times {
                w.request(&resume);
            }
            #[cfg(target_os = "macos")]
            let native;
            let outside = {
                let requested = times.as_ref().map(|t| t.last);
                let wait = crate::recorder::outer(61, tid.into(), "");
                let mut world = state.lock(&host.admission);
                drop(wait);
                let acquired = requested.map(|at| {
                    let origin = match resume {
                        Resume::Initial => "start",
                        Resume::Wake => "wake",
                        Resume::Host(_) => "host",
                        Resume::Jit(_) => "jit",
                    };
                    world
                        .vm
                        .sys
                        .load
                        .as_mut()
                        .unwrap()
                        .world
                        .acquire(tid, at, origin)
                });
                if world.result.is_some() {
                    if let Some(at) = acquired {
                        world.vm.sys.load.as_mut().unwrap().world.release(at);
                    }
                    return Ok(());
                }
                // Preserve a completed native or I/O result across suspension.
                if world.suspended(tid) {
                    world.vm.scheduler.parallel.inactive(&active);
                    if let Some(at) = acquired {
                        world.vm.sys.load.as_mut().unwrap().world.release(at);
                    }
                    drop(world);
                    let suspended = crate::recorder::outer(68, tid.into(), "");
                    host.parker.park(None);
                    drop(suspended);
                    active.fetch_add(1, Ordering::AcqRel);
                    continue;
                }
                let before = world.vm.blocks;
                // A native flight can already contain a timestamped Present.
                // Charge it after the frame boundary has been consumed below.
                #[cfg(any(target_os = "android", black_mac_vulkan, test))]
                if !matches!(resume, Resume::Jit(_))
                    && let Some(load) = &mut world.vm.sys.load
                {
                    load.worker_cpu(tid);
                }
                let nest = Nest {
                    scope,
                    state,
                    turn: &raw mut world,
                    tid,
                    host: &host,
                    active: &active,
                    stats,
                };
                world.vm.scheduler.nest = Some(nest.erase());
                let _step = crate::recorder::outer(62, tid.into(), "");
                let step = world.step(tid, resume, &host);
                world.vm.scheduler.nest = None;
                let action = match step {
                    Ok(action) => action,
                    Err(e) => {
                        if let Some(at) = acquired {
                            world.vm.sys.load.as_mut().unwrap().world.release(at);
                        }
                        world.finish(Err(e));
                        return Ok(());
                    }
                };
                launch(scope, state, &mut world, &host, stats, &active)?;
                if matches!(action, Outside::Park(None, _) | Outside::Retire) {
                    world.vm.scheduler.parallel.inactive(&active);
                }
                world.service(tid);
                world.leave();
                if let Some(at) = acquired {
                    world.vm.sys.load.as_mut().unwrap().world.release(at);
                    times.as_mut().unwrap().release(
                        at,
                        tid,
                        world.vm.blocks.saturating_sub(before),
                        world.vm,
                    );
                }
                // Acquire before another thread can see the published invocation.
                #[cfg(target_os = "macos")]
                {
                    native = matches!(action, Outside::Jit(..)).then(|| host.flight());
                }
                action
            };
            host.index.help();
            resume = match outside {
                Outside::Jit(call, mut source) => {
                    // The context stays queued and its CPU/table are exclusively
                    // ours until the release store. Code and arena are pinned.
                    let flight = crate::recorder::translation(tid.into());
                    let tier2 = matches!(call, NativeCall::Tier2(_));
                    let next = unsafe {
                        match (call, source.as_mut()) {
                            (NativeCall::Baseline(invocation), Some(source)) => {
                                invocation.run_with(|ip| source.lookup(ip))
                            }
                            #[cfg(any(target_os = "android", black_mac_vulkan, test))]
                            (NativeCall::Sampled(c, first, mut seed), Some(source)) => c
                                .sample_with(
                                    first,
                                    || profile::pc::Samples::interval(&mut seed),
                                    |ip| source.lookup(ip),
                                ),
                            (call, _) => call.run(),
                        }
                    };
                    host.next.store(next, Ordering::Relaxed);
                    host.retire();
                    #[cfg(target_os = "macos")]
                    drop(native);
                    drop(flight);
                    // The world may be busy, or this thread done.
                    host.index.help();
                    Resume::Jit(tier2)
                }
                Outside::Host(job) => {
                    let _job = crate::recorder::outer(64, tid.into(), "");
                    Resume::Host(job())
                }
                Outside::Park(deadline, reason) => {
                    crate::timeline::note("park", 0, 0);
                    let parked = crate::recorder::outer(65, tid.into(), reason);
                    host.parker.park(deadline);
                    drop(parked);
                    crate::timeline::note("unpark", 0, 0);
                    if deadline.is_none() {
                        active.fetch_add(1, Ordering::AcqRel);
                    }
                    Resume::Wake
                }
                Outside::Yield => {
                    unsafe { libc::sched_yield() };
                    Resume::Wake
                }
                Outside::Retire => return Ok(()),
            };
        }
    }));
    crate::recorder::brief::finish(tid.into());
    host.retire();
    if let Some(error) = failure(result, || format!("guest pthread {tid}")) {
        state.lock(&host.admission).finish(Err(error));
    }
}

fn failure(result: thread::Result<Result<()>>, who: impl FnOnce() -> String) -> Option<String> {
    match result {
        Ok(Ok(())) => None,
        Ok(Err(e)) => Some(e),
        Err(_) => Some(format!("{} panicked", who())),
    }
}

/// Carries out reads of the program and delivers them too. That way a read that
/// ends wakes the thread that waited for it and no other.
fn serve_reads(state: &Fair<World<'_, '_>>, reads: &Reads, stats: bool) {
    let admission = Arc::<Parker>::default();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<()> {
        #[cfg(target_os = "android")]
        let mut place = crate::native::affinity::Helper::new();
        while reads.work() {
            #[cfg(target_os = "android")]
            place.sample();
            let requested = stats.then(Instant::now);
            let mut world = state.lock(&admission);
            if world.result.is_some() {
                break;
            }
            let acquired = requested.map(|at| {
                let load = world.vm.sys.load.as_mut().unwrap();
                load.world.acquire(0, at, "read")
            });
            let woken = world.deliver()?;
            world.leave();
            if let Some(at) = acquired {
                world.vm.sys.load.as_mut().unwrap().world.release(at);
            }
            // They need the lock as soon as they wake up.
            drop(world);
            for parker in woken {
                parker.notify();
            }
        }
        Ok(())
    }));
    if let Some(error) = failure(result, || "file thread".into()) {
        state.lock(&admission).finish(Err(error));
    }
}

/// Starts a host thread for every guest thread that has none, and those that read
/// files once the program needs them.
fn launch<'scope, 'env>(
    scope: &'scope Scope<'scope, 'env>,
    state: &'scope Fair<World<'_, '_>>,
    world: &mut World<'_, '_>,
    host: &Host,
    stats: bool,
    active: &Arc<AtomicUsize>,
) -> Result<()> {
    if world.result.is_some() {
        return Ok(());
    }
    if let Some(reads) = world.vm.sys.unserved_reads() {
        for i in 0..*READERS {
            let reads = reads.clone();
            let started = thread::Builder::new()
                .name(format!("black-io-{i}"))
                .stack_size(8 << 20)
                .spawn_scoped(scope, move || serve_reads(state, &reads, stats));
            // One is enough to go on.
            if let (0, Err(e)) = (i, started) {
                return Err(format!("file thread: {e}"));
            }
        }
    }
    if !std::mem::take(&mut world.vm.scheduler.launch) {
        return Ok(());
    }
    #[cfg(not(target_os = "android"))]
    let _ = host;
    let natives = &world.vm.scheduler.parallel.natives;
    let mut hosts = world.vm.scheduler.parallel.hosts.borrow_mut();
    for ctx in &world.vm.scheduler.queue {
        if let std::collections::btree_map::Entry::Vacant(entry) = hosts.entry(ctx.tid) {
            let child = Arc::new(Host {
                #[cfg(target_os = "android")]
                policy: host.policy,
                natives: natives.clone(),
                index: world.vm.sys.sync.index.clone(),
                ..Host::default()
            });
            let id = ctx.tid;
            entry.insert(child.clone());
            let active = active.clone();
            active.fetch_add(1, Ordering::AcqRel);
            thread::Builder::new()
                .name(format!("black-{id}"))
                .stack_size(8 << 20)
                .spawn_scoped(scope, move || {
                    run(scope, state, id, child, Resume::Wake, stats, active)
                })
                .map_err(|e| format!("guest pthread {id}: {e}"))?;
        }
    }
    Ok(())
}

// A callback that Black calls on behalf of the guest runs deeper in the host
// stack of its thread, with the world lock held. When it blocks, this gives the
// lock up in place, so that other threads can run and wake it.
struct Nest<'a, 'scope, 'env, 'vm, 'img> {
    scope: &'scope Scope<'scope, 'env>,
    state: &'scope Fair<World<'vm, 'img>>,
    turn: *mut fair::Turn<'scope, World<'vm, 'img>>,
    tid: u32,
    host: &'a Arc<Host>,
    active: &'a Arc<AtomicUsize>,
    stats: bool,
}

/// Valid only while its owner is inside `World::step`.
#[derive(Clone, Copy)]
pub(super) struct Nested {
    nest: *const (),
    block: unsafe fn(*const (), *mut (), Rotation) -> Result<()>,
}

impl Nested {
    /// The caller passes its own machine, which other threads use meanwhile.
    pub(super) fn block(self, vm: &mut Vm, rotation: Rotation) -> Result<()> {
        unsafe { (self.block)(self.nest, (&raw mut *vm).cast(), rotation) }
    }
}

impl Nest<'_, '_, '_, '_, '_> {
    fn erase(&self) -> Nested {
        Nested {
            nest: (&raw const *self).cast(),
            block: block_nested,
        }
    }
}

unsafe fn block_nested(nest: *const (), _vm: *mut (), mut rotation: Rotation) -> Result<()> {
    let n = unsafe { &*nest.cast::<Nest>() };
    loop {
        let world: &mut World = unsafe { &mut *n.turn };
        let Some(action) = world.schedule(rotation, n.host)? else {
            return Ok(());
        };
        launch(n.scope, n.state, world, n.host, n.stats, n.active)?;
        let (deadline, reason) = match action {
            Outside::Park(deadline, reason) => (Some(deadline), reason),
            _ => (None, ""),
        };
        if deadline == Some(None) {
            world.vm.scheduler.parallel.inactive(n.active);
        }
        world.service(n.tid);
        world.leave();
        unsafe { n.turn.drop_in_place() };
        n.host.index.help();
        match deadline {
            Some(deadline) => {
                let parked = crate::recorder::span(65, n.tid.into(), reason);
                n.host.parker.park(deadline);
                drop(parked);
                if deadline.is_none() {
                    n.active.fetch_add(1, Ordering::AcqRel);
                }
            }
            None => _ = unsafe { libc::sched_yield() },
        }
        let world: &mut World = loop {
            let wait = crate::recorder::span(61, n.tid.into(), "");
            unsafe { n.turn.write(n.state.lock(&n.host.admission)) };
            drop(wait);
            let world: &mut World = unsafe { &mut *n.turn };
            if world.result.is_some() || !world.suspended(n.tid) {
                break world;
            }
            world.vm.scheduler.parallel.inactive(n.active);
            unsafe { n.turn.drop_in_place() };
            let suspended = crate::recorder::span(68, n.tid.into(), "");
            n.host.parker.park(None);
            drop(suspended);
            n.active.fetch_add(1, Ordering::AcqRel);
        };
        // The frames above expect this thread's registers, even to unwind.
        let stopped = world.result.is_some();
        if stopped && world.slot.is_some() {
            let current = world.save();
            world.vm.scheduler.queue.push_back(current);
        }
        let index = world
            .position(n.tid)
            .ok_or("guest thread ended inside a callback")?;
        let mut ctx = world.restore(index, n.tid)?;
        let (wait, ready) = (ctx.wait.take(), ctx.ready.take());
        world.slot = Some(ctx);
        world.vm.scheduler.nest = Some(n.erase());
        if stopped {
            return Err("the guest stopped inside a callback".into());
        }
        let Some(wait) = wait else {
            return Ok(());
        };
        if let Some(value) = ready {
            return world.vm.resume_wait(&wait, value);
        }
        world.vm.scheduler.blocked -= 1;
        rotation = Rotation {
            cause: Switch::Wait,
            wait: Some(wait),
            pool: None,
            worker: false,
        };
    }
}

impl World<'_, '_> {
    fn position(&self, tid: u32) -> Option<usize> {
        self.vm
            .scheduler
            .queue
            .iter()
            .rposition(|ctx| ctx.tid == tid)
    }

    fn suspended(&self, tid: u32) -> bool {
        self.position(tid)
            .is_some_and(|i| self.vm.scheduler.queue[i].suspended != 0)
    }

    /// Workers already in the JIT have a stale service snapshot. Return them
    /// to the dispatcher without waiting for a join.
    fn service(&mut self, tid: u32) {
        let servicing = self.vm.wait_service();
        if servicing && !self.servicing {
            for (&peer, worker) in self.vm.scheduler.parallel.hosts.borrow().iter() {
                if peer != tid {
                    worker.interrupt();
                }
            }
        }
        self.servicing = servicing;
    }

    /// Lets the readers of memory and the device's own thread go on, before the
    /// world lock is released.
    fn leave(&mut self) {
        let vm = &mut self.vm;
        vm.scheduler.parallel.resume(&vm.image);
        #[cfg(any(target_os = "android", black_mac_vulkan))]
        vm.sys.resume_queue12(&vm.image);
    }

    /// Makes a queued thread the current one and returns its emptied context.
    fn restore(&mut self, index: usize, tid: u32) -> Result<Box<Context>> {
        let vm = &mut self.vm;
        vm.stop_thread(index)?;
        let mut ctx = vm.scheduler.queue.remove(index).unwrap();
        vm.exchange(&mut ctx);
        if std::mem::take(&mut ctx.yielded) && self.last == tid {
            vm.cpu.gpr[0] = 0;
        }
        if self.last != tid {
            vm.scheduler.switches += 1;
            self.last = tid;
        }
        vm.refresh_thread();
        Ok(ctx)
    }

    fn finish(&mut self, result: Result<u64>) {
        if self.result.is_none() {
            self.result = Some(result);
            let parallel = &self.vm.scheduler.parallel;
            parallel.stop();
            // Nothing opens the gate again, and threads may wait for the queue.
            parallel.gate.end();
            for host in parallel.hosts.borrow().values() {
                host.parker.notify();
            }
            self.vm.sys.close_reads();
        }
    }

    fn save(&mut self) -> Box<Context> {
        let mut ctx = self.slot.take().unwrap();
        self.vm.exchange(&mut ctx);
        ctx
    }

    fn detach(&mut self, job: HostJob) -> Outside {
        let ctx = self.save();
        self.vm.scheduler.queue.push_back(ctx);
        Outside::Host(job)
    }

    /// Completes the reads that are done and returns whom to wake: the threads that
    /// waited for them, or one that finds out whether anything can still happen.
    fn deliver(&mut self) -> Result<Vec<Arc<Parker>>> {
        let vm = &mut *self.vm;
        let asked = vm.sys.sync.wake;
        vm.sys.poll_file_io(&mut vm.image)?;
        let awaited = std::mem::replace(&mut vm.sys.sync.wake, asked);
        let mut woken = Vec::new();
        if !awaited && vm.sys.pending_file_io() {
            return Ok(woken);
        }
        let hosts = vm.scheduler.parallel.hosts.borrow();
        if awaited && vm.scheduler.pools.watch_port() {
            // Only guest threads start callbacks. It is rare enough to call them all.
            vm.scheduler.until = vm.blocks;
            for host in hosts.values() {
                host.interrupt();
                woken.push(host.parker.clone());
            }
            return Ok(woken);
        }
        let parker = |tid: u32| hosts.get(&tid).map(|host| host.parker.clone());
        let mut asleep = None;
        let mut awake = false;
        let mut now = None;
        for ctx in &mut vm.scheduler.queue {
            // A suspended thread looks for itself when it resumes.
            if ctx.suspended != 0 {
                continue;
            }
            let Some(wait) = ctx.wait.as_ref().filter(|_| ctx.ready.is_none()) else {
                awake = true;
                continue;
            };
            if awaited
                && !wait.directed()
                && let Some(value) = vm
                    .sys
                    .poll_wait_at(&mut vm.image, ctx.tid, wait, &mut now)?
            {
                ctx.ready = Some(value);
                vm.scheduler.blocked -= 1;
                woken.extend(parker(ctx.tid));
                continue;
            }
            awake |= wait.directed() && (wait.notified() || wait.external());
            asleep.get_or_insert(ctx.tid);
        }
        // The last thread to sleep relied on this read, so nobody has checked.
        if woken.is_empty() && !awake && !vm.sys.pending_file_io() {
            woken.extend(asleep.and_then(parker));
        }
        Ok(woken)
    }

    fn step(&mut self, tid: u32, resume: Resume, host: &Host) -> Result<Outside> {
        self.vm.forget();
        self.vm.tell_memory(false);
        if !matches!(resume, Resume::Initial) {
            let Some(index) = self.position(tid) else {
                // An idle pool worker keeps its pthread until reactivation.
                return Ok(if self.vm.scheduler.pools.is_worker(tid) {
                    Outside::Park(None, "ThreadPool")
                } else {
                    Outside::Retire
                });
            };
            let mut ctx = self.restore(index, tid)?;
            let vm = &mut self.vm;
            let new = std::mem::take(&mut ctx.new);
            if new {
                vm.fast.attach_heap(&mut vm.sys, &mut vm.image);
            }
            match resume {
                Resume::Jit(tier2) => vm.world_exit(tier2),
                Resume::Wake | Resume::Host(_) => {
                    if let Some(load) = &mut vm.sys.load
                        && load.world.window.detailed()
                    {
                        let origin = if matches!(resume, Resume::Host(_)) {
                            "host"
                        } else if ctx.wait.is_none() {
                            "resume"
                        } else if ctx.deadline.is_some_and(|end| end <= Instant::now()) {
                            "deadline"
                        } else {
                            "wake"
                        };
                        load.world.window.site(vm.ip, origin);
                    }
                }
                Resume::Initial => {}
            }
            let wait = ctx.wait.take();
            let ready = ctx.ready.take();
            self.slot = Some(ctx);
            if let (Some(start), Some(load)) = (self.idle_since.take(), &mut vm.sys.load) {
                load.slept(start.elapsed());
            }
            // Each native return starts a fresh dispatch loop. Preserve the
            // process control checkpoint across those short-lived loops.
            if vm.blocks >= self.checkpoint {
                vm.sys.child_checkpoint()?;
                self.checkpoint = vm.blocks.saturating_add(SLICE);
            }
            if new {
                let argument = vm.cpu.gpr[1];
                vm.notify_tls(2)?;
                if let Some(history) = vm.recent.as_mut() {
                    history.started(tid, vm.cpu.gpr[1] == argument);
                }
                vm.start_apc(None)?;
            }
            if let Some(wait) = wait {
                if let Some(value) = ready {
                    vm.resume_wait(&wait, value)?;
                } else if matches!(resume, Resume::Wake)
                    && vm.scheduler.serves(tid)
                    && (vm.sys.wave_changed() || vm.sys.wave_playing())
                    && let Some(job) = vm.mixer_job()
                {
                    // A timer can wake a guest whose only work is waiting
                    // for audio. Keep its subscription live during the mix.
                    self.slot.as_mut().unwrap().wait = Some(wait);
                    return Ok(self.detach(job));
                } else {
                    vm.scheduler.blocked -= 1;
                    vm.scheduler.rotation = Some(Rotation {
                        cause: Switch::Wait,
                        wait: Some(wait),
                        pool: None,
                        worker: false,
                    });
                }
            }
            match resume {
                Resume::Jit(tier2) => {
                    vm.finish_native(vm.ip, tier2)?;
                    // The same pthread still owns this context. Sampling before
                    // finish_native would advance its clock past a direct Present
                    // and invalidate every subsequent per-thread CPU window.
                    #[cfg(any(target_os = "android", black_mac_vulkan, test))]
                    if let Some(load) = &mut vm.sys.load {
                        load.worker_cpu(tid);
                    }
                }
                Resume::Host(complete) => {
                    if let Some(load) = &mut vm.sys.load {
                        load.world.resume(vm.ip);
                    }
                    complete(vm)?;
                    vm.table.sync(&vm.image);
                    if std::mem::take(&mut vm.sys.sync.wake) && vm.scheduler.blocked > 0 {
                        vm.scheduler.until = vm.blocks;
                    }
                }
                _ => {}
            }
        }
        loop {
            if let Some(rotation) = self.vm.scheduler.rotation.take()
                && let Some(action) = self.schedule(rotation, host)?
            {
                return Ok(action);
            }
            match self.vm.dispatch_locked()? {
                Boundary::Done(status) => {
                    self.finish(Ok(status));
                    return Ok(Outside::Retire);
                }
                Boundary::Schedule => continue,
                Boundary::Host(job) => return Ok(self.detach(job)),
                kind @ (Boundary::Jit | Boundary::Tier2(_)) => {
                    let mut ctx = self.save();
                    #[cfg(any(target_os = "android", black_mac_vulkan, test))]
                    let profile = if matches!(&kind, Boundary::Jit)
                        && self.vm.samples.next != u64::MAX
                        && self.vm.blocks + ctx.cpu.remaining == self.vm.samples.next
                        && !self.vm.sys.is_child()
                        && self.vm.chain
                        && !self.vm.trace
                        && ctx.cpu.dirty == 0
                    {
                        // Sampling may shorten a flight, never extend it past
                        // a scheduler, tier-promotion or dispatch boundary.
                        let first = ctx.cpu.remaining;
                        let mut left = (self.vm.limit.min(self.vm.scheduler.until)
                            - self.vm.blocks)
                            .min(1 << 20);
                        if let Some(flow) = &ctx.tier2
                            && !flow.native_import(ctx.ip)
                        {
                            left = flow.slice(ctx.ip, left);
                        }
                        if left > first {
                            ctx.cpu.remaining = left;
                            Some((first, self.vm.samples.seed()))
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    #[cfg(not(any(target_os = "android", black_mac_vulkan, test)))]
                    let profile: Option<(u64, u64)> = None;
                    let vm = &mut self.vm;
                    let lane = if matches!(&kind, Boundary::Jit)
                        && profile.is_none()
                        && vm.chain
                        && !vm.trace
                        && crate::jit2::parallel()
                        && let Some(flow) = &mut ctx.tier2
                    {
                        ctx.cpu.remaining = flow.lane_quota(ctx.cpu.remaining);
                        true
                    } else {
                        false
                    };
                    ctx.flight = Some((ctx.cpu.remaining, ctx.cpu.steps));
                    vm.scheduler.queue.push_back(ctx);
                    let ctx = vm.scheduler.queue.back_mut().unwrap();
                    let table = ctx.table.as_ref().unwrap();
                    let invocation = if let Boundary::Tier2(call) = kind {
                        NativeCall::Tier2(call)
                    } else if lane
                        && let Some(call) = ctx.tier2.as_mut().unwrap().lane(
                            &mut vm.image,
                            &mut ctx.cpu,
                            ctx.tid,
                            ctx.ip,
                            table,
                        )
                    {
                        NativeCall::Tier2(call)
                    } else {
                        NativeCall::Baseline(if vm.chain && !vm.trace {
                            table.prepare(ctx.ip, &mut ctx.cpu, &mut vm.image)
                        } else {
                            vm.cache[&ctx.ip]
                                .code
                                .prepare(&mut ctx.cpu, &mut vm.image, table)
                        })
                    };
                    #[cfg(any(target_os = "android", black_mac_vulkan, test))]
                    let invocation = match (invocation, profile) {
                        (NativeCall::Baseline(c), Some((first, seed))) => {
                            NativeCall::Sampled(c, first, seed)
                        }
                        (c, _) => c,
                    };
                    // The worker owns the boxed publisher until join_jit. Do
                    // not bypass tier-two promotion decisions or change sample quotas.
                    let source = if crate::native::shared_blocks()
                        && vm.chain
                        && !vm.trace
                        && !vm.api_trace
                        && vm.recent.is_none()
                        && ctx.depth == 0
                        && ctx.tier2.is_none()
                        && vm.profile.is_none()
                        && !matches!(&invocation, NativeCall::Tier2(_))
                    {
                        translation::Source::pin(
                            &vm.image,
                            ctx.ip,
                            vm.split_stores,
                            table.generation,
                            &vm.destinations,
                            &mut ctx.publisher,
                        )
                    } else {
                        None
                    };
                    let natives = host.publish(invocation.interrupt());
                    let p = &mut vm.scheduler.parallel;
                    p.invocations += 1;
                    p.peak = p.peak.max(natives);
                    return Ok(Outside::Jit(invocation, source));
                }
            }
        }
    }

    fn schedule(&mut self, rotation: Rotation, host: &Host) -> Result<Option<Outside>> {
        let Rotation {
            cause,
            wait,
            pool,
            worker,
        } = rotation;
        let vm = &mut self.vm;
        let tid = vm.image.tid;
        let mut earliest = None;
        // The device sets the events of its fences without the world lock.
        #[cfg(any(target_os = "android", black_mac_vulkan))]
        let expecting = {
            let hosts = vm.scheduler.parallel.hosts.borrow();
            let others = hosts.iter().filter(|(peer, _)| **peer != tid);
            let peers = others.map(|(_, peer)| peer.parker.clone());
            if cause == Switch::Exit {
                vm.sys.listen12(true, peers);
            } else {
                vm.sys.listen12(false, peers.chain([host.parker.clone()]));
            }
            vm.sys.expecting12()
        };
        #[cfg(not(any(target_os = "android", black_mac_vulkan)))]
        let expecting = false;
        vm.sys.poll_audio();
        if vm.sys.wave_playing() && vm.scheduler.serves(tid) {
            vm.drive_wave()?;
        }
        if !vm.scheduler.pools.armed.is_empty() {
            vm.poll_callbacks(&mut earliest)?;
        }
        let mut runnable = vm.sys.pending_file_io();
        runnable |= expecting;
        let mut now = None;
        // This pass services legacy waiters. Object subscriptions, pool
        // activation and ResumeThread each wake their own parked pthread.
        vm.sys.sync.wake = false;
        // Install the subscription before classifying this waiter. Otherwise
        // the new Rc looks like a legacy scan and starts a timer on every peer.
        if let Some(w) = &wait {
            w.subscribe(&host.parker);
        }
        let audio = vm.sys.waiting_audio();
        let timer = audio && vm.sys.audio_timer();
        runnable |= audio && !timer;
        let server = vm.scheduler.server;
        let playing = vm.sys.wave_playing();
        if timer || playing && server == 0 {
            sooner(&mut earliest, Instant::now() + Duration::from_millis(1));
        }
        let service = earliest;
        // One thread looks after the outputs, so the others sleep on.
        let mixer = (tid == server && *crate::vm::fast::options::ALARM).then_some(&host.parker);
        let due = (playing && server != 0).then(|| Instant::now() + vm.sys.wave_due(mixer));
        if tid == server
            && let Some(due) = due
        {
            sooner(&mut earliest, due);
        }
        let mut idle = earliest;
        for ctx in &mut vm.scheduler.queue {
            if ctx.suspended != 0 {
                continue;
            }
            if let Some(w) = &ctx.wait
                && ctx.ready.is_none()
            {
                if w.directed() && (w.notified() || w.external()) {
                    runnable = true;
                    continue;
                }
                if !w.directed()
                    && let Some(value) = vm.sys.poll_wait_at(&mut vm.image, ctx.tid, w, &mut now)?
                {
                    ctx.ready = Some(value);
                    vm.scheduler.blocked -= 1;
                    vm.scheduler.parallel.wake_thread(ctx.tid);
                } else {
                    let mut deadline = service;
                    if ctx.tid == server
                        && let Some(due) = due
                    {
                        // It set its own alarm, or was called to do so.
                        sooner(&mut idle, due);
                    }
                    wait_deadline(&vm.sys, ctx.tid, w, &mut deadline);
                    if let Some(end) = deadline {
                        sooner(&mut idle, end);
                        if ctx.deadline.is_none_or(|old| end < old)
                            && let Some(peer) = vm.scheduler.parallel.hosts.borrow().get(&ctx.tid)
                        {
                            peer.parker.notify();
                        }
                    }
                    continue;
                }
            }
            runnable = true;
        }
        vm.scheduler.until = if !vm.scheduler.pools.polled() && !(playing && server == 0) && !timer
        {
            u64::MAX
        } else {
            vm.blocks.saturating_add(SLICE)
        };
        if let Some(w) = &wait {
            if let Some(value) = vm.sys.poll_wait(&mut vm.image, tid, w)? {
                vm.resume_wait(w, value)?;
                return Ok(None);
            }
            runnable |= w.external();
            wait_deadline(&vm.sys, tid, w, &mut earliest);
        }
        if wait.is_some() || cause == Switch::Exit {
            if vm.sys.is_child() {
                vm.sys.child_checkpoint()?;
                sooner(&mut earliest, Instant::now() + Duration::from_millis(2));
            }
            if !runnable {
                let deadline = idle
                    .into_iter()
                    .chain(earliest)
                    .min()
                    .ok_or("no runnable guest thread")?;
                if deadline.saturating_duration_since(Instant::now()) > Duration::from_secs(5) {
                    return Err("guest idle limit".into());
                }
                // Charge wall time once, only while every guest is asleep.
                self.idle_since = vm.sys.load.as_ref().map(|_| Instant::now());
            }
        }
        if let Some(load) = vm.sys.load.as_mut() {
            load.sample(tid, vm.blocks, Some(cause), [vm.returns, vm.calls]);
        }
        // A scheduling checkpoint has already published all wakeups. The
        // next JIT/IO call relinquishes the mutex without a host sched_yield.
        if cause == Switch::Slice {
            return Ok(None);
        }
        let mut ctx = self.save();
        let vm = &mut self.vm;
        if cause == Switch::Exit {
            if let Some(id) = pool {
                vm.scheduler.pools.park(id, ctx);
                return Ok(Some(Outside::Park(None, "ThreadPool")));
            }
            if worker && vm.sys.virtual_free(&mut vm.image, ctx.teb, 0, 0x8000)? == 0 {
                return Err("could not release threadpool worker".into());
            }
            vm.scheduler.parallel.retire(tid);
            // Those that read files would wait for ever.
            if vm.scheduler.queue.is_empty() {
                return Err("no runnable guest thread".into());
            }
            return Ok(Some(Outside::Retire));
        }
        let action = if wait.is_some() {
            vm.scheduler.blocked += 1;
            ctx.wait = wait;
            ctx.deadline = earliest;
            let reason = if crate::recorder::enabled() {
                ctx.wait.as_ref().map_or("", |wait| wait.trace_name())
            } else {
                ""
            };
            Outside::Park(earliest, reason)
        } else {
            // Only SwitchToThread says so far that another thread ran.
            ctx.yielded = cause == Switch::Yield && ctx.cpu.gpr[0] == 1;
            Outside::Yield
        };
        vm.scheduler.queue.push_back(ctx);
        Ok(Some(action))
    }
}

fn sooner(earliest: &mut Option<Instant>, deadline: Instant) {
    *earliest = Some(earliest.map_or(deadline, |t| t.min(deadline)));
}

fn wait_deadline(sys: &crate::win::System, tid: u32, wait: &Wait, earliest: &mut Option<Instant>) {
    if let Some(end) = wait.deadline() {
        sooner(earliest, end);
    }
    if wait.alertable
        && let Some(end) = sys.sync.apc_deadline(tid)
    {
        sooner(earliest, end);
    }
}

impl Vm<'_> {
    fn resume_wait(&mut self, wait: &Wait, value: u64) -> Result<()> {
        self.cpu.gpr[0] = value;
        if wait.alertable && value == sync::WAIT_IO_COMPLETION {
            self.start_apc(wait.completion_removed())?;
        }
        Ok(())
    }
}
