mod ctype;
mod fields;
mod strings;

use super::*;
use crate::{
    pe::{Export, dll::Module},
    vm::fast::Context,
};

fn context(image: &mut Image) -> Context {
    let mut ctx = Context::default();
    ctx.attach(image);
    ctx
}

#[test]
fn bounded_access_checks_both_spans_before_copy_and_stops_at_nul() {
    let mut vm = crate::tests::vm(&[0xc3]);
    let mut cpu = Cpu {
        fast: context(&mut vm.image),
        ..Cpu::default()
    };
    let end = vm.image.base + vm.image.main_len as u64;
    let p = vm.image.main_len - 8;
    vm.image.mem[p..p + 8].copy_from_slice(b"xyz\0xyw\0");
    cpu.gpr[1] = end - 8;
    cpu.gpr[2] = end - 4;
    cpu.gpr[4] = vm.image.stack;
    cpu.gpr[8] = 5;
    let before = cpu.clone();
    assert_eq!(memory::resolve("memcpy").unwrap()(&mut cpu), 1);
    assert_eq!(cpu, before);
    assert_eq!(&vm.image.mem[p..p + 8], b"xyz\0xyw\0");
    cpu.gpr[8] = u64::MAX;
    for (op, want) in [("strcmp", 3), ("strncmp", 3), ("strlen", 3)] {
        assert_eq!(memory::resolve(op).unwrap()(&mut cpu), 0);
        assert_eq!(cpu.gpr[0], want);
        assert_eq!(cpu.gpr[4], vm.image.stack);
    }
    cpu.gpr[1] = end - 4;
    cpu.gpr[2] = 0;
    assert_eq!(memory::resolve("strchr").unwrap()(&mut cpu), 0);
    assert_eq!(cpu.gpr[0], end - 1);
    cpu.gpr[1] = u64::MAX;
    cpu.gpr[8] = 0;
    for op in ["memchr", "memcmp", "strncmp", "memcpy", "memset"] {
        assert_eq!(memory::resolve(op).unwrap()(&mut cpu), 0);
    }
}

#[test]
fn case_folding_matches_the_dispatcher() {
    let mut vm = crate::tests::vm(&[0xc3]);
    let mut cpu = Cpu {
        fast: context(&mut vm.image),
        ..Cpu::default()
    };
    let end = vm.image.base + vm.image.main_len as u64;
    let p = vm.image.main_len - 16;
    for (text, count) in [
        (b"AbCd\0\0\0\0aBcD\0\0\0\0", 8),
        (b"AbCd\0\0\0\0aBc_\0\0\0\0", 8),
        (b"AbCd\0\0\0\0aBc_\0\0\0\0", 3),
        (b"\xc9x\0\0\0\0\0\0\xe9x\0\0\0\0\0\0", 8),
        (b"abc\0\0\0\0\0ABCD\0\0\0\0", 0),
    ] {
        vm.image.mem[p..p + 16].copy_from_slice(text);
        (cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]) = (end - 16, end - 8, count);
        cpu.gpr[4] = vm.image.stack;
        for op in ["_stricmp", "_strnicmp"] {
            let want = crate::win::byte_compare(&vm.image, op, end - 16, end - 8, count as usize);
            assert_eq!(memory::resolve(op).unwrap()(&mut cpu), 0);
            assert_eq!(cpu.gpr[0], want.unwrap(), "{op} {text:?}");
        }
    }
}

