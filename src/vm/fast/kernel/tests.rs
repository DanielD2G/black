use super::*;
use crate::vm::fast::Threads;

fn call(sys: &mut System, image: &mut Image, op: &str, args: &[u64]) -> u64 {
    let mut cpu = Cpu::default();
    cpu.gpr[4] = image.stack;
    for (reg, &v) in [1, 2, 8, 9].into_iter().zip(args) {
        cpu.gpr[reg] = v;
    }
    sys.call(&format!("kernel32.dll!{op}"), &mut cpu, image, false, b"")
        .unwrap();
    cpu.gpr[0]
}

fn fast(cpu: &mut Cpu, op: &str, args: &[u64]) -> Option<u64> {
    for (reg, &v) in [1, 2, 8, 9].into_iter().zip(args) {
        cpu.gpr[reg] = v;
    }
    let before = cpu.clone();
    let handler = crate::vm::fast::resolve(&format!("kernel32.dll!{op}")).unwrap();
    if handler(cpu) == 0 {
        assert_eq!(cpu.gpr[4], before.gpr[4]);
        Some(cpu.gpr[0])
    } else {
        assert_eq!(cpu, &before);
        None
    }
}

#[test]
fn native_and_dispatch_share_inline_expanded_and_fiber_slots() {
    let mut image = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&image);
    let mut threads = Threads::default();
    let mut cpu = Cpu::default();
    threads.prepare(&mut cpu, &mut sys, &mut image);
    assert_eq!(fast(&mut cpu, "NtCurrentTeb", &[]), Some(image.teb));
    assert_eq!(
        fast(&mut cpu, "GetCurrentThreadId", &[]),
        Some(image.tid as u64)
    );
    assert_eq!(
        fast(&mut cpu, "GetCurrentProcessId", &[]),
        Some(sys.process_id().into())
    );
    assert_eq!(
        fast(&mut cpu, "GetThreadId", &[u64::MAX - 1]),
        Some(image.tid as u64)
    );
    assert_eq!(
        fast(&mut cpu, "GetProcessId", &[u64::MAX]),
        Some(sys.process_id().into())
    );
    assert_eq!(fast(&mut cpu, "GetThreadId", &[0]), None);
    cpu.processor = 5;
    assert_eq!(fast(&mut cpu, "GetCurrentProcessorNumber", &[]), Some(5));
    let out = image.stack - 64;
    assert_eq!(
        fast(&mut cpu, "GetCurrentProcessorNumberEx", &[out]),
        Some(0)
    );
    assert_eq!(image.read64(out).unwrap() as u32, 5 << 16);
    assert!(resolve("wrong.dll!GetCurrentThreadId").is_none());
    assert!(resolve("api-ms-win-core-fibers-l1-1-0.dll!FlsGetValue").is_some());

    for prefix in ["Tls", "Fls"] {
        let invoke = |suffix: &str| format!("{prefix}{suffix}");
        let id = call(&mut sys, &mut image, &invoke("Alloc"), &[]);
        assert_eq!(fast(&mut cpu, &invoke("SetValue"), &[id, 99]), Some(1));
        assert_eq!(call(&mut sys, &mut image, &invoke("GetValue"), &[id]), 99);
        assert_eq!(
            call(&mut sys, &mut image, &invoke("SetValue"), &[id, 77]),
            1
        );
        assert_eq!(fast(&mut cpu, "SetLastError", &[73]), Some(0));
        assert_eq!(fast(&mut cpu, &invoke("GetValue2"), &[id]), Some(77));
        assert_eq!(call(&mut sys, &mut image, "GetLastError", &[]), 73);
        assert_eq!(fast(&mut cpu, &invoke("GetValue"), &[id]), Some(77));
        assert_eq!(fast(&mut cpu, "GetLastError", &[]), Some(0));
        assert_eq!(call(&mut sys, &mut image, &invoke("Free"), &[id]), 1);
        assert_eq!(fast(&mut cpu, &invoke("SetValue"), &[id, 55]), None);
        assert_eq!(call(&mut sys, &mut image, &invoke("Alloc"), &[]), id);
        assert_eq!(fast(&mut cpu, &invoke("GetValue"), &[id]), Some(0));
    }
    for id in 2..=64 {
        assert_eq!(call(&mut sys, &mut image, "TlsAlloc", &[]), id);
    }
    assert_eq!(fast(&mut cpu, "TlsSetValue", &[64, 33]), None);
    assert_eq!(call(&mut sys, &mut image, "TlsSetValue", &[64, 33]), 1);
    threads.prepare(&mut cpu, &mut sys, &mut image);
    assert_eq!(fast(&mut cpu, "TlsGetValue2", &[64]), Some(33));
    assert_eq!(fast(&mut cpu, "TlsSetValue", &[64, 11]), Some(1));
    assert_eq!(call(&mut sys, &mut image, "TlsGetValue", &[64]), 11);
}

