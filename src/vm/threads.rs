mod forget;
mod memory;
mod parallel;
mod pool;
use super::*;
use crate::win::sync::{self, Wait};
pub(super) use forget::Forgetting;
pub(super) use memory::Telling;
pub(super) use parallel::Boundary;
use std::collections::BTreeMap;

pub(super) const SLICE: u64 = 8192;
const HANDLE_BASE: u64 = 0x3000;
const NO_STACK: &str = "thread stack allocation";

#[derive(Default)]
struct Context {
    tier2: Option<Box<crate::jit2::flow::Flow>>,
    table: Option<Box<Dispatch>>,
    depth: u32,
    teb: u64,
    flight: Option<(u64, u64)>,
    publisher: Option<Box<translation::Publisher>>,
    ready: Option<u64>,
    deadline: Option<std::time::Instant>,
    yielded: bool,
    cpu: Box<Cpu>,
    tid: u32,
    ip: u64,
    wait: Option<Wait>,
    apartment: Option<(u32, u32)>,
    new: bool,
    suspended: u8,
}
pub(super) struct Rotation {
    cause: Switch,
    wait: Option<Wait>,
    pool: Option<u64>,
    worker: bool,
}

#[derive(Default)]
pub(super) struct Scheduler {
    pub(super) concurrent: bool,
    pub(super) rotation: Option<Rotation>,
    parallel: parallel::Parallel,
    nest: Option<parallel::Nested>,
    launch: bool,
    // Boxed, since every import takes its thread out and puts it back.
    queue: VecDeque<Box<Context>>,
    pools: pool::Pools,
    priorities: BTreeMap<u64, i32>,
    autoclose: std::collections::BTreeSet<u64>,
    last_user_status: u32,
    pub(super) created: u32,
    /// The guest thread that serves the audio for all the others, if any.
    pub(super) server: u32,
    pub(super) blocked: usize,
    pub(super) switches: u64,
    pub(super) until: u64,
}
impl Scheduler {
    /// Whether a thread has to look after the audio.
    pub(super) fn serves(&self, tid: u32) -> bool {
        self.server == 0 || self.server == tid
    }

