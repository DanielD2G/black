use super::*;
use std::{cell::Cell, rc::Rc};

pub(super) struct Notification {
    value: u64,
    event: u64,
    remaining: Option<Rc<Cell<usize>>>,
    // Set by the device itself, see `arrive`.
    signal: Option<sync::Signal>,
    // A mark in the queue already waits for its value.
    watched: bool,
}

impl Notification {
    fn pending(&self) -> bool {
        self.remaining.as_ref().is_none_or(|count| count.get() != 0)
    }
}

fn countdown(sync: &mut sync::Sync, event: u64, count: usize) -> Rc<Cell<usize>> {
    let remaining = Rc::new(Cell::new(count));
    if event == 0 {
        // A null HANDLE waits in the calling guest thread. The VM resumes
        // the import with S_OK once this shared counter reaches zero.
        sync.pending = Some(sync::Wait::callbacks(remaining.clone()));
    }
    remaining
}

impl Timeline {
    /// Reaches a value. A program that hears of it in any way must not read an
    /// older one after that, so the answer kept for its threads goes too.
    pub(super) fn reach(&mut self, value: u64) {
        self.progress.reach(value);
    }

    /// Whether nobody has asked for a value still to come.
    pub(super) fn quiet(&self) -> bool {
        self.events.is_empty()
    }

    pub(super) fn publish(&mut self, value: u64, sync: &mut sync::Sync) {
        self.reach(value);
        self.events.retain(|item| {
            if !item.pending() {
                return false;
            }
            if value < item.value || item.signal.is_some() {
                return true;
            }
            if let Some(count) = &item.remaining {
                count.set(count.get() - 1);
                if count.get() != 0 {
                    return false;
                }
            }
            if item.event == 0 {
                sync.wake = true;
            } else {
                sync.signal(item.event, true);
            }
            false
        });
    }

    /// Whether no value still to come needs the dispatcher.
    pub(super) fn idle(&self) -> bool {
        self.events.iter().all(|item| item.signal.is_some())
    }

    pub(super) fn has_waiters(&self) -> bool {
        self.events
            .iter()
            .any(|item| item.signal.is_none() && item.pending())
    }

    pub(super) fn defer(&mut self, value: u64) -> bool {
        // A different fence may already have satisfied every ANY registration.
        if self.has_waiters() {
            return false;
        }
        self.events.retain(|item| item.signal.is_some());
        self.progress.disturb();
        self.queued = Some(value);
        true
    }

    fn room(&mut self) -> bool {
        if self.events.len() >= 4096 {
            self.events.retain(Notification::pending);
        }
        self.events.len() < 4096
    }

    pub(super) fn notify(&mut self, value: u64, event: u64, sync: &mut sync::Sync) -> bool {
        if !self.room() {
            return false;
        }
        self.events.push(Notification {
            value,
            event,
            remaining: (event == 0).then(|| countdown(sync, event, 1)),
            signal: None,
            watched: false,
        });
        true
    }

    /// Registers an event that the device sets on its own.
    pub(super) fn expect(&mut self, value: u64, signal: sync::Signal) -> bool {
        if !self.room() {
            return false;
        }
        self.events.push(Notification {
            value,
            event: 0,
            remaining: None,
            signal: Some(signal),
            watched: false,
        });
        true
    }

    /// How many events the device still has to set.
    pub(super) fn expected(&self) -> usize {
        self.events.iter().filter(|e| e.signal.is_some()).count()
    }

    fn due(&self, item: &Notification) -> bool {
        item.signal.is_some() && !item.watched && self.queued.is_some_and(|v| item.value <= v)
    }

    /// Whether an event waits for a signal that has run, and no mark for it.
    pub(super) fn unwatched(&self) -> bool {
        self.events.iter().any(|item| self.due(item))
    }

