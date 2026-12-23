//! Exercise real x64 code under both signal frames within a single flight.
use super::*;
use crate::native::{Dispatch, Native};
use std::sync::atomic::Ordering;

const HEAD: &[u8] = &[0xff, 0xc0, 0xeb, 12]; // inc eax; jmp B
const TAIL: &[u8] = &[0x83, 0xc0, 2, 0xeb, 0xeb]; // add eax,2; jmp A

struct Chain {
    flow: Flow,
    vm: Vm<'static>,
    tail: Native,
}

impl Chain {
    fn new(tail: &[u8]) -> Self {
        let mut code = HEAD.to_vec();
        code.resize((B - A) as usize, 0xcc);
        code.extend(tail);
        let mut vm = crate::tests::vm(&code);
        let mut flow = Flow::new(0);
        flow.refresh(&vm.image, &mut vm.table);
        assert!(vm.table.track(&vm.image, A..B + tail.len() as u64));
        Self::install_head(&mut flow, &mut vm);
        let tail = crate::arm::compile(B, tail, false, None)
            .unwrap()
            .publish_one(&mut vm.pages)
            .unwrap()
            .code;
        vm.table.publish(tail.link(B));
        flow.cache.hits.insert(B, u64::MAX);
        vm.table.allow_bridge(B);
        Self { flow, vm, tail }
    }

    fn install_head(flow: &mut Flow, vm: &mut Vm<'_>) {
        let e = memory::with_image(&vm.image, || {
            crate::jit2::compile(A, |ip| (ip == A).then(|| HEAD.to_vec()), |_, _| false).unwrap()
        });
        assert!(
            flow.install(
                &vm.image,
                &vm.cpu,
                A,
                &mut vm.table,
                vec![(A, HEAD.to_vec())],
                Some(e)
            )
            .unwrap()
        );
    }

    fn prepare(&mut self, ip: u64, budget: u64) -> Flight {
        let vm = &mut self.vm;
        vm.cpu.remaining = budget;
        self.flow
            .prepare(
                &mut vm.image,
                &mut vm.cpu,
                ip,
                &mut vm.table,
                &mut vm.pages,
                &mut vm.compiled,
            )
            .unwrap()
            .unwrap()
    }

    fn run(&mut self, ip: u64, budget: u64) -> (u64, bool) {
        let flight = self.prepare(ip, budget);
        let next = unsafe { flight.run() };
        let baseline = self
            .flow
            .complete(self.vm.image.tid, &mut self.vm.cpu, next);
        (next, baseline)
    }
}

#[test]
fn alternating_tiers_stop_on_the_exact_slot_in_both_directions() {
    let mut c = Chain::new(TAIL);
    for (start, budget, next, baseline, result) in [
        (A, 1, B, false, 1),
        (B, 3, A, true, 5),
        (A, 4, A, true, 6),
        (B, 6, B, false, 9),
        (A, 8193, B, false, 12289),
    ] {
        c.vm.cpu.gpr[0] = 0;
        c.vm.cpu.steps = 0;
        assert_eq!(c.run(start, budget), (next, baseline));
        assert_eq!(c.vm.cpu.gpr[0], result);
        assert_eq!(c.vm.cpu.remaining, 0);
        assert_eq!(c.vm.cpu.steps, budget * 2);
        assert_eq!(c.vm.cpu.trap, 0);
    }
}

#[test]
fn baseline_fault_keeps_its_prefix_and_never_retries_as_tier_two() {
    let mut c = Chain::new(&[0x90, 0x48, 0x8b, 0x03, 0xc3]); // nop; mov rax,[rbx]; ret
    c.vm.cpu.gpr[3] = 1;
    assert_eq!(c.run(A, 4), (B + 1, true));
    let cpu = &c.vm.cpu;
    assert_eq!((cpu.trap, cpu.completed, cpu.fault), (1, 1, 1));
    assert_eq!((cpu.remaining, cpu.steps), (3, 2));
    assert!(c.flow.retry.is_none());
}

#[test]
fn bailout_and_pending_host_work_block_the_bridge() {
    let mut c = Chain::new(TAIL);
    c.flow.add(emit(C, &[], Bail(B)));
    assert_eq!(c.run(C, 4), (B, false));
    assert_eq!(c.vm.cpu.remaining, 4);
    assert!(c.flow.retry.is_some());
    let vm = &mut c.vm;
    assert!(
        c.flow
            .prepare(
                &mut vm.image,
                &mut vm.cpu,
                B,
                &mut vm.table,
                &mut vm.pages,
                &mut vm.compiled,
            )
            .unwrap()
            .is_none()
    );
    for i in 0..4 {
        match i {
            0 => c.vm.cpu.jit.miss = 1,
            1 => c.vm.cpu.jit.calls = 1,
            2 => c.vm.cpu.dirty = 1,
            _ => c.vm.cpu.fast.kernel = 1,
        }
        assert_eq!(c.run(A, 4), (B, false));
        assert_eq!(c.vm.cpu.remaining, 3);
        c.vm.cpu.jit = Default::default();
        c.vm.cpu.dirty = 0;
        c.vm.cpu.fast.kernel = 0;
    }
    for ip in [A, B] {
        let flight = c.prepare(ip, 4);
        c.vm.cpu.interrupt.store(1, Ordering::Relaxed);
        let next = unsafe { flight.run() };
        assert!(!c.flow.complete(c.vm.image.tid, &mut c.vm.cpu, next));
        assert_eq!((next, c.vm.cpu.remaining), (ip, 4));
        c.vm.cpu.interrupt.store(0, Ordering::Relaxed);
    }
}