    pub(super) fn tebs(&self) -> impl Iterator<Item = u64> + '_ {
        self.queue
            .iter()
            .map(|context| context.teb)
            .chain(self.pools.tebs())
    }
    pub(super) fn notify_condition(&mut self, addr: u64, all: bool, by_address: bool, blocks: u64) {
        for ctx in &self.queue {
            if ctx
                .wait
                .as_ref()
                .is_some_and(|w| w.signal(addr, by_address))
            {
                self.until = blocks;
                if !all {
                    break;
                }
            }
        }
    }
    pub(super) fn new() -> Self {
        Self {
            parallel: parallel::Parallel::new(),
            until: u64::MAX,
            priorities: BTreeMap::from([(HANDLE_BASE + 1, 0)]),
            ..Default::default()
        }
    }
}
impl Vm<'_> {
    /// Compile as if another guest thread existed, without starting one.
    #[cfg(test)]
    pub(crate) fn pretend_threads(&mut self) {
        self.scheduler.created = 1;
    }

    pub(crate) fn finish_load_stats(&mut self) {
        if let Some(load) = self.sys.load.as_mut() {
            load.sample(
                self.image.tid,
                self.blocks,
                None,
                [self.returns, self.calls],
            );
        }
    }
    pub fn thread_counts(&self) -> (u32, u64) {
        (self.scheduler.created + 1, self.scheduler.switches)
    }
    pub(super) fn spawn(&mut self, op: &str, caller: u64) -> Result<()> {
        let legacy = op == "_beginthread";
        let sp = self.cpu.gpr[4];
        let args = self.sys.thread_start(op, &self.cpu, &mut self.image)?;
        self.cpu.gpr[0] = if legacy { u64::MAX } else { 0 };
        self.cpu.gpr[4] = sp + 8;
        let Some(args) = args else {
            return Ok(());
        };
        let (flags, start, argument) = (args.flags, args.start, args.argument);
        let child = match self.new_context(start, argument, args.stack, args.tid, flags & 4 != 0) {
            Err(e) if e == NO_STACK => return crate::win::set_error(&mut self.image, 8),
            child => child?,
        };
        let tid = child.tid;
        let handle = HANDLE_BASE + tid as u64;
        self.scheduler.queue.push_back(child);
        self.scheduler.launch = true;
        if legacy {
            self.scheduler.autoclose.insert(handle);
        }
        if let Some(history) = self.recent.as_mut() {
            history.spawn(tid, self.image.tid, caller, start, argument != 0);
        }
        if flags & 4 == 0 || !self.scheduler.parallel.disabled {
            self.scheduler.until = self.blocks;
        }
        self.cpu.gpr[0] = handle;
        if self.api_trace {
            eprintln!("created guest thread {tid} at {start:#x}")
        }
        Ok(())
    }
    fn new_context(
        &mut self,
        start: u64,
        argument: u64,
        stack: u64,
        tid_out: u64,
        suspended: bool,
    ) -> Result<Box<Context>> {
        let tid = self.scheduler.created + 2;
        let handle = HANDLE_BASE + tid as u64;
        let stack = if stack == 0 {
            self.image.stack_reserve
        } else {
            stack
        };
        let stack_size = (stack.max(1 << 20) + 4095) & !4095;
        let tls_size = (self.image.tls_size as u64 + 4095) & !4095;
        let size = 0x8000 + tls_size + stack_size;
        let gs = self
            .sys
            .virtual_alloc(&mut self.image, 0, size, 0x3000, 4)?;
        if gs == 0 {
            return Err(NO_STACK.into());
        }
        let top = gs + size;
        for (offset, value) in [
            (8, top),
            (16, top - stack_size),
            (0x30, gs),
            (0x40, self.sys.process_id() as u64),
            (0x48, tid as u64),
            (0x58, gs + 0x4000),
            (0x60, self.image.gs + 0x2000),
            (0x4000, gs + 0x8000),
        ] {
            self.image.put64(gs + offset, value)?
        }
        let fs = crate::wow::attach_thread(&mut self.image, gs)?;
        self.sys.new_thread_libraries(&mut self.image, gs)?;
        self.sys.enter_tls(gs);
        let len = self.image.tls_template.len();
        let data = self.image.writable(gs + 0x8000, len)?;
        self.image.mem[data..data + len].copy_from_slice(&self.image.tls_template);
        if tid_out != 0 {
            let p = self.image.writable(tid_out, 4)?;
            self.image.mem[p..p + 4].copy_from_slice(&tid.to_le_bytes())
        }
        let mut cpu = Cpu {
            mxcsr: 0x1f80,
            x87_control: 0x27f,
            gs,
            fs,
            teb: gs,
            processor: self.sys.sync.current_processor(tid).into(),
            nzcv: 1 << 29,
            parity: 1,
            ..Cpu::default()
        };
        cpu.gpr[1] = argument;
        cpu.gpr[4] = top - 0x108;
        self.image.put64(cpu.gpr[4], RETURN)?;
        self.scheduler.priorities.insert(handle, 0);
        self.sys.sync.thread(handle);
        // This is still the only guest thread. No other dispatch table can
        // retain a relaxed link once the first peer is made runnable.
        if self.scheduler.created == 0
            && crate::tso::for_threads(false) != crate::tso::for_threads(true)
        {
            if let Some(flow) = &mut self.tier2 {
                flow.set_tso(true);
            }
            self.table.clear_links();
            self.cache.clear();
            self.cache_slots = 0;
            self.order.clear();
        }
        self.scheduler.created += 1;
        Ok(Box::new(Context {
            teb: gs,
            cpu: Box::new(cpu),
            tid,
            ip: start,
            wait: None,
            apartment: None,
            new: true,
            suspended: u8::from(suspended),
            ..Default::default()
        }))
    }
    fn thread_argument(&mut self, rights: u32, failure: u32) -> Result<Option<u32>> {
        match self
            .sys
            .sync
            .thread_id(self.image.tid, self.cpu.gpr[1], rights)
        {
            Ok(tid) => Ok(Some(tid)),
            Err(error) => {
                let p = self.image.writable(self.image.teb + 0x68, 4)?;
                self.image.mem[p..p + 4].copy_from_slice(&error.to_le_bytes());
                self.cpu.gpr[0] = u64::from(failure);
                self.cpu.gpr[4] += 8;
                Ok(None)
            }
        }
    }
    pub(super) fn thread_context(&mut self, name: &str) -> Result<()> {
        let rights = match name {
            "TerminateThread" => sync::TERMINATE,
            "SetThreadContext" => sync::SET_CONTEXT,
            _ => sync::GET_CONTEXT,
        };
        let Some(tid) = self.thread_argument(rights, 0)? else {
            return Ok(());
        };
        let addr = self.cpu.gpr[2];
        self.cpu.gpr[4] += 8;
        self.cpu.gpr[0] = 0;
        let Some(idx) = self.scheduler.queue.iter().position(|ctx| ctx.tid == tid) else {
            let p = self.image.writable(self.image.teb + 0x68, 4)?;
            self.image.mem[p..p + 4].copy_from_slice(&6u32.to_le_bytes());
            return Ok(());
        };
        self.stop_thread(idx)?;
        if name == "TerminateThread" {
            self.scheduler.parallel.terminate(tid);
            let thread = self.scheduler.queue.remove(idx).unwrap();
            if let Some(wait) = &thread.wait
                && thread.ready.is_none()
            {
                self.sys.sync.finish_wait(wait);
                self.scheduler.blocked -= 1;
            }
            let teb = thread.cpu.teb;
            drop(thread);
            if self.scheduler.pools.is_worker(tid) {
                self.finish_callback(tid, true)?;
            } else {
                self.scheduler.last_user_status = addr as u32;
            }
            self.sys.windows.key_exit(tid);
            self.sys.exit_tls(teb);
            // Only secondary threads own a separate TEB, static TLS and stack reservation.
            if teb != self.image.gs && self.sys.virtual_free(&mut self.image, teb, 0, 0x8000)? == 0
            {
                return Err("could not release terminated thread".into());
            }
            self.signal_thread_exit(tid, addr as u32);
            self.scheduler.until = self.blocks;
            self.cpu.gpr[0] = 1;
            return Ok(());
        }
        let ctx = &mut self.scheduler.queue[idx];
        // The owner cannot re-enter until we release the world lock.
        let set = name == "SetThreadContext";
        if set && ctx.suspended == 0 {
            return Err("expected suspended guest thread for SetThreadContext".into());
        }
        if let Some(bridge) = self.bridge.as_mut().filter(|_| crate::wow::enabled()) {
            let size = crate::wow::context::SIZE;
            let p = if set {
                self.image.offset(addr, size)?
            } else {
                self.image.writable(addr, size)?
            };
            let data = &mut self.image.mem[p..p + size];
            bridge.thread_context(tid, &mut ctx.cpu, &mut ctx.ip, data, set)?;
            self.cpu.gpr[0] = 1;
            return Ok(());
        }
        let p = if set {
            self.image.offset(addr, 1232)?
        } else {
            self.image.writable(addr, 1232)?
        };
        let flags = u32::from_le_bytes(self.image.mem[p + 48..p + 52].try_into().unwrap());
        let data = &mut self.image.mem[p..p + 1232];
        if set && flags & 1 != 0 {
            let f = u32::from_le_bytes(data[68..72].try_into().unwrap()) as u64;
            if f & Cpu::UNSUPPORTED_FLAGS != 0 {
                return Err("unsupported x64 trap or alignment-check flag".into());
            }
            ctx.cpu.set_flags(f);
        }
        let mut field = |off: usize, word: &mut u64| {
            let dest = &mut data[off..off + 8];
            if set {
                *word = u64::from_le_bytes(dest.try_into().unwrap());
            } else {
                dest.copy_from_slice(&word.to_le_bytes());
            }
        };
        if flags & 1 != 0 {
            field(248, &mut ctx.ip);
        }
        for (r, value) in ctx.cpu.gpr.iter_mut().enumerate() {
            if flags & (if r == 4 { 1 } else { 2 }) != 0 {
                field(120 + r * 8, value);
            }
        }
        if flags & 8 != 0 {
            for (r, xmm) in ctx.cpu.ymm.iter_mut().enumerate() {
                field(416 + r * 16, &mut xmm[0]);
                field(424 + r * 16, &mut xmm[1]);
            }
        }
        if !set && flags & 1 != 0 {
            data[68..72].copy_from_slice(&(ctx.cpu.flags() as u32).to_le_bytes());
            data[56..58].copy_from_slice(&0x33u16.to_le_bytes());
            data[66..68].copy_from_slice(&0x2bu16.to_le_bytes());
        }
        if flags & 8 != 0 {
            if set {
                ctx.cpu.x87.restore(data);
                ctx.cpu.x87_control = u16::from_le_bytes(data[256..258].try_into().unwrap()) as u64;
                ctx.cpu.mxcsr =
                    u32::from_le_bytes(data[52..56].try_into().unwrap()) as u64 & 0xffff;
            } else {
                ctx.cpu.x87.save(data);
                data[256..258].copy_from_slice(&(ctx.cpu.x87_control as u16).to_le_bytes());
                for off in [52, 280] {
                    data[off..off + 4].copy_from_slice(&(ctx.cpu.mxcsr as u32).to_le_bytes());
                }
            }
        }
        self.cpu.gpr[0] = 1;
        Ok(())
    }
    pub(super) fn suspend_thread(&mut self, suspend: bool) -> Result<()> {
        if self.sys.sync.child_thread(self.cpu.gpr[1]) {
            self.cpu.gpr[4] += 8;
            self.cpu.gpr[0] = self
                .sys
                .suspend_child(&mut self.image, self.cpu.gpr[1], suspend)?;
            return Ok(());
        }
        let Some(tid) = self.thread_argument(sync::SUSPEND, u32::MAX)? else {
            return Ok(());
        };
        let active = tid == self.image.tid;
        if suspend && let Some(idx) = self.scheduler.queue.iter().position(|ctx| ctx.tid == tid) {
            self.stop_thread(idx)?;
            self.sys.sync.suspend_interrupted(tid);
        }
        let count = if active && !suspend {
            0
        } else if let Some(ctx) = self.scheduler.queue.iter_mut().find(|ctx| ctx.tid == tid) {
            let old = ctx.suspended;
            if suspend {
                if old == 127 {
                    return Err("suspend limit".into());
                }
                ctx.suspended += 1;
                if let Some(w) = &ctx.wait {
                    w.suspend();
                }
            } else if old != 0 {
                ctx.suspended -= 1;
                if old == 1 {
                    if let Some(w) = &ctx.wait {
                        w.notify();
                    }
                    self.scheduler.parallel.wake_thread(tid);
                    self.scheduler.until = self.blocks;
                }
            }
            old as u64
        } else {
            let p = self.image.writable(self.image.teb + 0x68, 4)?;
            self.image.mem[p..p + 4].copy_from_slice(&if active { 50u32 } else { 6 }.to_le_bytes());
            u32::MAX as u64
        };
        self.cpu.gpr[0] = count;
        self.cpu.gpr[4] += 8;
        Ok(())
    }
    pub(super) fn priority(&mut self, set: bool) -> Result<()> {
        let rights = if set {
            sync::SET_INFO
        } else {
            sync::QUERY_INFO
        };
        let failure = if set { 0 } else { i32::MAX as u32 };
        let Some(tid) = self.thread_argument(rights, failure)? else {
            return Ok(());
        };
        let key = HANDLE_BASE + u64::from(tid);
        let Some(slot) = self.scheduler.priorities.get_mut(&key) else {
            let p = self.image.writable(self.image.teb + 0x68, 4)?;
            self.image.mem[p..p + 4].copy_from_slice(&6u32.to_le_bytes());
            self.cpu.gpr[0] = u64::from(failure);
            self.cpu.gpr[4] += 8;
            return Ok(());
        };
        self.cpu.gpr[0] = if set {
            self.sys
                .set_thread_priority(&mut self.image, tid, slot, self.cpu.gpr[2] as i32)?
        } else {
            *slot as u32 as u64
        };
        self.cpu.gpr[4] += 8;
        Ok(())
    }
    fn signal_thread_exit(&mut self, tid: u32, code: u32) {
        self.sys.sync.exit_thread(tid, code);
        let handle = HANDLE_BASE + u64::from(tid);
        if self.scheduler.autoclose.remove(&handle) {
            self.sys.sync.close(handle);
            self.scheduler.priorities.remove(&handle);
        }
    }

    pub(super) fn exit_import(&mut self, op: &str) -> Result<bool> {
        if self.depth != 0 {
            return Err(format!("{op} inside nested callback"));
        }
        let status = match op {
            "FreeLibraryAndExitThread" => {
                let code = self.cpu.gpr[2] as u32;
                self.sys.free_library(&mut self.image, self.cpu.gpr[1])?;
                if let Some(request) = self.sys.libraries.pending.take() {
                    self.finish_library(request)?;
                    self.table.sync(&self.image);
                }
                code
            }
            "_endthread" => 0,
            _ => self.cpu.gpr[1] as u32,
        };
        // The return address can belong to the DLL just removed.
        self.cpu.gpr[0] = u64::from(status);
        self.rotate(None, Switch::Exit)
    }

    fn notify_tls(&mut self, reason: u64) -> Result<()> {
        self.notify_libraries(reason)?;
        if self.image.tls.is_empty() {
            return Ok(());
        }
        let ip = self.ip;
        let sp = self.cpu.gpr[4];
        let arg = self.cpu.gpr[1];
        let result = self.cpu.gpr[0];
        let frame = sp.checked_sub(48).ok_or("TLS frame underflow")?;
        for callback in self.image.tls.clone() {
            self.image.put64(frame, RETURN)?;
            self.cpu.gpr[4] = frame;
            self.cpu.gpr[1] = self.image.base;
            self.cpu.gpr[2] = reason;
            self.cpu.gpr[8] = 0;
            self.ip = callback;
            self.depth += 1;
            self.dispatch()?;
            self.depth -= 1;
        }
        self.ip = ip;
        self.cpu.gpr[4] = sp;
        self.cpu.gpr[1] = arg;
        self.cpu.gpr[0] = result;
        Ok(())
    }
    /// Whether this thread can give up its turn where it is, inside a callback too.
    pub(super) fn can_yield(&self) -> bool {
        self.depth == 0 || self.scheduler.nest.is_some()
    }

    // A blocked or suspended user thread still keeps the process alive.
    pub(super) fn rotate(&mut self, wait: Option<Wait>, cause: Switch) -> Result<bool> {
        #[cfg(all(feature = "lab", any(target_os = "android", black_mac_vulkan)))]
        if self.depth != 0 && wait.as_ref().is_some_and(Wait::presenting12) {
            self.cpu.gpr[0] = self
                .sys
                .resume_present12(true)?
                .ok_or("missing D3D12 completion")?;
            return Ok(false);
        }
        let exit = cause == Switch::Exit;
        if self.depth != 0
            && !exit
            && let Some(nest) = self.scheduler.nest
        {
            let rotation = Rotation {
                cause,
                wait,
                pool: None,
                worker: false,
            };
            return nest.block(self, rotation).map(|()| false);
        }
        if self.depth != 0
            && (wait.as_ref().is_none_or(|w| w.until.is_none()) || !self.scheduler.queue.is_empty())
        {
            return Err(format!(
                "blocking inside nested callback depth={} tid={} ip={:#x} timeout={} queued={}",
                self.depth,
                self.image.tid,
                self.ip,
                wait.as_ref().is_some_and(|w| w.until.is_some()),
                self.scheduler.queue.len()
            ));
        }
        let mut park = None;
        let worker = exit && self.scheduler.pools.is_worker(self.image.tid);
        if worker {
            match self.finish_callback(self.image.tid, self.ip != RETURN)? {
                pool::Next::Run => return Ok(false),
                pool::Next::Serve => return self.rotate(Some(Wait::voices()), Switch::Wait),
                pool::Next::Park(id) => park = Some(id),
                pool::Next::Retire => {}
            }
        }
        if exit && park.is_none() {
            self.fls_callbacks(true)?;
            self.notify_tls(3)?;
            self.sys.exit_fiber(&mut self.image)?;
            self.sys.windows.key_exit(self.image.tid);
            self.sys.exit_tls(self.image.teb);
            self.signal_thread_exit(self.image.tid, self.cpu.gpr[0] as u32);
            if !worker {
                self.scheduler.last_user_status = self.cpu.gpr[0] as u32;
            }
        }
        if exit && self.finish_background_threads() {
            self.cpu.gpr[0] = u64::from(self.scheduler.last_user_status);
            self.ip = RETURN;
            return Ok(true);
        }
        if self.depth == 0
            && !self.scheduler.parallel.disabled
            && (self.scheduler.concurrent || !self.scheduler.queue.is_empty())
        {
            self.scheduler.rotation = Some(Rotation {
                cause,
                wait,
                pool: park,
                worker,
            });
            return Ok(false);
        }
        let index = 'select: loop {
            self.sys.poll_audio();
            if self.sys.wave_playing() {
                self.drive_wave()?;
            }
            let mut earliest = None;
            if !self.scheduler.pools.armed.is_empty() {
                self.poll_callbacks(&mut earliest)?;
                // An armed timer can create the first worker while the only
                // user thread sleeps in the single-threaded dispatcher.
                if self.depth == 0
                    && !self.scheduler.parallel.disabled
                    && !self.scheduler.queue.is_empty()
                {
                    self.scheduler.rotation = Some(Rotation {
                        cause,
                        wait,
                        pool: park,
                        worker,
                    });
                    return Ok(false);
                }
            }
            let mut now = None;
            for (i, ctx) in self.scheduler.queue.iter_mut().enumerate() {
                if ctx.suspended != 0 {
                    continue;
                }
                let Some(pending) = ctx.wait.as_ref() else {
                    break 'select i;
                };
                if let Some(result) =
                    self.sys
                        .poll_wait_at(&mut self.image, ctx.tid, pending, &mut now)?
                {
                    ctx.cpu.gpr[0] = result;
                    self.scheduler.blocked -= 1;
                    break 'select i;
                }
            }
            if let Some(pending) = wait.as_ref() {
                let tid = self.image.tid;
                if let Some(result) = self.sys.poll_wait(&mut self.image, tid, pending)? {
                    self.cpu.gpr[0] = result;
                    if pending.alertable && result == sync::WAIT_IO_COMPLETION {
                        self.start_apc(pending.completion_removed())?;
                    }
                    return Ok(false);
                }
            } else if !exit {
                self.scheduler.until = if self.scheduler.queue.is_empty()
                    && self.scheduler.pools.armed.is_empty()
                    && !self.sys.wave_playing()
                {
                    u64::MAX
                } else {
                    self.blocks + SLICE
                };
                return Ok(false);
            }
            // Only an idle guest needs the minimum deadline across the queue.
            for (tid, pending) in self
                .scheduler
                .queue
                .iter()
                .filter(|ctx| ctx.suspended == 0)
                .filter_map(|ctx| Some((ctx.tid, ctx.wait.as_ref()?)))
                .chain(wait.as_ref().map(|w| (self.image.tid, w)))
            {
                if let Some(end) = pending.deadline() {
                    earliest = Some(earliest.map_or(end, |e| e.min(end)));
                }
                if pending.alertable
                    && let Some(end) = self.sys.sync.apc_deadline(tid)
                {
                    earliest = Some(earliest.map_or(end, |e| e.min(end)));
                }
            }
            if self.sys.is_child() {
                self.sys.child_checkpoint()?;
                let poll = std::time::Instant::now() + std::time::Duration::from_millis(2);
                earliest = Some(earliest.map_or(poll, |e| e.min(poll)));
            }
            if self.sys.waiting_audio() || self.sys.wave_playing() {
                let poll = std::time::Instant::now() + std::time::Duration::from_millis(1);
                earliest = Some(earliest.map_or(poll, |e| e.min(poll)));
            }
            let delay = earliest
                .ok_or("no runnable guest thread")?
                .saturating_duration_since(std::time::Instant::now());
            if delay > std::time::Duration::from_secs(5) {
                return Err("guest idle limit".into());
            }
            // A cooperative wait ends here, after the Win32 call returned.
            // Only name the target when this is the sole guest.
            let idle = if crate::recorder::enabled() && self.scheduler.queue.is_empty() {
                wait.as_ref().map_or("", Wait::trace_name)
            } else {
                ""
            };
            let _sleep = crate::recorder::span(69, self.image.tid.into(), idle);
            let start = self.sys.load.as_ref().map(|_| std::time::Instant::now());
            #[cfg(all(feature = "lab", any(target_os = "android", black_mac_vulkan)))]
            let waited = self.sys.wait_present12(delay)?;
            #[cfg(not(all(feature = "lab", any(target_os = "android", black_mac_vulkan))))]
            let waited = false;
            if !waited {
                std::thread::sleep(delay);
            }
            if let (Some(load), Some(start)) = (&mut self.sys.load, start) {
                load.slept(start.elapsed());
            }
        };
        let child = self.scheduler.queue.remove(index).unwrap();
        if wait.is_some() {
            self.scheduler.blocked += 1;
        }
        if let Some(load) = self.sys.load.as_mut() {
            load.sample(
                self.image.tid,
                self.blocks,
                Some(cause),
                [self.returns, self.calls],
            );
        }
        let current = Box::new(Context {
            tid: self.image.tid,
            teb: self.image.teb,
            ip: self.ip,
            wait,
            apartment: self.sys.apartment,
            cpu: std::mem::replace(&mut self.cpu, child.cpu),
            new: false,
            suspended: 0,
            ..Default::default()
        });
        self.ip = child.ip;
        self.sys.apartment = child.apartment;
        self.image.teb = self.cpu.teb;
        self.image.tid = child.tid;
        self.cpu.processor = u64::from(self.sys.sync.current_processor(child.tid));
        self.cpu.steps = current.cpu.steps;
        if !exit {
            self.scheduler.queue.push_back(current)
        } else if let Some(id) = park {
            self.scheduler.pools.park(id, current);
        } else if worker {
            if self
                .sys
                .virtual_free(&mut self.image, current.cpu.teb, 0, 0x8000)?
                == 0
            {
                return Err("could not release threadpool worker".into());
            }
            self.table.sync(&self.image);
        }
        self.scheduler.switches += 1;
        self.scheduler.until = if self.scheduler.queue.is_empty()
            && self.scheduler.pools.armed.is_empty()
            && !self.sys.wave_playing()
        {
            u64::MAX
        } else {
            self.blocks + SLICE
        };
        if self.api_trace {
            eprintln!("running guest thread {} at {:#x}", child.tid, self.ip)
        }
        if child.new {
            let argument = self.cpu.gpr[1];
            self.notify_tls(2)?;
            if let Some(history) = self.recent.as_mut() {
                history.started(child.tid, self.cpu.gpr[1] == argument);
            }
        }
        if child.new
            || child.wait.as_ref().is_some_and(|w| w.alertable)
                && self.cpu.gpr[0] == sync::WAIT_IO_COMPLETION
        {
            self.start_apc(child.wait.as_ref().and_then(Wait::completion_removed))?;
        }
        Ok(false)
    }
}

