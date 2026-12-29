use super::*;
use crate::native::{Cpu, Dispatch, Pages};
use crate::pe::Image;
use iced_x86::Mnemonic::{Adc, Neg, Not, Sbb};
use std::sync::Barrier;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::Instant;

#[repr(align(128))]
struct Word(AtomicU64);

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Collide,
    Trace,
    CountRetries,
    Time,
}

fn collide(hook: &mut Emit, load: u32) {
    // Both first loads must finish before either store. The handshake itself
    // may clear the monitor. All retries enter the original LDAXR directly.
    hook.get(10, 10);
    hook.get(11, 11);
    hook.imm(14, 1);
    hook.imm(16, 1 << 32);
    hook.emit(load);
    hook.mov(15, A);
    hook.emit(0x889ffd4e); // STLR w14, [x10]
    hook.emit(0x88dffd6e); // LDAR w14, [x11]
    hook.emit(0x3500008e); // CBNZ w14, ready
    hook.emit(0xd1000610); // SUB x16, x16, #1
    hook.emit(0xb5ffffb0); // CBNZ x16, LDAR
    hook.emit(RET); // Timeout leaves cpu.remaining nonzero.
    hook.emit(0x14000002); // ready: B to the ALU with the first load
}

fn kernel(m: M, bits: u32, mode: Mode) -> Vec<u32> {
    let (opcode, modrm, alu) = match m {
        Adc => (0x10, 0x13, 0x1a0600a7),
        Sbb => (0x18, 0x13, 0x5a0600a7),
        Neg => (0xf6, 0x1b, 0x6b0503e7),
        Not => (0xf6, 0x13, 0x2a2503e7),
        _ => unreachable!(),
    };
    let mut code = vec![0xf0];
    match bits {
        16 => code.push(0x66),
        64 => code.push(0x48),
        _ => {}
    }
    code.extend([opcode + u8::from(bits != 8), modrm]);
    let i = Decoder::new(64, &code, DecoderOptions::NONE).decode();
    assert_eq!(i.mnemonic(), m);
    let mut e = Emit::default();
    e.get(9, 14);
    e.put(FLAGS, 9);
    e.locked_alu(&i, bits as usize / 8, false).unwrap();

    let size = (bits / 8).trailing_zeros() << 30;
    let exclusive = [
        0x085ffda5 | size, // LDAXR
        alu | if bits == 64 { 1 << 31 } else { 0 },
        0x0809fda7 | size, // STLXR
        0x35ffffa9,        // CBNZ w9, LDAXR
        0xd5033bbf,        // DMB ISH
    ];
    let at = e
        .words
        .windows(exclusive.len())
        .position(|w| w == exclusive)
        .unwrap_or_else(|| panic!("{m:?}/{bits}: missing exclusive loop in {:08x?}", e.words));
    // Resolve and guard a private guest address first. Only the exclusive pair
    // accesses the external word, always at the same width until all threads join.
    let mut hook = Emit::default();
    hook.mov(8, PTR);
    hook.get(PTR, 15);
    if mode == Mode::Collide {
        collide(&mut hook, e.words[at]);
    }
    let load = at + hook.words.len();
    e.words.splice(at..at, hook.words);
    let after = load + exclusive.len();
    let mut capture = Emit::default();
    capture.mov(PTR, 8);
    if mode != Mode::Time {
        capture.put(8, A);
        capture.put(9, OUT);
        if mode == Mode::Collide {
            capture.put(12, 15);
        }
    }
    e.words.splice(after..after, capture.words);

    e.account();
    e.loop_back(0);
    if mode == Mode::CountRetries {
        // Redirect only the failed-store edge. ADD and B preserve the incoming C.
        let branch = load + 3;
        e.words[branch] = 0x35000009 | (((e.words.len() - branch) as u32) << 5);
        e.emit(0x910006b5); // ADD x21, x21, #1
        e.emit(0x14000000 | (load.wrapping_sub(e.words.len()) as u32 & 0x3ffffff));
    }
    e.words
}

