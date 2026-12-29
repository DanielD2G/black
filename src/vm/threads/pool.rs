#[path = "../../win/pool_timers.rs"]
mod timers;
use super::*;
use std::{cell::Cell, rc::Rc};

/// The pool of the one thread that serves the audio.
const AUDIO: u64 = u64::MAX;

#[derive(Default)]
pub(super) struct Pools {
    /// One while a callback of XAudio2 runs. Each callback has its own.
    voice: Rc<Cell<usize>>,
    next: u64,
    timers: timers::Timers,
    entries: BTreeMap<u64, Pool>,
    work: BTreeMap<u64, Work>,
    pub(super) armed: BTreeMap<u64, Wait>,
    workers: BTreeMap<u32, Worker>,
}

struct Pool {
    maximum: usize,
    minimum: usize,
    active: usize,
    running: usize,
    closing: bool,
    idle: VecDeque<Box<Context>>,
    queue: [VecDeque<Work>; 3],
}

impl Default for Pool {
    fn default() -> Self {
        Self {
            maximum: 500,
            minimum: 0,
            active: 0,
            running: 0,
            closing: false,
            idle: VecDeque::new(),
            queue: Default::default(),
        }
    }
}

#[derive(Clone)]
struct Work {
    pool: u64,
    priority: usize,
    handle: u64,
    start: u64,
    data: u64,
    outstanding: Option<Rc<Cell<usize>>>,
    wait_result: Option<u64>,
}

struct Worker {
    pool: u64,
    sp: u64,
    current: Option<Work>,
    instance: timers::Instance,
}

pub(super) enum Next {
    Run,
    Serve,
    Park(u64),
    Retire,
}

impl Pools {
    fn id(&mut self) -> u64 {
        self.next += 1;
        0x5b00_0000_0000 + (self.next << 4)
    }

    /// Whether an armed wait may end with nobody in the dispatcher to see it.
    pub(super) fn polled(&self) -> bool {
        use crate::trial::{POOLS, on};
        self.armed.values().any(|wait| wait.polled() || !on(POOLS))
    }

    /// Whether a completion port with packets has to start a callback.
    pub(super) fn watch_port(&self) -> bool {
        self.armed.values().any(Wait::port_ready)
    }

    pub(super) fn retire_links(&mut self, image: &Image) {
        for ctx in self.idle_mut() {
            if let Some(table) = &mut ctx.table {
                table.retire(image);
            }
        }
    }

    /// The contexts of threads that wait for work.
    pub(super) fn idle(&self) -> impl Iterator<Item = &Context> + '_ {
        self.entries
            .values()
            .flat_map(|p| p.idle.iter())
            .map(|c| &**c)
    }

    pub(super) fn idle_mut(&mut self) -> impl Iterator<Item = &mut Box<Context>> + '_ {
        self.entries.values_mut().flat_map(|p| p.idle.iter_mut())
    }

    pub(super) fn tebs(&self) -> impl Iterator<Item = u64> + '_ {
        self.idle().map(|ctx| ctx.cpu.teb)
    }

    pub(super) fn is_worker(&self, tid: u32) -> bool {
        self.workers.contains_key(&tid)
    }

    pub(super) fn park(&mut self, id: u64, ctx: Box<Context>) {
        self.entries.get_mut(&id).unwrap().idle.push_back(ctx);
    }

    fn open(&mut self, id: u64) -> Result<&mut Pool> {
        if id == 0 {
            self.entries.entry(0).or_default();
        }
        self.entries
            .get_mut(&id)
            .filter(|p| !p.closing)
            .ok_or_else(|| format!("closed or unknown threadpool {id:#x}"))
    }

    fn wait(&mut self, id: u64, cancel: bool) -> Result<Option<Wait>> {
        let work = self.work.get(&id).ok_or("unknown threadpool work")?;
        let n = work.outstanding.as_ref().unwrap();
        if cancel && n.get() != 0 {
            let pool = self
                .entries
                .get_mut(&work.pool)
                .ok_or("missing threadpool")?;
            let queue = &mut pool.queue[work.priority];
            let old = queue.len();
            queue.retain(|w| w.handle != id);
            n.set(n.get() - (old - queue.len()));
        }
        Ok((n.get() != 0).then(|| Wait::callbacks(n.clone())))
    }
}

