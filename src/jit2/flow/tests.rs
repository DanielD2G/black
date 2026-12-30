use super::*;
use crate::jit2::{ExitKind::*, compile, flags::demand::PRUNE, memory, with_unbounded};

const A: u64 = 0x140001000;
const B: u64 = A + 0x10;
const C: u64 = A + 0x20;
const D: u64 = A + 0x30;

#[test]
fn fault_retry_only_deducts_a_counted_prefix() {
    for shipped in [false, true] {
        let mut flow = Flow::new(0);
        flow.prefix = 3;
        let mut cpu = Cpu {
            trap: 1,
            completed: 2,
            steps: if shipped { 0 } else { 3 },
            ..Cpu::default()
        };
        let old = crate::jit2::SHIPPED.replace(shipped);
        flow.fallback(A, B, &mut cpu, 0, 1);
        crate::jit2::SHIPPED.set(old);
        assert_eq!(cpu.completed, 5);
        assert_eq!(cpu.steps, 0);
    }
}

fn emit(ip: u64, words: &[u32], end: ExitKind) -> Emit {
    let mut e = Emit {
        ip,
        words: words.to_vec(),
        ..Default::default()
    };
    e.exit(end, None);
    e
}

impl Flow {
    fn add(&mut self, e: Emit) {
        let ip = e.ip;
        let code = link::publish(&mut self.pages, ip, &e, &mut self.cache.sites).unwrap();
        self.cache
            .install(
                ip,
                Region {
                    code,
                    source: vec![].into(),
                },
            )
            .unwrap();
    }

    fn enter(&mut self, ip: u64, cpu: &mut Cpu, tid: u32, poll: bool) -> u64 {
        let pc = |p| self.cache.regions[&ip].code.pc(p);
        let thread = self.cache.threads.entry(tid).or_default();
        let ptr = thread.prepare(self.cache.sites, ip, pc(true));
        unsafe { abi::enter(cpu, std::ptr::null_mut(), pc(poll), ptr, self.unbounded) }
    }
}

#[test]
fn return_hints_preserve_callers_thunks_and_replacements() {
    let mut f = Flow::new(64);
    for i in 0..4096 {
        f.cache.callers.record(A + 16 * i, B, Some(C));
    }
    // Same low bits, different keys. An indirect call replaces both hints.
    let high = A + (1 << 32);
    f.cache.callers.record(high, D, None);
    f.cache.callers.record(A, 0, Some(u64::MAX));
    f.cache.callers.record(A + 16, D, None);
    assert_eq!(f.cache.callers.len, 4097);
    for i in 2..4096 {
        assert_eq!(f.cache.callers.get(A + 16 * i), Some([B, C]));
    }
    f.import_return(high);
    assert_eq!(f.cache.imports.len(), 2);
    assert!(f.native_import(high) && f.native_import(D));
    f.import_return(A);
    assert!(f.native_import(A) && f.native_import(0) && f.native_import(u64::MAX));
    f.import_return(A + 16);
    assert!(!f.native_import(C));
    f.import_return(A + 48);
    assert!(f.native_import(B) && f.native_import(C));
}

#[test]
fn first_peer_retires_relaxed_targets_and_return_predictions() {
    let mut flow = Flow::new(0);
    flow.tso = 0;
    flow.add(emit(A, &[], Direct(B)));
    flow.add(emit(B, &[], Direct(C)));
    flow.enter(A, &mut state(), 1, false);
    assert!(!flow.cache.threads.is_empty());
    // Respect an explicit override even when the surrounding suite forces TSO.
    let ordered = crate::tso::for_threads(true);
    flow.set_tso(true);
    assert_eq!(flow.tso, ordered);
    assert_eq!(flow.cache.regions.is_empty(), ordered != 0);
    assert_eq!(flow.cache.threads.is_empty(), ordered != 0);
}

fn state() -> Cpu {
    let mut cpu = Cpu {
        nzcv: 0xf0000000,
        parity: 0x11223344_55667788,
        remaining: 100,
        ..Cpu::default()
    };
    for n in 0..16 {
        cpu.gpr[n] = 0xfeed_00000000 + n as u64;
        cpu.ymm[n] = std::array::from_fn(|lane| 0xaabbccdd_00000000 + (lane * 16 + n) as u64);
    }
    cpu
}

#[test]
fn publication_round_trips_registers_and_handles_all_leave_kinds() {
    for kind in [
        Direct(B),
        Call {
            target: Some(B),
            ret: C,
        },
        Bail(B),
        Indirect,
        Return,
        Call {
            target: None,
            ret: C,
        },
    ] {
        let mut words = vec![];
        immediate(&mut words, 0, B);
        let e = emit(A, &words, kind);
        let code = publish_once(&e);
        let mut cpu = state();
        assert_eq!(unsafe { code.run(&mut cpu, std::ptr::null_mut()) }, B);
        assert_eq!(cpu, state());
    }
}

#[test]
fn integer_chain_loads_vectors_on_first_simd_use_and_commits_once() {
    let mut f = Flow::new(0);
    f.add(emit(A, &[0x91000508], Direct(B)));
    let mut cpu = state();
    let mut expected = cpu.ymm;
    assert_eq!(f.enter(A, &mut cpu, 1, true), B);
    assert_eq!(cpu.ymm, expected);
    assert_eq!(cpu.jit.saved_vectors, 0);
    // mov v22.16b,v17.16b in the logical assignment (XMM6 = XMM1).
    f.add(emit(B, &[0x4eb11e36], Direct(C)));
    f.add(emit(C, &[0x91000508], Direct(D)));
    for value in [0xdead_beef, 0x0123_4567_89ab_cdef] {
        cpu.ymm[1][0] = value;
        expected[1][0] = value;
        expected[6][0] = value;
        expected[6][1] = expected[1][1];
        assert_eq!(f.enter(A, &mut cpu, 1, true), D);
        assert_eq!(cpu.ymm, expected);
        assert_eq!(cpu.jit.saved_vectors, 0);
    }
}

