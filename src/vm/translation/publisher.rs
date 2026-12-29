use super::*;
use crate::native::{Destinations, Pages};
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};

// The owning host is the only user of this allocation between pin and join.
// Pages and their non-atomic Rc state never migrate into the VM cache.
pub(in crate::vm) struct Publisher {
    destinations: Destinations,
    pages: Pages,
    live: Vec<Block>,
    joined: bool,
    generation: u64,
    tried: HashSet<u64>,
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    elapsed: std::time::Duration,
}

pub(in crate::vm) struct Source {
    worker: *mut Publisher,
    section: std::ops::Range<u64>,
    base: *const u8,
    permissions: *const u8,
    watch: *const AtomicU64,
    shift: u32,
    generation: u64,
    split: bool,
}

impl Source {
    pub(in crate::vm) fn pin(
        image: &Image,
        ip: u64,
        split: bool,
        generation: u64,
        destinations: &Destinations,
        worker: &mut Option<Box<Publisher>>,
    ) -> Option<Self> {
        let mut section = image.exec.iter().find(|r| r.contains(&ip))?.clone();
        section.end = section.end.min(image.jit_len() as u64);
        let code = image.code_watch();
        if code.changed_since(generation, 0..image.jit_len() as u64) {
            return None;
        }
        code.watch_next(image, ip, section.end);
        let (watch, shift) = code.import_watch();
        let worker = worker.get_or_insert_with(|| {
            Box::new(Publisher {
                destinations: destinations.clone(),
                pages: Pages::new(),
                live: Vec::new(),
                joined: false,
                generation,
                tried: HashSet::new(),
                #[cfg(any(target_os = "android", black_mac_vulkan))]
                elapsed: Default::default(),
            })
        });
        Some(Self {
            worker: std::ptr::from_mut(worker.as_mut()),
            section,
            base: image.jit_base(),
            permissions: image.mem.import_permissions(),
            watch,
            shift,
            generation,
            split,
        })
    }

    /// # Safety
    /// Only the running owner may call this. The scheduler must interrupt
    /// and join that host before changing mappings, disarming a watch or
    /// accessing the boxed publisher. The returned PC must not escape.
    pub(in crate::vm) unsafe fn lookup(&mut self, ip: u64) -> Option<usize> {
        if !self.section.contains(&ip) {
            return None;
        }
        let va = ip as usize;
        let readable = |addr: usize| {
            let page = addr >> self.shift;
            let armed = unsafe { (*self.watch.add(page >> 6)).load(Ordering::Acquire) };
            armed & (1 << (page & 63)) != 0 && unsafe { *self.permissions.add(addr >> 12) } > 1
        };
        if !readable(va) {
            return None;
        }
        // A 1024-byte fetch spans at most two guest pages. Validate both
        // the host watch and the guest permissions before crossing either.
        let mut n = (self.section.end - ip).min(1024) as usize;
        let available = 4096 - (va & 4095);
        if n > available && !readable(va + available) {
            n = available;
        }
        let bytes = unsafe { std::slice::from_raw_parts(self.base.add(va), n) };
        unsafe { &mut *self.worker }.compile(ip, self.generation, self.split, bytes)
    }
}

impl Publisher {
    fn compile(&mut self, ip: u64, generation: u64, split: bool, bytes: &[u8]) -> Option<usize> {
        // Retire registrations outside world, only after the preceding join.
        if self.joined {
            self.live.clear();
            self.joined = false;
        }
        if self.generation != generation {
            self.tried.clear();
            self.generation = generation;
        }
        // A second visit must reach the promotion policy, even across flights.
        if self.tried.len() >= 65536 || !self.tried.insert(ip) {
            return None;
        }
        let entry = self.destinations.claim(ip, generation, split, bytes)?;
        #[cfg(any(target_os = "android", black_mac_vulkan))]
        let started = std::time::Instant::now();
        let batch = entry.compile().as_ref().ok()?;
        let block = batch.publish_one(&mut self.pages).ok()?;
        #[cfg(any(target_os = "android", black_mac_vulkan))]
        {
            self.elapsed += started.elapsed();
        }
        let pc = block.code.address();
        self.live.push(block);
        Some(pc)
    }

