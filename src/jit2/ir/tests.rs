use super::*;
use iced_x86::RflagsBits as F;

const STATUS: u32 = F::OF | F::SF | F::ZF | F::AF | F::CF | F::PF;

fn trace(bytes: &[u8]) -> Vec<Node> {
    build(
        0,
        |ip| Some(bytes.get(ip as usize..)?.to_vec()),
        |_, _| false,
    )
    .nodes
}

fn value(slot: Slot, version: u16) -> Value {
    Value { slot, version }
}

#[test]
fn follows_profile_and_stops_on_repeated_ip() {
    // jnz 5; nop; jmp 7; jmp 2; jmp 0
    let bytes = b"\x75\x03\x90\xeb\x02\xeb\xfb\xeb\xf7";
    for taken in [false, true] {
        let region = build(
            0,
            |ip| Some(bytes[ip as usize..].to_vec()),
            |ip, target| {
                assert_eq!((ip, target), (0, 5));
                taken
            },
        );
        assert_eq!(region.nodes[0].taken, taken);
        assert_eq!(
            region
                .nodes
                .iter()
                .map(|node| node.inst.ip())
                .collect::<Vec<_>>(),
            if taken {
                vec![0, 5, 2, 3, 7]
            } else {
                vec![0, 2, 3, 7]
            }
        );
        assert_eq!(region.end, 0);
    }
}

#[test]
fn terminal_transfers_are_last() {
    for bytes in [
        &b"\xe8\0\0\0\0\x90"[..], // call next
        b"\xff\xd0\x90",          // call rax
        b"\xff\xe0\x90",          // jmp rax
        b"\xc3\x90",              // ret
        b"\xe2\xfe\x90",          // loop
    ] {
        let nodes = trace(bytes);
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].inst.len(), bytes.len() - 1);
    }
}

#[test]
fn a_call_through_a_register_with_an_address_has_a_target() {
    let last = |bytes: &[u8]| trace(bytes).pop().unwrap().inst;
    let known = |bytes: &[u8]| {
        let i = last(bytes);
        assert_eq!(i.next_ip(), bytes.len() as u64);
        assert_eq!(i.flow_control(), FlowControl::Call);
        i.near_branch_target()
    };
    // mov eax,-2; call rax
    assert_eq!(known(b"\xb8\xfe\xff\xff\xff\xff\xd0"), 0xffff_fffe);
    // mov r9,imm64; test r9,r9; call r9
    let far = b"\x49\xb9\x01\x23\x45\x67\x89\xab\0\0\x4d\x85\xc9\x41\xff\xd1";
    assert_eq!(known(far), 0xab89_6745_2301);
    // lea rdx,[rip+9]; call rdx
    assert_eq!(known(b"\x48\x8d\x15\x09\0\0\0\xff\xd2"), 16);
    for bytes in [
        &b"\x48\xc7\xc0\xff\xff\xff\xff\xff\xd0"[..], // mov rax,-1 (an import)
        b"\xb8\0\x20\0\0\x8b\x03\xff\xd0",            // mov eax,0x2000; mov eax,[rbx]
        b"\xb8\0\x20\0\0\xb0\x01\xff\xd0",            // mov eax,0x2000; mov al,1
        b"\xb8\0\x20\0\0\xff\xd1",                    // mov eax,0x2000; call rcx
        b"\x8d\x05\x09\0\0\0\xff\xd0",                // lea eax,[rip+9]
    ] {
        assert_eq!(last(bytes).flow_control(), FlowControl::IndirectCall);
    }
}

#[test]
fn missing_invalid_and_budget_leave_next_ip() {
    let missing = build(42, |_| None::<Vec<u8>>, |_, _| unreachable!());
    assert!(missing.nodes.is_empty());
    assert_eq!(missing.end, 42);
    let truncated = build(7, |_| Some(vec![0x0f]), |_, _| unreachable!());
    assert!(truncated.nodes.is_empty());
    assert_eq!(truncated.end, 7);
    let long = build(100, |_| Some(vec![0x90]), |_, _| unreachable!());
    assert_eq!(long.nodes.len(), MAX_NODES);
    assert_eq!(long.end, 100 + MAX_NODES as u64);
}