#[test]
fn direct_conditional_relinks_both_orders_and_invalidates() {
    let mut f = Flow::new(0);
    f.add(emit(C, &[0x91000908], Direct(D))); // add x8,x8,#2
    let mut e = Emit {
        ip: A,
        ..Default::default()
    };
    e.exit(Direct(B), Some(0));
    e.exit(Direct(C), None);
    f.add(e);
    let mut cpu = state();
    assert_eq!(f.enter(A, &mut cpu, 1, true), B);
    f.add(emit(B, &[0x91000508], Direct(D))); // add x8,x8,#1
    assert_eq!(f.enter(A, &mut cpu, 1, true), D);
    assert_eq!(cpu.gpr[0], state().gpr[0] + 1);
    cpu.nzcv = 0x20000000;
    assert_eq!(f.enter(A, &mut cpu, 1, true), D);
    assert_eq!(cpu.gpr[0], state().gpr[0] + 3);
    f.cache.invalidate(C).unwrap();
    assert_eq!(f.enter(A, &mut cpu, 1, true), C);
    f.add(emit(C, &[], Direct(B)));
    assert_eq!(f.enter(A, &mut cpu, 1, true), D);
    assert_eq!(cpu.gpr[0], state().gpr[0] + 4);
    assert_eq!(cpu.nzcv, 0x20000000);
    assert_eq!(cpu.remaining, 91);
}

