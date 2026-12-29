//! The dispatcher's Rc table owns names, aliases and access policy. Native
//! imports pin only the shared core, never a reference into that table.
//! They can also create and close plain objects. The dispatcher adopts one
//! of those the first time it looks at its handle, and owns it from then on.
use super::*;
use shared::Core;
use std::sync::{
    LazyLock, RwLock, Weak,
    atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::*},
};

enum Entry {
    Owned(Weak<Core>, u32),
    // Unnamed, never duplicated or inherited.
    Native(Arc<Core>, u32),
}

pub(super) struct Table {
    shards: [RwLock<BTreeMap<u64, Entry>>; 32],
    next: AtomicU64,
    // The numbers go round below this, a power of two. It grows when all are taken.
    room: AtomicUsize,
    used: [AtomicU64; HANDLE_SLOTS / 64],
    // Set once a native object grants less than every right.
    restricted: AtomicBool,
}

impl Default for Table {
    fn default() -> Self {
        Self {
            shards: Default::default(),
            next: AtomicU64::new(0),
            room: AtomicUsize::new(HANDLE_BLOCK),
            used: std::array::from_fn(|_| AtomicU64::new(0)),
            restricted: AtomicBool::new(false),
        }
    }
}

#[derive(Default, Clone)]
pub(super) struct Handles(Arc<Table>);

impl Handles {
    fn shard(&self, h: u64) -> &RwLock<BTreeMap<u64, Entry>> {
        &self.0.shards[(h >> 2) as usize % self.0.shards.len()]
    }

    fn get(&self, h: u64, right: u32) -> Option<Arc<Core>> {
        match self.shard(h).read().unwrap().get(&h)? {
            Entry::Owned(core, access) if access & right == right => core.upgrade(),
            Entry::Owned(..) => None,
            Entry::Native(core, access) => (access & right == right).then(|| core.clone()),
        }
    }

    pub(super) fn restricted(&self) -> bool {
        self.0.restricted.load(Acquire)
    }

    pub(super) fn access(&self, h: u64) -> Option<u32> {
        match self.shard(h).read().unwrap().get(&h)? {
            Entry::Owned(_, access) | Entry::Native(_, access) => Some(*access),
        }
    }

    /// Both sides take their numbers here, in the order of the calls.
    pub(super) fn reserve(&self) -> Option<u64> {
        loop {
            let room = self.0.room.load(Relaxed);
            for _ in 0..room {
                // OVERLAPPED.hEvent reserves its low bit for suppressing completion packets.
                let index = self.0.next.fetch_add(1, Relaxed) as usize & (room - 1);
                if self.mark(index) {
                    return Some(HANDLE_BASE + ((index as u64) << 2));
                }
            }
            if room == HANDLE_SLOTS {
                return None;
            }
            let _ = (self.0.room).compare_exchange(room, 2 * room, Relaxed, Relaxed);
        }
    }

    pub(super) fn mark(&self, index: usize) -> bool {
        let bit = 1 << (index & 63);
        self.0.used[index >> 6].fetch_or(bit, AcqRel) & bit == 0
    }

    /// The number can be handed out again as soon as this returns.
    pub(super) fn remove(&self, h: u64) {
        self.shard(h).write().unwrap().remove(&h);
        self.release(h);
    }

    fn release(&self, h: u64) {
        if let Some(index) = ObjectTable::index(h) {
            self.0.used[index >> 6].fetch_and(!(1 << (index & 63)), Release);
        }
    }

    /// Withdraw an object from the native side, which can still wait for it
    /// and signal it, but can no longer close it.
    pub(super) fn adopt(&self, h: u64) -> Option<Arc<Core>> {
        let mut shard = self.shard(h).write().unwrap();
        let entry = shard.get_mut(&h)?;
        let Entry::Native(core, access) = entry else {
            return None;
        };
        let (core, access) = (core.clone(), *access);
        *entry = Entry::Owned(Arc::downgrade(&core), access);
        Some(core)
    }

    fn close(&self, h: u64) -> Option<Arc<Core>> {
        let mut shard = self.shard(h).write().unwrap();
        if !matches!(shard.get(&h)?, Entry::Native(..)) {
            return None;
        }
        let Some(Entry::Native(core, _)) = shard.remove(&h) else {
            unreachable!()
        };
        drop(shard);
        self.release(h);
        Some(core)
    }
}

impl Sync {
    pub(crate) fn suspend_interrupted(&self, tid: u32) {
        if let Some(wait) = self.interrupted.get(&tid) {
            wait.subscription.suspend();
        }
    }

    pub(super) fn publish(&mut self, h: u64, obj: Rc<Object>) {
        if obj.child.is_none() {
            let access = self.handle_info(h).access;
            self.objects
                .native
                .shard(h)
                .write()
                .unwrap()
                .insert(h, Entry::Owned(Arc::downgrade(&obj.state), access));
        }
        self.objects.insert(h, obj);
    }
}

/// When threads that only give up their turn last went back to look after what
/// the dispatcher serves. All of them may be awake and none get there otherwise.
#[derive(Default)]
pub(crate) struct Served(AtomicU64);

impl Served {
    /// As often as the dispatcher looks by itself.
    const EVERY: u64 = 1000;

    /// Sends one thread each time.
    fn due(&self) -> bool {
        static ORIGIN: LazyLock<Instant> = LazyLock::new(Instant::now);
        let now = ORIGIN.elapsed().as_micros() as u64;
        let last = self.0.load(Relaxed);
        now.saturating_sub(last) >= Self::EVERY
            && self.0.compare_exchange(last, now, Relaxed, Relaxed).is_ok()
    }
}

/// A turn that takes longer than this went to another thread.
const TAKEN: Duration = Duration::from_micros(5);

