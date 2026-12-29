//! Lift range checks and argument setup out of counted loops over imports.
//! Enter only after the first successful native call. Stop at the same return
//! PC and let the regular translated tail produce the final flags and branch.
use super::{Cpu, Handler};
use crate::wow::Decoder;
use crate::{
    native::{Native, Pages},
    pe::Image,
};
use iced_x86::{DecoderOptions, Instruction, Mnemonic as M, OpKind as Op, Register as R};

mod counted;
mod critical;
mod math;
mod memory;

enum OpLoop {
    Counted(counted::Update),
    Transfer(memory::Transfer),
    Section(critical::Section),
    Math(math::Expression),
}

#[derive(Default)]
pub(super) struct Loops(Vec<(usize, Box<Plan>, Native)>);

#[repr(C)]
struct Plan {
    next: usize,
    counter: usize,
    bound: usize,
    instructions: u64,
    target: u64,
    op: OpLoop,
}

fn decode(
    image: &Image,
    ret: u64,
    target: u64,
    handler: Handler,
    next: usize,
    sites: &[super::jit::Site],
) -> Option<Plan> {
    if super::kernel::resolve("kernel32.dll!LeaveCriticalSection")
        .is_some_and(|h| std::ptr::fn_addr_eq(h, handler))
        && let Some(plan) = counted::decode(image, ret, target, next, sites)
    {
        return Some(plan);
    }
    let mut tail = Decoder::with_ip(64, image.code(ret).ok()?, ret, DecoderOptions::NONE);
    let mut prefix = Vec::new();
    let step = loop {
        let i = tail.decode();
        if !i.op0_register().is_xmm() {
            break i;
        }
        if prefix.len() == 8 {
            return None;
        }
        prefix.push(i);
    };
    let cmp = tail.decode();
    let branch = tail.decode();
    let counter = step.op0_register();
    if step.mnemonic() != M::Inc
        || !counter.is_gpr32()
        || cmp.mnemonic() != M::Cmp
        || !cmp.op0_register().is_gpr32()
        || !cmp.op1_register().is_gpr32()
        || branch.mnemonic() != M::Jne
        || branch.near_branch_target() >= ret
    {
        return None;
    }
    let bound = if cmp.op0_register() == counter {
        cmp.op1_register()
    } else if cmp.op1_register() == counter {
        cmp.op0_register()
    } else {
        return None;
    };
    let start = branch.near_branch_target();
    // The continuation's tracked host page must cover the complete loop.
    let page = crate::pe::arena::page_size() as u64;
    if start / page != (branch.next_ip() - 1) / page {
        return None;
    }
    if ret - start > 192 || counter == bound || counter == R::ESP {
        return None;
    }
    let bytes = image.code(start).ok()?.get(..(ret - start) as usize)?;
    let body: Vec<_> = Decoder::with_ip(64, bytes, start, DecoderOptions::NONE)
        .into_iter()
        .collect();
    let (call, setup) = body.split_last()?;
    if call.mnemonic() != M::Call
        || body.len() > 32
        || body.iter().any(|i| {
            i.has_lock_prefix()
                || i.segment_prefix() != R::None
                || i.has_rep_prefix()
                || i.has_repne_prefix()
        })
    {
        return None;
    }
    let counter = counter.number();
    let bound = bound.number();
    let op = if !prefix.is_empty() || call.op0_kind() == Op::Register && math::supported(handler) {
        OpLoop::Math(math::Expression::parse(
            &prefix, &body, counter, bound, target, handler, sites,
        )?)
    } else if let Some(op) = memory::Transfer::parse(call, setup, counter, bound, handler) {
        OpLoop::Transfer(op)
    } else {
        OpLoop::Section(critical::Section::parse(
            &body, counter, bound, handler, sites,
        )?)
    };
    Some(Plan {
        next,
        counter,
        bound,
        instructions: (body.len() + prefix.len()) as u64 + 3,
        target,
        op,
    })
}