impl Pool {
    fn demand(&self) -> usize {
        let pending: usize = self.queue.iter().map(VecDeque::len).sum();
        (pending + self.running).max(self.minimum).min(self.maximum)
    }

    fn pop(&mut self) -> Option<Work> {
        if self.running >= self.maximum {
            return None;
        }
        let work = self.queue.iter_mut().find_map(VecDeque::pop_front)?;
        self.running += 1;
        Some(work)
    }
}

fn environment(image: &Image, addr: u64) -> Result<(u64, usize)> {
    if addr == 0 {
        return Ok((0, 1));
    }
    let version = image.read64(addr)? as u32;
    let p = image.offset(
        addr,
        match version {
            1 => 64,
            3 => 72,
            _ => return Err(format!("threadpool environment version {version}")),
        },
    )?;
    let flags = image.read64(addr + 56)?;
    let priority = if version == 3 {
        if image.read64(addr + 64)? as u32 != 72 {
            return Err("threadpool environment size".into());
        }
        (flags >> 32) as usize
    } else {
        1
    };
    if priority > 2 || flags as u32 & !3 != 0 || image.mem[p + 16..p + 56].iter().any(|b| *b != 0) {
        return Err("unsupported threadpool callback environment".into());
    }
    Ok((image.read64(addr + 8)?, priority))
}

impl Scheduler {
    /// What a call that takes a receiver away waits for before it starts.
    pub(in crate::vm) fn voice_wait(
        &self,
        name: &str,
        sys: &crate::win::System,
        cpu: &Cpu,
        tid: u32,
    ) -> Option<Wait> {
        let running = &self.pools.voice;
        (running.get() != 0 && sys.xaudio_drains(name, cpu, tid))
            .then(|| Wait::callbacks(running.clone()))
    }
}