#[test]
fn wake_imports_respect_the_wait_key_order_and_deadlines() {
    use crate::pe::IMPORTS;
    for (op, address, all) in [
        ("WakeConditionVariable", false, false),
        ("WakeAllConditionVariable", false, true),
        ("WakeByAddressSingle", true, false),
        ("WakeByAddressAll", true, true),
    ] {
        for trace in [false, true] {
            let mut v = crate::tests::vm(&[0xc3]);
            v.depth = 1;
            v.api_trace = trace;
            let addr = v.image.stack - 128;
            let lock = addr + 32;
            v.image.put64(addr, 0).unwrap();
            v.image.put64(lock, 0).unwrap();
            let unrelated = addr + 16;
            for (i, (key, by_address)) in [
                (addr, address),
                (unrelated, address),
                (addr, !address),
                (addr, address),
                (addr, address),
            ]
            .into_iter()
            .enumerate()
            {
                let mut cpu = Box::<Cpu>::default();
                let timeout = u32::MAX as u64;
                let wait = if by_address {
                    cpu.gpr[2] = key;
                    cpu.gpr[8] = 1;
                    cpu.gpr[9] = timeout;
                    "WaitOnAddress"
                } else {
                    cpu.gpr[1] = lock;
                    v.sys
                        .synchronize("AcquireSRWLockExclusive", &cpu, &mut v.image)
                        .unwrap();
                    cpu.gpr[2] = lock;
                    cpu.gpr[8] = timeout;
                    "SleepConditionVariableSRW"
                };
                cpu.gpr[1] = key;
                v.sys.synchronize(wait, &cpu, &mut v.image).unwrap();
                if i == 0 {
                    v.sys.sync.pending.as_mut().unwrap().until = Some(std::time::Instant::now());
                }
                v.scheduler.queue.push_back(Box::new(Context {
                    cpu,
                    tid: i as u32 + 2,
                    ip: RETURN,
                    wait: v.sys.sync.pending.take(),
                    apartment: None,
                    new: false,
                    suspended: 0,
                    ..Default::default()
                }));
                v.scheduler.blocked += 1;
            }
            v.image
                .imports
                .insert(IMPORTS, format!("kernel32.dll!{op}").into());
            v.cpu.gpr[1] = addr;
            assert_eq!(v.invoke(IMPORTS), Ok(0));
            assert_eq!(v.scheduler.until, v.blocks);
            for (i, ctx) in v.scheduler.queue.iter().enumerate() {
                let wait = ctx.wait.as_ref().unwrap();
                assert_eq!(
                    wait.signal(if i == 1 { unrelated } else { addr }, address ^ (i == 2)),
                    i == 1 || i == 2 || i == 4 && !all,
                    "{op} waiter {i}"
                );
            }
        }
    }
}