    /// The last value that those events wait for, which a mark covers now.
    pub(super) fn watch(&mut self) -> Option<u64> {
        let queued = self.queued?;
        let mut last = None;
        for item in &mut self.events {
            if item.signal.is_some() && !item.watched && item.value <= queued {
                item.watched = true;
                last = last.max(Some(item.value));
            }
        }
        last
    }

    /// Marks the events that wait for a value which `finds` can tell when it comes.
    pub(super) fn watch_each(&mut self, finds: &mut dyn FnMut(u64) -> bool) {
        for item in &mut self.events {
            if item.signal.is_some() && !item.watched {
                item.watched = finds(item.value);
            }
        }
    }

    /// Takes out the events whose value was reached, or all of them.
    pub(super) fn arrive(&mut self, all: bool, set: &mut dyn FnMut(&sync::Signal)) {
        let completed = self.progress.current();
        self.events.retain(|item| match &item.signal {
            Some(signal) if all || item.value <= completed => {
                set(signal);
                false
            }
            _ => true,
        });
    }
}

struct Group {
    targets: BTreeMap<u64, u64>,
    any: bool,
    event: u64,
    drain: bool,
}

impl System {
    fn fence_targets(&self, cpu: &Cpu, img: &Image) -> Result<Option<Group>> {
        let count = cpu.gpr[9] as u32 as usize;
        let flags = img.read64(cpu.gpr[4] + 40)? as u32;
        let event = img.read64(cpu.gpr[4] + 48)?;
        if !(1..=4096).contains(&count) || flags > 1 || (event != 0 && !self.sync.is_event(event)) {
            return Ok(None);
        }
        let any = flags == 1;
        let g = &self.gpu12;
        let handles = img.offset(cpu.gpr[2], count * 8)?;
        let values = img.offset(cpu.gpr[8], count * 8)?;
        let mut targets = BTreeMap::<u64, u64>::new();
        let mut drain = false;
        for i in 0..count {
            let read = |p: usize| {
                u64::from_le_bytes(img.mem[p + 8 * i..p + 8 * i + 8].try_into().unwrap())
            };
            let handle = read(handles);
            let value = read(values);
            let Some(fence) = g.fences.get(&handle) else {
                return Ok(None);
            };
            drain |= fence.queued.is_some();
            targets
                .entry(handle)
                .and_modify(|v| {
                    *v = if any {
                        (*v).min(value)
                    } else {
                        (*v).max(value)
                    }
                })
                .or_insert(value);
        }
        Ok(Some(Group {
            targets,
            any,
            event,
            drain,
        }))
    }

    pub(super) fn wait_for_group(&self, cpu: &Cpu, img: &Image) -> Result<bool> {
        Ok(self
            .fence_targets(cpu, img)?
            .is_some_and(|group| group.drain))
    }

    pub(super) fn fence_group(&mut self, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let Some(Group {
            mut targets,
            any,
            event,
            drain,
        }) = self.fence_targets(cpu, img)?
        else {
            return Ok(dxgi::INVALID_ARG);
        };
        let g = &mut self.gpu12;
        if drain {
            g.complete(true)?;
        }
        let settled = g.settled();
        g.memory.publish_readbacks(g.raw, img, settled)?;
        let total = targets.len();
        targets.retain(|key, value| g.fences[key].progress.completed() < *value);
        if targets.is_empty() || any && targets.len() != total {
            if event != 0 {
                self.sync.signal(event, true);
            }
            return Ok(0);
        }
        if !targets
            .keys()
            .all(|key| g.fences.get_mut(key).unwrap().room())
        {
            return Ok(0x8007000e);
        }
        let remaining = countdown(&mut self.sync, event, if any { 1 } else { targets.len() });
        for (key, value) in targets {
            g.fences.get_mut(&key).unwrap().events.push(Notification {
                value,
                event,
                remaining: Some(remaining.clone()),
                signal: None,
                watched: false,
            });
        }
        Ok(0)
    }
}

#[cfg(test)]
mod tests;