#[test]
fn budget_stops_a_closed_chain_and_interrupt_skips_forward_edges() {
    let mut f = Flow::new(0);
    f.add(emit(A, &[0x91000508], Direct(B)));
    f.add(emit(B, &[0x91000508], Direct(A)));
    let mut cpu = state();
    cpu.interrupt.store(1, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(f.enter(A, &mut cpu, 1, true), A);
    assert_eq!(cpu.remaining, 100);
    assert_eq!(f.enter(A, &mut cpu, 1, false), A);
    assert_eq!(cpu.remaining, 98);
    cpu.interrupt.store(0, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(f.enter(A, &mut cpu, 1, true), A);
    assert_eq!(cpu.remaining, 0);
    assert_eq!(cpu.gpr[0], state().gpr[0] + 100);
    assert_eq!(cpu.nzcv, state().nzcv);
}

fn coarse(ip: u64, words: &[u32], end: ExitKind) -> Emit {
    Emit {
        coarse: true,
        ..emit(ip, words, end)
    }
}

#[test]
fn a_backward_branch_behind_another_conditional_keeps_both_conditions() {
    // ja C / je A / jmp B, with nothing between the two conditionals.
    for (nzcv, next) in [(0x2000_0000, C), (0x4000_0000, A), (0, B)] {
        let mut f = Flow::new(0);
        let mut e = Emit {
            ip: A,
            coarse: true,
            ..Default::default()
        };
        e.exit(Direct(C), Some(8));
        e.exit(Direct(A), Some(0));
        e.exit(Direct(B), None);
        f.add(e);
        let mut cpu = state();
        cpu.nzcv = nzcv;
        assert_eq!(f.enter(A, &mut cpu, 1, true), next, "{nzcv:x}");
        assert_eq!(cpu.remaining, if next == A { 0 } else { 99 });
    }
}

#[test]
fn coarse_code_polls_once_per_cycle_and_still_stops() {
    let mut f = Flow::new(0);
    f.add(coarse(A, &[0x91000508], Direct(B))); // add x8,x8,#1
    f.add(coarse(B, &[0x91000508], Direct(C)));
    f.add(coarse(C, &[0x91000508], Direct(A)));
    let mut cpu = state();
    // Only the backward edge spends a slot, and it does stop the loop.
    assert_eq!(f.enter(A, &mut cpu, 1, true), A);
    assert_eq!(cpu.remaining, 0);
    assert_eq!(cpu.gpr[0], state().gpr[0] + 300);
    cpu.remaining = 100;
    cpu.interrupt.store(1, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(f.enter(A, &mut cpu, 1, false), A);
    assert_eq!(cpu.remaining, 100);
    assert_eq!(cpu.gpr[0], state().gpr[0] + 303);
}

#[test]
fn coarse_recursion_through_forward_calls_polls_at_every_entry() {
    for target in [Some(B), None] {
        for stop in [false, true] {
            let mut f = Flow::new(0);
            let mut cpu = state();
            let mut call = vec![0x91000508]; // add x8,x8,#1
            immediate(&mut call, 0, B);
            immediate(&mut call, 1, C);
            f.add(coarse(A, &call, Call { target, ret: C }));
            // B calls itself again. Its return address is never reached.
            f.add(coarse(B, &call, Call { target, ret: C }));
            let order = std::sync::atomic::Ordering::Relaxed;
            // The first visit only puts B into the shared table.
            cpu.interrupt.store(1, order);
            assert_eq!(f.enter(B, &mut cpu, 1, true), B);
            cpu.interrupt.store(u32::from(stop), order);
            assert_eq!(f.enter(A, &mut cpu, 1, false), B);
            assert_eq!(cpu.remaining, if stop { 100 } else { 0 });
            let calls = if stop { 1 } else { 101 };
            assert_eq!(cpu.gpr[0], state().gpr[0] + calls);
        }
    }
}

#[test]
fn a_call_relinks_when_its_target_appears_and_disappears() {
    let mut f = Flow::new(0);
    let mut cpu = state();
    let mut call = vec![0xd100218c]; // sub x12,x12,#8
    immediate(&mut call, 1, C);
    let to = Call {
        target: Some(B),
        ret: C,
    };
    f.add(emit(A, &call, to));
    f.add(emit(C, &[0x91000508], Direct(D)));
    // The exit without a target returns the counter to its register.
    assert_eq!(f.enter(A, &mut cpu, 1, true), B);
    assert_eq!(cpu.remaining, state().remaining - 1);
    for n in 1..3 {
        f.add(emit(B, &[0xaa0903e0, 0x9100218c], Return)); // mov x0,x9; add x12,x12,#8
        cpu.gpr[1] = C;
        cpu.remaining = 100;
        assert_eq!(f.enter(A, &mut cpu, 1, true), D);
        assert_eq!(cpu.remaining, 97);
        assert_eq!(cpu.gpr[0], state().gpr[0] + n);
        f.cache.invalidate(B).unwrap();
        cpu.remaining = 100;
        assert_eq!(f.enter(A, &mut cpu, 1, true), B);
        assert_eq!(cpu.remaining, 99);
    }
}

#[test]
fn indirect_sites_survive_table_collisions_and_are_thread_local() {
    let mut f = Flow::new(0);
    let mut cpu = state();
    f.add(emit(A, &[0xaa0803e0], Indirect)); // mov x0,x8
    let collision = B ^ 0x1001;
    for ip in [B, C, collision] {
        f.add(emit(ip, &[], Direct(D)));
        assert_eq!(f.enter(ip, &mut cpu, 1, true), D);
        cpu.gpr[0] = ip;
        assert_eq!(f.enter(A, &mut cpu, 1, true), D);
    }
    for ip in [collision, C] {
        cpu.gpr[0] = ip;
        assert_eq!(f.enter(A, &mut cpu, 1, true), D);
        assert_eq!(f.enter(A, &mut cpu, 2, true), ip);
    }
    f.cache.invalidate(C).unwrap();
    assert_eq!(f.enter(A, &mut cpu, 1, true), C);
    assert_eq!(cpu.nzcv, state().nzcv);
    assert_eq!(cpu.parity, state().parity);
}

#[test]
fn retiring_either_way_of_a_collision_leaves_the_other_reachable() {
    let other = A ^ 0x2002;
    assert_eq!(link::slot(A), link::slot(other));
    for (dead, live) in [(A, other), (other, A)] {
        let mut f = Flow::new(0);
        for ip in [A, other] {
            f.add(emit(ip, &[], Direct(D)));
        }
        for (tid, order) in [(1, [A, other]), (2, [other, A])] {
            for ip in order {
                assert_eq!(f.enter(ip, &mut state(), tid, true), D);
            }
        }
        let spans = f.cache.regions[&dead].code.spans();
        f.cache.invalidate(dead).unwrap();
        assert_eq!(f.cache.threads.len(), 2);
        for t in f.cache.threads.values() {
            assert_eq!(t.reaches(live), Some(f.cache.regions[&live].code.pc(true)));
            assert_eq!(t.reaches(dead), None);
            assert!(t.ways().all(|pc| !spans.iter().any(|s| s.contains(&pc))));
        }
    }
}

#[test]
fn a_dropped_region_leaves_no_way_in_and_the_others_stay_reachable() {
    let mut f = Flow::new(0);
    let mut cpu = state();
    // A calls through x8 and leaves C on the return stack, D jumps there.
    let mut call = vec![0xaa0803e0, 0xd100218c]; // mov x0,x8; sub x12,x12,#8
    immediate(&mut call, 1, C);
    let calls = Call {
        target: None,
        ret: C,
    };
    f.add(emit(A, &call, calls));
    f.add(emit(B, &[0xaa0903e0, 0x9100218c], Return)); // mov x0,x9; add x12,x12,#8
    f.add(emit(C, &[], Direct(D)));
    f.add(emit(D, &[], Direct(D + 0x10)));
    for tid in [1, 2] {
        for ip in [A, B, C, D] {
            cpu.gpr[0] = B;
            cpu.gpr[1] = C;
            f.enter(ip, &mut cpu, tid, true);
        }
    }
    for (n, gone) in [C, B, A].into_iter().enumerate() {
        let spans = f.cache.regions[&gone].code.spans();
        let inside = |pc: usize| spans.iter().any(|s| s.contains(&pc));
        let ways = |f: &Flow| {
            let all = f.cache.threads.values().flat_map(link::Thread::ways);
            all.filter(|&pc| inside(pc)).count()
        };
        assert_ne!(ways(&f), 0, "{gone:x}");
        f.cache.invalidate(gone).unwrap();
        assert_eq!(f.cache.threads.len(), 2);
        assert_eq!(ways(&f), 0, "{gone:x}");
        // The others are still in the table, without another visit.
        for thread in f.cache.threads.values() {
            for ip in [C, B, A, D].into_iter().skip(n + 1) {
                assert_eq!(thread.reaches(ip), Some(f.cache.regions[&ip].code.pc(true)));
            }
            assert_eq!(thread.reaches(gone), None);
        }
        // The call or the return into it now ends the flight there.
        cpu.gpr[0] = B;
        cpu.gpr[1] = C;
        if gone != A {
            assert_eq!(f.enter(A, &mut cpu, 1, true), gone);
        }
    }
    f.cache.invalidate(D).unwrap();
    assert!(f.cache.threads.is_empty());
}

#[test]
fn an_unaligned_access_only_retires_the_regions_that_hold_it() {
    let mut f = Flow::new(0);
    let mut add = |ip: u64, source: Vec<(u64, Vec<u8>)>| {
        let e = emit(ip, &[], Direct(D));
        let code = link::publish(&mut f.pages, ip, &e, &mut f.cache.sites).unwrap();
        f.cache
            .install(
                ip,
                Region {
                    code,
                    source: source.into(),
                },
            )
            .unwrap();
    };
    // A second range, one over the end of a page, and one next to it.
    let page = (A & !4095) + 4096;
    add(A, vec![(A, vec![0; 16]), (page - 4, vec![0; 8])]);
    add(B, vec![(B, vec![0; 16])]);
    add(C, vec![(page + 2, vec![0; 2]), (page + 4, vec![])]);
    assert_eq!(f.cache.holders[&(page >> 12)], [A, C]);
    f.realign(page + 4);
    assert_eq!(f.cache.regions.len(), 3);
    f.realign(page + 3);
    assert_eq!(f.cache.regions.keys().collect::<Vec<_>>(), [&B]);
    assert_eq!(f.cache.hits[&A], 1);
    assert_eq!(f.cache.holders.len(), 1);
    f.realign(B + 15);
    assert!(f.cache.regions.is_empty() && f.cache.holders.is_empty());
}

#[test]
fn return_prediction_checks_the_ip_and_falls_back_to_the_table() {
    for target in [Some(B), None] {
        let mut f = Flow::new(0);
        let mut cpu = state();
        cpu.gpr[0] = B;
        cpu.gpr[1] = C;
        let mut call = vec![0xaa0803e0, 0xd100218c]; // mov x0,x8; sub x12,x12,#8
        immediate(&mut call, 1, C);
        f.add(emit(A, &call, Call { target, ret: C }));
        f.add(emit(B, &[0xaa0903e0, 0x9100218c], Return)); // mov x0,x9; add x12,x12,#8
        f.add(emit(C, &[0x91000508], Direct(D)));
        if target.is_none() {
            assert_eq!(f.enter(B, &mut cpu, 1, true), C);
        }
        assert_eq!(f.enter(A, &mut cpu, 1, true), D);
        assert_eq!(cpu.gpr[0], B + 1);
        cpu.gpr[0] = B;
        cpu.gpr[1] = D;
        assert_eq!(f.enter(A, &mut cpu, 1, true), D);
        assert_eq!(cpu.gpr[0], B);
        f.add(emit(D, &[], Bail(99)));
        assert_eq!(f.enter(D, &mut cpu, 1, true), 99);
        assert_eq!(f.enter(A, &mut cpu, 1, true), 99);
        assert!(f.cache.threads[&1].bailout().is_some());
        assert_eq!(cpu.nzcv, state().nzcv);
    }
}

// Compare transfer overhead independently of memory guards and x64 selection.
#[test]
#[ignore = "ARM64 linked call/return timing"]
fn call_timing() {
    fn user_us() -> u64 {
        let mut usage = std::mem::MaybeUninit::uninit();
        assert_eq!(
            unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) },
            0
        );
        let t = unsafe { usage.assume_init() }.ru_utime;
        t.tv_sec as u64 * 1_000_000 + t.tv_usec as u64
    }
    const N: u64 = 2_000_000;
    let mut f = Flow::new(0);
    let mut call = vec![0xd100218c]; // sub x12,x12,#8
    immediate(&mut call, 1, C);
    f.add(emit(
        A,
        &call,
        Call {
            target: Some(B),
            ret: C,
        },
    ));
    f.add(emit(B, &[0xaa0903e0, 0x9100218c], Return));
    f.add(emit(C, &[0x91000508], Direct(A)));
    let mut samples = std::array::from_fn::<_, 9, _>(|_| {
        let mut cpu = state();
        cpu.gpr[1] = C;
        cpu.remaining = 3 * N;
        let before = user_us();
        assert_eq!(f.enter(A, &mut cpu, 1, true), A);
        let elapsed = user_us() - before;
        assert_eq!(cpu.remaining, 0);
        assert_eq!(cpu.gpr[0], state().gpr[0] + N);
        assert_eq!(cpu.gpr[4], state().gpr[4]);
        assert_eq!(cpu.nzcv, state().nzcv);
        elapsed
    });
    samples.sort_unstable();
    println!(
        "call_ret_ns={:.3} calls={N} samples_us={samples:?}",
        samples[4] as f64 * 1000.0 / N as f64
    );
}

#[test]
fn vm_promotes_a_local_loop_and_observes_rewritten_code() {
    assert_eq!(threshold("0"), None);
    assert_eq!(threshold("eager"), Some(0));
    assert_eq!(threshold("2"), Some(2));
    let mut v = crate::tests::vm(&[
        0xb9, 100, 0, 0, 0, 0x31, 0xc0, 0x01, 0xc8, 0xff, 0xc9, 0x75, 0xfa, 0xc3,
    ]);
    v.tier2 = Some(Box::new(Flow::new(2)));
    let loop_ip = v.image.entry + 7;
    // A short run may finish in the baseline before the worker is scheduled.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        v.limit = v.blocks + 10000;
        assert_eq!(v.run(), Ok(5050));
        if v.tier2
            .as_ref()
            .unwrap()
            .cache
            .regions
            .contains_key(&loop_ip)
            || std::time::Instant::now() >= deadline
        {
            break;
        }
        std::thread::yield_now();
    }
    assert!(
        v.tier2
            .as_ref()
            .unwrap()
            .cache
            .regions
            .contains_key(&loop_ip)
    );
    v.image.mem[4096 + 7] = 0x29; // sub eax,ecx
    assert_eq!(v.run(), Ok(0u32.wrapping_sub(5050) as u64));
    let mut spin = crate::tests::vm(&[0xeb, 0xfe]);
    spin.tier2 = Some(Box::new(Flow::new(0)));
    spin.limit = 123;
    assert_eq!(spin.run().unwrap_err(), "dispatch limit");
    assert_eq!(spin.blocks, 123);
}