#[test]
fn scalar_results_match_dispatch_bit_for_bit_in_both_widths() {
    let mut vm = crate::tests::vm(&[0xc3]);
    let mut cpu = Cpu::default();
    for op in [
        "sin", "cos", "tan", "asin", "acos", "atan", "atan2", "log", "exp", "pow", "fmod", "sqrt",
        "ceil", "floor", "round", "trunc", "fabs", "log2", "log10", "exp2", "sinh", "cosh", "tanh",
        "asinh", "fmin", "fmax", "hypot",
    ] {
        for single in [false, true] {
            let name = format!("{op}{}", if single { "f" } else { "" });
            let fast = math::resolve::<false>(&name).unwrap();
            for x in [-0.0, 0.0, 0.125, 0.5, 0.9375, 1.0, 2.25, 7.5] {
                let bits = |v: f64| {
                    if single {
                        u64::from((v as f32).to_bits())
                    } else {
                        v.to_bits()
                    }
                };
                cpu.ymm[0][0] = bits(x);
                cpu.ymm[1][0] = bits(1.5);
                cpu.gpr[4] = vm.image.stack;
                let before = cpu.clone();
                if fast(&mut cpu) != 0 {
                    assert_eq!(cpu, before);
                    continue;
                }
                let mut slow = before.clone();
                vm.sys
                    .call(
                        &format!("msvcrt.dll!{name}"),
                        &mut slow,
                        &mut vm.image,
                        false,
                        &[],
                    )
                    .unwrap();
                assert_eq!(cpu.ymm[0], slow.ymm[0], "{name}({x})");
                assert_eq!(cpu.gpr, before.gpr);
            }
        }
    }
    cpu.ymm[0][0] = 3f64.to_bits();
    cpu.ymm[1][0] = (-4f64).to_bits();
    assert_eq!(math::resolve::<false>("_hypot").unwrap()(&mut cpu), 0);
    assert_eq!(f64::from_bits(cpu.ymm[0][0]), 5.0);
    cpu.ymm[0][0] = (-1.0f64).to_bits();
    let before = cpu.clone();
    assert_eq!(math::resolve::<false>("sqrt").unwrap()(&mut cpu), 1);
    assert_eq!(cpu, before);
}

#[test]
fn cached_blocks_cross_threads_and_return_to_serialized_heap() {
    let mut vm = crate::tests::vm(&[0xc3]);
    let mut cpu = Cpu::default();
    let make_state = |sys: &mut System, img: &Image| {
        let mut state = State::default();
        state.pool = Some(sys.attach_heap(img, &state.cache));
        state
    };
    let first = make_state(&mut vm.sys, &vm.image);
    let second = make_state(&mut vm.sys, &vm.image);
    cpu.gpr[4] = vm.image.stack;
    cpu.gpr[1] = 64;
    vm.sys
        .call(
            "vcruntime140.dll!??2@YAPEAX_K@Z",
            &mut cpu,
            &mut vm.image,
            false,
            &[],
        )
        .unwrap();
    let ptr = cpu.gpr[0];
    cpu.fast = context(&mut vm.image);
    cpu.fast.crt = std::ptr::from_ref(&first) as usize;
    cpu.gpr[1] = ptr;
    assert_eq!(
        heap::resolve("??3@YAXPEAX_K@Z", false).unwrap()(&mut cpu),
        0
    );
    let before = cpu.clone();
    assert_eq!(heap::resolve("free", false).unwrap()(&mut cpu), 1);
    assert_eq!(cpu, before);
    cpu.gpr[1] = vm.image.process_heap();
    cpu.gpr[8] = 63;
    assert_eq!(heap::resolve("HeapAlloc", true).unwrap()(&mut cpu), 0);
    assert_eq!(cpu.gpr[0], ptr);
    cpu.fast.crt = std::ptr::from_ref(&second) as usize;
    cpu.gpr[8] = ptr;
    assert_eq!(heap::resolve("HeapSize", true).unwrap()(&mut cpu), 0);
    assert_eq!(cpu.gpr[0], 63);
    cpu.gpr[9] = 50000;
    let before = cpu.clone();
    assert_eq!(heap::resolve("HeapReAlloc", true).unwrap()(&mut cpu), 1);
    assert_eq!(cpu, before);
    vm.sys
        .call(
            "kernel32.dll!HeapReAlloc",
            &mut cpu,
            &mut vm.image,
            false,
            &[],
        )
        .unwrap();
    cpu.gpr[8] = cpu.gpr[0];
    assert_ne!(cpu.gpr[8], 0);
    vm.sys
        .call("kernel32.dll!HeapSize", &mut cpu, &mut vm.image, false, &[])
        .unwrap();
    assert_eq!(cpu.gpr[0], 50000);
}