#[test]
fn contended_release_and_condition_signal_defer_without_guest_effects() {
    let mut image = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&image);
    let mut threads = Threads::default();
    let mut cpu = Cpu::default();
    let a = image.stack - 256;
    let cv = a + 64;
    call(&mut sys, &mut image, "InitializeCriticalSection", &[a]);
    threads.prepare(&mut cpu, &mut sys, &mut image);
    assert_eq!(fast(&mut cpu, "EnterCriticalSection", &[a]), Some(1));
    assert_eq!(
        call(&mut sys, &mut image, "TryEnterCriticalSection", &[a]),
        1
    );
    assert_eq!(image.read64(a + 8), Ok((2 << 32) | 1));
    assert_eq!(fast(&mut cpu, "LeaveCriticalSection", &[a]), Some(1));
    image.tid = 2;
    call(&mut sys, &mut image, "EnterCriticalSection", &[a]);
    let wait = sys.sync.pending.take().unwrap();
    image.tid = 1;
    assert_eq!(fast(&mut cpu, "EnterCriticalSection", &[a]), Some(1));
    assert_eq!(fast(&mut cpu, "LeaveCriticalSection", &[a]), Some(1));
    assert_eq!(fast(&mut cpu, "LeaveCriticalSection", &[a]), None);
    assert_eq!(image.read64(a + 16), Ok(1));
    call(&mut sys, &mut image, "LeaveCriticalSection", &[a]);
    assert!(std::mem::take(&mut sys.sync.wake));
    assert_eq!(sys.poll_wait(&mut image, 2, &wait), Ok(Some(1)));
    image.tid = 2;
    call(
        &mut sys,
        &mut image,
        "SleepConditionVariableCS",
        &[cv, a, u32::MAX as u64],
    );
    let wait = sys.sync.pending.take().unwrap();
    assert_eq!(fast(&mut cpu, "WakeConditionVariable", &[cv]), None);
    cpu.concurrent = 1;
    // A parallel wake can commit even before the dispatcher attaches a parker.
    assert_eq!(fast(&mut cpu, "WakeConditionVariable", &[cv]), Some(0));
    assert!(wait.notified());
    wait.subscribe(&Arc::default());
    cpu.concurrent = 0;
    assert_eq!(sys.poll_wait(&mut image, 2, &wait), Ok(Some(1)));
    assert_eq!(fast(&mut cpu, "WakeAllConditionVariable", &[cv]), Some(0));
    assert_eq!(fast(&mut cpu, "TryEnterCriticalSection", &[a]), Some(0));
    assert_eq!(fast(&mut cpu, "EnterCriticalSection", &[a]), None);
    call(&mut sys, &mut image, "LeaveCriticalSection", &[a]);
    assert_eq!(image.read64(a + 8), Ok(u32::MAX as u64));
}

#[test]
fn idle_and_initialized_calls_require_valid_outputs_before_committing() {
    let mut image = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&image);
    let mut threads = Threads::default();
    let mut cpu = Cpu::default();
    threads.prepare(&mut cpu, &mut sys, &mut image);
    let a = image.stack - 256;
    let pending = a + 8;
    let out = a + 16;
    image.put64(pending, u64::MAX).unwrap();
    assert_eq!(fast(&mut cpu, "InitOnceExecuteOnce", &[a, 1, 0, out]), None);
    image.put64(a, 0x1002).unwrap();
    assert_eq!(
        fast(&mut cpu, "InitOnceBeginInitialize", &[a, 1, pending, 1]),
        None
    );
    assert_eq!(image.read64(pending), Ok(u64::MAX));
    assert_eq!(
        fast(&mut cpu, "InitOnceBeginInitialize", &[a, 1, pending, out]),
        Some(1)
    );
    assert_eq!(image.read64(pending), Ok(0xffff_ffff_0000_0000));
    assert_eq!(image.read64(out), Ok(0x1000));
    let start = sys.counter();
    assert_eq!(fast(&mut cpu, "QueryPerformanceCounter", &[out]), Some(1));
    assert!((start..=sys.counter()).contains(&image.read64(out).unwrap()));
    assert_eq!(fast(&mut cpu, "QueryPerformanceFrequency", &[out]), Some(1));
    assert_eq!(image.read64(out), Ok(1_000_000_000));
    assert_eq!(fast(&mut cpu, "InterlockedIncrement", &[out + 1]), None);
    assert_eq!(
        fast(&mut cpu, "InterlockedExchangeAdd64", &[out, 2]),
        Some(1_000_000_000)
    );
    assert_eq!(
        call(
            &mut sys,
            &mut image,
            "InterlockedCompareExchange",
            &[out, 77, 1_000_000_002]
        ),
        1_000_000_002
    );
    assert_eq!(image.read64(out), Ok(77));
}

