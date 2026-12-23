use super::*;
use crate::{jit2::flow, tests::vm, vm::Vm};

const RET: u64 = 0x140001020;

fn publish(name: &str, size: Option<u32>, target: u64) -> flow::Published {
    publish_mode(name, size, target, false)
}

fn publish_mode(name: &str, size: Option<u32>, target: u64, unbounded: bool) -> flow::Published {
    let e = Emit {
        unbounded,
        ..Emit::default()
    };
    publish_after(e, name, size, target, IMPORTS)
}

fn publish_after(
    mut e: Emit,
    name: &str,
    size: Option<u32>,
    target: u64,
    expected: u64,
) -> flow::Published {
    let unbounded = e.unbounded;
    e.imm(0, target);
    e.imm(1, RET);
    CALL.set(Some(Call {
        ip: RET - 6,
        ret: RET,
        target: expected,
        handler: fast::resolve(name).unwrap(),
        abi: abi(name).unwrap(),
        size,
        unbounded,
    }));
    assert!(emit(&mut e.words, RET - 6, RET));
    CALL.set(None);
    e.exit(ExitKind::Direct(RET), None);
    e.exit(ExitKind::Indirect, None);
    flow::publish_once(&e)
}

fn setup() -> Vm<'static> {
    let mut v = vm(&[0xc3]);
    v.test_tier2_imports();
    let cpu = &mut v.cpu;
    cpu.remaining = 17;
    cpu.nzcv = 0xb0000000;
    cpu.parity = 0x1234_5678_abcd_ffe0;
    for i in 0..16 {
        cpu.gpr[i] = 0x1234_abcd_9876_1000 + i as u64;
        cpu.ymm[i] = std::array::from_fn(|j| !(i as u64 * 16 + j as u64));
    }
    cpu.gpr[4] = v.image.stack - 8;
    v.image.put64(cpu.gpr[4], RET).unwrap();
    v
}

fn run(v: &mut Vm, code: &flow::Published) -> u64 {
    unsafe { code.run(&mut v.cpu, v.image.jit_base()) }
}

fn commit(cpu: &mut Cpu) {
    cpu.gpr[4] += 8;
    cpu.remaining -= 1;
    cpu.jit.calls += 1;
}

#[test]
fn handlers_match_their_reference_and_preserve_live_guest_registers() {
    let mut v = setup();
    let addr = v.image.stack - 256;
    v.image.put64(addr, 0x0067_6665_6463_6261).unwrap();
    for name in [
        "kernel32.dll!GetCurrentThreadId",
        "kernel32.dll!GetCurrentProcessId",
        "msvcrt.dll!strlen",
        "msvcrt.dll!strchr",
        "msvcrt.dll!memchr",
    ] {
        let code = publish(name, None, IMPORTS);
        let mut expected = *v.cpu.clone();
        expected.gpr[1] = addr;
        expected.gpr[2] = 0x64;
        expected.gpr[8] = 7;
        // Change the register inputs after entering the translation below
        // in the linked test. Here compare every preserved lane and flag.
        *v.cpu = expected.clone();
        assert_eq!(fast::resolve(name).unwrap()(&mut expected), 0);
        commit(&mut expected);
        assert_eq!(run(&mut v, &code), RET, "{name}");
        assert_eq!(*v.cpu, expected, "{name}");
    }
}

#[test]
fn inline_transfers_match_overlap_and_exact_boundaries() {
    let mut v = setup();
    let base = (v.image.stack & !4095) - 4096 + 128;
    let start = v.image.offset(base, 256).unwrap();
    let bytes: Vec<_> = (0..=255u8).map(|b| b.wrapping_mul(73)).collect();
    for name in ["msvcrt.dll!memcpy", "msvcrt.dll!memset"] {
        for n in 0..=64 {
            let code = publish(name, Some(n), IMPORTS);
            for dest in [3, 35, 127] {
                v.image.mem[start..start + 256].copy_from_slice(&bytes);
                v.cpu.remaining = 2;
                v.cpu.gpr[1] = base + dest;
                v.cpu.gpr[2] = base + 31;
                v.cpu.gpr[8] = n as u64;
                let mut expected = *v.cpu.clone();
                assert_eq!(fast::resolve(name).unwrap()(&mut expected), 0);
                commit(&mut expected);
                let result = v.image.mem[start..start + 256].to_vec();
                v.image.mem[start..start + 256].copy_from_slice(&bytes);
                assert_eq!(run(&mut v, &code), RET, "{name} {n}");
                assert_eq!(*v.cpu, expected);
                assert_eq!(v.image.mem[start..start + 256], result, "{name} {n}");
            }
        }
    }
}

