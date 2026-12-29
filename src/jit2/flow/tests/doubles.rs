//! Whole random programs that keep doubles in their frames and return them in
//! ST(0), so regions with x87 code follow each other, call each other and
//! share FPCR with SSE2 code. Each one runs without tier two and in every
//! tier-two mode, which must agree on all state. Another thread interrupts
//! them all the time.
use super::*;
use crate::{
    jit2::{SHIPPED, diff::doubles, flags::demand::PRUNE, order::PRESUME, trace::SHUFFLE},
    pe::Image,
    vm::Vm,
};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed},
};

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Mostly numbers that a game has, and some that need the unit.
    fn double(&mut self) -> u64 {
        let n = self.next();
        match n % 16 {
            0 => 0,
            1 => 1 << 63,
            2 => n >> 12,                    // denormal
            3 => 0x7ff0 << 48 | n & 1 << 63, // infinity
            4 => 0x7ff8 << 48 | n >> 40,     // NaN
            5 => 0x7ff0 << 48 | n >> 40 | 1, // signaling
            6 => n,
            7 | 8 => u64::from(((n >> 32) as i32 as f32 / 3e5).to_bits()) << 32 | n >> 40,
            _ => ((n >> 20) as i32 as f64 / [1., 256., 3., 1e9][(n >> 8) as usize & 3]).to_bits(),
        }
    }
}

/// One section that holds the code, for either size of program.
fn file(code: &[u8], wide: bool) -> Vec<u8> {
    let raw = code.len().next_multiple_of(512);
    let mut bytes = vec![0; 512 + raw];
    let mut put = |at: usize, value: &[u8]| bytes[at..at + value.len()].copy_from_slice(value);
    let header = 0x98;
    let optional = if wide { 240 } else { 224u16 };
    put(0, b"MZ");
    put(60, &[0x80]);
    put(
        0x80,
        if wide {
            b"PE\0\0\x64\x86\x01\0"
        } else {
            b"PE\0\0\x4c\x01\x01\0"
        },
    );
    put(0x94, &optional.to_le_bytes());
    put(header, &(if wide { 0x20bu16 } else { 0x10b }).to_le_bytes());
    put(header + 16, &4096u32.to_le_bytes());
    if wide {
        put(header + 24, &0x1_4000_0000u64.to_le_bytes());
    } else {
        put(header + 28, &0x40_0000u32.to_le_bytes());
    }
    let size = 4096 + raw.next_multiple_of(4096) as u32;
    put(header + 56, &size.to_le_bytes());
    put(header + 60, &512u32.to_le_bytes());
    put(header + if wide { 108 } else { 92 }, &[16]);
    let section = header + usize::from(optional);
    for (at, value) in [(8, raw as u32), (12, 4096), (16, raw as u32), (20, 512)] {
        put(section + at, &value.to_le_bytes());
    }
    put(section + 39, &[0xe0]);
    put(512, code);
    bytes
}

/// No tier two, then bounded, coarse (parallel guests) and free running.
fn modes(file: &[u8], threshold: u64) -> [Vm<'static>; 4] {
    [0, 1, 2, 3].map(|mode| {
        let mut v = Vm::new(Image::parse(file).unwrap());
        v.tier2 = (mode != 0).then(|| Box::new(Flow::new(threshold)));
        v.limit = if mode == 3 { u64::MAX } else { 1_000_000 };
        if mode == 2 {
            v.pretend_threads();
        }
        v
    })
}

/// The interrupt word of the program that runs now.
#[derive(Default)]
struct Interrupts {
    word: Mutex<usize>,
    done: AtomicBool,
    count: AtomicUsize,
}

impl Interrupts {
    fn send(&self) {
        let mut pause = 1;
        while !self.done.load(Relaxed) {
            pause = (pause * 5 + 3) % 1024;
            for _ in 0..pause * 4 {
                std::hint::spin_loop();
            }
            let word = self.word.lock().unwrap();
            if *word != 0 {
                // SAFETY: its program does not go away while this is locked.
                let word = unsafe { &*std::ptr::with_exposed_provenance::<AtomicU32>(*word) };
                word.store(1, Relaxed);
                for _ in 0..pause / 8 {
                    std::hint::spin_loop();
                }
                word.store(0, Relaxed);
                self.count.fetch_add(1, Relaxed);
            }
        }
    }

    fn during<T>(&self, v: &mut Vm<'static>, run: impl FnOnce(&mut Vm<'static>) -> T) -> T {
        let word = std::ptr::from_ref(&v.cpu.interrupt);
        *self.word.lock().unwrap() = word.expose_provenance();
        let result = run(v);
        *self.word.lock().unwrap() = 0;
        result
    }
}

/// Also when a comparison fails.
struct Stop<'a>(&'a AtomicBool);

impl Drop for Stop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Relaxed);
    }
}

fn check(wide: bool, base: u64, count: u64, rounds: u32) {
    let interrupts = Interrupts::default();
    std::thread::scope(|scope| {
        scope.spawn(|| interrupts.send());
        let _stop = Stop(&interrupts.done);
        compare(wide, base..base + count, rounds, &interrupts);
    });
    println!("{} interrupts", interrupts.count.load(Relaxed));
}

