use super::*;
use std::{cell::Cell, rc::Rc};

pub(super) struct Notification {
    value: u64,
    event: u64,
    remaining: Option<Rc<Cell<usize>>>,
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
    pub(super) fn publish(&mut self, value: u64, sync: &mut sync::Sync) {
        self.completed = value;
        self.events.retain(|item| {
            if !item.pending() {
                return false;
            }
            if value < item.value {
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

    pub(super) fn defer(&mut self, value: u64) -> bool {
        // A different fence may already have satisfied every ANY registration.
        if self.events.iter().any(Notification::pending) {
            return false;
        }
        self.events.clear();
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
        });
        true
    }
}

impl System {
    pub(super) fn fence_group(&mut self, cpu: &Cpu, img: &Image) -> Result<u64> {
        let count = cpu.gpr[9] as u32 as usize;
        let flags = img.read64(cpu.gpr[4] + 40)? as u32;
        let event = img.read64(cpu.gpr[4] + 48)?;
        if !(1..=4096).contains(&count) || flags > 1 || (event != 0 && !self.sync.is_event(event)) {
            return Ok(dxgi::INVALID_ARG);
        }
        let any = flags == 1;
        let g = &mut self.gpu12;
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
                return Ok(dxgi::INVALID_ARG);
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
        if drain {
            g.complete(true)?;
        }
        let total = targets.len();
        targets.retain(|key, value| g.fences[key].completed < *value);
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
            });
        }
        Ok(0)
    }
}

#[cfg(test)]
mod tests;