#[test]
fn misses_and_declines_preserve_the_pushed_call() {
    let mut v = setup();
    let original = v.cpu.clone();
    for case in 0..8 {
        v.cpu = original.clone();
        let dst = v.image.stack - 384;
        v.cpu.gpr[1] = dst;
        v.cpu.gpr[2] = dst + 64;
        v.cpu.gpr[8] = 16;
        let mut target = IMPORTS;
        let mut size = Some(16);
        match case {
            0 => v.cpu.remaining = 0,
            1 => v.cpu.fast.kernel = 0,
            2 => target += 16,
            3 => v.cpu.gpr[8] = 17,
            4 => v.cpu.gpr[1] = u64::MAX,
            5 => v.cpu.gpr[2] = (dst & !4095) - 1,
            6 => v.cpu.gpr[2] = 0,
            _ => {
                size = None;
                v.cpu.gpr[1] = u64::MAX;
            }
        }
        let code = publish("msvcrt.dll!memcpy", size, target);
        let before = v.cpu.clone();
        let bytes = v.image.read64(dst).unwrap();
        assert_eq!(run(&mut v, &code), target, "case {case}");
        assert_eq!(v.cpu, before, "case {case}");
        assert_eq!(v.image.read64(dst), Ok(bytes));
        assert_eq!(v.image.read64(v.cpu.gpr[4]), Ok(RET));
    }
}

// Execute two real x64 imports between SSE operations. The second CALL
// changes its target in place, then the same token changes its binding.
#[test]
fn linked_imports_restore_vectors_and_revalidate_the_iat() {
    fn machine(translated: bool) -> Vm<'static> {
        let mut v = vm(&[
            0x66, 0x0f, 0xef, 0xc1, // pxor xmm0,xmm1
            0x48, 0x89, 0xf9, // mov rcx,rdi
            0xba, 0x64, 0, 0, 0, // mov edx,'d'
            0x41, 0xb8, 7, 0, 0, 0, // mov r8d,7
            0xff, 0x15, 104, 0, 0, 0, // call [rip+104] -> memchr
            0x48, 0x89, 0xc3, // mov rbx,rax
            0xff, 0x15, 103, 0, 0, 0, // call [rip+103] -> process id
            0x66, 0x0f, 0xef, 0xc2, // pxor xmm0,xmm2
            0xc3,
        ]);
        v.tier2 = translated.then(|| Box::new(flow::Flow::new(0)));
        v.chain = translated;
        v.image.imports.insert(IMPORTS, "msvcrt.dll!memchr".into());
        v.image
            .imports
            .insert(IMPORTS + 16, "kernel32.dll!GetCurrentProcessId".into());
        v.image.put64(v.image.entry + 128, IMPORTS).unwrap();
        v.image.put64(v.image.entry + 136, IMPORTS + 16).unwrap();
        v.cpu.gpr[7] = v.image.stack - 256;
        v.image.put64(v.cpu.gpr[7], 0x0067_6665_6463_6261).unwrap();
        for i in 0..16 {
            v.cpu.ymm[i] = std::array::from_fn(|j| (317 * i + j + 7) as u64);
        }
        v
    }
    let (mut fast, mut slow) = (machine(true), machine(false));
    for pass in 0..4 {
        for v in [&mut fast, &mut slow] {
            if pass == 2 {
                v.image.put64(v.image.entry + 136, IMPORTS + 32).unwrap();
                v.image
                    .imports
                    .insert(IMPORTS + 32, "kernel32.dll!GetCurrentThreadId".into());
            }
            if pass == 3 {
                v.image.imports.insert(IMPORTS, "msvcrt.dll!strlen".into());
            }
        }
        let result = fast.run().unwrap();
        assert_eq!(result, slow.run().unwrap());
        assert!(fast.tier2.as_ref().unwrap().has_imports());
        assert_eq!(
            fast.cpu.gpr[3],
            if pass == 3 { 7 } else { fast.cpu.gpr[7] + 3 }
        );
        assert_eq!(fast.cpu, slow.cpu);
        assert_eq!(
            (fast.calls, fast.blocks, fast.steps),
            (slow.calls, slow.blocks, slow.steps)
        );
        assert_eq!(fast.image.mem, slow.image.mem);
    }
}

