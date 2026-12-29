use super::{BTreeMap, Cpu, Image, System, Voice};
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
    /// The guest thread that runs the callbacks was called and has work left.
    called: bool,
    tid: u32,
    #[cfg(test)]
    pub(super) test_played: Option<usize>,
}

impl Callbacks {
    pub fn full(&self) -> bool {
        self.queue.len() >= 16384
    }

    pub fn len(&self) -> usize {
        self.queue.len()
    }

    pub fn ask(&mut self, at: usize, bytes: u64) {
        self.queue[at].arg = bytes;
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

    /// What a voice looked like at the event that this thread is handling.
    pub fn snapshot(&self, owner: u64, tid: u32) -> Option<Snapshot> {
        self.current
            .as_ref()
            .filter(|e| e.owner == owner && self.tid == tid)?
            .state
    }

    /// New data makes the state of the event stale.
    pub fn submitted(&mut self, owner: u64) {
        if let Some(e) = self.current.as_mut().filter(|e| e.owner == owner) {
            e.state = None;
        }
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

    pub fn cancel_engine(&mut self, engine: u64, voices: &BTreeMap<u64, Voice>) {
        let belongs = |id| id == engine || voices.get(&id).is_some_and(|v| v.owner == engine);
        self.queue.retain(|e| !belongs(e.owner));
        if let Some(e) = &mut self.current
            && belongs(e.owner)
        {
            e.state = None;
        }
    }
}

/// Whether a receiver does anything at the start or the end of a pass. The
/// default handlers of most games return at once and never miss a dry pass.
pub(super) fn hears(img: &Image, receiver: u64) -> bool {
    let word = u64::from(crate::wow::word());
    receiver != 0
        && (0..2).any(|slot| {
            img.read_word(receiver)
                .and_then(|table| img.read_word(table.wrapping_add(slot * word)))
                .and_then(|proc| img.offset(proc, 1))
                .is_ok_and(|at| !matches!(img.mem[at], 0xc2 | 0xc3))
        })
}

impl System {
    pub(in crate::win) fn xaudio_pending(&self) -> bool {
        let cb = &self.xaudio.callbacks;
        !cb.called && !cb.queue.is_empty()
    }

    /// Whether the thread that was called has events to take.
    pub(in crate::win) fn xaudio_waits(&self) -> bool {
        self.xaudio.callbacks.called
    }

    /// Takes the pending events for one guest thread, which then asks for each
    /// of them until there is none.
    pub(crate) fn xaudio_called(&mut self) -> bool {
        let pending = self.xaudio_pending();
        self.xaudio.callbacks.called |= pending;
        pending
    }

    /// The thread left in the middle of a callback.
    pub(crate) fn xaudio_abandoned(&mut self) {
        let cb = &mut self.xaudio.callbacks;
        cb.current = None;
        cb.called = false;
    }

    pub(crate) fn xaudio_next(&mut self, img: &Image) -> Option<[u64; 5]> {
        let cb = &mut self.xaudio.callbacks;
        cb.current = None;
        cb.tid = img.tid;
        while let Some(e) = cb.queue.pop_front() {
            let word = u64::from(crate::wow::word());
            let proc = img
                .read_word(e.receiver)
                .and_then(|v| img.read_word(v.wrapping_add(e.slot * word)));
            if let Ok(proc) = proc
                && img.callable(proc).is_ok()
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
        cb.called = false;
        // A translated test with a memory sink has no device callback.
        // Consume only after the guest has handled the whole pass.
        #[cfg(test)]
        if let Some(played) = &mut cb.test_played
            && let Some(frames) = self.audio.pcm_padding(super::XAudio)
        {
            self.audio.take_pcm(super::XAudio, frames);
            *played += frames;
        }
        None
    }

    /// Whether another thread is inside a callback that must end before this
    /// import takes its receiver away.
    pub(crate) fn xaudio_drains(&self, name: &str, cpu: &Cpu, tid: u32) -> bool {
        let state = &self.xaudio;
        let cb = &state.callbacks;
        let (Some((_, op)), Some(e)) = (name.split_once("!XA::"), &cb.current) else {
            return false;
        };
        let id = cpu.gpr[1];
        let engine = state.voices.get(&e.owner).map_or(e.owner, |v| v.owner);
        cb.tid != tid
            && match op {
                "DestroyVoice" => e.owner == id,
                "UnregisterForCallbacks" => e.owner == id && e.receiver == cpu.gpr[2],
                "StopEngine" => engine == id,
                "Release" => engine == id && state.engines.get(&id).is_some_and(|e| e.refs == 1),
                _ => false,
            }
    }
}