#[test]
fn eight_native_workers_share_guest_words() {
    use std::sync::atomic::AtomicU64;
    let mem = [const { AtomicU64::new(0) }; 8];
    let gate = std::sync::Barrier::new(8);
    let waiters = Arc::new(Waiters::default());
    let base = 0x1000;
    std::thread::scope(|scope| {
        for tid in 1..=8 {
            let gate = &gate;
            let waiters = waiters.clone();
            let mem = &mem;
            scope.spawn(move || {
                let mut s = State {
                    waiters: Some(waiters),
                    tid,
                    ..Default::default()
                };
                let mut cpu = Cpu {
                    concurrent: 1,
                    ..Default::default()
                };
                cpu.fast.mem = mem.as_ptr() as usize;
                cpu.fast.base = base;
                cpu.fast.len = size_of_val(mem);
                cpu.fast.kernel = std::ptr::from_mut(&mut s) as usize;
                gate.wait();
                for _ in 0..2000 {
                    for (enter, leave, at, idx) in [
                        (
                            lock::<true, false, false, false> as Handler,
                            lock::<true, false, true, false> as Handler,
                            base,
                            4,
                        ),
                        (
                            lock::<false, false, false, false>,
                            lock::<false, false, true, false>,
                            base + 24,
                            5,
                        ),
                    ] {
                        cpu.gpr[1] = at;
                        assert_eq!(enter(&mut cpu), 0);
                        let n = mem[idx].load(Relaxed);
                        mem[idx].store(n + 1, Relaxed);
                        assert_eq!(leave(&mut cpu), 0);
                    }
                    cpu.gpr[1] = base + 48;
                    assert_eq!(interlock::<8>(&mut cpu, Op::Increment), 0);
                }
            });
        }
    });
    for n in &mem[4..7] {
        assert_eq!(n.load(Relaxed), 16000);
    }
    assert_eq!(mem[1].load(Relaxed), u32::MAX as u64);
    assert_eq!(mem[2].load(Relaxed) | mem[3].load(Relaxed), 0);
}

#[test]
fn guest_slist_and_128_bit_exchange_publish_both_words() {
    let mut image = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&image);
    let mut threads = Threads::default();
    let mut cpu = Cpu::default();
    threads.prepare(&mut cpu, &mut sys, &mut image);
    let a = (image.stack - 256) & !15;
    let (first, second) = (a + 16, a + 32);
    call(&mut sys, &mut image, "InitializeSListHead", &[a]);
    assert_eq!(
        fast(&mut cpu, "InterlockedPushEntrySList", &[a, first]),
        Some(0)
    );
    assert_eq!(
        call(
            &mut sys,
            &mut image,
            "InterlockedPushEntrySList",
            &[a, second]
        ),
        first
    );
    assert_eq!(fast(&mut cpu, "QueryDepthSList", &[a]), Some(2));
    assert_eq!(image.read64(second), Ok(first));
    assert_eq!(
        fast(&mut cpu, "InterlockedPopEntrySList", &[a]),
        Some(second)
    );
    assert_eq!(
        call(&mut sys, &mut image, "InterlockedFlushSList", &[a]),
        first
    );
    assert_eq!(fast(&mut cpu, "InterlockedFlushSList", &[a]), Some(0));
    assert_eq!(image.read64(a), Ok(4 << 16));
    assert_eq!(image.read64(a + 8), Ok(0));
    let args = [a, 333, 222, second];
    assert_eq!(
        fast(&mut cpu, "InterlockedCompareExchange128", &args),
        Some(0)
    );
    assert_eq!(image.read64(second), Ok(4 << 16));
    assert_eq!(
        fast(&mut cpu, "InterlockedCompareExchange128", &args),
        Some(1)
    );
    assert_eq!(image.read64(a), Ok(222));
    assert_eq!(image.read64(a + 8), Ok(333));
    assert_eq!(
        fast(&mut cpu, "InterlockedCompareExchange128", &[a, 1, 2, 3]),
        None
    );
    assert_eq!(image.read64(a + 8), Ok(333));
}

