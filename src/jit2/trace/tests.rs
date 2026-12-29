use super::*;
use crate::jit2::{Cpu, compile, flow};

fn emit(bytes: &[u8], ip: u64) -> Emit {
    memory::with_bounds((0, 0), || {
        compile(
            ip,
            |p| Some(bytes.get(p as usize..)?.to_vec()),
            |p, t| t <= p,
        )
    })
    .unwrap()
}

#[test]
fn call_ret_preserve_budget_stack_and_all_results() {
    // call 9; add eax,7; ret; inc eax; ret
    let bytes = b"\xe8\x04\x00\x00\x00\x83\xc0\x07\xc3\xff\xc0\xc3";
    let e = emit(bytes, 0);
    assert_eq!(e.count, 5);
    let code = flow::publish_once(&e);
    for budget in 0..3 {
        for x in [0, 1, 0x7fff_ffff, u32::MAX] {
            let mut cpu = Cpu {
                remaining: budget,
                ..Default::default()
            };
            cpu.gpr[0] = u64::from(x);
            cpu.gpr[4] = 16;
            let mut stack = [0, 0, 0xabcd_u64];
            let ip = unsafe { code.run(&mut cpu, stack.as_mut_ptr().cast()) };
            let k = budget as usize;
            assert_eq!(ip, [9, 5, 0xabcd][k]);
            assert_eq!(cpu.gpr[0], u64::from(x.wrapping_add([0, 1, 8][k])));
            assert_eq!(cpu.gpr[4], [8, 16, 24][k]);
            assert_eq!(cpu.steps, [1, 3, 5][k]);
            assert_eq!(cpu.remaining, 0);
            assert_eq!(stack[1], 5);
        }
    }
}

#[test]
fn changed_return_bails_before_the_pop() {
    // call 6; ret; mov [rsp],rax; ret
    let bytes = b"\xe8\x01\0\0\0\xc3\x48\x89\x04\x24\xc3";
    let code = flow::publish_once(&emit(bytes, 0));
    let mut cpu = Cpu {
        remaining: 4,
        ..Default::default()
    };
    cpu.gpr[0] = 0xabcd;
    cpu.gpr[4] = 16;
    let mut stack = [0u64; 3];
    let ip = unsafe { code.run(&mut cpu, stack.as_mut_ptr().cast()) };
    assert_eq!((ip, cpu.gpr[4], cpu.steps, stack[1]), (10, 8, 2, 0xabcd));
}

#[test]
fn leaf_closes_loop_from_either_entry() {
    // dec ecx; jnz 5; ret; call 12; jmp 0; inc eax; ret
    let bytes = b"\xff\xc9\x75\x01\xc3\xe8\x02\0\0\0\xeb\xf4\xff\xc0\xc3";
    // A cold forward JNZ selects the RET. Feed the observed loop arm
    // back into the builder before checking each rotated loop entry.
    let mut profile = Profile::default();
    profile.record(0, &emit(bytes, 0));
    for _ in 0..32 {
        assert!(!profile.enter(0));
        profile.leave(5, true);
    }
    assert!(profile.enter(0));
    let hint = profile.snapshot(0);
    for start in [0, 5, 10] {
        let e = memory::with_bounds((0, 0), || {
            specialize(hint.hot(), || {
                compile(
                    start,
                    |p| Some(bytes.get(p as usize..)?.to_vec()),
                    |p, t| hint.taken(p, t),
                )
            })
        })
        .unwrap();
        assert_eq!(e.exits.last().unwrap().kind, ExitKind::Direct(start));
        assert_eq!(e.count, 6);
    }
}

#[test]
fn a_recursive_base_case_does_not_split_an_unbounded_self_call() {
    // push rbx; sub rsp,32; test ecx,ecx; je done
    // mov eax,[r8+8]; add eax,edx; dec ecx; mov ebx,edx; mov edx,eax; call 0
    // done: add rsp,32; pop rbx; ret
    let bytes = [
        0x53, 0x48, 0x83, 0xec, 32, 0x85, 0xc9, 0x74, 17, 0x41, 0x8b, 0x40, 8, 0x01, 0xd0, 0xff,
        0xc9, 0x89, 0xd3, 0x89, 0xc2, 0xe8, 0xe6, 0xff, 0xff, 0xff, 0x48, 0x83, 0xc4, 32, 0x5b,
        0xc3,
    ];
    for unbounded in [true, false] {
        let e = crate::jit2::with_unbounded(unbounded, || emit(&bytes, 0));
        assert_eq!(
            e.exits.last().unwrap().kind,
            ExitKind::Call {
                target: Some(0),
                ret: 26
            }
        );
        let mut profile = Profile::default();
        profile.record(0, &e);
        for _ in 0..32 {
            assert!(!profile.enter(0));
            profile.leave(26, true);
        }
        assert_eq!(profile.enter(0), !unbounded);
        assert_eq!(profile.snapshot(0).taken(7, 26), !unbounded);
    }
}

#[test]
fn only_a_dominant_observed_exit_changes_layout_once() {
    let mut profile = Profile::default();
    let e = emit(b"\x75\x03\x90\x90\xc3\xc3", 0);
    profile.record(0, &e);
    for _ in 0..32 {
        assert!(!profile.enter(0));
        profile.leave(5, true);
    }
    assert!(profile.enter(0));
    let hint = profile.snapshot(0);
    assert!(hint.hot() && hint.taken(0, 5));
    assert!(!hint.taken(1, 5));
    assert!(!profile.enter(0));
}