#[test]
#[ignore = "requires a local x64 vcruntime140.dll, never checked in"]
fn translated_vcruntime_agrees_on_buffers_and_pointers() {
    let file = std::fs::read(".local/vcredist/vcruntime140.dll").unwrap();
    let mut vm = crate::tests::vm(&[0xc3]);
    vm.limit = 1_000_000;
    let (base, _) = crate::pe::dll::layout(&file).unwrap();
    let dll = Module::install(&mut vm.image, &file, base, 1).unwrap();
    let a = vm.image.process_heap() + 65;
    let b = a + 257;
    let p = vm.image.writable(a, 512).unwrap();
    for op in ["memmove", "memcpy", "memset", "memcmp", "memchr", "strchr"] {
        let Some(Export::Address(ip)) = dll.export(&vm.image, op).unwrap() else {
            panic!("{op}")
        };
        for n in [0, 1, 7, 8, 15, 16, 17, 31, 32, 63, 64, 65, 127, 128, 193] {
            let mut data = [0xab; 512];
            data[50] = 0xfe;
            data[200] = 0;
            data[257..].fill(0x52);
            vm.image.mem[p..p + 512].copy_from_slice(&data);
            vm.cpu.gpr[1] = a;
            vm.cpu.gpr[2] = match op {
                "memset" | "memchr" | "strchr" => 0xfe,
                "memmove" => a + 1,
                _ => b,
            };
            vm.cpu.gpr[8] = n;
            let mut fast = (*vm.cpu).clone();
            let got = vm.invoke(ip).unwrap_or_else(|e| panic!("{op}({n}): {e}"));
            let expected = vm.image.mem[p..p + 512].to_vec();
            vm.image.mem[p..p + 512].copy_from_slice(&data);
            fast.fast = context(&mut vm.image);
            assert_eq!(memory::resolve(op).unwrap()(&mut fast), 0);
            assert_eq!(vm.image.mem[p..p + 512], expected, "{op}({n})");
            if op == "memcmp" {
                // Only the sign of a nonzero result is specified by C.
                assert_eq!((fast.gpr[0] as i32).signum(), (got as i32).signum());
            } else {
                assert_eq!(fast.gpr[0], got, "{op}({n})");
            }
        }
    }
}

// x86_64-w64-mingw32-gcc -nostdlib -shared -O2 -fno-builtin -Wl,--entry,0,--no-insert-timestamp probes/fast-crt-math.c -o target/fast-crt-math.dll
#[test]
#[ignore = "build the x64 math reference DLL first"]
fn translated_x87_dll_reports_last_bit_differences() {
    let file = std::fs::read("target/fast-crt-math.dll").unwrap();
    let mut vm = crate::tests::vm(&[0xc3]);
    vm.limit = 1_000_000;
    let (base, _) = crate::pe::dll::layout(&file).unwrap();
    let dll = Module::install(&mut vm.image, &file, base, 1).unwrap();
    for op in [
        "sin", "cos", "tan", "sqrt", "log", "exp", "pow", "atan2", "fmod",
    ] {
        for single in [false, true] {
            let name = format!("{op}{}", if single { "f" } else { "" });
            let Some(Export::Address(ip)) = dll.export(&vm.image, &name).unwrap() else {
                panic!("{name}")
            };
            let fast = math::resolve::<false>(&name).unwrap();
            let mut max = 0;
            let mut different = 0;
            for i in 1..=128 {
                let bits = |x: f64| {
                    if single {
                        u64::from((x as f32).to_bits())
                    } else {
                        x.to_bits()
                    }
                };
                vm.cpu.ymm[0][0] = bits(i as f64 / 32.);
                vm.cpu.ymm[1][0] = bits(1.5);
                let mut native = (*vm.cpu).clone();
                assert_eq!(fast(&mut native), 0);
                vm.invoke(ip)
                    .unwrap_or_else(|e| panic!("{name}({i}/32): {e}"));
                let diff = vm.cpu.ymm[0][0].abs_diff(native.ymm[0][0]);
                max = max.max(diff);
                different += usize::from(diff != 0);
            }
            eprintln!("{name}: {different}/128 differ, max {max} ulp");
            if matches!(op, "sqrt" | "fmod") {
                assert_eq!(max, 0, "{name}");
            } else {
                assert!(max <= 4, "{name}: {max}");
            }
        }
    }
}

