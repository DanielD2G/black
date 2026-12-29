use super::*;
use crate::jit2::{
    Emit, ExitKind,
    flow::{Pages, link},
};

fn fp() -> (u64, u64) {
    let (control, status);
    unsafe {
        std::arch::asm!("mrs {c}, fpcr", "mrs {s}, fpsr", c=out(reg) control, s=out(reg) status, options(nostack));
    }
    (control, status)
}

fn set_fp((control, status): (u64, u64)) {
    unsafe {
        std::arch::asm!("msr fpcr, {c}", "msr fpsr, {s}", c=in(reg) control, s=in(reg) status, options(nostack));
    }
}

fn block(words: &[u32]) -> link::Block {
    let mut e = Emit {
        words: words.to_vec(),
        unbounded: true,
        ..Default::default()
    };
    e.exit(ExitKind::Direct(42), None);
    link::publish(&mut Pages::new(), 0, &e, &mut 0).unwrap()
}

#[test]
fn host_fp_is_restored_after_scalar_control_and_simd() {
    for words in [
        &[0x91000508][..],         // add x8,x8,#1
        &[0xd51b443f],             // msr fpsr,xzr
        &[0xd51b441f],             // msr fpcr,xzr (as in LDMXCSR, no SIMD)
        &[0xd53b4408, 0x1e301a16], // mrs x8,fpcr; fdiv s22,s16,s16 (0/0)
    ] {
        let code = block(words);
        let mut cpu = Cpu::default();
        let mut thread = link::Thread::default();
        let pc = code.pc(true);
        let state = thread.prepare(0, 0, pc);
        for mode in 0..16 {
            let flush = [0, 0x40, 0x8000, 0x8040][(mode >> 2) as usize];
            cpu.mxcsr = 0x1f80 | (mode & 3) << 13 | flush;
            let original = fp();
            let host = ((original.0 & !0x1c00000) | 0xc00000, 0x10);
            set_fp(host);
            let next = unsafe { enter(&mut cpu, std::ptr::null_mut(), pc, state, true) };
            let after = fp();
            set_fp(original);
            assert_eq!(next, 42);
            assert_eq!(host, after);
            if words.len() == 2 {
                assert_eq!(
                    cpu.gpr[0] & 0x1c00000,
                    ((mode & 1) << 23) | ((mode & 2) << 21) | (u64::from(flush != 0) << 24)
                );
                assert!(f32::from_bits(cpu.ymm[6][0] as u32).is_nan());
            }
        }
    }
}

/// Has the unit run a request as optimized code does. Leaves x5, x6, `late` and
/// the status word, all from right after it, in the first four registers.
fn ask(request: u32) -> link::Block {
    let late = offset_of!(Cpu, x87_fast) + offset_of!(Fast, late);
    let status = offset_of!(Cpu, x87) + offset_of!(State, status);
    block(&[
        0x52a00010 | (request >> 16) << 5,      // mov w16,#high,lsl #16
        0x72800010 | (request & 0xffff) << 5,   // movk w16,#low
        0x10000071,                             // adr x17,#12
        0xf94003e2 | (X87 / 8) << 10,           // ldr x2,[sp,#x87]
        0xd61f0040,                             // br x2
        0xaa0503e8,                             // mov x8,x5
        0xaa0603e9,                             // mov x9,x6
        0xf940038a | (late as u32 / 8) << 10,   // ldr x10,[x28,#late]
        0x7940038b | (status as u32 / 2) << 10, // ldrh w11,[x28,#status]
    ])
}

/// Both ends of what a double holds, and what none does.
fn numbers() -> Vec<[u8; 10]> {
    let one = 1 << 63;
    let mantissas = [
        0,
        1,
        1 << 62,
        one,
        one | 1,
        one | 0x7ff,
        one | 0x800,
        3 << 62,
        !0x7ff,
        !0u64,
    ];
    let exponents = [
        0, 1, 0x3c00, 0x3c01, 0x3fff, 0x43fd, 0x43fe, 0x43ff, 0x7ffe, 0x7fffu16,
    ];
    let mut all = Vec::new();
    for m in mantissas {
        for e in exponents.iter().flat_map(|&e| [e, e | 0x8000]) {
            let mut v = [0; 10];
            v[..8].copy_from_slice(&m.to_le_bytes());
            v[8..].copy_from_slice(&e.to_le_bytes());
            all.push(v);
        }
    }
    all
}

