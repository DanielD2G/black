mod apc;
mod baselib;
mod shared;
use super::*;
pub(super) use shared::Inherited;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const WAIT_ABANDONED: u64 = 0x80;
pub(crate) const WAIT_IO_COMPLETION: u64 = 0xc0;
const WAIT_TIMEOUT: u64 = 0x102;
const WAIT_FAILED: u64 = u32::MAX as u64;
const INFINITE: u32 = u32::MAX;

fn timer_deadline(ticks: i64) -> Option<(Instant, u64)> {
    let (delay, absolute) = if ticks <= 0 {
        (ticks.unsigned_abs(), 0)
    } else {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let now = 116444736000000000 + (now.as_nanos() / 100) as u64;
        ((ticks as u64).saturating_sub(now), (ticks as u64).max(now))
    };
    let at = Instant::now().checked_add(Duration::new(
        delay / 10000000,
        (delay % 10000000) as u32 * 100,
    ))?;
    Some((at, absolute))
}

fn last_tick(due: Instant, period: u32, now: Instant) -> Instant {
    let late = now.saturating_duration_since(due).as_nanos();
    let period = u128::from(period) * 1_000_000;
    if late < period {
        return due;
    }
    let remainder = late % period;
    now - Duration::from_nanos(remainder as u64)
}

#[derive(Clone, Copy, Default)]
struct Timer {
    next: Option<Instant>,
    period: u32,
    manual: bool,
    set: bool,
}

impl Timer {
    fn consume(&mut self, now: Instant) {
        if self.manual {
            return;
        }
        self.set = false;
        self.next = self.next.and_then(|due| {
            if now < due {
                return Some(due);
            }
            if self.period == 0 {
                return None;
            }
            // Coalesce missed ticks without shifting the next periodic deadline.
            last_tick(due, self.period, now).checked_add(Duration::from_millis(self.period.into()))
        });
    }
}

#[derive(Clone, Copy)]
enum State {
    Timer(Timer),
    Event {
        manual: bool,
        set: bool,
    },
    Semaphore {
        count: u32,
        limit: u32,
    },
    Mutex {
        owner: u32,
        depth: u32,
        abandoned: bool,
    },
    Thread(u32, Option<u32>),
    Child {
        thread: bool,
    },
}

pub(crate) const TERMINATE: u32 = 1;
pub(crate) const SUSPEND: u32 = 2;
pub(crate) const GET_CONTEXT: u32 = 8;
pub(crate) const SET_CONTEXT: u32 = 0x10;
pub(crate) const SET_INFO: u32 = 0x400;
pub(crate) const QUERY_INFO: u32 = 0x800;
const SYNCHRONIZE: u32 = 0x100000;
const THREAD_ALL: u32 = 0x1fffff;
const TIMER_ALL: u32 = 0x1f0003;
const TIMER_MODIFY_STATE: u32 = 2;

#[derive(Clone, Copy)]
struct HandleInfo {
    access: u32,
    flags: u32,
}

impl HandleInfo {
    fn process(request: u32, inherit: bool) -> Option<Self> {
        let mut info = Self::mapped(request, inherit, THREAD_ALL, 0x410, 0x3eb)?;
        if info.access & 0x400 != 0 {
            info.access |= 0x1000;
        }
        Some(info)
    }

    fn mapped(request: u32, inherit: bool, all: u32, read: u32, write: u32) -> Option<Self> {
        if request & !(all | 0xf2000000) != 0 {
            return None;
        }
        let mut access = request & all;
        if request & 0x12000000 != 0 {
            access = all;
        }
        if request & 0x80000000 != 0 {
            access |= 0x20000 | read;
        }
        if request & 0x40000000 != 0 {
            access |= 0x20000 | write;
        }
        if request & 0x20000000 != 0 {
            access |= 0x20000 | SYNCHRONIZE;
        }
        Some(Self {
            access,
            flags: u32::from(inherit),
        })
    }

    fn timer(request: u32, inherit: bool) -> Option<Self> {
        Self::mapped(request, inherit, TIMER_ALL, 1, TIMER_MODIFY_STATE)
    }

    fn thread(request: u32, inherit: bool) -> Option<Self> {
        let mut info = Self::mapped(
            request,
            inherit,
            THREAD_ALL,
            GET_CONTEXT | 0x40,
            TERMINATE | SUSPEND | SET_CONTEXT | 0x20,
        )?;
        if info.access & 0x40 != 0 {
            info.access |= QUERY_INFO;
        }
        if info.access & 0x20 != 0 {
            info.access |= SET_INFO;
        }
        Some(info)
    }
}

struct Object {
    shared: shared::Storage,
    child: Option<Rc<process::Child>>,
    state: Cell<State>,
    name: Option<Rc<str>>,
    handles: Cell<u32>,
}

impl Object {
    fn new(state: State, name: Option<Rc<str>>) -> Rc<Self> {
        Rc::new(Self {
            shared: Default::default(),
            child: None,
            state: Cell::new(state),
            name,
            handles: Cell::new(1),
        })
    }

    fn waiting(object: &Rc<Self>) -> bool {
        // A blocked wait holds one reference in addition to the handles and optional name.
        Rc::strong_count(object)
            > object.handles.get() as usize + usize::from(object.name.is_some())
    }

    fn deadline(&self) -> Option<Instant> {
        match self.state.get() {
            _ if self.shared.get().is_some() => Some(Instant::now() + Duration::from_millis(1)),
            State::Child { .. } => Some(Instant::now() + Duration::from_millis(1)),
            State::Timer(Timer {
                next, set: false, ..
            }) => next,
            _ => None,
        }
    }

    fn ready(&self, tid: u32) -> bool {
        match self.state.get() {
            State::Timer(mut timer) => {
                if !timer.set && timer.next.is_some_and(|due| Instant::now() >= due) {
                    timer.set = true;
                    self.state.set(State::Timer(timer));
                }
                timer.set
            }
            State::Thread(_, code) => code.is_some(),
            State::Child { .. } => self.child.as_ref().unwrap().code().is_some(),
            State::Event { set, .. } => self.count(set.into()) != 0,
            State::Semaphore { count, .. } => self.count(count) > 0,
            State::Mutex { owner, .. } => owner == 0 || owner == tid,
        }
    }

    fn acquire(&self, tid: u32) -> u64 {
        match self.state.get() {
            State::Timer(mut timer) => {
                timer.consume(Instant::now());
                self.state.set(State::Timer(timer));
            }
            State::Event { manual: false, .. } => self.publish(State::Event {
                manual: false,
                set: false,
            }),
            State::Semaphore { count, limit } => self.publish(State::Semaphore {
                count: self.count(count) - 1,
                limit,
            }),
            State::Mutex {
                depth, abandoned, ..
            } => {
                self.state.set(State::Mutex {
                    owner: tid,
                    depth: depth + 1,
                    abandoned: false,
                });
                if abandoned {
                    return WAIT_ABANDONED;
                }
            }
            _ => (),
        }
        0
    }
}

enum Target {
    One(Rc<Object>),
    Token(Rc<Object>),
    Completion(files::completion::Request),
    FileLock {
        result: Rc<Cell<Option<u32>>>,
        teb: u64,
    },
    Group {
        objects: Vec<Rc<Object>>,
        all: bool,
    },
    Callbacks(Rc<Cell<usize>>),
    #[cfg(all(feature = "lab", any(target_os = "android", black_mac_vulkan)))]
    Present12,
    Sleep,
    Messages(windows::Filter),
    Input {
        objects: Vec<Rc<Object>>,
        all: bool,
        mask: u32,
        available: bool,
        timer: Cell<Option<Instant>>,
    },
    Address {
        addr: u64,
        teb: u64,
        signalled: Cell<Option<bool>>,
    },
    InitOnce(u64),
    Section(u64),
    Lock(u64, bool),
    Condition {
        addr: u64,
        lock: u64,
        reacquiring: Cell<bool>,
        shared: Option<bool>,
        teb: u64,
        signalled: Cell<Option<bool>>,
    },
}

pub(crate) struct Wait {
    target: Target,
    pub(crate) alertable: bool,
    pub(crate) until: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Contention {
    Critical(u64),
    Once(u64),
    Reader(u64),
    Writer(u64),
}

impl Wait {
    pub(crate) fn passive(&self) -> bool {
        let pending = |o: &Rc<Object>| {
            o.shared.get().is_none()
                && matches!(
                    o.state.get(),
                    State::Thread(_, None)
                        | State::Event { set: false, .. }
                        | State::Semaphore { count: 0, .. }
                )
        };
        !self.alertable
            && self.until.is_none()
            && match &self.target {
                Target::One(o) => pending(o),
                Target::Group { objects, .. } => objects.iter().all(pending),
                _ => false,
            }
    }

    #[cfg(all(feature = "lab", any(target_os = "android", black_mac_vulkan)))]
    pub(crate) fn presenting12(&self) -> bool {
        matches!(self.target, Target::Present12)
    }

    pub(crate) fn callbacks(count: Rc<Cell<usize>>) -> Self {
        Self {
            alertable: false,
            target: Target::Callbacks(count),
            until: None,
        }
    }

    fn contention(&self) -> Option<Contention> {
        match &self.target {
            Target::Section(addr) => Some(Contention::Critical(*addr)),
            Target::InitOnce(addr) => Some(Contention::Once(*addr)),
            Target::Lock(addr, true) => Some(Contention::Reader(*addr)),
            Target::Lock(addr, false) => Some(Contention::Writer(*addr)),
            Target::Condition {
                lock,
                reacquiring,
                shared,
                ..
            } if reacquiring.get() => Some(match shared {
                None => Contention::Critical(*lock),
                Some(true) => Contention::Reader(*lock),
                Some(false) => Contention::Writer(*lock),
            }),
            _ => None,
        }
    }

    pub(crate) fn retry_import(&self) -> bool {
        matches!(self.target, Target::InitOnce(_))
    }

    pub(crate) fn completion_removed(&self) -> Option<u64> {
        match &self.target {
            Target::Completion(request) => request.removed(),
            _ => None,
        }
    }

    pub(crate) fn touches_code(&self, image: &Image, watch_end: u64) -> bool {
        let code = |addr, bytes| image.touches_code(addr, bytes, watch_end);
        match &self.target {
            Target::Completion(request) => request.touches_code(image, watch_end),
            Target::Address { teb, .. } | Target::FileLock { teb, .. } => code(*teb + 0x68, 4),
            Target::Section(addr) => code(*addr, 24),
            Target::Lock(addr, _) => code(*addr, 8),
            Target::Condition {
                lock, shared, teb, ..
            } => code(*lock, if shared.is_some() { 8 } else { 24 }) || code(*teb + 0x68, 4),
            Target::Messages(_) => true,
            #[cfg(all(feature = "lab", any(target_os = "android", black_mac_vulkan)))]
            Target::Present12 => false,
            Target::One(_)
            | Target::Callbacks(_)
            | Target::Token(_)
            | Target::Group { .. }
            | Target::InitOnce(_)
            | Target::Sleep
            | Target::Input { .. } => false,
        }
    }

    pub(crate) fn signal(&self, address: u64, by_address: bool) -> bool {
        let (addr, signalled) = match (&self.target, by_address) {
            (
                Target::Condition {
                    addr, signalled, ..
                },
                false,
            )
            | (
                Target::Address {
                    addr, signalled, ..
                },
                true,
            ) => (addr, signalled),
            _ => return false,
        };
        if *addr == address && signalled.get().is_none() {
            if self.until.is_some_and(|t| Instant::now() >= t) {
                signalled.set(Some(false));
                return false;
            }
            signalled.set(Some(true));
            true
        } else {
            false
        }
    }
    pub(crate) fn deadline(&self) -> Option<Instant> {
        let next = match &self.target {
            Target::One(obj) => obj.deadline(),
            Target::Group { objects, .. } => objects.iter().filter_map(|obj| obj.deadline()).min(),
            Target::Input { objects, timer, .. } => objects
                .iter()
                .filter_map(|obj| obj.deadline())
                .chain(timer.get())
                .min(),
            Target::Condition { signalled, .. } if signalled.get().is_some() => return None,
            _ => return self.until,
        };
        next.into_iter().chain(self.until).min()
    }
}
#[derive(Default)]
struct Lock {
    owner: u32,
    readers: BTreeMap<u32, u32>,
}

const HANDLE_BASE: u64 = 0x1_0000;
const HANDLE_SLOTS: usize = 4096;
const MAX_SPARE_OBJECTS: usize = 64;

#[derive(Default)]
struct ObjectTable {
    slots: Vec<Option<Rc<Object>>>,
    threads: BTreeMap<u64, Rc<Object>>,
    spare: Vec<Rc<Object>>,
}

impl ObjectTable {
    fn index(handle: u64) -> Option<usize> {
        // Rotating moves both reserved low bits above the valid range.
        let index = handle.wrapping_sub(HANDLE_BASE).rotate_right(2);
        (index < HANDLE_SLOTS as u64).then_some(index as usize)
    }