#[test]
fn private_heap_blocks_cross_threads_and_leave_no_cache_after_destroy() {
    let mut vm = crate::tests::vm(&[0xc3]);
    let mut cpu = Cpu::default();
    cpu.gpr[4] = vm.image.stack;
    let call = |vm: &mut crate::vm::Vm<'_>, cpu: &mut Cpu, op: &str| {
        vm.sys
            .call(
                &format!("kernel32.dll!{op}"),
                cpu,
                &mut vm.image,
                false,
                &[],
            )
            .unwrap();
        cpu.gpr[0]
    };
    let handle = call(&mut vm, &mut cpu, "HeapCreate");
    assert_ne!(handle, 0);
    let mut first = State::default();
    let mut second = State::default();
    for state in [&mut first, &mut second] {
        state.pool = Some(vm.sys.attach_heap(&vm.image, &state.cache));
        vm.sys.prepare_private(&mut state.private, vm.image.tid);
    }
    cpu.gpr[1] = handle;
    cpu.gpr[8] = 64;
    let addr = call(&mut vm, &mut cpu, "HeapAlloc");
    assert_ne!(addr, 0);
    cpu.fast = context(&mut vm.image);
    cpu.fast.crt = std::ptr::from_ref(&first) as usize;
    cpu.gpr[8] = addr;
    assert_eq!(heap::resolve("HeapFree", true).unwrap()(&mut cpu), 0);
    cpu.gpr[8] = 63;
    assert_eq!(heap::resolve("HeapAlloc", true).unwrap()(&mut cpu), 0);
    assert_eq!(cpu.gpr[0], addr);
    cpu.fast.crt = std::ptr::from_ref(&second) as usize;
    cpu.gpr[8] = addr;
    assert_eq!(heap::resolve("HeapSize", true).unwrap()(&mut cpu), 0);
    assert_eq!(cpu.gpr[0], 63);
    assert_eq!(call(&mut vm, &mut cpu, "HeapValidate"), 1);
    assert_eq!(heap::resolve("HeapFree", true).unwrap()(&mut cpu), 0);
    cpu.fast.crt = std::ptr::from_ref(&first) as usize;
    assert!(first.recent.get().is_some());
    // Reusing a checked address must not let the first worker take a
    // block now cached by the second worker or publish a second free.
    let before = cpu.clone();
    assert_eq!(heap::resolve("HeapFree", true).unwrap()(&mut cpu), 1);
    assert_eq!(cpu, before);
    cpu.gpr[8] = 63;
    assert_eq!(heap::resolve("HeapAlloc", true).unwrap()(&mut cpu), 1);
    cpu.fast.crt = std::ptr::from_ref(&second) as usize;
    assert_eq!(heap::resolve("HeapAlloc", true).unwrap()(&mut cpu), 0);
    assert_eq!(cpu.gpr[0], addr);
    assert_eq!(call(&mut vm, &mut cpu, "HeapDestroy"), 1);
    second.initialized = true;
    prepare(&mut second, &mut vm.sys, &mut vm.image);
    assert!(second.recent.get().is_none());
    assert!(second.private.get(handle).is_none());
}