#[cfg(test)]
mod killed {
    use super::*;
    use crate::pe::IMPORTS;

    fn waiter(v: &mut Vm<'_>, address: u64) -> Box<Context> {
        let mut child = v.new_context(v.image.entry, 0, 0, 0, false).unwrap();
        let (teb, tid) = (v.image.teb, v.image.tid);
        v.image.teb = child.cpu.teb;
        v.image.tid = child.tid;
        let expected = child.cpu.gpr[4] - 64;
        v.image.put64(expected, 0).unwrap();
        child.cpu.gpr[1] = address;
        child.cpu.gpr[2] = expected;
        child.cpu.gpr[8] = 8;
        child.cpu.gpr[9] = u32::MAX.into();
        v.sys
            .synchronize("WaitOnAddress", &child.cpu, &mut v.image)
            .unwrap();
        child.new = false;
        child.wait = v.sys.sync.pending.take();
        assert!(child.wait.is_some());
        v.scheduler.blocked += 1;
        v.image.teb = teb;
        v.image.tid = tid;
        child
    }

    fn terminate(v: &mut Vm<'_>, tid: u32) {
        v.cpu.gpr[1] = HANDLE_BASE + u64::from(tid);
        v.cpu.gpr[2] = 0xaabbccdd;
        v.cpu.gpr[4] = v.image.stack;
        v.thread_context("TerminateThread").unwrap();
        assert_eq!(v.cpu.gpr[0], 1);
    }

