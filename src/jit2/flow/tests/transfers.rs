//! Reproducible differential tests using real x64 instruction streams.
use super::*;
use crate::vm::Vm;

fn next(s: &mut u64) -> u64 {
    *s ^= *s << 13;
    *s ^= *s >> 7;
    *s ^= *s << 17;
    *s
}

fn compare(vms: &mut [Vm<'_>; 2], seed: u64, input: u64, target: u64, ret: u64) {
    let [slow, fast] = vms.each_mut().map(|v| {
        v.cpu.gpr[0] = input;
        v.cpu.gpr[8] = target;
        v.cpu.gpr[9] = ret;
        v.cpu.set_flags(seed & 0x8d5);
        let result = v
            .run()
            .unwrap_or_else(|err| panic!("{seed:#x} at {:#x}: {err}", v.ip));
        assert_eq!(v.cpu.gpr[4], v.image.stack + 8);
        (result, v.cpu.gpr, v.cpu.flags(), v.ip)
    });
    assert_eq!(
        slow, fast,
        "seed={seed:#x}, target={target:#x}, return={ret:#x}"
    );
}

fn pair(bytes: &[u8]) -> [Vm<'static>; 2] {
    [false, true].map(|eager| {
        let mut v = crate::tests::vm(bytes);
        v.tier2 = eager.then(|| Box::new(Flow::new(0)));
        v.limit = 1_000_000;
        v
    })
}

#[test]
fn differential_virtual_calls_ret_imm_and_overwritten_return() {
    let mut code = vec![
        0x48, 0x83, 0xec, 0x10, // sub rsp,16
        0x41, 0xff, 0xd0, // call r8
        0x83, 0xd0, 0x01, 0xc3, // adc eax,1; ret
        0x83, 0xd0, 0x02, 0xc3, // alternate: adc eax,2; ret
    ];
    let mut entries = vec![];
    for n in 0..8 {
        entries.push(A + code.len() as u64);
        code.extend([0x83, 0xc0, n]); // add eax,n
        if n & 1 != 0 {
            code.extend([0x4c, 0x89, 0x0c, 0x24]); // mov [rsp],r9
        }
        code.extend([0xc2, 0x10, 0]); // ret 16
    }
    let mut vms = pair(&code);
    let mut seed = 0x1732_4b57_2d62_7719;
    for _ in 0..512 {
        let n = next(&mut seed);
        compare(
            &mut vms,
            n,
            n >> 8,
            entries[(n & 7) as usize],
            A + 7 + ((n >> 4) & 4),
        );
    }
}

const TABLE: usize = 256;
fn switch(guard: bool, hoisted: bool) -> (Vec<u8>, usize) {
    let mut code = if guard {
        vec![0x83, 0xf8, 7, 0x77, 0x3b] // cmp eax,7; ja default (+64)
    } else {
        vec![0x83, 0xe0, 7] // and eax,7
    };
    if !hoisted {
        code.extend([0x4c, 0x8d, 0x05]); // lea r8,[rip+table]
        code.extend(((TABLE - code.len() - 4) as u32).to_le_bytes());
    }
    code.extend([0x49, 0x63, 0x04, 0x80, 0x4c, 0x01, 0xc0]); // movsxd rax,[r8+rax*4]; add rax,r8
    let jump = code.len();
    code.extend([0xff, 0xe0]);
    code.resize(TABLE, 0xcc);
    for n in 0..10 {
        let p = 64 + 8 * n;
        code[p..p + 6].copy_from_slice(&[0xb8, n as u8, 0, 0, 0, 0xc3]);
        if n < 8 {
            code.extend(((p as i32 + 8) - TABLE as i32).to_le_bytes());
        }
    }
    (code, jump)
}

#[test]
fn switch_link_checks_protection_contents_and_invalidates_edges() {
    let (code, jump) = switch(true, false);
    let mut v = crate::tests::vm(&code);
    let mut f = Flow::new(0);
    let ip = A + jump as u64;
    let e = emit(ip, &[0xaa0803e0], Indirect);
    let build = |f: &mut Flow, image: &Image| {
        link::publish_for(
            &mut f.pages,
            ip,
            &e,
            &mut f.cache.sites,
            image,
            &v.cpu,
            &mut crate::native::Dispatch::new(),
        )
        .unwrap()
    };
    assert_eq!(build(&mut f, &v.image).targets().count(), 0); // writable
    v.image.permissions[1] = 0x20;
    let p = 4096 + TABLE;
    let saved: [u8; 4] = v.image.mem[p..p + 4].try_into().unwrap();
    v.image.mem[p..p + 4].copy_from_slice(&i32::MAX.to_le_bytes());
    assert_eq!(build(&mut f, &v.image).targets().count(), 0); // non-executable target
    v.image.mem[p..p + 4].copy_from_slice(&saved);
    let table = build(&mut f, &v.image);
    assert_eq!(table.targets().count(), 8);
    f.cache
        .install(
            ip,
            Region {
                code: table,
                source: vec![].into(),
            },
        )
        .unwrap();
    let first = A + 72;
    let mut cpu = state();
    f.add(emit(first, &[], Direct(D)));
    for value in [first, first + 1, first - 1, first + (1 << 32), 0, u64::MAX] {
        cpu.gpr[0] = value;
        assert_eq!(
            f.enter(ip, &mut cpu, 1, true),
            if value == first { D } else { value }
        );
        assert_eq!(cpu.nzcv, state().nzcv);
        assert_eq!(cpu.parity, state().parity);
    }
    f.cache.invalidate(first).unwrap();
    cpu.gpr[0] = first;
    assert_eq!(f.enter(ip, &mut cpu, 1, true), first);
    f.add(emit(first, &[], Direct(B)));
    assert_eq!(f.enter(ip, &mut cpu, 1, true), B);
}

#[test]
fn a_table_dispatches_by_slot_whatever_its_guard_leaves_behind() {
    // cmp eax,3; ja default; call [r8+rax*8]; ret
    let mut code = b"\x83\xf8\x03\x77\x3b\x41\xff\x14\xc0\xc3".to_vec();
    code.resize(TABLE, 0xcc);
    // setp al; ret
    code[64..68].copy_from_slice(b"\x0f\x9a\xc0\xc3");
    for n in 0..4 {
        let p = 72 + 8 * n;
        code[p..p + 6].copy_from_slice(&[0xb8, n as u8, 0, 0, 0, 0xc3]);
        code.extend((A + p as u64).to_le_bytes());
    }
    let mut v = crate::tests::vm(&code);
    v.image.permissions[1] = 0x20;
    v.cpu.gpr[8] = A + TABLE as u64;
    let fetch = |ip: u64| Some(code.get((ip - A) as usize..)?.to_vec());
    let mut f = Flow::new(0);
    PRUNE.set(true);
    for unbounded in [false, true] {
        let e = with_unbounded(unbounded, || {
            memory::with_image(&v.image, || compile(A, fetch, |_, _| false))
        })
        .unwrap();
        // PF for the default case is built behind the call.
        assert_eq!(e.tail != 0, unbounded);
        let block = link::publish_for(
            &mut f.pages,
            A,
            &e,
            &mut f.cache.sites,
            &v.image,
            &v.cpu,
            &mut crate::native::Dispatch::new(),
        );
        assert_ne!(block.unwrap().dependencies().count(), 0);
    }
    PRUNE.set(false);
}

#[test]
fn differential_masked_and_guarded_tables_with_mutating_targets() {
    let mut seed = 0x7ba2_3940_2d87_19fc;
    for (guard, hoisted) in [(true, false), (false, false), (false, true)] {
        let (code, _) = switch(guard, hoisted);
        let mut vms = pair(&code);
        for v in &mut vms {
            v.image.permissions[1] = 0x20;
        }
        for i in 0..192 {
            let n = next(&mut seed);
            let index = (n & 7) as usize;
            if i > 16 {
                // A host edit can redirect to a different case, or to the
                // default/extra case outside the published table.
                let dest = 64 + 8 * ((n >> 8) % 10) as i32;
                for v in &mut vms {
                    let p = 4096 + TABLE + 4 * index;
                    v.image.mem[p..p + 4].copy_from_slice(&(dest - TABLE as i32).to_le_bytes());
                }
            }
            let input = if guard { n & 15 } else { n };
            compare(&mut vms, n, input, A + TABLE as u64, 0);
        }
    }
}

#[test]
fn differential_masked_function_pointer_array() {
    let mut code = vec![
        0x83, 0xe0, 3, // and eax,3
        0x41, 0xff, 0x14, 0xc0, // call [r8+rax*8]
        0xc3,
    ];
    code.resize(TABLE, 0xcc);
    for n in 0..5 {
        let p = 64 + 8 * n;
        code[p..p + 6].copy_from_slice(&[0xb8, n as u8, 0, 0, 0, 0xc3]);
        if n < 4 {
            code.extend((A + p as u64).to_le_bytes());
        }
    }
    let mut vms = pair(&code);
    for v in &mut vms {
        v.image.permissions[1] = 0x20;
    }
    let mut seed = 0xd8e0_b421_5441_8807;
    for i in 0..128 {
        let n = next(&mut seed);
        if i >= 16 {
            for v in &mut vms {
                let p = 4096 + TABLE + 8 * (n as usize & 3);
                let target = A + 64 + 8 * ((n >> 8) % 5);
                v.image.mem[p..p + 8].copy_from_slice(&target.to_le_bytes());
            }
        }
        compare(&mut vms, n, n, A + TABLE as u64, 0);
        if i == 0 {
            // Check before mutation. Recompilation can coalesce duplicates
            // once we start replacing slots with the same function.
            let flow = vms[1].tier2.as_ref().unwrap();
            let mut targets: Vec<_> = flow.cache.regions[&A]
                .code
                .targets()
                .map(|(_, ip)| ip)
                .collect();
            targets.sort_unstable();
            assert_eq!(targets, [A + 7, A + 64, A + 72, A + 80, A + 88]);
        }
    }
}

#[test]
fn zero_guest_pc_cannot_hit_an_empty_prediction_or_inline_cache() {
    for kind in [
        Return,
        Indirect,
        Call {
            target: None,
            ret: B,
        },
    ] {
        let mut f = Flow::new(0);
        let mut cpu = state();
        let mut words = vec![0xaa1f03e0]; // mov x0,xzr
        immediate(&mut words, 1, B);
        f.add(emit(A, &words, kind));
        cpu.remaining = 513;
        for _ in 0..513 {
            assert_eq!(f.enter(A, &mut cpu, 1, true), 0);
        }
        assert_eq!(cpu.remaining, 0);
        assert_eq!(cpu.nzcv, state().nzcv);
    }
    // Overwrite the actual return word, then execute a guest RET.
    let mut v = crate::tests::vm(&[0x48, 0xc7, 0x04, 0x24, 0, 0, 0, 0, 0xc3]);
    v.tier2 = Some(Box::new(Flow::new(0)));
    assert!(v.run().is_err());
    assert_eq!((v.ip, v.cpu.gpr[4]), (0, v.image.stack + 8));
}

#[test]
fn private_slot_leafs_observe_code_edits_and_dynamic_bases() {
    let mut code = vec![
        0x83, 0xe0, 1, // and eax,1
        0x41, 0xff, 0x14, 0xc0, // call [r8+rax*8]
        0xc3,
    ];
    code.resize(TABLE, 0xcc);
    for n in 0..3 {
        let p = 64 + 8 * n;
        code[p..p + 4].copy_from_slice(&[0x83, 0xc0, n as u8 + 1, 0xc3]);
        code.extend((A + p as u64).to_le_bytes());
    }
    let mut vms = pair(&code);
    for v in &mut vms {
        v.image.permissions[1] = 0x20;
        v.limit = u64::MAX;
    }
    let base = A + TABLE as u64;
    compare(&mut vms, 0x8d5, 0, base, 0);
    let block = &vms[1].tier2.as_ref().unwrap().cache.regions[&A].code;
    assert_eq!(block.dependencies().count(), 3);
    assert_eq!(block.targets().map(|(_, t)| t).collect::<Vec<_>>(), [A + 7]);
    compare(&mut vms, 0, 1, base + 8, 0); // third slot is outside the watch
    for v in &mut vms {
        v.image.mem[4096 + 66] = 19;
    }
    compare(&mut vms, 0x8d5, 0, base, 0);
    assert_eq!(vms[1].cpu.gpr[0], 19);
    assert_eq!(vms[1].image.read64(vms[1].image.stack - 8), Ok(A + 7));
}

#[test]
fn a_remote_table_and_its_inlined_leaves_each_retire_the_caller() {
    // and eax,1; call [r8+rax*8]; ret. Keep the caller, table and
    // leaves on distinct host pages even with 64 KiB mappings.
    let mut code = b"\x83\xe0\x01\x41\xff\x14\xc0\xc3".to_vec();
    let table = A + 65536;
    let leaf = A + 2 * 65536;
    code.resize(65536, 0xcc);
    code.extend(leaf.to_le_bytes());
    code.extend((leaf + 8).to_le_bytes());
    code.resize(2 * 65536, 0xcc);
    code.extend(b"\x83\xc0\x01\xc3\xcc\xcc\xcc\xcc\x83\xc0\x02\xc3");
    let mut pe = crate::tests::pe(&code);
    pe[0x98 + 56..0x98 + 60].copy_from_slice(&(2 * 65536 + 8192u32).to_le_bytes());
    pe[0x98 + 240 + 39] = 0x60; // RX
    for addr in [table, leaf + 8] {
        let mut v = Vm::new(Image::parse(&pe).unwrap());
        v.cpu.gpr[8] = table;
        v.cpu.gpr[0] = 1;
        v.tier2 = Some(Box::new(Flow::new(0)));
        v.limit = u64::MAX;
        assert_eq!(v.run(), Ok(3));
        let f = v.tier2.as_mut().unwrap();
        assert_eq!(f.cache.regions[&A].code.dependencies().count(), 3);
        for page in [table >> 12, leaf >> 12] {
            assert_eq!(f.cache.holders[&page], [A]);
        }
        v.image.code_watch().invalidate_code(addr..addr + 1);
        f.refresh(&v.image, &mut v.table);
        assert!(!f.cache.regions.contains_key(&A));
        for page in [table >> 12, leaf >> 12] {
            assert!(!f.cache.holders.contains_key(&page));
        }
    }
}

#[test]
fn relative_slot_requires_the_original_addend_and_page_watch() {
    let (code, _) = switch(false, true);
    let mut vms = pair(&code);
    let base = A + TABLE as u64;
    for v in &mut vms {
        v.image.permissions[1] = 0x20;
    }
    compare(&mut vms, 0, 0, base, 0);
    let v = &mut vms[1];
    let f = v.tier2.as_mut().unwrap();
    assert_eq!(
        f.cache.regions[&A].code.dependencies().next(),
        Some(base..base + 32)
    );
    // Same address as slot 2, but the ADD contributes eight more bytes.
    compare(&mut vms, 0x8d5, 0, base + 8, 0);
    let v = &mut vms[1];
    let f = v.tier2.as_mut().unwrap();
    v.image.code_watch().invalidate_code(base..base + 1);
    f.refresh(&v.image, &mut v.table);
    assert!(!f.cache.regions.contains_key(&A));
}

#[test]
fn failing_frame_store_and_indirect_load_preserve_rsp_and_flags() {
    let mut image = Image::parse(&crate::tests::pe(&[0xc3])).unwrap();
    for (bytes, expected) in [
        (&b"\x56\x48\x83\xec\x20\x45\x85\xc0\xc3"[..], 0),
        (&b"\xff\x10"[..], 0),
        (&b"\xe8\x10\0\0\0"[..], 0),
        (&b"\xc2\x10\0"[..], 0),
    ] {
        let e = crate::jit2::compile(0, |p| Some(bytes.get(p as usize..)?.to_vec()), |_, _| false)
            .unwrap();
        let block = publish_once(&e);
        let mut c = state();
        c.gpr[4] = 8;
        c.gpr[0] = 0;
        let old = c.clone();
        let ip = memory::run(&mut image, &mut c, |base, cpu| unsafe {
            block.run(cpu, base)
        })
        .unwrap();
        assert_eq!((ip, c.trap, c.completed), (expected, 1, 0));
        assert_eq!(c.gpr, old.gpr);
        assert_eq!(c.flags(), old.flags());
    }
}

#[test]
fn unbounded_recursive_epilogues_preserve_flags_across_stack_pages() {
    // mov ecx,depth; call f; ret
    // f: push rbx; sub rsp,32; test ecx,ecx; jz done
    //    mov ebx,ecx; dec ecx; call f
    // done: rol eax,3; xor eax,ebx; add rsp,32; pop rbx; ret
    for depth in [1u32, 7, 129, 513] {
        let mut code = vec![0xb9];
        code.extend(depth.to_le_bytes());
        code.extend([
            0xe8, 1, 0, 0, 0, 0xc3, 0x53, 0x48, 0x83, 0xec, 32, 0x85, 0xc9, 0x74, 9, 0x89, 0xcb,
            0xff, 0xc9, 0xe8, 0xee, 0xff, 0xff, 0xff, 0xc1, 0xc0, 3, 0x31, 0xd8, 0x48, 0x83, 0xc4,
            32, 0x5b, 0xc3,
        ]);
        let mut vms = pair(&code);
        for v in &mut vms {
            v.limit = u64::MAX;
            v.cpu.gpr[3] = 0xbeef;
        }
        compare(&mut vms, 0x8d5, 0x4321, 0, 0);
        assert_eq!(vms[0].cpu.steps, vms[1].cpu.steps);
    }
}

#[test]
fn selected_indirect_leafs_preserve_nonuniform_writes_and_continuation_flags() {
    let mut code = vec![
        0x89, 0xc1, 0x83, 0xe0, 3, // mov ecx,eax; and eax,3
        0x41, 0xff, 0x14, 0xc0, // call [r8+rax*8]
        0x89, 0xc2, 0xc1, 0xea, 9, 0x83, 0xe2, 15,
        0xc3, // mov edx,eax; shr edx,9; and edx,15; ret
    ];
    code.resize(TABLE, 0xcc);
    let arms: &[&[u8]] = &[
        b"\x8d\x81\x78\x56\x34\x12\xc1\xc0\x03\xc3",
        b"\x89\xc8\xc1\xe0\x04\x31\xc8\x89\xc1\xc3",
        b"\x69\xc1\x2f\x13\x6e\xbf\xc3",
        b"\xf7\xd1\xc3",
    ];
    for (k, arm) in arms.iter().enumerate() {
        let p = 64 + k * 16;
        code[p..p + arm.len()].copy_from_slice(arm);
        code.extend((A + p as u64).to_le_bytes());
    }
    let mut vms = pair(&code);
    for v in &mut vms {
        v.limit = u64::MAX;
        v.image.permissions[1] = 0x20;
    }
    let mut seed = 0x5234_d4ca_16e8_c213;
    for _ in 0..64 {
        let value = next(&mut seed);
        compare(&mut vms, value, value, A + TABLE as u64, 0);
        assert_eq!(vms[0].cpu.steps, vms[1].cpu.steps);
    }
    let block = &vms[1].tier2.as_ref().unwrap().cache.regions[&A].code;
    assert_eq!(
        block.targets().map(|(_, ip)| ip).collect::<Vec<_>>(),
        [A + 17]
    );
}

#[test]
fn recursive_call_reloads_an_aliased_argument_after_each_push() {
    // mov ecx,129; call f; ret
    // f: push rbx; sub rsp,32; test ecx,ecx; jz done
    // mov eax,[r8+8]; add eax,edx; dec ecx; mov ebx,edx; mov edx,eax; call f
    // done: rol eax,3; xor eax,ebx; add rsp,32; pop rbx; ret
    let code = [
        0xb9, 129, 0, 0, 0, 0xe8, 1, 0, 0, 0, 0xc3, 0x53, 0x48, 0x83, 0xec, 32, 0x85, 0xc9, 0x74,
        17, 0x41, 0x8b, 0x40, 8, 0x01, 0xd0, 0xff, 0xc9, 0x89, 0xd3, 0x89, 0xc2, 0xe8, 0xe6, 0xff,
        0xff, 0xff, 0xc1, 0xc0, 3, 0x31, 0xd8, 0x48, 0x83, 0xc4, 32, 0x5b, 0xc3,
    ];
    let mut vms = pair(&code);
    let sp = vms[0].image.stack;
    for depth in [0, 1, 3, 14, 74, 101] {
        let arg = sp - 16 - 48 * depth;
        for v in &mut vms {
            v.limit = u64::MAX;
            v.cpu.gpr[2] = 0xbac0_0001;
            v.cpu.gpr[3] = 0xaffe_9912;
            v.image.put64(arg, 0x5011_1145).unwrap();
        }
        crate::jit2::stats::startup(|| compare(&mut vms, 0x8d5, 0x4321, arg - 8, 0));
        if depth == 0 && !crate::jit2::stats::enabled() {
            let cache = &vms[1].tier2.as_ref().unwrap().cache;
            let entry = A + 11;
            assert!(cache.startup.contains_key(&entry));
            let block = &cache.regions[&entry].code;
            assert!(block.targets().all(|(_, target)| target != entry));
        }
        assert_eq!(vms[0].cpu.steps, vms[1].cpu.steps);
        for frame in 0..129 {
            for addr in [sp - 16 - 48 * frame, sp - 56 - 48 * frame] {
                assert_eq!(vms[0].image.read64(addr), vms[1].image.read64(addr));
            }
        }
    }
}

mod bridge;
