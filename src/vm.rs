#[cfg(test)]
mod alias_tests;
mod apc;
#[cfg(all(target_os = "android", feature = "apk"))]
mod apk;
pub(crate) mod blocks;
mod cancel;
pub use cancel::Cancellation;
mod cpu_id;
pub(crate) use cpu_id::cpuid_result;
mod crt;
mod dll;
mod events;
mod exception;
pub(crate) use exception::{CPP, instruction_exception};
mod exit;
mod far;
pub(crate) mod fast;
mod fetch;
#[path = "win/fiber_calls.rs"]
mod fiber_calls;
pub(crate) use far::far_transfer;
#[cfg(any(target_os = "android", black_mac_vulkan))]
pub(crate) mod gate;
mod graphics;
mod imports;
mod jump;
mod media;
mod once;
mod profile;
mod recent;
mod service;
pub(crate) mod strings;
mod synchronization;
mod threads;
pub(crate) mod transitions;
mod translation;
mod wave;
mod windows;
use crate::win::load::Switch;
use crate::win::sync::LockOp;
pub use crate::win::xinput::{HidBus, HidMode, HidPad};
use crate::wow::Decoder;
use crate::{
    arm::{self, Block},
    native::{Cpu, Dispatch},
    pe::{Image, RETURN, Result},
};
use iced_x86::{DecoderOptions, Mnemonic};
use imports::{Kind, Own, Route};
use std::collections::{HashMap, VecDeque};
use threads::Boundary;