#[test]
fn dispatcher_waiter_does_not_force_all_other_workers_into_the_vm() {
    for (initialize, enter, leave) in [
        (
            "InitializeCriticalSection",
            "EnterCriticalSection",
            "LeaveCriticalSection",
        ),
        (
            "InitializeSRWLock",
            "AcquireSRWLockExclusive",
            "ReleaseSRWLockExclusive",
        ),
    ] {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let mut threads = Threads::default();
        let mut cpu = Cpu {
            concurrent: 1,
            ..Cpu::default()
        };
        let a = image.stack - 256;
        call(&mut sys, &mut image, initialize, &[a]);
        threads.prepare(&mut cpu, &mut sys, &mut image);
        assert_eq!(fast(&mut cpu, enter, &[a]), Some(1));
        image.tid = 2;
        call(&mut sys, &mut image, enter, &[a]);
        let wait = sys.sync.pending.take().unwrap();
        wait.subscribe(&Arc::default());
        assert_eq!(sys.poll_wait(&mut image, 2, &wait), Ok(None));
        assert_eq!(fast(&mut cpu, leave, &[a]), Some(1));
        assert!(wait.notified());
        assert_eq!(fast(&mut cpu, enter, &[a]), Some(1));
        assert_eq!(fast(&mut cpu, leave, &[a]), Some(1));
        assert_eq!(sys.poll_wait(&mut image, 2, &wait), Ok(Some(1)));
        call(&mut sys, &mut image, leave, &[a]);
    }
}

#[test]
fn automatic_event_handoffs_recheck_close_pool_and_unsignalled_waits() {
    let mut image = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&image);
    let mut threads = Threads::default();
    let mut cpu = Cpu {
        concurrent: 1,
        ..Default::default()
    };
    threads.prepare(&mut cpu, &mut sys, &mut image);
    let h = call(&mut sys, &mut image, "CreateEventW", &[0, 0, 0, 0]);
    assert_ne!(h, 0);
    assert_eq!(fast(&mut cpu, "SetEvent", &[h]), Some(1));
    assert_eq!(fast(&mut cpu, "WaitForSingleObject", &[h, 0]), Some(0));
    assert_eq!(fast(&mut cpu, "WaitForSingleObject", &[h, 0]), Some(0x102));
    call(
        &mut sys,
        &mut image,
        "WaitForSingleObject",
        &[h, u32::MAX.into()],
    );
    let wait = sys.sync.pending.take().unwrap();
    wait.subscribe(&Arc::default());
    assert_eq!(sys.poll_wait(&mut image, 1, &wait), Ok(None));
    assert_eq!(fast(&mut cpu, "SetEvent", &[h]), Some(1));
    assert!(wait.notified());
    assert_eq!(sys.poll_wait(&mut image, 1, &wait), Ok(Some(0)));
    drop(wait);
    let _pool = sys.sync.pool_wait(h, None).unwrap();
    assert_eq!(fast(&mut cpu, "SetEvent", &[h]), None);
    let next = call(&mut sys, &mut image, "CreateEventW", &[0, 0, 0, 0]);
    assert_eq!(fast(&mut cpu, "SetEvent", &[next]), Some(1));
    sys.sync.close(next);
    assert_eq!(fast(&mut cpu, "SetEvent", &[next]), None);
}

#[test]
fn counter_apis_share_one_monotonic_nanosecond_origin() {
    let mut image = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&image);
    let mut threads = Threads::default();
    let mut cpu = Cpu::default();
    cpu.gpr[4] = image.stack;
    let addr = image.stack - 128;
    threads.prepare(&mut cpu, &mut sys, &mut image);
    let direct = resolve("msvcp140.dll!_Query_perf_counter").unwrap();
    let frequency = resolve("msvcp140.dll!_Query_perf_frequency").unwrap();
    assert_eq!(frequency(&mut cpu), 0);
    assert_eq!(cpu.gpr[0], 1_000_000_000);
    assert_eq!(
        call(&mut sys, &mut image, "QueryPerformanceFrequency", &[addr]),
        1
    );
    assert_eq!(image.read64(addr), Ok(cpu.gpr[0]));
    let mut previous = sys.counter();
    for _ in 0..64 {
        assert_eq!(fast(&mut cpu, "QueryPerformanceCounter", &[addr]), Some(1));
        let queried = image.read64(addr).unwrap();
        assert_eq!(direct(&mut cpu), 0);
        let fast = cpu.gpr[0];
        // System::call pops the return address, unlike a native leaf.
        cpu.gpr[4] = image.stack;
        sys.call(
            "msvcp140.dll!_Query_perf_counter",
            &mut cpu,
            &mut image,
            false,
            b"",
        )
        .unwrap();
        assert!(previous <= queried && queried <= fast && fast <= cpu.gpr[0]);
        previous = cpu.gpr[0];
    }
}

