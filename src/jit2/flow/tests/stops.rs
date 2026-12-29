//! The programs of `programs`, which stop every few blocks here and go on in
//! tier one or tier two. Each stop has to leave the whole state where both look
//! for it.
use super::programs::{FUEL, REGS, Random, program};
use super::*;
use crate::{
    jit2::{SHIPPED, flags::demand::PRUNE, order::PRESUME, trace::SHUFFLE},
    vm::Vm,
};

fn in_steps(v: &mut Vm, seed: u64, stops: &mut usize) -> Result<u64> {
    let mut r = Random(seed);
    let mut other = None;
    v.limit = v.blocks + 1;
    let mut result = v.run();
    while result.as_ref().is_err_and(|e| e == "dispatch limit") {
        *stops += 1;
        if r.below(3) == 0 {
            std::mem::swap(&mut v.tier2, &mut other);
        }
        result = v.run_on(1 + r.next() % 12);
    }
    v.tier2 = v.tier2.take().or(other);
    // What `run` does with the status.
    v.cpu.gpr[0] = result.clone().unwrap_or(v.cpu.gpr[0]);
    result
}

#[test]
fn differential_random_programs_agree_wherever_they_stop() {
    let count = std::env::var("BLACK_FUZZ_PROGRAMS").map_or(1500, |n| n.parse().unwrap());
    let base = std::env::var("BLACK_FUZZ_SEED").map_or(0, |n| n.parse().unwrap());
    let (mut done, mut stops) = ([0; 2], 0);
    for seed in base..base + count {
        // Other programs than in `programs`.
        let mut r = Random(!seed);
        let numbers = r.below(4) != 0;
        let code = program(&mut r, numbers);
        if code.len() > 512 {
            continue;
        }
        SHUFFLE.set(Some(r.next()));
        SHIPPED.set(true);
        PRUNE.set(r.next() & 3 != 0);
        PRESUME.set(r.next() & 3 != 0);
        // No tier two, then with a budget for each block and with a coarse one,
        // as for a guest with threads.
        let mut vms = [0, 1, 2].map(|mode| {
            let mut v = crate::tests::vm(&code);
            v.tier2 = (mode != 0).then(|| Box::new(Flow::new(0)));
            if mode == 2 {
                v.pretend_threads();
            }
            v
        });
        for round in 0..3 {
            let small = r.next() & 1 != 0;
            let regs: [u64; 16] =
                std::array::from_fn(|_| if small { r.next() & 3 } else { r.next() });
            let (flags, fuel) = (r.next() & 0x8d5, 1 + r.next() % 200);
            let control = [0x27f, 0x27f, 0x37f, 0x07f, 0xa7f][r.below(5)];
            let mxcsr = [0x1f80, 0x3f80, 0x5f80, 0x9fc0][r.below(4)];
            let mut mode = 0;
            let results = vms.each_mut().map(|v| {
                for reg in REGS {
                    v.cpu.gpr[usize::from(reg)] = regs[usize::from(reg)];
                }
                v.cpu.gpr[usize::from(FUEL)] = fuel;
                v.cpu.set_flags(flags);
                v.cpu.ymm = Default::default();
                v.cpu.x87 = Default::default();
                (v.cpu.x87_control, v.cpu.mxcsr) = (control, mxcsr);
                let result = if mode == 0 {
                    v.limit = 1_000_000;
                    v.run()
                } else {
                    in_steps(v, seed ^ fuel, &mut stops)
                };
                mode += 1;
                // AF is undefined after logic; nothing here reads it.
                v.cpu.gpr[5] &= !0x10;
                let mut x87 = v.cpu.x87.occupied();
                // Precision: a double may have to round first.
                x87.status &= !32;
                let modes = (v.cpu.x87_control, v.cpu.mxcsr & !63);
                (result, v.cpu.gpr, v.ip, v.cpu.ymm, x87, modes)
            });
            done[usize::from(results[0].0.is_ok())] += 1;
            for (mode, got) in results.iter().enumerate().skip(1) {
                assert_eq!(
                    results[0], *got,
                    "seed={seed} round={round} mode={mode} code={code:02x?}"
                );
            }
            if results[0].0.is_err() {
                // It cannot run again after a fault.
                break;
            }
        }
    }
    SHUFFLE.set(None);
    SHIPPED.set(false);
    PRUNE.set(false);
    PRESUME.set(false);
    println!("ends with a fault and without: {done:?}, stops: {stops}");
    assert!(stops > done[1] * 10, "{done:?} {stops}");
}