    fn get(&self, h: &u64) -> Option<&Rc<Object>> {
        match Self::index(*h) {
            Some(i) => self.slots.get(i)?.as_ref(),
            None => self.threads.get(h),
        }
    }

    fn insert(&mut self, h: u64, obj: Rc<Object>) {
        if let Some(i) = Self::index(h) {
            if self.slots.len() <= i {
                self.slots
                    .resize_with((i + 1).next_power_of_two().max(64), || None);
            }
            self.slots[i] = Some(obj);
        } else {
            self.threads.insert(h, obj);
        }
    }

    fn remove(&mut self, h: &u64) -> Option<Rc<Object>> {
        match Self::index(*h) {
            Some(i) => self.slots.get_mut(i)?.take(),
            None => self.threads.remove(h),
        }
    }

    fn anonymous(&mut self, state: State) -> Rc<Object> {
        if matches!(state, State::Event { .. } | State::Semaphore { .. })
            && let Some(obj) = self.spare.pop()
        {
            obj.state.set(state);
            obj.handles.set(1);
            return obj;
        }
        Object::new(state, None)
    }

    fn values(&self) -> impl Iterator<Item = &Rc<Object>> {
        self.threads.values().chain(self.slots.iter().flatten())
    }
}

#[derive(Default)]
pub(crate) struct Sync {
    objects: ObjectTable,
    names: BTreeMap<Rc<str>, Rc<Object>>,
    locks: BTreeMap<u64, Lock>,
    next: u64,
    running: BTreeMap<u32, Rc<Object>>,
    affinity: BTreeMap<u32, u64>,
    handle_info: BTreeMap<u64, HandleInfo>,
    apcs: apc::Queue,
    completion_ports: BTreeMap<u32, std::rc::Weak<files::completion::Port>>,
    pub(crate) deliver_apcs: bool,
    contended: Vec<Contention>,
    pub(crate) pending: Option<Wait>,
    pub(crate) once_callback: bool,
    pub(crate) wake: bool,
    pub(crate) yielding: bool,
    pub(crate) native_baselib: bool,
}

#[cfg(any(target_os = "android", black_mac_vulkan))]
pub(super) struct FrameWait {
    handle: u64,
    object: std::rc::Weak<Object>,
}

#[cfg(any(target_os = "android", black_mac_vulkan))]
impl FrameWait {
    pub(super) fn open(slot: &mut Option<Self>, sync: &mut Sync, limit: u32) -> u64 {
        if let Some(wait) = slot
            && let Some(object) = sync.objects.get(&wait.handle)
            && std::ptr::eq(wait.object.as_ptr(), Rc::as_ptr(object))
        {
            return wait.handle;
        }
        let Some(handle) = sync.next_handle() else {
            return 0;
        };
        let object = Object::new(
            State::Semaphore {
                count: limit,
                limit,
            },
            None,
        );
        *slot = Some(Self {
            handle,
            object: Rc::downgrade(&object),
        });
        sync.objects.insert(handle, object);
        handle
    }

    pub(super) fn update(&self, sync: &mut Sync, new_limit: Option<u32>) {
        if let Some(object) = self.object.upgrade()
            && let State::Semaphore { count, limit } = object.state.get()
        {
            let (count, limit) = if let Some(next) = new_limit {
                (next.saturating_sub(limit - count), next)
            } else {
                ((count + 1).min(limit), limit)
            };
            object.state.set(State::Semaphore { count, limit });
            sync.wake |=
                count != 0 && Rc::strong_count(&object) > object.handles.get() as usize + 1;
        }
    }
}

impl Sync {
    pub(super) fn with_main_thread(tid: u32) -> Self {
        let mut sync = Self::default();
        let object = Object::new(State::Thread(tid, None), None);
        object.handles.set(0);
        sync.running.insert(tid, object);
        sync
    }

    pub(crate) fn pool_wait(&self, handle: u64, due: Option<i64>) -> Result<Wait> {
        let obj = self
            .objects
            .get(&handle)
            .ok_or("invalid threadpool wait handle")?;
        if matches!(obj.state.get(), State::Mutex { .. }) {
            return Err("mutex is not a threadpool wait target".into());
        }
        if !self.can_wait(handle, obj) {
            return Err("threadpool wait requires SYNCHRONIZE".into());
        }
        let until = due.and_then(timer_deadline).map(|(at, _)| at);
        Ok(Wait {
            alertable: false,
            target: Target::One(obj.clone()),
            until,
        })
    }

    pub(super) fn has_live_thread(&self, tid: u32) -> bool {
        self.running.contains_key(&tid)
    }

    pub(crate) fn thread(&mut self, h: u64) {
        let tid = (h - 0x3000) as u32;
        let object = Object::new(State::Thread(tid, None), None);
        self.running.insert(tid, object.clone());
        self.objects.insert(h, object);
    }
    fn handle_info(&self, h: u64) -> HandleInfo {
        self.handle_info.get(&h).copied().unwrap_or(HandleInfo {
            access: THREAD_ALL,
            flags: 0,
        })
    }
    fn can_wait(&self, h: u64, obj: &Object) -> bool {
        self.handle_info.is_empty()
            || self.handle_info(h).access & SYNCHRONIZE != 0
            || matches!(obj.state.get(), State::Mutex { .. })
    }
    pub(super) fn child_handles(
        &mut self,
        child: Rc<process::Child>,
        inherit: [bool; 2],
    ) -> Option<[u64; 2]> {
        let mut handles = [0; 2];
        for n in 0..2 {
            let Some(h) = self.next_handle() else {
                if n == 1 {
                    self.close(handles[0]);
                }
                return None;
            };
            self.objects.insert(
                h,
                Rc::new(Object {
                    shared: Default::default(),
                    child: Some(child.clone()),
                    state: Cell::new(State::Child { thread: n == 1 }),
                    name: None,
                    handles: Cell::new(1),
                }),
            );
            if inherit[n] {
                self.handle_info.insert(
                    h,
                    HandleInfo {
                        flags: 1,
                        access: THREAD_ALL,
                    },
                );
            }
            handles[n] = h;
        }
        Some(handles)
    }
    pub(super) fn child(
        &self,
        handle: u64,
        thread: bool,
        rights: u32,
    ) -> std::result::Result<&process::Child, u32> {
        let object = self.objects.get(&handle).ok_or(6u32)?;
        if !matches!(object.state.get(), State::Child {thread:t} if t==thread) {
            return Err(6);
        }
        if self.handle_info(handle).access & rights != rights {
            return Err(5);
        }
        Ok(object.child.as_deref().unwrap())
    }
    pub(crate) fn child_thread(&self, h: u64) -> bool {
        self.child(h, true, 0).is_ok()
    }
    fn thread_state(
        &self,
        current: u32,
        h: u64,
        rights: u32,
    ) -> std::result::Result<(u32, Option<u32>), u32> {
        if h == u64::MAX - 1 {
            return Ok((current, None));
        }
        if self.child_thread(h) {
            let child = self.child(h, true, rights)?;
            return Ok((child.tid, child.code()));
        }
        let Some(State::Thread(id, code)) = self.objects.get(&h).map(|o| o.state.get()) else {
            return Err(6);
        };
        if self.handle_info(h).access & rights != rights {
            return Err(5);
        }
        Ok((id, code))
    }
    pub(crate) fn thread_id(
        &self,
        current: u32,
        h: u64,
        rights: u32,
    ) -> std::result::Result<u32, u32> {
        self.thread_state(current, h, rights).map(|(tid, _)| tid)
    }
    fn open_thread(
        &mut self,
        image: &mut Image,
        tid: u32,
        access: u32,
        inherit: bool,
    ) -> Result<u64> {
        let Some(obj) = self.running.get(&tid).cloned() else {
            return failure(image, 87, 0);
        };
        let Some(info) = HandleInfo::thread(access, inherit) else {
            return failure(image, 5, 0);
        };
        let Some(h) = self.next_handle() else {
            return failure(image, 4, 0);
        };
        self.handle_info.insert(h, info);
        obj.handles.set(obj.handles.get() + 1);
        self.objects.insert(h, obj);
        Ok(h)
    }
    pub(super) fn thread_exit_code(&self, image: &mut Image, handle: u64, out: u64) -> Result<u64> {
        let code = match self.thread_state(image.tid, handle, QUERY_INFO) {
            Ok((_, code)) => code,
            Err(error) => return failure(image, error, 0),
        };
        let Ok(p) = image.writable(out, 4) else {
            return failure(image, 998, 0);
        };
        image.mem[p..p + 4].copy_from_slice(&code.unwrap_or(259).to_le_bytes());
        Ok(1)
    }

    pub(crate) fn current_processor(&self, tid: u32) -> u32 {
        self.affinity
            .get(&tid)
            .map_or(0, |mask| mask.trailing_zeros())
    }

    pub(super) fn set_thread_affinity(
        &mut self,
        image: &mut Image,
        handle: u64,
        mask: u64,
    ) -> Result<u64> {
        let tid = match self.thread_state(image.tid, handle, SET_INFO | QUERY_INFO) {
            Ok((tid, None)) => tid,
            Ok((_, Some(_))) => return failure(image, 5, 0),
            Err(error) => return failure(image, error, 0),
        };
        let all = processor::mask();
        if mask == 0 || mask & !all != 0 {
            return failure(image, 87, 0);
        }
        // Guest threads share a host execution thread. Only constrain their virtual CPUs.
        let previous = if mask == all {
            self.affinity.remove(&tid)
        } else {
            self.affinity.insert(tid, mask)
        };
        Ok(previous.unwrap_or(all))
    }

    pub(crate) fn exit_thread(&mut self, tid: u32, code: u32) {
        self.discard_apcs(tid);
        self.completion_ports.remove(&tid);
        self.affinity.remove(&tid);
        if let Some(thread) = self.running.remove(&tid) {
            thread.state.set(State::Thread(tid, Some(code)));
        }
        for obj in self.objects.values() {
            if matches!(obj.state.get(), State::Mutex { owner, .. } if owner == tid) {
                obj.state.set(State::Mutex {
                    owner: 0,
                    depth: 0,
                    abandoned: true,
                });
            }
        }
        self.wake = true;
    }
    pub(crate) fn owns(&self, h: u64) -> bool {
        self.objects.get(&h).is_some()
    }
    pub(super) fn waiting_event(&self, h: u64) -> bool {
        self.objects.get(&h).is_some_and(|obj| {
            matches!(obj.state.get(), State::Event { set, .. } if obj.count(u32::from(set)) == 0)
                && Object::waiting(obj)
        })
    }
    pub(super) fn is_event(&self, h: u64) -> bool {
        self.objects
            .get(&h)
            .is_some_and(|obj| matches!(obj.state.get(), State::Event { .. }))
    }
    pub(super) fn signal(&mut self, h: u64, set: bool) -> bool {
        let Some(obj) = self.objects.get(&h) else {
            return false;
        };
        let State::Event { manual, .. } = obj.state.get() else {
            return false;
        };
        let _guard = obj.shared.get().map(|_| shared::lock());
        obj.publish(State::Event { manual, set });
        self.wake |= set && Object::waiting(obj);
        true
    }
    pub(crate) fn close(&mut self, h: u64) {
        if let Some(mut obj) = self.objects.remove(&h) {
            if !self.handle_info.is_empty() {
                self.handle_info.remove(&h);
            }
            obj.handles.set(obj.handles.get() - 1);
            if obj.handles.get() == 0 {
                if let Some(name) = obj.name.as_ref() {
                    self.names.remove(name);
                }
                if matches!(obj.state.get(), State::Timer(_)) {
                    self.apcs.cancel(&obj, true);
                } else if matches!(obj.state.get(), State::Event { .. } | State::Semaphore { .. })
                    && obj.name.is_none()
                    && obj.shared.get().is_none()
                    && self.objects.spare.len() < MAX_SPARE_OBJECTS
                    // Waits keep strong references and frame latency handles keep weak ones.
                    && Rc::get_mut(&mut obj).is_some()
                {
                    self.objects.spare.push(obj);
                }
            }
        }
    }
    fn next_handle(&mut self) -> Option<u64> {
        for _ in 0..HANDLE_SLOTS {
            // OVERLAPPED.hEvent reserves its low bit for suppressing completion packets.
            let index = self.next as usize & (HANDLE_SLOTS - 1);
            self.next = self.next.wrapping_add(1);
            if !matches!(self.objects.slots.get(index), Some(Some(_))) {
                return Some(HANDLE_BASE + ((index as u64) << 2));
            }
        }
        None
    }