#[derive(Default)]
pub(crate) struct NativeWait {
    handles: Option<Handles>,
    active: Option<Arc<AtomicUsize>>,
    served: Option<Arc<Served>>,
    tid: u32,
    interrupted: Option<Interrupted>,
    condition_spins: u32,
    address_spins: u32,
    spare: Vec<Arc<Core>>,
    index: Index,
    // When it last came back from a condition or an address.
    woke: Option<Instant>,
}

pub(super) struct Interrupted {
    args: [u64; 5],
    target: InterruptedTarget,
    until: Option<Instant>,
    subscription: directed::Subscription,
}

enum InterruptedTarget {
    Objects(Vec<Arc<Core>>, bool),
    /// The mode of its SRW lock, or none for a critical section.
    Condition {
        teb: u64,
        shared: Option<bool>,
    },
    Address {
        teb: u64,
        compare: (usize, u64),
    },
}

fn args(cpu: &Cpu) -> [u64; 5] {
    [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9], cpu.gpr[4]]
}

impl Interrupted {
    pub(super) fn matches(&self, op: &str, cpu: &Cpu) -> bool {
        self.args == args(cpu)
            && match &self.target {
                InterruptedTarget::Condition { shared: None, .. } => {
                    op == "SleepConditionVariableCS"
                }
                InterruptedTarget::Condition { .. } => op == "SleepConditionVariableSRW",
                InterruptedTarget::Address { .. } => op == "WaitOnAddress",
                InterruptedTarget::Objects(objects, _) => match op {
                    "Sleep" | "SleepEx" => objects.is_empty(),
                    "WaitForSingleObject" | "WaitForSingleObjectEx" => objects.len() == 1,
                    "WaitForMultipleObjects" | "WaitForMultipleObjectsEx" => !objects.is_empty(),
                    _ => false,
                },
            }
    }

    pub(super) fn resume(self, sync: &Sync) -> Wait {
        let target = match self.target {
            InterruptedTarget::Condition { teb, shared } => {
                Target::condition(self.args[0], self.args[1], shared, teb)
            }
            InterruptedTarget::Address { teb, compare } => Target::Address {
                addr: self.args[0],
                compare,
                teb,
                signalled: Cell::new(None),
            },
            InterruptedTarget::Objects(objects, all) => Self::objects(sync, objects, all),
        };
        let wait = Wait {
            target,
            until: self.until,
            subscription: self.subscription,
            alertable: false,
        };
        wait.transfer();
        wait
    }

    fn objects(sync: &Sync, objects: Vec<Arc<Core>>, all: bool) -> Target {
        let mut objects: Vec<_> = objects
            .into_iter()
            .map(|state| {
                // Close and reuse may have removed every handle during the
                // flight. In that case keep the old core alive for this wait.
                sync.objects
                    .values()
                    .find(|obj| Arc::ptr_eq(&state, &obj.state))
                    .cloned()
                    .unwrap_or_else(|| {
                        let object = Object::with_core(state, None);
                        object.handles.set(0);
                        object
                    })
            })
            .collect();
        match objects.len() {
            0 => Target::Sleep,
            1 => Target::One(objects.pop().unwrap()),
            _ => Target::Group { objects, all },
        }
    }
}

impl NativeWait {
    pub(crate) fn prepare(&mut self, sys: &System, tid: u32) {
        self.tid = tid;
        if self
            .handles
            .as_ref()
            .is_none_or(|h| !Arc::ptr_eq(&h.0, &sys.sync.objects.native.0))
        {
            self.handles = Some(sys.sync.objects.native.clone());
            self.active = Some(sys.sync.active.clone());
            self.served = Some(sys.sync.served.clone());
            self.index = sys.sync.index.clone();
        }
    }

    /// A native wait gave up after enrolling. Only the dispatcher can resume
    /// that enrolment. Waiting again here would drop a signal it already holds.
    #[inline]
    pub(crate) fn suspended(&self) -> bool {
        self.interrupted.is_some()
    }

    pub(crate) fn finish(&mut self, sys: &mut System) {
        if let Some(wait) = self.interrupted.take() {
            sys.sync.interrupted.insert(self.tid, wait);
        }
    }

    pub(crate) fn create_event(&mut self, manual: bool, set: bool, access: u32) -> Option<u64> {
        self.create(State::Event { manual, set }, access)
    }

    pub(crate) fn create_semaphore(&mut self, count: i32, limit: i32, access: u32) -> Option<u64> {
        let (count, limit) = (u32::try_from(count).ok()?, u32::try_from(limit).ok()?);
        if limit == 0 || count > limit {
            return None;
        }
        self.create(State::Semaphore { count, limit }, access)
    }

    fn create(&mut self, state: State, access: u32) -> Option<u64> {
        let access = HandleInfo::timer(access, false)?.access;
        let handles = self.handles.as_ref()?;
        let access = if access == SYNC_ALL {
            THREAD_ALL
        } else {
            handles.0.restricted.store(true, Release);
            access
        };
        let h = handles.reserve()?;
        let core = match self.spare.pop() {
            Some(mut core) => {
                Arc::get_mut(&mut core).unwrap().reset(state);
                core
            }
            None => Core::new(state),
        };
        let shard = handles.shard(h);
        shard
            .write()
            .unwrap()
            .insert(h, Entry::Native(core, access));
        Some(h)
    }

    /// A thread that still waits for the object keeps it alive, as in Windows.
    pub(crate) fn close(&mut self, h: u64) -> Option<u64> {
        ObjectTable::index(h)?;
        let mut core = self.handles.as_ref()?.close(h)?;
        if self.spare.len() < 16 && Arc::get_mut(&mut core).is_some() {
            self.spare.push(core);
        }
        Some(1)
    }