// Prints publication-time A64 words for inspection with an ARM disassembler.
#[test]
#[ignore]
fn assembly() {
    for name in [
        "TlsGetValue",
        "EnterCriticalSection",
        "LeaveCriticalSection",
        "QueryPerformanceCounter",
        "HeapAlloc",
        "HeapFree",
        "GetCurrentThreadId",
    ] {
        let name = format!("kernel32.dll!{name}");
        let mut words = Vec::new();
        CALL.set(Some(Call {
            ip: RET - 6,
            ret: RET,
            target: IMPORTS + 16,
            handler: fast::resolve(&name).unwrap(),
            abi: abi(&name).unwrap(),
            size: name.ends_with("!HeapAlloc").then_some(64),
            unbounded: true,
        }));
        assert!(emit(&mut words, RET - 6, RET));
        CALL.set(None);
        crate::jit2::physical::remap(&mut words);
        println!("asm {name} {words:08x?}");
    }
}

#[test]
fn a_watched_destination_forces_dispatch_before_any_write() {
    let mut v = setup();
    let dest = v.image.stack - 320;
    let before = v.image.read64(dest).unwrap();
    let mut table = crate::native::Dispatch::new();
    assert!(table.track(&v.image, dest..dest + 16));
    assert!(v.cpu.fast.write(dest, 16).is_none());
    v.cpu.gpr[1] = dest;
    v.cpu.gpr[2] = 0x5a;
    v.cpu.gpr[8] = 16;
    let saved = v.cpu.clone();
    let code = publish("msvcrt.dll!memset", Some(16), IMPORTS);
    assert_eq!(run(&mut v, &code), IMPORTS);
    assert_eq!(v.cpu, saved);
    assert_eq!(v.image.read64(dest), Ok(before));
}

#[test]
fn solo_sections_match_atomic_handlers_including_recursion() {
    let (mut fast, mut slow) = (setup(), setup());
    let enter = "kernel32.dll!EnterCriticalSection";
    let leave = "kernel32.dll!LeaveCriticalSection";
    let handlers = [fast::resolve(enter).unwrap(), fast::resolve(leave).unwrap()];
    let code = [publish(enter, None, IMPORTS), publish(leave, None, IMPORTS)];
    let lock = fast.image.stack - 1024;
    for v in [&mut fast, &mut slow] {
        v.cpu.gpr[1] = lock;
        v.image.put64(lock + 8, u32::MAX as u64).unwrap();
        v.image.put64(lock + 16, 0).unwrap();
    }
    for op in [0, 1, 0, 0, 1, 1, 1] {
        let accepted = handlers[op](&mut slow.cpu) == 0;
        if accepted {
            commit(&mut slow.cpu);
        }
        assert_eq!(
            run(&mut fast, &code[op]),
            if accepted { RET } else { IMPORTS }
        );
        assert_eq!(fast.cpu.gpr, slow.cpu.gpr);
        assert_eq!(fast.cpu.ymm, slow.cpu.ymm);
        assert_eq!(fast.cpu.nzcv, slow.cpu.nzcv);
        assert_eq!(fast.cpu.jit.calls, slow.cpu.jit.calls);
        assert_eq!(fast.image.read64(lock + 8), slow.image.read64(lock + 8));
        assert_eq!(fast.image.read64(lock + 16), slow.image.read64(lock + 16));
    }
}

#[test]
fn tls_hits_reload_changed_values_and_clear_last_error() {
    let mut v = setup();
    let mut id = 0;
    v.prepare_child(|sys, image| {
        let mut cpu = Cpu::default();
        cpu.gpr[4] = image.stack;
        sys.call("kernel32.dll!TlsAlloc", &mut cpu, image, false, b"")?;
        id = cpu.gpr[0];
        Ok(())
    })
    .unwrap();
    let code = publish("kernel32.dll!TlsGetValue", None, IMPORTS);
    let set = fast::resolve("kernel32.dll!TlsSetValue").unwrap();
    for value in [87, 0, 0xabcd_1234_4321] {
        v.cpu.gpr[1] = id;
        v.cpu.gpr[2] = value;
        assert_eq!(set(&mut v.cpu), 0);
        let error = v.image.teb + 0x68;
        v.image.put64(error, 0xabcd_0000_0000_0011).unwrap();
        assert_eq!(run(&mut v, &code), RET);
        assert_eq!(v.cpu.gpr[0], value);
        assert_eq!(v.image.read64(error), Ok(0xabcd_0000_0000_0000));
        assert_ne!(v.cpu.jit.tls[id as usize % 4][1], 0);
    }
    v.cpu.gpr[1] = id + 1;
    let before = v.cpu.clone();
    assert_eq!(run(&mut v, &code), IMPORTS);
    assert_eq!(v.cpu, before);
    // Another thread releases the index while this flight goes on.
    v.cpu.gpr[1] = id;
    assert_eq!(run(&mut v, &code), RET);
    v.prepare_child(|sys, image| {
        let mut cpu = Cpu::default();
        cpu.gpr[1] = id;
        cpu.gpr[4] = image.stack;
        sys.call("kernel32.dll!TlsFree", &mut cpu, image, false, b"")?;
        Ok(())
    })
    .unwrap();
    v.cpu.gpr[1] = id;
    v.cpu.gpr[4] = v.image.stack - 8;
    let before = v.cpu.clone();
    assert_ne!(before.jit.tls[id as usize % 4][1], 0);
    assert_eq!(run(&mut v, &code), IMPORTS);
    assert_eq!(v.cpu, before);
}

