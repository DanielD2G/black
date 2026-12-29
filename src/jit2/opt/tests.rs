use super::*;
use crate::{
    jit2::{Emit, ExitKind, flow, ir::build},
    native::Cpu,
};

fn run(bytes: &[u8]) -> Vec<Node> {
    let mut region = build(
        0x1000,
        |ip| Some(bytes.get((ip - 0x1000) as usize..)?.to_vec()),
        |_, _| false,
    );
    let pcs: Vec<_> = region
        .nodes
        .iter()
        .map(|n| (n.inst.ip(), n.inst.len(), n.taken))
        .collect();
    let end = region.end;
    optimize(&mut region);
    assert_eq!(region.end, end);
    assert_eq!(
        pcs,
        region
            .nodes
            .iter()
            .map(|n| (n.inst.ip(), n.inst.len(), n.taken))
            .collect::<Vec<_>>()
    );
    region.nodes
}

#[test]
fn wraps_dwords_and_preserves_live_flags() {
    // mov eax,-1; add eax,2; mov rcx,rax; add rcx,-2; mov rdx,rcx
    let n = run(b"\xb8\xff\xff\xff\xff\x83\xc0\x02\x48\x89\xc1\x48\x83\xc1\xfe\x48\x89\xca");
    assert!(n[0].skip);
    assert_eq!(n[1].inst.code(), Code::Mov_r32_imm32);
    assert_eq!(n[1].inst.immediate(1), 1);
    assert_eq!(n[2].inst.immediate(1), 1);
    assert_eq!(n[3].inst.mnemonic(), M::Add);
    assert_ne!(n[3].live, 0);
    assert_eq!(n[4].inst.immediate(1), u64::MAX);
}

#[test]
fn immediates_must_fit_the_alu_encoding() {
    // mov eax,-1; add rbx,rax; add ecx,eax
    let n = run(b"\xb8\xff\xff\xff\xff\x48\x01\xc3\x01\xc1");
    assert_eq!(n[1].inst.op1_register(), R::RAX);
    assert_eq!(n[2].inst.immediate(1), u32::MAX as u64);
    // mov rax,-1; add rbx,rax
    let n = run(b"\x48\xc7\xc0\xff\xff\xff\xff\x48\x01\xc3");
    assert_eq!(n[1].inst.immediate(1), u64::MAX);
}

#[test]
fn a_known_count_is_an_immediate_and_frees_the_flags_before_it() {
    // add eax,edx; mov ecx,35; shl ebx,cl; test ebx,ebx
    let n = run(b"\x01\xd0\xb9\x23\0\0\0\xd3\xe3\x85\xdb");
    assert_eq!(n[2].inst.code(), Code::Shl_rm32_imm8);
    assert_eq!((n[2].inst.len(), n[2].inst.immediate(1)), (2, 3));
    assert_eq!((n[0].live, n[2].live), (0, 0));
    // add eax,edx; mov ecx,35; sar rbx,cl
    let n = run(b"\x01\xd0\xb9\x23\0\0\0\x48\xd3\xfb");
    assert_eq!(n[2].inst.code(), Code::Sar_rm64_imm8);
    assert_eq!(n[2].inst.immediate(1), 35);
    // A count of zero keeps them, and so does a rotate for all but CF and OF.
    // add eax,edx; mov ecx,32; shl ebx,cl / mov ecx,1; rol ebx,cl
    let n = run(b"\x01\xd0\xb9\x20\0\0\0\xd3\xe3");
    assert_eq!(n[2].inst.op1_register(), R::CL);
    assert_ne!(n[0].live, 0);
    let n = run(b"\x01\xd0\xb9\x01\0\0\0\xd3\xc3");
    assert_eq!(n[2].inst.code(), Code::Rol_rm32_imm8);
    assert_ne!(n[0].live, 0);
    // add eax,edx; mov ecx,3; mov cl,dl; shl ebx,cl
    let n = run(b"\x01\xd0\xb9\x03\0\0\0\x88\xd1\xd3\xe3");
    assert_eq!(n[3].inst.op1_register(), R::CL);
}