#[test]
fn section_view_expires_when_the_worker_reenters() {
    let mut image = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&image);
    let mut threads = Threads::default();
    let mut cpu = Cpu {
        concurrent: 1,
        ..Default::default()
    };
    let address = image.stack - 256;
    call(
        &mut sys,
        &mut image,
        "InitializeCriticalSection",
        &[address],
    );
    threads.prepare(&mut cpu, &mut sys, &mut image);
    for _ in 0..2 {
        assert_eq!(fast(&mut cpu, "EnterCriticalSection", &[address]), Some(1));
        assert_eq!(fast(&mut cpu, "LeaveCriticalSection", &[address]), Some(1));
    }
    assert_eq!(state(&cpu).unwrap().section.get().unwrap().0, address);
    threads.prepare(&mut cpu, &mut sys, &mut image);
    assert!(state(&cpu).unwrap().section.get().is_none());
    cpu.fast.len = 0;
    assert_eq!(fast(&mut cpu, "EnterCriticalSection", &[address]), None);
}

#[test]
fn condition_validates_before_unlock_and_times_out_holding_the_section() {
    let mut image = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&image);
    let mut threads = Threads::default();
    let mut cpu = Cpu {
        concurrent: 1,
        ..Default::default()
    };
    let lock = image.stack - 256;
    let cv = lock + 64;
    let op = "SleepConditionVariableCS";
    call(&mut sys, &mut image, "InitializeCriticalSection", &[lock]);
    threads.prepare(&mut cpu, &mut sys, &mut image);
    assert_eq!(fast(&mut cpu, op, &[cv, lock, 0]), None);
    assert_eq!(fast(&mut cpu, "EnterCriticalSection", &[lock]), Some(1));
    assert_eq!(fast(&mut cpu, op, &[u64::MAX, lock, 0]), None);
    assert_eq!(fast(&mut cpu, "EnterCriticalSection", &[lock]), Some(1));
    assert_eq!(fast(&mut cpu, op, &[cv, lock, 0]), None);
    assert_eq!(image.read64(lock + 8), Ok((2 << 32) | 1));
    assert_eq!(fast(&mut cpu, "LeaveCriticalSection", &[lock]), Some(1));
    cpu.concurrent = 0;
    assert_eq!(fast(&mut cpu, op, &[cv, lock, 0]), None);
    cpu.concurrent = 1;
    for ms in [0, 1] {
        assert_eq!(fast(&mut cpu, "SetLastError", &[17]), Some(0));
        let start = Instant::now();
        assert_eq!(fast(&mut cpu, op, &[cv, lock, ms]), Some(0));
        assert!(start.elapsed() >= std::time::Duration::from_millis(ms));
        assert_eq!(image.read64(lock + 8), Ok(1 << 32));
        assert_eq!(image.read64(lock + 16), Ok(image.tid.into()));
        assert_eq!(fast(&mut cpu, "GetLastError", &[]), Some(1460));
        assert!(sys.sync.address_action(cv, false, false).is_none());
    }
    assert_eq!(fast(&mut cpu, "LeaveCriticalSection", &[lock]), Some(1));
}

#[test]
fn srw_condition_validates_before_unlock_and_times_out_holding_the_lock() {
    let mut image = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&image);
    let mut threads = Threads::default();
    let mut cpu = Cpu {
        concurrent: 1,
        ..Default::default()
    };
    let lock = image.stack - 256;
    let cv = lock + 64;
    let op = "SleepConditionVariableSRW";
    image.put64(lock, 0).unwrap();
    image.put64(cv, 0).unwrap();
    threads.prepare(&mut cpu, &mut sys, &mut image);
    sys.sync.active.store(2, Relaxed);
    for (flags, acquire, release, held) in [
        (0, "AcquireSRWLockExclusive", "ReleaseSRWLockExclusive", 1),
        (1, "AcquireSRWLockShared", "ReleaseSRWLockShared", 17),
    ] {
        assert_eq!(fast(&mut cpu, op, &[cv, lock, 0, flags]), None, "free");
        assert_eq!(fast(&mut cpu, acquire, &[lock]), Some(1));
        for (args, reason) in [
            ([cv, lock, 0, 1 - flags], "held in the other mode"),
            ([cv, lock, 0, 2], "flags"),
            ([u64::MAX, lock, 0, flags], "condition"),
            ([cv, lock + 4, 0, flags], "alignment"),
        ] {
            assert_eq!(fast(&mut cpu, op, &args), None, "{reason}");
        }
        cpu.concurrent = 0;
        assert_eq!(fast(&mut cpu, op, &[cv, lock, 0, flags]), None);
        cpu.concurrent = 1;
        cpu.interrupt.store(1, Relaxed);
        assert_eq!(fast(&mut cpu, op, &[cv, lock, 0, flags]), None);
        cpu.interrupt.store(0, Relaxed);
        for ms in [0, 1] {
            assert_eq!(fast(&mut cpu, "SetLastError", &[17]), Some(0));
            let start = Instant::now();
            // The upper halves of 32-bit arguments are garbage.
            let high = 0xabcd_0000_0000;
            let args = [cv, lock, high | ms, high | flags];
            assert_eq!(fast(&mut cpu, op, &args), Some(0));
            assert!(start.elapsed() >= std::time::Duration::from_millis(ms));
            assert_eq!(image.read64(lock), Ok(held));
            assert_eq!(fast(&mut cpu, "GetLastError", &[]), Some(1460));
            assert!(sys.sync.address_action(cv, false, false).is_none());
        }
        assert_eq!(fast(&mut cpu, release, &[lock]), Some(1));
        assert_eq!(image.read64(lock), Ok(0));
    }
}

