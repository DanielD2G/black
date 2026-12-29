use super::*;
use crate::jit2::{compile, flow, ir};
use std::sync::atomic::Ordering;

const IP: u64 = 0x1000;

fn fetch(bytes: &[u8], ip: u64) -> Option<Vec<u8>> {
    let bytes = bytes.get(ip.checked_sub(IP)? as usize..)?;
    (!bytes.is_empty()).then(|| bytes.to_vec())
}

// Same path, with every flag write materialized and no pair selection.
fn eager(bytes: &[u8], taken: bool) -> Emit {
    let path = ir::build(IP, |p| fetch(bytes, p), |_, _| taken);
    let mut e = Emit::default();
    for n in &path.nodes {
        let i = &n.inst;
        assert!(e.select(i, i.rflags_modified(), n.taken));
        if i.flow_control() == Flow::Next {
            e.steps(1);
        }
        if memory::in_vm() && i.is_jcc_short_or_near() && e.count + 1 < path.nodes.len() {
            e.emit(0xb500005e);
            e.exit(ExitKind::Direct(path.nodes[e.count + 1].inst.ip()), None);
            e.add_const(30, 30, -1, true);
        }
        e.count += 1;
    }
    e.exit(ExitKind::Direct(path.end), None);
    e
}

#[test]
fn branch_recipes_match_eager_on_both_arms_and_at_budget_zero() {
    let image = crate::pe::Image::parse(&crate::tests::pe(&[0xc3])).unwrap();
    let extra: &[&[u8]] = &[
        b"\x48\xff\xc0\x74\x02\x31\xc9\x85\xc0",
        b"\xf6\xc4\x80\x74\x02\x01\xd0\x31\xdb",
        b"\x48\x85\xc0\x75\x02\x01\xcb\x85\xc9",
        b"\x83\xf8\x00\x75\x02\x31\xda\x01\xc8",
        b"\x80\xfc\xf1\x74\x02\x01\xca\x01\xc8",
        b"\x8d\x50\x01\x83\xc2\x03\x0f\x92\xc0",
        b"\x48\x8d\x51\xf0\x48\xff\xc2\x85\xc0",
    ];
    for bytes in CASES.iter().chain(extra) {
        for taken in [true, false] {
            let (reference, fast) = memory::with_image(&image, || {
                (
                    flow::publish_once(&eager(bytes, taken)),
                    flow::publish_once(&compile(IP, |p| fetch(bytes, p), |_, _| taken).unwrap()),
                )
            });
            for a in [
                0,
                1,
                15,
                16,
                128,
                0x8080,
                0xf101,
                0x7fff_ffff,
                0xffff_ffff,
                u64::MAX,
            ] {
                for budget in [0, 1, 2] {
                    for f in [0, 0x8d5] {
                        let mut x = Cpu::default();
                        x.set_flags(f);
                        x.gpr[..4].copy_from_slice(&[a, 1, 0x1234_ffff_ffff, 0x8888_8888]);
                        x.remaining = budget;
                        let mut y = x.clone();
                        let p = unsafe { reference.run(&mut x, std::ptr::null_mut()) };
                        let q = unsafe { fast.run(&mut y, std::ptr::null_mut()) };
                        assert_eq!(
                            (p, x.gpr, x.remaining, x.steps, x.flags()),
                            (q, y.gpr, y.remaining, y.steps, y.flags()),
                            "{bytes:02x?} taken={taken} a={a:x} budget={budget}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn register_diamond_spends_selected_slots_and_keeps_interrupt_exit() {
    // The loop head kills all flags before the next branch. The selected
    // arm has one split, either alternate has two.
    let bytes=b"\x0f\xb6\xd0\x31\x0c\x94\x8b\x0c\x94\xf6\xc1\x01\x75\x0d\xf6\xc1\x02\x75\x04\x01\xd8\xeb\xe9\x29\xd8\xeb\xe5\x31\xd8\xeb\xe1";
    let mut image = crate::pe::Image::parse(&crate::tests::pe(&[0xc3])).unwrap();
    let e = memory::with_image(&image, || {
        compile(IP, |p| fetch(bytes, p), |_, _| true).unwrap()
    });
    assert!(
        e.words.iter().any(|w| w & 0xffe00c00 == 0x1a800000),
        "{:x?}",
        e.words
    );
    let code = flow::publish_once(&e);
    let sp = image.readonly_end + 64;
    for initial in 0..4 {
        for irq in [0, 1] {
            let mut c = Cpu::default();
            c.gpr[1] = initial;
            c.gpr[3] = 5;
            c.gpr[4] = sp;
            c.remaining = 4;
            c.interrupt.store(irq, Ordering::Relaxed);
            for index in 0..128 {
                image.put64(sp + 8 * index, 0).unwrap();
            }
            let ip = memory::run(&mut image, &mut c, |b, c| unsafe { code.run(c, b) }).unwrap();
            let fast = irq == 0;
            let odd = initial & 1 != 0;
            let expected = if odd { IP } else { IP + 14 };
            assert_eq!(ip, expected);
            let rem = 4 - if fast { if odd { 2 } else { 3 } } else { 0 } - u64::from(odd);
            assert_eq!(c.remaining, rem);
            let once = match initial {
                0 => 5,
                2 => u32::MAX as u64 - 4,
                _ => 5,
            };
            assert_eq!(
                c.gpr[0],
                if odd && fast {
                    0
                } else if odd || fast {
                    once
                } else {
                    0
                }
            );
            assert_eq!(
                c.steps,
                if fast {
                    14
                } else if odd {
                    7
                } else {
                    5
                }
            );
        }
    }
}

#[test]
fn known_indirect_successor_discards_flags_only_after_budget_check() {
    // mov edx,0x100a; add eax,ecx; jmp rdx; int3; xor ebx,ebx
    let bytes = b"\xba\x0a\x10\x00\x00\x01\xc8\xff\xe2\xcc\x31\xdb";
    let image = crate::pe::Image::parse(&crate::tests::pe(&[0xc3])).unwrap();
    let e = memory::with_image(&image, || {
        compile(IP, |p| fetch(bytes, p), |_, _| false).unwrap()
    });
    assert_eq!(e.count, 4);
    let code = flow::publish_once(&e);
    for budget in [0, 1, 2] {
        let mut c = Cpu::default();
        c.gpr[0] = u32::MAX as u64;
        c.gpr[1] = 1;
        c.gpr[3] = 9;
        c.remaining = budget;
        let ip = unsafe { code.run(&mut c, std::ptr::null_mut()) };
        assert_eq!(ip, IP + if budget == 0 { 10 } else { 12 });
        assert_eq!(c.gpr[0], 0);
        assert_eq!(c.gpr[3], if budget == 0 { 9 } else { 0 });
        assert_eq!(c.flags() & 0x8d5, if budget == 0 { 0x55 } else { 0x44 });
        assert_eq!(c.steps, if budget == 0 { 3 } else { 4 });
        assert_eq!(c.remaining, budget.saturating_sub(1));
    }
}

#[test]
fn reserved_slot_equality_exit_recovers_zero_result_and_inverted_carry() {
    for bytes in [
        b"\x83\xf8\x01\x74\x02\x31\xc9".as_slice(),
        b"\x39\xc8\x74\x02\x31\xc9",
        b"\xa8\x40\x74\x02\x31\xc9",
        b"\x85\xd2\x74\x02\x31\xc9",
        b"\xf6\xc0\xf0\x74\x02\x31\xc9",
    ] {
        let path = ir::build(IP, |p| fetch(bytes, p), |_, _| false);
        let mut e = Emit::default();
        branch(&mut e, path.nodes[0].inst, &path.nodes[1..], true, false);
        e.exit(ExitKind::Direct(0), None);
        let code = flow::publish_once(&e);
        let mut c = Cpu::default();
        c.set_flags(0x8d1);
        c.gpr[0] = 1;
        c.gpr[1] = 1;
        c.gpr[2] = 1 << 40;
        let ip = unsafe { code.run(&mut c, std::ptr::null_mut()) };
        assert_eq!(ip, IP + bytes.len() as u64);
        assert_eq!(c.flags() & 0x8d5, 0x44, "{bytes:02x?}");
    }
}

#[test]
fn diamond_with_prior_debit_and_invariant_product_replays_short_slices() {
    // Two probed stack accesses, CMP/JE, MOV, then a two-level register
    // diamond. The multiply is only used on the second taken arm.
    let bytes = b"\x0f\xb6\xd0\x31\x0c\x94\x8b\x0c\x94\x83\xff\x01\x74\x1c\x89\xce\xf6\xc1\x01\x75\x11\xf6\xc1\x02\x75\x04\x01\xd8\xeb\xe2\x69\xc3\xb1\x79\x37\x9e\xeb\xda\x31\xd8\xeb\xd6";
    let mut image = crate::pe::Image::parse(&crate::tests::pe(&[0xc3])).unwrap();
    let e = memory::with_image(&image, || {
        compile(IP, |p| fetch(bytes, p), |p, _| p == IP + 19).unwrap()
    });
    assert!(e.words.contains(&0xf10013dd)); // subs x29,x30,#4
    let code = flow::publish_once(&e);
    let sp = image.readonly_end + 128;
    for value in 0..=2 {
        for budget in 0..=5 {
            for irq in [0, 1] {
                let mut c = Cpu::default();
                c.gpr[1] = value;
                c.gpr[3] = 5;
                c.gpr[4] = sp;
                c.remaining = budget;
                c.interrupt.store(irq, Ordering::Relaxed);
                for index in 0..128 {
                    image.put64(sp + index * 8, 0).unwrap();
                }
                let ip = memory::run(&mut image, &mut c, |b, c| unsafe { code.run(c, b) }).unwrap();
                let fast = budget > 4 && irq == 0;
                let odd = value == 1;
                let target = match (budget, odd) {
                    (0, _) => 14,
                    (1, true) => 38,
                    (_, true) => 0,
                    _ => 21,
                };
                assert_eq!(ip, IP + target);
                let product = u64::from(5u32.wrapping_mul(0x9e3779b1));
                let a = match (fast, value) {
                    (true, 0) => 5,
                    (true, 2) => product,
                    (false, 1) if budget >= 2 => 5,
                    _ => 0,
                };
                assert_eq!(c.gpr[0], a, "value={value} budget={budget} irq={irq}");
                let spent = if fast {
                    5
                } else if odd {
                    2
                } else {
                    1
                };
                assert_eq!(c.remaining, budget.saturating_sub(spent));
                if budget == 0 {
                    assert_eq!(c.flags() & 0x8d5, 0x95);
                } else if !odd {
                    assert_eq!(c.flags() & 0x8d5, 0x44);
                }
            }
        }
    }
}

const ROTATE_LOOP: &[u8] = b"\x89\xcb\x83\xe3\x03\x8b\x34\x9c\x89\xd3\xc1\xc3\x05\x0f\xbf\x14\x24\x31\xda\xff\xc1\x39\xc1\x72\xe7";

#[test]
fn local_compare_recovers_flags_and_rotated_copy_at_both_exits() {
    // mov ebx,ecx; and ebx,3; mov esi,[rsp+rbx*4]; mov ebx,edx;
    // rol ebx,5; movsx edx,word [rsp]; xor edx,ebx; inc ecx; cmp ecx,eax; jb head
    let bytes = ROTATE_LOOP;
    let mut image = crate::pe::Image::parse(&crate::tests::pe(&[0xc3])).unwrap();
    let make = || compile(IP, |p| fetch(bytes, p), |_, _| true).unwrap();
    let (reference, fast) = memory::with_image(&image, || {
        (
            flow::publish_once(&eager(bytes, true)),
            crate::jit2::with_unbounded(true, make),
        )
    });
    assert!(fast.unbounded);
    assert!(
        fast.words.iter().any(|w| w & 0xffe00000 == 0x4ac00000),
        "{:x?}",
        fast.words
    );
    assert!(!fast.words.iter().any(|w| w & 0xffe00000 == 0x13800000));
    let poll = 0xb9400390 | (std::mem::offset_of!(Cpu, interrupt) as u32 / 4) << 10;
    assert_eq!(
        fast.words
            .windows(2)
            .filter(|w| w[0] == poll && w[1] & 0xff00001f == 0x35000010)
            .count(),
        1
    );
    let code = flow::publish_once(&fast);
    let sp = image.readonly_end + 64;
    for seed in [0, 1, 0x8000, 0x1234_ffff, u64::MAX] {
        image.put64(sp, seed).unwrap();
        image.put64(sp + 8, !seed).unwrap();
        for count in [1, 2, 15, 16, 17, 129] {
            for irq in [0, 1] {
                let mut a = Cpu::default();
                a.gpr[..5].copy_from_slice(&[count, 0, !seed, seed, sp]);
                a.set_flags(0x8d5);
                a.interrupt.store(irq, Ordering::Relaxed);
                let mut b = a.clone();
                let next = memory::run(&mut image, &mut a, |base, cpu| {
                    for _ in 0..count {
                        let ip = unsafe { reference.run(cpu, base) };
                        if ip != IP || irq != 0 {
                            return ip;
                        }
                    }
                    panic!("reference loop did not terminate");
                })
                .unwrap();
                let actual = memory::run(&mut image, &mut b, |base, cpu| unsafe {
                    code.run(cpu, base)
                })
                .unwrap();
                assert_eq!(actual, next);
                assert_eq!(a, b, "seed={seed:x} count={count} irq={irq}");
            }
        }
    }
}

#[test]
fn local_backedge_observes_an_interrupt_during_execution() {
    // add eax,1; cmp eax,ecx; jb head. The natural exit bounds even
    // a failing test, and an initial remaining count of zero cannot stop it.
    let bytes = b"\x83\xc0\x01\x39\xc8\x72\xf9";
    let compiled = memory::with_bounds((0, 0), || {
        crate::jit2::with_unbounded(true, || {
            compile(IP, |p| fetch(bytes, p), |_, _| true).unwrap()
        })
    });
    let code = flow::publish_once(&compiled);
    let mut cpu = Cpu::default();
    cpu.gpr[1] = 100_000_000;
    cpu.remaining = 0;
    let interrupt = std::sync::atomic::AtomicPtr::new(&raw mut cpu.interrupt);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(1));
            // Cpu stays pinned through join. Only the interrupt word is
            // shared with the generated code, as for a native flight.
            unsafe { (*interrupt.load(Ordering::Relaxed)).store(1, Ordering::Release) };
        });
        let ip = unsafe { code.run(&mut cpu, std::ptr::null_mut()) };
        assert_eq!(ip, IP);
    });
    assert!((1..cpu.gpr[1]).contains(&cpu.gpr[0]));
    assert_eq!(cpu.steps, 3 * cpu.gpr[0]);
    assert_eq!(cpu.remaining, 0);
    assert_eq!(cpu.flags() & 0x41, 1);
}

#[test]
fn loop_recipes_require_dead_inputs_and_a_proved_load() {
    // Reading CF on entry or risking a load fault before replacing it
    // must preserve the full comparison at the branch.
    for bytes in [
        &b"\x11\xd8\x39\xc8\x75\xfa"[..],
        b"\x8b\x07\x39\xc8\x75\xfa",
    ] {
        let e = memory::with_bounds((0, 0), || {
            crate::jit2::with_unbounded(true, || {
                compile(IP, |p| fetch(bytes, p), |_, _| true).unwrap()
            })
        });
        assert!(!e.words.iter().any(|w| w & 0xff00001f == 0x35000010));
    }
    let bytes = ROTATE_LOOP;
    for (bounded, stack) in [(true, 4096), (false, 0)] {
        let e = memory::with_bounds((0, stack), || {
            crate::jit2::with_unbounded(!bounded, || {
                compile(IP, |p| fetch(bytes, p), |_, _| true).unwrap()
            })
        });
        assert!(!e.words.iter().any(|w| w & 0xffe00000 == 0x4ac00000));
    }
}