#[test]
fn copies_respect_partial_writes_and_upper_halves() {
    // mov eax,ebx; mov rdx,rax; mov ecx,eax; mov bh,2; mov esi,eax
    let n = run(b"\x89\xd8\x48\x89\xc2\x89\xc1\xb7\x02\x89\xc6");
    assert_eq!(n[1].inst.op1_register(), R::RAX);
    assert_eq!(n[2].inst.op1_register(), R::EBX);
    assert_eq!(n[4].inst.op1_register(), R::EAX);
    // mov rax,rax; mov ecx,ecx
    let n = run(b"\x48\x89\xc0\x89\xc9");
    assert!(n[0].skip && !n[1].skip);
}

#[test]
fn fuses_only_still_available_64_bit_addresses() {
    // lea rax,[rbx+rcx*4+16]; mov edx,[rax-8]; inc ecx; mov edi,[rax]
    let n = run(b"\x48\x8d\x44\x8b\x10\x8b\x50\xf8\xff\xc1\x8b\x38");
    let i = &n[1].inst;
    assert_eq!(
        (
            i.memory_base(),
            i.memory_index(),
            i.memory_index_scale(),
            i.memory_displacement64()
        ),
        (R::RBX, R::RCX, 4, 8)
    );
    assert_eq!(n[3].inst.memory_base(), R::RAX);
    assert!(!n[0].skip && n[1].may_fault);
    // lea eax,[rbx+16]; mov edx,[rax]
    let n = run(b"\x8d\x43\x10\x8b\x10");
    assert_eq!(n[1].inst.memory_base(), R::RAX);
}

#[test]
fn repeated_stack_access_keeps_first_guard_and_all_distinct_writes() {
    // mov [rsp],rax; mov rcx,[rsp]; mov [rsp],rax; mov [rsp],rdx
    let n = run(b"\x48\x89\x04\x24\x48\x8b\x0c\x24\x48\x89\x04\x24\x48\x89\x14\x24");
    assert!(n[0].may_fault && !n[0].skip);
    assert_eq!(n[1].inst.op1_register(), R::RAX);
    assert!(!n[1].may_fault && n[2].skip && !n[3].skip);
    // mov eax,[rsp]; mov [rsp],eax — the page could be read-only
    let n = run(b"\x8b\x04\x24\x89\x04\x24");
    assert!(n.iter().all(|node| !node.skip && node.may_fault));
}

#[test]
fn intervening_writes_and_unknown_aliases_invalidate_the_stack_slot() {
    for middle in [
        &b"\xb4\x01"[..],    // mov ah,1
        b"\x48\xff\xc4",     // inc rsp
        b"\x89\x03",         // mov [rbx],eax
        b"\x89\x44\x24\x01", // mov [rsp+1],eax
        b"\x75\x03",         // jnz out
    ] {
        let bytes = [b"\x8b\x04\x24", middle, b"\x8b\x0c\x24"].concat();
        let n = run(&bytes);
        assert_eq!(n[2].inst.op1_kind(), Op::Memory);
    }
}

#[test]
fn preserves_state_before_faults_and_side_exits() {
    for middle in [&b"\x8b\x0b"[..], b"\x75\x02", b"\xf7\xf3"] {
        // add eax,1; load / jnz / div; xor eax,eax
        let n = run(&[b"\x83\xc0\x01", middle, b"\x31\xc0"].concat());
        assert!(!n[0].skip && n[0].live != 0);
    }
    // mov eax,edi; add eax,1; cmp ecx,edx; mov eax,esi; test ebx,ebx
    let n = run(b"\x89\xf8\x83\xc0\x01\x39\xd1\x89\xf0\x85\xdb");
    assert!(n[..3].iter().all(|n| n.skip));
    assert!(n[3..].iter().all(|n| !n.skip));
}

#[test]
fn keeps_the_zeroing_idiom_after_a_copy() {
    // mov eax,ebx; xor eax,eax; mov rcx,rax
    let n = run(b"\x89\xd8\x31\xc0\x48\x89\xc1");
    assert!(n[0].skip);
    assert_eq!(n[1].inst.op1_register(), R::EAX);
    assert_eq!(n[2].inst.immediate(1), 0);
}