impl Vm<'_> {
    pub(super) fn finish_background_threads(&mut self) -> bool {
        let s = &mut self.scheduler;
        // An armed wait has not submitted a callback. Only submitted guest work
        // and ordinary threads (including blocked or suspended ones) keep us alive.
        if s.queue.iter().any(|ctx| !s.pools.is_worker(ctx.tid))
            || s.pools
                .entries
                .values()
                .any(|pool| pool.running != 0 || pool.queue.iter().any(|q| !q.is_empty()))
        {
            return false;
        }
        s.parallel.stop();
        s.blocked -= s.pools.armed.len();
        s.pools.armed.clear();
        s.until = u64::MAX;
        s.server = 0;
        if s.pools.workers.is_empty() {
            return true;
        }
        let status = s.last_user_status;
        let current = s.pools.is_worker(self.image.tid);
        s.pools.workers.clear();
        for pool in s.pools.entries.values_mut() {
            pool.active = 0;
            s.queue.extend(pool.idle.drain(..));
        }
        while let Some(ctx) = self.scheduler.queue.pop_front() {
            if let Some(wait) = ctx.wait
                && ctx.ready.is_none()
            {
                self.sys.sync.finish_wait(&wait);
                self.scheduler.blocked -= 1;
            }
            self.sys.windows.key_exit(ctx.tid);
            self.sys.exit_tls(ctx.cpu.teb);
            self.signal_thread_exit(ctx.tid, status);
        }
        if current {
            self.sys.windows.key_exit(self.image.tid);
            self.sys.exit_tls(self.image.teb);
            self.signal_thread_exit(self.image.tid, status);
        }
        true
    }

    pub(super) fn poll_callbacks(
        &mut self,
        earliest: &mut Option<std::time::Instant>,
    ) -> Result<()> {
        let mut ready = Vec::new();
        let tid = self.image.tid;
        for (&handle, wait) in &self.scheduler.pools.armed {
            if let Some(result) = self.sys.poll_wait(&mut self.image, tid, wait)? {
                ready.push((handle, result));
            } else if let Some(end) = wait.deadline() {
                *earliest = Some(earliest.map_or(end, |e| e.min(end)));
            }
        }
        let before = self.scheduler.created;
        for (handle, result) in ready {
            let pools = &mut self.scheduler.pools;
            pools.armed.remove(&handle);
            self.scheduler.blocked -= 1;
            let mut job = pools.work[&handle].clone();
            job.wait_result = Some(result);
            self.submit(job)?;
        }
        // A signalled wait may allocate stacks outside the import dispatch path.
        if self.scheduler.created != before {
            self.table.sync(&self.image);
        }
        Ok(())
    }

    /// Calls the thread that mixes and runs the callbacks of the voices, as
    /// Windows has one: a callback may wait for a lock that the thread of the
    /// moment holds, and no other thread has to wake for the audio.
    pub(in crate::vm) fn serve_audio(&mut self) -> Result<()> {
        let server = self.scheduler.server;
        if server == 0 {
            self.scheduler.pools.entries.entry(AUDIO).or_default();
            self.start_workers(AUDIO, 1)?;
            self.scheduler.server = self.scheduler.queue.back().unwrap().tid;
            // Its stack may be allocated outside the import dispatch path.
            self.table.sync(&self.image);
        } else if server != self.image.tid {
            self.scheduler.parallel.wake_thread(server);
            if self.scheduler.parallel.disabled {
                self.scheduler.until = self.blocks;
            }
        }
        Ok(())
    }

    fn next_voice(&mut self, sp: u64) -> Result<bool> {
        let pools = &mut self.scheduler.pools;
        if pools.voice.replace(0) != 0 && self.scheduler.blocked > 0 {
            self.scheduler.until = self.blocks;
        }
        let Some([proc, a, b, c, d]) = self.sys.xaudio_next(&self.image) else {
            return Ok(false);
        };
        pools.voice = Rc::new(Cell::new(1));
        self.image.put64(sp, RETURN)?;
        self.cpu.gpr[4] = sp;
        for (r, v) in [1, 2, 8, 9].into_iter().zip([a, b, c, d]) {
            self.cpu.gpr[r] = v;
        }
        self.ip = proc;
        Ok(true)
    }

    fn activate_workers(&mut self, id: u64) -> Result<()> {
        let demand = self.scheduler.pools.open(id)?.demand();
        self.start_workers(id, demand)
    }

    fn start_workers(&mut self, id: u64, demand: usize) -> Result<()> {
        let pool = self.scheduler.pools.open(id)?;
        if demand <= pool.active {
            return Ok(());
        }
        for _ in pool.active..demand {
            let worker = if let Some(child) = self.scheduler.pools.open(id)?.idle.pop_back() {
                self.scheduler.parallel.wake_thread(child.tid);
                child
            } else {
                let child = self.new_context(RETURN, 0, 0, 0, false)?;
                self.scheduler
                    .autoclose
                    .insert(HANDLE_BASE + child.tid as u64);
                self.scheduler.pools.workers.insert(
                    child.tid,
                    Worker {
                        pool: id,
                        sp: child.cpu.gpr[4],
                        current: None,
                        instance: Default::default(),
                    },
                );
                child
            };
            self.scheduler.queue.push_back(worker);
            self.scheduler.launch = true;
            self.scheduler.pools.open(id)?.active += 1;
        }
        self.scheduler.until = self.blocks;
        Ok(())
    }

    fn submit(&mut self, work: Work) -> Result<()> {
        let id = work.pool;
        let pool = self.scheduler.pools.open(id)?;
        if let Some(n) = &work.outstanding {
            n.set(n.get() + 1);
        }
        pool.queue[work.priority].push_back(work);
        self.activate_workers(id)
    }

    // The sentinel runs after DLL_THREAD_ATTACH, which can clobber the callback arguments.
    pub(super) fn finish_callback(&mut self, tid: u32, retire: bool) -> Result<Next> {
        self.end_instance(tid)?;
        let worker = &self.scheduler.pools.workers[&tid];
        if worker.pool == AUDIO {
            if retire {
                self.sys.xaudio_abandoned();
                self.scheduler.pools.voice.set(0);
                self.scheduler.server = 0;
            } else if self.next_voice(worker.sp)? {
                return Ok(Next::Run);
            } else {
                return Ok(Next::Serve);
            }
        }
        let pools = &mut self.scheduler.pools;
        let worker = pools.workers.get_mut(&tid).unwrap();
        let id = worker.pool;
        let pool = pools.entries.get_mut(&id).unwrap();
        if let Some(job) = worker.current.take() {
            pool.running -= 1;
            if let Some(n) = job.outstanding {
                n.set(n.get() - 1);
                if n.get() == 0 && self.scheduler.blocked > 0 {
                    self.scheduler.until = self.blocks;
                }
            }
        }
        if !retire && let Some(job) = pool.pop() {
            self.cpu.gpr[4] = worker.sp;
            self.image.put64(worker.sp, RETURN)?;
            self.cpu.gpr[2] = job.data;
            self.cpu.gpr[8] = job.handle;
            self.cpu.gpr[9] = job.wait_result.unwrap_or_default();
            self.ip = job.start;
            worker.current = Some(job);
            let instance = pools.id();
            pools.begin_instance(tid, instance, &mut self.cpu);
            return Ok(Next::Run);
        }
        pool.active -= 1;
        if !retire && !pool.closing && pool.active + pool.idle.len() < pool.maximum {
            return Ok(Next::Park(id));
        }
        let replace = retire && !pool.closing && pool.active < pool.demand();
        if pool.closing && pool.active == 0 {
            pools.entries.remove(&id);
        }
        pools.workers.remove(&tid);
        if replace {
            self.activate_workers(id)?;
            self.table.sync(&self.image);
        }
        Ok(Next::Retire)
    }

    pub(in crate::vm) fn threadpool(&mut self, op: &str) -> Result<Option<Wait>> {
        if self.benchmark.is_some() {
            return Err("benchmark thread boundary".into());
        }
        let a = self.cpu.gpr[1];
        let b = self.cpu.gpr[2];
        self.cpu.gpr[4] += 8;
        let pools = &mut self.scheduler.pools;
        self.cpu.gpr[0] = match op {
            "CreateThreadpool" => {
                if a != 0 {
                    return Err("threadpool reserved argument".into());
                }
                let id = pools.id();
                pools.entries.insert(id, Pool::default());
                id
            }
            "SetThreadpoolThreadMaximum" | "SetThreadpoolThreadMinimum" => {
                let n = b as u32 as usize;
                let pool = pools.open(a)?;
                if op == "SetThreadpoolThreadMinimum" {
                    if n > pool.maximum || n > 512 {
                        let p = self.image.writable(self.image.teb + 0x68, 4)?;
                        self.image.mem[p..p + 4].copy_from_slice(&87u32.to_le_bytes());
                        self.cpu.gpr[0] = 0;
                        return Ok(None);
                    }
                    pool.minimum = n;
                } else {
                    pool.maximum = n.max(1);
                    pool.minimum = pool.minimum.min(pool.maximum);
                }
                self.activate_workers(a)?;
                1
            }
            "CloseThreadpool" => {
                if a == 0 {
                    return Err("cannot close default pool".into());
                }
                let pool = pools.open(a)?;
                pool.closing = true;
                pool.active += pool.idle.len();
                for worker in pool.idle.drain(..) {
                    self.scheduler.parallel.wake_thread(worker.tid);
                    self.scheduler.queue.push_back(worker);
                }
                self.scheduler.launch = true;
                if pool.active == 0 {
                    pools.entries.remove(&a);
                } else {
                    self.scheduler.until = self.blocks;
                }
                0
            }
            "CreateThreadpoolWork" | "CreateThreadpoolWait" | "TrySubmitThreadpoolCallback" => {
                self.image.callable(a)?;
                let (pool, priority) = environment(&self.image, self.cpu.gpr[8])?;
                pools.open(pool)?;
                let simple = op == "TrySubmitThreadpoolCallback";
                let handle = if simple { 0 } else { pools.id() };
                let work = Work {
                    pool,
                    priority,
                    handle,
                    start: a,
                    data: b,
                    outstanding: (!simple).then(Default::default),
                    wait_result: (op == "CreateThreadpoolWait").then_some(0),
                };
                if simple {
                    self.submit(work)?;
                    1
                } else {
                    pools.work.insert(handle, work);
                    handle
                }
            }
            "SetThreadpoolWait" | "SetThreadpoolWaitEx" => {
                if !pools
                    .work
                    .get(&a)
                    .is_some_and(|work| work.wait_result.is_some())
                {
                    return Err("unknown threadpool wait".into());
                }
                if op == "SetThreadpoolWaitEx" && self.cpu.gpr[9] != 0 {
                    return Err("threadpool wait reserved argument".into());
                }
                let previous = if b == 0 {
                    let removed = pools.armed.remove(&a).is_some();
                    self.scheduler.blocked -= usize::from(removed);
                    removed
                } else {
                    let ptr = self.cpu.gpr[8];
                    let due = (ptr != 0)
                        .then(|| self.image.read64(ptr))
                        .transpose()?
                        .map(|v| v as i64);
                    let wait = self.sys.sync.pool_wait(b, due)?;
                    let replaced = pools.armed.insert(a, wait).is_some();
                    self.scheduler.blocked += usize::from(!replaced);
                    self.scheduler.until = self.blocks;
                    replaced
                };
                u64::from(previous)
            }
            "SubmitThreadpoolWork" => {
                let work = pools.work.get(&a).ok_or("unknown threadpool work")?.clone();
                self.submit(work)?;
                0
            }
            "WaitForThreadpoolWorkCallbacks" | "WaitForThreadpoolWaitCallbacks" => {
                self.cpu.gpr[0] = 0;
                let wait = pools.wait(a, b as u32 != 0)?;
                if b as u32 != 0 && self.scheduler.blocked > 0 {
                    self.scheduler.until = self.blocks;
                }
                return Ok(wait);
            }
            "CloseThreadpoolWork" | "CloseThreadpoolWait" => {
                self.scheduler.blocked -= usize::from(pools.armed.remove(&a).is_some());
                pools.work.remove(&a).ok_or("unknown threadpool work")?;
                0
            }
            _ => return self.extended_pool(op),
        };
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pe::IMPORTS;

    fn finish(status: u64, explicit: bool) -> Vec<u8> {
        let mut code = vec![0x48, if explicit { 0xb9 } else { 0xb8 }];
        code.extend(status.to_le_bytes());
        if explicit {
            code.extend([0x48, 0xb8]);
            code.extend(IMPORTS.to_le_bytes());
            code.extend([0xff, 0xe0]); // jmp ExitThread
        } else {
            code.push(0xc3);
        }
        code
    }

    fn armed(mut code: Vec<u8>) -> (Vm<'static>, u64) {
        let trap = code.len() as u64;
        code.extend([0x0f, 0x0b]); // ud2 if the unsignalled wait ever fires
        let mut v = crate::tests::vm(&code);
        for (offset, name) in [
            (0, "ExitThread"),
            (16, "CreateEventW"),
            (32, "WaitForSingleObject"),
        ] {
            v.image
                .imports
                .insert(IMPORTS + offset, format!("kernel32.dll!{name}").into());
        }
        let event = v.invoke(IMPORTS + 16).unwrap();
        assert_ne!(event, 0);
        v.cpu.gpr[1] = v.image.entry + trap;
        v.threadpool("CreateThreadpoolWait").unwrap();
        v.cpu.gpr[1] = v.cpu.gpr[0];
        v.cpu.gpr[2] = event;
        v.threadpool("SetThreadpoolWait").unwrap();
        assert!(!v.rotate(None, Switch::Slice).unwrap());
        assert_eq!(v.scheduler.blocked, 1);
        (v, event)
    }

    fn exited(v: &mut Vm<'_>, status: u64) {
        assert_eq!(v.run(), Ok(status));
        assert_eq!(v.ip, RETURN);
        assert_eq!(v.scheduler.blocked, 0);
        assert!(v.scheduler.queue.is_empty());
        assert!(v.scheduler.pools.armed.is_empty());
        assert!(v.scheduler.pools.workers.is_empty());
        assert!(v.scheduler.autoclose.is_empty());
    }

    fn main_handle(v: &mut Vm<'_>) -> u64 {
        v.cpu.gpr[1] = 0x100000;
        v.cpu.gpr[2] = 0;
        v.cpu.gpr[8] = 1;
        let owner = v
            .sys
            .synchronize("OpenThread", &v.cpu, &mut v.image)
            .unwrap();
        assert_ne!(owner, 0);
        v.cpu.gpr[8] = 0;
        owner
    }

    #[test]
    fn last_exit_signal_does_not_start_a_new_wait_callback() {
        let (mut v, _) = armed(finish(0x4433, true));
        let owner = main_handle(&mut v);
        v.cpu.gpr[1] = *v.scheduler.pools.armed.keys().next().unwrap();
        v.cpu.gpr[2] = owner;
        v.threadpool("SetThreadpoolWait").unwrap();
        exited(&mut v, 0x4433);
        assert_eq!(v.thread_counts(), (1, 0));
    }

    #[test]
    fn entry_return_keeps_full_result_and_ends_dispatch() {
        let status = 0x1234_5678_fedc_ba98;
        let (mut v, _) = armed(finish(status, false));
        let child = v.new_context(v.image.entry, 0, 0, 0, false).unwrap();
        v.scheduler.queue.push_back(child);
        assert_eq!(v.run(), Ok(status));
        assert_eq!(v.thread_counts(), (2, 0));
    }

    #[test]
    fn last_user_exit_ignores_armed_wait_and_idle_workers() {
        for serial in [true, false] {
            let (mut v, _) = armed(finish(0x1234_5678_fedc_ba98, true));
            v.scheduler.parallel.disabled = serial;
            v.cpu.gpr[1] = 0;
            v.cpu.gpr[2] = 2;
            v.threadpool("SetThreadpoolThreadMinimum").unwrap();
            exited(&mut v, 0xfedc_ba98);
            assert_eq!(v.thread_counts().0, 3);
            if serial {
                assert_eq!(v.thread_counts().1, 3);
            }
        }
    }

    #[test]
    fn child_return_and_exit_thread_supersede_first_user_exit() {
        for explicit in [false, true] {
            let mut code = finish(42, true);
            let child = code.len() as u64;
            code.extend(finish(0xaabb_ccdd_1122_3344, explicit));
            let (mut v, _) = armed(code);
            let next = v
                .new_context(v.image.entry + child, 0, 0, 0, false)
                .unwrap();
            v.scheduler.queue.push_back(next);
            exited(&mut v, 0x1122_3344);
            assert_eq!(v.image.tid, 2);
        }
    }

    #[test]
    fn blocked_or_suspended_user_prevents_background_shutdown() {
        for suspended in [false, true] {
            let (mut v, event) = armed(finish(42, true));
            let mut child = v.new_context(v.image.entry, 0, 0, 0, suspended).unwrap();
            if !suspended {
                child.wait = Some(v.sys.sync.pool_wait(event, None).unwrap());
                v.scheduler.blocked += 1;
            }
            v.scheduler.queue.push_back(child);
            assert_eq!(v.run(), Err("no runnable guest thread".into()));
            assert_eq!(v.scheduler.queue.len(), 1);
            assert_eq!(v.scheduler.pools.armed.len(), 1);
        }
    }

    #[test]
    fn last_user_status_survives_running_and_queued_callbacks() {
        for (count, retire) in [(1, false), (2, false), (2, true)] {
            let mut code = finish(0x5566_7788, true);
            let callback = code.len() as u64;
            // Wait for thread 1, then increment the completion count at context + 8.
            code.extend([
                0x48, 0x89, 0xd3, 0x48, 0x8b, 0x0a, 0xba, 0xff, 0xff, 0xff, 0xff,
            ]);
            code.extend([0x48, 0x83, 0xec, 40, 0x48, 0xb8]);
            code.extend((IMPORTS + 32).to_le_bytes());
            code.extend([
                0xff, 0xd0, 0x48, 0x83, 0xc4, 40, 0x85, 0xc0, 0x74, 2, 0x0f, 0x0b,
            ]);
            code.extend([0xff, 0x43, 8]);
            code.extend(finish(0xdd, retire));
            let (mut v, _) = armed(code);
            let owner = main_handle(&mut v);
            let data = v.image.stack - 1024;
            v.image.put64(data, owner).unwrap();
            v.image.put64(data + 8, 0).unwrap();
            v.scheduler.pools.open(0).unwrap().maximum = 1;
            for _ in 0..count {
                v.cpu.gpr[1] = v.image.entry + callback;
                v.cpu.gpr[2] = data;
                v.cpu.gpr[8] = 0;
                v.threadpool("TrySubmitThreadpoolCallback").unwrap();
            }
            exited(&mut v, 0x5566_7788);
            assert_eq!(v.image.read64(data + 8), Ok(count));
            assert_eq!(v.thread_counts().0, if retire { 3 } else { 2 });
        }
    }

    fn work(handle: u64, priority: usize) -> Work {
        Work {
            pool: 1,
            priority,
            handle,
            start: 1,
            data: 0,
            outstanding: Some(Rc::new(Cell::new(1))),
            wait_result: None,
        }
    }

    #[test]
    fn cancellation_leaves_running_and_other_work_intact() {
        let mut pools = Pools::default();
        let first = work(2, 1);
        let n = first.outstanding.clone().unwrap();
        n.set(3);
        let mut pool = Pool::default();
        pool.queue[1].extend([first.clone(), work(3, 1), first.clone(), first.clone()]);
        assert_eq!(pool.pop().unwrap().handle, 2);
        pools.entries.insert(1, pool);
        pools.work.insert(2, first);
        assert!(pools.wait(2, true).unwrap().is_some());
        assert_eq!(n.get(), 1);
        let pool = pools.open(1).unwrap();
        assert_eq!(pool.pop().unwrap().handle, 3);
        assert!(pool.pop().is_none());
        n.set(0);
        assert!(pools.wait(2, false).unwrap().is_none());
    }

    #[test]
    fn priority_then_fifo_with_a_concurrency_limit() {
        let mut pool = Pool {
            maximum: 2,
            ..Default::default()
        };
        pool.queue[2].push_back(work(1, 2));
        pool.queue[0].extend([work(2, 0), work(3, 0)]);
        assert_eq!(pool.demand(), 2);
        assert_eq!(pool.pop().unwrap().handle, 2);
        assert_eq!(pool.pop().unwrap().handle, 3);
        assert!(pool.pop().is_none());
        pool.running -= 1;
        assert_eq!(pool.pop().unwrap().handle, 1);
    }
}
