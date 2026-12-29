//! One publication per path, many independent initial states. Reproduce a
//! failure with BLACK_DIFF_SEED=<region seed in hex> BLACK_DIFF_CASES=64
//! cargo test --locked --profile iterate --lib jit2::diff::fuzz_long -- --ignored --nocapture
//! BLACK_DIFF_NARROW=1 runs a test here with 32-bit code, alone in its process.
#![cfg(test)]

pub(super) mod doubles;
mod exits;
#[path = "extended/differential.rs"]
mod extended;
mod generate;

use super::{Emit, compile, flow, order};
use crate::{
    arm,
    native::{Cpu, Dispatch, Pages},
    pe::{Image, arena::Arena},
    wow::Decoder,
};
use generate::Random;
use iced_x86::{DecoderOptions, FlowControl, RflagsBits as F};
use std::time::{Duration, Instant};

const IP: u64 = 0x1_4000_1000;
const SIZE: usize = 1024;
const SEED: u64 = 0x6a09_e667_f3bc_c909;
const STATES: usize = 64;

/// Where a program starts. The address of a 32-bit one has no upper half.
fn entry() -> u64 {
    if crate::wow::enabled() {
        IP & 0xffff_ffff
    } else {
        IP
    }
}

#[derive(Debug)]
struct Program {
    bytes: Vec<u8>,
    taken: bool,
}

impl Program {
    fn fetch(&self, ip: u64) -> Option<Vec<u8>> {
        let bytes = self.bytes.get(ip.checked_sub(entry())? as usize..)?;
        (!bytes.is_empty()).then(|| bytes.to_vec())
    }

    fn compile(&self) -> Emit {
        compile(entry(), |ip| self.fetch(ip), |_, _| self.taken)
            .unwrap_or_else(|| panic!("tier two rejected {self:02x?}"))
    }
}

// Cpu::flags() materializes the guest flags. iced uses a different numbering.
// Only suppress architecturally undefined results until the next definition.
pub(super) fn flag_mask(undefined: u32) -> u64 {
    let mut mask = !0;
    for (bit, shift) in [
        (F::CF, 0),
        (F::PF, 2),
        (F::AF, 4),
        (F::ZF, 6),
        (F::SF, 7),
        (F::OF, 11),
    ] {
        if undefined & bit != 0 {
            mask &= !(1 << shift);
        }
    }
    mask
}

/// The flags without a meaning behind `i`, which may leave them all alone.
fn forget(undefined: u32, i: &iced_x86::Instruction) -> u32 {
    let set = if super::ir::conditional_flags(i) {
        0
    } else {
        i.rflags_modified()
    };
    undefined & !set | i.rflags_undefined()
}

struct Reference {
    block: arm::Block,
    ip: u64,
    flags: u64,
}

struct Harness {
    table: Box<Dispatch>,
    pages: Pages,
    image: Image,
    other: Arena,
    module: Image,
}

impl Harness {
    fn new() -> Self {
        // Flat private data mappings. Instruction fetch is separate, so stores
        // cannot invalidate the reference or accidentally modify the test code.
        let image = Image {
            main_len: SIZE,
            permissions: vec![4],
            readonly_end: 0,
            missed: Default::default(),
            pe_hashes: vec![],
            exports: None,
            windows: vec![].into(),
            mem: Arena::new(SIZE, false).unwrap(),
            base: 0,
            entry: IP,
            tls: vec![],
            gs: 0,
            teb: 0,
            tid: 1,
            tls_template: vec![],
            tls_size: 0,
            version: None,
            stack: 768,
            stack_reserve: 0,
            large_addresses: false,
            imports: Default::default(),
            iat: vec![],
            exec: vec![].into(),
        };
        let mut table = Dispatch::new();
        table.sync(&image);
        // The last program parsed decides the mode of the process.
        let module = Image::parse(&crate::tests::pe(&[])).unwrap();
        crate::wow::enable(std::env::var_os("BLACK_DIFF_NARROW").is_some());
        Self {
            table,
            pages: Pages::new(),
            image,
            other: Arena::new(SIZE, false).unwrap(),
            module,
        }
    }

