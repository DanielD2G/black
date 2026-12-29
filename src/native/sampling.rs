//! Take profiling samples on the owning pthread. A sample is not a VM
//! boundary. Only resume through links already checked for this invocation.
use super::*;
use crate::vm::fast::{counted, jit::Site};

impl Invocation {
    /// Same pinning and ownership requirements as run. `first` is a
    /// profiling interval inside the real dispatch budget.
    pub(crate) unsafe fn sample(self, first: u64, interval: impl FnMut() -> u64) -> u64 {
        unsafe { self.sample_by(first, interval, |call| call.run()) }
    }

    /// A cold transfer stays inside the current sample quota. A private PC
    /// may be executed here, but never becomes a persistent profiling link.
    pub(crate) unsafe fn sample_with(
        self,
        first: u64,
        interval: impl FnMut() -> u64,
        mut miss: impl FnMut(u64) -> Option<usize>,
    ) -> u64 {
        unsafe { self.sample_by(first, interval, |call| call.run_with(&mut miss)) }
    }

    unsafe fn sample_by(
        mut self,
        first: u64,
        mut interval: impl FnMut() -> u64,
        mut invoke: impl FnMut(Self) -> u64,
    ) -> u64 {
        let mut until = first;
        loop {
            let left = unsafe { (*self.cpu).remaining };
            let quota = left.min(until);
            unsafe { (*self.cpu).remaining = quota };
            let next = invoke(Self { ..self });
            let cpu = unsafe { &mut *self.cpu };
            cpu.remaining += left - quota;
            if left < until || cpu.remaining != left - quota {
                return next;
            }
            cpu.sampled.push(next);
            if cpu.remaining == 0
                || cpu.trap != 0
                || cpu.dirty != 0
                || cpu.interrupt.load(Ordering::Relaxed) != 0
            {
                return next;
            }
            until = interval();
            self.target = next;
            let table = unsafe { &*self.table };
            if let Some(link) = [Dispatch::index(next), Dispatch::secondary(next)]
                .into_iter()
                .map(|i| table.links[i])
                .find(|link| link.target() == Some(next))
            {
                self.entry = link.ptr;
            } else if let Some(entry) = table.victim_entry(next) {
                self.entry = entry;
            } else {
                // The budget check precedes an indirect CALL's import
                // lookup. Its arguments and return address are already
                // committed. Match both tags exactly like the trampoline.
                let Some(site) = sampled_import(cpu, next) else {
                    return next;
                };
                if counted(cpu, next, site.handler.unwrap()) != 0 {
                    return next;
                }
                cpu.gpr[4] = cpu.gpr[4].wrapping_add(8);
                cpu.jit.calls += 1;
                cpu.remaining -= 1;
                until -= 1;
                if until == 0 {
                    cpu.sampled.push(site.ret);
                    until = interval();
                }
                if cpu.remaining == 0
                    || cpu.dirty != 0
                    || cpu.interrupt.load(Ordering::Relaxed) != 0
                {
                    return site.ret;
                }
                self.entry = site.next;
            }
        }
    }
}

fn sampled_import(cpu: &Cpu, next: u64) -> Option<Site> {
    if cpu.jit.sites == 0 || cpu.jit.counter == 0 || next < crate::pe::IMPORTS {
        return None;
    }
    let address = cpu.fast.read(cpu.gpr[4], 8)?;
    let ret = unsafe { address.cast::<u64>().read_unaligned() };
    // Cache::enter pinned this worker's fixed-size array for the flight.
    let index = Site::index(ret);
    let ptr = cpu.jit.sites as *const Site;
    let mut site = unsafe { *ptr.add(index) };
    if (site.ret != ret || site.target != next) && *crate::vm::fast::options::SITE_PAIRS {
        site = unsafe { *ptr.add(index + crate::vm::fast::jit::SLOTS) };
    }
    (site.ret == ret && site.target == next && site.handler.is_some() && site.next != 0)
        .then_some(site)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_resumes_only_validated_links_and_accounts_remaining_budget() {
        let mut vm = crate::tests::vm(&[0x48, 0xff, 0xc0, 0xeb, 0xfb]);
        let ip = vm.image.entry;
        let mut table = Dispatch::new();
        let mut pages = Pages::new();
        let code = crate::arm::translate(
            ip,
            vm.image.code(ip).unwrap(),
            false,
            &mut pages,
            &mut table,
            &Default::default(),
        )
        .unwrap()
        .next()
        .unwrap()
        .1
        .code;
        let run = |vm: &mut crate::vm::Vm<'_>, table: &Dispatch| {
            let mut cpu = Cpu {
                remaining: 503,
                ..Cpu::default()
            };
            let call = code.prepare(&mut cpu, &mut vm.image, table);
            assert_eq!(unsafe { call.sample(3, || 11) }, ip);
            cpu
        };
        table.publish(code.link(ip));
        let cpu = run(&mut vm, &table);
        assert_eq!((cpu.gpr[0], cpu.remaining, cpu.steps), (503, 0, 1006));
        assert_eq!(cpu.sampled, vec![ip; 46]);
        table.unlink(ip);
        let cpu = run(&mut vm, &table);
        assert_eq!((cpu.gpr[0], cpu.remaining, cpu.steps), (3, 500, 6));
        assert_eq!(cpu.sampled, vec![ip]);
    }
}