    pub(crate) fn thread_exit_code(&self, h: u64) -> Option<u32> {
        if h == u64::MAX - 1 {
            return Some(259);
        }
        let obj = self.handles.as_ref()?.get(h, QUERY_INFO)?;
        match obj.get() {
            State::Thread(_, code) => Some(code.unwrap_or(259)),
            _ => None,
        }
    }

    pub(crate) fn signal(&self, h: u64, set: bool) -> Option<u64> {
        crate::timeline::note(["reset", "set"][usize::from(set)], h, 0);
        let obj = self.handles.as_ref()?.get(h, 2)?;
        let mut inner = obj.lock();
        (inner.scans == 0 && inner.signal(set)).then_some(1)
    }

    pub(crate) fn release(&self, h: u64, add: Option<i32>) -> Option<u32> {
        let obj = self
            .handles
            .as_ref()?
            .get(h, if add.is_some() { 2 } else { 0 })?;
        crate::timeline::note("release", h, 0);
        let mut inner = obj.lock();
        if inner.scans != 0 {
            return None;
        }
        inner.release(add, self.tid).ok()
    }

    pub(crate) fn timer(&self, h: u64, arm: Option<(i64, u32)>) -> Option<u64> {
        let obj = self.handles.as_ref()?.get(h, TIMER_MODIFY_STATE)?;
        let (deadline, period) = match arm {
            Some((i64::MAX, period)) => (None, period),
            Some((ticks, period)) => (Some(timer_deadline(ticks)?.0), period),
            None => (None, 0),
        };
        let mut inner = obj.lock();
        if inner.scans != 0 {
            return None;
        }
        let State::Timer(timer) = &mut inner.state else {
            return None;
        };
        if timer.apc {
            return None;
        }
        timer.configure(deadline, period, arm.is_none(), false);
        inner.notify();
        Some(1)
    }

    /// Whether this thread is the last one that can return to the dispatcher to
    /// look after what it serves: files in progress, armed pools, outputs.
    fn needed(&self, service: bool) -> bool {
        service && self.active.as_ref().is_none_or(|n| n.load(Acquire) <= 1)
    }

    pub(crate) fn single(&mut self, cpu: &Cpu, service: bool) -> Option<u64> {
        let Some(obj) = self.handles.as_ref()?.get(cpu.gpr[1], SYNCHRONIZE) else {
            return count(Reason::Unknown);
        };
        let ms = cpu.gpr[2] as u32;
        let mut inner = obj.lock();
        if inner.ready(None, self.tid, None) {
            return Some(inner.acquire(self.tid));
        }
        if ms == 0 {
            return Some(WAIT_TIMEOUT);
        }
        if self.needed(service) {
            return count(Reason::Alone);
        }
        let spin = matches!(
            inner.state,
            State::Event { manual: false, .. } | State::Semaphore { .. }
        );
        let until = deadline(ms);
        let registration = directed::Registration::new(&cpu.interrupt, true, until);
        inner.subscribe(&registration.wake, 0);
        drop(inner);
        if spin {
            registration.spin();
            if let Some(result) = registration.wake.take_grant() {
                return Some(result);
            }
        }
        self.park(cpu, &[obj], false, until, registration, service)
    }

    pub(crate) fn multiple(
        &mut self,
        cpu: &Cpu,
        handles: impl Iterator<Item = u64>,
        service: bool,
    ) -> Option<u64> {
        let table = self.handles.as_ref()?;
        let mut objects = Vec::with_capacity(handles.size_hint().0);
        for handle in handles {
            let core = table.get(handle, SYNCHRONIZE)?;
            if objects.iter().any(|o| Arc::ptr_eq(o, &core)) {
                return None;
            }
            objects.push(core);
        }
        let all = cpu.gpr[8] as u32 != 0;
        if let Some(result) = take_group(&objects, self.tid, all, None) {
            return Some(result);
        }
        let ms = cpu.gpr[9] as u32;
        if ms == 0 {
            return Some(WAIT_TIMEOUT);
        }
        if self.needed(service) {
            return count(Reason::Alone);
        }
        let until = deadline(ms);
        let registration =
            directed::Registration::new(&cpu.interrupt, !all || objects.len() == 1, until);
        for (index, obj) in objects.iter().enumerate() {
            obj.subscribe(&registration.wake, index as u8);
        }
        self.park(cpu, &objects, all, until, registration, service)
    }

    fn give_way(&self, cpu: &Cpu, service: bool) -> Option<()> {
        if cpu.interrupt.load(Acquire) != 0
            || self.needed(service)
            || service && self.served.as_ref().is_none_or(|served| served.due())
        {
            return None;
        }
        self.index.help();
        std::thread::yield_now();
        Some(())
    }

    /// Says whether another thread ran. Some programs sleep if not.
    pub(crate) fn switch(&self, cpu: &Cpu, service: bool) -> Option<bool> {
        let start = Instant::now();
        self.give_way(cpu, service)?;
        Some(start.elapsed() > TAKEN)
    }

    pub(crate) fn sleep(&mut self, cpu: &Cpu, service: bool) -> Option<u64> {
        let ms = cpu.gpr[1] as u32;
        if ms == 0 {
            return self.give_way(cpu, service).map(|()| 0);
        }
        if self.needed(service) {
            return None;
        }
        let until = deadline(ms);
        let registration = directed::Registration::new(&cpu.interrupt, false, until);
        self.park(cpu, &[], false, until, registration, service)
    }

    /// Whether this thread came back from such a wait a moment ago. A signal may
    /// then leave it to another thread, see chain.rs.
    fn brief(&self) -> bool {
        self.woke.is_some_and(|at| at.elapsed() < chain::SMALL)
    }

