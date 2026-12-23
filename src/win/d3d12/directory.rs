//! Answers that any guest thread can read without the device. The dispatcher
//! fills them in as it answers for the first time.
use super::*;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Instant;

mod views;
pub(super) use views::{Key, Use, Views, constants, padded, sampler};

/// A pending fence asks the driver again only after this long.
const RECHECK: u64 = 20_000;
/// While the queue still has lists, nothing completes before the next batch, and
/// every question would hold it up.
const QUEUED: u64 = 400_000;

/// What a guest may know about a fence. A signal makes it stale until the
/// dispatcher has published everything that the signal covers.
#[derive(Default)]
pub(super) struct Progress {
    value: AtomicU64,
    settled: AtomicBool,
    checked: AtomicU64,
}

fn now() -> u64 {
    static START: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
    START.elapsed().as_nanos() as u64 + RECHECK
}

impl Progress {
    pub(super) fn disturb(&self) {
        self.settled.store(false, Ordering::Release);
        self.checked.store(0, Ordering::Release);
    }

    fn publish(&self, value: u64, pending: bool, queued: bool) {
        self.value.store(value, Ordering::Release);
        let checked = match (pending, queued) {
            (true, true) => now() + QUEUED - RECHECK,
            (true, false) => now(),
            _ => 0,
        };
        self.checked.store(checked, Ordering::Release);
        self.settled.store(!pending, Ordering::Release);
    }

    fn read(&self) -> Option<u64> {
        if !self.settled.load(Ordering::Acquire) {
            let checked = self.checked.load(Ordering::Acquire);
            if checked == 0 || now().saturating_sub(checked) >= RECHECK {
                return None;
            }
        }
        Some(self.value.load(Ordering::Acquire))
    }
}

/// References that threads took by themselves, on top of those the device
/// knows. The low half counts them, the high half is what the device last said.
#[derive(Default)]
struct Held(AtomicU64);

impl Held {
    fn count(state: u64) -> u64 {
        (state >> 32) + u64::from(state as u32)
    }

    fn take(&self) -> u64 {
        Self::count(self.0.fetch_add(1, Ordering::AcqRel)) + 1
    }

    /// Returns one of them. The device has to end the others.
    fn give(&self) -> Option<u64> {
        let last = (self.0)
            .try_update(Ordering::AcqRel, Ordering::Acquire, |state| {
                (state as u32 != 0).then(|| state - 1)
            })
            .ok()?;
        Some(Self::count(last) - 1)
    }

    fn known(&self, refs: u64) {
        let _ = (self.0).try_update(Ordering::AcqRel, Ordering::Acquire, |state| {
            Some(refs << 32 | u64::from(state as u32))
        });
    }

    /// Hands all of them to the device.
    fn drain(&self) -> u32 {
        let whole = !u64::from(u32::MAX);
        self.0.fetch_and(whole, Ordering::AcqRel) as u32
    }
}

#[derive(Default)]
pub(crate) struct Directory {
    device: AtomicU64,
    descs: RwLock<HashMap<u64, Vec<u8>>>,
    held: RwLock<HashMap<u64, Held>>,
    fences: RwLock<HashMap<u64, Arc<Progress>>>,
    pub(super) views: Views,
}

fn enabled() -> bool {
    static ENABLED: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var_os("BLACK_DIRECTORY12").is_none_or(|v| v != "0"));
    *ENABLED
}

impl Directory {
    pub(super) fn live(&self) -> bool {
        self.device.load(Ordering::Acquire) != 0
    }

    /// Forgets an address before another object can take it.
    pub(super) fn forget(&self, handle: u64) {
        self.descs.write().unwrap().remove(&handle);
        self.held.write().unwrap().remove(&handle);
        self.fences.write().unwrap().remove(&handle);
        self.views.forget(handle);
    }

    pub(crate) fn completed(&self, cpu: &mut Cpu) -> Option<()> {
        let value = self.fences.read().ok()?.get(&cpu.gpr[1])?.read()?;
        cpu.gpr[0] = value;
        Some(())
    }

    pub(crate) fn desc(&self, cpu: &mut Cpu) -> Option<()> {
        let descs = self.descs.read().ok()?;
        let desc = descs.get(&cpu.gpr[1])?;
        let out = cpu.fast.write(cpu.gpr[2], desc.len())?;
        // The whole span was validated against the pinned mapping.
        unsafe { std::ptr::copy_nonoverlapping(desc.as_ptr(), out, desc.len()) };
        cpu.gpr[0] = cpu.gpr[2];
        Some(())
    }