    // Discover the path independently of the optimizer. A short translation is
    // a coverage failure, never a reason to count a smaller case as a pass.
    fn reference(&mut self, p: &Program, count: usize, seed: u64) -> Vec<Reference> {
        let mut path = Vec::new();
        let mut ip = entry();
        let mut undefined = 0;
        let mut decoded = 0;
        while let Some(bytes) = p.fetch(ip) {
            let (_, block) = arm::translate(
                ip,
                &bytes,
                false,
                &mut self.pages,
                &mut self.table,
                &Default::default(),
            )
            .unwrap_or_else(|err| panic!("tier one: {err} {p:02x?}"))
            .next()
            .unwrap();
            let mut next = ip;
            let mut terminal = false;
            for i in Decoder::with_ip(64, &block.bytes, ip, DecoderOptions::NONE) {
                assert!(!i.is_invalid() && !terminal);
                assert!(
                    decoded < count,
                    "tier two stopped before {i} seed={seed:016x} {p:02x?}"
                );
                undefined = forget(undefined, &i);
                decoded += 1;
                next = if i.is_jmp_short_or_near() || (p.taken && i.is_jcc_short_or_near()) {
                    i.near_branch_target()
                } else {
                    terminal = !matches!(
                        i.flow_control(),
                        FlowControl::Next | FlowControl::ConditionalBranch
                    );
                    i.next_ip()
                };
            }
            path.push(Reference {
                block,
                ip,
                flags: flag_mask(undefined),
            });
            if terminal || next <= ip {
                break;
            }
            ip = next;
        }
        assert_eq!(decoded, count, "incomplete path seed={seed:016x} {p:02x?}");
        path
    }

    fn check(&mut self, p: &Program, seed: u64, states: usize, stats: &mut Stats) {
        let start = Instant::now();
        let emit = p.compile();
        stats.compile += start.elapsed();
        stats.x86 += emit.count;
        stats.arm += emit.words.len();
        let path = self.reference(p, emit.count, seed);
        let emit = super::aot::round_trip(&mut self.module, &p.bytes, &emit);
        let start = Instant::now();
        let code = flow::publish_once(&emit);
        stats.publish += start.elapsed();
        let start = Instant::now();
        let mut random = Random(seed ^ 0xbb67_ae85_84ca_a73b);
        for index in 0..states {
            let mut a = random.state(&mut self.image.mem[..SIZE]);
            let mut b = a.clone();
            self.other[..SIZE].copy_from_slice(&self.image.mem[..SIZE]);
            let mut expected = entry();
            let mut mask = !0;
            for step in &path {
                if expected != step.ip {
                    stats.cold += 1;
                    break;
                }
                a.remaining = 1;
                expected = step.block.code.run(&mut a, &mut self.image, &self.table);
                assert_eq!(a.trap, 0, "reference fault at {:#x} {p:02x?}", a.fault);
                mask = step.flags;
            }
            // SAFETY: generated memory operands use only the bounded data,
            // index and stack registers. The arenas outlive both executions.
            let actual = unsafe { code.run(&mut b, self.other[..SIZE].as_mut_ptr()) };
            let context = format_args!("seed={seed:016x} state={index} {p:02x?}");
            assert_eq!(actual, expected, "IP {context}");
            self.compare(&a, &b, mask, context);
        }
        stats.check += start.elapsed();
    }

    /// The guest behind tier one, which has the memory of `image`, and behind
    /// tier two, which has the other one.
    fn compare(&self, a: &Cpu, b: &Cpu, mask: u64, context: std::fmt::Arguments) {
        assert_eq!(b.trap, 0, "tier two trap {context}");
        assert_eq!(b.gpr, a.gpr, "GPR {context}");
        assert_eq!(
            b.flags() & mask,
            a.flags() & mask,
            "RFLAGS mask={mask:x} {context}"
        );
        assert_eq!(b.x87.occupied(), a.x87.occupied(), "x87 {context}");
        assert_eq!(b.x87_control, a.x87_control, "x87 control {context}");
        assert_eq!(b.mxcsr, a.mxcsr, "MXCSR {context}");
        assert_eq!(b.selectors, a.selectors, "selectors {context}");
        if b.ymm != a.ymm {
            for (n, (x, y)) in b.ymm.iter().zip(&a.ymm).enumerate() {
                assert_eq!(x, y, "YMM{n} {context}");
            }
        }
        if self.other[..SIZE] != self.image.mem[..SIZE] {
            let pos = self.other[..SIZE]
                .iter()
                .zip(self.image.mem[..SIZE].iter())
                .position(|(x, y)| x != y)
                .unwrap();
            panic!(
                "memory[{pos:#x}] tier2={:#x} tier1={:#x} {context}",
                self.other[pos], self.image.mem[pos]
            );
        }
    }

    fn alone(&mut self, p: &Program, seed: u64, states: usize, stats: &mut Stats) {
        self.follow(p, seed, states, false, stats);
    }