impl Loops {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn continuation(
        &mut self,
        slot: usize,
        image: &Image,
        pages: &mut Pages,
        ret: u64,
        target: u64,
        handler: Handler,
        next: usize,
        sites: &[super::jit::Site],
    ) -> usize {
        let Some(mut plan) = decode(image, ret, target, handler, next, sites) else {
            return next;
        };
        let mut existing = self.0.iter_mut().find(|(key, _, _)| *key == slot);
        if let OpLoop::Math(expr) = &mut plan.op {
            let previous = existing.as_mut().and_then(|(_, p, _)| match &mut p.op {
                OpLoop::Math(x) => Some(x),
                _ => None,
            });
            if expr.publish(pages, previous).is_none() {
                return next;
            }
        }
        if let Some((_, old, stub)) = existing {
            **old = plan;
            return stub.address();
        }
        let plan = Box::new(plan);
        let data = std::ptr::from_ref(&*plan) as usize;
        let bridge = bridge as *const () as usize;
        // Two PC-relative literal loads. No guest data can select either pointer.
        let stub = [
            0x58000089,
            0x580000aa,
            0xd61f0140,
            0xd503201f,
            data as u32,
            (data >> 32) as u32,
            bridge as u32,
            (bridge >> 32) as u32,
        ];
        let Ok(code) = pages.publish(&stub) else {
            return next;
        };
        let entry = code.entry(0);
        let address = entry.address();
        self.0.push((slot, plan, entry));
        address
    }
}

// Preserve the JIT entry ABI and debit completed blocks and instructions.
// x9 points to the pinned Plan. The ordinary continuation is its first word.
#[unsafe(naked)]
unsafe extern "C" fn bridge() {
    std::arch::naked_asm!(
        "stp x0,x1,[sp,#-64]!",
        "stp x2,x3,[sp,#16]",
        "stp x4,x30,[sp,#32]",
        "str x9,[sp,#48]",
        "mov x1,x9",
        "mov x2,x20",
        "bl {run}",
        "sub x20,x20,x0",
        "add x21,x21,x1",
        "ldr x9,[sp,#48]",
        "ldp x4,x30,[sp,#32]",
        "ldp x2,x3,[sp,#16]",
        "ldp x0,x1,[sp],#64",
        "ldr x11,[x9]",
        "br x11",
        run=sym run,
    )
}

#[repr(C)]
#[derive(Default)]
struct Charge {
    blocks: u64,
    steps: u64,
}