// A job may only capture owned, thread-safe input. The closure it returns
// revalidates guest handles, addresses and mapping state under the VM lock.
pub(crate) type HostJob = Box<dyn FnOnce() -> HostCompletion + Send>;
pub(crate) type HostCompletion = Box<dyn FnOnce(&mut Vm<'_>) -> Result<()> + Send>;

#[derive(Default)]
pub struct ClockTrace {
    pub values: Vec<(u64, u64)>,
    pub replay: bool,
    pub pos: usize,
}
impl ClockTrace {
    fn sample(&mut self, ip: u64, value: u64) -> Result<u64> {
        if !self.replay {
            if self.values.len() >= 1 << 20 {
                return Err("benchmark input limit".into());
            }
            self.values.push((ip, value))
        }
        let (site, value) = self
            .values
            .get(self.pos)
            .copied()
            .ok_or("unexpected clock call")?;
        if ip != site {
            return Err("clock call order diverged".into());
        }
        self.pos += 1;
        Ok(value)
    }
}
const CACHE_SLOTS: usize = 65536;
const CACHE_BYTES: usize = 64 << 20;
// Bytes that one step of REP MOVS or STOS covers, so that no copy holds up the other threads for long.
const STRING_PART: usize = 64 << 20;

#[derive(Default)]
struct CachePressure {
    seen: std::collections::HashSet<u64>,
    samples: u8,
    repeated: u8,
    expanded: bool,
}
impl CachePressure {
    fn slots(&self) -> usize {
        // Small blocks can exhaust the FIFO before reaching the byte budget.
        if self.expanded {
            CACHE_SLOTS * 2
        } else {
            CACHE_SLOTS
        }
    }

    fn budget(&mut self, address: u64) -> usize {
        if self.expanded {
            return CACHE_BYTES;
        }
        // Sample one in sixteen translated addresses, including unaligned x86 branch targets.
        if address.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 60 == 0 {
            if self.seen.len() == 8192 {
                self.seen.clear();
            }
            self.samples += 1;
            self.repeated += u8::from(!self.seen.insert(address));
            if self.repeated >= 64 {
                self.expanded = true;
                self.seen = Default::default();
                return CACHE_BYTES;
            }
            if self.samples == 128 {
                self.samples = 0;
                self.repeated = 0;
            }
        }
        // As many of the smallest blocks as there are slots. A block that ends in a jump has 241 bytes.
        16 << 20
    }
}

#[derive(Clone, Copy)]
enum ConditionOp {
    Wake { all: bool, by_address: bool },
    SleepCs,
    SleepSrw,
    WaitAddress,
}

impl ConditionOp {
    fn parse(op: &str) -> Option<Self> {
        Some(match op {
            "WakeConditionVariable" | "WakeAllConditionVariable" => Self::Wake {
                all: op == "WakeAllConditionVariable",
                by_address: false,
            },
            "WakeByAddressSingle" | "WakeByAddressAll" => Self::Wake {
                all: op == "WakeByAddressAll",
                by_address: true,
            },
            "SleepConditionVariableCS" => Self::SleepCs,
            "SleepConditionVariableSRW" => Self::SleepSrw,
            "WaitOnAddress" => Self::WaitAddress,
            _ => return None,
        })
    }
}

pub struct Vm<'a> {
    cancel: Option<Cancellation>,
    // Only a 32-bit program has one.
    pub(crate) bridge: Option<Box<crate::wow::Bridge>>,
    profile: Option<Box<profile::Profile>>,
    #[cfg(any(target_os = "android", black_mac_vulkan, test))]
    samples: profile::pc::Samples,
    events: events::Events,
    imports: imports::Cache,
    fast: fast::Threads,
    scheduler: threads::Scheduler,
    destinations: crate::native::Destinations,
    pub source: Option<&'a [u8]>,
    pub image: Image,
    pub cpu: Box<Cpu>,
    pub ip: u64,
    pub blocks: u64,
    pub steps: u64,
    pub avx: bool,
    pub chain: bool,
    pub returns: u64,
    pub(crate) table: Box<Dispatch>,
    pub(crate) tier2: Option<Box<crate::jit2::flow::Flow>>,
    pub calls: u64,
    pub compiled: u64,
    pub limit: u64,
    depth: u32,
    pub benchmark: Option<ClockTrace>,
    pub trace: bool,
    pub api_trace: bool,
    pub(crate) recent: Option<Box<recent::History>>,
    exceptions: exception::Exceptions,
    pub phase: String,
    pub(crate) sys: crate::win::System,
    pub pages: crate::native::Pages,
    pub split_stores: bool,
    order: VecDeque<u64>,
    pressure: CachePressure,
    cache_slots: usize,
    cache: blocks::Blocks,
    telling: threads::Telling,
    forgetting: threads::Forgetting,
}
impl Vm<'_> {
    pub fn update_hid_pad(&mut self, index: u32, device: HidPad, report: &[u8]) -> Result<bool> {
        self.sys.update_hid_pad(index, device, report)
    }

    pub fn disconnect_hid_pad(&mut self, index: u32) -> bool {
        self.sys.disconnect_hid_pad(index)
    }

    #[cfg(test)]
    pub(crate) fn test_pad(&mut self, slot: u32, pad: crate::win::xinput::BlackPad) {
        self.sys.update_pad(slot, Some(pad));
    }

    pub fn new(image: Image) -> Self {
        let cpu = Cpu {
            mxcsr: 0x1f80,
            x87_control: 0x27f,
            gs: image.gs,
            fs: crate::wow::fs(&image),
            teb: image.teb,
            nzcv: 1 << 29,
            parity: 1,
            ..Cpu::default()
        };
        Self {
            cancel: None,
            bridge: None,
            profile: None,
            #[cfg(any(target_os = "android", black_mac_vulkan, test))]
            samples: profile::pc::Samples::default(),
            events: Default::default(),
            imports: Default::default(),
            fast: Default::default(),
            scheduler: threads::Scheduler::new(),
            destinations: Default::default(),
            source: None,
            sys: crate::win::System::new(&image),
            image,
            cpu: Box::new(cpu),
            ip: 0,
            avx: false,
            chain: true,
            returns: 0,
            table: Dispatch::new(),
            tier2: crate::jit2::flow::Flow::configured(),
            blocks: 0,
            steps: 0,
            calls: 0,
            compiled: 0,
            limit: 50000000,
            depth: 0,
            benchmark: None,
            trace: false,
            api_trace: false,
            recent: None,
            exceptions: Default::default(),
            phase: String::new(),
            pages: crate::native::Pages::new(),
            split_stores: false,
            order: VecDeque::new(),
            pressure: Default::default(),
            cache_slots: 0,
            cache: Default::default(),
            telling: threads::Telling::configured(),
            forgetting: threads::Forgetting::configured(),
        }
    }
    pub fn run(&mut self) -> Result<u64> {
        if let Some(flow) = &mut self.tier2 {
            flow.set_tso(self.scheduler.created != 0 || self.scheduler.concurrent);
            flow.set_unbounded(
                self.limit == u64::MAX
                    && self.scheduler.until == u64::MAX
                    && !self.scheduler.concurrent,
            );
            flow.validate(&self.image)?;
        }
        #[cfg(target_os = "android")]
        let _main = crate::native::affinity::main_thread();
        #[cfg(any(target_os = "android", black_mac_vulkan, test))]
        if let Some(file) = std::env::var_os("BLACK_BENCH_FILE") {
            let load = self
                .sys
                .load
                .get_or_insert_with(|| Box::new(crate::win::load::Load::new()));
            load.replay = Some(crate::win::load::replay::Replay::open(&file)?);
            self.sys.update_pad(0, Some(Default::default()));
        }
        let result = self.run_guest();
        if self.profile.is_some() {
            self.report_exceptions();
        }
        let status = match result {
            Ok(status) => status,
            Err(error) => {
                // Non-returning process exits unwind every nested guest callback.
                let Some(code) = self.sys.termination.take() else {
                    return Err(error);
                };
                self.ip = RETURN;
                self.cpu.gpr[0] = u64::from(code);
                self.cpu.gpr[0]
            }
        };
        #[cfg(all(
            feature = "lab",
            any(black_mac_vulkan, all(target_os = "android", not(feature = "apk")))
        ))]
        if let Some(report) = self.sys.frame_report12()? {
            println!("display {report}");
        } else if let Some(report) = self.sys.frame_report()? {
            println!("display {report}");
        }
        self.tell_memory(true);
        self.finish_call_stats();
        Ok(status)
    }
    /// Give a guest that ran out of blocks some more of them.
    #[cfg(test)]
    pub(crate) fn run_on(&mut self, blocks: u64) -> Result<u64> {
        self.limit = self.blocks + blocks;
        self.dispatch()
    }
    pub(crate) fn prepare_child(
        &mut self,
        setup: impl FnOnce(&mut crate::win::System, &mut Image) -> Result<()>,
    ) -> Result<()> {
        setup(&mut self.sys, &mut self.image)
    }

    fn run_guest(&mut self) -> Result<u64> {
        self.sys.process_avx = self.avx;
        if self.sys.is_child() {
            self.sys.child_checkpoint()?;
        } else {
            self.sys.mount_game()?;
            #[cfg(black_steam)]
            self.sys.attach_steam()?;
            self.sys.init_process_params(&mut self.image)?;
        }
        self.sys.bind_guest_code(&mut self.image, 0)?;
        self.start_libraries()?;
        for (n, ip) in self.image.tls.clone().into_iter().enumerate() {
            self.phase = format!("tls[{n}]");
            self.cpu.gpr[1] = self.image.base;
            self.cpu.gpr[2] = 1;
            self.cpu.gpr[8] = 0;
            self.invoke(ip)?;
        }
        self.phase = "entry".into();
        self.cpu.gpr[1] = 0;
        self.cpu.gpr[2] = 0;
        let status = self.invoke(self.image.entry)?;
        self.crt_cleanup(false)?;
        self.fls_callbacks(true)?;
        self.cpu.gpr[0] = status;
        Ok(status)
    }
    fn invoke(&mut self, ip: u64) -> Result<u64> {
        self.table.sync(&self.image);
        self.imports.clear();
        if let Some(flow) = &mut self.tier2 {
            flow.validate_imports(&self.image);
        }
        self.table.imports.invalidate();
        self.ip = ip;
        self.image.put64(self.image.stack, RETURN)?;
        self.cpu.gpr[4] = self.image.stack;
        self.dispatch()
    }
    fn search_guest(&mut self) -> Result<()> {
        let [key, base, count, size] = [
            self.cpu.gpr[1],
            self.cpu.gpr[2],
            self.cpu.gpr[8],
            self.cpu.gpr[9],
        ];
        let sp = self.cpu.gpr[4];
        let callback = self.image.read64(sp + 40)?;
        let frame = sp.checked_sub(48).ok_or("callback stack underflow")?;
        if self.depth >= 16
            || size == 0
            || count
                .checked_mul(size)
                .and_then(|n| base.checked_add(n))
                .is_none()
        {
            return Err("bsearch parameters".into());
        }
        let (mut low, mut high) = (0, count);
        let mut result = 0;
        while low < high {
            let mid = low + (high - low) / 2;
            let item = base + size * mid;
            self.cpu.gpr[1] = key;
            self.cpu.gpr[2] = item;
            self.cpu.gpr[4] = frame;
            self.image.put64(frame, RETURN)?;
            self.ip = callback;
            self.depth += 1;
            let value = self.dispatch();
            self.depth -= 1;
            match (value? as i32).cmp(&0) {
                std::cmp::Ordering::Less => high = mid,
                std::cmp::Ordering::Greater => low = mid + 1,
                std::cmp::Ordering::Equal => {
                    result = item;
                    break;
                }
            }
        }
        self.cpu.gpr[4] = sp + 8;
        self.cpu.gpr[0] = result;
        Ok(())
    }
    fn initializers(&mut self, check: bool) -> Result<()> {
        if self.depth >= 16 {
            return Err("callback nesting limit".into());
        }
        let mut first = self.cpu.gpr[1];
        let end = self.cpu.gpr[2];
        if end < first || !(end - first).is_multiple_of(8) || end - first > 1024 * 1024 {
            return Err("invalid CRT initializer range".into());
        }
        let sp = self.cpu.gpr[4];
        let frame = sp.checked_sub(48).ok_or("callback stack underflow")?;
        self.cpu.gpr[0] = 0;
        while first < end {
            let callback = self.image.read64(first)?;
            first += 8;
            if callback == 0 {
                continue;
            }
            self.image.put64(frame, RETURN)?;
            self.cpu.gpr[4] = frame;
            self.ip = callback;
            self.depth += 1;
            let result = self.dispatch()?;
            self.depth -= 1;
            if check && result as u32 != 0 {
                break;
            }
            self.cpu.gpr[0] = 0;
        }
        self.cpu.gpr[4] = sp + 8;
        Ok(())
    }
    /// Called with the world lock held. All cached blocks are byte-checked on
    /// their next dispatch. A link can bypass that check, including via aliases.
    pub(crate) fn invalidate_code(&mut self, range: std::ops::Range<u64>) -> bool {
        if range.is_empty() {
            return false;
        }
        self.stop_jit();
        self.image.code_watch().invalidate_code(range);
        if self.scheduler.concurrent {
            self.retire_thread_links();
        }
        self.table.retire(&self.image)
    }

    // Sharing is permanent. Eviction would leave links in other threads
    // pointing into a retired page, so this FIFO will never be read again.
    // Blocks go all at once instead, see threads/forget.rs.
    fn share_translations(&mut self) {
        self.pages.share();
        self.order = VecDeque::new();
    }

    fn install_block(&mut self, address: u64, block: Block) {
        let bytes = self.pressure.budget(address);
        self.install_limited(address, block, self.pressure.slots(), bytes);
    }
    fn install_limited(&mut self, address: u64, block: Block, slots: usize, bytes: usize) {
        self.compiled += 1;
        if self.pages.is_shared() {
            self.forgetting.installed(address);
        }
        self.cache_slots += block.slots as usize;
        let changed = if let Some(old) = self.cache.insert(address, block) {
            self.cache_slots -= old.slots as usize;
            true
        } else {
            if !self.pages.is_shared() {
                self.order.push_back(address);
            }
            false
        };
        let mut evicted = 0;
        while !self.pages.is_shared()
            && self.order.len() > 1
            && (self.cache_slots > slots || self.pages.active_bytes() > bytes)
        {
            let oldest = self.order.pop_front().unwrap();
            if oldest == address {
                // A rewritten block at the head may have grown since its first translation.
                self.order.push_back(address);
                continue;
            }
            self.table.unlink(oldest);
            self.cache_slots -= self.cache.remove(&oldest).unwrap().slots as usize;
            evicted += 1;
        }
        if let Some(p) = self.profile.as_mut() {
            p.compiled(address, changed, evicted);
        }
    }

    #[inline(never)]
    fn condition_import(&mut self, op: ConditionOp) -> Result<bool> {
        self.blocks += 1;
        self.calls += 1;
        let ret = self.image.read64(self.cpu.gpr[4])?;
        self.cpu.gpr[0] = match op {
            ConditionOp::Wake { all, by_address } => {
                let addr = self.cpu.gpr[1];
                self.image.offset(addr, if by_address { 1 } else { 8 })?;
                if self.scheduler.blocked != 0 {
                    self.scheduler
                        .notify_condition(addr, all, by_address, self.blocks);
                }
                0
            }
            ConditionOp::SleepCs => {
                self.sys
                    .synchronize("SleepConditionVariableCS", &self.cpu, &mut self.image)?
            }
            ConditionOp::SleepSrw => {
                self.sys
                    .synchronize("SleepConditionVariableSRW", &self.cpu, &mut self.image)?
            }
            ConditionOp::WaitAddress => {
                self.sys
                    .synchronize("WaitOnAddress", &self.cpu, &mut self.image)?
            }
        };
        self.cpu.gpr[4] += 8;
        self.ip = ret;
        if let Some(wait) = self.sys.sync.pending.take() {
            self.rotate(Some(wait), Switch::Wait)?;
        } else {
            return Ok(self.chain);
        }
        Ok(false)
    }

    fn dispatch(&mut self) -> Result<u64> {
        if self.starts_parallel() {
            return self.dispatch_threads();
        }
        match self.dispatch_locked()? {
            Boundary::Done(status) => Ok(status),
            Boundary::Schedule => self.dispatch_threads(),
            _ => unreachable!("only a running guest pthread can relinquish the world lock"),
        }
    }

    fn host_call(&mut self, name: &str, route: Route, kind: Kind) -> Result<Option<HostJob>> {
        let jobs = kind.jobs;
        #[cfg(any(target_os = "android", black_mac_vulkan))]
        if jobs.graphics {
            return self.graphics_job(name);
        }
        if jobs.signal
            && matches!(route, Route::Other | Route::Condition(_))
            && let Some(op) = kind.op(name)
            && let Some(job) = self.sync_job(op)?
        {
            return Ok(Some(job));
        }
        if jobs.media && matches!(route, Route::Other | Route::ReadFile) {
            return self.media_job(name);
        }
        Ok(None)
    }

    fn finish_host_call(&mut self, value: u64) -> Result<()> {
        self.blocks += 1;
        self.calls += 1;
        self.ip = self.image.read64(self.cpu.gpr[4])?;
        self.cpu.gpr[0] = value;
        self.cpu.gpr[4] += 8;
        Ok(())
    }

    // No Rust state can change between a read-only query and its immediate
    // repetition on a linked, single-threaded path. Reuse the resolved route,
    // never the arguments or result. Any other exit goes through finish_native.
    #[inline(never)]
    fn read_only_query(&mut self, route: Route, limit: u64) -> Result<bool> {
        let target = self.ip;
        let deadline = if self.depth == 0 {
            limit.min(self.scheduler.until)
        } else {
            limit
        };
        // Let dispatch install a native continuation for ThreadId. A
        // counted run also needs a boundary for each non-native query.
        let repeat = self.chain
            && matches!(route, Route::KeyState(_))
            && !self.instrumented()
            && !self.scheduler.concurrent
            && self.profile.is_none()
            && self.recent.is_none();
        loop {
            self.blocks += 1;
            self.calls += 1;
            self.ip = self.image.read64(self.cpu.gpr[4])?;
            self.cpu.gpr[0] = if let Route::KeyState(asynchronous) = route {
                self.sys
                    .windows
                    .key_state(self.image.tid, self.cpu.gpr[1] as u32, asynchronous)
            } else {
                u64::from(self.sys.visible_thread_id(self.image.tid))
            };
            self.cpu.gpr[4] += 8;
            if !repeat || self.blocks >= deadline || !self.table.can_resume(self.ip, &self.image) {
                return Ok(self.chain);
            }
            self.returns += 1;
            self.cpu.remaining = deadline - self.blocks;
            let call = self.table.prepare(self.ip, &mut self.cpu, &mut self.image);
            // This path never releases the VM or hands the invocation to a peer.
            let next = unsafe { call.run() };
            self.blocks = deadline - self.cpu.remaining;
            self.steps = self.cpu.steps;
            #[cfg(any(target_os = "android", black_mac_vulkan, test))]
            let sample = self.returns >= self.samples.next_exit;
            #[cfg(not(any(target_os = "android", black_mac_vulkan, test)))]
            let sample = false;
            if next != target
                || sample
                || self.cpu.trap != 0
                || self.cpu.dirty != 0
                || self.blocks >= deadline
            {
                self.finish_native(next, false)?;
                return Ok(false);
            }
            self.returns += 1;
        }
    }

    fn dispatch_locked(&mut self) -> Result<Boundary> {
        #[cfg(any(target_os = "android", black_mac_vulkan, test))]
        let mut limit = self.limit.min(self.samples.next);
        #[cfg(not(any(target_os = "android", black_mac_vulkan, test)))]
        let mut limit = self.limit;
        let child = self.sys.is_child();
        if child {
            limit = limit.min(self.blocks.saturating_add(8192));
        }
        let mut resume = false;
        let narrow = crate::wow::enabled();
        loop {
            if self.cancel.as_ref().is_some_and(Cancellation::requested) {
                return Err("guest cancelled".into());
            }
            if self.scheduler.concurrent
                && let Some(load) = &mut self.sys.load
            {
                load.world.end_import();
            }
            if self.depth == 0 && self.scheduler.rotation.is_some() {
                return Ok(Boundary::Schedule);
            }
            if self.scheduler.concurrent
                && self.depth == 0
                && self.scheduler.serves(self.image.tid)
                && (self.sys.wave_changed() || self.sys.wave_playing())
                && let Some(job) = self.mixer_job()
            {
                return Ok(Boundary::Host(job));
            }
            let returning = std::mem::take(&mut resume);
            if narrow && self.cross()? {
                continue;
            }
            if self.ip == RETURN {
                if self.depth > 0 || self.image.tid == 1 {
                    break;
                }
                if self.rotate(None, Switch::Exit)? {
                    break;
                }
                continue;
            }
            if self.depth == 0 && self.blocks >= self.scheduler.until {
                self.rotate(None, Switch::Slice)?;
                continue;
            }
            if self.blocks >= limit {
                if child && self.blocks < self.limit {
                    self.sys.child_checkpoint()?;
                    limit = self.limit.min(self.blocks.saturating_add(8192));
                    continue;
                }
                #[cfg(any(target_os = "android", black_mac_vulkan, test))]
                if self.blocks < self.limit {
                    self.samples.hit(self.blocks, self.image.tid, self.ip);
                    limit = self.limit.min(self.samples.next);
                    continue;
                }
                // An interpreted import may consume the last block after the
                // previous native exit. Publish the same budget in both cases.
                self.cpu.remaining = 0;
                return Err("dispatch limit".into());
            }
            self.returns += 1;
            if let Some(p) = self.profile.as_mut() {
                p.enter(self.ip);
            }
            if self.ip >= crate::pe::IMPORTS {
                if matches!(self.ip, apc::APC_RETURN | apc::IOCP_APC_RETURN) {
                    self.return_apc()?;
                    continue;
                }
                if self.ip == crate::win::FIBER_RETURN {
                    self.cpu.gpr[1] = 1;
                    if self.exit_import("ExitThread")? {
                        break;
                    }
                    continue;
                }
                if self.ip == exception::SEH_RETURN {
                    self.seh_return()?;
                    continue;
                }
                if self.ip == once::ONCE_RETURN {
                    self.return_once()?;
                    continue;
                }
                let index = ((self.ip - crate::pe::IMPORTS) / 16) as usize;
                if self.ip.is_multiple_of(16)
                    && let Some(&target) = self.sys.libraries.redirects.get(index)
                    && target != 0
                {
                    if let Some(p) = self.profile.as_mut() {
                        p.redirect();
                    }
                    self.ip = target;
                    continue;
                }
                // Optimized parallel code runs every native import by itself.
                let pin = !(self.scheduler.concurrent && crate::jit2::parallel());
                let promote_imports = !self.scheduler.concurrent
                    && self.tier2.is_some()
                    && self.tier2_imports_enabled();
                let (name, route, kind) = self.imports.resolve(self.ip, &self.image, &self.sys)?;
                transitions::import(name);
                static STOP_PREFIX: std::sync::LazyLock<Option<String>> =
                    std::sync::LazyLock::new(|| {
                        std::env::var("BLACK_STOP_IMPORT_PREFIX")
                            .ok()
                            .filter(|prefix| !prefix.is_empty())
                    });
                // Optional exact, case-insensitive C string in Win64 argument 1.
                // A missing or unreadable argument never changes guest behavior.
                static STOP_ARG1: std::sync::LazyLock<Option<String>> =
                    std::sync::LazyLock::new(|| std::env::var("BLACK_STOP_IMPORT_ARG1").ok());
                if STOP_PREFIX.as_ref().is_some_and(|s| name.starts_with(s))
                    && STOP_ARG1.as_ref().is_none_or(|s| {
                        crate::win::byte_string(&self.image, self.cpu.gpr[1], s.len() + 1, None)
                            .is_ok_and(|arg| arg.eq_ignore_ascii_case(s.as_bytes()))
                    })
                {
                    return Err(format!("before import {name}"));
                }
                if pin
                    && let Some(flow) = &mut self.tier2
                    && kind.fast
                    && let Ok(ret) = self.image.read64(self.cpu.gpr[4])
                    // A 32-bit call returns through the dispatcher, not to code.
                    && ret < crate::pe::IMPORTS
                    && (!promote_imports
                        || !self.image.imports.contains_key(&self.ip)
                        || !crate::jit2::import::promote(&self.image, ret, name))
                {
                    // Baseline command packets rely on a protected continuation.
                    // On a page containing writable data each store ends a
                    // fragment and this hint would force a tier change per call.
                    if route.recording() && !self.image.code_watch().protected(ret) {
                        flow.unpin_return(ret);
                    } else {
                        flow.import_return(ret);
                    }
                }
                if let Some(load) = self.sys.load.as_mut() {
                    route.count(self.ip, &self.image, &self.cpu, load);
                    if self.scheduler.concurrent && load.turns {
                        if load.world.window.detailed() {
                            let caller = self.image.read64(self.cpu.gpr[4]).unwrap_or(0);
                            load.world.window.caller(caller, name, &self.cpu.gpr);
                        }
                        load.world.import(self.ip, name);
                    }
                }
                #[cfg(black_inventory)]
                {
                    std::thread_local! {
                        static SEEN: std::cell::RefCell<std::collections::HashSet<std::rc::Rc<str>>> = std::cell::RefCell::default();
                    }
                    if SEEN.with(|s| s.borrow_mut().insert(name.clone())) {
                        eprintln!("black-inventory\t{name}");
                    }
                }
                if let Some(history) = self.recent.as_mut() {
                    history.record(self.calls, self.ip, self.image.tid);
                }
                if matches!(route, Route::Other)
                    && let Some(wait) =
                        self.scheduler
                            .voice_wait(name, &self.sys, &self.cpu, self.image.tid)
                {
                    // The import runs once the callback has ended.
                    self.rotate(Some(wait), Switch::Wait)?;
                    continue;
                }
                let owned;
                let name = if self.scheduler.concurrent
                    && self.depth == 0
                    && !self.trace
                    && !self.api_trace
                {
                    owned = name.clone();
                    if let Some(job) = self.host_call(&owned, route, kind)? {
                        return Ok(Boundary::Host(job));
                    }
                    &owned
                } else {
                    name
                };
                if let Route::XInput(op) = route {
                    self.blocks += 1;
                    self.calls += 1;
                    let ret = self.image.read64(self.cpu.gpr[4])?;
                    if self.trace || self.api_trace {
                        eprintln!("call {name} from {ret:#x}");
                    }
                    self.sys.xinput_call(&mut self.image, &mut self.cpu, op)?;
                    self.ip = ret;
                    continue;
                }
                #[cfg(any(target_os = "android", black_mac_vulkan))]
                if let Route::D3d11(method) = route
                    && !self.trace
                    && !self.api_trace
                {
                    let ret = self.image.read64(self.cpu.gpr[4])?;
                    self.blocks += 1;
                    self.calls += 1;
                    self.cpu.gpr[0] = self.sys.context_call11(method, &self.cpu, &self.image)?;
                    self.cpu.gpr[4] += 8;
                    self.ip = ret;
                    resume = if self.tier2.is_some() && STOP_PREFIX.is_none() {
                        self.continue_commands(limit)?
                    } else {
                        self.chain
                    };
                    continue;
                }
                // Command recording reads the guest image through a shared reference.
                #[cfg(any(target_os = "android", black_mac_vulkan))]
                if let Route::D3d12(method) = route
                    && !self.trace
                    && !self.api_trace
                {
                    let ret = self.image.read64(self.cpu.gpr[4])?;
                    let started = self.sys.load.as_ref().map(|_| std::time::Instant::now());
                    if self
                        .sys
                        .gpu12
                        .record_command(method, &self.cpu, &self.image)?
                    {
                        if let (Some(start), Some(load)) = (started, &mut self.sys.load) {
                            load.frame12.record(start.elapsed());
                        }
                        self.blocks += 1;
                        self.calls += 1;
                        self.cpu.gpr[0] = 0;
                        self.cpu.gpr[4] += 8;
                        self.ip = ret;
                        resume = if self.tier2.is_some() && STOP_PREFIX.is_none() {
                            self.continue_commands(limit)?
                        } else {
                            self.chain
                        };
                        continue;
                    }
                }
                if matches!(route, Route::Strlen) && !self.trace && !self.api_trace {
                    self.calls += 1;
                    self.blocks += 1;
                    let ret = self.image.read64(self.cpu.gpr[4])?;
                    self.cpu.gpr[0] = self.sys.read_with_images(&mut self.image, |image| {
                        let bytes = crate::win::byte_string(image, self.cpu.gpr[1], 1 << 20, None)?;
                        Ok(bytes.len() as u64)
                    })?;
                    self.cpu.gpr[4] += 8;
                    self.ip = ret;
                    resume = self.chain;
                    continue;
                }
                if let Route::Lock(op) = route
                    && !self.trace
                    && !self.api_trace
                {
                    self.blocks += 1;
                    self.calls += 1;
                    let ret = self.image.read64(self.cpu.gpr[4])?;
                    self.cpu.gpr[0] = self.sys.lock_call(op, self.cpu.gpr[1], &mut self.image)?;
                    self.cpu.gpr[4] += 8;
                    self.ip = ret;
                    if let Some(wait) = self.sys.sync.pending.take() {
                        self.rotate(Some(wait), Switch::Wait)?;
                    } else {
                        if std::mem::take(&mut self.sys.sync.wake) && self.scheduler.blocked > 0 {
                            self.scheduler.until = self.blocks;
                        }
                        resume = self.chain;
                    }
                    continue;
                }
                let ready = {
                    !self.trace
                        && !self.api_trace
                        && !self.sys.sync.wake
                        && !self.sys.sync.yielding
                        && !self.sys.sync.deliver_apcs
                        && !self.sys.sync.once_callback
                        && self.sys.sync.pending.is_none()
                        && self.sys.windows.pending.is_none()
                        && self.sys.libraries.pending.is_none()
                };
                if ready && matches!(route, Route::ThreadId | Route::KeyState(_)) {
                    resume = self.read_only_query(route, limit)?;
                    continue;
                }
                if ready
                    && (matches!(route, Route::CreateSync | Route::PostCompletion)
                        || matches!(route, Route::Close) && self.sys.sync.owns(self.cpu.gpr[1]))
                {
                    let ret = self.image.read64(self.cpu.gpr[4])?;
                    let (_, op) = name.split_once('!').unwrap();
                    self.blocks += 1;
                    self.calls += 1;
                    self.cpu.gpr[0] = if matches!(route, Route::PostCompletion) {
                        let result = self.sys.completion_port(op, &self.cpu, &mut self.image)?;
                        if std::mem::take(&mut self.sys.sync.wake) && self.scheduler.blocked > 0 {
                            self.scheduler.until = self.blocks;
                        }
                        result
                    } else {
                        self.sys.synchronize(op, &self.cpu, &mut self.image)?
                    };
                    self.cpu.gpr[4] += 8;
                    self.ip = ret;
                    resume = self.chain;
                    continue;
                }
                let id = self.cpu.gpr[1] as u32;
                let tls = match route {
                    Route::GetTls => {
                        Some(("TlsGetValue", self.sys.inline_slot(self.image.teb, id)))
                    }
                    Route::SetTls => self
                        .sys
                        .inline_slot(self.image.teb, id)
                        .map(|slot| ("TlsSetValue", Some(slot))),
                    Route::GetTls2 => {
                        Some(("TlsGetValue2", self.sys.inline_slot(self.image.teb, id)))
                    }
                    _ => None,
                };
                if let Some((op, slot)) = tls
                    && ready
                {
                    self.blocks += 1;
                    self.calls += 1;
                    let ret = self.image.read64(self.cpu.gpr[4])?;
                    self.cpu.gpr[0] = if let Some(slot) = slot {
                        if matches!(route, Route::SetTls) {
                            self.image.put64(slot, self.cpu.gpr[2])?;
                            1
                        } else {
                            if matches!(route, Route::GetTls) {
                                crate::win::set_error(&mut self.image, 0)?;
                            }
                            self.image.read64(slot)?
                        }
                    } else {
                        self.sys
                            .tls_call(op, &mut self.image, id, self.cpu.gpr[2])?
                    };
                    if let Some(history) = self.recent.as_mut() {
                        history.storage(self.calls - 1, Some(op), ret, &self.cpu);
                    }
                    self.cpu.gpr[4] += 8;
                    self.ip = ret;
                    resume = self.chain && op != "TlsGetValue2";
                    continue;
                }
                if let Route::Condition(op) = route
                    && ready
                {
                    resume = self.condition_import(op)?;
                    continue;
                }
                let own = kind.own;
                if own == Own::Query
                    && !self.trace
                    && !self.api_trace
                    && let Some(op) = kind.op(name)
                {
                    self.calls += 1;
                    self.blocks += 1;
                    let ret = self.image.read64(self.cpu.gpr[4])?;
                    self.cpu.gpr[0] = self.sys.read_with_images(&mut self.image, |image| {
                        crate::win::byte_query(image, op, self.cpu.gpr[1], self.cpu.gpr[2])
                    })?;
                    self.cpu.gpr[4] += 8;
                    self.ip = ret;
                    resume = self.chain;
                    continue;
                }
                if own == Own::Compare
                    && !self.trace
                    && !self.api_trace
                    && let Some(op) = kind.op(name)
                    && self.cpu.gpr[1] != 0
                    && self.cpu.gpr[2] != 0
                {
                    self.calls += 1;
                    self.blocks += 1;
                    let ret = self.image.read64(self.cpu.gpr[4])?;
                    self.cpu.gpr[0] = self.sys.read_with_images(&mut self.image, |image| {
                        crate::win::byte_compare(
                            image,
                            op,
                            self.cpu.gpr[1],
                            self.cpu.gpr[2],
                            self.cpu.gpr[8] as usize,
                        )
                    })?;
                    self.cpu.gpr[4] += 8;
                    self.ip = ret;
                    resume = self.chain;
                    continue;
                }
                let ctype = if own == Own::Classify {
                    crate::win::byte_import(name).and_then(|(dll, op)| {
                        crate::win::byte_classify(dll, op, self.cpu.gpr[1], self.cpu.gpr[2])
                    })
                } else {
                    None
                };
                if let Some(value) = ctype
                    && !self.trace
                    && !self.api_trace
                {
                    self.blocks += 1;
                    self.calls += 1;
                    self.ip = self.image.read64(self.cpu.gpr[4])?;
                    self.cpu.gpr[0] = value;
                    self.cpu.gpr[4] += 8;
                    resume = self.chain;
                    continue;
                }
                if matches!(own, Own::GetChar | Own::PutChar) && !self.trace && !self.api_trace {
                    self.blocks += 1;
                    self.calls += 1;
                    let ret = self.image.read64(self.cpu.gpr[4])?;
                    self.cpu.gpr[0] = self.sys.stdio(
                        if own == Own::GetChar { "getc" } else { "putc" },
                        &self.cpu,
                        &mut self.image,
                        false,
                        self.source.unwrap_or_default(),
                    )?;
                    self.cpu.gpr[4] += 8;
                    self.ip = ret;
                    continue;
                }
                if own == Own::PeekMessage
                    && !self.trace
                    && !self.api_trace
                    && self.sys.windows.peek_idle(self.image.tid, self.cpu.gpr[2])
                {
                    self.image.writable(self.cpu.gpr[1], 48)?;
                    self.ip = self.image.read64(self.cpu.gpr[4])?;
                    self.cpu.gpr[0] = 0;
                    self.cpu.gpr[4] += 8;
                    self.blocks += 1;
                    self.calls += 1;
                    continue;
                }
                let symbol = name.clone();
                let name = symbol.as_ref();
                if self.benchmark.is_some()
                    && (name.ends_with("!_beginthreadex") || name.ends_with("!CreateThread"))
                {
                    return Err("benchmark thread boundary".into());
                }
                self.blocks += 1;
                let op = kind.op(name);
                if matches!(own, Own::Unwind | Own::UnwindEx) {
                    self.calls += 1;
                    let ret = self.image.read64(self.cpu.gpr[4])?;
                    self.unwind_seh(ret, own == Own::UnwindEx)?;
                    continue;
                }
                self.calls += 1;
                let ret = self.image.read64(self.cpu.gpr[4])?;
                if own == Own::SpecificHandler {
                    self.specific_handler(ret)?;
                    continue;
                }
                if own == Own::LookupFunction
                    && self.sys.function_callback(self.cpu.gpr[1]).is_some()
                {
                    self.lookup_function_entry()?;
                    self.ip = ret;
                    continue;
                }
                if own == Own::DeleteFiber {
                    let fiber = self.cpu.gpr[1];
                    if self.sys.current_fiber(self.image.tid) == Some(fiber) {
                        self.ip = crate::win::FIBER_RETURN;
                        continue;
                    }
                    if let Some(bridge) = &mut self.bridge {
                        bridge.delete_fiber(fiber);
                    }
                }
                if own == Own::SwitchToFiber {
                    let tid = self.image.tid;
                    // Only a 32-bit program has a bridge.
                    let last = match self.bridge {
                        Some(_) => self.sys.current_fiber(tid),
                        None => None,
                    };
                    self.ip = self.sys.switch_fiber(&mut self.cpu, &mut self.image, ret)?;
                    if let Some(bridge) = &mut self.bridge
                        && let (Some(last), Some(next)) = (last, self.sys.current_fiber(tid))
                        && last != next
                    {
                        bridge.switch_fiber(tid, last, next);
                    }
                    continue;
                }
                if own == Own::RaiseException && self.raise_exception(ret)? {
                    continue;
                }
                if own == Own::FailFast {
                    return self.raise_fail_fast();
                }
                #[cfg(black_steam)]
                if own == Own::SteamContext && self.sys.steam_ready() {
                    if self.depth >= 16 {
                        return Err("Steam callback depth".into());
                    }
                    let data = self.cpu.gpr[1];
                    let word = u64::from(crate::wow::word());
                    self.image.writable(data, 3 * word as usize)?;
                    let sp = self.cpu.gpr[4];
                    let object = data + 2 * word;
                    if self.image.read_word(data + word)? != 1 || self.image.read_word(object)? == 0
                    {
                        let frame = sp.checked_sub(48).ok_or("Steam stack")?;
                        self.image.put64(frame, RETURN)?;
                        self.cpu.gpr[4] = frame;
                        self.cpu.gpr[1] = object;
                        self.ip = self.image.read_word(data)?;
                        if word == 4 {
                            self.ip = self.steam_callback(self.ip, None);
                        }
                        self.depth += 1;
                        self.dispatch()?;
                        self.depth -= 1;
                        if word == 4 {
                            self.image.put32(data + word, 1)?;
                        } else {
                            self.image.put64(data + word, 1)?;
                        }
                    }
                    self.cpu.gpr[4] = sp + 8;
                    self.cpu.gpr[0] = object;
                    self.ip = ret;
                    continue;
                }
                if own == Own::Jump {
                    self.jump_context(ret, op == Some("longjmp"))?;
                    continue;
                }
                if own == Own::SteamEvent {
                    self.steam_event_api(name)?
                } else if own == Own::Threadpool {
                    if let Some(wait) = self.threadpool(op.unwrap())? {
                        self.ip = ret;
                        self.rotate(Some(wait), Switch::Wait)?;
                        continue;
                    }
                } else if own == Own::Spawn {
                    self.spawn(op.unwrap(), ret)?
                } else if own == Own::ExitThread {
                    if self.exit_import(op.unwrap())? {
                        break;
                    }
                    continue;
                } else if let Own::Priority(set) = own {
                    self.priority(set)?
                } else if let Own::Suspend(suspend) = own {
                    self.suspend_thread(suspend)?
                } else if own == Own::ThreadContext {
                    self.thread_context(op.unwrap())?
                } else if own == Own::ExceptionFilter {
                    self.top_exception_filter()?
                } else if own == Own::Search {
                    self.search_guest()?
                } else if own == Own::Sort {
                    // An address that the program asked for, not an import.
                    self.ip = self.sys.guest_sort(&mut self.image)?;
                    continue;
                } else if own == Own::CrtControl {
                    self.crt_control(op.unwrap())?;
                } else if own == Own::CrtExit {
                    if self.trace || self.api_trace {
                        eprintln!("call {name} from {ret:#x} {:#x}", self.cpu.gpr[1]);
                    }
                    self.crt_exit(op.unwrap())?;
                } else if own == Own::ExitTable {
                    if self.depth >= 16 {
                        return Err("callback nesting limit".into());
                    }
                    let table = self.cpu.gpr[1];
                    let sp = self.cpu.gpr[4];
                    let frame = sp.checked_sub(48).ok_or("callback stack underflow")?;
                    while let Some(callback) = self.sys.on_exit.get_mut(&table).and_then(Vec::pop) {
                        self.image.put64(frame, RETURN)?;
                        self.cpu.gpr[4] = frame;
                        self.ip = callback;
                        self.depth += 1;
                        self.dispatch()?;
                        self.depth -= 1;
                    }
                    self.cpu.gpr[4] = sp + 8;
                    self.cpu.gpr[0] = if self.sys.on_exit.remove(&table).is_some() {
                        0
                    } else {
                        u32::MAX as u64
                    };
                } else if let Own::Initializers(checked) = own {
                    self.initializers(checked)?
                } else {
                    let math = if self.sys.math_handler != 0
                        && matches!(
                            crate::win::byte_import(name),
                            Some(("api-ms-win-crt-math-l1-1-0.dll" | "ucrtbase.dll", _))
                        ) {
                        crt::Math::capture(op.unwrap(), &self.cpu, &self.image)?
                    } else {
                        None
                    };
                    let local_vk = matches!(route, Route::VulkanImport)
                        && self.sys.vulkan_import(
                            &mut self.image,
                            &mut self.cpu,
                            op.ok_or("invalid vulkan-1 import")?,
                            self.trace || self.api_trace,
                        )?;
                    if matches!(route, Route::Unbound) {
                        self.sys.unbound(
                            name,
                            &mut self.cpu,
                            &mut self.image,
                            self.trace || self.api_trace,
                        )?;
                    } else if !local_vk {
                        let stack = self.cpu.gpr[4];
                        let _long = crate::timeline::Call::new(name);
                        let asked = kind.ask.map(|ask| ask.about(&self.cpu));
                        self.image.missed.set(0);
                        let mut answer = self.sys.call(
                            name,
                            &mut self.cpu,
                            &mut self.image,
                            self.trace || self.api_trace,
                            self.source.unwrap_or_default(),
                        );
                        let missed = self.image.missed.get();
                        if missed != 0 && self.sys.reveal_for(&mut self.image, missed)? {
                            self.cpu.gpr[4] = stack;
                            answer = self.sys.call(
                                name,
                                &mut self.cpu,
                                &mut self.image,
                                self.trace || self.api_trace,
                                self.source.unwrap_or_default(),
                            );
                        }
                        if let Err(cause) = answer {
                            self.sys
                                .survey(name, cause, &mut self.cpu, &mut self.image, stack)?;
                        } else if let Some(asked) = asked {
                            let value = self.cpu.gpr[0];
                            self.sys.glance.learn(asked, value, &self.image);
                        }
                    }
                    if matches!(own, Own::FreeSlots | Own::DeleteFiber) {
                        self.fls_callbacks(false)?;
                    }
                    if let Some(math) = math {
                        self.crt_math(math)?;
                    }
                    if self.sys.wave_changed() {
                        self.drive_wave()?;
                    }
                    #[cfg(any(target_os = "android", black_mac_vulkan))]
                    if self.finish_graphics_frame()? {
                        limit = self.limit.min(self.samples.next);
                    }
                    if let Some(history) = self.recent.as_mut() {
                        history.storage(self.calls - 1, op, ret, &self.cpu);
                    }
                    if self.scheduler.blocked != 0
                        && let Some(ConditionOp::Wake { all, by_address }) = kind.condition
                    {
                        self.scheduler.notify_condition(
                            self.cpu.gpr[1],
                            all,
                            by_address,
                            self.blocks,
                        );
                    }
                    if let Some(callback) = self.sys.windows.pending.take() {
                        self.deliver_window(callback)?;
                    }
                    if std::mem::take(&mut self.sys.sync.deliver_apcs) {
                        self.ip = ret;
                        let removed =
                            (op == Some("GetQueuedCompletionStatusEx")).then_some(self.cpu.gpr[9]);
                        self.start_apc(removed)?;
                        continue;
                    }
                    if self.sys.sync.once_callback {
                        self.sys.sync.once_callback = false;
                        self.call_once()?;
                        continue;
                    }
                    if let Some(wait) = self.sys.sync.pending.take() {
                        if wait.retry_import() {
                            self.cpu.gpr[4] -= 8;
                        } else {
                            self.ip = ret;
                        }
                        self.rotate(Some(wait), Switch::Wait)?;
                        continue;
                    }
                    if std::mem::take(&mut self.sys.sync.yielding) && self.can_yield() {
                        self.ip = ret;
                        let before = self.scheduler.switches;
                        let switch = name.ends_with("!SwitchToThread");
                        if !name.ends_with("!NtYieldExecution") {
                            self.cpu.gpr[0] = switch as u64;
                        }
                        self.rotate(None, Switch::Yield)?;
                        if switch
                            && before == self.scheduler.switches
                            && self.scheduler.rotation.is_none()
                        {
                            self.cpu.gpr[0] = 0;
                        }
                        continue;
                    }
                    if std::mem::take(&mut self.sys.sync.wake) && self.scheduler.blocked > 0 {
                        self.scheduler.until = self.blocks;
                    }
                    if let Some(request) = self.sys.libraries.pending.take()
                        && self.finish_library(request)?
                    {
                        continue;
                    }
                }
                if let Some(tape) = &mut self.benchmark {
                    match name.split_once('!').map(|p| p.1) {
                        Some(
                            "GetSystemTimeAsFileTime"
                            | "GetSystemTimePreciseAsFileTime"
                            | "QueryPerformanceCounter",
                        ) => {
                            let addr = self.cpu.gpr[1];
                            let value = tape.sample(ret, self.image.read64(addr)?)?;
                            self.image.put64(addr, value)?
                        }
                        Some("GetThreadTimes" | "GetProcessTimes") if self.cpu.gpr[0] != 0 => {
                            for p in [
                                self.cpu.gpr[2],
                                self.cpu.gpr[8],
                                self.cpu.gpr[9],
                                self.image.read64(self.cpu.gpr[4] + 32)?,
                            ] {
                                let value = tape.sample(ret, self.image.read64(p)?)?;
                                self.image.put64(p, value)?;
                            }
                        }
                        Some("GetSystemTime" | "GetLocalTime") => {
                            let addr = self.cpu.gpr[1];
                            for p in [addr, addr + 8] {
                                let value = tape.sample(ret, self.image.read64(p)?)?;
                                self.image.put64(p, value)?;
                            }
                        }
                        Some(
                            "GetTickCount"
                            | "GetTickCount64"
                            | "timeGetTime"
                            | "_Query_perf_counter",
                        ) => self.cpu.gpr[0] = tape.sample(ret, self.cpu.gpr[0])?,
                        _ => {}
                    }
                }
                self.table.sync(&self.image);
                self.ip = ret;
                // Only the immediately following dispatch may reuse an already validated link.
                resume = self.chain && !self.trace;
                continue;
            }
            let concurrent = self.scheduler.concurrent;
            let exclusive = self.cpu.trap == 11;
            if exclusive {
                self.stop_jit();
                self.cpu.trap = 0;
            }
            let deadline = if self.depth != 0 {
                limit
            } else {
                limit.min(self.scheduler.until)
            };
            let tier2 = self
                .tier2
                .as_mut()
                .is_some_and(|f| !f.route_import(self.ip, &self.image, &self.cpu))
                && !exclusive
                && self.cpu.dirty == 0
                && self.chain
                && !self.trace
                && !self.api_trace
                && !self.split_stores
                && self.profile.is_none()
                && self.recent.is_none();
            let enable_imports = tier2
                && if narrow || concurrent && crate::jit2::parallel() {
                    self.jit_enabled()
                } else {
                    !concurrent && self.tier2_imports_enabled()
                };
            let service = enable_imports && concurrent && (self.wait_service() || child);
            if tier2 {
                let flow = self.tier2.as_mut().unwrap();
                flow.set_tso(concurrent || self.scheduler.created != 0);
                flow.set_unbounded(!concurrent && deadline == u64::MAX);
                self.cpu.fast.kernel = 0;
                self.cpu.concurrent = u64::from(concurrent);
                self.cpu.avx = self.avx;
                self.cpu.pause_switch =
                    self.depth == 0 && !concurrent && self.scheduler.until != u64::MAX;
                // Parallel hosts receive an interrupt for a real stop request.
                // Honor scheduler, child and instrumentation deadlines directly.
                self.cpu.remaining = deadline - self.blocks;
            }
            let lanes = concurrent
                && self.depth == 0
                && !exclusive
                && crate::jit2::parallel()
                && self.tier2.is_some()
                && self.jit_enabled()
                && self.cpu.dirty == 0
                && !self.split_stores;
            let mut lane_imports = false;
            let stats = self.instrumented();
            if lanes {
                lane_imports = self.prepare_imports();
                let flow = self.tier2.as_mut().unwrap();
                flow.lane_imports(stats, &self.sys.libraries.redirects);
                flow.lane_install(&self.image, &self.cpu, &mut self.table, &mut self.compiled)?;
            }
            if tier2
                && concurrent
                && self.depth == 0
                && let Some(flow) = &mut self.tier2
                && let Some(job) = flow.promotion_job(&self.image, self.ip, &mut self.table)
            {
                return Ok(Boundary::Host(job));
            }
            if tier2
                && crate::jit2::flow::check::enabled()
                && let Some(flow) = &mut self.tier2
                && let Some(next) =
                    flow.check(&mut self.image, &mut self.cpu, self.ip, &mut self.table)?
            {
                self.ip = next;
                continue;
            }
            if tier2
                && let Some(flow) = &mut self.tier2
                && let Some(mut flight) = flow.prepare(
                    &mut self.image,
                    &mut self.cpu,
                    self.ip,
                    &mut self.table,
                    &mut self.pages,
                    &mut self.compiled,
                )?
            {
                let imported = enable_imports && (lanes || narrow || flow.has_imports());
                if lanes {
                    flow.lanes(&mut flight, &self.table);
                    self.cpu.remaining = flow.lane_quota(self.cpu.remaining);
                }
                if imported {
                    #[cfg(any(target_os = "android", black_mac_vulkan))]
                    self.sys.hold_graphics(concurrent && self.depth != 0);
                    self.fast
                        .prepare(&mut self.cpu, &mut self.sys, &mut self.image);
                    self.cpu.fast.service = service;
                    self.cpu.fast.nested = self.depth != 0;
                    self.cpu.fast.solo = self.scheduler.created == 0 && !concurrent;
                    self.cpu.concurrent = u64::from(concurrent);
                    if narrow {
                        crate::wow::attach_gates(
                            &mut self.bridge,
                            &self.sys.libraries.redirects,
                            &mut self.cpu,
                            stats,
                        );
                    }
                }
                if lanes {
                    let imports = &self.table.imports;
                    imports.enter(&mut self.cpu, lane_imports, stats);
                    imports.enter_lanes(&mut self.cpu, stats);
                }
                if concurrent && self.depth == 0 {
                    return Ok(Boundary::Tier2(flight));
                }
                let budget = self.cpu.remaining;
                let guard = self
                    .cancel
                    .as_ref()
                    .map(|c| unsafe { c.register(flight.interrupt()) });
                let next = unsafe { flight.run() };
                transitions::flight(2, self.ip, next, self.cpu.jit.calls);
                drop(guard);
                if flow.complete(self.image.tid, &mut self.cpu, next) {
                    self.blocks += budget - self.cpu.remaining;
                    self.steps = self.cpu.steps;
                    self.finish_native(next, false)?;
                    continue;
                }
                if imported {
                    self.jit_leave(next);
                    self.finish_fast()?;
                }
                #[cfg(any(target_os = "android", black_mac_vulkan, test))]
                if self.returns >= self.samples.next_exit {
                    self.sample_exit(next, true);
                }
                self.blocks += budget - self.cpu.remaining;
                self.steps = self.cpu.steps;
                self.ip = next;
                if self.cpu.trap & 255 == crate::jit2::service::TAG {
                    self.service()?;
                } else if self.cpu.trap == 4 {
                    self.cpu.trap = 0;
                    if self.cpu.pause_switch {
                        self.rotate(None, Switch::Pause)?;
                    }
                }
                continue;
            }
            let tier2 = tier2 && !self.tier2.as_ref().unwrap().native_import(self.ip);
            let jit =
                self.prepare_imports() || lane_imports || lanes || narrow && self.jit_enabled();
            let stats = self.instrumented();
            let linked = !tier2 && returning && self.table.can_resume(self.ip, &self.image);

            let bytes = if linked {
                &[][..]
            } else {
                match self.image.code(self.ip) {
                    Ok(bytes) => bytes,
                    Err(_) => {
                        self.execute_fault(self.ip)?;
                        continue;
                    }
                }
            };
            let block = if linked {
                None
            } else if let Some(b) = self.cache.get(&self.ip).filter(|b| {
                bytes.starts_with(&b.bytes)
                    || fetch::spans_match(&self.image, self.ip, bytes, &b.bytes)
            }) {
                Some(b)
            } else {
                let mut decoder = Decoder::with_ip(64, bytes, self.ip, DecoderOptions::NONE);
                let mut i = decoder.decode();
                let joined;
                let bytes = if decoder.last_error() == iced_x86::DecoderError::NoMoreBytes {
                    (joined, i) = match fetch::complete(&self.image, self.ip, bytes) {
                        Ok(decoded) => decoded,
                        Err(address) => {
                            self.execute_fault(address)?;
                            continue;
                        }
                    };
                    &joined[..i.len()]
                } else {
                    bytes
                };
                if let Some((status, pc)) = instruction_exception(&i) {
                    self.blocks += 1;
                    if let Some(p) = self.profile.as_mut() {
                        p.interpreted(self.ip, i.mnemonic());
                    }
                    if status == 0xc0000409 {
                        return self.fast_fail();
                    }
                    if i.mnemonic() == Mnemonic::Int
                        && i.immediate8() == 0x2d
                        && matches!(self.cpu.gpr[0], 1 | 3..=5)
                    {
                        self.ip = pc;
                        continue;
                    }
                    if self.vectored_exception(status, pc)? {
                        continue;
                    }
                    return Err(format!("unhandled guest exception {status:#x}: {i}"));
                }
                if far_transfer(&i) {
                    self.blocks += 1;
                    if let Some(p) = self.profile.as_mut() {
                        p.interpreted(self.ip, i.mnemonic());
                    }
                    self.far_branch(&i)?;
                    continue;
                }
                if strings::compare(&i) {
                    self.blocks += 1;
                    if let Some(p) = self.profile.as_mut() {
                        p.interpreted(self.ip, i.mnemonic());
                    }
                    // Each completed comparison has already advanced the registers.
                    if self.sys.read_with_images(&mut self.image, |image| {
                        strings::execute(&mut self.cpu, image, &i)
                    })? {
                        self.ip = i.next_ip();
                    }
                    continue;
                }
                if arm::string_store(&i) {
                    let w = i.memory_size().size();
                    let repeated = i.has_rep_prefix() || i.has_repne_prefix();
                    let count = if repeated { self.cpu.gpr[1] } else { 1 };
                    // As on a processor, a long repetition can stop part way
                    // with its registers updated and go on from there.
                    let part = count.min((STRING_PART / w) as u64);
                    if count > 0 {
                        let n = w * part as usize;
                        let reverse = self.cpu.user_flags & Cpu::DF != 0;
                        let back = if reverse { (n - w) as u64 } else { 0 };
                        let step = if reverse {
                            0u64.wrapping_sub(n as u64)
                        } else {
                            n as u64
                        };
                        let dest = self.cpu.gpr[7].wrapping_sub(back);
                        let pos = self.image.writable(dest, n)?;
                        let ordered =
                            crate::tso::for_threads(self.scheduler.created != 0 || concurrent) != 0;
                        if ordered {
                            std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
                        }
                        if i.op1_kind() == iced_x86::OpKind::MemorySegRSI {
                            let source = self.cpu.gpr[6]
                                .wrapping_add(self.cpu.segment_base(i.segment_prefix()))
                                .wrapping_sub(back);
                            let src = self.sys.read_with_images(&mut self.image, |image| {
                                image.offset(source, n)
                            })?;
                            let shared = self.image.has_shared_alias(source)
                                && self.image.has_shared_alias(dest);
                            if reverse && (shared || pos < src && src < pos + n) {
                                for j in (0..n).step_by(w).rev() {
                                    self.image.mem.copy_within(src + j..src + j + w, pos + j)
                                }
                            } else if !reverse && (shared || src < pos && pos < src + n) {
                                for j in (0..n).step_by(w) {
                                    self.image.mem.copy_within(src + j..src + j + w, pos + j)
                                }
                            } else {
                                self.image.mem.copy_within(src..src + n, pos)
                            }
                            self.cpu.gpr[6] = self.cpu.gpr[6].wrapping_add(step);
                        } else {
                            let bytes = &self.cpu.gpr[0].to_le_bytes()[..w];
                            let dest = &mut self.image.mem[pos..pos + n];
                            if bytes.iter().all(|&b| b == bytes[0]) {
                                dest.fill(bytes[0])
                            } else {
                                for chunk in dest.chunks_exact_mut(w) {
                                    chunk.copy_from_slice(bytes)
                                }
                            }
                        }
                        if ordered {
                            std::sync::atomic::fence(std::sync::atomic::Ordering::SeqCst);
                        }
                        self.cpu.gpr[7] = self.cpu.gpr[7].wrapping_add(step);
                        if repeated {
                            self.cpu.gpr[1] = count - part
                        }
                    }
                    self.blocks += 1;
                    if let Some(p) = self.profile.as_mut() {
                        p.interpreted(self.ip, i.mnemonic());
                    }
                    if part == count {
                        self.ip = i.next_ip();
                    }
                    continue;
                }
                if i.mnemonic() == Mnemonic::Xgetbv && self.avx && self.cpu.gpr[1] as u32 == 0 {
                    self.blocks += 1;
                    self.cpu.gpr[0] = 7;
                    self.cpu.gpr[2] = 0;
                    if let Some(p) = self.profile.as_mut() {
                        p.interpreted(self.ip, i.mnemonic());
                    }
                    self.ip = i.next_ip();
                    continue;
                }
                if matches!(i.mnemonic(), Mnemonic::Rdtsc | Mnemonic::Rdtscp) {
                    self.read_clock(i.mnemonic() == Mnemonic::Rdtscp)?;
                    if let Some(p) = self.profile.as_mut() {
                        p.interpreted(self.ip, i.mnemonic());
                    }
                    self.ip = i.next_ip();
                    self.blocks += 1;
                    continue;
                }
                if matches!(
                    i.mnemonic(),
                    Mnemonic::Cpuid | Mnemonic::Rdpid | Mnemonic::Rdrand | Mnemonic::Rdseed
                ) {
                    self.blocks += 1;
                    match i.mnemonic() {
                        Mnemonic::Rdpid => {
                            self.cpu.gpr[i.op0_register().number()] = self.processor_id()
                        }
                        Mnemonic::Rdrand | Mnemonic::Rdseed => {
                            self.random_word(i.op0_register())?
                        }
                        _ => self.cpuid(),
                    }
                    if let Some(p) = self.profile.as_mut() {
                        p.interpreted(self.ip, i.mnemonic());
                    }
                    self.ip = i.next_ip();
                    continue;
                }
                #[cfg(any(target_os = "android", black_mac_vulkan))]
                let started = self.sys.load.as_ref().map(|_| std::time::Instant::now());
                let _trace = crate::recorder::span(66, self.ip, "");
                let fallback = self
                    .tier2
                    .as_mut()
                    .filter(|_| {
                        !concurrent
                            && !self.split_stores
                            && self.chain
                            && !self.api_trace
                            && self.profile.is_none()
                            && self.recent.is_none()
                    })
                    .and_then(|flow| flow.baseline());
                if let Some(batch) = fallback.as_ref().and_then(|f| f.take(self.ip, bytes)) {
                    let block = batch.publish_one(&mut self.pages)?;
                    if let Some(f) = fallback {
                        f.record(self.ip, &block.bytes);
                    }
                    self.install_block(self.ip, block);
                } else {
                    crate::jit2::aot::guest_baseline();
                    let mode = crate::tso::for_threads(self.scheduler.created != 0 || concurrent);
                    let batch = crate::tso::with_mode(mode, || {
                        arm::translate(
                            self.ip,
                            bytes,
                            self.split_stores,
                            &mut self.pages,
                            &mut self.table,
                            &self.cache,
                        )
                    })?;
                    // Install the requested block last so FIFO eviction cannot discard it.
                    // Only the block verified at the current IP may be linked and executed.
                    let record = fallback.is_some();
                    for (address, block) in batch.rev() {
                        if record
                            && let Some(f) = self.tier2.as_mut().and_then(|flow| flow.baseline())
                        {
                            f.record(address, &block.bytes);
                        }
                        self.install_block(address, block);
                    }
                }
                self.table.unlink(self.ip);
                #[cfg(any(target_os = "android", black_mac_vulkan))]
                if let (Some(start), Some(load)) = (started, &mut self.sys.load) {
                    let elapsed = start.elapsed();
                    load.frame12.translate(elapsed);
                    load.frame11.translate(elapsed);
                }
                Some(&self.cache[&self.ip])
            };
            if jit {
                #[cfg(any(target_os = "android", black_mac_vulkan))]
                self.sys
                    .hold_graphics(concurrent && (self.depth != 0 || exclusive));
                self.fast
                    .prepare(&mut self.cpu, &mut self.sys, &mut self.image);
                self.cpu.fast.service = self.wait_service() || child;
                self.cpu.fast.nested = self.depth != 0;
                self.cpu.fast.solo = self.scheduler.created == 0 && !concurrent;
                self.table.imports.enter(&mut self.cpu, jit, stats);
                if narrow {
                    self.cpu.concurrent = u64::from(concurrent && !exclusive);
                    crate::wow::attach_gates(
                        &mut self.bridge,
                        &self.sys.libraries.redirects,
                        &mut self.cpu,
                        stats,
                    );
                }
                if lanes {
                    self.table.imports.enter_lanes(&mut self.cpu, stats);
                }
            }
            self.cpu.concurrent = u64::from(concurrent && !exclusive);
            self.cpu.remaining = if exclusive || !self.chain || self.trace {
                1
            } else {
                deadline - self.blocks
            };
            let before = self.cpu.steps;
            if tier2 && !lanes {
                self.cpu.remaining = self
                    .tier2
                    .as_ref()
                    .unwrap()
                    .slice(self.ip, self.cpu.remaining);
            }
            let mut budget = self.cpu.remaining;
            let invocation = if let Some(b) = block {
                if self.trace && self.blocks <= 256 {
                    eprintln!("{:x} +{} {:x?}", self.ip, b.count, &self.cpu.gpr[..9]);
                }
                let linkable = self.cpu.dirty == 0
                    && self
                        .table
                        .track(&self.image, self.ip..self.ip + b.bytes.len() as u64);
                if !linkable {
                    // Mixed pages stay writable. Exit after a store and compare guest
                    // bytes again before executing another block on this page.
                    self.cpu.dirty = 1;
                    self.cpu.remaining = 1;
                    budget = 1;
                }
                if linkable && self.chain && !self.trace {
                    self.table.publish(b.code.link(self.ip));
                    if concurrent {
                        // Each thread links on its own. What follows was translated
                        // along with this block, and the thread will want it next.
                        const AHEAD: usize = 8;
                        let mut next = self.ip + b.bytes.len() as u64;
                        for _ in 0..AHEAD {
                            let Some(b) = self.cache.get(&next) else {
                                break;
                            };
                            let range = next..next + b.bytes.len() as u64;
                            if !self
                                .image
                                .code(next)
                                .is_ok_and(|bytes| bytes.starts_with(&b.bytes))
                                || !self.table.track(&self.image, range.clone())
                            {
                                break;
                            }
                            self.table.publish(b.code.link(next));
                            next = range.end;
                        }
                    }
                    if tier2 && self.tier2.as_ref().unwrap().baseline_only(self.ip) {
                        self.table.allow_bridge(self.ip);
                    }
                }
                if linkable && concurrent && self.depth == 0 && !exclusive {
                    return Ok(Boundary::Jit);
                }
                let code = if linkable || self.split_stores {
                    &b.code
                } else {
                    if b.mixed.get().is_none() {
                        crate::jit2::aot::guest_baseline();
                    }
                    if let Some(code) = b.mixed.get() {
                        code.as_ref()
                    } else {
                        let mode =
                            crate::tso::for_threads(self.scheduler.created != 0 || concurrent);
                        crate::tso::with_mode(mode, || {
                            b.through_store(self.ip, &mut self.pages, &mut self.table)
                        })?
                    }
                };
                code.prepare(&mut self.cpu, &mut self.image, &self.table)
            } else if concurrent && self.depth == 0 && !exclusive {
                return Ok(Boundary::Jit);
            } else {
                self.table.prepare(self.ip, &mut self.cpu, &mut self.image)
            };
            // Single-threaded, nested callback or an exclusive retry. The
            // dispatcher's borrow keeps all invocation inputs alive here.
            let guard = self
                .cancel
                .as_ref()
                .map(|c| unsafe { c.register(invocation.interrupt()) });
            let ip = unsafe { invocation.run() };
            transitions::flight(1, self.ip, ip, self.cpu.jit.calls);
            drop(guard);
            if let Some(flow) = &mut self.tier2 {
                // Preserve the exit block of a trained native continuation.
                // Otherwise repeated calls lose its link on every return.
                if self.cpu.jit.calls != 0 && (!tier2 || self.cpu.jit.fused) {
                    flow.native_successor(self.ip);
                    flow.native_successor(ip);
                }
                let steps = self.cpu.steps.wrapping_sub(before);
                if tier2 {
                    let runs = budget - self.cpu.remaining;
                    flow.fallback(self.ip, ip, &mut self.cpu, steps, runs);
                } else {
                    crate::jit2::stats::fallback(steps);
                }
            }
            if !concurrent {
                self.cpu.remaining += deadline - self.blocks - budget;
                self.blocks = deadline - self.cpu.remaining;
            } else {
                self.blocks += budget - self.cpu.remaining;
            }
            self.steps = self.cpu.steps;
            // PAUSE returns after exactly one instruction. A previously linked
            // read-only successor can use the same guarded lookup as an import.
            resume = self.cpu.trap == 4 && self.chain && !self.trace;
            self.finish_native(ip, false)?;
        }
        Ok(Boundary::Done(self.cpu.gpr[0]))
    }

    #[inline(always)]
    fn finish_native(&mut self, ip: u64, _tier2: bool) -> Result<()> {
        self.jit_leave(ip);
        self.finish_fast()?;
        #[cfg(any(target_os = "android", black_mac_vulkan, test))]
        if self.samples.next_exit != u64::MAX {
            self.sample_exit(ip, _tier2);
        }
        if let Some(p) = self.profile.as_mut() {
            p.exit(
                ip,
                &self.cpu,
                self.chain && !self.trace,
                &self.table,
                &self.cache,
                &self.image,
            );
        }
        if self.cpu.dirty != 0 {
            self.cpu.dirty = 0
        }
        if self.cpu.trap & 255 == crate::jit2::service::TAG {
            self.ip = ip;
            return self.service();
        }
        if self.cpu.trap == 4 {
            self.cpu.trap = 0;
            self.ip = ip;
            if self.depth == 0 && !self.scheduler.concurrent && self.scheduler.until != u64::MAX {
                self.rotate(None, Switch::Pause)?;
            }
            return Ok(());
        }
        if self.cpu.trap != 0 {
            self.steps += self.cpu.completed;
            self.ip = ip;
            if self.cpu.trap & !31 == arm::division::WIDE_DIV {
                let advance = self.cpu.wide_division();
                self.cpu.fault = 0;
                if let Some(len) = advance {
                    self.ip = ip.wrapping_add(len);
                    self.steps += 1;
                    self.cpu.steps = self.steps;
                    self.cpu.trap = 0;
                    self.cpu.completed = 0;
                    return Ok(());
                }
                self.cpu.trap = 2;
            }
            if self.cpu.trap == 11 {
                // Retry an unaligned locked RMW under exclusive ownership.
                self.cpu.steps = self.steps;
                self.cpu.completed = 0;
                return Ok(());
            }
            if self.cpu.trap == 12 {
                self.cpu.trap = 0;
                self.steps += 1;
                self.cpu.steps = self.steps;
                self.cpu.completed = 0;
                if let Some(code) = self.legacy(ip)?
                    && !self.vectored_exception(code, self.ip)?
                {
                    return Err(format!("unhandled exception {code:#x}"));
                }
                return Ok(());
            }
            if self.cpu.trap == 8 {
                return Err("unmasked SIMD exception".into());
            }
            if self.cpu.trap == 9 {
                return Err("invalid XRSTOR state".into());
            }
            if self.cpu.trap == 10 {
                let value = self.cpu.fault;
                self.cpu.trap = 0;
                self.cpu.steps = self.steps;
                self.cpu.completed = 0;
                if self.vectored_exception(0xc0000005, ip)? {
                    return Ok(());
                }
                return Err(format!("invalid segment value {value:#x}"));
            }
            if self.cpu.trap == 7 {
                return Err("invalid MXCSR in FXRSTOR".into());
            }
            if self.cpu.trap == 6 {
                return Err("unsupported x64 trap or alignment-check flag".into());
            }
            if self.cpu.trap == 5 {
                return Err("unmasked x87 exception".into());
            }
            if self.cpu.trap == 2 {
                self.cpu.trap = 0;
                self.cpu.steps = self.steps;
                self.cpu.completed = 0;
                if self.vectored_exception(0xc0000094, ip)? {
                    return Ok(());
                }
                return Err("division by zero or quotient overflow".into());
            }
            if self.cpu.trap == 1 {
                let fault = self.cpu.fault;
                let address = match self.cpu.fault_address {
                    0 => fault,
                    va => va,
                };
                let write = self.cpu.fault_write;
                if write
                    && self.image.writable(address, 1).is_ok()
                    && self.image.code_watch().note_write_fault(address)
                {
                    // A writer outside the faulting page can keep its links:
                    // all affected successors are retired before retrying.
                    let page_size = crate::pe::arena::page_size() as u64;
                    let page = address & !(page_size - 1);
                    let length = self.cache.get(&ip).map_or(1024, |b| b.bytes.len() as u64);
                    self.invalidate_code(address..address + 1);
                    self.cpu.steps = self.steps;
                    self.cpu.trap = 0;
                    self.cpu.fault = 0;
                    self.cpu.fault_address = 0;
                    self.cpu.fault_write = false;
                    self.cpu.completed = 0;
                    self.cpu.dirty =
                        u64::from(ip < page + page_size && ip.saturating_add(length) > page);
                    return Ok(());
                }
                // The first look at a library that Black imitates. Another thread
                // may have been faster.
                if !write
                    && self.sys.reveal(&mut self.image, address)?
                    && self.image.offset(address, 1).is_ok()
                {
                    self.cpu.steps = self.steps;
                    self.cpu.trap = 0;
                    self.cpu.fault = 0;
                    self.cpu.fault_address = 0;
                    self.cpu.completed = 0;
                    self.table.sync(&self.image);
                    return Ok(());
                }
                let guard = self.sys.consume_guard(&mut self.image, address)?;
                let (completed, steps) = (self.cpu.completed, self.cpu.steps);
                self.cpu.steps = self.steps;
                self.cpu.trap = 0;
                self.cpu.fault = 0;
                self.cpu.fault_address = 0;
                self.cpu.fault_write = false;
                self.cpu.completed = 0;
                self.table.sync(&self.image);
                let status = if guard { 0x80000001 } else { 0xc0000005 };
                if self.vectored_record(status, ip, Some((u8::from(write), address)))? {
                    return Ok(());
                }
                self.cpu.trap = 1;
                self.cpu.completed = completed;
                self.cpu.steps = steps;
                self.cpu.fault = fault;
                self.cpu.fault_address = address;
                self.cpu.fault_write = write;
                if guard {
                    return Err(format!("guard page {address:#x} (0x80000001)"));
                }
            }
            self.tell_fault(ip);
            if self.recent.is_some() {
                let va = self.cpu.fault;
                for w in self
                    .image
                    .windows
                    .iter()
                    .filter(|w| {
                        w.start <= va.saturating_add(32)
                            && w.start + w.size >= va.saturating_sub(32)
                    })
                    .take(3)
                {
                    eprintln!(
                        "compat mapping start={:#x} size={:#x} protection={:#x}",
                        w.start, w.size, w.protection
                    );
                }
            }
            return Err(format!("memory access {:#x}", self.cpu.fault));
        }

        self.ip = ip;
        Ok(())
    }

    /// Where the program died: the instruction, the function whose number it took
    /// for an address, and who called.
    #[cold]
    fn tell_fault(&self, ip: u64) {
        let site = |ip| self.sys.fault_site(&self.image, ip);
        let va = self.cpu.fault;
        let op = self.image.code(ip).map_or_else(
            |_| "?".into(),
            |code| {
                let op = Decoder::with_ip(64, code, ip, DecoderOptions::NONE).decode();
                op.to_string()
            },
        );
        eprintln!(
            "compat fault trap={} tid={} depth={} ip={ip:#x} site={} op={op} address={va:#x}",
            self.cpu.trap,
            self.image.tid,
            self.depth,
            site(ip).unwrap_or_else(|| "?".into()),
        );
        let token = va & !15;
        let named = self.image.imports.get(&token);
        if let Some(name) = named.or_else(|| self.sys.functions.get(&token)) {
            eprintln!("compat fault reads the entry of {name}");
        }
        let callers: Vec<_> = (0..128)
            .filter_map(|i| {
                let at = self.cpu.gpr[4].checked_add(8 * i)?;
                self.image.read64(at).ok()
            })
            .filter(|&ip| self.image.code(ip).is_ok())
            .filter_map(site)
            .take(8)
            .collect();
        eprintln!("compat fault callers={}", callers.join(","));
    }
}

