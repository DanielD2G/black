use super::*;
use std::sync::{
    Arc, Mutex, MutexGuard,
    atomic::{AtomicU32, Ordering::Relaxed},
};

// Single-object operations and WaitAll must observe the same transition across VMs.
static TRANSACTION: Mutex<()> = Mutex::new(());
pub(super) fn lock() -> MutexGuard<'static, ()> {
    TRANSACTION.lock().unwrap_or_else(|e| e.into_inner())
}
pub(super) type Storage = std::cell::OnceCell<Arc<AtomicU32>>;

pub(in crate::win) struct Inherited {
    handle: u64,
    info: HandleInfo,
    state: State,
    name: Option<String>,
    shared: Arc<AtomicU32>,
}
impl Object {
    pub(super) fn count(&self, fallback: u32) -> u32 {
        self.shared.get().map_or(fallback, |n| n.load(Relaxed))
    }
    pub(super) fn publish(&self, state: State) {
        if let Some(value) = self.shared.get() {
            value.store(
                match state {
                    State::Semaphore { count, .. } => count,
                    State::Event { set, .. } => u32::from(set),
                    _ => unreachable!(),
                },
                Relaxed,
            );
        }
        self.state.set(state);
    }
    pub(super) fn take(&self, tid: u32) -> Option<u64> {
        let _guard = self.shared.get().map(|_| lock());
        self.ready(tid).then(|| self.acquire(tid))
    }
}
impl Sync {
    pub(in crate::win) fn inherit(&self) -> std::result::Result<Vec<Inherited>, u32> {
        let mut handles = Vec::new();
        for (&handle, &info) in &self.handle_info {
            if info.flags & 1 == 0 {
                continue;
            }
            let object = self.objects.get(&handle).ok_or(6u32)?;
            let state = object.state.get();
            let initial = match state {
                State::Event { set, .. } => u32::from(set),
                State::Semaphore { count, .. } => count,
                _ => return Err(50),
            };
            handles.push((handle, info, state, object, initial));
        }
        Ok(handles
            .into_iter()
            .map(|(handle, info, state, object, initial)| Inherited {
                handle,
                info,
                state,
                name: object.name.as_deref().map(String::from),
                shared: object
                    .shared
                    .get_or_init(|| Arc::new(AtomicU32::new(initial)))
                    .clone(),
            })
            .collect())
    }
    pub(in crate::win) fn import_handles(&mut self, handles: Vec<Inherited>) {
        let mut aliases = BTreeMap::<*const AtomicU32, Rc<Object>>::new();
        for item in handles {
            let key = Arc::as_ptr(&item.shared);
            let obj = if let Some(existing) = aliases.get(&key) {
                existing.handles.set(existing.handles.get() + 1);
                existing.clone()
            } else {
                let name = item.name.map(Rc::<str>::from);
                let object = Object::new(item.state, name.clone());
                object.shared.set(item.shared).unwrap();
                if let Some(n) = name {
                    self.names.insert(n, object.clone());
                }
                aliases.insert(key, object.clone());
                object
            };
            self.objects.insert(item.handle, obj);
            self.handle_info.insert(item.handle, item.info);
        }
    }
}
