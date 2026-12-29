use super::chain::Crowd;
use super::*;
use std::cell::{OnceCell, RefCell};
use std::collections::VecDeque;
use std::sync::atomic::AtomicU32;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::*};
use std::sync::{Mutex, OnceLock, Weak};

const WAITING: u8 = 0;
const SIGNALLED: u8 = 1;
const EXPIRED: u8 = u8::MAX;

pub(super) struct Wake {
    parker: OnceLock<Arc<Parker>>,
    // Only a native registration can publish an interrupt word. Detach
    // under the same mutex before returning the CPU to its scheduler.
    native: Mutex<Option<usize>>,
    // The parker consumes its token outside the dispatcher. Keep a separate
    // bit until this thread actually resumes, for scheduler idle detection.
    notified: AtomicBool,
    suspended: AtomicBool,
    direct: bool,
    outcome: AtomicU8,
    // Set while a queue of the index holds this wake.
    queued: AtomicBool,
    // Its thread was roused and has to look for others that still sleep.
    expected: AtomicBool,
    brief: AtomicBool,
    until: Option<Instant>,
}

impl Wake {
    fn new(direct: bool, until: Option<Instant>) -> Self {
        Self {
            parker: OnceLock::new(),
            native: Mutex::new(None),
            notified: AtomicBool::new(false),
            suspended: AtomicBool::new(false),
            direct,
            outcome: AtomicU8::new(WAITING),
            queued: AtomicBool::new(false),
            expected: AtomicBool::new(false),
            brief: AtomicBool::new(false),
            until,
        }
    }

    pub(super) fn suspend(&self) {
        self.suspended.store(true, Release);
    }

    // Outcomes 1..=64 encode the winning index. Producers of different
    // objects and the waiter's last readiness test compete for one grant.
    pub(super) fn expire(&self) -> Option<u64> {
        match self.outcome.swap(EXPIRED, AcqRel) {
            WAITING | EXPIRED => None,
            granted => Some(u64::from(granted - SIGNALLED)),
        }
    }

    pub(super) fn take_grant(&self) -> Option<u64> {
        if self.outcome.load(Acquire) != WAITING {
            return self.expire();
        }
        None
    }

    pub(super) fn take_any(&self, objects: &[impl shared::Waitable], tid: u32) -> Option<u64> {
        for (index, object) in objects.iter().enumerate() {
            if self.outcome.load(Acquire) != WAITING {
                return self.expire();
            }
            let mut guard = object.core().lock();
            if guard.ready(None, tid, self.until) {
                if self
                    .outcome
                    .compare_exchange(WAITING, EXPIRED, AcqRel, Acquire)
                    .is_err()
                {
                    return self.expire();
                }
                return Some(index as u64 + guard.acquire(tid));
            }
        }
        self.take_grant()
    }

    pub(super) fn notify(&self) {
        if !self.notified.swap(true, AcqRel) {
            self.rouse();
        }
    }

    /// Tells the scheduler that the wait is over. True if somebody still has to
    /// rouse its thread. Those that wait in the dispatcher come back at once.
    pub(super) fn announce(&self) -> bool {
        if self.notified.swap(true, AcqRel) {
            return false;
        }
        // Look for the parker after that. A thread that moves to the dispatcher
        // meanwhile publishes it first and then takes the notification back.
        if let Some(parker) = self.parker.get() {
            parker.notify();
            return false;
        }
        true
    }

    /// Returns what it was before.
    pub(super) fn expect(&self, expected: bool) -> bool {
        self.expected.swap(expected, AcqRel)
    }

    /// Whether its thread had little to do since its wait before.
    pub(super) fn brief(&self) -> bool {
        self.brief.load(Relaxed)
    }