    #[test]
    fn address_registration_covers_early_broadcast_and_killed_first_waiter() {
        let mut v = crate::tests::vm(&[0xc3]);
        v.depth = 1;
        let address = v.image.stack - 256;
        v.image.put64(address, 0).unwrap();
        for _ in 0..3 {
            let child = waiter(&mut v, address);
            let wait = child.wait.as_ref().unwrap();
            wait.subscribe(&std::sync::Arc::default());
            assert_eq!(v.sys.poll_wait(&mut v.image, child.tid, wait), Ok(None));
            v.scheduler.queue.push_back(child);
        }
        let victim = v.scheduler.queue[0].tid;
        let single = v.sys.sync.address_action(address, true, false).unwrap();
        terminate(&mut v, victim);
        assert_eq!(single.run(), Ok(0));
        let notified = || {
            v.scheduler
                .queue
                .iter()
                .filter(|ctx| ctx.wait.as_ref().unwrap().notified())
                .count()
        };
        assert_eq!(notified(), 1);
        // Pause the late waiter after the first comparison, before it is
        // indexed. The producer publishes and wakes before we let it park.
        let late = waiter(&mut v, address);
        v.image.put64(address, 1).unwrap();
        v.sys.sync.index.wake_address(address, true);
        assert!(
            v.scheduler
                .queue
                .iter()
                .all(|ctx| ctx.wait.as_ref().unwrap().notified())
        );
        let wait = late.wait.as_ref().unwrap();
        wait.subscribe(&std::sync::Arc::default());
        assert_eq!(v.sys.poll_wait(&mut v.image, late.tid, wait), Ok(Some(1)));
    }