// Same checked work as tools/bench/locks.c, with real guest mappings and
// pinned per-thread state, but no translated calls or dispatcher in the loop.
#[test]
#[ignore = "ARM64 handler microbenchmark, pass --ignored --nocapture"]
fn direct_heap_workers() {
    use std::sync::mpsc;
    use std::time::{Duration, Instant};
    const WORKERS: usize = 8;
    const WARMUP: u32 = 1024;
    const REPEATS: u32 = 65536;

    for name in ["private_heap", "process_heap", "crt_malloc"] {
        let mut vm = crate::tests::vm(&[0xc3]);
        let mut cpu = Cpu::default();
        cpu.gpr[4] = vm.image.stack;
        let kernel = name != "crt_malloc";
        let heap = if name == "private_heap" {
            cpu.gpr[2] = 65536;
            vm.sys
                .call(
                    "kernel32.dll!HeapCreate",
                    &mut cpu,
                    &mut vm.image,
                    false,
                    &[],
                )
                .unwrap();
            cpu.gpr[0]
        } else {
            vm.image.process_heap()
        };
        let alloc = std::hint::black_box(
            heap::resolve(if kernel { "HeapAlloc" } else { "malloc" }, kernel).unwrap(),
        );
        let free = std::hint::black_box(
            heap::resolve(if kernel { "HeapFree" } else { "free" }, kernel).unwrap(),
        );
        let mut workers = Vec::new();
        for id in 1..=WORKERS {
            vm.image.tid = id as u32;
            let mut state = State::default();
            state.pool = Some(vm.sys.attach_heap(&vm.image, &state.cache));
            vm.sys.prepare_private(&mut state.private, vm.image.tid);
            workers.push((state, 0));
        }
        for (i, (state, ptr)) in workers.iter_mut().enumerate() {
            vm.image.tid = (i + 1) as u32;
            cpu.gpr[1] = heap;
            cpu.gpr[2] = 0;
            cpu.gpr[8] = 64;
            vm.sys
                .call(
                    "kernel32.dll!HeapAlloc",
                    &mut cpu,
                    &mut vm.image,
                    false,
                    &[],
                )
                .unwrap();
            *ptr = cpu.gpr[0];
            assert_ne!(*ptr, 0);
            cpu.fast = context(&mut vm.image);
            cpu.fast.crt = std::ptr::from_ref(state) as usize;
            cpu.gpr[8] = *ptr;
            if !kernel {
                cpu.gpr[1] = *ptr;
            }
            assert_eq!(free(&mut cpu), 0);
        }
        let ctx = context(&mut vm.image);
        let mut samples = [0u128; 7];
        for elapsed in &mut samples {
            std::thread::scope(|scope| {
                let (tx, rx) = mpsc::channel();
                let mut starts = Vec::new();
                let mut jobs = vec![];
                for (id, (state, expected)) in workers.iter_mut().enumerate() {
                    let (tx, fast) = (tx.clone(), ctx.clone());
                    let (go, start) = mpsc::channel();
                    starts.push(go);
                    jobs.push(scope.spawn(move || {
                        let mut cpu = Cpu {
                            fast,
                            concurrent: 1,
                            ..Cpu::default()
                        };
                        cpu.fast.crt = std::ptr::from_ref(state) as usize;
                        let p = cpu.fast.write(*expected, 64).unwrap().cast::<u32>();
                        for i in 0..WARMUP + REPEATS {
                            if i == WARMUP {
                                tx.send(()).unwrap();
                                start.recv().unwrap();
                            }
                            cpu.gpr[1] = if kernel { heap } else { 64 };
                            cpu.gpr[8] = 64;
                            assert_eq!(alloc(&mut cpu), 0);
                            assert_eq!(cpu.gpr[0], *expected);
                            // The allocation is live and exclusive to this worker.
                            unsafe {
                                p.write_volatile(i);
                                p.add(15).write_volatile(id as u32);
                                assert_eq!(p.read_volatile(), i);
                                assert_eq!(p.add(15).read_volatile(), id as u32);
                            }
                            cpu.gpr[if kernel { 8 } else { 1 }] = cpu.gpr[0];
                            assert_eq!(free(&mut cpu), 0);
                            assert_eq!(cpu.gpr[0], u64::from(kernel));
                        }
                    }));
                }
                for _ in 0..WORKERS {
                    rx.recv_timeout(Duration::from_secs(5)).unwrap();
                }
                let begin = Instant::now();
                for go in starts {
                    go.send(()).unwrap();
                }
                for job in jobs {
                    job.join().unwrap();
                }
                *elapsed = begin.elapsed().as_nanos();
            });
        }
        samples.sort_unstable();
        eprintln!(
            "{name} direct_ns={:.3} workers={WORKERS} repeats={REPEATS} samples_ns={samples:?}",
            samples[3] as f64 / (WORKERS * REPEATS as usize) as f64
        );
    }
}