#[test]
fn an_exit_is_sampled_whatever_branch_takes_it() {
    use crate::jit2::flags::demand::PRUNE;
    // test eax,eax; je 7; xor ecx,ecx; ret; xor ecx,ecx; ret
    let bytes = b"\x85\xc0\x74\x03\x31\xc9\xc3\x31\xc9\xc3";
    for prune in [false, true] {
        PRUNE.set(prune);
        let e = crate::tso::with_mode(1, || emit(bytes, 0));
        PRUNE.set(false);
        // Only an exit with flags to build goes behind the terminal one.
        assert_eq!(e.tail == 0, prune);
        assert!(e.words.iter().any(|w| w & 0xff00001f == 0x34000008));
        let mut profile = Profile::default();
        profile.record(0, &e);
        for _ in 0..32 {
            assert!(!profile.enter(0));
            profile.leave(7, true);
        }
        assert!(profile.enter(0));
        assert!(profile.snapshot(0).taken(2, 7));
    }
}

#[test]
fn loop_hoists_input_only_past_disjoint_output_and_return_slot() {
    // mov rdx,rsi; call 13; dec ecx; jnz 0; ret
    // xorps xmm0,[rdx]; movups [rdi],xmm0; xorps xmm0,[rdx]; ret
    let bytes =
        b"\x48\x89\xf2\xe8\x05\0\0\0\xff\xc9\x75\xf4\xc3\x0f\x57\x02\x0f\x11\x07\x0f\x57\x02\xc3";
    let e = memory::with_bounds((0, 1), || {
        compile(
            0,
            |p| Some(bytes.get(p as usize..)?.to_vec()),
            |p, t| t <= p,
        )
    })
    .unwrap();
    assert!(e.stable_stack > 0);
    assert_eq!(
        e.sites.iter().filter(|s| s.word < e.stable_stack).count(),
        1
    );
    let code = flow::publish_once(&e);
    let plain = flow::publish_once(&emit(bytes, 0));
    for (input, out, sp) in [(32, 64, 128), (32, 48, 128), (32, 47, 128), (32, 64, 48)] {
        let mut a = Cpu {
            remaining: 10,
            ..Default::default()
        };
        a.gpr[1] = 2;
        a.gpr[4] = sp;
        a.gpr[6] = input;
        a.gpr[7] = out;
        a.ymm[0] = [125, 456, 789, 123];
        let mut b = a.clone();
        let mut data = [0xadu8; 256];
        let mut other = data;
        let ip = unsafe { code.run(&mut a, data.as_mut_ptr()) };
        assert_eq!(ip, 0);
        if out < 48 || sp <= 48 {
            assert_eq!(a, b);
        } else {
            assert_eq!(unsafe { plain.run(&mut b, other.as_mut_ptr()) }, ip);
            assert_eq!(a, b);
            assert_eq!(a.gpr[1], 1);
        }
        assert_eq!(data, other);
    }
}

#[test]
fn promoted_trace_inlines_repeated_leaf_and_removes_redundant_copies() {
    // call 11; call 11; ret; movaps xmm1,xmm0; inc eax; ret
    let bytes = b"\xe8\x06\0\0\0\xe8\x01\0\0\0\xc3\x0f\x28\xc8\xff\xc0\xc3";
    let cold = emit(bytes, 0);
    assert!(matches!(
        cold.exits.last().unwrap().kind,
        ExitKind::Call { .. }
    ));
    let hot = specialize(true, || emit(bytes, 0));
    assert_eq!(hot.count, 9);
    assert_eq!(hot.words.iter().filter(|&&w| w == 0x4eb01e11).count(), 1);
    let code = flow::publish_once(&hot);
    let mut cpu = Cpu {
        remaining: 9,
        ..Default::default()
    };
    cpu.gpr[4] = 16;
    cpu.ymm[0] = [123, 456, 7, 8];
    let mut stack = [0, 0, 77u64];
    assert_eq!(unsafe { code.run(&mut cpu, stack.as_mut_ptr().cast()) }, 77);
    assert_eq!(cpu.ymm[1][..2], [123, 456]);
    assert_eq!(cpu.gpr[0], 2);
    assert_eq!(cpu.steps, 9);
}

#[test]
fn private_leaf_forwards_return_only_when_rsp_cannot_be_observed() {
    let bytes = b"\xe8\x04\0\0\0\x83\xc0\x07\xc3\xff\xc0\xc3";
    let build = |bytes: &[u8], private, unlimited| {
        super::super::with_unbounded(unlimited, || {
            memory::with_bounds((0, u64::from(private)), || {
                compile(0, |p| Some(bytes.get(p as usize..)?.to_vec()), |_, _| false)
            })
        })
        .unwrap()
    };
    for (private, unlimited) in [(false, true), (true, false), (true, true)] {
        let e = build(bytes, private, unlimited);
        assert_eq!(e.sites.len(), if private && unlimited { 2 } else { 3 });
        let code = flow::publish_once(&e);
        let mut cpu = Cpu {
            remaining: 2,
            ..Default::default()
        };
        cpu.gpr[4] = 16;
        let mut stack = [0, 0, 77u64];
        assert_eq!(unsafe { code.run(&mut cpu, stack.as_mut_ptr().cast()) }, 77);
        assert_eq!((cpu.gpr[0], cpu.gpr[4], stack[1]), (8, 24, 5));
    }
    // call 6; ret; mov rax,rsp; ret
    let e = build(b"\xe8\x01\0\0\0\xc3\x48\x89\xe0\xc3", true, true);
    assert_eq!(e.sites.len(), 3);
    let code = flow::publish_once(&e);
    let mut cpu = Cpu::default();
    cpu.gpr[4] = 16;
    let mut stack = [0, 0, 77u64];
    assert_eq!(unsafe { code.run(&mut cpu, stack.as_mut_ptr().cast()) }, 77);
    assert_eq!(cpu.gpr[0], 8);
}
