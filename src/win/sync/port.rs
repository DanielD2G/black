//! Completion ports are waitable. A wait on one ends while packets are queued
//! and takes none of them, so only the port itself changes this state.
use super::*;
use std::cell::OnceCell;

#[derive(Default)]
pub(in crate::win) struct PortSignal(OnceCell<std::rc::Weak<Object>>);

impl PortSignal {
    /// Returns whether a thread waiting for the port needs another look.
    pub(in crate::win) fn set(&self, ready: bool) -> bool {
        let Some(object) = self.0.get().and_then(std::rc::Weak::upgrade) else {
            return false;
        };
        let mut core = object.state.lock();
        if matches!(core.state, State::Port(old) if old == ready) {
            return false;
        }
        core.state = State::Port(ready);
        if ready {
            core.notify();
        }
        ready && Rc::strong_count(&object) > object.handles.get() as usize + 1
    }
}

impl Sync {
    pub(in crate::win) fn publish_port(&mut self, handle: u64, signal: &PortSignal, ready: bool) {
        if signal.0.get().is_none() {
            let object = Object::new(State::Port(ready), None);
            let _ = signal.0.set(Rc::downgrade(&object));
            self.publish(handle, object);
        }
    }
}