#[test]
fn srw_condition_lets_go_of_the_lock_and_takes_it_again_after_the_wake() {
    assert!(resolve("kernel32.dll!SleepConditionVariableSRW").is_some());
    let mut image = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&image);
    let mut threads = Threads::default();
    let mut cpus = [(), ()].map(|()| Cpu {
        concurrent: 1,
        ..Default::default()
    });
    for (tid, cpu) in (1..).zip(&mut cpus) {
        image.tid = tid;
        threads.prepare(cpu, &mut sys, &mut image);
        cpu.fast.service = true;
    }
    let [mut cpu, mut producer] = cpus;
    let lock = image.stack - 256;
    let cv = lock + 64;
    image.put64(lock, 0).unwrap();
    image.put64(cv, 0).unwrap();
    sys.sync.active.store(2, Relaxed);
    assert_eq!(fast(&mut cpu, "SetLastError", &[17]), Some(0));
    for (flags, mode) in [(0, "Exclusive"), (1, "Shared")] {
        for wake in ["WakeConditionVariable", "WakeAllConditionVariable"] {
            let acquire = format!("AcquireSRWLock{mode}");
            assert_eq!(fast(&mut cpu, &acquire, &[lock]), Some(1));
            std::thread::scope(|scope| {
                let peer = scope.spawn(|| {
                    // It only gets the lock once the other one waits.
                    let enter = "AcquireSRWLockExclusive";
                    assert_eq!(fast(&mut producer, enter, &[lock]), Some(1));
                    assert_eq!(fast(&mut producer, wake, &[cv]), Some(0));
                    std::thread::sleep(std::time::Duration::from_millis(2));
                    let leave = "ReleaseSRWLockExclusive";
                    assert_eq!(fast(&mut producer, leave, &[lock]), Some(1));
                });
                let args = [cv, lock, 5000, flags];
                assert_eq!(fast(&mut cpu, "SleepConditionVariableSRW", &args), Some(1));
                peer.join().unwrap();
            });
            assert_eq!(image.read64(lock), Ok(1 + 16 * flags));
            assert_eq!(fast(&mut cpu, "GetLastError", &[]), Some(17));
            assert_eq!(sys.sync.active.load(Acquire), 2);
            let release = format!("ReleaseSRWLock{mode}");
            assert_eq!(fast(&mut cpu, &release, &[lock]), Some(1));
        }
    }
}

#[test]
fn native_condition_is_visible_as_soon_as_the_producer_acquires_the_section() {
    let mut image = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&image);
    let mut threads = Threads::default();
    let mut cpu = Cpu {
        concurrent: 1,
        ..Default::default()
    };
    let lock = image.stack - 256;
    let cv = lock + 64;
    call(&mut sys, &mut image, "InitializeCriticalSection", &[lock]);
    threads.prepare(&mut cpu, &mut sys, &mut image);
    sys.sync.active.store(2, Relaxed);
    cpu.fast.service = true;
    let mut producer = Cpu {
        concurrent: 1,
        ..Default::default()
    };
    image.tid = 2;
    threads.prepare(&mut producer, &mut sys, &mut image);
    assert_eq!(fast(&mut cpu, "EnterCriticalSection", &[lock]), Some(1));
    assert_eq!(fast(&mut cpu, "SetLastError", &[17]), Some(0));
    for wake in ["WakeConditionVariable", "WakeAllConditionVariable"] {
        std::thread::scope(|scope| {
            let peer = scope.spawn(|| {
                assert_eq!(
                    fast(&mut producer, "EnterCriticalSection", &[lock]),
                    Some(1)
                );
                assert_eq!(fast(&mut producer, wake, &[cv]), Some(0));
                // A redundant wake must still finish in the native flight.
                assert_eq!(fast(&mut producer, wake, &[cv]), Some(0));
                assert_eq!(
                    fast(&mut producer, "LeaveCriticalSection", &[lock]),
                    Some(1)
                );
            });
            assert_eq!(
                fast(&mut cpu, "SleepConditionVariableCS", &[cv, lock, 5000]),
                Some(1)
            );
            peer.join().unwrap();
        });
        assert_eq!(fast(&mut cpu, "GetLastError", &[]), Some(17));
        assert_eq!(image.read64(lock + 16), Ok(1));
        assert_eq!(sys.sync.active.load(Acquire), 2);
    }
    assert_eq!(fast(&mut cpu, "LeaveCriticalSection", &[lock]), Some(1));
}