#[test]
fn frames_find_their_return_after_an_unwound_or_abandoned_stack() {
    // Eight frames are left at once, and the next return is still predicted:
    // neither continuation is in the table.
    let mut f = Flow::new(0);
    let mut cpu = state();
    let start = cpu.gpr[4];
    let mut call = vec![0xd100418c]; // sub x12,x12,#16
    immediate(&mut call, 1, C);
    let to = Call {
        target: Some(B),
        ret: C,
    };
    f.add(emit(A, &call, to));
    f.add(emit(C, &[0x91000508], Direct(D)));
    assert_eq!(f.enter(A, &mut cpu, 1, true), B);
    let inner = Call {
        target: Some(D + 32),
        ret: D + 48,
    };
    f.add(emit(D + 16, &call, inner));
    for _ in 0..8 {
        assert_eq!(f.enter(D + 16, &mut cpu, 1, true), D + 32);
    }
    cpu.gpr[4] = start - 16;
    cpu.gpr[1] = C;
    f.add(emit(B, &[0xaa0903e0, 0x9100418c], Return));
    assert_eq!(f.enter(B, &mut cpu, 1, true), D);
    assert_eq!(cpu.gpr[4], start);
}

#[test]
fn vm_nested_calls_wrap_the_prediction_ring_and_return_to_the_host() {
    let mut v = crate::tests::vm(&[
        0xb9, 0, 12, 0, 0, // mov ecx,3072
        0x31, 0xc0, // xor eax,eax
        0x48, 0x8d, 0x15, 3, 0, 0, 0, // lea rdx,[rip+3]
        0xff, 0xd2, 0xc3, // call rdx; ret
        0xff, 0xc9, 0x74, 5, // dec ecx; je done
        0xe8, 0xf7, 0xff, 0xff, 0xff, // call recursively
        0xff, 0xc0, 0xc3, // done: inc eax; ret
    ]);
    v.limit = 100_000;
    v.tier2 = Some(Box::new(Flow::new(0)));
    for _ in 0..2 {
        let before = v.returns;
        assert_eq!(v.run(), Ok(3072));
        assert!(v.returns - before < 10);
        assert_eq!(v.cpu.gpr[4], v.image.stack + 8);
    }
}

#[test]
fn vm_bail_reexecutes_code_store_once_and_revokes_the_old_target() {
    let mut v = crate::tests::vm(&[
        0xe8, 13, 0, 0, 0, // call function
        0xc6, 0x05, 7, 0, 0, 0, 42, // mov byte [function+1],42
        0xe8, 1, 0, 0, 0,    // call function
        0xc3, // ret
        0xb8, 1, 0, 0, 0, 0xc3, // function: mov eax,1; ret
    ]);
    v.tier2 = Some(Box::new(Flow::new(0)));
    assert_eq!(v.run(), Ok(42));
    assert_eq!(v.image.mem[4096 + 19], 42);
    assert_ne!(v.tier2.as_ref().unwrap().epoch, 0);
}

