//! Counted critical updates with an optional equality side exit. Both
//! imports and the protected operation remain observable on every trip.
use super::*;
use crate::win::sync::atomic;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

pub(super) struct Update {
    enter: usize,
    leave: usize,
    acquire: u64,
    lock: u64,
    dst: u64,
    operand: u32,
    operation: M,
    exit: Option<u32>,
}

fn comparison(ins: &Instruction, counter: R) -> Option<u32> {
    if ins.mnemonic() != M::Cmp || ins.op0_register() != counter {
        return None;
    }
    Some(ins.try_immediate(1).ok()? as u32)
}

pub(super) fn decode(
    image: &Image,
    ret: u64,
    target: u64,
    next: usize,
    sites: &[super::super::jit::Site],
) -> Option<Plan> {
    let mut tail = Decoder::with_ip(64, image.code(ret).ok()?, ret, DecoderOptions::NONE);
    let cmp = tail.decode();
    let counter = cmp.op0_register();
    let bound = comparison(&cmp, counter)?;
    let branch = tail.decode();
    let start = branch.near_branch_target();
    let page = crate::pe::arena::page_size() as u64;
    if !counter.is_gpr32()
        || matches!(counter, R::EAX | R::ECX | R::ESP)
        || branch.mnemonic() != M::Jne
        || start >= ret
        || ret - start > 192
        || start / page != (branch.next_ip() - 1) / page
    {
        return None;
    }
    let bytes = image.code(start).ok()?.get(..(ret - start) as usize)?;
    let body: Vec<_> = Decoder::with_ip(64, bytes, start, DecoderOptions::NONE)
        .into_iter()
        .collect();
    if body.iter().any(|i| {
        i.has_lock_prefix()
            || i.segment_prefix() != R::None
            || i.has_rep_prefix()
            || i.has_repne_prefix()
            || i.is_invalid()
    }) {
        return None;
    }
    let (exit, ops) = match body.as_slice() {
        [test, jump, rest @ ..] if jump.mnemonic() == M::Je => {
            (Some(comparison(test, counter)?), rest)
        }
        other => (None, other),
    };
    let [step, arg, enter, update, again, leave] = ops else {
        return None;
    };
    if step.op0_register() != counter
        || !(step.mnemonic() == M::Inc
            || step.mnemonic() == M::Add && step.try_immediate(1).ok()? == 1)
        || [arg, again].iter().any(|i| {
            i.mnemonic() != M::Lea || i.op0_register() != R::RCX || i.memory_base() != R::RIP
        })
        || arg.ip_rel_memory_address() != again.ip_rel_memory_address()
        || [enter, leave].iter().any(|i| {
            i.mnemonic() != M::Call
                || !i.op0_register().is_gpr64()
                || matches!(i.op0_register(), R::RSP | R::RAX | R::RCX)
                || i.op0_register().number() == counter.number()
        })
        || !matches!(update.mnemonic(), M::Add | M::Sub | M::Xor | M::And | M::Or)
        || update.op0_kind() != Op::Memory
        || update.memory_base() != R::RIP
        || update.memory_size().size() != 4
    {
        return None;
    }
    let entry = sites.get(super::super::jit::Site::index(enter.next_ip()))?;
    if entry.ret != enter.next_ip()
        || !std::ptr::fn_addr_eq(
            entry.handler?,
            super::super::kernel::resolve("kernel32.dll!EnterCriticalSection")?,
        )
    {
        return None;
    }
    Some(Plan {
        next,
        counter: counter.number(),
        bound: bound as usize,
        instructions: body.len() as u64 + 2,
        target,
        op: OpLoop::Counted(Update {
            enter: enter.op0_register().number(),
            leave: leave.op0_register().number(),
            acquire: entry.target,
            lock: arg.ip_rel_memory_address(),
            dst: update.ip_rel_memory_address(),
            operation: update.mnemonic(),
            operand: update.try_immediate(1).ok()? as u32,
            exit,
        }),
    })
}