extern "C" fn run(cpu: &mut Cpu, plan: &Plan, budget: u64) -> Charge {
    let index = cpu.gpr[plan.counter] as u32;

    // Leave the final trip to the regular path. Each backedge executes
    // the tail and one block per call and per import. Never consume the last block.
    let calls = match &plan.op {
        OpLoop::Counted(op) => return op.run(cpu, plan, budget).unwrap_or_default(),
        OpLoop::Transfer(_) => 1,
        OpLoop::Section(_) => 2,
        OpLoop::Math(x) => x.calls(),
    };
    let end = cpu.gpr[plan.bound] as u32;
    let blocks = 2 * calls + 1;
    let n = (end.saturating_sub(index).saturating_sub(2) as u64)
        .min(budget.saturating_sub(1) / blocks)
        .min(65536) as u32;
    if n == 0
        || !cpu.fast.solo
        || cpu.jit.counter != 0
        || !match &plan.op {
            OpLoop::Counted(_) => false,
            OpLoop::Math(expr) => expr.execute(cpu, index + 1, n),
            OpLoop::Transfer(op) => op.execute(cpu, index + 1, n, plan.target),
            OpLoop::Section(op) => op.execute(cpu, index + 1, n, plan.target).is_some(),
        }
    {
        return Charge::default();
    }
    cpu.gpr[plan.counter] = (index + n) as u64;
    cpu.jit.calls += calls * u64::from(n);
    cpu.jit.fused = true;
    Charge {
        blocks: blocks * u64::from(n),
        steps: plan.instructions * u64::from(n),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pe::IMPORTS;

    fn fill(limit: u64, chain: bool) -> crate::vm::Vm<'static> {
        let mut v = crate::tests::vm(&[
            0x41, 0xb8, 31, 0, 0, 0, // mov r8d,31
            0x48, 0x89, 0xf9, // mov rcx,rdi
            0x89, 0xf2, // mov edx,esi
            0x41, 0xff, 0xd6, // call r14
            0xff, 0xc6, 0x39, 0xf3, 0x75, 0xec, // inc esi; cmp ebx,esi; jne
            0xc3,
        ]);
        v.image.imports.insert(IMPORTS, "msvcrt.dll!memset".into());
        v.cpu.gpr[3] = 70;
        v.cpu.gpr[7] = v.image.stack - 64;
        v.cpu.gpr[14] = IMPORTS;
        v.limit = limit;
        v.chain = chain;
        v
    }

    #[test]
    fn transfer_loop_preserves_registers_bytes_and_exact_exit_budget() {
        for limit in [30, 31, 32, 206, 207, 208, 209, 210, 211, 212] {
            let mut fast = fill(limit, true);
            let mut slow = fill(limit, false);
            assert_eq!(fast.run(), slow.run(), "{limit}");
            assert_eq!(
                (fast.ip, fast.steps, fast.blocks, fast.calls),
                (slow.ip, slow.steps, slow.blocks, slow.calls),
                "{limit}"
            );
            assert_eq!(fast.cpu, slow.cpu, "{limit}");
            assert_eq!(fast.image.mem, slow.image.mem, "{limit}");
            if super::super::crt::resolve("msvcrt.dll!memset").is_some() {
                assert_eq!(fast.table.imports.loops.0.len(), 1);
            }
        }
    }

    #[test]
    fn refuses_loop_that_changes_an_argument_source() {
        let mut v = fill(300, true);
        let start = v.image.entry;
        let Some(handler) = super::super::crt::resolve("msvcrt.dll!memset") else {
            return;
        };
        assert!(decode(&v.image, start + 14, IMPORTS, handler, 0, &[]).is_some());
        // mov rcx,rax would use the previous call's result on the backedge.
        v.image.mem[4096 + 8] = 0xc1;
        assert!(decode(&v.image, start + 14, IMPORTS, handler, 0, &[]).is_none());
    }

    #[test]
    fn scalar_expression_keeps_the_high_lane_and_replays_exceptions() {
        let Some(sqrt) = super::super::crt::resolve("msvcrt.dll!sqrt") else {
            return;
        };
        let mut cpu = Cpu::default();
        let mut pages = Pages::new();
        // cvtsi2sd xmm0,eax; call rbx
        let body: Vec<_> = Decoder::new(
            64,
            &[0xf2, 0x0f, 0x2a, 0xc0, 0xff, 0xd3],
            DecoderOptions::NONE,
        )
        .into_iter()
        .collect();
        let mut expr = math::Expression::parse(&[], &body, 6, 7, IMPORTS, sqrt, &[]).unwrap();
        expr.publish(&mut pages, None).unwrap();
        cpu.gpr[3] = IMPORTS;
        cpu.gpr[0] = 81;
        assert!(expr.execute(&mut cpu, 1, 10));
        assert_eq!(cpu.ymm[0][0], 9.0f64.to_bits());
        cpu.ymm[0][1] = 42;
        assert!(!expr.execute(&mut cpu, 1, 10));
        cpu.ymm[0][1] = 0;
        cpu.gpr[0] = u32::MAX as u64;
        let before = cpu.clone();
        assert!(!expr.execute(&mut cpu, 1, 10));
        assert_eq!(cpu, before);
    }

    #[test]
    fn counted_critical_updates_preserve_both_lock_transitions_and_counters() {
        let mut code = vec![
            0x48, 0x89, 0xf1, 0x41, 0xff, 0xd6, // mov rcx,rsi; call r14
            0x01, 0x5c, 0x24, 0xe0, // add [rsp-32],ebx
            0x48, 0x89, 0xf1, 0x41, 0xff, 0xd7, // mov rcx,rsi; call r15
            0xff, 0xc3, 0x39, 0xdf, 0x75, 0xea,
        ]; // inc ebx; cmp edi,ebx; jne
        code.push(0xc3);
        let setup = |chain| {
            let mut vm = crate::tests::vm(&code);
            vm.chain = chain;
            let section = vm.image.stack - 128;
            vm.cpu.gpr[1] = section;
            vm.image.imports.insert(
                IMPORTS + 32,
                "kernel32.dll!InitializeCriticalSection".into(),
            );
            vm.invoke(IMPORTS + 32).unwrap();
            vm.image
                .imports
                .insert(IMPORTS, "kernel32.dll!EnterCriticalSection".into());
            vm.image
                .imports
                .insert(IMPORTS + 16, "kernel32.dll!LeaveCriticalSection".into());
            vm.cpu.gpr[14] = IMPORTS;
            vm.cpu.gpr[15] = IMPORTS + 16;
            vm.cpu.gpr[6] = section;
            vm.cpu.gpr[7] = 135;
            vm
        };
        let mut fast = setup(true);
        let mut slow = setup(false);
        assert_eq!(fast.run(), slow.run());
        assert_eq!(
            (fast.blocks, fast.calls, fast.steps),
            (slow.blocks, slow.calls, slow.steps)
        );
        assert_eq!(
            fast.image.read64(fast.image.stack - 32).unwrap(),
            135 * 134 / 2
        );
        assert_eq!(fast.cpu, slow.cpu);
        assert_eq!(fast.image.mem, slow.image.mem);
        assert_eq!(fast.table.imports.loops.0.len(), 1);
    }
}