#[test]
#[ignore = "ARM64 warm loop timing"]
fn loop_timing() {
    use std::time::Instant;
    const N: u64 = 500_000;
    let mut code = vec![0xb9];
    code.extend((N as u32).to_le_bytes());
    code.extend([0x31, 0xc0, 0x01, 0xc8, 0xff, 0xc9, 0x75, 0xfa, 0xc3]);
    let expected = (N * (N + 1) / 2) as u32 as u64;
    for eager in [false, true] {
        let setup = Instant::now();
        let mut v = crate::tests::vm(&code);
        v.limit = 50_000_000;
        v.tier2 = eager.then(|| Box::new(Flow::new(0)));
        let setup = setup.elapsed();
        let cold = Instant::now();
        assert_eq!(v.run(), Ok(expected));
        let cold = cold.elapsed();
        let mut times = std::array::from_fn::<_, 15, _>(|_| {
            let start = Instant::now();
            assert_eq!(v.run(), Ok(expected));
            start.elapsed()
        });
        times.sort_unstable();
        println!(
            "eager={eager} setup={setup:?} cold={cold:?} warm_ns_per_iter={:.3} result={expected:#x}",
            times[7].as_nanos() as f64 / N as f64
        );
    }
}

#[test]
fn bailout_before_first_instruction_keeps_its_budget() {
    let mut f = Flow::new(0);
    f.add(emit(A, &[], Direct(B)));
    f.add(emit(B, &[], Bail(B)));
    let mut cpu = state();
    cpu.remaining = 2;
    assert_eq!(f.enter(A, &mut cpu, 1, true), B);
    assert_eq!(cpu.remaining, 1);
    assert!(f.cache.threads[&1].bailout().is_some());
}

#[test]
fn conditional_and_unconditional_displacements_are_signed() {
    let pc = 1usize << 30;
    for (op, span) in [
        (0x5400000b, 1 << 20),
        (0x14000000, 1 << 27),
        (0xb5000008, 1 << 20),
        (0x37f80008, 1 << 15),
    ] {
        assert!(branch(op, pc, pc + span).is_none());
        assert!(branch(op, pc, pc - span - 4).is_none());
        assert!(branch(op, pc, pc + span - 4).is_some());
        assert!(branch(op, pc, pc - span).is_some());
        assert_eq!(branch(branch(op, pc, pc - span).unwrap(), pc, pc), Some(op));
    }
}

#[test]
fn last_slot_stops_at_an_interior_conditional() {
    let mut v = crate::tests::vm(&[
        0x74, 5, // je ret, not taken
        0xb8, 1, 0, 0, 0, // mov eax,1
        0xc3,
    ]);
    v.tier2 = Some(Box::new(Flow::new(0)));
    v.limit = 1;
    assert_eq!(v.run().unwrap_err(), "dispatch limit");
    assert_eq!((v.ip, v.blocks, v.cpu.gpr[0]), (v.image.entry + 2, 1, 0));
}

#[test]
fn guard_retry_keeps_the_completed_prefix_on_a_real_fault() {
    let mut v = crate::tests::vm(&[0x90, 0x48, 0x8b, 0x03, 0xc3]); // nop; mov rax,[rbx]; ret
    v.tier2 = Some(Box::new(Flow::new(0)));
    v.cpu.gpr[3] = 1;
    assert!(v.run().unwrap_err().contains("memory access"));
    assert_eq!((v.ip, v.cpu.fault), (v.image.entry + 1, 1));
    assert_eq!((v.steps, v.cpu.steps, v.cpu.completed), (1, 0, 1));
}

#[test]
fn tier_two_reports_publications_and_preserves_baseline_observation_modes() {
    for mode in 0..=3 {
        let mut v = crate::tests::vm(&[0xb8, 42, 0, 0, 0, 0xc3]);
        v.tier2 = Some(Box::new(Flow::new(0)));
        match mode {
            1 => v.enable_profile(),
            2 => v.split_stores = true,
            3 => v.recent = Some(Box::default()),
            _ => {}
        }
        assert_eq!(v.run(), Ok(42));
        assert_eq!(v.run(), Ok(42));
        assert_eq!((v.compiled, v.pages.mappings), (1, 1));
        assert_eq!(
            v.tier2.as_ref().unwrap().cache.regions.len(),
            usize::from(mode == 0)
        );
    }
}

#[test]
fn non_memory_retry_reports_its_own_prefix() {
    let mut f = Flow::new(0);
    let mut region = Emit {
        ip: A,
        count: 3,
        ..Default::default()
    };
    region.exit(Bail(A + 7), None);
    region.count = 5;
    region.exit(Direct(B), None);
    f.add(region);
    let mut cpu = state();
    assert_eq!(f.enter(A, &mut cpu, 1, true), A + 7);
    assert_eq!(f.cache.threads[&1].bailout(), Some(3));
}

#[test]
fn detached_promotion_revalidates_before_publication() {
    let mut vm = crate::tests::vm(&[0xb8, 42, 0, 0, 0, 0xc3]);
    let ip = vm.image.entry;
    vm.ip = ip;
    vm.tier2 = Some(Box::new(Flow::new(0)));
    let prepare = |vm: &mut crate::vm::Vm<'_>| {
        vm.tier2
            .as_mut()
            .unwrap()
            .promotion_job(&vm.image, ip, &mut vm.table)
            .unwrap()
    };
    let job = prepare(&mut vm);
    let offset = vm.image.offset(ip, 1).unwrap();
    vm.image.mem[offset + 1] = 43;
    job()(&mut vm).unwrap();
    assert!(!vm.tier2.as_ref().unwrap().cache.regions.contains_key(&ip));
    prepare(&mut vm)()(&mut vm).unwrap();
    assert!(vm.tier2.as_ref().unwrap().cache.regions.contains_key(&ip));
    assert_eq!(vm.run(), Ok(43));
}

#[test]
fn repeated_page_invalidations_deduplicate_regions_and_overflow_conservatively() {
    let mut v = crate::tests::vm(&[0xc3]);
    let mut peer = crate::native::Dispatch::new();
    let mut f = Flow::new(0);
    f.refresh(&v.image, &mut v.table);
    let size = crate::pe::arena::page_size() as u64;
    let page = v.image.stack & !(size - 1);
    let mut invalidate = || {
        assert!(peer.track(&v.image, page..page + 1));
        v.image.code_watch().invalidate_code(page..page + 1);
    };
    for (ip, source) in [
        (A, Source::Span(page - 1, 2)),
        (B, vec![(page, vec![0; 4097])].into()),
        (C, Source::Span(C, 1)),
    ] {
        let e = emit(ip, &[], Direct(D));
        let code = link::publish(&mut f.pages, ip, &e, &mut f.cache.sites).unwrap();
        f.cache.install(ip, Region { code, source }).unwrap();
    }
    for _ in 0..16 {
        invalidate();
    }
    f.refresh(&v.image, &mut v.table);
    assert_eq!(f.cache.regions.keys().copied().collect::<Vec<_>>(), [C]);
    assert_eq!(f.cache.holders.len(), 1);
    for _ in 0..17 {
        invalidate();
    }
    f.refresh(&v.image, &mut v.table);
    assert!(f.cache.regions.is_empty() && f.cache.holders.is_empty());
}