    fn create(&mut self, op: &str, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        let [b, c, d] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let (open, kind) = if let Some(kind) = op.strip_prefix("Open") {
            (true, kind)
        } else {
            (false, op.strip_prefix("Create").unwrap_or(op))
        };
        let ex = op.ends_with("ExA") || op.ends_with("ExW");
        let flags = if ex { c as u32 } else { 0 };
        let (state, name) = if kind.starts_with("Semaphore") {
            if !open
                && ((b as i32) < 0
                    || (c as i32) <= 0
                    || b as u32 > c as u32
                    || ex && image.read64(cpu.gpr[4] + 40)? as u32 != 0)
            {
                return failure(image, 87, 0);
            }
            (
                State::Semaphore {
                    count: b as u32,
                    limit: c as u32,
                },
                d,
            )
        } else if kind.starts_with("WaitableTimer") {
            if flags & !3 != 0 {
                return failure(image, 87, 0);
            }
            let manual = if ex { flags & 1 != 0 } else { b as u32 != 0 };
            (
                State::Timer(Timer {
                    manual,
                    ..Default::default()
                }),
                if ex { b } else { c },
            )
        } else if kind.starts_with("Mutex") {
            if flags & !1 != 0 {
                return failure(image, 87, 0);
            }
            let own = if ex { flags != 0 } else { b as u32 != 0 };
            (
                State::Mutex {
                    owner: if own { image.tid } else { 0 },
                    depth: own as u32,
                    abandoned: false,
                },
                if ex { b } else { c },
            )
        } else {
            if flags & !3 != 0 {
                return failure(image, 87, 0);
            }
            let (manual, set) = if ex {
                (flags & 1 != 0, flags & 2 != 0)
            } else {
                (b as u32 != 0, c as u32 != 0)
            };
            (State::Event { manual, set }, if ex { b } else { d })
        };
        let info = if matches!(state, State::Timer(_)) {
            let access = if open {
                cpu.gpr[1] as u32
            } else if ex {
                d as u32
            } else {
                TIMER_ALL
            };
            let Some(info) = HandleInfo::timer(access, open && b as u32 != 0) else {
                return failure(image, 5, 0);
            };
            Some(info)
        } else if matches!(state, State::Event { .. } | State::Semaphore { .. }) {
            let inherit = if open {
                b as u32 != 0
            } else {
                match process::inherit_flag(image, cpu.gpr[1]) {
                    Ok(flag) => flag,
                    Err(code) => return failure(image, code, 0),
                }
            };
            let access = if open {
                cpu.gpr[1] as u32
            } else if ex && matches!(state, State::Semaphore { .. }) {
                image.read64(cpu.gpr[4] + 48)? as u32
            } else if ex {
                d as u32
            } else {
                TIMER_ALL
            };
            let Some(info) = HandleInfo::timer(access, inherit) else {
                return failure(image, 5, 0);
            };
            (info.access != TIMER_ALL || inherit).then_some(info)
        } else {
            None
        };
        let ptr = if open { c } else { name };
        let key = (ptr != 0)
            .then(|| string(image, ptr, op.ends_with('W')))
            .transpose()?
            .filter(|s| !s.is_empty());
        let Some(h) = self.next_handle() else {
            return failure(image, 4, 0);
        };
        let obj = if let Some(existing) = key.as_ref().and_then(|s| self.names.get(s.as_str())) {
            if std::mem::discriminant(&existing.state.get()) != std::mem::discriminant(&state) {
                return failure(image, 6, 0);
            }
            if !open {
                set_error(image, 183)?;
            }
            existing.handles.set(existing.handles.get() + 1);
            existing.clone()
        } else if open {
            return failure(image, if ptr == 0 { 87 } else { 2 }, 0);
        } else if let Some(key) = key {
            let name = Rc::<str>::from(key);
            let obj = Object::new(state, Some(name.clone()));
            self.names.insert(name, obj.clone());
            set_error(image, 0)?;
            obj
        } else {
            self.objects.anonymous(state)
        };
        if let Some(info) = info {
            self.handle_info.insert(h, info);
        }
        self.objects.insert(h, obj);
        Ok(h)
    }

    fn timer(&mut self, op: &str, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        let Some(obj) = self.objects.get(&cpu.gpr[1]) else {
            return failure(image, 6, 0);
        };
        let State::Timer(mut timer) = obj.state.get() else {
            return failure(image, 6, 0);
        };
        if self.handle_info(cpu.gpr[1]).access & TIMER_MODIFY_STATE == 0 {
            return failure(image, 5, 0);
        }
        if op == "CancelWaitableTimer" {
            self.apcs.cancel(obj, false);
            timer.set = obj.ready(image.tid);
            timer.next = None;
            timer.period = 0;
        } else {
            let period = cpu.gpr[8] as i32;
            if period < 0 || cpu.gpr[2] == 0 {
                return failure(image, 87, 0);
            }
            let Ok(due) = image.read64(cpu.gpr[2]) else {
                return failure(image, 998, 0);
            };
            let due = due as i64;
            let callback = cpu.gpr[9];
            let data = if callback == 0 {
                0
            } else {
                if image.code(callback).is_err() {
                    return failure(image, 998, 0);
                }
                image.read64(cpu.gpr[4].wrapping_add(40))?
            };
            let deadline = if due == i64::MAX {
                None
            } else if let Some(deadline) = timer_deadline(due) {
                Some(deadline)
            } else {
                return failure(image, 87, 0);
            };
            if callback != 0 && deadline.is_some() && !self.apcs.can_arm(obj, image.tid) {
                return failure(image, 8, 0);
            }
            if op == "SetWaitableTimer" && image.read64(cpu.gpr[4].wrapping_add(48))? as u32 != 0 {
                set_error(image, 50)?;
            }
            self.apcs.cancel(obj, false);
            timer.set = !timer.manual && obj.ready(image.tid);
            timer.next = deadline.map(|(at, _)| at);
            timer.period = if timer.manual { 0 } else { period as u32 };
            if callback != 0
                && let Some(deadline) = deadline
            {
                self.apcs
                    .arm(obj, image.tid, deadline, timer.period, callback, data);
            }
            self.wake |= Object::waiting(obj);
        }
        obj.state.set(State::Timer(timer));
        Ok(1)
    }

    fn release(&mut self, op: &str, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        let Some(obj) = self.objects.get(&cpu.gpr[1]) else {
            return failure(image, 6, 0);
        };
        let wake = match (op, obj.state.get()) {
            ("ReleaseSemaphore", State::Semaphore { count, limit }) => {
                if !self.handle_info.is_empty() && self.handle_info(cpu.gpr[1]).access & 2 == 0 {
                    return failure(image, 5, 0);
                }
                let _guard = obj.shared.get().map(|_| shared::lock());
                let count = obj.count(count);
                let add = cpu.gpr[2] as i32;
                if add <= 0 {
                    return failure(image, 87, 0);
                }
                if add as u32 > limit - count {
                    return failure(image, 298, 0);
                }
                if cpu.gpr[8] != 0 {
                    let p = image.writable(cpu.gpr[8], 4)?;
                    image.mem[p..p + 4].copy_from_slice(&count.to_le_bytes());
                }
                obj.publish(State::Semaphore {
                    count: count + add as u32,
                    limit,
                });
                true
            }
            ("ReleaseMutex", State::Mutex { owner, depth, .. }) => {
                if owner != image.tid {
                    return failure(image, 288, 0);
                }
                obj.state.set(State::Mutex {
                    owner: if depth == 1 { 0 } else { owner },
                    depth: depth - 1,
                    abandoned: false,
                });
                depth == 1
            }
            _ => return failure(image, 6, 0),
        };
        self.wake |= wake && Object::waiting(obj);
        Ok(1)
    }

    pub(super) fn park_messages(&mut self, filter: windows::Filter, until: Option<Instant>) {
        self.pending = Some(Wait {
            alertable: false,
            target: Target::Messages(filter),
            until,
        });
    }

    pub(super) fn interrupt_completion(
        &mut self,
        tid: u32,
        port: &Rc<files::completion::Port>,
        alertable: bool,
    ) -> bool {
        let due = alertable && self.has_apc(tid, &mut None);
        let current = self.completion_ports.entry(tid).or_default();
        let same = std::ptr::eq(current.as_ptr(), Rc::as_ptr(port));
        // Wine gives queued work priority only on the thread's associated port.
        if due && !(same && port.ready()) {
            return true;
        }
        if !same {
            *current = Rc::downgrade(port);
        }
        false
    }

    pub(super) fn park_completion(
        &mut self,
        request: files::completion::Request,
        ms: u32,
        alertable: bool,
    ) -> u64 {
        let result = self.park(Target::Completion(request), ms);
        self.pending.as_mut().unwrap().alertable = alertable;
        result
    }

    pub(super) fn park_file_lock(
        &mut self,
        result: Rc<Cell<Option<u32>>>,
        teb: u64,
        ms: u32,
    ) -> u64 {
        self.park(Target::FileLock { result, teb }, ms)
    }

    fn begin_once(&mut self, image: &mut Image, cpu: &Cpu, execute: bool) -> Result<u64> {
        let [addr, arg, pending, context] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let flags = if execute { 0 } else { arg as u32 };
        if addr == 0 || flags > 2 || (!execute && pending == 0) {
            return failure(image, 87, 0);
        }
        let value = image.read64(addr)?;
        let state = value & 3;
        let initialized = state == 2;
        if initialized {
            if context != 0 {
                image.put64(context, value & !3)?;
            }
        } else {
            match (state, flags) {
                (_, 1) => return failure(image, 31, 0),
                (1, 0) => return Ok(self.park(Target::InitOnce(addr), INFINITE)),
                (1, 2) | (3, 0) => return failure(image, 87, 0),
                _ => (),
            }
            if execute && arg == 0 {
                return failure(image, 87, 0);
            }
            image.put64(addr, u64::from(flags | 1))?;
            if execute {
                self.once_callback = true;
                return Ok(0);
            }
        }
        if !execute {
            let p = image.writable(pending, 4)?;
            image.mem[p..p + 4].copy_from_slice(&u32::from(!initialized).to_le_bytes());
        }
        Ok(1)
    }

    pub(crate) fn complete_once(
        &mut self,
        image: &mut Image,
        addr: u64,
        flags: u32,
        context: u64,
    ) -> Result<u64> {
        if addr == 0
            || context & 3 != 0
            || (flags == 4 && context != 0)
            || !matches!((flags, image.read64(addr)? & 3), (0 | 4, 1) | (2, 3))
        {
            return failure(image, 87, 0);
        }
        image.put64(addr, if flags == 4 { 0 } else { context | 2 })?;
        self.wake |= self.contended.contains(&Contention::Once(addr));
        Ok(1)
    }

    pub(crate) fn finish_wait(&mut self, wait: &Wait) {
        if let Some(target) = wait.contention() {
            let index = self
                .contended
                .iter()
                .position(|&key| key == target)
                .unwrap();
            self.contended.swap_remove(index);
        }
    }

    #[cfg(all(feature = "lab", any(target_os = "android", black_mac_vulkan)))]
    pub(super) fn park_present12(&mut self) -> u64 {
        self.park(Target::Present12, 5000)
    }

