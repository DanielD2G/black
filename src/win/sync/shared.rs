use super::*;
use std::sync::{Arc, Mutex, MutexGuard, Weak};

pub(super) struct Core(Mutex<Inner>);

pub(super) struct Inner {
    pub(super) state: State,
    pub(super) scans: usize,
    /// A thread without the world lock may signal this object.
    outside: bool,
    waiters: Vec<(Weak<directed::Wake>, u8)>,
}

/// An event that threads without the world lock can set, whatever happens to
/// its handles.
#[derive(Clone)]
pub(in crate::win) struct Signal(Arc<Core>);

impl Signal {
    /// Returns whether a wait that only the dispatcher looks at may be over.
    pub(in crate::win) fn raise(&self) -> bool {
        let mut core = self.0.lock();
        core.signal(true);
        core.scans != 0
    }
}

#[cfg(any(target_os = "android", black_mac_vulkan))]
pub(in crate::win) struct Turn(Arc<Core>);

#[cfg(any(target_os = "android", black_mac_vulkan))]
impl FrameWait {
    pub(in crate::win) fn turn(&self) -> Option<Turn> {
        let object = self.object.upgrade()?;
        object.state.lock().outside = true;
        Some(Turn(object.state.clone()))
    }
}

#[cfg(any(target_os = "android", black_mac_vulkan))]
impl Turn {
    pub(in crate::win) fn release(&self, frames: u32) -> bool {
        let mut core = self.0.lock();
        if let State::Semaphore { count, limit } = &mut core.state {
            *count = count.saturating_add(frames).min(*limit);
        }
        core.notify();
        core.scans != 0
    }
}

impl super::Sync {
    pub(in crate::win) fn event_signal(&self, h: u64) -> Option<Signal> {
        let core = &self.objects.get(&h)?.state;
        core.leave_to_others().then(|| Signal(core.clone()))
    }

    // Pin this event object, never a guest handle that can be closed and reused.
    pub(in crate::win) fn output_signal(
        &self,
        h: u64,
    ) -> Option<impl Fn() + Send + 'static + use<>> {
        let core = self.objects.get(&h)?.state.clone();
        core.leave_to_others().then_some(move || {
            core.lock().signal(true);
        })
    }
}

impl Core {
    pub(super) fn new(state: State) -> Arc<Self> {
        Arc::new(Self(Mutex::new(Inner {
            state,
            scans: 0,
            outside: false,
            waiters: Vec::new(),
        })))
    }

    pub(super) fn reset(&mut self, state: State) {
        let inner = self.0.get_mut().unwrap_or_else(|e| e.into_inner());
        inner.state = state;
        inner.scans = 0;
        inner.outside = false;
        inner.waiters.clear();
    }

    /// Notes that threads without the world lock may set this. Only events allow it.
    fn leave_to_others(&self) -> bool {
        let mut inner = self.lock();
        let event = matches!(inner.state, State::Event { .. });
        inner.outside |= event;
        event
    }

    /// Whether this can change without the dispatcher hearing about it.
    pub(super) fn left_to_others(&self) -> bool {
        self.lock().outside
    }

    pub(super) fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(super) fn get(&self) -> State {
        self.lock().state
    }

    pub(super) fn set(&self, state: State) {
        let mut inner = self.lock();
        inner.state = state;
        inner.notify();
    }

    pub(super) fn subscribe(&self, wake: &Arc<directed::Wake>, index: u8) {
        self.lock().subscribe(wake, index);
    }
}

impl Inner {
    pub(super) fn subscribe(&mut self, wake: &Arc<directed::Wake>, index: u8) {
        self.waiters.retain(|(w, _)| w.strong_count() != 0);
        self.waiters.push((Arc::downgrade(wake), index));
    }

    pub(super) fn notify(&mut self) {
        // WaitAll predicates may overlap. Each matching thread tests its own
        // set, so one unsatisfied group cannot absorb another thread's wake.
        self.waiters.retain(|(w, index)| {
            if let Some(w) = w.upgrade() {
                w.grant(&mut self.state, *index);
                true
            } else {
                false
            }
        });
    }