#[test]
fn terminate_process_only_stops_the_current_guest_and_preserves_status() {
    use crate::pe::IMPORTS;
    for handle in [0, 1234, u64::MAX - 1, u64::MAX] {
        let mut code = vec![0x48, 0xb9];
        code.extend(handle.to_le_bytes());
        code.extend([0x48, 0xba]);
        code.extend(0x12345678fedcba98_u64.to_le_bytes());
        code.extend([0x48, 0xb8]);
        code.extend(IMPORTS.to_le_bytes());
        code.extend([0xff, 0xd0, 0xc3]);
        let mut vm = crate::tests::vm(&code);
        vm.image
            .imports
            .insert(IMPORTS, "kernel32.dll!TerminateProcess".into());
        if handle == u64::MAX {
            vm.sys.tls_atexit = Some(1);
            assert_eq!(vm.run(), Ok(0xfedcba98));
            assert_eq!(vm.cpu.gpr[0], 0xfedcba98);
            assert_eq!(vm.ip, RETURN);
        } else {
            assert_eq!(vm.run(), Ok(0));
            assert_eq!(vm.image.read64(vm.image.teb + 0x68).unwrap() as u32, 6);
        }
    }
}

#[test]
fn tls_callback_reads_normalized_process_parameters_before_entry() {
    let mut vm = crate::tests::vm(&[
        0x8b, 0x05, 0x3a, 0, 0, 0, 0xc3, // entry returns the flag saved at +64
        0x65, 0x48, 0x8b, 4, 0x25, 0x30, 0, 0, 0, // TEB
        0x48, 0x8b, 0x40, 0x60, 0x48, 0x8b, 0x40, 0x20, // PEB -> ProcessParameters
        0x8b, 0x40, 8, 0x89, 5, 0x1f, 0, 0, 0, 0xc3,
    ]);
    vm.image.tls.push(vm.image.entry + 7);
    assert_eq!(vm.run(), Ok(1));
}