    /// Keeps whoever rouses the thread from going on.
    #[cfg(test)]
    pub(super) fn hold(&self) -> std::sync::MutexGuard<'_, Option<usize>> {
        self.native.lock().unwrap()
    }

    /// Brings the thread back. True if it slept outside of the dispatcher.
    pub(super) fn rouse(&self) -> bool {
        if let Some(parker) = self.parker.get() {
            parker.notify();
            return false;
        }
        let parked = self.native.lock().unwrap().filter(|&addr| {
            // Registration pins the word and clears the slot on drop.
            let word = unsafe { &*(addr as *const AtomicU32) };
            // Even when the waiter hasn't armed yet, publish the
            // outcome to its next acquire CAS. Preserve a JIT stop.
            word.fetch_and(!parker::PARKED, AcqRel) == parker::PARKED
        });
        // The waiter takes the slot's mutex as soon as it runs.
        if let Some(addr) = parked {
            parker::wake(addr as *const AtomicU32);
        }
        parked.is_some()
    }

    // Simple, non-alertable waits can receive an event or semaphore directly
    // under its lock. This keeps a following reset from retracting the wake.
    pub(super) fn grant(&self, state: &mut State, index: u8) {
        if self.suspended.load(Acquire) {
            return;
        }
        if self.direct {
            match state {
                State::Event { manual, set } => {
                    if *set && self.signal_at(index, self.until) && !*manual {
                        *set = false;
                    }
                    return;
                }
                State::Semaphore { count, .. } => {
                    if *count != 0 && self.signal_at(index, self.until) {
                        *count -= 1;
                    }
                    return;
                }
                _ => (),
            }
        }
        self.notify();
    }

    fn signal_at(&self, index: u8, until: Option<Instant>) -> bool {
        let granted = self.settle(index, until);
        if granted.is_some() {
            self.notify();
        }
        granted == Some(true)
    }

    // Decide the wait without waking its thread. None if already decided.
    fn settle(&self, index: u8, until: Option<Instant>) -> Option<bool> {
        let expired = until.is_some_and(|until| Instant::now() >= until);
        let result = if expired { EXPIRED } else { SIGNALLED + index };
        self.outcome
            .compare_exchange(WAITING, result, AcqRel, Acquire)
            .is_ok()
            .then_some(!expired)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Key {
    Address(u64, bool),
    Reacquire(u64, bool),
    Apc(u32),
}

type QueueMap = BTreeMap<Key, Vec<Weak<Wake>>>;

#[derive(Default, Clone)]
pub(crate) struct Index(Arc<Table>);

#[derive(Default)]
struct Table {
    shards: [Shard; 32],
    crowd: Crowd,
}

#[derive(Default)]
struct Shard {
    queues: Mutex<QueueMap>,
    conditions: AtomicU32,
}

impl Index {
    fn shard(&self, key: Key) -> &Shard {
        let n = match key {
            Key::Address(addr, _) | Key::Reacquire(addr, _) => addr >> 3,
            Key::Apc(tid) => tid as u64,
        };
        &self.0.shards[n as usize % self.0.shards.len()]
    }

    #[cfg(test)]
    pub(super) fn crowd(&self) -> &Crowd {
        &self.0.crowd
    }

    /// Rouses those that were left to other threads. For whoever sleeps next.
    #[inline]
    pub(crate) fn help(&self) {
        self.0.crowd.help();
    }

    pub(crate) fn wake_condition(&self, addr: u64, all: bool, concurrent: bool) -> bool {
        let key = Key::Address(addr, false);
        // Enrolment, including the dispatcher path, precedes the release of
        // the guest lock. An empty shard needs just this acquire load.
        if self.shard(key).conditions.load(Acquire) == 0 {
            return true;
        }
        crate::timeline::note("wake-condition", addr, all.into());
        if !concurrent {
            // Cooperative waits need the scheduler's next scan moved forward.
            return false;
        }
        self.0.crowd.wake(self.decide(key, all), all);
        true
    }

    // A decided wait leaves its queue here. The next signals then skip it, and
    // its thread doesn't need this mutex to detach. Nobody wakes a thread while
    // holding the mutex: that thread would run straight into it.
    fn decide(&self, key: Key, all: bool) -> VecDeque<Arc<Wake>> {
        let shard = self.shard(key);
        let mut decided = VecDeque::new();
        let mut map = shard.queues.lock().unwrap();
        let Some(queue) = map.get_mut(&key) else {
            return decided;
        };
        let mut taken = 0;
        for w in queue.iter() {
            taken += 1;
            let Some(wake) = w.upgrade() else { continue };
            wake.queued.store(false, Release);
            let granted = wake.settle(0, wake.until);
            if granted.is_some() {
                decided.push_back(wake);
            }
            if granted == Some(true) && !all {
                break;
            }
        }
        queue.drain(..taken);
        if queue.is_empty() {
            map.remove(&key);
        }
        if matches!(key, Key::Address(_, false)) {
            shard.conditions.fetch_sub(taken as u32, Release);
        }
        decided
    }

    pub(crate) fn wake_address(&self, addr: u64, all: bool) {
        crate::timeline::note("wake-address", addr, all.into());
        let decided = self.decide(Key::Address(addr, true), all);
        self.0.crowd.wake(decided, all);
    }

    pub(crate) fn notify_lock(&self, addr: u64, srw: bool) {
        self.notify(Key::Reacquire(addr, srw));
    }

    pub(super) fn notify(&self, key: Key) {
        if let Some(queue) = self.shard(key).queues.lock().unwrap().get(&key) {
            for wake in queue.iter().filter_map(Weak::upgrade) {
                wake.notify();
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Subscription {
    scan: bool,
    wake: OnceCell<Arc<Wake>>,
    entry: RefCell<Option<(Index, Key)>>,
}

impl Subscription {
    pub(super) fn new(wake: Arc<Wake>) -> Self {
        Self {
            wake: OnceCell::from(wake),
            scan: false,
            entry: RefCell::default(),
        }
    }

    pub(super) fn condition(
        index: &Index,
        addr: u64,
        until: Option<Instant>,
        native: Option<&Registration<'_>>,
    ) -> Self {
        let wake = native.map_or_else(|| Arc::new(Wake::new(false, until)), |r| r.wake.clone());
        let subscription = Self::new(wake);
        subscription.index(index, Key::Address(addr, false));
        subscription
    }

    /// None if the value had already changed. Producers change it first and
    /// then take the same mutex, so no wake is lost between both loads.
    pub(super) fn address(
        index: &Index,
        addr: u64,
        native: &Registration<'_>,
        unchanged: impl FnOnce() -> bool,
    ) -> Option<Self> {
        let key = Key::Address(addr, true);
        let subscription = Self::new(native.wake.clone());
        let mut map = index.shard(key).queues.lock().unwrap();
        if !unchanged() {
            return None;
        }
        map.entry(key)
            .or_default()
            .push(Arc::downgrade(&native.wake));
        native.wake.queued.store(true, Release);
        subscription.entry.replace(Some((index.clone(), key)));
        drop(map);
        Some(subscription)
    }

    pub(super) fn suspend(&self) {
        if let Some(wake) = self.wake.get() {
            wake.suspend();
        }
    }

    fn index(&self, index: &Index, key: Key) {
        let Some(wake) = self.wake.get() else { return };
        if self
            .entry
            .borrow()
            .as_ref()
            .is_some_and(|(_, old)| *old == key)
        {
            return;
        }
        self.detach();
        let shard = index.shard(key);
        let mut map = shard.queues.lock().unwrap();
        map.entry(key).or_default().push(Arc::downgrade(wake));
        wake.queued.store(true, Release);
        if matches!(key, Key::Address(_, false)) {
            shard.conditions.fetch_add(1, Release);
        }
        self.entry.replace(Some((index.clone(), key)));
    }

    fn detach(&self) {
        let Some((index, key)) = self.entry.take() else {
            return;
        };
        let wake = self.wake.get().unwrap();
        if !wake.queued.load(Acquire) {
            return;
        }
        let shard = index.shard(key);
        let mut map = shard.queues.lock().unwrap();
        // A signal may have removed it before this thread got the mutex.
        if !wake.queued.swap(false, AcqRel) {
            return;
        }
        let queue = map.get_mut(&key).unwrap();
        let ptr = Arc::as_ptr(wake);
        queue.retain(|w| w.as_ptr() != ptr);
        if queue.is_empty() {
            map.remove(&key);
        }
        if matches!(key, Key::Address(_, false)) {
            shard.conditions.fetch_sub(1, Release);
        }
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Some(wake) = self.wake.get() {
            wake.outcome.store(EXPIRED, Release);
        }
        self.detach();
    }
}

impl Drop for Wait {
    fn drop(&mut self) {
        if self.subscription.scan {
            for obj in self.objects() {
                obj.state.lock().scans -= 1;
            }
        }
        if self.directed() {
            for obj in self.objects() {
                obj.directed.set(obj.directed.get() - 1);
            }
        }
    }
}

impl Wait {
    // Pool, message and child-process waits rely on scheduler scans. Keep
    // signals on that path only while one of those waits holds the object,
    // including signals through aliases opened after registration.
    pub(super) fn scanned(mut self) -> Self {
        for obj in self.objects() {
            obj.state.lock().scans += 1;
        }
        self.subscription.scan = true;
        self
    }

    fn objects(&self) -> &[Rc<Object>] {
        match &self.target {
            Target::One(obj) | Target::Token(obj) => std::slice::from_ref(obj),
            Target::Group { objects, .. } | Target::Input { objects, .. } => objects.as_slice(),
            _ => &[],
        }
    }

    pub(super) fn signal_directed(&self) -> bool {
        self.subscription
            .wake
            .get()
            .is_some_and(|wake| wake.signal_at(0, self.until))
    }

    /// Whether the end of this wait may come without any guest thread in the
    /// dispatcher: at its deadline, or from a thread of the device or of the
    /// sound. Everyone else who signals an object with such a wait goes there.
    pub(crate) fn polled(&self) -> bool {
        self.deadline().is_some() || self.objects().iter().any(|o| o.state.left_to_others())
    }

    /// Whether it is over because a completion port has packets.
    pub(crate) fn port_ready(&self) -> bool {
        let ready = |o: &Rc<Object>| matches!(o.state.get(), State::Port(true));
        self.objects().iter().any(ready)
    }

    pub(crate) fn subscribe(&self, parker: &Arc<Parker>) {
        if self.subscription.scan {
            return;
        }
        if let Some(wake) = self.subscription.wake.get() {
            wake.parker.get_or_init(|| parker.clone());
            wake.notified.store(false, Release);
            wake.suspended.store(false, Release);
            return;
        }
        let objects = self.objects();
        if objects.is_empty()
            && !matches!(
                self.target,
                Target::Condition { .. }
                    | Target::Address { .. }
                    | Target::Sleep
                    | Target::Section(_)
                    | Target::Lock(_, _)
            )
        {
            return;
        }
        if objects.iter().any(|o| o.child.is_some()) {
            return;
        }
        let wake = self.subscription.wake.get_or_init(|| {
            let direct = !self.alertable
                && matches!(
                    self.target,
                    Target::One(_) | Target::Token(_) | Target::Group { all: false, .. }
                );
            let wake = Wake::new(direct, self.until);
            let _ = wake.parker.set(parker.clone());
            Arc::new(wake)
        });
        // Register before the scheduler's final test. A producer that ran
        // before registration is visible in that test, one after leaves a token.
        for (index, obj) in objects.iter().enumerate() {
            obj.directed.set(obj.directed.get() + 1);
            obj.state.subscribe(wake, index as u8);
        }
    }

    pub(crate) fn suspend(&self) {
        self.subscription.suspend();
    }

    pub(crate) fn external(&self) -> bool {
        let shared = |obj: &Rc<Object>| obj.inherited.get() && Arc::strong_count(&obj.state) > 1;
        match &self.target {
            Target::One(obj) => shared(obj),
            Target::Group { objects, .. } => objects.iter().any(shared),
            _ => false,
        }
    }

    pub(super) fn take_one(&self, obj: &Object, tid: u32) -> Option<u64> {
        let Some(wake) = self.subscription.wake.get().filter(|w| w.direct) else {
            return obj.take(tid, self.until);
        };
        wake.take_any(std::slice::from_ref(&obj.state), tid)
    }

    pub(super) fn take_group(&self, objects: &[Rc<Object>], tid: u32, all: bool) -> Option<u64> {
        if let Some(wake) = self.subscription.wake.get().filter(|w| w.direct) {
            wake.take_any(objects, tid)
        } else {
            take_group(objects, tid, all, self.until)
        }
    }

    pub(super) fn expire_grant(&self) -> Option<u64> {
        self.subscription.wake.get().filter(|w| w.direct)?.expire()
    }

    pub(crate) fn directed(&self) -> bool {
        self.subscription.wake.get().is_some()
    }

    pub(crate) fn notified(&self) -> bool {
        self.subscription
            .wake
            .get()
            .is_some_and(|w| w.notified.load(Acquire))
    }

    pub(crate) fn notify(&self) {
        if let Some(wake) = self.subscription.wake.get() {
            wake.notify();
        }
    }

    // Producers lock this same shard after changing the predicate. A wake
    // before enrolment is covered by the second load. A later wake leaves
    // a retained parker token even if the caller has not yet gone to sleep.
    pub(super) fn publish_address(
        &self,
        index: &Index,
        image: &Image,
        addr: u64,
        (size, expected): (usize, u64),
    ) -> Result<bool> {
        let Some(wake) = self.subscription.wake.get() else {
            return Ok(false);
        };
        if self.subscription.entry.borrow().is_some() {
            return Ok(false);
        }
        let key = Key::Address(addr, true);
        let mut map = index.shard(key).queues.lock().unwrap();
        if atomic::address_value(image, addr, size)? != expected {
            return Ok(true);
        }
        map.entry(key).or_default().push(Arc::downgrade(wake));
        wake.queued.store(true, Release);
        self.subscription.entry.replace(Some((index.clone(), key)));
        Ok(false)
    }

    pub(super) fn index(&self, index: &Index, key: Key) {
        self.subscription.index(index, key);
    }

    pub(super) fn outcome(&self, signalled: &Cell<Option<bool>>, expired: bool) -> Option<bool> {
        if signalled.get().is_none() {
            if let Some(wake) = self.subscription.wake.get() {
                if expired {
                    let _ = wake
                        .outcome
                        .compare_exchange(WAITING, EXPIRED, AcqRel, Acquire);
                }
                match wake.outcome.load(Acquire) {
                    SIGNALLED => signalled.set(Some(true)),
                    EXPIRED => signalled.set(Some(false)),
                    _ => (),
                }
            } else if expired {
                signalled.set(Some(false));
            }
        }
        signalled.get()
    }
}

pub(crate) struct Action(Operation);

enum Operation {
    Signal(Arc<shared::Core>, bool),
    Release(Arc<shared::Core>, Option<i32>, u32),
    Wake(Index, Key, bool),
}

impl Action {
    pub(crate) fn run(self) -> std::result::Result<u32, u32> {
        match self.0 {
            Operation::Signal(obj, value) => obj.lock().signal(value).then_some(0).ok_or(6),
            Operation::Release(obj, add, tid) => obj.lock().release(add, tid),
            Operation::Wake(index, key, all) => {
                index.decide(key, all).iter().for_each(|wake| wake.notify());
                Ok(0)
            }
        }
    }
}

impl Sync {
    pub(crate) fn address_action(&self, addr: u64, by_address: bool, all: bool) -> Option<Action> {
        let key = Key::Address(addr, by_address);
        self.index.shard(key).queues.lock().unwrap().get(&key)?;
        Some(Action(Operation::Wake(self.index.clone(), key, all)))
    }

    pub(crate) fn object_action(&self, op: &str, cpu: &Cpu, tid: u32) -> Option<Action> {
        let handle = cpu.gpr[1];
        let obj = self.objects.get(&handle)?;
        if op != "ReleaseMutex" && self.restricted() && self.handle_info(handle).access & 2 == 0 {
            return None;
        }
        Some(Action(match op {
            "SetEvent" | "ResetEvent" => Operation::Signal(obj.state.clone(), op == "SetEvent"),
            "ReleaseMutex" => Operation::Release(obj.state.clone(), None, tid),
            "ReleaseSemaphore" => {
                Operation::Release(obj.state.clone(), Some(cpu.gpr[2] as i32), tid)
            }
            _ => return None,
        }))
    }
}

impl Sync {
    // Timer APCs modify a VM-local callback queue. Ordinary timers only need
    // the shared object. If a racing arm installed an APC, retry in dispatch.
    pub(crate) fn timer_action(
        &self,
        op: &str,
        cpu: &Cpu,
        image: &Image,
    ) -> Option<impl FnOnce() -> bool + Send + use<>> {
        let handle = cpu.gpr[1];
        let obj = self.objects.get(&handle)?;
        if self.handle_info(handle).access & TIMER_MODIFY_STATE == 0
            || !matches!(obj.state.get(), State::Timer(Timer { apc: false, .. }))
        {
            return None;
        }
        let cancel = op == "CancelWaitableTimer";
        let (deadline, period) = if cancel {
            (None, 0)
        } else {
            let period = cpu.gpr[8] as i32;
            if cpu.gpr[9] != 0
                || period < 0
                || cpu.gpr[2] == 0
                || op == "SetWaitableTimer"
                    && image.read64(cpu.gpr[4].wrapping_add(48)).ok()? as u32 != 0
            {
                return None;
            }
            let ticks = image.read64(cpu.gpr[2]).ok()? as i64;
            let at = if ticks == i64::MAX {
                None
            } else {
                Some(timer_deadline(ticks)?.0)
            };
            (at, period as u32)
        };
        let core = obj.state.clone();
        Some(move || {
            let mut guard = core.lock();
            let State::Timer(timer) = &mut guard.state else {
                return false;
            };
            if timer.apc {
                return false;
            }
            timer.configure(deadline, period, cancel, false);
            guard.notify();
            true
        })
    }
}

// A safepoint can stop a native wait while its producer holds the object.
// Keep the subscription across the transfer to the scheduler, but never
// keep a reference to the CPU past this guard's lifetime.
pub(super) struct Registration<'a> {
    pub(super) wake: Arc<Wake>,
    word: &'a AtomicU32,
}

impl<'a> Registration<'a> {
    pub(super) fn new(word: &'a AtomicU32, direct: bool, until: Option<Instant>) -> Self {
        Self {
            word,
            wake: Arc::new(Wake {
                native: Mutex::new(Some(std::ptr::from_ref(word) as usize)),
                ..Wake::new(direct, until)
            }),
        }
    }

    pub(super) fn spin(&self) {
        // Leave the interrupt word clear until sleeping. A short handoff
        // needs neither a kernel wake nor repeated locking of the producer.
        for _ in 0..128 {
            if self.wake.notified.load(Acquire) || self.word.load(Acquire) != 0 {
                break;
            }
            std::hint::spin_loop();
        }
    }

    /// For a thread that had little to do since its wait before.
    pub(super) fn brief(self, brief: bool) -> Self {
        self.wake.brief.store(brief, Relaxed);
        self
    }

    pub(super) fn condition(
        &self,
        index: &Index,
        spins: &mut u32,
        active: &std::sync::atomic::AtomicUsize,
        service: bool,
    ) -> Option<bool> {
        index.help();
        let success = self.decided(spins, active, service);
        self.arrive(index);
        success
    }

    /// What a thread does as soon as its wait is over. The lock of the program
    /// comes next, and others may hold it for long.
    pub(super) fn arrive(&self, index: &Index) {
        // Nobody takes a later sleep with the same word for the one that ended.
        self.detach();
        index.0.crowd.arrive(&self.wake);
    }

    fn decided(
        &self,
        spins: &mut u32,
        active: &std::sync::atomic::AtomicUsize,
        service: bool,
    ) -> Option<bool> {
        // Leave the stop word clear for short handoffs. Adapt per waiter
        // so a long-lived sleeper doesn't inherit a busy producer's budget.
        let budget = (*spins).max(50);
        if self.wake.until.is_none_or(|end| Instant::now() < end) {
            for _ in 0..budget {
                if self.word.load(Acquire) != 0 {
                    return None;
                }
                if self.wake.outcome.load(Acquire) != WAITING {
                    *spins = (budget + 10).min(200);
                    return Some(self.wake.outcome.load(Acquire) == SIGNALLED);
                }
                #[cfg(target_arch = "aarch64")]
                unsafe {
                    std::arch::asm!("yield", options(nomem, nostack, preserves_flags))
                };
                #[cfg(not(target_arch = "aarch64"))]
                std::hint::spin_loop();
            }
            *spins = (budget / 2).max(50);
        }
        while self.arm() {
            // Both timeout and signal must commit to the same outcome,
            // including a stop between notification and lock reacquisition.
            if self.wake.until.is_some_and(|end| Instant::now() >= end) {
                let _ = self
                    .wake
                    .outcome
                    .compare_exchange(WAITING, EXPIRED, AcqRel, Acquire);
            }
            let result = self.wake.outcome.load(Acquire);
            if result != WAITING {
                self.disarm();
                return Some(result == SIGNALLED);
            }
            if !self.sleep_until(active, self.wake.until, service) {
                break;
            }
        }
        None
    }

    pub(super) fn sleep_until(
        &self,
        active: &std::sync::atomic::AtomicUsize,
        until: Option<Instant>,
        service: bool,
    ) -> bool {
        // Retain a runnable guest for services and for idle detection.
        // A transition to servicing interrupts already parked flights.
        let inactive = service || until.is_none();
        if inactive
            && active
                .try_update(AcqRel, Acquire, |n| n.checked_sub(1).filter(|v| *v != 0))
                .is_err()
        {
            return false;
        }
        let remaining = until.map(|end| end.saturating_duration_since(Instant::now()));
        if remaining != Some(Duration::ZERO) {
            parker::sleep(self.word, remaining);
        }
        if inactive {
            active.fetch_add(1, AcqRel);
        }
        self.disarm();
        true
    }

    pub(super) fn arm(&self) -> bool {
        self.wake.notified.store(false, Release);
        self.word
            .compare_exchange(0, parker::PARKED, AcqRel, Acquire)
            .is_ok()
    }

    pub(super) fn disarm(&self) {
        let _ = self
            .word
            .compare_exchange(parker::PARKED, 0, AcqRel, Acquire);
    }

    /// Whoever signals from here on finds a thread that is awake.
    fn detach(&self) {
        *self.wake.native.lock().unwrap() = None;
    }
}

impl Drop for Registration<'_> {
    fn drop(&mut self) {
        self.disarm();
        self.detach();
    }
}

impl Wait {
    pub(super) fn transfer(&self) {
        for obj in self.objects() {
            obj.directed.set(obj.directed.get() + 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thread_that_moves_to_the_dispatcher_keeps_its_next_notification() {
        const N: usize = 100_000;
        let wakes: Vec<_> = (0..N).map(|_| Wake::new(false, None)).collect();
        let at = [const { AtomicU32::new(0) }; 2];
        // Both threads come to each of them at about the same time.
        let meet = |me: usize, i: usize| {
            at[me].store(i as u32 + 1, Release);
            for n in 0u32.. {
                if at[1 - me].load(Acquire) as usize > i {
                    break;
                }
                if n % 1024 == 1023 {
                    std::thread::yield_now();
                }
            }
            (0..(i * [7, 13][me]) % 32).for_each(|_| std::hint::spin_loop());
        };
        let rouse: Vec<_> = std::thread::scope(|scope| {
            let signals = scope.spawn(|| {
                let signal = |(i, wake): (usize, &Wake)| {
                    meet(0, i);
                    wake.announce()
                };
                wakes.iter().enumerate().map(signal).collect()
            });
            for (i, wake) in wakes.iter().enumerate() {
                meet(1, i);
                // What Wait::subscribe does.
                wake.parker.get_or_init(Arc::default);
                wake.notified.store(false, Release);
            }
            signals.join().unwrap()
        });
        // Nothing has woken such a thread yet, so the release of a lock has to.
        let deaf = |(wake, rouse): (&Wake, &bool)| *rouse && wake.notified.load(Acquire);
        assert_eq!(wakes.iter().zip(&rouse).filter(|&w| deaf(w)).count(), 0);
    }

    #[test]
    fn a_signalled_waiter_leaves_the_queue_before_its_thread_runs() {
        let index = Index::default();
        let (cv, other) = (0x1000, 0x1000 + 32 * 8);
        let live = |addr| {
            index
                .shard(Key::Address(addr, false))
                .conditions
                .load(Acquire)
        };
        let wait = |addr| Subscription::condition(&index, addr, None, None);
        let outcome = |s: &Subscription| s.wake.get().unwrap().outcome.load(Acquire);
        let [a, b, c, d] = [wait(cv), wait(cv), wait(other), wait(cv)];
        assert_eq!(live(cv), 4);
        assert!(index.wake_condition(cv, false, true));
        assert_eq!(
            (outcome(&a), outcome(&b), live(cv)),
            (SIGNALLED, WAITING, 3)
        );
        // An abandoned wait takes no signal. A decided one detaches only once.
        drop(b);
        drop(a);
        assert_eq!(live(cv), 2);
        assert!(index.wake_condition(cv, true, true));
        assert_eq!(
            (outcome(&d), outcome(&c), live(cv)),
            (SIGNALLED, WAITING, 1)
        );
        // Nothing is left on the first address, so this wake must reach nobody.
        assert!(index.wake_condition(cv, false, true));
        assert_eq!(outcome(&c), WAITING);
        drop((c, d));
        assert_eq!(live(cv), 0);
        assert!((index.0.shards.iter()).all(|s| s.queues.lock().unwrap().is_empty()));
    }
}
