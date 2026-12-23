//! Share detached compiler output within one VM. Executable pages, fault
//! registrations and Dispatch links never enter the concurrent table.
use super::Invocation;
use crate::{arm, pe::Result};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, atomic::Ordering};

pub(crate) fn shared_blocks() -> bool {
    static ENABLED: LazyLock<bool> =
        LazyLock::new(|| std::env::var_os("BLACK_SHARED_BLOCKS").is_none_or(|v| v != "0"));
    *ENABLED
}

const SLOTS: usize = 4096;
const COLD_BUDGET: u64 = 64;
#[derive(Default)]
struct Slot {
    first: OnceLock<Arc<Emission>>,
    replacement: Mutex<Option<Arc<Emission>>>,
}

#[derive(Clone)]
pub(crate) struct Destinations(Option<Arc<[Slot]>>);

impl Default for Destinations {
    fn default() -> Self {
        if shared_blocks() {
            Self::enabled()
        } else {
            Self(None)
        }
    }
}

fn index(ip: u64) -> usize {
    (ip.wrapping_mul(0x9e3779b97f4a7c15) >> (64 - SLOTS.ilog2())) as usize
}

pub(crate) struct Emission {
    ip: u64,
    generation: u64,
    split: bool,
    bytes: Box<[u8]>,
    result: OnceLock<Result<arm::Batch>>,
}

impl Destinations {
    pub(crate) fn enabled() -> Self {
        Self(Some((0..SLOTS).map(|_| Slot::default()).collect()))
    }

    // A detached job can only fill its own reservation. A rearmed page
    // receives a distinct ticket even if every byte is identical.
    pub(crate) fn claim(
        &self,
        ip: u64,
        generation: u64,
        split: bool,
        bytes: &[u8],
    ) -> Option<Arc<Emission>> {
        let slot = &self.0.as_ref()?[index(ip)];
        let matches = |entry: &Arc<Emission>| {
            entry.ip == ip
                && entry.generation == generation
                && entry.split == split
                && *entry.bytes == *bytes
        };
        // The first reservation is immutable. Reading it never acquires
        // a lock or waits for a compiler, even while the result is pending.
        if let Some(entry) = slot.first.get().filter(|e| matches(e)) {
            return Some(entry.clone());
        }
        let reserve = || {
            Arc::new(Emission {
                ip,
                generation,
                split,
                bytes: bytes.into(),
                result: OnceLock::new(),
            })
        };
        // Only a writer or a collision needs this bucket. Keep at most
        // one replacement. Contention costs a private translation instead
        // of waiting with world held. No compiler runs under this lock.
        let Ok(mut other) = slot.replacement.try_lock() else {
            return Some(reserve());
        };
        let first = slot.first.get_or_init(reserve);
        if matches(first) {
            return Some(first.clone());
        }
        if let Some(entry) = other.as_ref().filter(|e| matches(e)) {
            return Some(entry.clone());
        }
        let entry = reserve();
        let old = other.replace(entry.clone());
        drop(other);
        drop(old);
        Some(entry)
    }
}

impl Emission {
    // Called outside world. No per-slot guard survives decoding or publication.
    pub(crate) fn compile(&self) -> &Result<arm::Batch> {
        self.result.get_or_init(|| {
            crate::tso::with_mode(crate::tso::for_threads(true), || {
                arm::compile(self.ip, &self.bytes, self.split, None)
            })
        })
    }