#[test]
fn x64_size_specialization_keeps_the_dynamic_size_guard() {
    for n in [1u8, 15, 16, 33, 64, 65] {
        let v = vm(&[
            0x41, 0xb8, n, 0, 0, 0, // mov r8d,n
            0x48, 0x89, 0xf9, // mov rcx,rdi
            0x41, 0xff, 0xd6, // call r14
            0xc3,
        ]);
        assert_eq!(
            size_hint(&v.image, v.image.entry + 9),
            (n <= 64).then_some(n as u32)
        );
    }
}

#[test]
fn solo_heap_revalidates_ownership_and_preserves_exact_zero_fill() {
    let mut v = setup();
    let alloc = "kernel32.dll!HeapAlloc";
    let free = "kernel32.dll!HeapFree";
    let heap = v.image.process_heap();
    let mut ptr = 0;
    v.prepare_child(|sys, image| {
        let mut cpu = Cpu::default();
        cpu.gpr[4] = image.stack;
        cpu.gpr[1] = heap;
        cpu.gpr[8] = 64;
        sys.call(alloc, &mut cpu, image, false, b"")?;
        ptr = cpu.gpr[0];
        Ok(())
    })
    .unwrap();
    assert_ne!(ptr, 0);
    let take = publish(alloc, Some(64), IMPORTS);
    let release = publish(free, None, IMPORTS);
    v.cpu.gpr[1] = heap;
    v.cpu.gpr[8] = ptr;
    assert_eq!(fast::resolve(free).unwrap()(&mut v.cpu), 0);
    let size = fast::resolve("kernel32.dll!HeapSize").unwrap();
    for n in [64, 64, 63, 64, 64] {
        v.image.put64(ptr + 56, u64::MAX).unwrap();
        v.cpu.gpr[8] = n;
        let mut expected = v.cpu.clone();
        expected.gpr[0] = ptr;
        commit(&mut expected);
        assert_eq!(run(&mut v, &take), RET);
        assert_ne!(v.cpu.jit.heap[4], 0);
        expected.jit.heap = v.cpu.jit.heap;
        assert_eq!(v.cpu, expected);
        assert_eq!(
            v.image.read64(ptr + 56).unwrap(),
            if n == 64 { 0 } else { 0xff << 56 }
        );
        v.cpu.gpr[8] = ptr;
        assert_eq!(size(&mut v.cpu), 0);
        assert_eq!(v.cpu.gpr[0], n);
        let mut expected = v.cpu.clone();
        expected.gpr[0] = 1;
        commit(&mut expected);
        assert_eq!(run(&mut v, &release), RET);
        assert_eq!(v.cpu, expected);
        assert_ne!(size(&mut v.cpu), 0);
        // A second release must enter the ordinary replay path.
        let before = v.cpu.clone();
        assert_eq!(run(&mut v, &release), IMPORTS);
        assert_eq!(v.cpu, before);
    }
}

#[test]
fn unbounded_imports_count_calls_without_debiting_the_dispatch_slice() {
    let mut v = setup();
    for name in [
        "kernel32.dll!GetCurrentThreadId",
        "kernel32.dll!GetCurrentProcessId",
    ] {
        let code = publish_mode(name, None, IMPORTS, true);
        v.cpu.remaining = 0;
        let mut expected = v.cpu.clone();
        assert_eq!(fast::resolve(name).unwrap()(&mut expected), 0);
        expected.gpr[4] += 8;
        expected.jit.calls += 1;
        assert_eq!(run(&mut v, &code), RET);
        assert_eq!(v.cpu, expected);
    }
}