#[test]
fn aligned_resize_moves_overlapping_payload_and_preserves_it_on_failure() {
    let mut vm = crate::tests::vm(&[0xc3]);
    let mut first = State::default();
    let mut second = State::default();
    first.pool = Some(vm.sys.attach_heap(&vm.image, &first.cache));
    vm.image.tid += 1;
    second.pool = Some(vm.sys.attach_heap(&vm.image, &second.cache));
    let mut cpu = Cpu::default();
    cpu.gpr[4] = vm.image.stack - 64;
    cpu.gpr[1] = 37;
    cpu.gpr[2] = 64;
    cpu.gpr[8] = 3;
    vm.sys
        .call(
            "ucrtbase.dll!_aligned_offset_malloc",
            &mut cpu,
            &mut vm.image,
            false,
            &[],
        )
        .unwrap();
    let addr = cpu.gpr[0];
    assert_eq!((addr + 3) & 63, 0);
    vm.image.put64(addr, 0x12345678).unwrap();
    vm.image.put64(addr + 29, 0x99887766).unwrap();
    vm.image.put64(cpu.gpr[4] + 40, 7).unwrap();
    cpu.fast = context(&mut vm.image);
    cpu.fast.crt = std::ptr::from_ref(&first) as usize;
    cpu.gpr[1] = addr;
    cpu.gpr[2] = 5;
    cpu.gpr[8] = 9;
    cpu.gpr[9] = 64;
    let recalloc = heap::resolve("_aligned_offset_recalloc", false).unwrap();
    assert_eq!(recalloc(&mut cpu), 0);
    let next = cpu.gpr[0];
    assert_eq!((next + 7) & 63, 0);
    assert_ne!(addr, next);
    assert_eq!(vm.image.read64(next), Ok(0x12345678));
    assert_eq!(vm.image.read64(next + 29), Ok(0x99887766));
    assert_eq!(vm.image.read64(next + 37), Ok(0));
    assert!(first.pool.as_ref().unwrap().get(addr).is_none());
    cpu.fast.crt = std::ptr::from_ref(&second) as usize;
    cpu.gpr[1] = next;
    cpu.gpr[2] = u64::MAX;
    let before = cpu.clone();
    assert_eq!(recalloc(&mut cpu), 1);
    assert_eq!(cpu, before);
    assert_eq!(heap::resolve("_aligned_msize", false).unwrap()(&mut cpu), 0);
    assert_eq!(cpu.gpr[0], 45);
    let free = heap::resolve("_aligned_free", false).unwrap();
    assert_eq!(free(&mut cpu), 0);
    assert_eq!(free(&mut cpu), 1);
    cpu.gpr[1] = 37;
    cpu.gpr[2] = 64;
    cpu.gpr[8] = 3;
    assert_eq!(
        heap::resolve("_aligned_offset_malloc", false).unwrap()(&mut cpu),
        0
    );
    assert_eq!(cpu.gpr[0], addr);
    assert_eq!(vm.image.read64(addr), Ok(0));
}

#[test]
fn strstr_declines_unterminated_inputs_even_for_empty_or_matching_needles() {
    let mut bytes = *b"abc\0\0abc";
    let mut cpu = Cpu::default();
    cpu.fast.base = 0x1000;
    cpu.fast.len = bytes.len();
    cpu.fast.mem = bytes.as_mut_ptr() as usize;
    for (a, b) in [(5, 4), (5, 0), (0, 5), (0, 8)] {
        cpu.gpr[1] = cpu.fast.base + a;
        cpu.gpr[2] = cpu.fast.base + b;
        cpu.gpr[0] = 123;
        let before = cpu.clone();
        assert_eq!(memory::strstr(&mut cpu), 1);
        assert_eq!(cpu, before);
    }
    bytes[7] = 0;
    cpu.fast.mem = bytes.as_mut_ptr() as usize;
    cpu.gpr[2] = cpu.fast.base + 5;
    assert_eq!(memory::strstr(&mut cpu), 0);
    assert_eq!(cpu.gpr[0], cpu.fast.base);
}

#[test]
fn setjmp_validates_the_entire_buffer_and_frame_before_committing() {
    let mut vm = crate::tests::vm(&[0xc3]);
    let end = vm.image.base + vm.image.main_len as u64;
    let sp = vm.image.stack - 512;
    vm.image.put64(sp, vm.image.entry).unwrap();
    vm.image.put64(end - 8, 0x1234).unwrap();
    vm.cpu.fast = context(&mut vm.image);
    for (addr, rsp) in [(end - 8, sp), (sp + 8, end - 7)] {
        vm.cpu.gpr[1] = addr;
        vm.cpu.gpr[4] = rsp;
        let before = vm.cpu.clone();
        assert_eq!(setjmp(&mut vm.cpu), 1);
        assert_eq!(vm.cpu, before);
        assert_eq!(vm.image.read64(end - 8), Ok(0x1234));
    }
    vm.cpu.gpr[1] = sp + 17;
    vm.cpu.gpr[2] = sp + 96;
    vm.cpu.gpr[4] = sp;
    vm.cpu.gpr[12] = 42;
    vm.cpu.ymm[14] = [17, 18, 19, 20];
    assert_eq!(setjmp(&mut vm.cpu), 0);
    assert_eq!(vm.cpu.gpr[4], sp);
    vm.cpu.gpr[12] = 0;
    vm.cpu.ymm[14] = [0; 4];
    vm.cpu.gpr[2] = 23;
    vm.jump_context(0, true).unwrap();
    assert_eq!(vm.ip, vm.image.entry);
    assert_eq!(vm.cpu.gpr[0], 23);
    assert_eq!(vm.cpu.gpr[4], sp + 8);
    assert_eq!(vm.cpu.gpr[12], 42);
    assert_eq!(vm.cpu.ymm[14], [17, 18, 0, 0]);
}
