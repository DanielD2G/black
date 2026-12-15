use super::{Image, System};
use std::collections::VecDeque;

#[derive(Clone, Copy, Default)]
pub(super) struct Snapshot {
    pub context: u64,
    pub queued: u32,
    pub played: u64,
}

struct Event {
    owner: u64,
    receiver: u64,
    slot: u64,
    arg: u64,
    state: Option<Snapshot>,
}

#[derive(Default)]
pub(super) struct Callbacks {
    queue: VecDeque<Event>,
    current: Option<Event>,
}

impl Callbacks {
    pub fn full(&self) -> bool {
        self.queue.len() >= 16384
    }
    pub fn engine(&mut self, owner: u64, receivers: &[u64], slot: u64, arg: u64) {
        for &receiver in receivers {
            self.queue.push_back(Event {
                owner,
                receiver,
                slot,
                arg,
                state: None,
            });
        }
    }

    pub fn voice(&mut self, owner: u64, receiver: u64, slot: u64, arg: u64, state: Snapshot) {
        if receiver != 0 {
            self.queue.push_back(Event {
                owner,
                receiver,
                slot,
                arg,
                state: Some(state),
            });
        }
    }

    pub fn snapshot(&self, owner: u64) -> Option<Snapshot> {
        self.current.as_ref().filter(|e| e.owner == owner)?.state
    }

    pub fn cancel(&mut self, owner: u64, receiver: Option<u64>) {
        self.queue
            .retain(|e| e.owner != owner || receiver.is_some_and(|r| r != e.receiver));
        if let Some(e) = &mut self.current
            && e.owner == owner
        {
            e.state = None;
        }
    }
}

impl System {
    pub(in crate::win) fn xaudio_pending(&self) -> bool {
        let cb = &self.xaudio.callbacks;
        cb.current.is_none() && !cb.queue.is_empty()
    }

    pub(in crate::win) fn xaudio_next(&mut self, img: &Image) -> Option<[u64; 5]> {
        let cb = &mut self.xaudio.callbacks;
        cb.current = None;
        while let Some(e) = cb.queue.pop_front() {
            let proc = img
                .read64(e.receiver)
                .and_then(|v| img.read64(v.wrapping_add(e.slot * 8)));
            if let Ok(proc) = proc
                && img.code(proc).is_ok()
            {
                let args = [
                    proc,
                    e.receiver,
                    e.arg,
                    if e.slot == 6 { super::INVALID } else { 0 },
                    0,
                ];
                cb.current = Some(e);
                return Some(args);
            }
        }
        None
    }
}