#[test]
fn retries_an_instruction_split_across_fetch_windows() {
    let bytes = b"\x90\x48\x89\xd8\xc3";
    let r = build(
        0,
        |ip| {
            let tail = bytes.get(ip as usize..)?;
            Some(tail[..tail.len().min(3)].to_vec())
        },
        |_, _| unreachable!(),
    );
    assert_eq!(r.nodes.len(), 3);
    assert_eq!(r.nodes[1].inst.ip(), 1);
    assert_eq!(r.end, 5);
}

#[test]
fn merges_partial_registers_and_zero_extends_dword_writes() {
    // mov eax,ebx; mov ah,1; mov ax,cx; mov eax,edx; add rax,rax
    let n = trace(b"\x89\xd8\xb4\x01\x66\x89\xc8\x89\xd0\x48\x01\xc0");
    let rax = Slot::Gpr(0);
    assert_eq!(&n[0].uses[..], &[value(Slot::Gpr(3), 0)]);
    assert_eq!(&n[1].uses[..], &[value(rax, 1)]);
    assert!(n[2].uses.contains(&value(rax, 2)));
    assert_eq!(&n[3].uses[..], &[value(Slot::Gpr(2), 0)]);
    assert_eq!(&n[4].uses[..], &[value(rax, 4)]);
    assert!(n[4].defs.contains(&value(rax, 5)));
    assert!(n.iter().all(|node| !node.skip));
}

#[test]
fn tracks_xmm_and_memory_through_load_modify_store_and_push() {
    // movups xmm0,[rax]; addps xmm0,xmm1; movups [rax],xmm0; push rax; pop rcx
    let n = trace(b"\x0f\x10\x00\x0f\x58\xc1\x0f\x11\x00\x50\x59");
    let xmm = Slot::Xmm(0);
    assert_eq!(&n[0].defs[..], &[value(xmm, 1)]);
    assert!(n[1].uses.contains(&value(xmm, 1)));
    assert!(n[1].uses.contains(&value(Slot::Xmm(1), 0)));
    assert!(n[2].uses.contains(&value(xmm, 2)));
    assert!(n[2].uses.contains(&value(Slot::Mem, 0)));
    assert!(n[3].uses.contains(&value(Slot::Mem, 3)));
    assert!(n[4].uses.contains(&value(Slot::Mem, 4)));
    assert!(n[4].uses.contains(&value(Slot::Gpr(4), 4)));
}

#[test]
fn flags_have_independent_versions_and_live_ranges() {
    // cmp eax,ebx; inc edx; setbe cl; xor eax,eax
    let n = trace(b"\x39\xd8\xff\xc2\x0f\x96\xc1\x31\xc0");
    assert_eq!(n[0].live, F::CF);
    assert_eq!(n[1].live, F::ZF);
    assert!(
        n[2].uses
            .contains(&value(Slot::Flag(F::CF.trailing_zeros() as u8), 1))
    );
    assert!(
        n[2].uses
            .contains(&value(Slot::Flag(F::ZF.trailing_zeros() as u8), 2))
    );
    assert_eq!(n[3].live, STATUS);
    assert_eq!(n[0].fusion, None);
}

#[test]
fn fused_consumers_keep_their_required_flags() {
    // cmp + jnz (side exit), test + setp, cmp + cmovl, then xor
    let mut n = trace(b"\x39\xd8\x75\x08\x85\xc9\x0f\x9a\xc2\x39\xda\x0f\x4c\xd8\x31\xc0");
    assert_eq!((n[0].fusion, n[0].live), (Some(Fusion::Jcc), STATUS));
    assert_eq!((n[2].fusion, n[2].live), (Some(Fusion::Setcc), F::PF));
    assert_eq!(
        (n[4].fusion, n[4].live),
        (Some(Fusion::Cmov), F::SF | F::OF)
    );
    analyze(&mut n[..5]);
    assert_eq!((n[4].fusion, n[4].live), (None, STATUS));
}