    fn park(&mut self, target: Target, ms: u32) -> u64 {
        let wait = Wait {
            alertable: false,
            target,
            until: (ms != INFINITE).then(|| Instant::now() + Duration::from_millis(ms as u64)),
        };
        if let Some(target) = wait.contention() {
            self.contended.push(target);
        }
        self.pending = Some(wait);
        0
    }
}

fn failure(image: &mut Image, code: u32, result: u64) -> Result<u64> {
    set_error(image, code)?;
    Ok(result)
}

fn take_input(objects: &[Rc<Object>], tid: u32, all: bool, present: bool) -> Option<u64> {
    if all && !present {
        for obj in objects {
            obj.ready(tid);
        }
        return None;
    }
    take_group(objects, tid, all).or_else(|| present.then_some(objects.len() as u64))
}

fn take_group(objects: &[Rc<Object>], tid: u32, all: bool) -> Option<u64> {
    let _guard = objects
        .iter()
        .any(|o| o.shared.get().is_some())
        .then(shared::lock);
    if all {
        // Poll even the later timers so a signaled timer no longer schedules wakeups.
        if !objects
            .iter()
            .fold(true, |ready, obj| obj.ready(tid) & ready)
        {
            return None;
        }
        let mut result = 0;
        for (i, obj) in objects.iter().enumerate() {
            if obj.acquire(tid) == WAIT_ABANDONED && result == 0 {
                result = WAIT_ABANDONED + i as u64;
            }
        }
        Some(result)
    } else {
        objects
            .iter()
            .enumerate()
            .find_map(|(i, obj)| obj.ready(tid).then(|| i as u64 + obj.acquire(tid)))
    }
}

#[derive(Clone, Copy)]
pub(crate) enum LockOp {
    Enter,
    TryEnter,
    Leave,
    Acquire { shared: bool },
    TryAcquire { shared: bool },
    Release { shared: bool },
}

impl LockOp {
    #[inline]
    pub(crate) fn parse(op: &str) -> Option<Self> {
        Some(match op {
            "EnterCriticalSection" => Self::Enter,
            "TryEnterCriticalSection" => Self::TryEnter,
            "LeaveCriticalSection" => Self::Leave,
            "AcquireSRWLockShared" => Self::Acquire { shared: true },
            "AcquireSRWLockExclusive" => Self::Acquire { shared: false },
            "TryAcquireSRWLockShared" => Self::TryAcquire { shared: true },
            "TryAcquireSRWLockExclusive" => Self::TryAcquire { shared: false },
            "ReleaseSRWLockShared" => Self::Release { shared: true },
            "ReleaseSRWLockExclusive" => Self::Release { shared: false },
            _ => return None,
        })
    }

    pub(crate) fn bytes(self) -> u64 {
        match self {
            Self::Enter | Self::TryEnter | Self::Leave => 24,
            _ => 8,
        }
    }
}

impl System {
    pub(crate) fn lock_call(&mut self, op: LockOp, addr: u64, image: &mut Image) -> Result<u64> {
        let target = match op {
            LockOp::Enter | LockOp::TryEnter | LockOp::Leave => {
                if self.section(image, addr, image.tid, matches!(op, LockOp::Leave))? {
                    return Ok(1);
                }
                Target::Section(addr)
            }
            LockOp::Acquire { shared }
            | LockOp::TryAcquire { shared }
            | LockOp::Release { shared } => {
                let release = matches!(op, LockOp::Release { .. });
                if self.lock(image, addr, image.tid, shared, release)? {
                    return Ok(1);
                }
                Target::Lock(addr, shared)
            }
        };
        if matches!(op, LockOp::TryEnter | LockOp::TryAcquire { .. }) {
            return Ok(0);
        }
        Ok(self.sync.park(target, INFINITE))
    }

    fn lock(
        &mut self,
        image: &mut Image,
        addr: u64,
        tid: u32,
        shared: bool,
        release: bool,
    ) -> Result<bool> {
        let at = image.writable(addr, 8)?;
        let state = self.sync.locks.entry(addr).or_default();
        if release {
            if shared {
                let n = state
                    .readers
                    .get_mut(&tid)
                    .ok_or("SRW shared lock not owned")?;
                *n -= 1;
                if *n == 0 {
                    state.readers.remove(&tid);
                }
            } else {
                if state.owner != tid {
                    return Err("SRW exclusive lock not owned".into());
                }
                state.owner = 0;
            }
            if state.owner == 0 && state.readers.is_empty() {
                self.sync.locks.remove(&addr);
                image.mem[at..at + 8].fill(0);
                self.sync.wake |= self.sync.contended.iter().any(|&waiter| {
                    waiter == Contention::Writer(addr)
                        || !shared && waiter == Contention::Reader(addr)
                });
            }
        } else {
            if state.owner != 0 || (!shared && !state.readers.is_empty()) {
                return Ok(false);
            }
            if shared {
                *state.readers.entry(tid).or_default() += 1;
            } else {
                state.owner = tid;
            }
            image.mem[at..at + 8].copy_from_slice(&1u64.to_le_bytes());
        }
        Ok(true)
    }

    pub(super) fn locale_lock(&mut self, image: &mut Image, release: bool) -> Result<u64> {
        let addr = image.gs + 0x3040;
        if self.section(image, addr, image.tid, release)? {
            Ok(0)
        } else {
            Ok(self.sync.park(Target::Section(addr), INFINITE))
        }
    }

    fn section(&mut self, image: &mut Image, addr: u64, tid: u32, release: bool) -> Result<bool> {
        let depth = self
            .sections
            .get_mut(&addr)
            .ok_or("unknown critical section")?;
        if *depth > 0 && image.read64(addr + 16)? != tid as u64 {
            if release {
                return Err("critical section not owned".into());
            }
            return Ok(false);
        }
        if release {
            *depth = depth.checked_sub(1).ok_or("unbalanced critical section")?;
            self.sync.wake |=
                *depth == 0 && self.sync.contended.contains(&Contention::Critical(addr));
        } else {
            *depth += 1;
        }
        let counts = ((*depth as u64) << 32) | depth.wrapping_sub(1) as u64;
        let owner = u64::from(*depth > 0) * tid as u64;
        if let Ok(at) = image.writable(addr + 8, 16) {
            image.mem[at..at + 8].copy_from_slice(&counts.to_le_bytes());
            image.mem[at + 8..at + 16].copy_from_slice(&owner.to_le_bytes());
        } else {
            // Consecutive fields can span two guest mappings.
            image.put64(addr + 8, counts)?;
            image.put64(addr + 16, owner)?;
        }
        Ok(true)
    }

    pub(crate) fn poll_wait(
        &mut self,
        image: &mut Image,
        tid: u32,
        wait: &Wait,
    ) -> Result<Option<u64>> {
        self.poll_wait_at(image, tid, wait, &mut None)
    }

    pub(crate) fn poll_wait_at(
        &mut self,
        image: &mut Image,
        tid: u32,
        wait: &Wait,
        now: &mut Option<Instant>,
    ) -> Result<Option<u64>> {
        if wait.alertable && self.sync.has_apc(tid, now) {
            if let Target::Completion(request) = &wait.target
                && let Some(result) = request.poll(image, false)?
            {
                return Ok(Some(result));
            }
            return Ok(Some(WAIT_IO_COMPLETION));
        }
        let mut expired = || {
            wait.until
                .is_some_and(|end| *now.get_or_insert_with(Instant::now) >= end)
        };
        let done = match &wait.target {
            Target::One(obj) => obj.take(tid),
            Target::Token(obj) => obj.ready(tid).then(|| {
                obj.acquire(tid);
                1
            }),
            Target::Completion(request) => {
                return request.poll(image, expired());
            }
            Target::FileLock { result, teb } => {
                let error = match result.get() {
                    Some(0) => return Ok(Some(1)),
                    Some(code) => code,
                    None if wait.until.is_some_and(|end| Instant::now() >= end) => {
                        WAIT_TIMEOUT as u32
                    }
                    None => return Ok(None),
                };
                let p = image.writable(*teb + 0x68, 4)?;
                image.mem[p..p + 4].copy_from_slice(&error.to_le_bytes());
                Some(0)
            }
            Target::Group { objects, all } => take_group(objects, tid, *all),
            Target::InitOnce(addr) => (image.read64(*addr)? & 3 != 1).then_some(0),
            Target::Section(addr) => self.section(image, *addr, tid, false)?.then_some(1),
            Target::Lock(addr, shared) => {
                self.lock(image, *addr, tid, *shared, false)?.then_some(1)
            }
            Target::Condition {
                lock,
                reacquiring,
                shared,
                teb,
                signalled,
                ..
            } => {
                if signalled.get().is_none() && expired() {
                    signalled.set(Some(false));
                }
                let Some(success) = signalled.get() else {
                    return Ok(None);
                };
                let acquired = if let Some(shared) = shared {
                    self.lock(image, *lock, tid, *shared, false)?
                } else {
                    self.section(image, *lock, tid, false)?
                };
                if !acquired {
                    if !reacquiring.replace(true) {
                        self.sync.contended.push(wait.contention().unwrap());
                    }
                    return Ok(None);
                }
                self.sync.finish_wait(wait);
                if !success {
                    let p = image.writable(*teb + 0x68, 4)?;
                    image.mem[p..p + 4].copy_from_slice(&1460u32.to_le_bytes());
                }
                return Ok(Some(success as u64));
            }
            Target::Address { teb, signalled, .. } => {
                if signalled.get() == Some(true) {
                    return Ok(Some(1));
                }
                if signalled.get() == Some(false) || expired() {
                    signalled.set(Some(false));
                    let p = image.writable(*teb + 0x68, 4)?;
                    image.mem[p..p + 4].copy_from_slice(&1460_u32.to_le_bytes());
                    return Ok(Some(0));
                }
                return Ok(None);
            }
            Target::Callbacks(n) => (n.get() == 0).then_some(0),
            #[cfg(all(feature = "lab", any(target_os = "android", black_mac_vulkan)))]
            Target::Present12 => return self.resume_present12(false),
            Target::Sleep => None,
            Target::Messages(filter) => return self.message_ready(image, tid, *filter),
            Target::Input {
                objects,
                all,
                mask,
                available,
                timer,
            } => {
                let (present, next) = self.windows.input(tid, *mask, *available);
                timer.set(next);
                take_input(objects, tid, *all, present)
            }
        };
        if done.is_some()
            && matches!(
                wait.target,
                Target::Section(_) | Target::Lock(..) | Target::InitOnce(_)
            )
        {
            self.sync.finish_wait(wait);
        }
        if done.is_none() && expired() {
            return Ok(Some(
                if matches!(wait.target, Target::Sleep | Target::Token(_)) {
                    0
                } else {
                    WAIT_TIMEOUT
                },
            ));
        }
        Ok(done)
    }