fn result(m: M, old: u64, sign: u64, input: u64) -> (u64, u64) {
    let mask = sign | (sign - 1);
    let step = sign - 1;
    let (new, carry, overflow) = match m {
        Adc => (old.wrapping_add(step), old > sign, (1..sign).contains(&old)),
        Sbb => (
            old.wrapping_sub(step),
            old < step,
            old >= sign && old < mask,
        ),
        Neg => (old.wrapping_neg(), old != 0, old == sign),
        Not => return (!old & mask, input),
        _ => unreachable!(),
    };
    let new = new & mask;
    let aux = match m {
        Adc | Neg => old & 15 != 0,
        Sbb => old & 15 != 15,
        _ => unreachable!(),
    };
    let flags = input & !0x8d5
        | u64::from(carry)
        | u64::from((new as u8).count_ones().is_multiple_of(2)) << 2
        | u64::from(aux) << 4
        | u64::from(new == 0) << 6
        | u64::from(new & sign != 0) << 7
        | u64::from(overflow) << 11;
    (new, flags)
}

fn run(m: M, bits: u32, threads: usize, total: usize, mode: Mode) -> (u128, u64) {
    let sign = 1u64 << (bits - 1);
    let mask = sign | (sign - 1);
    let initial = match m {
        Adc => 8,
        Sbb => mask - 7,
        _ => 0x57,
    };
    let high = 0xdead_beef_1234_5678 & !mask;
    let word = Word(AtomicU64::new(high | initial));
    let ready = [AtomicU32::new(0), AtomicU32::new(0)];
    let start = Barrier::new(threads);
    let words = kernel(m, bits, mode);
    let worker = |id: usize| {
        let fail = |err: String| -> ! {
            start.wait();
            panic!("lane {id} setup failed: {err}");
        };
        let mut image = Image::parse(&crate::tests::pe(&[0xc3])).unwrap_or_else(|err| fail(err));
        let table = Dispatch::new();
        let native = Pages::new()
            .publish(&words)
            .unwrap_or_else(|err| fail(err))
            .entry(0);
        let mut cpu = Cpu::default();
        cpu.set_flags([0, 0xcd5, 0x4d4, 0x801][id]);
        let input = cpu.flags();
        // Every lane advances by the same odd step, including lanes with CF set.
        cpu.gpr[2] = sign - 1 - (input & 1);
        cpu.gpr[3] = image.gs + 0x500;
        let private = image.read64(cpu.gpr[3]).unwrap_or_else(|err| fail(err));
        cpu.gpr[14] = cpu.nzcv;
        if mode == Mode::Collide {
            cpu.gpr[10] = ready[id].as_ptr() as u64;
            cpu.gpr[11] = ready[1 - id].as_ptr() as u64;
        }
        if mode == Mode::Time {
            let warm = AtomicU64::new(initial);
            cpu.gpr[15] = warm.as_ptr() as u64;
            cpu.remaining = 1024;
            native.run(&mut cpu, &mut image, &table);
        }
        cpu.gpr[15] = word.0.as_ptr() as u64;
        let n = total / threads + usize::from(id < total % threads);
        let calls = if mode == Mode::Trace { n } else { 1 };
        let mut seen = Vec::with_capacity(calls);
        start.wait();
        let begin = Instant::now();
        for _ in 0..calls {
            cpu.remaining = (n / calls) as u64;
            native.run(&mut cpu, &mut image, &table);
            assert_eq!((cpu.trap, cpu.remaining), (0, 0));
            if mode == Mode::Time {
                break;
            }
            if mode == Mode::Collide {
                assert_eq!(cpu.gpr[12], initial, "{m:?}/{bits} first LDAXR");
            }
            let old = cpu.gpr[8];
            assert_eq!(
                (cpu.gpr[9] & mask, cpu.flags()),
                result(m, old, sign, input),
                "{m:?}/{bits} lane={id} old={old:#x} input={input:#x}"
            );
            seen.push(old);
        }
        let end = Instant::now();
        assert_eq!(image.read64(cpu.gpr[3]), Ok(private));
        (begin, end, cpu.steps, seen)
    };
    let lanes = std::thread::scope(|s| {
        let handles: Vec<_> = (0..threads).map(|id| s.spawn(move || worker(id))).collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect::<Vec<_>>()
    });
    let first = lanes.iter().map(|l| l.0).min().unwrap();
    let last = lanes.iter().map(|l| l.1).max().unwrap();
    let retries = lanes.iter().map(|l| l.2).sum();
    let expected = match m {
        Adc => initial.wrapping_add((sign - 1).wrapping_mul(total as u64)),
        Sbb => initial.wrapping_sub((sign - 1).wrapping_mul(total as u64)),
        _ if total.is_multiple_of(2) => initial,
        _ => result(m, initial, sign, 0).0,
    } & mask;
    assert_eq!(
        word.0.load(Ordering::Relaxed),
        high | expected,
        "{m:?}/{bits}"
    );
    if matches!(mode, Mode::Trace | Mode::Collide) {
        // NEG and NOT alternate between two values. A final value alone only tests parity.
        let mut seen: Vec<_> = lanes.into_iter().flat_map(|l| l.3).collect();
        let mut serial: Vec<_> =
            std::iter::successors(Some(initial), |&old| Some(result(m, old, sign, 0).0))
                .take(total)
                .collect();
        seen.sort_unstable();
        serial.sort_unstable();
        assert_eq!(seen.len(), total);
        for (a, b) in seen.iter().zip(serial) {
            assert_eq!(*a, b, "{m:?}/{bits} successful loads");
        }
    }
    ((last - first).as_nanos(), retries)
}