impl Update {
    pub(super) fn run(&self, cpu: &mut Cpu, plan: &Plan, budget: u64) -> Option<Charge> {
        if cpu.concurrent == 0
            || cpu.gpr[0] != 1
            || cpu.gpr[1] != self.lock
            || cpu.gpr[self.enter] != self.acquire
            || cpu.gpr[self.leave] != plan.target
            || cpu.fast.tid == 0
            || !self.lock.is_multiple_of(8)
        {
            return None;
        }
        let i = cpu.gpr[plan.counter] as u32;
        let mut trips = (plan.bound as u32).checked_sub(i)?;
        if let Some(exit) = self.exit
            && exit >= i
        {
            trips = trips.min(exit - i);
        }
        let blocks = 5 + u64::from(self.exit.is_some());
        trips = trips.min((budget.saturating_sub(1) / blocks).min(65536) as u32);
        let frame = cpu.gpr[4].checked_sub(8)?;
        let main = cpu.fast.main_start..cpu.fast.main_end;
        if trips == 0
            || !main.contains(&self.dst)
            || !main.contains(&self.lock)
            || cpu.fast.write(frame, 8).is_none()
            || frame.abs_diff(self.dst) < 8
            || frame.abs_diff(self.lock) < 40
            || (self.dst < self.lock + 40 && self.lock < self.dst + 4)
        {
            return None;
        }
        let p = cpu.fast.write(self.lock, 24)?.cast::<u64>();
        let dst = cpu.fast.write(self.dst, 4)?.cast::<u32>();
        if !p.is_aligned() || !dst.is_aligned() {
            return None;
        }
        let (counts, owner) =
            unsafe { (AtomicU64::from_ptr(p.add(1)), AtomicU64::from_ptr(p.add(2))) };
        let tid = u64::from(cpu.fast.tid);
        let mut done = 0;
        while done < trips && cpu.interrupt.load(Relaxed) == 0 {
            // Retry a busy acquisition with exactly the same adaptive
            // spin/park policy as EnterCriticalSection. Interruption
            // leaves the next iteration entirely unexecuted.
            if !atomic::claim(counts, owner, tid)
                && (owner.load(Relaxed) == tid
                    || !super::super::kernel::wait_section(cpu, self.lock, counts, owner))
            {
                break;
            }
            let value = unsafe { dst.read() };
            let operand = self.operand;
            let value = match self.operation {
                M::Add => value.wrapping_add(operand),
                M::Sub => value.wrapping_sub(operand),
                M::Xor => value ^ operand,
                M::And => value & operand,
                _ => value | operand,
            };
            unsafe { dst.write(value) };
            atomic::release_once(counts, owner);
            super::super::kernel::notify_section(cpu, self.lock);
            done += 1;
        }
        if done == 0 {
            return None;
        }
        // The next instruction is the original CMP, which overwrites all
        // arithmetic flags. Leave its budget and its side exit untouched.
        cpu.gpr[plan.counter] = u64::from(i + done);
        let done = u64::from(done);
        if cpu.jit.counter != 0 {
            super::super::graphics::count_many(cpu, self.acquire, done);
            super::super::graphics::count_many(cpu, plan.target, done);
            cpu.fast.section_runs += 1;
            cpu.fast.section_updates += done;
        }
        cpu.jit.calls += 2 * done;
        cpu.jit.fused = true;
        Some(Charge {
            blocks: done * blocks,
            steps: done * plan.instructions,
        })
    }
}

#[test]
fn guarded_update_obeys_budget_interrupt_and_dispatch_side_exit() {
    use super::super::{
        Threads,
        jit::{SLOTS, Site},
        kernel,
    };
    use crate::pe::IMPORTS;
    let mut code = [
        0x83, 0xfb, 3, 0x74, 0x21, // cmp ebx,3; je exit
        0x83, 0xc3, 1, // add ebx,1
        0x48, 0x8d, 0x0d, 0, 0, 0, 0, 0xff, 0xd7, // lea rcx,lock; call rdi
        0x83, 0x05, 0, 0, 0, 0, 2, // add dword [rip+disp],2
        0x48, 0x8d, 0x0d, 0, 0, 0, 0, 0xff, 0xd6, // lea rcx,lock; call rsi
        0x83, 0xfb, 9, 0x75, 0xda, 0xc3, // cmp ebx,9; jne; ret
    ];
    let base = crate::tests::vm(&code);
    let lock = base.image.stack - 256;
    let dst = lock + 64;
    let ip = base.image.entry;
    for (at, end, addr) in [(11, 15, lock), (19, 24, dst), (27, 31, lock)] {
        code[at..at + 4].copy_from_slice(&((addr - (ip + end)) as i32).to_le_bytes());
    }
    drop(base);
    let mut vm = crate::tests::vm(&code);
    vm.image.put64(lock + 8, u32::MAX as u64).unwrap();
    vm.image.put64(dst, 0).unwrap();
    let mut sites = vec![Site::default(); SLOTS];
    sites[Site::index(ip + 17)] = Site {
        ret: ip + 17,
        target: IMPORTS,
        handler: kernel::resolve("kernel32.dll!EnterCriticalSection"),
        next: 0,
    };
    let plan = decode(&vm.image, ip + 33, IMPORTS + 16, 0, &sites).unwrap();
    let mut threads = Threads::default();
    let cpu = &mut vm.cpu;
    threads.prepare(cpu, &mut vm.sys, &mut vm.image);
    cpu.concurrent = 1;
    cpu.gpr[0] = 1;
    cpu.gpr[1] = lock;
    cpu.gpr[4] = vm.image.stack;
    cpu.gpr[6] = IMPORTS + 16;
    cpu.gpr[7] = IMPORTS;
    let first = super::run(cpu, &plan, 13);
    assert_eq!((first.steps, first.blocks, cpu.jit.calls), (20, 12, 4));
    assert_eq!(vm.image.read64(dst), Ok(4));
    cpu.interrupt.store(1, Relaxed);
    assert_eq!(super::run(cpu, &plan, 100).blocks, 0);
    cpu.interrupt.store(0, Relaxed);
    assert_eq!(super::run(cpu, &plan, 100).blocks, 6);
    assert_eq!(cpu.gpr[3], 3);
    assert_eq!(super::run(cpu, &plan, 100).blocks, 0);
    assert_eq!(vm.image.read64(dst), Ok(6));
    assert_eq!(vm.image.read64(lock + 8), Ok(u32::MAX as u64));
    assert_eq!(vm.image.read64(lock + 16), Ok(0));
}