    pub(crate) fn synchronize(&mut self, op: &str, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let tid = image.tid;
        match op {
            "InitOnceInitialize" => {
                image.put64(a, 0)?;
                Ok(0)
            }
            "InitOnceBeginInitialize" | "InitOnceExecuteOnce" => {
                self.sync
                    .begin_once(image, cpu, op == "InitOnceExecuteOnce")
            }
            "InitOnceComplete" => self.sync.complete_once(image, a, b as u32, c),
            "WaitOnAddress" => {
                if !matches!(c, 1 | 2 | 4 | 8) {
                    return failure(image, 87, 0);
                }
                let n = c as usize;
                let x = image.offset(a, n)?;
                let y = image.offset(b, n)?;
                if image.mem[x..x + n] != image.mem[y..y + n] {
                    return Ok(1);
                }
                if d as u32 == 0 {
                    return failure(image, 1460, 0);
                }
                Ok(self.sync.park(
                    Target::Address {
                        addr: a,
                        teb: image.teb,
                        signalled: Cell::new(None),
                    },
                    d as u32,
                ))
            }
            "SetWaitableTimer" | "SetWaitableTimerEx" | "CancelWaitableTimer" => {
                self.sync.timer(op, cpu, image)
            }
            "SetEvent" | "ResetEvent" => {
                if !self.sync.handle_info.is_empty() && self.sync.handle_info(a).access & 2 == 0 {
                    return failure(image, 5, 0);
                }
                if !self.sync.signal(a, op == "SetEvent") {
                    return failure(image, 6, 0);
                }
                Ok(1)
            }
            "OpenThread" => self
                .sync
                .open_thread(image, c as u32, a as u32, b as u32 != 0),
            "GetHandleInformation" | "SetHandleInformation" => {
                if !matches!(
                    self.sync.objects.get(&a).map(|o| o.state.get()),
                    Some(
                        State::Child { .. }
                            | State::Timer(_)
                            | State::Thread(..)
                            | State::Event { .. }
                            | State::Semaphore { .. }
                    )
                ) {
                    return failure(image, 6, 0);
                }
                let mut info = self.sync.handle_info(a);
                if op == "GetHandleInformation" {
                    let Ok(p) = image.writable(b, 4) else {
                        return failure(image, 998, 0);
                    };
                    image.mem[p..p + 4].copy_from_slice(&info.flags.to_le_bytes());
                } else {
                    let mask = b as u32 & 3;
                    info.flags = (info.flags & !mask) | (c as u32 & mask);
                    self.sync.handle_info.insert(a, info);
                }
                Ok(1)
            }
            "DuplicateHandle" => {
                let options = image.read64(cpu.gpr[4] + 56)? as u32;
                if a != u64::MAX || c != u64::MAX || d == 0 || options & !3 != 0 {
                    return failure(image, 87, 0);
                }
                let obj = if b == u64::MAX - 1 {
                    let Some(obj) = self.sync.running.get(&tid) else {
                        return failure(image, 6, 0);
                    };
                    obj.clone()
                } else if let Some(obj) = self.sync.objects.get(&b) {
                    obj.clone()
                } else {
                    return failure(image, 6, 0);
                };
                let Some(h) = self.sync.next_handle() else {
                    return failure(image, 4, 0);
                };
                let info = if !matches!(obj.state.get(), State::Mutex { .. }) {
                    let mut source = self.sync.handle_info(b);
                    if matches!(
                        obj.state.get(),
                        State::Event { .. } | State::Semaphore { .. }
                    ) {
                        source.access &= TIMER_ALL;
                    }
                    if options & 1 != 0 && source.flags & 2 != 0 {
                        return failure(image, 5, 0);
                    }
                    let inherit = image.read64(cpu.gpr[4] + 48)? as u32 != 0;
                    let request = if options & 2 != 0 {
                        source.access
                    } else {
                        image.read64(cpu.gpr[4] + 40)? as u32
                    };
                    let make_info = match obj.state.get() {
                        State::Timer(_) | State::Event { .. } | State::Semaphore { .. } => {
                            HandleInfo::timer
                        }
                        State::Child { thread: false } => HandleInfo::process,
                        _ => HandleInfo::thread,
                    };
                    let Some(info) = make_info(request, inherit) else {
                        return failure(image, 5, 0);
                    };
                    if info.access & !source.access != 0 {
                        return failure(image, 5, 0);
                    }
                    Some(info)
                } else {
                    None
                };
                image.put64(d, h)?;
                if let Some(info) = info {
                    self.sync.handle_info.insert(h, info);
                }
                obj.handles.set(obj.handles.get() + 1);
                self.sync.objects.insert(h, obj);
                if options & 1 != 0 && b != u64::MAX - 1 {
                    self.sync.close(b)
                }
                Ok(1)
            }
            "CloseHandle" => {
                if self
                    .sync
                    .handle_info
                    .get(&a)
                    .is_some_and(|h| h.flags & 2 != 0)
                {
                    return failure(image, 5, 0);
                }
                self.sync.close(a);
                Ok(1)
            }
            "ReleaseSemaphore" | "ReleaseMutex" => self.sync.release(op, cpu, image),
            "WaitForSingleObject" | "WaitForSingleObjectEx" => {
                self.poll_audio();
                let Some(obj) = self.sync.objects.get(&a) else {
                    return failure(image, 6, WAIT_FAILED);
                };
                if !self.sync.can_wait(a, obj) {
                    return failure(image, 5, WAIT_FAILED);
                }
                if let Some(result) = obj.take(tid) {
                    return Ok(result);
                }
                if b as u32 == 0 {
                    return Ok(WAIT_TIMEOUT);
                }
                Ok(self.sync.park(Target::One(obj.clone()), b as u32))
            }
            "WaitForMultipleObjects"
            | "WaitForMultipleObjectsEx"
            | "MsgWaitForMultipleObjects"
            | "MsgWaitForMultipleObjectsEx" => {
                self.poll_audio();
                let input = op.starts_with("Msg");
                let n = a as u32 as usize;
                if !input && n == 0 || n > 64 - usize::from(input) {
                    return failure(image, 87, WAIT_FAILED);
                }
                if n != 0 {
                    image.offset(b, n * 8)?;
                }
                let mut objects = Vec::with_capacity(n);
                for i in 0..n {
                    let handle = image.read64(b + i as u64 * 8)?;
                    let Some(obj) = self.sync.objects.get(&handle) else {
                        return failure(image, 6, WAIT_FAILED);
                    };
                    if !self.sync.can_wait(handle, obj) {
                        return failure(image, 5, WAIT_FAILED);
                    }
                    if objects.iter().any(|o| Rc::ptr_eq(obj, o)) {
                        return failure(image, 87, WAIT_FAILED);
                    }
                    objects.push(obj.clone());
                }
                if input {
                    let fifth = image.read64(cpu.gpr[4] + 40)? as u32;
                    let (ms, mask, flags) = if op.ends_with("Ex") {
                        (c as u32, d as u32, fifth)
                    } else {
                        (d as u32, fifth, (c as u32 != 0) as u32)
                    };
                    if flags & !7 != 0 {
                        return failure(image, 87, WAIT_FAILED);
                    }
                    let all = flags & 1 != 0;
                    let available = flags & 4 != 0;
                    let (present, next) = self.windows.input(tid, mask, available);
                    if let Some(status) = take_input(&objects, tid, all, present) {
                        return Ok(status);
                    }
                    if ms == 0 {
                        return Ok(WAIT_TIMEOUT);
                    }
                    return Ok(self.sync.park(
                        Target::Input {
                            objects,
                            all,
                            mask,
                            available,
                            timer: Cell::new(next),
                        },
                        ms,
                    ));
                }
                let all = c as u32 != 0;
                if let Some(status) = take_group(&objects, tid, all) {
                    return Ok(status);
                }
                if d as u32 == 0 {
                    return Ok(WAIT_TIMEOUT);
                }
                Ok(self.sync.park(Target::Group { objects, all }, d as u32))
            }
            "Sleep" | "SleepEx" | "SwitchToThread" => {
                if op == "SwitchToThread" || a as u32 == 0 {
                    self.sync.yielding = true;
                    Ok(0)
                } else {
                    Ok(self.sync.park(Target::Sleep, a as u32))
                }
            }
            "SleepConditionVariableCS" | "SleepConditionVariableSRW" => {
                image.writable(a, 8)?;
                let shared = if op == "SleepConditionVariableCS" {
                    if self.sections.get(&b) != Some(&1) {
                        return Err("condition variable requires nonrecursive ownership".into());
                    }
                    self.section(image, b, tid, true)?;
                    None
                } else {
                    if d as u32 > 1 {
                        return failure(image, 87, 0);
                    }
                    let shared = d & 1 != 0;
                    self.lock(image, b, tid, shared, true)?;
                    Some(shared)
                };
                Ok(self.sync.park(
                    Target::Condition {
                        addr: a,
                        lock: b,
                        reacquiring: Cell::new(false),
                        shared,
                        teb: image.teb,
                        signalled: Cell::new(None),
                    },
                    c as u32,
                ))
            }
            _ => match LockOp::parse(op) {
                Some(lock) => self.lock_call(lock, a, image),
                None => self.sync.create(op, cpu, image),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invoke(sys: &mut System, image: &mut Image, op: &str, args: &[u64]) -> u64 {
        let mut cpu = Cpu::default();
        cpu.gpr[4] = image.stack;
        for (i, &arg) in args.iter().enumerate() {
            if i < 4 {
                cpu.gpr[[1, 2, 8, 9][i]] = arg;
            } else {
                image.put64(image.stack + (i as u64 + 1) * 8, arg).unwrap();
            }
        }
        sys.call(&format!("kernel32.dll!{op}"), &mut cpu, image, false, b"")
            .unwrap();
        cpu.gpr[0]
    }

    #[test]
    fn parallel_wait_excludes_timers_alerts_and_ready_objects() {
        let thread = Object::new(State::Thread(2, None), None);
        let mut wait = Wait {
            target: Target::One(thread.clone()),
            until: None,
            alertable: false,
        };
        assert!(wait.passive());
        wait.alertable = true;
        assert!(!wait.passive());
        wait.alertable = false;
        wait.until = Some(Instant::now() + Duration::from_secs(1));
        assert!(!wait.passive());
        wait.until = None;
        let event = Object::new(
            State::Event {
                manual: true,
                set: false,
            },
            None,
        );
        wait.target = Target::Group {
            objects: vec![thread.clone(), event],
            all: false,
        };
        assert!(wait.passive());
        thread.state.set(State::Thread(2, Some(0)));
        assert!(!wait.passive());
        wait.target = Target::Sleep;
        assert!(!wait.passive());
    }

    #[test]
    fn indexed_objects_reject_aliases_and_keep_waiters_alive_after_reuse() {
        let mut sync = Sync::default();
        sync.thread(0x3001);
        let event = || {
            Object::new(
                State::Event {
                    manual: false,
                    set: false,
                },
                None,
            )
        };
        for i in 0..HANDLE_SLOTS {
            let h = sync.next_handle().unwrap();
            assert_eq!(h, HANDLE_BASE + i as u64 * 4);
            sync.objects.insert(h, event());
        }
        assert_eq!(sync.next_handle(), None);
        let h = HANDLE_BASE + 60;
        for invalid in [
            h - 1,
            h + 1,
            h + 2,
            h + 3,
            h + (1 << 32),
            HANDLE_BASE - 4,
            HANDLE_BASE + 4 * HANDLE_SLOTS as u64,
            u64::MAX,
        ] {
            assert!(!sync.owns(invalid));
            sync.close(invalid);
        }
        let old = sync.objects.get(&h).unwrap().clone();
        sync.close(h);
        assert!(!sync.owns(h));
        assert_eq!(sync.next_handle(), Some(h));
        sync.objects.insert(h, event());
        assert!(!Rc::ptr_eq(sync.objects.get(&h).unwrap(), &old));
        assert!(sync.signal(h, true));
        assert!(matches!(old.state.get(), State::Event { set: false, .. }));
        assert!(sync.owns(0x3001));
        sync.close(0x3001);
        assert!(!sync.owns(0x3001));
        assert_eq!(sync.next_handle(), None);
    }

    #[test]
    fn anonymous_object_reuse_is_bounded_and_resets_state_and_rights() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let event = invoke(
            &mut sys,
            &mut image,
            "CreateEventExW",
            &[0, 0, 3, SYNCHRONIZE.into()],
        );
        let old = Rc::as_ptr(sys.sync.objects.get(&event).unwrap());
        let mut call = |op: &str, args: &[u64]| invoke(&mut sys, &mut image, op, args);
        assert_eq!(call("SetHandleInformation", &[event, 3, 3]), 1);
        assert_eq!(call("CloseHandle", &[event]), 0);
        assert_eq!(call("GetLastError", &[]), 5);
        assert_eq!(call("SetHandleInformation", &[event, 2, 0]), 1);
        assert_eq!(call("CloseHandle", &[event]), 1);
        assert_eq!(call("CreateSemaphoreExW", &[0, 0, 1, 0, 0, 4]), 0);
        assert_eq!(call("GetLastError", &[]), 5);
        assert_eq!(sys.sync.objects.spare.len(), 1);
        let handles: Vec<_> = (0..MAX_SPARE_OBJECTS + 1)
            .map(|_| {
                invoke(
                    &mut sys,
                    &mut image,
                    "CreateSemaphoreExW",
                    &[0, 0, 1, 0, 0, TIMER_ALL.into()],
                )
            })
            .collect();
        let h = handles[0];
        assert_ne!(event, h);
        assert_eq!(Rc::as_ptr(sys.sync.objects.get(&h).unwrap()), old);
        assert!(sys.sync.inherit().unwrap().is_empty());
        assert!(!sys.sync.owns(event));
        assert_eq!(
            invoke(&mut sys, &mut image, "WaitForSingleObject", &[h, 0]),
            WAIT_TIMEOUT
        );
        assert_eq!(
            invoke(&mut sys, &mut image, "ReleaseSemaphore", &[h, 1, 0]),
            1
        );
        assert!(!sys.sync.wake);
        assert_eq!(
            invoke(&mut sys, &mut image, "ReleaseSemaphore", &[h, 1, 0]),
            0
        );
        assert_eq!(invoke(&mut sys, &mut image, "GetLastError", &[]), 298);
        for handle in handles {
            assert_eq!(invoke(&mut sys, &mut image, "CloseHandle", &[handle]), 1);
        }
        assert_eq!(sys.sync.objects.spare.len(), MAX_SPARE_OBJECTS);
    }

    #[test]
    fn closed_semaphores_with_waiters_weak_references_or_children_are_not_reused() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let mut create = || invoke(&mut sys, &mut image, "CreateSemaphoreW", &[0, 0, 1, 0]);
        let (parked, observed, inherited) = (create(), create(), create());
        let wait = sys.sync.pool_wait(parked, None).unwrap();
        let weak = Rc::downgrade(sys.sync.objects.get(&observed).unwrap());
        assert_eq!(
            invoke(
                &mut sys,
                &mut image,
                "SetHandleInformation",
                &[inherited, 1, 1]
            ),
            1
        );
        let mut child = System::new(&image);
        child.sync.import_handles(sys.sync.inherit().unwrap());
        for h in [parked, observed, inherited] {
            assert_eq!(invoke(&mut sys, &mut image, "CloseHandle", &[h]), 1);
        }
        assert!(sys.sync.objects.spare.is_empty());
        let new = invoke(&mut sys, &mut image, "CreateSemaphoreW", &[0, 1, 1, 0]);
        assert!(weak.upgrade().is_none());
        assert_eq!(sys.poll_wait(&mut image, 1, &wait).unwrap(), None);
        assert_eq!(
            invoke(
                &mut child,
                &mut image,
                "WaitForSingleObject",
                &[inherited, 0]
            ),
            WAIT_TIMEOUT
        );
        assert_eq!(
            invoke(&mut sys, &mut image, "WaitForSingleObject", &[new, 0]),
            0
        );
        assert_eq!(
            invoke(&mut child, &mut image, "CloseHandle", &[inherited]),
            1
        );
        assert!(child.sync.objects.spare.is_empty());
    }

    #[test]
    fn opening_threads_preserves_lifetime_and_handle_rights() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let out = image.stack - 128;
        let main = u64::from(image.tid);
        let process = u64::MAX;
        let open = "OpenThread";
        let status = "GetExitCodeThread";
        let mut call = |op: &str, args: &[u64]| invoke(&mut sys, &mut image, op, args);
        for tid in [0, u32::MAX as u64] {
            assert_eq!(call(open, &[0x800, 0, tid]), 0);
            assert_eq!(call("GetLastError", &[]), 87);
        }
        let query = call(open, &[0x40, 1, main]);
        let wait = call(open, &[0x100000, 0, main]);
        assert_ne!(query, 0);
        assert_ne!(wait, 0);
        assert_ne!(query, wait);
        assert_eq!(call("GetThreadId", &[query]), main);
        assert_eq!(call("GetThreadId", &[wait]), 0);
        assert_eq!(call("GetLastError", &[]), 5);
        assert_eq!(call("WaitForSingleObject", &[wait, 0]), WAIT_TIMEOUT);
        assert_eq!(call("QueueUserAPC", &[0, query, 0]), 0);
        assert_eq!(call("GetLastError", &[]), 5);
        assert_eq!(call("GetHandleInformation", &[query, out]), 1);
        assert_eq!(image.read64(out).unwrap() as u32, 1);
        let dup = |sys: &mut System, img: &mut Image, request, flags| {
            invoke(
                sys,
                img,
                "DuplicateHandle",
                &[process, query, process, out, request, 0, flags],
            )
        };
        assert_eq!(dup(&mut sys, &mut image, 0x20, 0), 0);
        assert_eq!(invoke(&mut sys, &mut image, "GetLastError", &[]), 5);
        assert_eq!(dup(&mut sys, &mut image, 0, 2), 1);
        let copy = image.read64(out).unwrap();
        assert_eq!(
            invoke(
                &mut sys,
                &mut image,
                "WaitForMultipleObjects",
                &[1, out, 0, 0]
            ),
            WAIT_FAILED
        );
        assert_eq!(invoke(&mut sys, &mut image, "GetLastError", &[]), 5);
        assert_eq!(
            invoke(&mut sys, &mut image, "SetHandleInformation", &[copy, 2, 2]),
            1
        );
        assert_eq!(invoke(&mut sys, &mut image, "CloseHandle", &[copy]), 0);
        assert_eq!(invoke(&mut sys, &mut image, "GetLastError", &[]), 5);
        assert_eq!(
            invoke(&mut sys, &mut image, "SetHandleInformation", &[copy, 2, 0]),
            1
        );
        sys.sync.exit_thread(main as u32, 42);
        image.tid = 2;
        assert_eq!(invoke(&mut sys, &mut image, open, &[0x800, 0, main]), 0);
        assert_eq!(invoke(&mut sys, &mut image, "GetLastError", &[]), 87);
        assert_eq!(invoke(&mut sys, &mut image, status, &[copy, out]), 1);
        assert_eq!(image.read64(out).unwrap() as u32, 42);
        assert_eq!(
            invoke(&mut sys, &mut image, "WaitForSingleObject", &[wait, 0]),
            0
        );
        for h in [wait, copy, query] {
            assert_eq!(invoke(&mut sys, &mut image, "CloseHandle", &[h]), 1);
        }
        assert!(sys.sync.handle_info.is_empty());
    }

