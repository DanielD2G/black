use super::*;
use std::sync::atomic::{
    AtomicU64,
    Ordering::{Acquire, Relaxed, Release},
};

// A short read-modify-write protected by one critical section. The first
// complete iteration has already taken the regular acquire/release handlers.
// Preserve both atomic transitions on every trip, even with only one thread.
#[derive(PartialEq)]
pub(super) struct Section {
    enter: usize,
    leave: usize,
    lock: usize,
    acquire: u64,
    op: M,
    base: usize,
    disp: u64,
    width: usize,
    source: usize,
    increments: bool,
}

fn fixed(r: R, counter: usize) -> Option<usize> {
    (r.is_gpr64() && !matches!(r, R::RCX | R::RAX) && r.number() != counter).then(|| r.number())
}

impl Section {
    pub(super) fn parse(
        body: &[Instruction],
        counter: usize,
        bound: usize,
        handler: Handler,
        sites: &[super::super::jit::Site],
    ) -> Option<Self> {
        let [arg, enter, update, again, leave] = body else {
            return None;
        };
        if matches!(counter, 0 | 1)
            || matches!(bound, 0 | 1)
            || !std::ptr::fn_addr_eq(
                super::super::kernel::resolve("kernel32.dll!LeaveCriticalSection")?,
                handler,
            )
            || [arg, again]
                .iter()
                .any(|i| i.mnemonic() != M::Mov || i.op0_register() != R::RCX)
            || arg.op1_register() != again.op1_register()
            || enter.mnemonic() != M::Call
            || !matches!(
                update.mnemonic(),
                M::Add | M::Sub | M::Xor | M::And | M::Or | M::Mov
            )
            || update.op0_kind() != Op::Memory
            || update.memory_index() != R::None
            || !(update.op1_register().is_gpr32() || update.op1_register().is_gpr64())
        {
            return None;
        }
        let source = update.op1_register().number();
        if matches!(source, 0 | 1) {
            return None;
        }
        let ret = enter.next_ip();
        let site = sites.get(super::super::jit::Site::index(ret))?;
        if site.ret != ret
            || !std::ptr::fn_addr_eq(
                site.handler?,
                super::super::kernel::resolve("kernel32.dll!EnterCriticalSection")?,
            )
        {
            return None;
        }
        Some(Self {
            enter: fixed(enter.op0_register(), counter)?,
            leave: fixed(leave.op0_register(), counter)?,
            lock: fixed(arg.op1_register(), counter)?,
            acquire: site.target,
            op: update.mnemonic(),
            base: fixed(update.memory_base(), counter)?,
            disp: update.memory_displacement64(),
            width: update.memory_size().size(),
            source,
            increments: source == counter,
        })
    }

    pub(super) fn execute(&self, cpu: &Cpu, first: u32, n: u32, target: u64) -> Option<()> {
        if cpu.gpr[self.enter] != self.acquire
            || cpu.gpr[self.leave] != target
            || cpu.gpr[self.lock] != cpu.gpr[1]
            || cpu.gpr[0] != 1
        {
            return None;
        }
        // Only the main image is eligible. Address comparisons below then
        // suffice to rule out aliasing with the call frame and lock words.
        let addr = cpu.gpr[self.base].wrapping_add(self.disp);
        let lock = cpu.gpr[1];
        let frame = cpu.gpr[4].checked_sub(8)?;
        let main = |a: u64| (cpu.fast.main_start..cpu.fast.main_end).contains(&a);
        if !main(addr)
            || !main(lock)
            || !main(frame)
            || addr.abs_diff(frame) < 8
            || lock.abs_diff(frame) < 24
            || (addr < lock + 24 && lock < addr + self.width as u64)
            || !lock.is_multiple_of(8)
        {
            return None;
        }
        let ptr = cpu.fast.write(addr, self.width)?;
        let p = cpu.fast.write(lock, 24)?.cast::<u64>();
        if !p.is_aligned() {
            return None;
        }
        let tid = cpu.fast.tid as u64;
        let (counts, owner) =
            unsafe { (AtomicU64::from_ptr(p.add(1)), AtomicU64::from_ptr(p.add(2))) };
        if counts.load(Relaxed) != u32::MAX as u64 || owner.load(Relaxed) != 0 || tid == 0 {
            return None;
        }
        let value = cpu.gpr[self.source];
        macro_rules! alter {
            ($ty:ty) => {{
                let out = ptr.cast::<$ty>();
                for i in first..first + n {
                    // No other guest can acquire the lock in a solo flight.
                    owner.compare_exchange(0, tid, Acquire, Relaxed).ok()?;
                    counts.store(1 << 32, Relaxed);
                    let a = unsafe { out.read_unaligned() };
                    let b = if self.increments {
                        i as $ty
                    } else {
                        value as $ty
                    };
                    let c = match self.op {
                        M::Add => a.wrapping_add(b),
                        M::Sub => a.wrapping_sub(b),
                        M::And => a & b,
                        M::Or => a | b,
                        M::Xor => a ^ b,
                        _ => b,
                    };
                    unsafe { out.write_unaligned(c) };
                    counts.store(u32::MAX as u64, Relaxed);
                    owner.store(0, Release);
                }
            }};
        }
        match self.width {
            4 => alter!(u32),
            8 => alter!(u64),
            _ => return None,
        }
        Some(())
    }
}