    pub(crate) fn compiled(&self) -> Result<&arm::Batch> {
        self.result
            .get()
            .expect("unfinished emission")
            .as_ref()
            .map_err(Clone::clone)
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

impl Invocation {
    /// # Safety
    /// Same pins as run(). The callback supplies a watched N1 entry for
    /// exactly this guest PC, private to this flight and live through join.
    pub(crate) unsafe fn run_with(mut self, mut miss: impl FnMut(u64) -> Option<usize>) -> u64 {
        let mut reserved = 0;
        let exit = loop {
            let control = unsafe { (*self.cpu).mxcsr } & 0xe040;
            let next = unsafe { Self { ..self }.run() };
            let cpu = unsafe { &*self.cpu };
            if cpu.trap != 0
                || cpu.dirty != 0
                || cpu.jit.miss != 0
                // Completed N1 imports remain accounted in the current
                // flight. Only a pending miss needs dispatcher training.
                || cpu.mxcsr & 0xe040 != control
                || cpu.interrupt.load(Ordering::Acquire) != 0
                || next >= crate::pe::IMPORTS
            {
                break next;
            }
            if let Some(entry) = unsafe { &*self.table }.watched_entry(next) {
                // The temporary slice can end in code already linked by this
                // owner. Resume only a watched target with the *original*
                // balance. Never extend a guest budget or a private loop.
                if cpu.remaining != 0 || reserved == 0 {
                    break next;
                }
                unsafe { (*self.cpu).remaining = std::mem::take(&mut reserved) };
                self.entry = entry;
                continue;
            }
            if cpu.remaining == 0 {
                break next;
            }
            let Some(entry) = miss(next) else {
                break next;
            };
            if entry == 0 || cpu.interrupt.load(Ordering::Acquire) != 0 {
                break next;
            }
            // Even an unlinked entry can jump back into a native loop.
            // Bound the entire trial and preserve the scheduler's budget.
            if cpu.remaining > COLD_BUDGET {
                reserved = cpu.remaining - COLD_BUDGET;
                unsafe { (*self.cpu).remaining = COLD_BUDGET };
            }
            self.entry = entry;
        };
        unsafe { (*self.cpu).remaining += reserved };
        exit
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{Cpu, Dispatch};

    #[test]
    fn primary_hit_never_takes_the_collision_lock_or_waits_for_emission() {
        let table = Destinations::enabled();
        let ip = 0x140001000;
        let bytes = &[0xc3];
        let first = table.claim(ip, 3, false, bytes).unwrap();
        let slot = &table.0.as_ref().unwrap()[index(ip)];
        let _busy = slot.replacement.lock().unwrap();
        let hit = table.claim(ip, 3, false, bytes).unwrap();
        assert!(Arc::ptr_eq(&first, &hit));
        assert!(hit.result.get().is_none());
        let changed = table.claim(ip, 4, false, bytes).unwrap();
        assert!(!Arc::ptr_eq(&first, &changed));
    }

    #[test]
    fn late_compile_cannot_replace_a_new_epoch_or_different_snapshot() {
        let table = Destinations::enabled();
        let ip = 0x140001000;
        let bytes = &[0xb8, 42, 0, 0, 0, 0xc3];
        let primary = table.claim(ip, 8, false, bytes).unwrap();
        let old = table.claim(ip, 9, false, &[0x0f, 0x0b]).unwrap();
        let current = table.claim(ip, 10, false, bytes).unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| assert!(old.compile().is_err()));
            for _ in 0..4 {
                scope.spawn(|| {
                    let hit = table.claim(ip, 8, false, bytes).unwrap();
                    let batch = hit.compile().as_ref().unwrap();
                    assert!(std::ptr::eq(batch, primary.compiled().unwrap()));
                });
            }
        });
        assert!(Arc::ptr_eq(
            &current,
            &table.claim(ip, 10, false, bytes).unwrap()
        ));
        let split = table.claim(ip, 10, true, bytes).unwrap();
        let changed = table.claim(ip, 10, true, &[0xc3]).unwrap();
        let rearmed = table.claim(ip, 11, true, &[0xc3]).unwrap();
        assert!(!Arc::ptr_eq(&current, &split));
        assert!(!Arc::ptr_eq(&split, &changed));
        assert!(!Arc::ptr_eq(&changed, &rearmed));
    }

    #[test]
    fn only_clean_misses_can_resume_and_interrupt_wins_over_compilation() {
        let mut vm = crate::tests::vm(&[0xff, 0xe0]); // jmp rax
        let ip = vm.image.entry;
        let block = arm::compile(ip, &[0xff, 0xe0], false, None)
            .unwrap()
            .publish_one(&mut vm.pages)
            .unwrap();
        let mut table = Dispatch::new();
        table.publish(block.code.link(ip));
        for case in 0..9 {
            let mut cpu = Cpu {
                remaining: 10,
                ..Default::default()
            };
            cpu.gpr[0] = ip + 2;
            match case {
                0 => cpu.remaining = 1,
                1 => cpu.trap = 1,
                2 => cpu.dirty = 1,
                3 => cpu.interrupt.store(1, Ordering::Release),
                4 => cpu.jit.miss = 1,
                5 => cpu.jit.calls = 1,
                6 => cpu.gpr[0] = crate::pe::RETURN,
                7 => cpu.gpr[0] = ip,
                _ => {}
            }
            let call = table.prepare(ip, &mut cpu, &mut vm.image);
            let interrupt = call.interrupt();
            let next = unsafe {
                call.run_with(|_| {
                    assert!(matches!(case, 5 | 8));
                    (*interrupt).store(1, Ordering::Release);
                    Some(block.code.address())
                })
            };
            assert_eq!(next, cpu.gpr[0]);
            if matches!(case, 5 | 8) {
                assert_eq!((cpu.steps, cpu.remaining), (1, 9));
                assert_eq!(cpu.interrupt.load(Ordering::Acquire), 1);
            }
        }
    }
}