#[test]
fn every_condition_uses_the_right_subset_of_cmp_and_test() {
    let masks = [
        F::OF,
        F::CF,
        F::ZF,
        F::CF | F::ZF,
        F::SF,
        F::PF,
        F::SF | F::OF,
        F::ZF | F::SF | F::OF,
    ];
    for op in [0x39, 0x85] {
        for cc in 0..16 {
            for (base, kind) in [(0x40, Fusion::Cmov), (0x90, Fusion::Setcc)] {
                let n = trace(&[op, 0xd8, 0x0f, base + cc, 0xc2, 0x31, 0xc0]);
                assert_eq!(n[0].fusion, Some(kind));
                assert_eq!(n[0].live, masks[cc as usize / 2]);
            }
            let n = trace(&[op, 0xd8, 0x70 + cc, 0x02, 0x31, 0xc0]);
            assert_eq!(n[0].fusion, Some(Fusion::Jcc));
            assert_eq!(n[0].live, STATUS);
        }
    }
}

#[test]
fn precise_faults_preserve_input_even_when_faulting_op_overwrites_flags() {
    for bytes in [
        &b"\x8b\x03"[..], // mov eax,[rbx]
        b"\x01\x03",      // add [rbx],eax
        b"\x0f\x44\x03",  // cmovz eax,[rbx]
        b"\x50",          // push rax
        b"\xf7\xf1",      // div ecx
    ] {
        let n = trace(&[b"\x39\xd8", bytes, b"\x31\xc0"].concat());
        assert!(n[1].may_fault);
        assert_eq!(n[0].live, STATUS);
        assert_eq!(n[1].live, 0);
    }
    let n = trace(b"\x39\xd8\x8d\x03\x31\xc0"); // lea does not fault
    assert!(!n[1].may_fault);
    assert_eq!(n[0].live, 0);
}

#[test]
fn zero_shift_counts_preserve_old_flags() {
    // cmp eax,ebx; shl eax,cl; sete dl; xor eax,eax
    let n = trace(b"\x39\xd8\xd3\xe0\x0f\x94\xc2\x31\xc0");
    assert_eq!(n[0].live, F::ZF);
    assert_eq!(n[1].live, F::ZF);
    assert!(
        n[1].uses
            .contains(&value(Slot::Flag(F::ZF.trailing_zeros() as u8), 1))
    );
    let n = trace(b"\x39\xd8\xc1\xe0\x20"); // shl eax,32
    assert_eq!(n[0].live, STATUS);
    assert_eq!(n[1].live, 0);
}

#[test]
#[ignore = "ARM64 region construction timing"]
fn build_64() {
    // mov eax,[rbx]; add eax,edx; cmp eax,ecx; setne dl; test eax,eax;
    // cmovz edx,eax; mov [rbx],eax; jnz out
    let bytes =
        b"\x8b\x03\x01\xd0\x39\xc8\x0f\x95\xc2\x85\xc0\x0f\x44\xd0\x89\x03\x75\x7f".repeat(8);
    let run = || {
        build(
            0,
            |ip| {
                let tail = bytes.get(ip as usize..)?;
                Some(tail[..tail.len().min(15)].to_vec())
            },
            |_, _| false,
        )
    };
    let r = run();
    assert_eq!((r.nodes.len(), r.end), (64, bytes.len() as u64));
    for block in r.nodes.as_chunks::<8>().0 {
        assert_eq!(
            (block[1].live, block[2].live, block[4].live),
            (0, F::ZF, STATUS)
        );
        assert_eq!(block[2].fusion, Some(Fusion::Setcc));
        assert_eq!(block[4].fusion, Some(Fusion::Cmov));
    }
    let start = std::time::Instant::now();
    for _ in 0..10_000 {
        std::hint::black_box(run());
    }
    println!("build_64 ns/region={}", start.elapsed().as_nanos() / 10_000);
}