#[test]
fn address_waits_validate_and_time_out() {
    let mut image = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&image);
    let mut threads = Threads::default();
    let mut cpu = Cpu {
        concurrent: 1,
        ..Default::default()
    };
    let word = image.stack - 256;
    let old = word + 64;
    let op = "WaitOnAddress";
    image.put64(word, 5).unwrap();
    image.put64(old, 0x105).unwrap();
    threads.prepare(&mut cpu, &mut sys, &mut image);
    sys.sync.active.store(2, Relaxed);
    // Only the compared bytes count, and a difference returns at once.
    assert_eq!(fast(&mut cpu, op, &[word, old, 4, 5000]), Some(1));
    for (args, reason) in [
        ([word, old, 3, 1], "size"),
        ([word + 1, old, 4, 1], "alignment"),
        ([u64::MAX - 7, old, 8, 1], "address"),
        ([word, u64::MAX - 7, 8, 1], "compare"),
        ([word, old, 1, 0], "immediate"),
    ] {
        assert_eq!(fast(&mut cpu, op, &args), None, "{reason}");
    }
    assert_eq!(fast(&mut cpu, "SetLastError", &[17]), Some(0));
    let start = Instant::now();
    assert_eq!(fast(&mut cpu, op, &[word, old, 1, 3]), Some(0));
    assert!(start.elapsed() >= std::time::Duration::from_millis(3));
    assert_eq!(fast(&mut cpu, "GetLastError", &[]), Some(1460));
    assert!(sys.sync.address_action(word, true, false).is_none());
}

#[test]
fn address_waits_never_miss_a_native_wake() {
    const TURNS: u32 = 4000;
    let mut image = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&image);
    let mut threads = Threads::default();
    let word = image.stack - 256;
    let mut cpus: Vec<_> = (0..3)
        .map(|i| {
            let mut cpu = Cpu {
                concurrent: 1,
                ..Default::default()
            };
            image.tid = i + 1;
            threads.prepare(&mut cpu, &mut sys, &mut image);
            cpu
        })
        .collect();
    sys.sync.active.store(4, Relaxed);
    // Each thread waits for its turn in one shared word and passes it on.
    // A single lost wake would leave all of them asleep until the timeout.
    let wait = resolve("api-ms-win-core-synch-l1-2-0.dll!WaitOnAddress").unwrap();
    let wake = resolve("kernelbase.dll!WakeByAddressAll").unwrap();
    std::thread::scope(|scope| {
        for (i, cpu) in cpus.iter_mut().enumerate() {
            let old = word + 64 + 8 * i as u64;
            scope.spawn(move || {
                let at = |cpu: &Cpu, addr| {
                    let p = cpu.fast.write(addr, 4).unwrap().cast::<u32>();
                    unsafe { AtomicU32::from_ptr(p) }
                };
                let (turn, seen) = unsafe {
                    let extend = |p: &AtomicU32| &*std::ptr::from_ref(p);
                    (extend(at(cpu, word)), extend(at(cpu, old)))
                };
                loop {
                    let now = turn.load(Acquire);
                    if now >= TURNS {
                        break;
                    }
                    if now % 3 == i as u32 {
                        turn.store(now + 1, std::sync::atomic::Ordering::Release);
                        cpu.gpr[1] = word;
                        assert_eq!(wake(cpu), 0);
                        continue;
                    }
                    seen.store(now, Relaxed);
                    [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]] = [word, old, 4, 5000];
                    assert_eq!(wait(cpu), 0);
                    assert_eq!(cpu.gpr[0], 1, "turn {now}");
                }
            });
        }
    });
    assert!(sys.sync.address_action(word, true, false).is_none());
}