#[test]
fn rearmed_peer_page_only_retires_overlapping_regions() {
    let mut vm = crate::tests::vm(&[0xb8, 42, 0, 0, 0, 0xc3]);
    let entry = vm.image.entry;
    let page = (vm.image.stack - 8192) & !4095;
    vm.image.exec.push(page..page + 4096);
    vm.image.put64(page, 0xc30000002ab8).unwrap();
    vm.tier2 = Some(Box::new(Flow::new(0)));
    for ip in [entry, page] {
        vm.ip = ip;
        let job = vm
            .tier2
            .as_mut()
            .unwrap()
            .promotion_job(&vm.image, ip, &mut vm.table)
            .unwrap();
        job()(&mut vm).unwrap();
    }
    let flow = vm.tier2.as_mut().unwrap();
    assert_eq!(flow.cache.regions.len(), 2);
    vm.image.put64(page, 0xc30000002bb8).unwrap();
    let mut peer = crate::native::Dispatch::new();
    assert!(peer.track(&vm.image, page..page + 8));
    flow.refresh(&vm.image, &mut vm.table);
    assert!(flow.cache.regions.contains_key(&entry));
    assert!(!flow.cache.regions.contains_key(&page));
}

#[test]
fn prediction_stack_crosses_dispatch_and_keeps_outer_return_after_ret_imm() {
    // The inner function pops two arguments. No table entry for C/B.
    let mut f = Flow::new(0);
    let mut cpu = state();
    for (ip, target, ret, push) in [(A, D, B, 0xd100218c), (D, D + 16, C, 0xd100618c)] {
        let mut call = vec![push]; // sub x12,x12,#8 or #24
        immediate(&mut call, 1, ret);
        f.add(emit(
            ip,
            &call,
            Call {
                target: Some(target),
                ret,
            },
        ));
    }
    f.add(emit(B, &[0x91000508], Direct(D + 64)));
    f.add(emit(C, &[0xaa0903e0, 0x9100218c], Return)); // add x12,x12,#8
    cpu.gpr[1] = B;
    cpu.gpr[2] = C;
    assert_eq!(f.enter(A, &mut cpu, 1, true), D + 16);
    // Resizing the site's storage must retain both pending predictions.
    f.add(emit(D + 32, &[0xaa0803e0], Indirect));
    f.add(emit(D + 16, &[0xaa0a03e0, 0x9100618c], Return)); // add x12,x12,#24
    let stack = cpu.gpr[4];
    assert_eq!(f.enter(D + 16, &mut cpu, 2, true), C);
    cpu.gpr[4] = stack;
    assert_eq!(f.enter(D + 16, &mut cpu, 1, true), D + 64);
    assert_eq!(cpu.gpr[4], state().gpr[4]);
    assert_eq!(cpu.gpr[0], state().gpr[0] + 1);
    assert_eq!(cpu.nzcv, state().nzcv);
    assert_eq!(cpu.parity, state().parity);
}

#[test]
fn all_four_virtual_call_targets_survive_backing_table_eviction() {
    let mut f = Flow::new(0);
    let mut cpu = state();
    let mut call = vec![0xaa0803e0];
    immediate(&mut call, 1, C);
    f.add(emit(
        A,
        &call,
        Call {
            target: None,
            ret: C,
        },
    ));
    let targets = [B, B + 64, B + 128, B + 192];
    for ip in targets {
        f.add(emit(ip, &[], Direct(D)));
        assert_eq!(f.enter(ip, &mut cpu, 1, true), D);
        cpu.gpr[0] = ip;
        assert_eq!(f.enter(A, &mut cpu, 1, true), D);
        let collision = ip ^ 0x1001;
        f.add(emit(collision, &[], Direct(D)));
        assert_eq!(f.enter(collision, &mut cpu, 1, true), D);
    }
    for ip in targets {
        cpu.gpr[0] = ip;
        assert_eq!(f.enter(A, &mut cpu, 1, true), D);
    }
    f.cache.invalidate(B).unwrap();
    cpu.gpr[0] = B;
    assert_eq!(f.enter(A, &mut cpu, 1, true), B);
    assert_eq!(cpu.nzcv, state().nzcv);
}

mod doubles;
mod programs;
mod stops;
mod transfers;

#[test]
fn shared_jump_thunks_follow_the_current_target_after_imports() {
    for (bytes, r) in [(&[0xff, 0xe0][..], 0), (&[0x41, 0xff, 0xe3][..], 11)] {
        let mut vm = crate::tests::vm(bytes);
        let ip = vm.image.entry;
        let mut f = Flow::new(64);
        f.native_successor(ip);
        vm.cpu.gpr[r] = crate::pe::IMPORTS + 8;
        assert!(f.route_import(ip, &vm.image, &vm.cpu));
        vm.cpu.gpr[r] = ip + 0x20;
        assert!(!f.route_import(ip, &vm.image, &vm.cpu));
        assert!(!f.native_import(ip));
    }
}

#[test]
fn hot_baseline_samples_cover_the_continuation_without_single_stepping() {
    let mut f = Flow::new(64);
    let mut cpu = state();
    cpu.remaining = 0;
    f.fallback(A, B, &mut cpu, 63, 63);
    assert_eq!(f.slice(A, 100_000), 16);
    assert_eq!(f.slice(B, 100_000), 64);
    f.fallback(A, B, &mut cpu, 64, 64);
    assert_eq!(f.slice(B, 100_000), 4096);
    assert_eq!(f.slice(B, 1), 1);
    assert_eq!(f.slice(B, 0), 0);
    f.cache.hits.insert(B, u64::MAX);
    assert_eq!(f.slice(B, 100_000), 100_000);
}