    pub(super) fn ready(
        &mut self,
        child: Option<&process::Child>,
        tid: u32,
        until: Option<Instant>,
    ) -> bool {
        match &mut self.state {
            State::Timer(timer) => {
                if !timer.set
                    && timer.next.is_some_and(|due| {
                        until.is_none_or(|end| due <= end) && Instant::now() >= due
                    })
                {
                    timer.set = true;
                }
                timer.set
            }
            State::Thread(_, code) => code.is_some(),
            State::Child { .. } => child.is_some_and(|c| c.code().is_some()),
            State::Event { set, .. } | State::Port(set) => *set,
            State::Semaphore { count, .. } => *count != 0,
            State::Mutex { owner, .. } => *owner == 0 || *owner == tid,
        }
    }

    pub(super) fn acquire(&mut self, tid: u32) -> u64 {
        match &mut self.state {
            State::Timer(timer) => timer.consume(Instant::now()),
            State::Event { manual: false, set } => *set = false,
            State::Semaphore { count, .. } => *count -= 1,
            State::Mutex {
                owner,
                depth,
                abandoned,
            } => {
                *owner = tid;
                *depth += 1;
                if std::mem::take(abandoned) {
                    return WAIT_ABANDONED;
                }
            }
            _ => (),
        }
        0
    }

    pub(super) fn release(&mut self, add: Option<i32>, tid: u32) -> std::result::Result<u32, u32> {
        let (previous, wake) = match (&mut self.state, add) {
            (State::Semaphore { count, limit }, Some(add)) => {
                if add <= 0 {
                    return Err(87);
                }
                if add as u32 > *limit - *count {
                    return Err(298);
                }
                let before = *count;
                *count += add as u32;
                (before, true)
            }
            (State::Mutex { owner, depth, .. }, None) => {
                if *owner != tid {
                    return Err(288);
                }
                *depth -= 1;
                if *depth == 0 {
                    *owner = 0;
                }
                (0, *depth == 0)
            }
            _ => return Err(6),
        };
        if wake {
            self.notify();
        }
        Ok(previous)
    }

    pub(super) fn signal(&mut self, value: bool) -> bool {
        let State::Event { set, .. } = &mut self.state else {
            return false;
        };
        *set = value;
        if value {
            self.notify();
        }
        true
    }
}

impl Object {
    pub(super) fn take(&self, tid: u32, until: Option<Instant>) -> Option<u64> {
        let mut inner = self.state.lock();
        inner
            .ready(self.child.as_deref(), tid, until)
            .then(|| inner.acquire(tid))
    }
}

pub(super) trait Waitable {
    fn core(&self) -> &Arc<Core>;
    fn child(&self) -> Option<&process::Child> {
        None
    }
}

impl Waitable for Rc<Object> {
    fn core(&self) -> &Arc<Core> {
        &self.state
    }
    fn child(&self) -> Option<&process::Child> {
        self.child.as_deref()
    }
}

impl Waitable for Arc<Core> {
    fn core(&self) -> &Arc<Core> {
        self
    }
}

pub(super) fn take_group(
    objects: &[impl Waitable],
    tid: u32,
    all: bool,
    until: Option<Instant>,
) -> Option<u64> {
    if !all {
        return objects.iter().enumerate().find_map(|(i, obj)| {
            let mut guard = obj.core().lock();
            guard
                .ready(obj.child(), tid, until)
                .then(|| guard.acquire(tid) + i as u64)
        });
    }
    // The object identity, unlike the handle, survives duplication and
    // inheritance. Take all locks in identity order before consuming any.
    let mut ordered: Vec<_> = objects.iter().enumerate().collect();
    ordered.sort_unstable_by_key(|(_, obj)| Arc::as_ptr(obj.core()));
    let mut held = Vec::with_capacity(objects.len());
    let mut ready = true;
    for (index, obj) in ordered {
        let mut guard = obj.core().lock();
        ready &= guard.ready(obj.child(), tid, until);
        held.push((index, guard));
    }
    if !ready {
        return None;
    }
    let mut abandoned = None;
    for (index, guard) in &mut held {
        if guard.acquire(tid) == WAIT_ABANDONED {
            abandoned = Some(abandoned.unwrap_or(*index).min(*index));
        }
    }
    Some(abandoned.map_or(0, |index| WAIT_ABANDONED + index as u64))
}