// cargo test --locked --profile iterate --lib region_cost -- --ignored --nocapture
// BLACK_BENCH_PE optionally selects a local x64 PE with an exception directory.
// Measure compilation only. Input bytes are the decoded path before selection,
// excluding speculative arms, inlining and validation lookahead.
#[test]
#[ignore]
fn region_cost() {
    use crate::jit2::{compiler, memory, trace::Prediction};
    use crate::pe::Image;
    use std::{
        hash::{DefaultHasher, Hash, Hasher},
        hint::black_box,
        time::Instant,
    };

    let (image, starts) = if let Some(path) = std::env::var_os("BLACK_BENCH_PE") {
        let file = std::fs::read(path).unwrap();
        let image = Image::parse(&file).unwrap();
        let u32_at = |b: &[u8]| u32::from_le_bytes(b[..4].try_into().unwrap()) as usize;
        let dir = u32_at(&file[60..]) + 24 + 112 + 3 * 8;
        let rva = u32_at(&file[dir..]);
        let len = u32_at(&file[dir + 4..]);
        let starts: Vec<_> = image.mem[rva..rva + len]
            .as_chunks::<12>()
            .0
            .iter()
            .step_by((len / 12).div_ceil(2048).max(1))
            .map(|row| image.base + u32_at(row) as u64)
            .filter(|&ip| image.code(ip).is_ok())
            .collect();
        assert!(!starts.is_empty());
        (image, starts)
    } else {
        // mov rax,[rdi]; add rbx,rax; xor rdx,rbx; test rdx,rdx; cmovz rdx,rax
        let mut bytes =
            b"\x48\x8b\x07\x48\x01\xc3\x48\x31\xda\x48\x85\xd2\x48\x0f\x44\xd0".repeat(8);
        bytes.push(0xc3);
        let image = Image::parse(&crate::tests::pe(&bytes)).unwrap();
        let ip = image.entry;
        (image, vec![ip; 1024])
    };
    memory::with_image(&image, || {
        let predict = Prediction::default();
        let fetch = |p| image.code(p).ok();
        let decode = |ip| build(ip, fetch, |p, t| predict.taken(p, t));
        let compile = |ip| compiler::translate(ip, predict, fetch);
        let mut hash = DefaultHasher::new();
        let mut bytes = 0;
        let mut emitted = 0;
        for &ip in &starts {
            bytes += decode(ip).nodes.iter().map(|n| n.inst.len()).sum::<usize>();
            if let Some(e) = compile(ip).emit {
                emitted += 1;
                ip.hash(&mut hash);
                e.words.hash(&mut hash);
            }
        }
        assert!(bytes > 0 && emitted > 0);
        println!(
            "blocks={} bytes={bytes} emitted={emitted} arm_hash={:016x}",
            starts.len(),
            hash.finish()
        );
        let measure = |name: &str, run: &mut dyn FnMut(u64)| {
            let mut times = [0; 9];
            for t in &mut times {
                let start = Instant::now();
                for &ip in &starts {
                    run(ip);
                }
                *t = start.elapsed().as_nanos();
            }
            times.sort_unstable();
            let ns = times[4] as f64;
            println!(
                "{name} median ns/block={:.1} ns/byte={:.2}",
                ns / starts.len() as f64,
                ns / bytes as f64
            );
        };
        measure("ir", &mut |ip| {
            black_box(decode(ip));
        });
        measure("compile", &mut |ip| {
            black_box(compile(ip));
        });
    });
}

#[test]
fn preserves_dependencies_when_an_instruction_overflows_inline_storage() {
    let mut list = Values::<4>::new();
    let expected: Vec<_> = (0..16).map(|r| value(Slot::Gpr(r), r as u16)).collect();
    for (index, &v) in expected.iter().enumerate() {
        list.push(v);
        assert_eq!(&list[..], &expected[..=index]);
    }
}