    fn parallel(&mut self, p: &Program, seed: u64, states: usize, stats: &mut Stats) {
        self.follow(p, seed, states, true, stats);
    }

    /// Run a region as it ships. Wherever it leaves, or faults because it took
    /// an access for aligned, tier one has to get to the same end.
    fn follow(&mut self, p: &Program, seed: u64, states: usize, threads: bool, stats: &mut Stats) {
        let code = shipped(threads, || {
            let emit = p.compile();
            stats.x86 += emit.count;
            stats.arm += emit.words.len();
            flow::publish_once(&super::aot::round_trip(&mut self.module, &p.bytes, &emit))
        });
        let mut blocks = std::collections::HashMap::new();
        let mut finish = |h: &mut Self, cpu: &mut Cpu, mut ip: u64| {
            // Flags that have no meaning at the end, and whether a RET is there.
            let mut last = (0, false);
            while let Some(bytes) = p.fetch(ip).filter(|b| b[0] != 0xcc) {
                let (code, instructions) = blocks.entry(ip).or_insert_with(|| {
                    let none = &Default::default();
                    let mut all =
                        arm::translate(ip, &bytes, false, &mut h.pages, &mut h.table, none)
                            .unwrap_or_else(|err| panic!("tier one: {err} {p:02x?}"));
                    let block = all.next().unwrap().1;
                    let list: Vec<_> = Decoder::with_ip(64, &block.bytes, ip, DecoderOptions::NONE)
                        .into_iter()
                        .collect();
                    (block.code, list)
                });
                for i in instructions {
                    last.0 = forget(last.0, i);
                    last.1 = i.flow_control() == FlowControl::Return;
                }
                cpu.remaining = 1;
                ip = code.run(cpu, &mut h.image, &h.table);
                assert_eq!(cpu.trap, 0, "tier one at {:#x} {p:02x?}", cpu.fault);
            }
            (ip, last)
        };
        let mut random = Random(seed ^ 0xbb67_ae85_84ca_a73b);
        for index in 0..states {
            let mut a = random.state(&mut self.image.mem[..SIZE]);
            let mut b = a.clone();
            self.other[..SIZE].copy_from_slice(&self.image.mem[..SIZE]);
            // SAFETY: as in `check`.
            let ip = unsafe { code.run(&mut b, self.other[..SIZE].as_mut_ptr()) };
            stats.cold += usize::from(p.fetch(ip).is_some());
            if threads && b.trap == 1 && !b.fault.is_multiple_of(8) {
                b.trap = 0;
            }
            let context = format_args!("threads={threads} seed={seed:x} state={index} {p:02x?}");
            assert_eq!(b.trap, 0, "tier two trap at {ip:#x} {context}");
            self.image.mem[..SIZE].swap_with_slice(&mut self.other[..SIZE]);
            let (actual, _) = finish(self, &mut b, ip);
            self.image.mem[..SIZE].swap_with_slice(&mut self.other[..SIZE]);
            let (expected, (undefined, returned)) = finish(self, &mut a, entry());
            assert_eq!(actual, expected, "IP {context}");
            // A caller only finds the four flags that ARM has too.
            let known = if returned { 0x8c1 } else { !0 };
            self.compare(&a, &b, known & flag_mask(undefined), context);
        }
    }
}

#[derive(Default)]
struct Stats {
    x86: usize,
    arm: usize,
    cold: usize,
    compile: Duration,
    publish: Duration,
    check: Duration,
}

/// Compile as for a game: an exit only has the flags that the code behind it
/// reads, nothing counts steps, and there is one thread with a proof about its
/// stack or many without.
fn shipped<T>(threads: bool, f: impl FnOnce() -> T) -> T {
    use super::{SHIPPED, flags::demand::PRUNE, memory, order::PRESUME, with_unbounded};
    PRUNE.set(true);
    SHIPPED.set(true);
    PRESUME.set(threads);
    let stack = if threads { (0, 0) } else { (0, SIZE as u64) };
    let result = crate::tso::with_mode(u8::from(threads), || {
        with_unbounded(!threads, || memory::with_bounds(stack, f))
    });
    PRUNE.set(false);
    SHIPPED.set(false);
    PRESUME.set(false);
    result
}

fn fuzz(seed: u64, cases: usize) {
    fuzz_with(seed, cases, Harness::check);
}

type Check = fn(&mut Harness, &Program, u64, usize, &mut Stats);