/// The trampoline moves the number on top of the stack to and from `State` by
/// itself. It has to be the one that `settle` puts there, which every other way
/// out of a region uses.
#[test]
fn a_late_number_is_the_one_on_top_of_the_stack() {
    use crate::arm::x87::region::{SETTLE, TAKE, unsettle};
    let [take, back] = [TAKE, SETTLE].map(ask);
    let mut thread = link::Thread::default();
    let mut run = |cpu: &mut Cpu, code: &link::Block| {
        let pc = code.pc(true);
        let state = thread.prepare(0, 0, pc);
        let next = unsafe { enter(cpu, std::ptr::null_mut(), pc, state, true) };
        assert_eq!(next, 42);
    };
    let boxed = |bits: u64| bits << 1 > 0xffe0 << 48;
    let numbers = numbers();
    let mut left = 0;
    for (n, top, how) in (0..numbers.len() * 64).map(|n| (n / 64, n >> 3 & 7, n & 7)) {
        let bit = 1 << top;
        let mut cpu = Cpu {
            gpr: std::array::from_fn(|n| 0x0101_0101_0101_0101 * n as u64),
            ..Default::default()
        };
        // The rest of the status word stays, C1 too.
        cpu.x87.status = (top as u16) << 11 | [0x4700, 0x0100, 0x0220, 0x80a1][how & 3];
        cpu.x87.used = [bit, 0xff, !bit][(how >> 2) + usize::from(how == 6)];
        cpu.x87.stack = std::array::from_fn(|k| numbers[(n + k * 7) % numbers.len()]);
        cpu.x87.stack[top] = numbers[n];
        let before = cpu.clone();
        let context = format!("{:02x?} top={top} how={how}", numbers[n]);
        let same = |cpu: &Cpu| {
            assert_eq!(cpu.x87.occupied(), before.x87.occupied(), "{context}");
            assert_eq!(cpu.gpr[4..], before.gpr[4..], "{context}");
        };
        let mut wanted = before.clone();
        unsettle(&mut wanted, 5);
        let there = how & 3 != 3 && how != 6;
        assert_eq!(wanted.x87_fast.late != 0, there, "{context}");
        // Back in two ways: where a flight ends, and with a request.
        for request in [false, true] {
            run(&mut cpu, &take);
            assert_eq!(cpu.gpr[1] == 0, there, "take {context}");
            if !there {
                left += 1;
                same(&cpu);
                continue;
            }
            assert_eq!(cpu.x87.occupied(), wanted.x87.occupied(), "take {context}");
            let value = cpu.gpr[0];
            assert!(
                value == wanted.x87_fast.value || boxed(value) && boxed(wanted.x87_fast.value),
                "take {value:x} {context}"
            );
            (cpu.x87_fast.late, cpu.x87_fast.value) = (1, value);
            if request {
                run(&mut cpu, &back);
                assert_eq!(cpu.gpr[2], 0, "{context}");
                assert_eq!(cpu.gpr[3], u64::from(before.x87.status), "{context}");
            } else {
                settle(&mut cpu);
            }
            same(&cpu);
        }
    }
    assert_eq!(left, 2 * 3 * 8 * numbers.len());
}

#[test]
#[ignore = "ARM64 host boundary timing, run in an optimized profile"]
fn short_flights() {
    const N: u64 = 1_000_000;
    for (name, words) in [
        ("scalar", &[0x91000508][..]),
        ("simd", &[0x91000508, 0x4eb11e36]),
    ] {
        let code = block(words);
        let pc = code.pc(true);
        let mut thread = link::Thread::default();
        let state = thread.prepare(0, 0, pc);
        let mut cpu = Cpu::default();
        cpu.ymm[1][0] = 0x1234;
        for _ in 0..9 {
            cpu.gpr[0] = 0;
            let start = std::time::Instant::now();
            for _ in 0..N {
                let next = unsafe { enter(&mut cpu, std::ptr::null_mut(), pc, state, true) };
                assert_eq!(next, 42);
            }
            let elapsed = start.elapsed();
            assert_eq!(cpu.gpr[0], N);
            assert_eq!(cpu.ymm[6][0], if name == "simd" { 0x1234 } else { 0 });
            println!("{name} {:.3} ns", elapsed.as_nanos() as f64 / N as f64);
        }
    }
}
