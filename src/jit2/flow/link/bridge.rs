//! Switch tiers only after the previous ABI has published all guest state.
//! The native signal frame and floating-point environment belong to one
//! invocation at a time. No guest mapping or code cache is borrowed here.
use super::{AOT, Cpu, RING, SLOTS, TIER, Thread, place, slot};
use crate::jit2::flow::Flight;
use crate::native::Invocation;
use crate::vm::fast::jit;
use std::sync::atomic::Ordering;

impl Thread {
    pub(in crate::jit2::flow) fn resume(&mut self, sites: usize) -> Option<*mut ()> {
        // An IC installed since the last flight needs a polled tier-two
        // seed. Let the next normal entry grow the buffer in that case.
        if self.0.len() < SLOTS + sites {
            return None;
        }
        self.0[RING][0] = 0;
        Some(self.0.as_mut_ptr().cast())
    }

    pub(in crate::jit2::flow) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    // The polled entry of a region this thread may never have dispatched.
    pub(in crate::jit2::flow) fn seed(&mut self, ip: u64, pc: usize) {
        let at = slot(ip);
        place((&mut self.0[at..at + 2]).try_into().unwrap(), ip, pc);
    }

    pub(in crate::jit2::flow) fn baseline_exit(&mut self) -> bool {
        let steps = std::mem::take(&mut self.0[AOT][1]);
        if steps != 0 {
            crate::jit2::stats::fallback(steps);
        }
        std::mem::take(&mut self.0[TIER][1]) != 0
    }
}

/// # Safety
/// `state` is the buffer of a prepared thread, used by its owner only.
unsafe fn find(state: *const [u64; 2], ip: u64) -> Option<usize> {
    (0..2).find_map(|way| {
        let [tag, entry] = unsafe { *state.add(slot(ip) + way) };
        (tag == ip && entry != 0).then_some(entry as usize)
    })
}

pub(in crate::jit2::flow) fn ready(cpu: &Cpu) -> bool {
    cpu.remaining != 0
        && cpu.trap == 0
        && cpu.dirty == 0
        && cpu.jit.miss == 0
        && cpu.jit.sites == 0
        // Either tier of a 32-bit program finds its imports by itself.
        && (cpu.jit.calls == 0 && cpu.fast.kernel == 0 || cpu.fast.gates != 0)
        && cpu.interrupt.load(Ordering::Relaxed) == 0
}

impl Flight {
    /// Alternate between tiers while only this thread's registers change hands.
    /// Either side may run native imports: their state stays attached to Cpu.
    /// Anything which needs the VM (budget, trap, stop request, unbound import
    /// or a block with no translation) ends the flight at an exact guest PC.
    pub(in crate::jit2::flow) unsafe fn alternate(mut self) -> u64 {
        let table = unsafe { &*self.table };
        let state = self.state.cast::<[u64; 2]>();
        let mut baseline = self.baseline_ip.is_some();
        let mut steps = 0u64;
        // Two hot regions can displace each other from the shared table. The
        // cache stays authoritative, and putting the region back keeps its
        // next visits out of here.
        let optimized = |ip| unsafe {
            find(state, ip).or_else(|| {
                let pc = (*self.regions).get(&ip)?.code.pc(true);
                place(&mut *state.add(slot(ip)).cast(), ip, pc);
                Some(pc)
            })
        };
        let next = loop {
            let mut next;
            if baseline {
                let before = unsafe { (*self.cpu).steps };
                let invocation = Invocation::pinned(
                    self.pc,
                    self.cpu,
                    self.base,
                    table,
                    #[cfg(target_os = "macos")]
                    self.stores,
                    self.tid,
                );
                next = unsafe { invocation.run() };
                steps = steps.wrapping_add(unsafe { (*self.cpu).steps }.wrapping_sub(before));
            } else {
                next = unsafe { self.optimized() };
                if unsafe { (*state.add(RING))[0] } != 0 {
                    break next;
                }
            }
            let cpu = unsafe { &mut *self.cpu };
            let running = |cpu: &Cpu| {
                cpu.remaining != 0
                    && cpu.trap == 0
                    && cpu.dirty == 0
                    && cpu.interrupt.load(Ordering::Relaxed) == 0
            };
            if !running(cpu) {
                break next;
            }
            // The other tier has already tried. The baseline may have no link.
            if crate::wow::is_gate(next) {
                if !baseline {
                    break next;
                }
                let (stop, ip) = crate::wow::enter(cpu, next).split();
                if stop {
                    break ip;
                }
                next = ip;
            }
            // The baseline lost this call site when its continuation became
            // optimized code. The shared table still has the handler.
            if baseline && next >= crate::pe::IMPORTS {
                let (stop, ip) = jit::lane_import(cpu, next).split();
                if stop {
                    break ip;
                }
                next = ip;
            }
            if let Some(pc) = optimized(next) {
                self.pc = pc;
                baseline = false;
            } else if let Some(pc) = table.watched_entry(next) {
                if !baseline {
                    cpu.jit.cold[cpu.jit.crossings as usize & 7] = next;
                    cpu.jit.crossings += 1;
                }
                self.pc = pc;
                baseline = true;
            } else {
                break next;
            }
            // Any indirect call reached guest code. There is nothing to bind.
            cpu.jit.miss = 0;
        };
        unsafe {
            (*state.add(AOT))[1] = steps;
            (*state.add(TIER))[1] = u64::from(baseline);
        }
        next
    }

    // Only the owner of the pinned per-thread predictor and dispatch table
    // may run this loop. Never cache baseline pointers in tier-two storage.
    pub(in crate::jit2::flow) unsafe fn cross(mut self) -> u64 {
        let table = unsafe { &*self.table };
        let state = self.state.cast::<[u64; 2]>();
        let mut baseline = self.baseline_ip.is_some();
        // A stop request can arrive after prepare but before the worker runs.
        // Tier one normally polls at the end of its first block.
        if let Some(ip) = self.baseline_ip
            && !ready(unsafe { &*self.cpu })
        {
            return ip;
        }
        let mut steps = 0u64;
        let mut next;
        loop {
            if baseline {
                let before = unsafe { (*self.cpu).steps };
                let invocation = Invocation::pinned(
                    self.pc,
                    self.cpu,
                    self.base,
                    table,
                    #[cfg(target_os = "macos")]
                    self.stores,
                    self.tid,
                );
                next = unsafe { invocation.run() };
                steps = steps.wrapping_add(unsafe { (*self.cpu).steps }.wrapping_sub(before));
                if !ready(unsafe { &*self.cpu }) || crate::wow::is_gate(next) {
                    break;
                }
                // Unlike a site IC, this table always contains the polled
                // address. Check the full guest tag and reject empty slots.
                let Some(pc) = (unsafe { find(state, next) }) else {
                    break;
                };
                self.pc = pc;
            } else {
                next = unsafe { self.optimized() };
                if !ready(unsafe { &*self.cpu })
                    || unsafe { (*state.add(RING))[0] } != 0
                    || crate::wow::is_gate(next)
                {
                    break;
                }
                let Some(pc) = table.bridge_entry(next) else {
                    break;
                };
                self.pc = pc;
            }
            baseline = !baseline;
        }
        // Two unused words among the counts. Publish only
        // once, so interleaved invocations don't contend on global counters.
        unsafe {
            (*state.add(AOT))[1] = steps;
            (*state.add(TIER))[1] = u64::from(baseline);
        }
        next
    }
}