#[test]
fn fxsave_across_fragmented_private_pages_checks_entire_area() {
    for protection in [1, 2, 4] {
        let mut vm = crate::tests::vm(&[0x0f, 0xae, 0x03, 0xc3]);
        let img = &mut vm.image;
        let base = vm.sys.virtual_alloc(img, 0, 1 << 34, 0x2000, 4).unwrap();
        let edge = base + (1 << 20);
        assert_eq!(
            vm.sys.virtual_alloc(img, base, 1 << 20, 0x1000, 4),
            Ok(base)
        );
        let neighbor = vm.sys.virtual_alloc(img, 0, 4096, 0x3000, 4).unwrap();
        img.put64(neighbor, 0x1234).unwrap();
        assert_eq!(
            vm.sys.virtual_alloc(img, edge, 4096, 0x1000, protection),
            Ok(edge)
        );
        img.put64(edge - 256, 0xaaaa).unwrap();
        assert_eq!(img.writable(edge - 256, 512).is_ok(), protection == 4);
        vm.cpu.gpr[3] = edge - 256;
        vm.cpu.ymm[15] = [37, 42, 0, 0];
        let result = vm.run();
        assert_eq!(result.is_ok(), protection == 4, "{result:?}");
        if protection == 4 {
            assert_eq!(vm.image.read64(edge - 256), Ok(0x27f));
            assert_eq!(vm.image.read64(edge + 144), Ok(37));
            assert_eq!(vm.image.read64(edge + 152), Ok(42));
        } else {
            assert_eq!(vm.image.read64(edge - 256), Ok(0xaaaa));
        }
        assert_eq!(vm.image.read64(neighbor), Ok(0x1234));
    }
}