    #[test]
    fn killed_waiter_stack_reuse_preserves_single_and_all_wakes() {
        let mut v = crate::tests::vm(&[0xc3]);
        v.depth = 1;
        let address = v.image.stack - 256;
        v.image.put64(address, 0).unwrap();
        let victim = waiter(&mut v, address);
        let tid = victim.tid;
        let dead_stack = victim.cpu.gpr[4] - 64;
        v.scheduler.queue.push_back(victim);
        for _ in 0..3 {
            let live = waiter(&mut v, address);
            v.scheduler.queue.push_back(live);
        }
        terminate(&mut v, tid);
        assert_eq!(v.scheduler.blocked, 3);
        assert!(v.image.offset(dead_stack, 8).is_err());
        let reused = v.new_context(v.image.entry, 0, 0, 0, true).unwrap();
        assert_eq!(reused.cpu.gpr[4] - 64, dead_stack);
        v.image.put64(dead_stack, 0x123456789abcdef0).unwrap();
        v.scheduler.queue.push_back(reused);
        for (offset, name, count) in [(0, "WakeByAddressSingle", 1), (16, "WakeByAddressAll", 3)] {
            v.image
                .imports
                .insert(IMPORTS + offset, format!("kernel32.dll!{name}").into());
            v.cpu.gpr[1] = address;
            assert_eq!(v.invoke(IMPORTS + offset), Ok(0));
            for (i, ctx) in v.scheduler.queue.iter().take(3).enumerate() {
                let wait = ctx.wait.as_ref().unwrap();
                assert_eq!(
                    v.sys.poll_wait(&mut v.image, ctx.tid, wait),
                    Ok((i < count).then_some(1))
                );
            }
            assert_eq!(v.image.read64(dead_stack), Ok(0x123456789abcdef0));
        }
    }