fn pair(bytes: &[u8]) -> (Emit, Emit) {
    let mut region = build(
        0,
        |ip| Some(bytes.get(ip as usize..)?.to_vec()),
        |_, _| false,
    );
    let emit = |r: &Region| {
        let mut e = Emit::default();
        for n in &r.nodes {
            assert!(n.skip || e.select(&n.inst, n.live, n.taken));
            e.count += 1;
        }
        e.exit(ExitKind::Direct(r.end), None);
        e
    };
    let before = emit(&region);
    optimize(&mut region);
    let after = emit(&region);
    (before, after)
}

#[test]
fn folds_the_integer_seed_from_core() {
    // First unrolled pair from integers() in tools/bench/core.c. Keep flags
    // and both table stores, even though the entire seed is constant.
    let bytes = b"\xb8\x07\0\0\0\x31\xc9\x66\x90\
        \x89\xc2\xc1\xe2\x0d\x31\xc2\x89\xd0\xc1\xe8\x11\x31\xd0\x89\xc2\xc1\xe2\x05\x31\xc2\x89\x14\x8c\
        \x89\xd0\xc1\xe0\x0d\x31\xd0\x89\xc2\xc1\xea\x11\x31\xc2\x89\xd0\xc1\xe0\x05\x31\xd0\x89\x44\x8c\x04";
    let (before, after) = pair(bytes);
    assert!(after.words.len() < before.words.len());
    let run = |e: &Emit| {
        let code = flow::publish_once(e);
        let mut cpu = Cpu::default();
        let mut table = [0u32; 2];
        // RSP and RCX are zero. Each iteration writes exactly two dwords.
        let mut once = || unsafe { code.run(&mut cpu, table.as_mut_ptr().cast()) };
        assert_eq!(once(), bytes.len() as u64);
        let mut samples = [0; 7];
        for t in &mut samples {
            let start = std::time::Instant::now();
            for _ in 0..10_000 {
                std::hint::black_box(once());
            }
            *t = start.elapsed().as_nanos();
        }
        samples.sort_unstable();
        eprintln!(
            "core seed: {} ARM64 words, {:.2} ns per warm entry",
            e.words.len(),
            samples[3] as f64 / 10_000.0
        );
        assert_eq!(table, [0x1ce0e7, 0x1c099207]);
        (cpu.gpr, cpu.flags())
    };
    assert_eq!(run(&before), run(&after));
}

#[test]
fn native_stack_and_side_exit_match_the_original_path() {
    // mov [rsp],rax; mov rcx,[rsp]; mov [rsp],rax; test edi,edi; jne out;
    // mov eax,1; add eax,2; mov [rsp],rax
    let bytes = b"\x48\x89\x04\x24\x48\x8b\x0c\x24\x48\x89\x04\x24\x85\xff\x75\x10\xb8\x01\0\0\0\x83\xc0\x02\x48\x89\x04\x24";
    let (before, after) = pair(bytes);
    assert_eq!((before.sites.len(), after.sites.len()), (4, 2));
    for (site, original) in after.sites.iter().zip([before.sites[0], before.sites[3]]) {
        assert_eq!((site.ip, site.completed), (original.ip, original.completed));
    }

    let baseline = flow::publish_once(&before);
    let optimized = flow::publish_once(&after);
    for branch in [0, 1] {
        let run = |code: &flow::Published| {
            let mut cpu = Cpu::default();
            cpu.gpr[0] = u64::MAX;
            cpu.gpr[7] = branch;
            let mut stack = [0u64];
            // RSP remains zero and all accesses are to this single qword.
            let ip = unsafe { code.run(&mut cpu, stack.as_mut_ptr().cast()) };
            (ip, cpu.gpr, cpu.flags(), stack[0])
        };
        let result = run(&optimized);
        assert_eq!(result, run(&baseline));
        assert_eq!(result.0, if branch == 0 { 28 } else { 32 });
        assert_eq!(result.3, if branch == 0 { 3 } else { u64::MAX });
    }
}