#[test]
fn code_changes_after_a_commit_beside_it_in_the_host_page() {
    let mut vm = crate::tests::vm(&[0x48, 0x89, 0x03, 0xff, 0xd3, 0xc3]); // mov [rbx],rax; call rbx; ret
    let base = vm
        .sys
        .virtual_alloc(&mut vm.image, 0, 1 << 16, 0x2000, 0x40)
        .unwrap();
    let commit = |vm: &mut Vm, page: u64| {
        let at = base + page * 4096;
        assert_eq!(
            vm.sys.virtual_alloc(&mut vm.image, at, 4096, 0x1000, 0x40),
            Ok(at)
        );
    };
    commit(&mut vm, 0);
    let stack = vm.cpu.gpr[4];
    vm.cpu.gpr[3] = base;
    for value in 1..4u32 {
        // mov eax,value; ret
        vm.cpu.gpr[0] = u64::from(value) << 8 | 0xb8 | 0xc3 << 40;
        vm.cpu.gpr[4] = stack;
        assert_eq!(vm.run(), Ok(u64::from(value)));
        commit(&mut vm, u64::from(value));
    }
}

#[test]
fn movups_across_fragmented_private_pages_respects_both_protections() {
    for protection in [1, 2, 4] {
        let mut vm = crate::tests::vm(&[0x0f, 0x11, 0x48, 0xf0, 0xc3]);
        let img = &mut vm.image;
        let base = vm.sys.virtual_alloc(img, 0, 1 << 34, 0x2000, 4).unwrap();
        let edge = base + (1 << 20);
        assert_eq!(
            vm.sys.virtual_alloc(img, base, 1 << 20, 0x1000, 4),
            Ok(base)
        );
        let neighbor = vm.sys.virtual_alloc(img, 0, 4096, 0x3000, 4).unwrap();
        img.put64(neighbor, 0x1234).unwrap();
        assert_eq!(
            vm.sys.virtual_alloc(img, edge, 4096, 0x1000, protection),
            Ok(edge)
        );
        img.put64(edge - 8, 0xaaaa).unwrap();
        assert_eq!(img.writable(edge - 6, 16).is_ok(), protection == 4);
        vm.cpu.gpr[0] = edge + 10;
        vm.cpu.ymm[1] = [0x1000, 0x5678, 0, 0];
        let result = vm.run();
        assert_eq!(result.is_ok(), protection == 4, "{result:?}");
        if protection == 4 {
            assert_eq!(vm.image.read64(edge - 6), Ok(0x1000));
            assert_eq!(vm.image.read64(edge + 2), Ok(0x5678));
        } else {
            assert_eq!(vm.image.read64(edge - 8), Ok(0xaaaa));
        }
        assert_eq!(vm.image.read64(neighbor), Ok(0x1234));
    }
}