#[test]
fn a_relay_brings_back_only_what_runs_and_keeps_the_result() {
    // Two loops, and the second one no longer runs after the relay.
    let mut v = crate::tests::vm(&[
        0xb9, 100, 0, 0, 0, 0x31, 0xc0, 0x01, 0xc8, 0xff, 0xc9, 0x75, 0xfa, 0xc3,
    ]);
    v.tier2 = Some(Box::new(Flow::new(0)));
    assert_eq!(v.run(), Ok(5050));
    let flow = v.tier2.as_mut().unwrap();
    let before: Vec<_> = flow.cache.regions.keys().copied().collect();
    assert!(before.len() > 1);
    let idle = 0x1234_5000;
    flow.add(emit(idle, &[], Return));
    flow.relay();
    v.table.clear_bridge();
    let flow = v.tier2.as_ref().unwrap();
    assert!(flow.cache.regions.is_empty() && flow.cache.incoming.is_empty());
    assert!(before.iter().all(|ip| flow.cache.hits[ip] == 1));
    assert_eq!(v.run(), Ok(5050));
    let flow = v.tier2.as_ref().unwrap();
    assert!(before.iter().all(|ip| flow.cache.regions.contains_key(ip)));
    assert!(!flow.cache.regions.contains_key(&idle));
}

#[test]
fn a_relay_places_a_block_before_what_it_calls() {
    // call f; mov ecx,eax; call f; add eax,ecx; ret
    // f: mov edx,3; xor eax,eax; l: add eax,7; dec edx; jnz l; ret
    let mut v = crate::tests::vm(&[
        0xe8, 10, 0, 0, 0, 0x89, 0xc1, 0xe8, 3, 0, 0, 0, 0x01, 0xc8, 0xc3, 0xba, 3, 0, 0, 0, 0x31,
        0xc0, 0x83, 0xc0, 7, 0xff, 0xca, 0x75, 0xf9, 0xc3,
    ]);
    v.tier2 = Some(Box::new(Flow::new(0)));
    assert_eq!(v.run(), Ok(42));
    let start = v.image.entry;
    let at = |v: &crate::vm::Vm, ip: u64| {
        v.tier2.as_ref().unwrap().cache.regions[&(start + ip)]
            .code
            .pc(true)
    };
    assert!(at(&v, 15) < at(&v, 5)); // In the order they first ran.
    v.tier2.as_mut().unwrap().relay();
    v.table.clear_bridge();
    assert_eq!(v.run(), Ok(42));
    assert!(at(&v, 0) < at(&v, 5) && at(&v, 5) < at(&v, 12));
    assert!(at(&v, 12) < at(&v, 15));
}

#[test]
fn flags_for_the_way_back_leave_the_stack_base_alone() {
    // setne al; mov edx,[rsp-16]; mov [rsp-24],edx; dec ecx; jne A;
    // sub ebx,1; jne A; ret
    let code =
        b"\x0f\x95\xc0\x8b\x54\x24\xf0\x89\x54\x24\xe8\xff\xc9\x75\xf1\x83\xeb\x01\x75\xec\xc3";
    let mut stack = [0u64; 64];
    let start = stack.as_mut_ptr() as u64;
    let fetch = |ip: u64| Some(code.get((ip - A) as usize..)?.to_vec());
    // Only the second branch is part of the region. The first one has to tell
    // the start whether ECX is zero, and builds that on its way there.
    PRUNE.set(true);
    let mut e = memory::with_bounds((start, start + 512), || {
        with_unbounded(true, || compile(A, fetch, |ip, _| ip == A + 18))
    })
    .unwrap();
    PRUNE.set(false);
    e.ip = A;
    assert!(e.stable_stack != 0 && e.host_stack && e.tail != 0);
    let mut f = Flow::new(0);
    f.unbounded = true;
    f.add(e);
    let mut cpu = state();
    cpu.gpr[4] = start + 256;
    (cpu.gpr[1], cpu.gpr[3]) = (3, 1);
    stack[30] = 0x1234_5678;
    assert_eq!(f.enter(A, &mut cpu, 1, true), A + 20);
    assert_eq!(cpu.gpr[0], state().gpr[0] & !0xff | 1);
    assert_eq!(cpu.gpr[1..4], [0, 0x1234_5678, 0]);
    assert_eq!((stack[29], cpu.trap), (0x1234_5678, 0));
}

#[test]
fn a_side_exit_reaches_over_the_longest_region() {
    let mut data = [0u64; 64];
    data[32] = D;
    let at = data.as_mut_ptr() as u64;
    // The value of ECX that leaves, and the flags that have a meaning there.
    let branches: [(&[u8], u64, u64, u64); 3] = [
        (b"\xf6\xc1\x08\x0f\x84", 0, 0xc5, 0x44), // test cl,8; je
        (b"\x0f\xba\xe1\x03\x0f\x83", 0, 1, 0),   // bt ecx,3; jae
        (b"\x83\xf9\x08\x0f\x8a", 8, 0xc5, 0x44), // cmp ecx,8; jp
    ];
    for (branch, value, mask, flags) in branches {
        // Nobody reads the flags there, or everybody may.
        for end in [&b"\x31\xd2\xc3"[..], b"\x9c"] {
            // psraw mm0,[rdi+8] is among the longest of the common ones.
            let body = [&b"\x0f\xe1\x47\x08".repeat(120)[..], b"\x31\xd2\xc3"].concat();
            let mut code = branch.to_vec();
            code.extend((body.len() as u32).to_le_bytes());
            code.extend(body);
            let exit = A + code.len() as u64;
            code.extend(end);
            let fetch = |ip: u64| Some(code.get((ip - A) as usize..)?.to_vec());
            PRUNE.set(true);
            let e = memory::concurrent(|| with_unbounded(true, || compile(A, fetch, |_, _| false)));
            PRUNE.set(false);
            let mut e = e.unwrap();
            assert!(e.words.len() > 8192);
            e.ip = A;
            let mut f = Flow::new(0);
            f.unbounded = true;
            f.add(e);
            for ecx in [0, 8] {
                let mut cpu = state();
                (cpu.gpr[1], cpu.gpr[4], cpu.gpr[7]) = (ecx, at + 256, at);
                let next = f.enter(A, &mut cpu, 1, true);
                assert_eq!((next, cpu.trap), (if ecx == value { exit } else { D }, 0));
                assert!(ecx != value || end.len() > 1 || cpu.flags() & mask == flags);
            }
        }
    }
}

#[test]
fn a_region_takes_little_and_keeps_its_only_span() {
    let mut f = Flow::new(0);
    let e = emit(A, &[], Direct(B));
    let code = link::publish(&mut f.pages, A, &e, &mut f.cache.sites).unwrap();
    let region = Region {
        code,
        source: Source::watched(vec![(A, vec![0xc3])]),
    };
    assert!(matches!(region.source, Source::Span(A, 1)));
    let mut pages = vec![];
    region.for_each_page(|page| pages.push(page));
    assert_eq!(pages, [A >> 12]);
    assert_eq!(region.code.end(), relay::End::To(B));
    assert!(size_of::<Region>() <= 80, "{}", size_of::<Region>());
}