#[test]
fn cursor_exchange_returns_the_same_handle_from_both_paths() {
    let mut image = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&image);
    let mut cpu = Cpu::default();
    cpu.gpr[4] = image.stack;
    let mut s = State {
        cursor: Some(sys.windows.cursor.clone()),
        ..Default::default()
    };
    cpu.fast.kernel = std::ptr::from_mut(&mut s) as usize;
    cpu.gpr[1] = 0xde0001;
    assert_eq!(cursor::<true>(&mut cpu), 0);
    assert_eq!(cpu.gpr[0], 0);
    cpu.gpr[1] = 0xde0002;
    sys.call("user32.dll!SetCursor", &mut cpu, &mut image, false, b"")
        .unwrap();
    assert_eq!(cpu.gpr[0], 0xde0001);
    assert_eq!(cursor::<false>(&mut cpu), 0);
    assert_eq!(cpu.gpr[0], 0xde0002);
}

// A frame's worth of jobs posted one by one to six sleeping workers.
#[test]
#[ignore = "ARM64 handler microbenchmark, pass --ignored --nocapture"]
fn condition_job_queue() {
    use std::sync::atomic::{AtomicU32, AtomicU64};
    use std::time::Duration;
    const WORKERS: u32 = 6;
    const FRAMES: u32 = 400;
    const JOBS: u32 = 300;
    let mut image = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&image);
    let mut threads = Threads::default();
    let lock = image.stack - 256;
    let cv = lock + 64;
    call(&mut sys, &mut image, "InitializeCriticalSection", &[lock]);
    sys.sync.active.store(WORKERS as usize + 2, Relaxed);
    let mut cpus: Vec<_> = (0..=WORKERS)
        .map(|i| {
            let mut cpu = Box::new(Cpu {
                concurrent: 1,
                ..Default::default()
            });
            image.tid = i + 1;
            threads.prepare(&mut cpu, &mut sys, &mut image);
            cpu.fast.service = false;
            cpu
        })
        .collect();
    let op = |name: &str| resolve(&format!("kernel32.dll!{name}")).unwrap();
    let [enter, leave, sleep, wake] = [
        "EnterCriticalSection",
        "LeaveCriticalSection",
        "SleepConditionVariableCS",
        "WakeConditionVariable",
    ]
    .map(op);
    let run = move |cpu: &mut Cpu, f: extern "C" fn(&mut Cpu) -> u32, args: [u64; 3]| {
        [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]] = args;
        assert_eq!(f(cpu), 0);
    };
    let (jobs, sleeps, busy) = (AtomicU32::new(0), AtomicU32::new(0), AtomicU64::new(0));
    let mut producer = cpus.pop().unwrap();
    let cpu_time = || {
        let mut ts = unsafe { std::mem::zeroed::<libc::timespec>() };
        unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
        Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32)
    };
    std::thread::scope(|scope| {
        for mut cpu in cpus {
            let (jobs, sleeps, busy) = (&jobs, &sleeps, &busy);
            scope.spawn(move || {
                loop {
                    run(&mut cpu, enter, [lock, 0, 0]);
                    while jobs.load(Relaxed) == 0 {
                        sleeps.fetch_add(1, Relaxed);
                        run(&mut cpu, sleep, [cv, lock, u32::MAX.into()]);
                    }
                    let last = jobs.load(Relaxed) == u32::MAX;
                    if !last {
                        jobs.fetch_sub(1, Relaxed);
                    }
                    run(&mut cpu, leave, [lock, 0, 0]);
                    if last {
                        break;
                    }
                    let end = Instant::now() + Duration::from_micros(10);
                    while Instant::now() < end {
                        std::hint::spin_loop();
                    }
                }
                busy.fetch_add(cpu_time().as_nanos() as u64, Relaxed);
            });
        }
        let mut waking = Duration::ZERO;
        for _ in 0..FRAMES {
            std::thread::sleep(Duration::from_millis(1));
            for _ in 0..JOBS {
                run(&mut producer, enter, [lock, 0, 0]);
                jobs.fetch_add(1, Relaxed);
                run(&mut producer, leave, [lock, 0, 0]);
                let start = Instant::now();
                run(&mut producer, wake, [cv, 0, 0]);
                waking += start.elapsed();
                // The posting thread prepares the next job.
                let end = Instant::now() + Duration::from_micros(3);
                while Instant::now() < end {
                    std::hint::spin_loop();
                }
            }
        }
        while jobs.load(Relaxed) != 0 {
            std::thread::yield_now();
        }
        run(&mut producer, enter, [lock, 0, 0]);
        jobs.store(u32::MAX, Relaxed);
        run(&mut producer, leave, [lock, 0, 0]);
        run(&mut producer, op("WakeAllConditionVariable"), [cv, 0, 0]);
        let ns = waking.as_nanos() / u128::from(FRAMES * JOBS);
        eprintln!(
            "wake {ns} ns, {} sleeps/frame",
            sleeps.load(Relaxed) / FRAMES
        );
    });
    let us = busy.load(Relaxed) / u64::from(FRAMES) / 1000;
    eprintln!("workers {us} us/frame");
}