    #[test]
    fn exit_status_is_shared_across_handles_but_respects_query_access() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let out = image.stack - 128;
        let child = 0x3002;
        sys.sync.thread(child);
        let mut duplicate = |rights| {
            let args = [u64::MAX, child, u64::MAX, out, rights, 0, 0];
            assert_eq!(invoke(&mut sys, &mut image, "DuplicateHandle", &args), 1);
            image.read64(out).unwrap()
        };
        let query = duplicate(0x800);
        let denied = duplicate(0x20);
        let read = "GetExitCodeThread";
        image.put64(out, u64::MAX).unwrap();
        assert_eq!(invoke(&mut sys, &mut image, read, &[query, out]), 1);
        assert_eq!(image.read64(out), Ok(0xffffffff00000103));
        assert_eq!(invoke(&mut sys, &mut image, "CloseHandle", &[child]), 1);
        sys.sync.exit_thread(2, 0x81234567);
        for (handle, addr, error) in [(child, out, 6), (denied, out, 5), (query, 0, 998)] {
            assert_eq!(invoke(&mut sys, &mut image, read, &[handle, addr]), 0);
            assert_eq!(invoke(&mut sys, &mut image, "GetLastError", &[]), error);
        }
        assert_eq!(image.read64(out), Ok(0xffffffff00000103));
        assert_eq!(invoke(&mut sys, &mut image, read, &[query, out]), 1);
        assert_eq!(image.read64(out), Ok(0xffffffff81234567));
    }