    pub(in crate::vm) fn finish(&mut self, vm: &mut Vm<'_>) {
        if self.joined || self.live.is_empty() {
            return;
        }
        self.joined = true;
        vm.compiled += self.live.len() as u64;
        vm.pages.mappings += std::mem::take(&mut self.pages.mappings);
        #[cfg(any(target_os = "android", black_mac_vulkan))]
        {
            let elapsed = std::mem::take(&mut self.elapsed);
            if let Some(load) = &mut vm.sys.load {
                load.frame11.translate(elapsed);
                load.frame12.translate(elapsed);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::vm;

    fn source(v: &Vm<'_>, bank: &Destinations, worker: &mut Option<Box<Publisher>>) -> Source {
        Source::pin(
            &v.image,
            v.image.entry,
            false,
            v.table.generation,
            bank,
            worker,
        )
        .unwrap()
    }

    #[test]
    fn two_owners_execute_private_entries_and_preserve_the_promotion_budget() {
        // jmp rax; inc rdx; jmp back
        let mut v = vm(&[0xff, 0xe0, 0x48, 0xff, 0xc2, 0xeb, 0xfb]);
        let ip = v.image.entry;
        let target = ip + 2;
        let bank = Destinations::enabled();
        let block = arm::compile(ip, v.image.code(ip).unwrap(), false, None)
            .unwrap()
            .publish_one(&mut v.pages)
            .unwrap();
        assert!(v.table.track(&v.image, ip..target));
        v.table.publish(block.code.link(ip));
        let mut workers = [None, None];
        let mut pcs = Vec::new();
        for worker in &mut workers {
            let mut source = source(&v, &bank, worker);
            let mut cpu = Cpu {
                remaining: 1000,
                ..Default::default()
            };
            cpu.gpr[0] = target;
            let call = v.table.prepare(ip, &mut cpu, &mut v.image);
            assert_eq!(unsafe { call.run_with(|ip| source.lookup(ip)) }, target);
            assert_eq!((cpu.gpr[2], cpu.remaining, cpu.steps), (64, 935, 129));
            assert!(v.table.watched_entry(target).is_none());
            let publisher = worker.as_mut().unwrap();
            pcs.push(publisher.live[0].code.address());
            publisher.finish(&mut v);
        }
        assert_ne!(pcs[0], pcs[1]);
        let mut next = source(&v, &bank, &mut workers[0]);
        assert_eq!(unsafe { next.lookup(target) }, None);
        assert_eq!(v.compiled, 2);
        assert!(v.cache.is_empty());
    }

    #[test]
    fn private_slice_returns_to_watched_code_without_crossing_real_budget() {
        // jmp rax; inc edx; cmp edx,64; jne -7; inc ecx; jmp rbx
        let mut v = vm(&[
            0xff, 0xe0, 0xff, 0xc2, 0x83, 0xfa, 64, 0x75, 0xf9, 0xff, 0xc1, 0xff, 0xe3,
        ]);
        let ip = v.image.entry;
        let bank = Destinations::enabled();
        let mut pinned = Vec::new();
        assert!(v.table.track(&v.image, ip..ip + 13));
        for addr in [ip, ip + 9] {
            let b = arm::compile(addr, v.image.code(addr).unwrap(), false, None)
                .unwrap()
                .publish_one(&mut v.pages)
                .unwrap();
            v.table.publish(b.code.link(addr));
            pinned.push(b);
        }
        for budget in [65, 66, 1000] {
            let mut worker = None;
            let mut s = source(&v, &bank, &mut worker);
            let mut cpu = Cpu {
                remaining: budget,
                ..Default::default()
            };
            cpu.gpr[0] = ip + 2;
            cpu.gpr[3] = crate::pe::RETURN;
            let call = v.table.prepare(ip, &mut cpu, &mut v.image);
            let next = unsafe { call.run_with(|ip| s.lookup(ip)) };
            assert_eq!(cpu.gpr[2], 64);
            assert_eq!(cpu.gpr[1], u64::from(budget > 65));
            assert_eq!(cpu.remaining, budget.saturating_sub(66));
            assert_eq!(
                next,
                if budget == 65 {
                    ip + 9
                } else {
                    crate::pe::RETURN
                }
            );
            assert!(v.table.watched_entry(ip + 2).is_none());
        }
    }

    #[test]
    fn rewritten_page_requires_current_watch_and_epoch_even_after_rearming() {
        let mut v = vm(&[0xb8, 7, 0, 0, 0, 0xc3]);
        let ip = v.image.entry;
        let mut worker = None;
        let bank = Destinations::enabled();
        assert_eq!(unsafe { source(&v, &bank, &mut worker).lookup(ip) }, None);
        assert!(v.table.track(&v.image, ip..ip + 6));
        let old = v.table.generation;
        let mut first = source(&v, &bank, &mut worker);
        assert!(unsafe { first.lookup(ip) }.is_some());
        let end = first.section.end;
        assert_eq!(unsafe { first.lookup(end) }, None);
        assert_eq!(unsafe { first.lookup(u64::MAX) }, None);
        worker.as_mut().unwrap().finish(&mut v);
        v.invalidate_code(ip..ip + 1);
        v.image.put64(ip, 0xc30000002ab8).unwrap();
        assert_eq!(unsafe { source(&v, &bank, &mut worker).lookup(ip) }, None);
        assert!(v.table.track(&v.image, ip..ip + 6));
        assert!(Source::pin(&v.image, ip, false, old, &bank, &mut worker).is_none());
        assert!(unsafe { source(&v, &bank, &mut worker).lookup(ip) }.is_some());
        let code = &worker.as_ref().unwrap().live[0].code;
        v.cpu.remaining = 1;
        v.cpu.gpr[4] = v.image.stack;
        code.run(&mut v.cpu, &mut v.image, &v.table);
        assert_eq!(v.cpu.gpr[0], 42);
    }

    #[test]
    fn crossing_instruction_requires_a_readable_watched_second_page() {
        let mut v = vm(&[0xc3]);
        let next = v.image.base + 2 * crate::pe::arena::page_size() as u64;
        let ip = next - 1;
        v.image.put64(ip, 0xc30000002ab8).unwrap();
        v.image.exec.push(ip..ip + 6);
        assert!(v.table.track(&v.image, ip..next));
        let bank = Destinations::enabled();
        let mut worker = None;
        let pin = |v: &Vm<'_>, w: &mut _| {
            Source::pin(&v.image, ip, false, v.table.generation, &bank, w).unwrap()
        };
        assert!(unsafe { pin(&v, &mut worker).lookup(ip) }.is_none());
        assert!(!v.image.code_watch().protected(next));
        v.image
            .protect_pages(next, next + crate::pe::arena::page_size() as u64, 0x20);
        let mut owner = None;
        assert!(unsafe { pin(&v, &mut owner).lookup(ip) }.is_some());
        assert!(v.image.code_watch().protected(next));
    }

    #[test]
    fn cold_fault_reports_exact_guest_pc_and_completed_prefix() {
        let mut v = vm(&[0xeb, 0, 0x90, 0x48, 0x8b, 0x06, 0xc3]);
        let ip = v.image.entry;
        let block = arm::compile(ip, v.image.code(ip).unwrap(), false, None)
            .unwrap()
            .publish_one(&mut v.pages)
            .unwrap();
        assert!(v.table.track(&v.image, ip..ip + 2));
        v.table.publish(block.code.link(ip));
        let mut worker = None;
        let mut source = source(&v, &Destinations::enabled(), &mut worker);
        v.cpu.remaining = 100;
        let call = v.table.prepare(ip, &mut v.cpu, &mut v.image);
        assert_eq!(unsafe { call.run_with(|ip| source.lookup(ip)) }, ip + 3);
        assert_eq!(
            (v.cpu.trap, v.cpu.completed, v.cpu.remaining, v.cpu.steps),
            (1, 1, 99, 1)
        );
        worker.as_mut().unwrap().finish(&mut v);
    }
}