    /// `shared` is the mode of an SRW lock, or none for a critical section.
    pub(crate) fn condition(
        &mut self,
        cpu: &Cpu,
        (index, teb, service): (&Index, u64, bool),
        shared: Option<bool>,
        release: impl FnOnce(),
        reacquire: impl FnOnce() -> bool,
    ) -> Option<bool> {
        let active = self.active.as_ref()?;
        let until = deadline(cpu.gpr[8] as u32);
        let registration =
            directed::Registration::new(&cpu.interrupt, false, until).brief(self.brief());
        let subscription =
            directed::Subscription::condition(index, cpu.gpr[1], until, Some(&registration));
        release();
        let success = {
            let _wait = crate::recorder::span(65, self.tid.into(), "ConditionVariable");
            let _asleep = Asleep::new("condition", cpu.gpr[1]);
            registration.condition(index, &mut self.condition_spins, active, service)
        };
        self.woke = chain::shared().then(Instant::now);
        if let Some(success) = success
            && reacquire()
        {
            return Some(success);
        }
        // The unlock has committed. Preserve the exact subscription across
        // suspension and transfer, even if the producer hasn't signalled yet.
        self.interrupted = Some(Interrupted {
            args: args(cpu),
            target: InterruptedTarget::Condition { teb, shared },
            until,
            subscription,
        });
        None
    }

    /// `load` reads the watched value, again once this thread is enrolled.
    pub(crate) fn address(
        &mut self,
        cpu: &Cpu,
        (index, teb, service): (&Index, u64, bool),
        (size, expected): (usize, u64),
        load: impl Fn() -> u64,
    ) -> Option<bool> {
        let active = self.active.as_ref()?;
        let until = deadline(cpu.gpr[9] as u32);
        let registration =
            directed::Registration::new(&cpu.interrupt, false, until).brief(self.brief());
        let Some(subscription) =
            directed::Subscription::address(index, cpu.gpr[1], &registration, || {
                load() == expected
            })
        else {
            return Some(true);
        };
        let success = {
            let _wait = crate::recorder::span(65, self.tid.into(), "WaitOnAddress");
            let _asleep = Asleep::new("address", cpu.gpr[1]);
            registration.condition(index, &mut self.address_spins, active, service)
        };
        self.woke = chain::shared().then(Instant::now);
        if success.is_some() {
            return success;
        }
        // Stopped while enrolled. The dispatcher continues this same wait.
        self.interrupted = Some(Interrupted {
            args: args(cpu),
            target: InterruptedTarget::Address {
                teb,
                compare: (size, expected),
            },
            until,
            subscription,
        });
        None
    }

    fn park(
        &mut self,
        cpu: &Cpu,
        objects: &[Arc<Core>],
        all: bool,
        until: Option<Instant>,
        registration: directed::Registration<'_>,
        service: bool,
    ) -> Option<u64> {
        let reason = match objects.len() {
            0 => "Sleep",
            1 => "WaitForSingleObject",
            _ => "WaitForMultipleObjects",
        };
        let _wait = crate::recorder::span(65, self.tid.into(), reason);
        let _asleep = Asleep::new("sleep", cpu.gpr[1]);
        let active = self.active.as_ref()?;
        self.index.help();
        while registration.arm() {
            // Arm before the final test. A concurrent notification changes
            // PARKED to zero, so the kernel cannot sleep through that wake.
            let result = match objects {
                [] => None,
                _ if !all || objects.len() == 1 => registration.wake.take_any(objects, self.tid),
                _ => take_group(objects, self.tid, all, until),
            };
            if result.is_some() {
                return result;
            }
            let now = Instant::now();
            if until.is_some_and(|end| now >= end) {
                return Some(if objects.is_empty() {
                    0
                } else {
                    registration.wake.expire().unwrap_or(WAIT_TIMEOUT)
                });
            }
            let mut next = until;
            for obj in objects {
                if let State::Timer(Timer {
                    set: false,
                    next: Some(at),
                    ..
                }) = obj.get()
                {
                    next = Some(next.map_or(at, |end| end.min(at)));
                }
            }
            if !registration.sleep_until(active, next, service) {
                break;
            }
        }
        count(Reason::Stopped);
        self.interrupted = Some(Interrupted {
            args: args(cpu),
            target: InterruptedTarget::Objects(objects.to_vec(), all),
            until,
            subscription: directed::Subscription::new(registration.wake.clone()),
        });
        None
    }
}

/// Why a wait for objects went to the dispatcher.
#[derive(Clone, Copy)]
enum Reason {
    Unknown,
    Alone,
    Stopped,
}
static REASONS: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

fn count(reason: Reason) -> Option<u64> {
    REASONS[reason as usize].fetch_add(1, Relaxed);
    None
}

/// Waits that went to the dispatcher: for a handle that only it knows, for want
/// of another running thread, and because the thread was told to stop.
pub(crate) fn wait_reasons() -> [u64; 3] {
    std::array::from_fn(|i| REASONS[i].load(Relaxed))
}

/// Notes that a thread sleeps, until this is dropped.
struct Asleep(u64);

impl Asleep {
    fn new(what: &'static str, id: u64) -> Self {
        crate::timeline::note(what, id, 0);
        Self(id)
    }
}

impl Drop for Asleep {
    fn drop(&mut self) {
        crate::timeline::note("woke", self.0, 0);
    }
}