    #[test]
    fn affinity_uses_guest_masks_and_processor_numbers_across_threads() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let out = image.stack - 128;
        let set = "SetThreadAffinityMask";
        let number = "GetCurrentProcessorNumber";
        let current = invoke(&mut sys, &mut image, "GetCurrentThread", &[]);
        let all = processor::mask();
        let highest = processor::count() - 1;
        let last = 1u64 << highest;
        let child = 0x3002;
        sys.sync.thread(child);
        assert_eq!(invoke(&mut sys, &mut image, set, &[child, last]), all);
        assert_eq!(invoke(&mut sys, &mut image, number, &[]), 0);
        image.tid = 2;
        assert_eq!(invoke(&mut sys, &mut image, number, &[]), highest as u64);
        image.put64(out, u64::MAX).unwrap();
        invoke(&mut sys, &mut image, "GetCurrentProcessorNumberEx", &[out]);
        assert_eq!(
            image.read64(out),
            Ok(0xffffffff00000000 | (highest as u64) << 16)
        );
        let mut call = |op: &str, args: &[u64]| invoke(&mut sys, &mut image, op, args);
        assert_eq!(call(set, &[current, 0]), 0);
        assert_eq!(call("GetLastError", &[]), 87);
        if all != u64::MAX {
            assert_eq!(call(set, &[child, all + 2]), 0);
            assert_eq!(call("GetLastError", &[]), 87);
        }
        assert_eq!(call(set, &[current, 1 | last]), last);
        assert_eq!(call(number, &[]), 0);
        assert_eq!(call(set, &[child, last]), 1 | last);
        assert_eq!(call("CloseHandle", &[child]), 1);
        assert_eq!(call(set, &[child, all]), 0);
        assert_eq!(call("GetLastError", &[]), 6);
        assert_eq!(call(set, &[current, all]), last);
        assert_eq!(call(number, &[]), 0);
        assert!(sys.sync.affinity.is_empty());
    }

    #[test]
    fn affinity_validates_handles_duplicate_access_and_thread_lifetime() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let out = image.stack - 128;
        let all = processor::mask();
        let set = "SetThreadAffinityMask";
        let process = u64::MAX;
        let current = process - 1;
        let duplicate = |sys: &mut System, img: &mut Image, source, rights, flags| {
            let args = [process, source, process, out, rights, 0, flags];
            assert_eq!(invoke(sys, img, "DuplicateHandle", &args), 1);
            img.read64(out).unwrap()
        };
        let event = invoke(&mut sys, &mut image, "CreateEventA", &[0, 0, 0, 0]);
        for h in [0, process, event, 0x123456] {
            assert_eq!(invoke(&mut sys, &mut image, set, &[h, 1]), 0);
            assert_eq!(invoke(&mut sys, &mut image, "GetLastError", &[]), 6);
        }
        assert_eq!(invoke(&mut sys, &mut image, set, &[current, 1]), all);
        let copy = duplicate(&mut sys, &mut image, current, 0, 2);
        let limited = duplicate(&mut sys, &mut image, copy, 0xc00, 0);
        let query = duplicate(&mut sys, &mut image, copy, 0x40, 0);
        let restricted = duplicate(&mut sys, &mut image, query, 0, 2);
        for h in [query, restricted] {
            assert_eq!(invoke(&mut sys, &mut image, set, &[h, all]), 0);
            assert_eq!(invoke(&mut sys, &mut image, "GetLastError", &[]), 5);
            assert_eq!(invoke(&mut sys, &mut image, "CloseHandle", &[h]), 1);
        }
        assert!(!sys.sync.handle_info.contains_key(&restricted));
        assert_eq!(invoke(&mut sys, &mut image, set, &[limited, all]), 1);
        assert_eq!(invoke(&mut sys, &mut image, set, &[copy, 1]), all);
        let args = [process, out, out + 8];
        assert_eq!(
            invoke(&mut sys, &mut image, "GetProcessAffinityMask", &args),
            1
        );
        assert_eq!(image.read64(out), Ok(all));
        assert_eq!(image.read64(out + 8), Ok(all));
        image.tid = 2;
        sys.sync.exit_thread(1, 0);
        assert!(sys.sync.affinity.is_empty());
        assert_eq!(invoke(&mut sys, &mut image, set, &[copy, all]), 0);
        assert_eq!(invoke(&mut sys, &mut image, "GetLastError", &[]), 5);
    }

    #[test]
    fn scheduler_scan_shares_one_lazy_deadline_sample_and_preserves_signals() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let mut now = None;
        let mut wait = Wait {
            target: Target::Sleep,
            alertable: false,
            until: None,
        };
        assert_eq!(sys.poll_wait_at(&mut image, 1, &wait, &mut now), Ok(None));
        assert!(now.is_none());
        let due = Instant::now();
        wait.until = Some(due);
        now = Some(due - Duration::from_micros(1));
        assert_eq!(sys.poll_wait_at(&mut image, 1, &wait, &mut now), Ok(None));
        let obj = Object::new(
            State::Event {
                manual: false,
                set: false,
            },
            None,
        );
        wait.target = Target::One(obj.clone());
        assert_eq!(sys.poll_wait_at(&mut image, 2, &wait, &mut now), Ok(None));
        obj.state.set(State::Event {
            manual: false,
            set: true,
        });
        now = Some(due);
        assert_eq!(
            sys.poll_wait_at(&mut image, 2, &wait, &mut now),
            Ok(Some(0))
        );
        assert_eq!(
            sys.poll_wait_at(&mut image, 3, &wait, &mut now),
            Ok(Some(WAIT_TIMEOUT))
        );
        wait.target = Target::Sleep;
        assert_eq!(sys.poll_wait(&mut image, 1, &wait), Ok(Some(0)));
    }

    #[test]
    fn address_wake_and_timeout_resolve_once_without_alerting_the_next_wait() -> Result<()> {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let tid = image.tid;
        let address = image.stack - 512;
        let other = address + 16;
        let lock = address + 32;
        let last = image.teb + 0x68;
        for order in 0..3 {
            image.put64(last, 37)?;
            invoke(
                &mut sys,
                &mut image,
                "WaitOnAddress",
                &[address, other, 8, 60000],
            );
            let mut wait = sys.sync.pending.take().unwrap();
            let due = wait.until.unwrap();
            match order {
                0 => assert!(wait.signal(address, true)),
                1 => {
                    wait.until = Some(Instant::now());
                    assert!(!wait.signal(address, true));
                }
                _ => {}
            }
            let result = sys.poll_wait_at(&mut image, tid, &wait, &mut Some(due))?;
            assert_eq!(result, Some(u64::from(order == 0)));
            assert_eq!(image.read64(last)?, if order == 0 { 37 } else { 1460 });
            assert!(!wait.signal(address, true));

            invoke(
                &mut sys,
                &mut image,
                "WaitOnAddress",
                &[other, address, 8, u64::from(INFINITE)],
            );
            let next = sys.sync.pending.take().unwrap();
            assert!(!next.signal(address, true));
            assert_eq!(sys.poll_wait(&mut image, tid, &next)?, None);
            assert!(next.signal(other, true));
            assert_eq!(sys.poll_wait(&mut image, tid, &next)?, Some(1));

            assert!(sys.lock(&mut image, lock, tid, false, false)?);
            invoke(
                &mut sys,
                &mut image,
                "SleepConditionVariableSRW",
                &[address, lock, u64::from(INFINITE), 0],
            );
            let cv = sys.sync.pending.take().unwrap();
            assert!(!cv.signal(address, true));
            assert_eq!(sys.poll_wait(&mut image, tid, &cv)?, None);
            assert!(cv.signal(address, false));
            assert_eq!(sys.poll_wait(&mut image, tid, &cv)?, Some(1));
            assert!(sys.lock(&mut image, lock, tid, false, true)?);
        }
        invoke(
            &mut sys,
            &mut image,
            "WaitOnAddress",
            &[address, other, 8, 0],
        );
        assert!(sys.sync.pending.is_none());
        assert_eq!(image.read64(last)?, 1460);
        Ok(())
    }

    #[test]
    fn address_deadline_returns_false_with_error_on_the_waiting_thread() -> Result<()> {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let teb = image.stack - 256;
        image.put64(teb + 0x68, 41)?;
        let due = Instant::now();
        let wait = Wait {
            target: Target::Address {
                addr: teb,
                teb,
                signalled: Cell::new(None),
            },
            until: Some(due),
            alertable: false,
        };
        let mut now = Some(due - Duration::from_micros(1));
        assert_eq!(sys.poll_wait_at(&mut image, 2, &wait, &mut now), Ok(None));
        assert_eq!(image.read64(teb + 0x68)?, 41);
        assert_eq!(
            sys.poll_wait_at(&mut image, 2, &wait, &mut Some(due)),
            Ok(Some(0))
        );
        assert_eq!(image.read64(teb + 0x68)?, 1460);
        Ok(())
    }

    #[test]
    fn timer_apc_rejects_bad_inputs_without_replacing_a_pending_call() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let tid = image.tid;
        let due = image.stack - 128;
        let out = due + 8;
        let callback = image.entry;
        image.put64(due, 0).unwrap();
        let mut call = |op: &str, args: &[u64]| invoke(&mut sys, &mut image, op, args);
        let h = call("CreateWaitableTimerW", &[0, 0, 0]);
        let set = "SetWaitableTimer";
        let wait = "WaitForSingleObjectEx";
        assert_eq!(call(set, &[h, due, 0, callback, 42, 1]), 1);
        assert_eq!(call("GetLastError", &[]), 50);
        for (handle, addr, period, func, error) in [
            (0, due, 0, callback, 6),
            (h, 0, 0, callback, 87),
            (h, due, u32::MAX as u64, callback, 87),
            (h, 1, 0, callback, 998),
            (h, due, 0, due, 998),
        ] {
            assert_eq!(call(set, &[handle, addr, period, func, 99, 0]), 0);
            assert_eq!(call("GetLastError", &[]), error);
        }
        assert_eq!(call(wait, &[0, 0, 1]), WAIT_FAILED);
        assert_eq!(call(wait, &[h, 0, 1]), 0);
        let process = u64::MAX;
        assert_eq!(
            call(
                "DuplicateHandle",
                &[process, h, process, out, SYNCHRONIZE.into(), 0, 0]
            ),
            1
        );
        let alias = image.read64(out).unwrap();
        assert_eq!(
            invoke(&mut sys, &mut image, "CancelWaitableTimer", &[alias]),
            0
        );
        assert_eq!(invoke(&mut sys, &mut image, "GetLastError", &[]), 5);
        assert_eq!(
            invoke(&mut sys, &mut image, wait, &[alias, 0, 1]),
            WAIT_IO_COMPLETION
        );
        assert!(sys.sync.deliver_apcs);
        let (func, data, ticks) = sys.pop_apc(tid).unwrap();
        assert_eq!((func, data), (callback, 42));
        assert!(ticks.is_some());
        assert_eq!(sys.pop_apc(tid), None);
    }

    #[test]
    fn timer_apc_rearm_moves_between_threads_and_exit_keeps_the_signal() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let main = image.tid;
        sys.sync.thread(0x3002);
        let due = image.stack - 128;
        let callback = image.entry;
        image.put64(due, 0).unwrap();
        let h = invoke(&mut sys, &mut image, "CreateWaitableTimerA", &[0, 1, 0]);
        let set = "SetWaitableTimerEx";
        let args = [h, due, 5, callback, 1, 0, 0];
        assert_eq!(invoke(&mut sys, &mut image, set, &args), 1);
        image.tid = 2;
        assert_eq!(invoke(&mut sys, &mut image, set, &args), 1);
        assert_eq!(sys.pop_apc(main), None);
        assert!(sys.pop_apc(2).is_some());
        assert!(sys.sync.apc_deadline(2).is_none());
        assert_eq!(invoke(&mut sys, &mut image, set, &args), 1);
        sys.sync.exit_thread(2, 0);
        image.tid = main;
        assert_eq!(sys.pop_apc(2), None);
        assert_eq!(
            invoke(&mut sys, &mut image, "WaitForSingleObject", &[h, 0]),
            0
        );
        assert_eq!(sys.pop_apc(main), None);
        image.put64(due, i64::MAX as u64).unwrap();
        assert_eq!(invoke(&mut sys, &mut image, set, &args), 1);
        assert_eq!(sys.sync.apc_deadline(main), None);
        assert_eq!(
            invoke(&mut sys, &mut image, "WaitForSingleObject", &[h, 0]),
            WAIT_TIMEOUT
        );
    }

    #[test]
    fn timer_apc_last_close_keeps_only_expired_callbacks() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let tid = image.tid;
        let due = image.stack - 128;
        let callback = image.entry;
        for (delay, fired) in [(-600_000_000i64, false), (0, true)] {
            image.put64(due, delay as u64).unwrap();
            let h = invoke(&mut sys, &mut image, "CreateWaitableTimerA", &[0, 0, 0]);
            assert_eq!(
                invoke(
                    &mut sys,
                    &mut image,
                    "SetWaitableTimer",
                    &[h, due, 10, callback, 3, 0]
                ),
                1
            );
            sys.sync.close(h);
            assert_eq!(sys.pop_apc(tid).is_some(), fired);
            assert_eq!(sys.sync.apc_deadline(tid), None);
        }
    }

    #[test]
    fn periodic_timer_keeps_phase_after_missed_ticks() {
        let start = Instant::now();
        let mut timer = Timer {
            next: Some(start),
            set: true,
            period: 10,
            manual: false,
        };
        timer.consume(start + Duration::from_millis(37));
        assert!(!timer.set);
        assert_eq!(timer.next, Some(start + Duration::from_millis(40)));
        timer.manual = true;
        timer.set = true;
        timer.consume(start + Duration::from_millis(42));
        assert!(timer.set);
        timer.manual = false;
        timer.period = 0;
        timer.consume(start + Duration::from_millis(43));
        assert!(!timer.set);
        assert!(timer.next.is_none());
    }

    #[test]
    fn init_once_modes_share_context_and_validate_tags() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let once = image.stack - 128;
        let pending = once + 8;
        let out = once + 16;
        let begin = "InitOnceBeginInitialize";
        let complete = "InitOnceComplete";
        let mut call = |op: &str, args: &[u64]| invoke(&mut sys, &mut image, op, args);
        assert_eq!(call(begin, &[once, 1, pending, out]), 0);
        assert_eq!(call("GetLastError", &[]), 31);
        assert_eq!(call(begin, &[once, 0, pending, out]), 1);
        assert_eq!(call(complete, &[once, 0, 7]), 0);
        assert_eq!(call("GetLastError", &[]), 87);
        assert_eq!(call(complete, &[once, 4, 0]), 1);
        assert_eq!(call(begin, &[once, 2, pending, out]), 1);
        assert_eq!(call(begin, &[once, 2, pending, out]), 1);
        assert_eq!(call("InitOnceExecuteOnce", &[once, 1, 0, out]), 0);
        assert_eq!(call("GetLastError", &[]), 87);
        assert_eq!(call(complete, &[once, 0, 0]), 0);
        assert_eq!(call(complete, &[once, 2, 0xabc0]), 1);
        assert_eq!(call(complete, &[once, 2, 0x1200]), 0);
        assert_eq!(call(begin, &[once, 1, pending, out]), 1);
        assert_eq!(image.read64(pending).unwrap() as u32, 0);
        assert_eq!(image.read64(out), Ok(0xabc0));
        invoke(&mut sys, &mut image, "InitOnceInitialize", &[once]);
        assert_eq!(image.read64(once), Ok(0));
    }

    #[test]
    fn named_semaphores_share_state_and_reject_overflow() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let name = image.stack - 360;
        image.put64(name, 0x6161).unwrap();
        let before = name + 16;
        let mut call = |op: &str, args: &[u64]| invoke(&mut sys, &mut image, op, args);
        assert_eq!(call("CreateSemaphoreA", &[0, 2, 1, name]), 0);
        assert_eq!(call("GetLastError", &[]), 87);
        assert_eq!(call("CreateSemaphoreExW", &[0, 0, 2, 0, 1, 0]), 0);
        let h = call("CreateSemaphoreA", &[0, 1, 2, name]);
        let copy = call("OpenSemaphoreA", &[0x1f0003, 0, name]);
        assert_ne!(h, copy);
        assert_eq!(call("CreateMutexA", &[0, 0, name]), 0);
        assert_eq!(call("GetLastError", &[]), 6);
        assert_eq!(call("ReleaseSemaphore", &[copy, 1, before]), 1);
        assert_eq!(call("ReleaseSemaphore", &[h, 1, before]), 0);
        assert_eq!(call("GetLastError", &[]), 298);
        assert_eq!(call("CloseHandle", &[copy]), 1);
        assert_eq!(call("WaitForSingleObject", &[copy, 0]), WAIT_FAILED);
        for _ in 0..2 {
            assert_eq!(call("WaitForSingleObject", &[h, 0]), 0);
        }
        assert_eq!(call("WaitForSingleObjectEx", &[h, 0, 1]), WAIT_TIMEOUT);
        assert_eq!(call("CloseHandle", &[h]), 1);
        assert_eq!(call("OpenSemaphoreA", &[0x1f0003, 0, name]), 0);
        assert_eq!(image.read64(before).unwrap() as u32, 1);
    }

    #[test]
    fn semaphore_ex_uses_sixth_argument_for_rights_even_with_a_name() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let name = image.stack - 256;
        image.put64(name, 0x0065_0062_0061).unwrap();
        let wait = invoke(
            &mut sys,
            &mut image,
            "CreateSemaphoreExW",
            &[0, 0, 2, name, 0, SYNCHRONIZE.into()],
        );
        assert_ne!(wait, 0);
        assert_eq!(
            invoke(&mut sys, &mut image, "ReleaseSemaphore", &[wait, 1, 0]),
            0
        );
        assert_eq!(invoke(&mut sys, &mut image, "GetLastError", &[]), 5);
        let modify = invoke(
            &mut sys,
            &mut image,
            "CreateSemaphoreExW",
            &[0, 0, 2, name, 0, 2],
        );
        assert_ne!(modify, 0);
        assert_eq!(
            invoke(&mut sys, &mut image, "ReleaseSemaphore", &[modify, 1, 0]),
            1
        );
        assert_eq!(
            invoke(&mut sys, &mut image, "WaitForSingleObject", &[modify, 0]),
            WAIT_FAILED
        );
        assert_eq!(
            invoke(&mut sys, &mut image, "WaitForSingleObject", &[wait, 0]),
            0
        );
    }

    #[test]
    fn inherited_handles_preserve_rights_and_wait_all_is_atomic_between_vms() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let a = invoke(&mut sys, &mut image, "CreateEventW", &[0, 0, 1, 0]);
        let b = invoke(&mut sys, &mut image, "CreateSemaphoreW", &[0, 1, 1, 0]);
        let out = image.stack - 128;
        let mut copies = [0; 2];
        for (i, h) in [a, b].into_iter().enumerate() {
            assert_eq!(
                invoke(
                    &mut sys,
                    &mut image,
                    "DuplicateHandle",
                    &[u64::MAX, h, u64::MAX, out, SYNCHRONIZE.into(), 1, 0]
                ),
                1
            );
            copies[i] = image.read64(out).unwrap();
        }
        let handles = sys.sync.inherit().unwrap();
        assert_eq!(handles.len(), 2);
        let mut child = System::new(&image);
        child.sync.import_handles(handles);
        for (op, h) in [
            ("ResetEvent", copies[0]),
            ("SetEvent", copies[0]),
            ("ReleaseSemaphore", copies[1]),
        ] {
            assert_eq!(invoke(&mut child, &mut image, op, &[h, 1, 0]), 0);
            assert_eq!(invoke(&mut child, &mut image, "GetLastError", &[]), 5);
        }
        let barrier = std::sync::Barrier::new(2);
        let imported = sys.sync.inherit().unwrap();
        let wins = std::thread::scope(|scope| {
            let gate = &barrier;
            let worker = scope.spawn(move || {
                let mut sync = Sync::default();
                sync.import_handles(imported);
                let group = copies.map(|h| sync.objects.get(&h).unwrap().clone());
                gate.wait();
                take_group(&group, 1, true).is_some()
            });
            let group = [a, b].map(|h| sys.sync.objects.get(&h).unwrap().clone());
            gate.wait();
            u8::from(take_group(&group, 1, true).is_some()) + u8::from(worker.join().unwrap())
        });
        assert_eq!(wins, 1);
        for h in [a, b] {
            assert_eq!(
                invoke(&mut sys, &mut image, "WaitForSingleObject", &[h, 0]),
                WAIT_TIMEOUT
            );
        }
    }

    #[test]
    fn unsupported_inheritance_does_not_publish_other_objects() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let a = invoke(&mut sys, &mut image, "CreateEventW", &[0, 0, 0, 0]);
        let t = invoke(&mut sys, &mut image, "CreateWaitableTimerW", &[0, 0, 0]);
        for h in [a, t] {
            assert_ne!(h, 0);
            assert_eq!(
                invoke(&mut sys, &mut image, "SetHandleInformation", &[h, 1, 1]),
                1
            );
        }
        assert!(matches!(sys.sync.inherit(), Err(50)));
        assert!(sys.sync.objects.get(&a).unwrap().shared.get().is_none());
    }

    #[test]
    fn wait_all_consumes_only_when_every_object_is_ready() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let a = invoke(&mut sys, &mut image, "CreateEventExA", &[0, 0, 2, 0x1f0003]);
        let b = invoke(&mut sys, &mut image, "CreateSemaphoreW", &[0, 0, 1, 0]);
        let list = image.stack - 320;
        image.put64(list, a).unwrap();
        image.put64(list + 8, b).unwrap();
        invoke(
            &mut sys,
            &mut image,
            "WaitForMultipleObjectsEx",
            &[2, list, 1, INFINITE as u64, 0],
        );
        let wait = sys.sync.pending.take().unwrap();
        assert_eq!(sys.poll_wait(&mut image, 1, &wait).unwrap(), None);
        invoke(&mut sys, &mut image, "ReleaseSemaphore", &[b, 1, 0]);
        assert_eq!(sys.poll_wait(&mut image, 1, &wait).unwrap(), Some(0));
        for h in [a, b] {
            assert_eq!(
                invoke(&mut sys, &mut image, "WaitForSingleObject", &[h, 0]),
                WAIT_TIMEOUT
            );
        }
    }

    #[test]
    fn shared_release_wakes_only_the_last_readers_waiting_writer() {
        for readers in [1, 3] {
            for writer in [false, true] {
                let mut image = crate::tests::vm(&[0xc3]).image;
                let mut sys = System::new(&image);
                let addr = image.stack - 128;
                for tid in 1..=readers {
                    assert!(sys.lock(&mut image, addr, tid, true, false).unwrap());
                }
                image.tid = 10;
                if writer {
                    invoke(&mut sys, &mut image, "AcquireSRWLockExclusive", &[addr]);
                }
                let blocked = sys.sync.pending.take();
                assert_eq!(blocked.is_some(), writer);
                for tid in 1..=readers {
                    assert!(sys.lock(&mut image, addr, tid, true, true).unwrap());
                    assert_eq!(std::mem::take(&mut sys.sync.wake), writer && tid == readers);
                    if let Some(wait) = &blocked {
                        let result = sys.poll_wait(&mut image, 10, wait).unwrap();
                        assert_eq!(result, (tid == readers).then_some(1));
                    }
                }
                if writer {
                    assert!(sys.lock(&mut image, addr, 10, false, true).unwrap());
                }
                assert_eq!(image.read64(addr), Ok(0));
                assert!(sys.sync.contended.is_empty() && !sys.sync.wake);
            }
        }
    }

    #[test]
    fn shared_release_skips_readers_still_queued_after_exclusive_release() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let addr = image.stack - 128;
        assert!(sys.lock(&mut image, addr, 1, false, false).unwrap());
        let mut waits = Vec::new();
        for tid in [2, 3] {
            image.tid = tid;
            invoke(&mut sys, &mut image, "AcquireSRWLockShared", &[addr]);
            waits.push(sys.sync.pending.take().unwrap());
        }
        assert!(sys.lock(&mut image, addr, 1, false, true).unwrap());
        assert!(std::mem::take(&mut sys.sync.wake));
        for (tid, wait) in [2, 3].into_iter().zip(&waits) {
            assert_eq!(sys.poll_wait(&mut image, tid, wait), Ok(Some(1)));
            assert!(sys.lock(&mut image, addr, tid, true, true).unwrap());
            assert!(!sys.sync.wake);
        }
        assert!(sys.sync.contended.is_empty());
    }

    #[test]
    fn lock_release_only_wakes_waiters_on_that_address() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let a = image.stack - 320;
        let b = a + 64;
        let c = a + 128;
        invoke(&mut sys, &mut image, "InitializeCriticalSection", &[a]);
        assert!(sys.section(&mut image, a, 1, false).unwrap());
        assert!(sys.lock(&mut image, b, 1, false, false).unwrap());
        sys.sync.park(Target::Section(a), INFINITE);
        let first = sys.sync.pending.take().unwrap();
        sys.sync.park(Target::Section(a), INFINITE);
        let second = sys.sync.pending.take().unwrap();
        sys.sync.finish_wait(&first);
        sys.lock(&mut image, b, 1, false, true).unwrap();
        assert!(!sys.sync.wake);
        sys.section(&mut image, a, 1, true).unwrap();
        assert!(std::mem::take(&mut sys.sync.wake));
        assert_eq!(sys.poll_wait(&mut image, 2, &second).unwrap(), Some(1));
        sys.section(&mut image, a, 2, true).unwrap();
        assert!(!sys.sync.wake);
        image.put64(c, 1).unwrap();
        sys.sync.park(Target::InitOnce(c), INFINITE);
        let once = sys.sync.pending.take().unwrap();
        assert_eq!(sys.sync.complete_once(&mut image, c, 0, 0).unwrap(), 1);
        assert!(sys.sync.wake);
        assert_eq!(sys.poll_wait(&mut image, 3, &once).unwrap(), Some(0));
        assert!(sys.sync.contended.is_empty());
    }

    #[test]
    fn condition_waits_on_lock_only_after_signal_or_timeout() {
        for timeout in [false, true] {
            let mut image = crate::tests::vm(&[0xc3]).image;
            let mut sys = System::new(&image);
            let lock = image.stack - 320;
            let cv = lock + 64;
            let tid = image.tid;
            sys.lock(&mut image, lock, tid, false, false).unwrap();
            invoke(
                &mut sys,
                &mut image,
                "SleepConditionVariableSRW",
                &[cv, lock, if timeout { 0 } else { u64::from(INFINITE) }, 0],
            );
            let wait = sys.sync.pending.take().unwrap();
            sys.lock(&mut image, lock, 2, false, false).unwrap();
            sys.lock(&mut image, lock, 2, false, true).unwrap();
            assert!(!sys.sync.wake);
            sys.lock(&mut image, lock, 2, false, false).unwrap();
            if !timeout {
                assert!(wait.signal(cv, false));
            }
            for _ in 0..2 {
                assert_eq!(sys.poll_wait(&mut image, tid, &wait).unwrap(), None);
                assert_eq!(sys.sync.contended, [Contention::Writer(lock)]);
            }
            sys.lock(&mut image, lock, 2, false, true).unwrap();
            assert!(std::mem::take(&mut sys.sync.wake));
            assert_eq!(
                sys.poll_wait(&mut image, tid, &wait).unwrap(),
                Some(u64::from(!timeout))
            );
            sys.lock(&mut image, lock, tid, false, true).unwrap();
            assert!(!sys.sync.wake);
            assert!(sys.sync.contended.is_empty());
        }
    }

    #[test]
    fn lock_fields_can_cross_distinct_writable_mappings() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let base = 0x0000_5000_0000_0000;
        let offset = image.mem.len();
        image.mem.extend_from_slice(&[0xaa; 48]);
        for i in [0, 1] {
            image.windows.push(crate::pe::Window {
                start: base + 16 * i,
                size: 16,
                offset: offset + 32 * i as usize,
                protection: 4,
            });
        }
        sys.sections.insert(base, 0);
        assert!(sys.section(&mut image, base, 2, false).unwrap());
        assert_eq!(image.read64(base + 8).unwrap(), 1 << 32);
        assert_eq!(image.read64(base + 16).unwrap(), 2);
        assert!(sys.section(&mut image, base, 2, true).unwrap());
        assert_eq!(image.read64(base + 8).unwrap(), u64::from(u32::MAX));
        assert_eq!(image.read64(base + 16).unwrap(), 0);
        assert_eq!(&image.mem[offset + 16..offset + 32], &[0xaa; 16]);
        image.windows.last_mut().unwrap().protection = 2;
        assert!(sys.lock(&mut image, base + 16, 2, false, false).is_err());
        assert_eq!(image.read64(base + 16).unwrap(), 0);
    }

    #[test]
    fn mutex_recursion_and_abandoned_owner() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let h = invoke(&mut sys, &mut image, "CreateMutexExW", &[0, 0, 1, 0x1f0001]);
        assert_eq!(
            invoke(&mut sys, &mut image, "WaitForSingleObject", &[h, 0]),
            0
        );
        assert_eq!(invoke(&mut sys, &mut image, "ReleaseMutex", &[h]), 1);
        image.tid = 2;
        assert_eq!(invoke(&mut sys, &mut image, "ReleaseMutex", &[h]), 0);
        assert_eq!(invoke(&mut sys, &mut image, "GetLastError", &[]), 288);
        assert_eq!(
            invoke(&mut sys, &mut image, "WaitForSingleObject", &[h, 0]),
            WAIT_TIMEOUT
        );
        sys.sync.exit_thread(1, 0);
        assert_eq!(
            invoke(&mut sys, &mut image, "WaitForSingleObject", &[h, 0]),
            WAIT_ABANDONED
        );
        assert_eq!(invoke(&mut sys, &mut image, "ReleaseMutex", &[h]), 1);
    }
}