    #[test]
    fn killed_blocked_and_suspended_threads_release_teb_stack_and_tls_before_signal() {
        let mut v = crate::tests::vm(&[0xc3]);
        v.depth = 1;
        let out = v.image.stack - 256;
        let address = out + 64;
        v.image.put64(address, 0).unwrap();
        for (offset, name) in [
            (0, "VirtualQuery"),
            (16, "GetExitCodeThread"),
            (32, "WaitForSingleObject"),
        ] {
            v.image
                .imports
                .insert(IMPORTS + offset, format!("kernel32.dll!{name}").into());
        }
        let peer = v.new_context(v.image.entry, 0, 0, 0, true).unwrap();
        let marker = peer.cpu.gpr[4] - 64;
        v.image.put64(marker, 77).unwrap();
        v.scheduler.queue.push_back(peer);
        for slot in 1..=64 {
            assert_eq!(v.sys.tls_call("TlsAlloc", &mut v.image, 0, 0), Ok(slot));
        }
        let mut peak = None;
        for i in 0..16 {
            let child = if i % 2 == 0 {
                waiter(&mut v, address)
            } else {
                v.new_context(v.image.entry, 0, 0, 0, true).unwrap()
            };
            let tid = child.tid;
            let handle = HANDLE_BASE + u64::from(tid);
            let stack = child.cpu.gpr[4];
            let teb = child.cpu.teb;
            if !child.new {
                let old = std::mem::replace(&mut v.image.teb, teb);
                assert_eq!(v.sys.tls_call("TlsSetValue", &mut v.image, 64, 123), Ok(1));
                v.image.teb = old;
            }
            assert_eq!(v.sys.virtual_free(&mut v.image, teb, 0, 0x8000), Ok(0));
            v.scheduler.queue.push_back(child);
            terminate(&mut v, tid);
            assert_eq!(v.scheduler.blocked, 0);
            assert!(v.sys.crt_handlers(teb).is_err());
            assert!(v.image.offset(teb, 1).is_err());
            assert_eq!(v.image.read64(marker), Ok(77));
            let len = v.image.mem.len();
            assert_eq!(*peak.get_or_insert(len), len);
            v.cpu.gpr[1] = handle;
            v.cpu.gpr[2] = 0;
            assert_eq!(v.invoke(IMPORTS + 32), Ok(0));
            v.cpu.gpr[1] = stack;
            v.cpu.gpr[2] = out;
            v.cpu.gpr[8] = 48;
            assert_eq!(v.invoke(IMPORTS), Ok(48));
            assert_eq!(v.image.read64(out + 32), Ok(0x1_0001_0000));
            v.cpu.gpr[1] = handle;
            v.cpu.gpr[2] = out;
            assert_eq!(v.invoke(IMPORTS + 16), Ok(1));
            assert_eq!(v.image.read64(out).unwrap() as u32, 0xaabbccdd);
            v.sys.sync.close(handle);
        }
        assert_eq!(v.sys.tls_call("TlsFree", &mut v.image, 1, 0), Ok(1));
        assert_eq!(v.image.read64(marker), Ok(77));
    }
}