pub(super) fn deadline(ms: u32) -> Option<Instant> {
    (ms != INFINITE).then(|| Instant::now() + Duration::from_millis(ms.into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering::Release;

    fn prepared(sys: &System, tid: u32) -> NativeWait {
        let mut state = NativeWait::default();
        state.prepare(sys, tid);
        state
    }

    fn armed(cpu: &Cpu) {
        let stop = Instant::now() + Duration::from_secs(2);
        while cpu.interrupt.load(Acquire) != parker::PARKED {
            assert!(Instant::now() < stop, "native wait did not arm");
            std::thread::yield_now();
        }
    }

    fn event() -> Rc<Object> {
        Object::new(
            State::Event {
                manual: false,
                set: false,
            },
            None,
        )
    }

    #[test]
    fn native_objects_share_numbers_and_belong_to_the_dispatcher_once_seen() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let mut native = prepared(&sys, 1);
        let mut call = |op: &str, args: [u64; 4]| {
            let mut cpu = Cpu::default();
            cpu.gpr[4] = img.stack;
            for (reg, value) in [1, 2, 8, 9].into_iter().zip(args) {
                cpu.gpr[reg] = value;
            }
            let result = sys.synchronize(op, &cpu, &mut img).unwrap();
            (result, sys.sync.objects.spare.len())
        };
        // Numbers advance in call order, whoever creates the object.
        let a = native.create_semaphore(1, 2, SYNC_ALL).unwrap();
        let b = call("CreateEventW", [0, 0, 1, 0]).0;
        let c = native.create_event(true, false, SYNC_ALL).unwrap();
        assert_eq!([a, b, c], [0, 4, 8].map(|n| HANDLE_BASE + n));
        assert_eq!(native.create_semaphore(3, 2, SYNC_ALL), None);
        assert_eq!(native.create_semaphore(0, 0, SYNC_ALL), None);
        assert_eq!(native.create_semaphore(-1, 2, SYNC_ALL), None);
        // The dispatcher's own objects are not for the native side to close.
        assert_eq!(native.close(b), None);
        assert_eq!(native.close(b + 1), None);
        assert_eq!(native.close(0x3001), None);
        // Protection against closing, set through the dispatcher, holds.
        assert_eq!(call("SetHandleInformation", [a, 2, 2, 0]).0, 1);
        assert_eq!(native.close(a), None);
        assert_eq!(call("CloseHandle", [a, 0, 0, 0]).0, 0);
        assert_eq!(native.release(a, Some(1)), Some(1));
        assert_eq!(call("SetHandleInformation", [a, 2, 0, 0]).0, 1);
        assert_eq!(call("CloseHandle", [a, 0, 0, 0]), (1, 1));
        assert_eq!(native.release(a, Some(1)), None);
        // An untouched native object closes on either side, exactly once.
        assert_eq!(native.close(c), Some(1));
        assert_eq!(native.close(c), None);
        assert!(!sys.sync.owns(c));
        let d = native.create_event(false, true, SYNC_ALL).unwrap();
        assert_eq!(d, HANDLE_BASE + 12);
        sys.sync.close(d);
        assert_eq!(native.signal(d, true), None);
        assert_eq!(native.close(d), None);
    }

    #[test]
    fn reduced_rights_hold_on_both_sides() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let mut native = prepared(&sys, 1);
        let mut call = |op: &str, args: [u64; 2]| {
            let mut cpu = Cpu::default();
            cpu.gpr[4] = img.stack;
            cpu.gpr[1] = args[0];
            cpu.gpr[2] = args[1];
            sys.synchronize(op, &cpu, &mut img).unwrap()
        };
        // Unity's semaphores: everything but the right to query.
        let sem = native.create_semaphore(0, 1, 0x1f0002).unwrap();
        assert_eq!(native.release(sem, Some(1)), Some(0));
        let mut cpu = Cpu::default();
        cpu.gpr[1] = sem;
        assert_eq!(native.single(&cpu, false), Some(0));
        assert_eq!(call("WaitForSingleObject", [sem, 0]), WAIT_TIMEOUT);
        assert_eq!(call("CloseHandle", [sem, 0]), 1);
        // Seen first by either side, a missing right is still missing.
        for adopted in [false, true] {
            let wait = native.create_event(true, false, SYNCHRONIZE).unwrap();
            let set = native.create_event(true, false, 2).unwrap();
            if adopted {
                // An unwritable output fails after the object was adopted.
                assert_eq!(call("GetHandleInformation", [wait, 0]), 0);
            }
            assert_eq!(native.signal(wait, true), None);
            assert_eq!(call("SetEvent", [wait, 0]), 0);
            assert_eq!(call("WaitForSingleObject", [wait, 0]), WAIT_TIMEOUT);
            assert_eq!(native.signal(wait, true), None);
            cpu.gpr[1] = set;
            assert_eq!(native.signal(set, true), Some(1));
            assert_eq!(native.single(&cpu, false), None);
            assert_eq!(call("WaitForSingleObject", [set, 0]), WAIT_FAILED);
            assert_eq!(call("SetEvent", [set, 0]), 1);
            assert_eq!(call("CloseHandle", [wait, 0]), 1);
            assert_eq!(call("CloseHandle", [set, 0]), 1);
        }
        // The number's next object starts with every right again.
        for _ in 0..HANDLE_BLOCK {
            let h = native.create_event(true, false, SYNC_ALL).unwrap();
            assert_eq!(native.signal(h, true), Some(1));
            assert_eq!(native.close(h), Some(1));
        }
    }

    #[test]
    fn a_reused_native_object_keeps_nothing_from_the_previous_one() {
        let img = crate::tests::vm(&[0xc3]).image;
        let sys = System::new(&img);
        let mut native = prepared(&sys, 1);
        let mut cpu = Cpu::default();
        let h = native.create_event(true, true, SYNC_ALL).unwrap();
        assert_eq!(native.close(h), Some(1));
        assert_eq!(native.spare.len(), 1);
        let h = native.create_semaphore(0, 1, SYNC_ALL).unwrap();
        assert!(native.spare.is_empty());
        cpu.gpr[1] = h;
        assert_eq!(native.single(&cpu, false), Some(WAIT_TIMEOUT));
        assert_eq!(native.signal(h, true), None);
        assert_eq!(native.release(h, Some(2)), None);
        assert_eq!(native.release(h, Some(1)), Some(0));
        assert_eq!(native.single(&cpu, false), Some(0));
    }

    #[test]
    fn closing_a_native_object_leaves_its_waiter_parked_on_the_old_one() {
        let img = crate::tests::vm(&[0xc3]).image;
        let sys = System::new(&img);
        let mut native = prepared(&sys, 1);
        let mut waiter = prepared(&sys, 2);
        let h = native.create_event(false, false, SYNC_ALL).unwrap();
        let old = sys.sync.objects.native.get(h, 0).unwrap();
        let mut cpu = Cpu::default();
        cpu.gpr[1] = h;
        cpu.gpr[2] = 5000;
        std::thread::scope(|scope| {
            let worker = scope.spawn(|| waiter.single(&cpu, false));
            armed(&cpu);
            assert_eq!(native.close(h), Some(1));
            assert!(native.spare.is_empty());
            // Every number comes round again. None may reach the old waiter.
            for _ in 0..2 * HANDLE_BLOCK {
                let new = native.create_event(false, false, SYNC_ALL).unwrap();
                assert_eq!(native.signal(new, true), Some(1));
                assert_eq!(native.close(new), Some(1));
            }
            assert_eq!(cpu.interrupt.load(Acquire), parker::PARKED);
            assert!(old.lock().signal(true));
            assert_eq!(worker.join().unwrap(), Some(0));
        });
    }

    #[test]
    fn exhausted_numbers_go_back_to_the_dispatcher() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let mut native = prepared(&sys, 1);
        for i in 0..HANDLE_SLOTS as u64 {
            let h = native.create_event(false, false, SYNC_ALL);
            assert_eq!(h, Some(HANDLE_BASE + 4 * i));
        }
        assert_eq!(native.create_event(false, false, SYNC_ALL), None);
        assert_eq!(sys.sync.next_handle(), None);
        let mut cpu = Cpu::default();
        cpu.gpr[4] = img.stack;
        let create = "kernel32.dll!CreateEventW";
        sys.call(create, &mut cpu, &mut img, false, &[]).unwrap();
        assert_eq!(cpu.gpr[0], 0);
        // ERROR_NO_SYSTEM_RESOURCES
        assert_eq!(img.read64(img.teb + 0x68).unwrap() as u32, 1450);
        assert_eq!(native.close(HANDLE_BASE + 400), Some(1));
        assert_eq!(sys.sync.next_handle(), Some(HANDLE_BASE + 400));
        assert_eq!(native.create_event(false, false, SYNC_ALL), None);
    }

    #[test]
    fn native_and_dispatcher_threads_never_share_a_live_number() {
        const TURNS: usize = 20_000;
        let img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let owners: Vec<_> = (0..HANDLE_BLOCK).map(|_| AtomicU64::new(0)).collect();
        let claim = |h: u64, id: u64| {
            let slot = &owners[ObjectTable::index(h).unwrap()];
            assert_eq!(slot.swap(id, AcqRel), 0, "{h:#x} is still open");
        };
        let free = |h: u64, id: u64| {
            let slot = &owners[ObjectTable::index(h).unwrap()];
            assert_eq!(slot.swap(0, AcqRel), id);
        };
        let shared = AtomicU64::new(0);
        std::thread::scope(|scope| {
            for id in 1..=3u64 {
                let mut native = prepared(&sys, id as u32);
                let (claim, free, shared) = (&claim, &free, &shared);
                scope.spawn(move || {
                    let mut cpu = Cpu::default();
                    for i in 0..TURNS {
                        let h = native.create_semaphore(0, 1, SYNC_ALL).unwrap();
                        claim(h, id);
                        // Let the dispatcher adopt some of them at any point.
                        if i % 8 == 0 {
                            shared.store(h, Release);
                        }
                        assert_eq!(native.release(h, Some(1)), Some(0));
                        cpu.gpr[1] = h;
                        assert_eq!(native.single(&cpu, false), Some(0));
                        free(h, id);
                        if native.close(h).is_none() {
                            // Adopted: the dispatcher closes it below.
                            claim(h, id);
                            free(h, id);
                            while shared.compare_exchange(0, h | 1, AcqRel, Relaxed).is_err() {
                                std::thread::yield_now();
                            }
                            while shared.load(Acquire) == h | 1 {
                                std::thread::yield_now();
                            }
                        }
                    }
                });
            }
            for _ in 0..TURNS {
                let h = sys.sync.next_handle().unwrap();
                claim(h, 9);
                sys.sync.publish(h, event());
                assert!(sys.sync.signal(h, true));
                let seen = shared.swap(0, AcqRel);
                if seen & 1 != 0 {
                    assert!(sys.sync.owns(seen & !1));
                    sys.sync.close(seen & !1);
                } else if seen != 0 {
                    sys.sync.is_event(seen);
                }
                free(h, 9);
                sys.sync.close(h);
            }
            // Finish the requests of the threads that are still running.
            while Arc::strong_count(&sys.sync.objects.native.0) > 1 {
                let seen = shared.swap(0, AcqRel);
                if seen & 1 != 0 {
                    sys.sync.close(seen & !1);
                }
                std::thread::yield_now();
            }
        });
    }

    #[test]
    fn wait_any_keeps_one_grant_across_reset_and_stop() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let (a, b) = (HANDLE_BASE, HANDLE_BASE + 4);
        sys.sync.publish(a, event());
        sys.sync.publish(b, event());
        let mut cpu = Cpu::default();
        cpu.gpr[1] = 2;
        cpu.gpr[9] = 5000;
        let mut waiter = prepared(&sys, img.tid);
        let signal = prepared(&sys, 2);
        std::thread::scope(|scope| {
            let worker = scope.spawn(|| waiter.multiple(&cpu, [a, b].into_iter(), false));
            armed(&cpu);
            atomic::interrupt(&cpu.interrupt);
            assert_eq!(worker.join().unwrap(), None);
        });
        assert_eq!(cpu.interrupt.load(Acquire), 1);
        waiter.finish(&mut sys);
        assert_eq!(signal.signal(b, true), Some(1));
        assert_eq!(signal.signal(b, false), Some(1));
        assert_eq!(signal.signal(a, true), Some(1));
        sys.sync.close(b);
        sys.sync.publish(b, event());
        sys.synchronize("WaitForMultipleObjects", &cpu, &mut img)
            .unwrap();
        let wait = sys.sync.pending.take().unwrap();
        wait.subscribe(&Arc::default());
        assert_eq!(sys.poll_wait(&mut img, 1, &wait), Ok(Some(1)));
        assert_eq!(sys.sync.objects.get(&a).unwrap().take(1, None), Some(0));
        assert_eq!(sys.sync.objects.get(&b).unwrap().take(1, None), None);
    }

    #[test]
    fn a_stopped_address_wait_continues_in_the_dispatcher() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let mut waiter = prepared(&sys, img.tid);
        let index = sys.sync.index.clone();
        sys.sync.active.store(2, Release);
        let addr = img.stack - 64;
        for (ms, wake, result) in [
            (INFINITE, Some(false), 1),
            (5000, Some(true), 1),
            (30, None, 0),
        ] {
            let mut cpu = Cpu::default();
            cpu.gpr[4] = img.stack;
            for (reg, value) in [1, 2, 8, 9].into_iter().zip([addr, addr + 8, 4, ms.into()]) {
                cpu.gpr[reg] = value;
            }
            std::thread::scope(|scope| {
                let worker = scope.spawn(|| {
                    let site = (&index, img.teb, false);
                    waiter.address(&cpu, site, (4, 0), || 0)
                });
                armed(&cpu);
                atomic::interrupt(&cpu.interrupt);
                assert_eq!(worker.join().unwrap(), None);
            });
            // The wake may come before or after the dispatcher takes over.
            if wake == Some(false) {
                index.wake_address(addr, false);
            }
            let until = waiter.interrupted.as_ref().unwrap().until;
            waiter.finish(&mut sys);
            // It doesn't compare again: the value may be back by now.
            img.put64(addr, 7).unwrap();
            sys.synchronize("WaitOnAddress", &cpu, &mut img).unwrap();
            img.put64(addr, 0).unwrap();
            let wait = sys.sync.pending.take().unwrap();
            assert_eq!(wait.until, until);
            wait.subscribe(&Arc::default());
            if wake != Some(false) {
                assert_eq!(sys.poll_wait(&mut img, 1, &wait), Ok(None));
            }
            match wake {
                Some(true) => index.wake_address(addr, true),
                None => std::thread::sleep(Duration::from_millis(40)),
                _ => (),
            }
            assert_eq!(sys.poll_wait(&mut img, 1, &wait), Ok(Some(result)));
            drop(wait);
            assert!(sys.sync.interrupted.is_empty());
            assert!(sys.sync.address_action(addr, true, false).is_none());
        }
        assert_eq!(img.read64(img.teb + 0x68).unwrap() as u32, 1460);
    }

    #[test]
    fn suspension_and_thread_exit_do_not_consume_a_later_signal() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let h = HANDLE_BASE;
        sys.sync.publish(h, event());
        let mut cpu = Cpu::default();
        cpu.gpr[1] = h;
        cpu.gpr[2] = 5000;
        let mut waiter = prepared(&sys, img.tid);
        for exit in [false, true] {
            atomic::interrupt(&cpu.interrupt);
            assert_eq!(waiter.single(&cpu, false), None);
            let until = waiter.interrupted.as_ref().unwrap().until;
            waiter.finish(&mut sys);
            sys.sync.suspend_interrupted(img.tid);
            if exit {
                sys.sync.exit_thread(img.tid, 13);
            }
            assert_eq!(waiter.signal(h, true), Some(1));
            assert_eq!(sys.sync.objects.get(&h).unwrap().take(2, None), Some(0));
            if !exit {
                sys.synchronize("WaitForSingleObject", &cpu, &mut img)
                    .unwrap();
                let wait = sys.sync.pending.take().unwrap();
                assert_eq!(wait.until, until);
                wait.subscribe(&Arc::default());
                assert_eq!(sys.poll_wait(&mut img, 1, &wait), Ok(None));
                assert_eq!(waiter.signal(h, true), Some(1));
                assert_eq!(sys.poll_wait(&mut img, 1, &wait), Ok(Some(0)));
            }
            assert!(sys.sync.interrupted.is_empty());
        }
    }

    #[test]
    fn condition_stop_preserves_signal_and_deadline_through_suspension() {
        for shared in [None, Some(false), Some(true)] {
            condition_stop(shared);
        }
    }

    fn condition_stop(shared: Option<bool>) {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let tid = img.tid;
        let lock = img.stack - 256;
        let cv = lock + 64;
        let mut cpu = Cpu::default();
        cpu.gpr[1] = lock;
        cpu.gpr[4] = img.stack;
        let (init, op) = match shared {
            None => ("InitializeCriticalSection", "SleepConditionVariableCS"),
            Some(_) => ("InitializeSRWLock", "SleepConditionVariableSRW"),
        };
        sys.call(
            &format!("kernel32.dll!{init}"),
            &mut cpu,
            &mut img,
            false,
            b"",
        )
        .unwrap();
        cpu.gpr[1] = cv;
        cpu.gpr[2] = lock;
        cpu.gpr[8] = 5000;
        cpu.gpr[9] = (shared == Some(true)).into();
        // The other thread always keeps everybody out.
        let turn = |sys: &mut System, img: &mut Image, by: u32, release: bool| {
            match shared {
                None => sys.section(img, lock, by, release),
                Some(shared) => sys.lock(img, lock, by, shared && by == tid, release),
            }
            .unwrap()
        };
        sys.sync.active.store(2, Release);
        for before_stop in [false, true] {
            let mut waiter = prepared(&sys, tid);
            let index = sys.sync.index.clone();
            let teb = img.teb;
            cpu.interrupt.store(0, Release);
            assert!(turn(&mut sys, &mut img, tid, false));
            std::thread::scope(|scope| {
                let peer = scope.spawn(|| {
                    if !before_stop {
                        armed(&cpu);
                        atomic::interrupt(&cpu.interrupt);
                    }
                });
                assert_eq!(
                    waiter.condition(
                        &cpu,
                        (&index, teb, true),
                        shared,
                        || {
                            assert!(turn(&mut sys, &mut img, tid, true));
                            if before_stop {
                                assert!(index.wake_condition(cv, false, true));
                            }
                        },
                        || {
                            // Interrupt during reacquisition of an already signalled wait.
                            assert!(before_stop);
                            atomic::interrupt(&cpu.interrupt);
                            false
                        }
                    ),
                    None
                );
                peer.join().unwrap();
            });
            let until = waiter.interrupted.as_ref().unwrap().until;
            waiter.finish(&mut sys);
            sys.sync.suspend_interrupted(tid);
            assert!(turn(&mut sys, &mut img, 2, false));
            if !before_stop {
                assert!(index.wake_condition(cv, false, true));
            }
            sys.synchronize(op, &cpu, &mut img).unwrap();
            let wait = sys.sync.pending.take().unwrap();
            assert_eq!(wait.until, until);
            wait.subscribe(&Arc::default());
            assert_eq!(sys.poll_wait(&mut img, tid, &wait), Ok(None));
            assert!(sys.sync.address_action(cv, false, false).is_none());
            assert!(turn(&mut sys, &mut img, 2, true));
            assert!(wait.notified());
            assert_eq!(sys.poll_wait(&mut img, tid, &wait), Ok(Some(1)));
            assert!(turn(&mut sys, &mut img, tid, true));
            assert!(sys.sync.interrupted.is_empty());
            assert_eq!(sys.sync.active.load(Acquire), 2);
        }
    }

    #[test]
    fn wait_all_rechecks_timers_and_never_partially_consumes() {
        let img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let (a, b) = (HANDLE_BASE, HANDLE_BASE + 4);
        sys.sync.publish(
            a,
            Object::new(State::Semaphore { count: 1, limit: 2 }, None),
        );
        sys.sync
            .publish(b, Object::new(State::Timer(Timer::default()), None));
        let mut cpu = Cpu::default();
        cpu.gpr[8] = 1;
        let mut waiter = prepared(&sys, img.tid);
        let signal = prepared(&sys, 2);
        assert_eq!(
            waiter.multiple(&cpu, [a, b].into_iter(), false),
            Some(WAIT_TIMEOUT)
        );
        cpu.gpr[9] = 5000;
        std::thread::scope(|scope| {
            let worker = scope.spawn(|| waiter.multiple(&cpu, [a, b].into_iter(), false));
            armed(&cpu);
            assert_eq!(signal.release(a, Some(1)), Some(1));
            assert_eq!(signal.timer(b, Some((-10_000, 0))), Some(1));
            assert_eq!(worker.join().unwrap(), Some(0));
        });
        assert_eq!(cpu.interrupt.load(Acquire), 0);
        assert_eq!(signal.release(a, Some(1)), Some(1));
    }

    #[test]
    fn pool_waits_cover_all_aliases_only_until_cancelled() {
        let img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let obj = event();
        let (a, b) = (HANDLE_BASE, HANDLE_BASE + 4);
        sys.sync.publish(a, obj.clone());
        let first = sys.sync.pool_wait(a, None).unwrap();
        obj.handles.set(2);
        sys.sync.publish(b, obj);
        let second = sys.sync.pool_wait(b, None).unwrap();
        let signal = prepared(&sys, 2);
        assert_eq!(signal.signal(b, true), None);
        drop(first);
        assert_eq!(signal.signal(a, true), None);
        drop(second);
        assert_eq!(signal.signal(a, true), Some(1));
    }

    #[test]
    fn native_join_tracks_activity_and_abandons_mutex_on_exit() {
        let img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let h = HANDLE_BASE;
        sys.sync.thread(0x3002);
        sys.sync.publish(
            h,
            Object::new(
                State::Mutex {
                    owner: 2,
                    depth: 1,
                    abandoned: false,
                },
                None,
            ),
        );
        let mut waiter = prepared(&sys, img.tid);
        let mut cpu = Cpu::default();
        cpu.gpr[1] = 0x3002;
        cpu.gpr[2] = INFINITE.into();
        sys.sync.active.store(2, Release);
        let active = sys.sync.active.clone();
        std::thread::scope(|scope| {
            let worker = scope.spawn(|| waiter.single(&cpu, false));
            armed(&cpu);
            sys.sync.exit_thread(2, 77);
            assert_eq!(worker.join().unwrap(), Some(0));
        });
        assert_eq!(active.load(Acquire), 2);
        assert_eq!(waiter.thread_exit_code(0x3002), Some(77));
        cpu.gpr[1] = h;
        cpu.gpr[2] = 0;
        assert_eq!(waiter.single(&cpu, false), Some(WAIT_ABANDONED));
        assert_eq!(waiter.single(&cpu, false), Some(0));
        assert_eq!(waiter.release(h, None), Some(0));
        assert_eq!(waiter.release(h, None), Some(0));
        assert_eq!(waiter.release(h, None), None);
    }
}