fn fuzz_with(seed: u64, cases: usize, check: Check) {
    assert!(cases > 0);
    let mut h = Harness::new();
    let mut stats = Stats::default();
    let mut seeds = Random(seed);
    let regions = cases.div_ceil(STATES);
    let mut skipped = 0;
    for n in 0..regions {
        let seed = if n == 0 { seed } else { seeds.next() };
        let mut r = Random(seed);
        let program = match seed & 15 {
            0..=3 => extended::program(&mut r),
            4..=5 => {
                let pool = super::flags::CASES;
                Program {
                    bytes: pool[(seed >> 8) as usize % pool.len()].to_vec(),
                    taken: seed & 1 != 0,
                }
            }
            _ => r.program(),
        };
        if crate::wow::enabled() && !generate::fits(&program) {
            skipped += 1;
            continue;
        }
        let states = STATES.min(cases - n * STATES);
        check(&mut h, &program, seed, states, &mut stats);
    }
    println!(
        "seed={seed:016x} cases={cases} regions={regions} skipped={skipped} cold_exits={} x86={} arm={} arm/x86={:.3} compile_ns/x86={:.1} publish_ms={} differential_ms={}",
        stats.cold,
        stats.x86,
        stats.arm,
        stats.arm as f64 / stats.x86 as f64,
        stats.compile.as_nanos() as f64 / stats.x86 as f64,
        stats.publish.as_millis(),
        stats.check.as_millis()
    );
    assert!(4 * skipped <= 3 * regions);
}

#[test]
fn the_same_in_32_bits() {
    // The size of a program is a property of the process.
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--test-threads=1", "--include-ignored", "--exact"])
        .args(
            [
                "fuzz_long",
                "control_transfers",
                "exits::every_exit_has_the_flags_its_path_left_out",
                "exits::every_exit_has_the_flags_that_the_code_behind_it_reads",
            ]
            .map(|name| format!("jit2::diff::{name}")),
        )
        .env("BLACK_DIFF_NARROW", "1")
        .env("BLACK_DIFF_CASES", "65536")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("4 passed"), "{text}");
}

#[test]
fn fuzz_ordered() {
    for mode in [1, 2] {
        crate::tso::with_mode(mode, || fuzz(SEED, 8192));
    }
}

#[test]
fn fuzz_shipped() {
    use super::flags::exits::SEEN;
    SEEN.set(Default::default());
    fuzz_with(SEED, 131072, Harness::alone);
    fuzz_with(SEED, 131072, Harness::parallel);
    println!("exits without and with flags to build: {:?}", SEEN.get());
    assert!(SEEN.get()[..5].iter().all(|n| n[1] > 10));
}

#[test]
fn fuzz_fast() {
    fuzz(SEED, 8192);
}

/// On a device a guest address is a host address, and accesses can name the
/// guest register. The code for any base, which works there too, is the
/// reference: the tests above compare it with tier one.
#[test]
fn fuzz_flat() {
    let mut memory = vec![0; SIZE];
    let base = memory.as_ptr() as u64;
    let mut seeds = Random(SEED);
    for mode in 0..=2 {
        let mut words = [0, 0];
        for n in 0..512 {
            let seed = seeds.next();
            let mut r = Random(seed);
            let p = if n & 3 == 0 {
                extended::program(&mut r)
            } else {
                r.program()
            };
            let codes = [false, true].map(|flat| {
                order::set_flat(flat);
                let e = crate::tso::with_mode(mode, || p.compile());
                order::set_flat(false);
                words[usize::from(flat)] += e.words.len();
                flow::publish_once(&e)
            });
            for _ in 0..8 {
                let mut a = r.state(&mut memory);
                a.gpr[4] += base;
                a.gpr[7] += base;
                let mut b = a.clone();
                let before = memory.clone();
                // SAFETY: generated memory operands use only the bounded data,
                // index and stack registers, which point into `memory`.
                let expected = unsafe { codes[0].run(&mut a, std::ptr::null_mut()) };
                let after = memory.clone();
                memory.copy_from_slice(&before);
                let ip = unsafe { codes[1].run(&mut b, std::ptr::null_mut()) };
                let context = format_args!("mode={mode} seed={seed:016x} {p:02x?}");
                assert_eq!((ip, b.trap), (expected, 0), "{context}");
                assert_eq!(b.gpr, a.gpr, "{context}");
                assert_eq!(b.flags(), a.flags(), "{context}");
                assert_eq!(b.ymm, a.ymm, "{context}");
                assert_eq!(b.x87.occupied(), a.x87.occupied(), "{context}");
                assert!(memory == after, "memory {context}");
            }
        }
        assert!(words[1] < words[0], "{words:?}");
    }
}