fn compare(wide: bool, seeds: std::ops::Range<u64>, rounds: u32, interrupts: &Interrupts) {
    let count = seeds.end - seeds.start;
    let entry = if wide { 0x1_4000_1000 } else { 0x40_1000 };
    let mut regions = 0;
    for seed in seeds {
        let code = doubles::program(seed, wide, entry);
        let file = file(&code, wide);
        let mut r = Random(!seed);
        let threshold = [0, 0, 2, 8][r.next() as usize & 3];
        // Other thresholds compile on a pool, with real predictions.
        let shipped = threshold == 0;
        SHUFFLE.set(shipped.then(|| r.next()));
        SHIPPED.set(shipped);
        PRUNE.set(shipped && r.next() & 3 != 0);
        PRESUME.set(shipped && r.next() & 3 != 0);
        let mut vms = modes(&file, threshold);
        for round in 0..rounds {
            let regs: [u64; 3] = std::array::from_fn(|_| r.next() >> 32);
            let vectors: [[u64; 4]; 4] =
                std::array::from_fn(|_| std::array::from_fn(|_| r.double()));
            let data: Vec<_> = (0..320).flat_map(|_| r.double().to_le_bytes()).collect();
            let n = r.next();
            // Every rounding, and now and then another precision.
            let word = |n: u64| {
                let precision = [0x200, 0x200, 0x200, 0x200, 0x200, 0x300, 0x300, 0];
                0x3f | precision[n as usize & 7] | (n >> 3 & 3) << 10
            };
            let (control, other) = (word(n), word(n >> 8) as u16);
            let mxcsr = 0x1f80
                | if n >> 16 & 1 != 0 {
                    n >> 17 & 0xe040
                } else {
                    0
                };
            let results = vms.each_mut().map(|v| {
                let stack = v.image.stack;
                let near = stack - 1536;
                let at = v.image.offset(stack - 2560, data.len()).unwrap();
                v.image.mem[at..at + data.len()].copy_from_slice(&data);
                let at = at + 1024 - 120;
                v.image.mem[at..at + 2].copy_from_slice(&other.to_le_bytes());
                for (reg, value) in [(0, regs[0]), (2, regs[1]), (3, regs[2])] {
                    v.cpu.gpr[reg] = value;
                }
                v.cpu.gpr[5] = 0;
                v.cpu.gpr[6] = 1 + n % 60;
                v.cpu.gpr[7] = near;
                v.cpu.ymm[..4].copy_from_slice(&vectors);
                v.cpu.x87 = Default::default();
                v.cpu.x87_control = control;
                v.cpu.mxcsr = mxcsr;
                v.cpu.set_flags(0);
                let result = interrupts.during(v, |v| v.run().map_err(|e| e.to_string()));
                let at = v.image.offset(stack - 2560, 2560).unwrap();
                // PF is there twice, AF is undefined after logic.
                let gpr = [2, 3, 4, 5, 6, 7].map(|n| v.cpu.gpr[n]);
                (
                    result.map(|flags| flags & 0x8c5),
                    gpr,
                    v.cpu.ymm,
                    v.cpu.x87.occupied(),
                    v.cpu.x87_control,
                    v.image.mem[at..at + 2560].to_vec(),
                )
            });
            for (mode, got) in results.iter().enumerate().skip(1) {
                let first = &results[0];
                let context = || {
                    format!(
                        "wide={wide} seed={seed} round={round} mode={mode} threshold={threshold} control={control:x} mxcsr={mxcsr:x} code={code:02x?}"
                    )
                };
                assert_eq!(first.0, got.0, "{}", context());
                assert_eq!(first.1, got.1, "GPR {}", context());
                assert_eq!(first.2, got.2, "YMM {}", context());
                assert_eq!(first.3, got.3, "x87 {}", context());
                assert_eq!(first.4, got.4, "control {}", context());
                if let Some(at) = (0..2560).find(|&n| first.5[n] != got.5[n]) {
                    panic!("memory[RDI{:+}] {}", at as i64 - 1024, context());
                }
            }
            assert!(results[0].0.is_ok(), "{:?}", results[0].0);
        }
        regions += vms[2].tier2.as_ref().unwrap().cache.regions.len();
    }
    SHUFFLE.set(None);
    SHIPPED.set(false);
    PRUNE.set(false);
    PRESUME.set(false);
    assert!(regions as u64 > count, "{regions} regions");
}

fn test(wide: bool, count: u64, rounds: u32) {
    let number = |name: &str| std::env::var(name).ok().map(|n| n.parse().unwrap());
    let base = number("BLACK_FUZZ_SEED").unwrap_or(0);
    let count = number("BLACK_FUZZ_PROGRAMS").unwrap_or(count);
    check(wide, base, count, rounds);
}

#[test]
fn programs_with_doubles_agree_in_every_mode() {
    test(true, 600, 3);
}

#[test]
fn programs_with_doubles_agree_in_32_bits() {
    // The size of the program is a property of the process.
    const CHILD: &str = "BLACK_TEST_NARROW_DOUBLES";
    if std::env::var_os(CHILD).is_some() {
        // Each one takes a while to start.
        return test(false, 40, 12);
    }
    let name = "jit2::flow::tests::doubles::programs_with_doubles_agree_in_32_bits";
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name])
        .env(CHILD, "1")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{text}");
}