#[cfg(test)]
#[test]
fn import_return_loop_matches_unlinked_execution() {
    let run = |chain, permission| {
        let mut bytes = vec![0xbb, 80, 0, 0, 0, 0x48, 0xbe];
        bytes.extend(crate::pe::IMPORTS.to_le_bytes());
        bytes.extend([0xff, 0xd6, 0xff, 0xcb, 0x75, 0xfa, 0xc3]);
        let mut v = crate::tests::vm(&bytes);
        v.tier2 = None; // Inspect the baseline dispatch table.
        v.image.imports.insert(
            crate::pe::IMPORTS,
            "kernel32.dll!GetCurrentProcessorNumber".into(),
        );
        v.image.permissions[1] = permission;
        v.chain = chain;
        let result = v.run().unwrap();
        assert_eq!(v.calls, 80);
        assert_eq!(
            v.table.can_resume(v.image.entry + 17, &v.image),
            chain && permission == 0x20
        );
        (result, v.cpu, v.steps, v.blocks, v.image.mem.to_vec())
    };
    for permission in [0x20, 0x40] {
        let linked = run(true, permission);
        let unlinked = run(false, permission);
        assert_eq!(
            (&linked.0, &linked.1, linked.2, linked.3),
            (&unlinked.0, &unlinked.1, unlinked.2, unlinked.3)
        );
        assert!(linked.4 == unlinked.4);
    }
}