#[test]
#[ignore = "20M differential cases on ARM64"]
fn fuzz_long() {
    let cases = std::env::var("BLACK_DIFF_CASES").map_or(20_000_000, |v| v.parse().unwrap());
    let seed = std::env::var("BLACK_DIFF_SEED").map_or(SEED, |v| {
        u64::from_str_radix(v.trim_start_matches("0x"), 16).unwrap()
    });
    fuzz(seed, cases);
    fuzz_with(seed, cases, Harness::alone);
    fuzz_with(seed, cases, Harness::parallel);
}

#[test]
fn control_transfers() {
    let mut h = Harness::new();
    for bytes in [
        &[0xe8, 0x20, 0, 0, 0][..], // call rel32
        &[0xff, 0xd1],              // call rcx
        // mov ecx,0x2000; call rcx
        &[0xb9, 0, 0x20, 0, 0, 0xff, 0xd1],
        &[0xff, 0x17],                // call [rdi]
        &[0xff, 0xe0],                // jmp rax
        &[0xc3],                      // ret
        &[0xc2, 0x10, 0],             // ret 16
        &[0xeb, 1, 0xcc, 0x89, 0xc1], // jmp over a cold instruction
        &[0xff, 0xc9, 0x75, 0xfc],    // dec ecx / jnz back to entry
    ] {
        let p = Program {
            bytes: bytes.to_vec(),
            taken: true,
        };
        h.check(&p, SEED, STATES, &mut Stats::default());
    }
}

#[test]
fn compare_hot_and_cold_exits() {
    let mut h = Harness::new();
    for taken in [true, false] {
        let mut bytes = vec![0x48, 0x39, 0xc8, 0x72]; // cmp rax,rcx / jb
        if taken {
            bytes.extend([1, 0xcc]);
        } else {
            bytes.push(32);
        }
        // Only the selected path should update memory and overwrite flags.
        bytes.extend([0x48, 0x01, 0x17]); // add [rdi],rdx
        let mut stats = Stats::default();
        h.check(&Program { bytes, taken }, SEED, STATES, &mut stats);
        assert!((1..STATES).contains(&stats.cold));
    }
}

#[test]
fn compile_bench() {
    let mut h = Harness::new();
    for (name, bytes) in [
        (
            "integer",
            &[
                0x48, 0x01, 0xd8, // add rax,rbx
                0x48, 0x31, 0xc2, // xor rdx,rax
                0x48, 0x8d, 0x04, 0x50, // lea rax,[rax+rdx*2]
                0x48, 0x29, 0xd3, // sub rbx,rdx
                0x48, 0x01, 0xd9, // add rcx,rbx
                0x48, 0x39, 0xc1, // cmp rcx,rax
                0x48, 0x0f, 0x42, 0xd0, // cmovb rdx,rax
            ][..],
        ),
        (
            "memory",
            &[
                0x48, 0x8b, 0x04, 0xf7, // mov rax,[rdi+rsi*8]
                0x48, 0x03, 0x47, 8, // add rax,[rdi+8]
                0x48, 0x89, 0x47, 16, // mov [rdi+16],rax
                0x48, 0x8b, 0x57, 16, // mov rdx,[rdi+16]
            ],
        ),
        (
            "audio",
            &[
                0x0f, 0x10, 0x07, // movups xmm0,[rdi]
                0x0f, 0x59, 0xc1, // mulps xmm0,xmm1
                0x0f, 0x58, 0xc2, // addps xmm0,xmm2
                0x66, 0x0f, 0x5b, 0xc0, // cvtps2dq xmm0,xmm0
                0x66, 0x0f, 0x6b, 0xc3, // packssdw xmm0,xmm3
                0x0f, 0x11, 0x47, 16, // movups [rdi+16],xmm0
            ],
        ),
    ] {
        let p = Program {
            bytes: bytes.to_vec(),
            taken: false,
        };
        let mut stats = Stats::default();
        h.check(&p, SEED, STATES, &mut stats);
        // Warm compiler only. Exclude publication, execution and validation.
        let start = Instant::now();
        const REPS: usize = 512;
        for _ in 0..REPS {
            std::hint::black_box(p.compile());
        }
        let elapsed = start.elapsed();
        println!(
            "{name} x86={} arm={} arm/x86={:.3} compile_ns/x86={:.1}",
            stats.x86,
            stats.arm,
            stats.arm as f64 / stats.x86 as f64,
            elapsed.as_nanos() as f64 / (REPS * stats.x86) as f64
        );
    }
}