pub(in crate::win) struct Inherited {
    handle: u64,
    info: HandleInfo,
    name: Option<String>,
    state: Arc<Core>,
}

impl Sync {
    pub(in crate::win) fn inherit(&self) -> std::result::Result<Vec<Inherited>, u32> {
        let mut handles = Vec::new();
        for (&handle, &info) in &self.handle_info {
            if info.flags & 1 == 0 {
                continue;
            }
            let object = self.objects.get(&handle).ok_or(6u32)?;
            if !matches!(
                object.state.get(),
                State::Event { .. } | State::Semaphore { .. }
            ) {
                return Err(50);
            }
            handles.push((handle, info, object));
        }
        Ok(handles
            .into_iter()
            .map(|(handle, info, object)| {
                object.inherited.set(true);
                Inherited {
                    handle,
                    info,
                    name: object.name.as_deref().map(String::from),
                    state: object.state.clone(),
                }
            })
            .collect())
    }

    pub(in crate::win) fn import_handles(&mut self, handles: Vec<Inherited>) {
        let mut aliases = BTreeMap::<*const Core, Rc<Object>>::new();
        for item in handles {
            let key = Arc::as_ptr(&item.state);
            let obj = if let Some(existing) = aliases.get(&key) {
                existing.handles.set(existing.handles.get() + 1);
                existing.clone()
            } else {
                let name = item.name.map(Rc::<str>::from);
                let object = Rc::new(Object {
                    state: item.state,
                    name: name.clone(),
                    inherited: Cell::new(true),
                    directed: Cell::new(0),
                    handles: Cell::new(1),
                    child: None,
                });
                if let Some(n) = name {
                    self.names.insert(n, object.clone());
                }
                aliases.insert(key, object.clone());
                object
            };
            self.handle_info.insert(item.handle, item.info);
            self.publish(item.handle, obj);
        }
    }
}

#[test]
fn only_pool_waits_that_nobody_announces_are_polled() {
    let vm = crate::tests::vm(&[0xc3]);
    let mut image = vm.image;
    let mut sys = System::new(&image);
    let cpu = Cpu::default();
    let mut event = || sys.synchronize("CreateEventW", &cpu, &mut image).unwrap();
    let [a, b, c] = [event(), event(), event()];
    let sync = &mut sys.sync;
    assert!(!sync.pool_wait(a, None).unwrap().polled());
    // A deadline passes without a call.
    assert!(sync.pool_wait(a, Some(-10_000_000)).unwrap().polled());
    // So do the device and the sound, whenever they got the event.
    let early = sync.pool_wait(b, None).unwrap();
    let signal = sync.event_signal(b).unwrap();
    assert!(early.polled() && sync.pool_wait(b, None).unwrap().polled());
    assert!(signal.raise());
    let play = sync.output_signal(c).unwrap();
    assert!(sync.pool_wait(c, None).unwrap().polled());
    play();
    assert!(!sync.pool_wait(a, None).unwrap().polled());
}

#[cfg(any(target_os = "android", black_mac_vulkan))]
#[test]
fn a_frame_turn_can_wake_a_wait_but_is_not_an_event() {
    let mut sync = Sync::default();
    let mut wait = None;
    let handle = FrameWait::open(&mut wait, &mut sync, 1);
    let turn = wait.unwrap().turn().unwrap();
    let pending = sync.pool_wait(handle, None).unwrap();
    assert!(pending.polled());
    assert!(sync.event_signal(handle).is_none());
    assert!(sync.output_signal(handle).is_none());
    assert!(turn.release(u32::MAX));
}