#[test]
fn collisions_and_peer_rewrites_cannot_revive_a_retired_bridge() {
    let mut c = Chain::new(TAIL);
    assert_eq!(c.run(A, 2), (A, true));
    c.vm.table.publish(c.tail.link(B + (1 << 32)));
    assert!(c.vm.table.secondary_hit(B));
    assert_eq!(c.run(A, 2), (A, true));
    c.vm.table.unlink(B);
    assert_eq!(c.run(A, 2), (B, false));
    c.vm.table.publish(c.tail.link(B));
    assert_eq!(c.run(A, 2), (B, false)); // still a promotion candidate
    c.vm.table.allow_bridge(B);
    assert_eq!(c.run(A, 2), (A, true));
    c.vm.image.code_watch().invalidate_code(B..B + 1);
    c.vm.image.mem[4096 + (B - A) as usize + 2] = 42;
    let mut peer = Dispatch::new();
    assert!(peer.track(&c.vm.image, B..B + 5));
    c.flow.refresh(&c.vm.image, &mut c.vm.table);
    assert!(c.vm.table.bridge_entry(B).is_none());
    assert!(c.flow.cache.threads.is_empty());
    Chain::install_head(&mut c.flow, &mut c.vm);
    assert_eq!(c.run(A, 2), (B, false));
    assert_eq!(c.vm.cpu.remaining, 1);
}

#[test]
fn changing_budget_mode_reopens_baseline_promotion() {
    let mut c = Chain::new(TAIL);
    assert_eq!(c.run(A, 2), (A, true));
    c.flow.set_unbounded(true);
    c.flow.refresh(&c.vm.image, &mut c.vm.table);
    assert!(c.vm.table.bridge_entry(B).is_none());
    assert_eq!(c.vm.table.links[Dispatch::index(B)].target(), Some(B));
}

#[test]
fn running_bridge_observes_a_peer_interrupt_with_both_counters_intact() {
    use std::sync::atomic::AtomicPtr;
    const LIMIT: u64 = 100_000_000;
    let mut c = Chain::new(TAIL);
    let flight = c.prepare(A, LIMIT);
    let stop = AtomicPtr::new(flight.interrupt());
    let next = std::thread::scope(|s| {
        s.spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(2));
            // The CPU remains pinned until join, as in the parallel scheduler.
            unsafe { (*stop.load(Ordering::Relaxed)).store(1, Ordering::Release) };
        });
        unsafe { flight.run() }
    });
    c.flow.complete(c.vm.image.tid, &mut c.vm.cpu, next);
    let ran = LIMIT - c.vm.cpu.remaining;
    assert!(ran < LIMIT);
    assert_eq!(next, if ran.is_multiple_of(2) { A } else { B });
    assert_eq!(c.vm.cpu.gpr[0], 3 * (ran / 2) + ran % 2);
    assert_eq!(c.vm.cpu.steps, ran * 2);
}

#[test]
#[ignore = "ARM64 mixed-tier round trip with and without the VM boundary"]
fn bridge_timing() {
    const ROUNDS: u64 = 100_000;
    for linked in [false, true] {
        let setup = std::time::Instant::now();
        let mut c = Chain::new(TAIL);
        if !linked {
            c.vm.table.publish(c.tail.link(B));
        }
        let setup = setup.elapsed();
        let mut samples = std::array::from_fn::<_, 7, _>(|_| {
            c.vm.cpu.gpr[0] = 0;
            c.vm.cpu.steps = 0;
            let start = std::time::Instant::now();
            if linked {
                assert_eq!(c.run(A, ROUNDS * 2), (A, true));
            } else {
                for left in (1..=ROUNDS).rev() {
                    assert_eq!(c.run(A, left * 2), (B, false));
                    assert_eq!(c.tail.run(&mut c.vm.cpu, &mut c.vm.image, &c.vm.table), A);
                }
            }
            let elapsed = start.elapsed();
            assert_eq!(c.vm.cpu.gpr[0], ROUNDS * 3);
            assert_eq!(c.vm.cpu.steps, ROUNDS * 4);
            assert_eq!(c.vm.cpu.remaining, 0);
            elapsed
        });
        samples.sort_unstable();
        println!(
            "linked={linked} setup={setup:?} rounds={ROUNDS} result={} round_ns={:.2}",
            c.vm.cpu.gpr[0],
            samples[3].as_nanos() as f64 / ROUNDS as f64
        );
    }
}
