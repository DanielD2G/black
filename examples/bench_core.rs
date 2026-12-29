//! Host-side sampler for tools/bench-core. Keep the same VM (and compiled blocks)
//! for all pairs of a workload, but start each workload in a fresh VM.
use black::{pe::Image, vm::Vm};
use std::{ffi::CString, io::Write, time::Instant};

// Immutable test vectors, also checked against the native implementation on each host.
const CASES: &[(&str, u64, u64)] = &[
    ("integers", 500_000, 0xadb71b839cfad741),
    ("sequential", 500_000, 0x4fcc6fec34336b1a),
    ("scattered", 2_000_000, 0xfcdbe4b79bc9d6dd),
    ("rep_copy_fill", 20_000, 0xe7f5aec4fe6f79f8),
    ("calls", 30_000, 0xcc265fbd),
    ("indirect_switch", 200_000, 0x481954593602a021),
    ("matrix4", 50_000, 0x3e231e931121250e),
    ("normalize3", 150_000, 0x20572541ae53c2a0),
    ("audio", 200_000, 0x3ceab054aba8a825),
    ("strings", 50_000, 0xfcebf753),
    ("imports", 5_000, 0xe591edd3),
    ("heap", 20_000, 0xbeb9af0),
    ("critical", 20_000, 0xbeb9af0),
    ("math_calls", 5_000, 0x1bf2b518b),
    ("copy_16", 20_000, 0xadea7ded6696b0d),
    ("copy_256", 20_000, 0x2e881532d6341065),
    ("copy_4096", 20_000, 0x95bdeb3f74911725),
    ("fill_16", 20_000, 0x2c6e616b228d78d5),
    ("fill_256", 20_000, 0x9ec131d066900025),
    ("fill_4096", 20_000, 0x96b0b4d4815ff325),
];

fn user_us() -> u64 {
    let mut usage = std::mem::MaybeUninit::uninit();
    assert_eq!(
        unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) },
        0
    );
    let t = unsafe { usage.assume_init() }.ru_utime;
    t.tv_sec as u64 * 1_000_000 + t.tv_usec as u64
}

// Batch short runs, especially native ones, to amortize clock resolution.
// Validate every invocation, including the ones used to size the batch.
fn sample(mut run: impl FnMut() -> u64, expected: u64) -> (u64, u64) {
    let start = user_us();
    let mut runs = 0;
    let mut batch = 1;
    loop {
        for _ in 0..batch {
            assert_eq!(run(), expected, "workload hash changed");
        }
        runs += batch;
        let elapsed = user_us() - start;
        if elapsed >= 12_000 {
            return (elapsed, runs);
        }
        batch *= 2;
    }
}

fn main() {
    let start = Instant::now();
    let pe = std::fs::read("core.exe").unwrap();
    // Both images are built from tools/bench/core.c. All entry points have
    // signature uint64_t(void), and bench_count is a writable uint64_t.
    let library = unsafe { libc::dlopen(c"./native.so".as_ptr(), libc::RTLD_NOW) };
    assert!(!library.is_null(), "could not load native.so");
    let symbol = |name: &str| {
        let name = CString::new(name).unwrap();
        let ptr = unsafe { libc::dlsym(library, name.as_ptr()) };
        assert!(!ptr.is_null(), "missing {name:?}");
        ptr
    };
    const PAIRS: usize = 9;
    println!(
        "ready {} {} {PAIRS}",
        start.elapsed().as_micros(),
        CASES.len()
    );
    std::io::stdout().flush().unwrap();
    let run = Instant::now();
    for &(name, count, golden) in CASES {
        let setup = Instant::now();
        let native: unsafe extern "C" fn() -> u64 = unsafe { std::mem::transmute(symbol(name)) };
        unsafe { symbol("bench_count").cast::<u64>().write(count) };
        let mut image = Image::parse(&pe).unwrap();
        image.entry = image.export(name).unwrap().unwrap();
        let slot = image.export("bench_count").unwrap().unwrap();
        image.put64(slot, count).unwrap();
        let mut vm = Vm::new(image);
        vm.source = Some(&pe);
        // Use the same interrupt-driven execution as a linked VM without
        // BLACK_MAX_BLOCKS. The workload and golden hash bound the run.
        vm.limit = u64::MAX;
        let setup_us = setup.elapsed().as_micros();
        let cold = Instant::now();
        let hash = vm
            .run()
            .unwrap_or_else(|e| panic!("{name} at {:#x}: {e}", vm.ip));
        let cold_us = cold.elapsed().as_micros();
        let host = || unsafe { native() };
        let expected = host();
        assert_eq!(
            hash, expected,
            "{name}: Black {hash:#x}, native {expected:#x}"
        );
        assert_eq!(hash, golden, "{name}: unexpected hash {hash:#x}");
        println!("warm {name} {count} {hash:016x} {setup_us} {cold_us}");
        let mut guest = || vm.run().unwrap();
        for i in 0..PAIRS {
            let ((b, bn), (n, nn)) = if i % 2 == 0 {
                (sample(&mut guest, hash), sample(host, hash))
            } else {
                let n = sample(host, hash);
                (sample(&mut guest, hash), n)
            };
            println!("pair {name} {b} {bn} {n} {nn}");
        }
    }
    println!("done {}", run.elapsed().as_micros());
}