#[test]
fn simultaneous_first_loads_require_a_retry() {
    for m in [Adc, Sbb, Neg, Not] {
        for bits in [8, 16, 32, 64] {
            run(m, bits, 2, 2, Mode::Collide);
        }
    }
}

#[test]
fn contended_results_and_flags_match_serial_execution() {
    for m in [Adc, Sbb, Neg, Not] {
        for bits in [8, 16, 32, 64] {
            run(m, bits, 2, 4096, Mode::Trace);
            run(m, bits, 4, 8193, Mode::Trace);
        }
    }
}

#[test]
fn contended_exclusive_store_retries() {
    let measure = std::env::var_os("BLACK_MEASURE_CONTENDED").is_some();
    for m in [Adc, Sbb, Neg, Not] {
        for bits in [8, 16, 32, 64] {
            let total = if measure { 1_048_577 } else { 65_537 };
            let (_, retries) = run(m, bits, 4, total, Mode::CountRetries);
            println!("LOCK {m:?}/{bits} threads=4 ops={total} retries={retries}");
            if measure {
                assert_ne!(retries, 0);
                for threads in [1, 2, 4] {
                    let mut times = Vec::new();
                    for _ in 0..8 {
                        times.push(run(m, bits, threads, total, Mode::Time).0);
                    }
                    times[1..].sort_unstable();
                    println!(
                        "LOCK {m:?}/{bits} threads={threads} ops={total} warm_median_ns={}",
                        times[4]
                    );
                }
            }
        }
    }
}

#[test]
fn four_lanes_exchange_pairs_without_torn_reads_or_lost_updates() {
    #[repr(align(16))]
    struct Pair([AtomicU64; 2]);

    for wide in [false, true] {
        let shared = Pair([AtomicU64::new(0), AtomicU64::new(!0)]);
        let start = Barrier::new(4);
        let lane = || {
            // Each host owns its CPU, mappings and table. Only the aligned
            // operand is shared, always at the same width until all four join.
            let bytes = [0xf0, if wide { 0x49 } else { 0x41 }, 0x0f, 0xc7, 0x0f];
            let mut v = crate::tests::vm(&bytes);
            let mut table = Dispatch::new();
            let ip = v.image.entry;
            let (_, block) = crate::arm::translate(
                ip,
                &bytes,
                false,
                &mut v.pages,
                &mut table,
                &Default::default(),
            )
            .unwrap()
            .next()
            .unwrap();
            v.cpu.concurrent = 1;
            v.cpu.gpr[15] = (shared.0[0].as_ptr() as u64).wrapping_sub(v.image.jit_base() as u64);
            let mut expected = 0;
            start.wait();
            for _ in 0..1024 {
                loop {
                    let next = expected + 1;
                    v.cpu.gpr[0] = expected;
                    v.cpu.gpr[2] = if wide { !expected } else { 0 };
                    v.cpu.gpr[3] = next;
                    v.cpu.gpr[1] = if wide { !next } else { 0 };
                    v.cpu.remaining = 1;
                    let pc = block.code.run(&mut v.cpu, &mut v.image, &table);
                    assert_eq!((pc, v.cpu.trap), (ip + 5, 0));
                    let old = v.cpu.gpr[0];
                    assert_eq!(v.cpu.gpr[2], if wide { !old } else { 0 });
                    assert_eq!(v.cpu.flags() & 64 != 0, old == expected);
                    if old == expected {
                        expected = next;
                        break;
                    }
                    expected = old;
                }
            }
        };
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(lane);
            }
        });
        assert_eq!(shared.0[0].load(Ordering::Relaxed), 4096);
        assert_eq!(
            shared.0[1].load(Ordering::Relaxed),
            if wide { !4096 } else { !0 }
        );
    }
}