#[test]
fn repeated_counter_queries_revalidate_outputs_and_preserve_nonvolatile_lanes() {
    let mut v = setup();
    let out = v.image.stack - 128;
    for unbounded in [false, true] {
        let code = publish_mode(
            "kernel32.dll!QueryPerformanceCounter",
            None,
            IMPORTS,
            unbounded,
        );
        for dst in [out, out, out + 15, out + 15, u64::MAX] {
            v.cpu.gpr[1] = dst;
            let before = v.cpu.clone();
            let mut start = 0;
            v.prepare_child(|sys, _| {
                start = sys.counter();
                Ok(())
            })
            .unwrap();
            let next = run(&mut v, &code);
            if dst == u64::MAX {
                assert_eq!(next, IMPORTS);
                assert_eq!(v.cpu, before);
                continue;
            }
            assert_eq!(next, RET);
            let t = v.image.read64(dst).unwrap();
            v.prepare_child(|sys, _| {
                assert!((start..=sys.counter()).contains(&t));
                Ok(())
            })
            .unwrap();
            assert_eq!(v.cpu.gpr[0], 1);
            assert_eq!(v.cpu.gpr[1], dst);
            assert_eq!(v.cpu.jit.qpc[0] as u64, dst);
            assert_eq!(v.cpu.jit.calls, before.jit.calls + 1);
            assert_eq!(v.cpu.remaining, before.remaining - u64::from(!unbounded));
            assert_eq!(v.cpu.gpr[4], before.gpr[4] + 8);
            for i in [3, 5, 6, 7, 12, 13, 14, 15] {
                assert_eq!(v.cpu.gpr[i], before.gpr[i]);
            }
            assert_eq!(v.cpu.ymm, before.ymm);
        }
    }
}

#[test]
fn differential_import_replay_uses_inflight_values_from_both_register_banks() {
    let mut v = setup();
    let addr = v.image.stack - 128;
    v.image.put64(addr, 0x6867_6665_6463_6261).unwrap();
    let name = "msvcrt.dll!memchr";
    let handler = fast::resolve(name).unwrap();
    let mut seed = 0xd9b4_3845_633f_a941u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for unbounded in [false, true] {
        // Dirty every register before entering the handler so reloading
        // the entry snapshot instead of the call-time values cannot pass.
        let mut e = Emit {
            unbounded,
            ..Emit::default()
        };
        for r in (8..=15).chain(19..=26).chain([29]).filter(|&r| r != 12) {
            e.words.push(0xaa2003e0 | (r << 16) | r); // mvn xR,xR
        }
        for v in 16..32 {
            e.words.push(0x6e205800 | (v << 5) | v); // not vR.16b,vR.16b
        }
        e.words.extend([0xd53b4202, 0xaa2203e2, 0xd51b4202]); // invert NZCV
        let code = publish_after(e, name, None, IMPORTS, IMPORTS);
        for i in 0..1024 {
            let cpu = &mut v.cpu;
            cpu.gpr = std::array::from_fn(|_| next());
            cpu.gpr[4] = v.image.stack - 8;
            cpu.gpr[1] = if i % 2 == 0 { !addr } else { 0 };
            cpu.gpr[2] = !(0x61 + next() % 10);
            cpu.gpr[8] = !(next() % 8 + 1);
            cpu.ymm = std::array::from_fn(|_| std::array::from_fn(|_| next()));
            cpu.parity = next();
            cpu.nzcv = next() & 0xf0000000;
            cpu.remaining = 1 + next() % 256;
            let mut expected = cpu.clone();
            for (r, value) in expected.gpr.iter_mut().enumerate() {
                if r != 4 {
                    *value = !*value;
                }
            }
            for lanes in &mut expected.ymm {
                lanes[0] = !lanes[0];
                lanes[1] = !lanes[1];
            }
            expected.nzcv ^= 0xf0000000;
            expected.parity = !expected.parity;
            let accepted = handler(&mut expected) == 0;
            assert_eq!(accepted, i % 2 == 0);
            if accepted {
                expected.gpr[4] += 8;
                expected.remaining -= u64::from(!unbounded);
                expected.jit.calls += 1;
            }
            assert_eq!(run(&mut v, &code), if accepted { RET } else { IMPORTS });
            assert_eq!(v.cpu, expected, "case {i}, unbounded={unbounded}");
        }
    }
}

#[test]
fn import_guard_compares_the_complete_token_across_the_immediate_boundary() {
    let mut v = setup();
    let name = "kernel32.dll!GetCurrentThreadId";
    for offset in [0, 16, 4080, 4096, 65536] {
        let expected = IMPORTS + offset;
        for target in [expected, expected ^ 16, expected ^ (1 << 48)] {
            let code = publish_after(Emit::default(), name, None, target, expected);
            let before = v.cpu.clone();
            if target == expected {
                assert_eq!(run(&mut v, &code), RET);
                assert_eq!(v.cpu.jit.calls, before.jit.calls + 1);
            } else {
                assert_eq!(run(&mut v, &code), target);
                assert_eq!(v.cpu, before);
            }
        }
    }
}