#[test]
fn wake_imports_check_address_width_and_preserve_thread_state() {
    use crate::pe::IMPORTS;
    for dll in [
        "kernel32.dll",
        "kernelbase.dll",
        "api-ms-win-core-synch-l1-2-0.dll",
    ] {
        for op in [
            "WakeConditionVariable",
            "WakeAllConditionVariable",
            "WakeByAddressSingle",
            "WakeByAddressAll",
        ] {
            let run = |traced| {
                let mut v = crate::tests::vm(&[0xb8, 77, 0, 0, 0, 0xc3]);
                v.api_trace = traced;
                v.image
                    .imports
                    .insert(IMPORTS, format!("{dll}!{op}").into());
                let err = v.image.teb + 0x68;
                v.image.put64(err, 0x1234).unwrap();
                let page = v
                    .sys
                    .virtual_alloc(&mut v.image, 0, 4096, 0x3000, 2)
                    .unwrap();
                v.cpu.gpr[1] = page + 4096
                    - if op.starts_with("WakeByAddress") {
                        1
                    } else {
                        8
                    };
                assert_eq!(v.invoke(IMPORTS), Ok(0));
                assert_eq!(v.cpu.gpr[4], v.image.stack + 8);
                v.sys.sync.wake = true;
                assert_eq!(v.invoke(IMPORTS), Ok(0));
                assert!(!v.sys.sync.wake);
                assert_eq!(v.image.read64(err), Ok(0x1234));
                v.cpu.gpr[1] += 1;
                assert!(v.invoke(IMPORTS).is_err());
                v.sys.libraries.redirects = vec![v.image.entry].into();
                assert_eq!(v.invoke(IMPORTS), Ok(77));
                (v.blocks, v.calls, v.returns)
            };
            assert_eq!(run(false), run(true));
        }
    }
    let mut v = crate::tests::vm(&[0xc3]);
    v.cpu.gpr[1] = v.image.stack - 64;
    for name in [
        "other.dll!WakeByAddressSingle",
        "kernel32.dll!WakeAllConditionVariables",
    ] {
        v.image.imports.insert(IMPORTS, name.into());
        assert_eq!(v.invoke(IMPORTS), Ok(0));
        assert_eq!(v.image.read64(v.image.teb + 0x68).unwrap() as u32, 127);
    }
}