#[test]
fn a_watched_region_tracks_each_page_once_and_removes_it_on_invalidation() {
    let mut f = Flow::new(0);
    let ip = A + 4095;
    for spans in [
        vec![(ip, vec![0; 2])],
        vec![(ip, vec![0; 2]), (A, vec![0; 9]), (ip + 7, vec![0; 3])],
    ] {
        let e = emit(ip, &[], Direct(B));
        let code = link::publish(&mut f.pages, ip, &e, &mut f.cache.sites).unwrap();
        let source = Source::watched(spans);
        f.cache.install(ip, Region { code, source }).unwrap();
        assert_eq!(f.cache.holders.len(), 2);
        for page in [A >> 12, (A >> 12) + 1] {
            assert_eq!(f.cache.holders[&page], [ip]);
        }
        f.cache.invalidate(ip).unwrap();
        assert!(f.cache.holders.is_empty());
    }
}

#[test]
fn an_installed_region_needs_no_count_and_stays_hot() {
    let mut v = crate::tests::vm(&[0xb8, 42, 0, 0, 0, 0xc3]);
    let ip = v.image.entry;
    v.tier2 = Some(Box::new(Flow::new(0)));
    assert_eq!(v.run(), Ok(42));
    let flow = v.tier2.as_mut().unwrap();
    assert!(flow.cache.regions.contains_key(&ip));
    assert!(!flow.cache.hits.contains_key(&ip));
    flow.threshold = 64;
    assert_eq!(flow.slice(ip, 100_000), 4096);
    flow.cache.invalidate(ip).unwrap();
    assert_eq!(flow.slice(ip, 100_000), 64);
    // Those that must stay in the baseline are still known.
    flow.cache.hits.insert(ip, u64::MAX);
    assert!(flow.baseline_only(ip));
}

#[test]
fn a_call_site_takes_one_pair_in_each_thread() {
    let mut f = Flow::new(0);
    let mut state = link::Thread::default();
    let e = emit(A, &[], Return);
    let code = link::publish(&mut f.pages, A, &e, &mut f.cache.sites).unwrap();
    state.prepare(0, A, code.pc(true));
    let empty = state.ways().count();
    state.prepare(1000, A, code.pc(true));
    assert_eq!(state.ways().count(), empty + 1000);
}

#[test]
fn watched_sources_keep_ranges_without_the_compiler_buffers() {
    let source = Source::watched(vec![(A, vec![0; 10]), (C, vec![1; 8])]);
    assert_eq!(source.ranges().collect::<Vec<_>>(), [A..A + 10, C..C + 8]);
    assert!(!source.valid(&crate::tests::vm(&[0xc3]).image));
    assert!(matches!(source, Source::Pair { .. }));
    assert!(matches!(
        Source::watched(vec![(A, vec![0; 10])]),
        Source::Span(A, 10)
    ));
}
#[test]
fn incoming_links_use_one_head_per_target() {
    let mut f = Flow::new(0);
    f.add(emit(A, &[], Direct(C)));
    f.add(emit(B, &[], Direct(C)));
    assert_eq!(size_of_val(&f.cache.incoming[&C]), 8);
    f.add(emit(C, &[], Direct(D)));
    f.cache.invalidate(A).unwrap();
    f.cache.invalidate(C).unwrap();
    assert_eq!(f.enter(B, &mut state(), 1, true), C);
    f.add(emit(C, &[], Direct(D)));
    assert_eq!(f.enter(B, &mut state(), 1, true), D);
    f.cache.invalidate(B).unwrap();
    assert!(!f.cache.incoming.contains_key(&C));
}
#[test]
fn a_long_flight_is_not_eight_hot_continuations() {
    let mut f = Flow::new(64);
    let once = [A, B, C, D, A + 4, B + 4, C + 4, D + 4];
    f.lane_stop(None, &once, 1000);
    assert!(f.wanted.is_empty());
    f.lane_stop(None, &[A; 8], 1000);
    assert_eq!(f.wanted, [A]);
}

#[test]
fn the_crossings_before_a_promotion_can_be_chosen() {
    for wanted in [1, 4, 8, 16] {
        let mut f = Flow::new(64);
        f.crossings = wanted;
        // Another block of the same slot starts to count again.
        let other = A ^ (1 << 14 | 1);
        for _ in 1..wanted {
            f.lane_stop(None, &[A], 1);
        }
        assert!(f.wanted.is_empty(), "{wanted}");
        if wanted > 1 {
            f.lane_stop(None, &[other], 1);
            for _ in 1..wanted {
                f.lane_stop(None, &[A], 1);
            }
            assert!(f.wanted.is_empty(), "{wanted}");
        }
        f.lane_stop(None, &[A], 1);
        assert_eq!(f.wanted, [A], "{wanted}");
    }
}

#[test]
fn one_off_continuations_never_grow_the_hit_table() {
    let mut f = Flow::new(64);
    for i in 1..=125000 {
        f.lane_stop(
            None,
            &std::array::from_fn::<u64, 8, _>(|j| 8 * i + j as u64),
            1000,
        );
    }
    assert!(f.cache.hits.is_empty());
    assert!(f.cache.crossings.capacity() <= 16384);
    f.lane_stop(None, &[A; 8], 1000);
    assert_eq!(f.wanted, [A]);
}

#[test]
fn watched_ranges_merge_lookahead_without_filling_gaps_or_truncating() {
    assert_eq!(size_of::<Source>(), 16);
    let source = Source::watched(vec![
        (C, vec![1; 255]),
        (A + 8, vec![1; 12]),
        (A, vec![1; 10]),
        (A + 1, vec![1; 3]),
        (A + 20, vec![1; 2]),
        (B, vec![]),
    ]);
    assert!(matches!(source, Source::Pair { .. }));
    assert_eq!(source.ranges().collect::<Vec<_>>(), [A..A + 22, C..C + 255]);
    for (delta, n) in [(u32::MAX as u64, 255), (1 << 32, 1), (4096, 256)] {
        let other = A + delta;
        let source = Source::watched(vec![(other, vec![0; n]), (A, vec![1; 1])]);
        assert_eq!(
            source.ranges().collect::<Vec<_>>(),
            [A..A + 1, other..other + n as u64]
        );
        assert_eq!(
            matches!(source, Source::Spans(_)),
            delta > u32::MAX as u64 || n > 255
        );
    }
    assert_eq!(Source::watched(vec![(A, vec![])]).ranges().count(), 0);
}
