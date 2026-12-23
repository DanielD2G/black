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