#[test]
fn condition_imports_match_traced_errors_and_cover_lock_and_last_error_writes() {
    use crate::pe::IMPORTS;
    for dll in [
        "kernel32.dll",
        "kernelbase.dll",
        "api-ms-win-core-synch-l1-2-0.dll",
    ] {
        let run = |traced| {
            let mut v = crate::tests::vm(&[0xc3]);
            v.api_trace = traced;
            let err = v.image.teb + 0x68;
            let addr = v.image.stack - 320;
            let lock = addr + 64;
            v.image.put64(addr, 0).unwrap();
            v.image.put64(lock, 1).unwrap();
            v.image.put64(err, 0x1234).unwrap();
            v.image
                .imports
                .insert(IMPORTS, format!("{dll}!WaitOnAddress").into());
            v.cpu.gpr[1] = addr;
            v.cpu.gpr[2] = lock;
            v.cpu.gpr[8] = 4;
            v.cpu.gpr[9] = 0;
            assert_eq!(v.invoke(IMPORTS), Ok(1));
            assert_eq!(v.image.read64(err), Ok(0x1234));
            v.cpu.gpr[8] = 3;
            assert_eq!(v.invoke(IMPORTS), Ok(0));
            assert_eq!(v.image.read64(err), Ok(87));
            v.cpu.gpr[8] = 4;
            v.cpu.gpr[2] = addr;
            assert_eq!(v.invoke(IMPORTS), Ok(0));
            assert_eq!(v.image.read64(err), Ok(1460));
            for (op, prepare, acquire, release, shared) in [
                (
                    "SleepConditionVariableCS",
                    "InitializeCriticalSection",
                    "EnterCriticalSection",
                    "LeaveCriticalSection",
                    0,
                ),
                (
                    "SleepConditionVariableSRW",
                    "InitializeSRWLock",
                    "AcquireSRWLockExclusive",
                    "ReleaseSRWLockExclusive",
                    0,
                ),
                (
                    "SleepConditionVariableSRW",
                    "InitializeSRWLock",
                    "AcquireSRWLockShared",
                    "ReleaseSRWLockShared",
                    1,
                ),
            ] {
                for f in [prepare, acquire, op, release] {
                    v.image.imports.insert(IMPORTS, format!("{dll}!{f}").into());
                    v.cpu.gpr[1] = if f == op { addr } else { lock };
                    v.cpu.gpr[2] = lock;
                    v.cpu.gpr[8] = 0;
                    v.cpu.gpr[9] = shared;
                    v.image.put64(err, 0).unwrap();
                    let value = v.invoke(IMPORTS).unwrap();
                    if f == op {
                        assert_eq!(value, 0);
                        assert_eq!(v.image.read64(err), Ok(1460));
                    }
                }
            }
            (v.blocks, v.calls, v.returns)
        };
        assert_eq!(run(false), run(true));
    }
}

#[test]
fn qsort_orders_any_width_and_never_calls_back_for_plain_integers() {
    use crate::pe::IMPORTS;
    // The second one is not only a subtraction: mov eax,[rcx]; cmp eax,[rdx];
    // seta al; setb dl; movzx eax,al; movzx edx,dl; sub eax,edx; ret
    let callbacks: [&[u8]; 2] = [
        &[0x8b, 1, 0x2b, 2, 0xc3],
        &[
            0x8b, 1, 0x3b, 2, 0x0f, 0x97, 0xc0, 0x0f, 0x92, 0xc2, 0x0f, 0xb6, 0xc0, 0x0f, 0xb6,
            0xd2, 0x29, 0xd0, 0xc3,
        ],
    ];
    for dll in ["api-ms-win-crt-utility-l1-1-0.dll", "msvcrt.dll"] {
        for (callback, width) in [(0, 4), (1, 4), (1, 8), (1, 12), (1, 20), (0, 16)] {
            for count in [0, 1, 2, 7, 8, 9, 24, 25, 100, 333] {
                let mut v = crate::tests::vm(callbacks[callback]);
                v.limit = 1 << 32;
                v.image
                    .imports
                    .insert(IMPORTS, format!("{dll}!qsort").into());
                let (base, mut seed) = (v.image.stack - 16384, 7u32);
                let mut expected = Vec::new();
                for i in 0..count {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    // Few different keys, each with a tail of its own.
                    let key = seed >> 26;
                    let mut item = vec![i as u8; width];
                    item[..4].copy_from_slice(&key.to_le_bytes());
                    let p = v.image.offset(base + (i * width) as u64, width).unwrap();
                    v.image.mem[p..p + width].copy_from_slice(&item);
                    expected.push((key, item));
                }
                let given = if count == 0 { 0 } else { base };
                [v.cpu.gpr[1], v.cpu.gpr[2], v.cpu.gpr[8], v.cpu.gpr[9]] =
                    [given, count as u64, width as u64, v.image.entry];
                v.invoke(IMPORTS).unwrap();
                assert_eq!(v.cpu.gpr[4], v.image.stack + 8);
                let p = v.image.offset(base, 1).unwrap();
                let found: Vec<_> = v.image.mem[p..p + count * width]
                    .chunks_exact(width)
                    .map(|item| {
                        (
                            u32::from_le_bytes(item[..4].try_into().unwrap()),
                            item.to_vec(),
                        )
                    })
                    .collect();
                assert!(
                    found.is_sorted_by_key(|&(key, _)| key),
                    "{dll} {width} {count}"
                );
                let mut sorted = found;
                sorted.sort_unstable();
                expected.sort_unstable();
                assert_eq!(sorted, expected, "{dll} {width} {count}");
            }
        }
    }
}

#[test]
fn qsort_asks_when_a_difference_of_integers_overflows() {
    use crate::pe::IMPORTS;
    let mut v = crate::tests::vm(&[0x8b, 1, 0x2b, 2, 0xc3]);
    v.image.imports.insert(IMPORTS, "msvcrt.dll!qsort".into());
    let base = v.image.stack - 16384;
    // MAX - MIN is -1, so the program takes MAX for the smaller one.
    let data = [i32::MAX, i32::MIN].map(|x| u64::from(x as u32));
    v.image.put64(base, data[0] | data[1] << 32).unwrap();
    [v.cpu.gpr[1], v.cpu.gpr[2], v.cpu.gpr[8], v.cpu.gpr[9]] = [base, 2, 4, v.image.entry];
    v.invoke(IMPORTS).unwrap();
    assert_eq!(v.image.read64(base), Ok(data[0] | data[1] << 32));
}

#[test]
fn tls_imports_match_traced_slots_errors_and_pending_work() {
    use crate::pe::IMPORTS;
    for dll in [
        "kernel32.dll",
        "kernelbase.dll",
        "api-ms-win-core-processthreads-l1-1-0.dll",
    ] {
        let run = |traced| {
            let mut v = crate::tests::vm(&[0xb8, 77, 0, 0, 0, 0xc3]);
            v.api_trace = traced;
            v.recent = Some(Box::default());
            for (i, op) in [
                "TlsAlloc",
                "TlsSetValue",
                "TlsGetValue",
                "TlsGetValue2",
                "TlsFree",
            ]
            .iter()
            .enumerate()
            {
                v.image
                    .imports
                    .insert(IMPORTS + i as u64 * 16, format!("{dll}!{op}").into());
            }
            let err = v.image.teb + 0x68;
            for id in 1..=64 {
                assert_eq!(v.invoke(IMPORTS), Ok(id));
            }
            for id in [1, 63, 64] {
                v.cpu.gpr[1] = id | (0xcafe << 32);
                let value = 0xfeed_f00d_aabb_0000 | id;
                v.cpu.gpr[2] = value;
                v.image.put64(err, u64::MAX).unwrap();
                assert_eq!(v.invoke(IMPORTS + 32), Ok(0));
                assert_eq!(v.image.read64(err), Ok(0xffff_ffff_0000_0000));
                v.image.put64(err, 1234).unwrap();
                assert_eq!(v.invoke(IMPORTS + 16), Ok(1));
                assert_eq!(v.invoke(IMPORTS + 48), Ok(value));
                assert_eq!(v.image.read64(err), Ok(1234));
                v.sys.sync.wake = true;
                assert_eq!(v.invoke(IMPORTS + 32), Ok(value));
                assert!(!v.sys.sync.wake);
                assert_eq!(v.image.read64(err), Ok(0));
                assert_eq!(v.invoke(IMPORTS + 32), Ok(value));
                assert_eq!(v.cpu.gpr[4], v.image.stack + 8);
                assert_eq!(v.invoke(IMPORTS + 64), Ok(1));
                v.image.put64(err, 1234).unwrap();
                assert_eq!(v.invoke(IMPORTS + 48), Ok(0));
                assert_eq!(v.image.read64(err), Ok(1234));
                assert_eq!(v.invoke(IMPORTS + 32), Ok(0));
                assert_eq!(v.image.read64(err), Ok(87));
                assert_eq!(v.invoke(IMPORTS + 16), Ok(0));
            }
            v.cpu.gpr[1] = u64::MAX;
            v.image.put64(err, 1234).unwrap();
            assert_eq!(v.invoke(IMPORTS + 32), Ok(0));
            assert_eq!(v.image.read64(err), Ok(87));
            v.sys.libraries.redirects = vec![0, 0, v.image.entry].into();
            assert_eq!(v.invoke(IMPORTS + 32), Ok(77));
            (v.blocks, v.calls, v.returns)
        };
        assert_eq!(run(false), run(true));
    }
    let mut v = crate::tests::vm(&[0xc3]);
    for name in ["other.dll!TlsGetValue", "kernel32.dll!TlsGetValue22"] {
        v.image.imports.insert(IMPORTS, name.into());
        assert_eq!(v.invoke(IMPORTS), Ok(0));
        assert_eq!(v.image.read64(v.image.teb + 0x68).unwrap() as u32, 127);
    }
}

#[test]
fn tls_imports_invalidate_only_translated_output_pages() {
    use crate::pe::IMPORTS;
    for (op, offset, bytes) in [
        ("TlsGetValue", 0x68, 4),
        ("TlsGetValue2", 0x68, 0),
        ("TlsSetValue", 0x1488, 8),
    ] {
        for overlaps in [false, true] {
            let mut v = crate::tests::vm(&[0xb8, 77, 0, 0, 0, 0xc3]);
            v.tier2 = None; // Inspect the baseline dispatch table.
            v.image
                .imports
                .insert(IMPORTS, "kernel32.dll!TlsAlloc".into());
            assert_eq!(v.invoke(IMPORTS), Ok(1));
            let code = v.image.teb + offset + 32;
            v.image.exec.push(code..code + 4);
            if overlaps {
                v.image.put64(code, 0xc3).unwrap();
                v.invoke(code).unwrap();
            }
            v.table.sync(&v.image);
            let ip = v.image.entry;
            let slot = Dispatch::index(ip);
            assert_eq!(v.invoke(ip), Ok(77));
            assert_eq!(v.table.links[slot].target(), Some(ip));
            v.image
                .imports
                .insert(IMPORTS, format!("kernel32.dll!{op}").into());
            v.cpu.gpr[1] = 1;
            v.cpu.gpr[2] = 0xdeadbeef;
            assert_eq!(v.invoke(IMPORTS), Ok(u64::from(op == "TlsSetValue")));
            if overlaps {
                assert_eq!(v.image.code_watch().protected(code), bytes == 0, "{op}");
            }
            assert_eq!(v.table.links[slot].target(), Some(ip));
        }
    }
}

#[test]
fn cached_code_rearms_watches_after_backing_reuse() {
    let mut v = crate::tests::vm(&[0xc3]);
    v.tier2 = None; // Inspect baseline cache entries and native links.
    let ip = v.image.stack - 8192;
    let ip = ip & !4095;
    v.image.exec.push(ip..ip + 4096);
    let p = v.image.writable(ip, 4096).unwrap();
    let code = 0xc30000002ab8;
    v.image.put64(ip, code).unwrap();
    assert_eq!(v.invoke(ip), Ok(42));
    let compiled = v.compiled;
    v.image.mem[p..p + 4096].fill(0);
    assert!(!v.image.code_watch().protected(ip));
    v.invalidate_code(ip..ip + 4096);
    v.image.put64(ip, code).unwrap();
    assert!(!v.image.code_watch().protected(ip));
    assert_eq!(v.invoke(ip), Ok(42));
    assert_eq!(v.compiled, compiled);
    assert!(v.image.code_watch().protected(ip));
    v.image.put64(ip, 0xc30000002bb8).unwrap();
    assert!(!v.image.code_watch().protected(ip));
    assert_eq!(v.invoke(ip), Ok(43));
}