    /// AddRef, and Release as long as somebody else keeps the object.
    pub(crate) fn refer<const ADD: bool>(&self, cpu: &mut Cpu) -> Option<()> {
        if !crate::trial::on(crate::trial::QUICK) {
            return None;
        }
        let held = self.held.read().ok()?;
        let held = held.get(&cpu.gpr[1])?;
        cpu.gpr[0] = if ADD { held.take() } else { held.give()? };
        Some(())
    }

    pub(super) fn disown(&self, handle: u64) {
        self.held.write().unwrap().remove(&handle);
    }

    /// The references that the device has to count from now on.
    pub(super) fn referred(&self, handle: u64) -> u32 {
        self.held.read().unwrap().get(&handle).map_or(0, Held::drain)
    }

    pub(crate) fn device_call(
        &self,
        cpu: &mut Cpu,
        call: fn(&mut Cpu) -> Option<()>,
    ) -> Option<()> {
        (self.live() && self.device.load(Ordering::Acquire) == cpu.gpr[1]).then(|| call(cpu))?
    }
}

pub(crate) fn increment(cpu: &mut Cpu) -> Option<()> {
    cpu.gpr[0] = if cpu.gpr[2] as u32 <= 3 {
        crate::win::DESCRIPTOR_BYTES12
    } else {
        0
    };
    Some(())
}

impl Graphics {
    /// Runs last, once the readbacks behind a completed fence are visible.
    pub(super) fn publish_answer(&self, method: &str, this: u64, b: u64, img: &dyn Guest) {
        if !enabled() {
            return;
        }
        let d = &self.directory;
        match method {
            "GetCompletedValue" => {
                if let Some(f) = self.fences.get(&this) {
                    f.progress
                        .publish(f.completed, f.queued.is_some(), self.queue.busy());
                }
            }
            "CreateFence" | "GetDescriptorHandleIncrementSize" => {
                let device = self.objects[Device as usize];
                d.device.store(
                    if device.refs != 0 { device.address } else { 0 },
                    Ordering::Release,
                );
            }
            "GetCPUDescriptorHandleForHeapStart" | "GetGPUDescriptorHandleForHeapStart" => {
                if let (Ok(cpu), Ok(gpu)) = (
                    self.roots.heap_start(this, false),
                    self.roots.heap_start(this, true),
                ) {
                    d.views.learn_heap(this, [cpu, gpu]);
                }
            }
            "GetGPUVirtualAddress" if self.is(Resource, this) => {
                d.views.learn_address(this, self.memory.address(this));
            }
            "GetDesc" => {
                let len = if self.surfaces.contains_key(&this) || self.is(Resource, this) {
                    56
                } else if self.roots.heap_references(this).is_some() {
                    16
                } else {
                    return;
                };
                if let Ok(bytes) = img.bytes(b, len) {
                    d.descs.write().unwrap().insert(this, bytes.to_vec());
                }
            }
            _ => {}
        }
    }

    /// Lets threads count their own references to an object that lives.
    pub(super) fn publish_references(&self, handle: u64, refs: u64) {
        if !enabled() || refs == 0 || refs > u64::from(u32::MAX) {
            return;
        }
        let d = &self.directory;
        if let Some(held) = d.held.read().unwrap().get(&handle) {
            return held.known(refs);
        }
        let held = Held::default();
        held.known(refs);
        d.held.write().unwrap().insert(handle, held);
    }

    pub(super) fn enroll_fence(&self, handle: u64) {
        if let Some(f) = self.fences.get(&handle) {
            self.directory
                .fences
                .write()
                .unwrap()
                .insert(handle, f.progress.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn threads_only_give_back_the_references_they_took() {
        let held = Held::default();
        held.known(1);
        assert_eq!(held.give(), None);
        assert_eq!([held.take(), held.take()], [2, 3]);
        held.known(4);
        assert_eq!(held.give(), Some(5));
        assert_eq!((held.drain(), held.drain()), (1, 0));
        assert_eq!((held.give(), held.take()), (None, 5));
    }

    #[test]
    fn a_fence_answers_alone_only_while_nothing_new_was_signalled() {
        let p = Progress::default();
        assert_eq!(p.read(), None);
        p.publish(7, false, true);
        assert_eq!(p.read(), Some(7));
        p.disturb();
        assert_eq!(p.read(), None);
        // A pending value may repeat for a moment, then the driver decides.
        p.publish(7, true, false);
        std::thread::sleep(std::time::Duration::from_micros(50));
        assert_eq!(p.read(), None);
        // While lists still wait, it repeats for longer.
        p.publish(7, true, false);
        let checked = p.checked.load(Ordering::Relaxed);
        p.publish(7, true, true);
        assert!(p.checked.load(Ordering::Relaxed) >= checked + QUEUED - RECHECK);
        p.publish(8, false, false);
        assert_eq!(p.read(), Some(8));
    }
}
