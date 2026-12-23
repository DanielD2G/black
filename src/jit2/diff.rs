//! One publication per path, many independent initial states. Reproduce a
//! failure with BLACK_DIFF_SEED=<region seed in hex> BLACK_DIFF_CASES=64
//! cargo test --locked --profile iterate --lib jit2::diff::fuzz_long -- --ignored --nocapture
#![cfg(test)]

#[path = "extended/differential.rs"]
mod extended;
mod generate;

use super::{Emit, compile, flow};
use crate::{
    arm,
    native::{Cpu, Dispatch, Pages},
    pe::{Image, arena::Arena},
};
use generate::Random;
use iced_x86::{Decoder, DecoderOptions, FlowControl, RflagsBits as F};
use std::time::{Duration, Instant};

const IP: u64 = 0x1_4000_1000;
const SIZE: usize = 1024;
const SEED: u64 = 0x6a09_e667_f3bc_c909;
const STATES: usize = 64;

#[derive(Debug)]
struct Program {
    bytes: Vec<u8>,
    taken: bool,
}

impl Program {
    fn fetch(&self, ip: u64) -> Option<Vec<u8>> {
        let bytes = self.bytes.get(ip.checked_sub(IP)? as usize..)?;
        (!bytes.is_empty()).then(|| bytes.to_vec())
    }

    fn compile(&self) -> Emit {
        compile(IP, |ip| self.fetch(ip), |_, _| self.taken)
            .unwrap_or_else(|| panic!("tier two rejected {self:02x?}"))
    }
}

// Cpu::flags() materializes the guest flags. iced uses a different numbering.
// Only suppress architecturally undefined results until the next definition.
fn flag_mask(undefined: u32) -> u64 {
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
            imports: Default::default(),
            iat: vec![],
            exec: vec![].into(),
        };
        let mut table = Dispatch::new();
        table.sync(&image);
        Self {
            table,
            pages: Pages::new(),
            image,
            other: Arena::new(SIZE, false).unwrap(),
            module: Image::parse(&crate::tests::pe(&[])).unwrap(),
        }
    }

    // Discover the path independently of the optimizer. A short translation is
    // a coverage failure, never a reason to count a smaller case as a pass.
    fn reference(&mut self, p: &Program, count: usize, seed: u64) -> Vec<Reference> {
        let mut path = Vec::new();
        let mut ip = IP;
        let mut undefined = 0;
        let mut decoded = 0;
        while ip < IP + p.bytes.len() as u64 {
            let bytes = &p.bytes[(ip - IP) as usize..];
            let (_, block) = arm::translate(
                ip,
                bytes,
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
                undefined = (undefined & !i.rflags_modified()) | i.rflags_undefined();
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
            let mut expected = IP;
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
            assert_eq!(b.trap, 0, "tier two trap {context}");
            assert_eq!(b.gpr, a.gpr, "GPR {context}");
            assert_eq!(
                b.flags() & mask,
                a.flags() & mask,
                "RFLAGS mask={mask:x} {context}"
            );
            assert_eq!(b.x87, a.x87, "x87 {context}");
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
        stats.check += start.elapsed();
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

fn fuzz(seed: u64, cases: usize) {
    assert!(cases > 0);
    let mut h = Harness::new();
    let mut stats = Stats::default();
    let mut seeds = Random(seed);
    let regions = cases.div_ceil(STATES);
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
        h.check(&program, seed, STATES.min(cases - n * STATES), &mut stats);
    }
    println!(
        "seed={seed:016x} cases={cases} regions={regions} cold_exits={} x86={} arm={} arm/x86={:.3} compile_ns/x86={:.1} publish_ms={} differential_ms={}",
        stats.cold,
        stats.x86,
        stats.arm,
        stats.arm as f64 / stats.x86 as f64,
        stats.compile.as_nanos() as f64 / stats.x86 as f64,
        stats.publish.as_millis(),
        stats.check.as_millis()
    );
}

#[test]
fn fuzz_ordered() {
    for mode in [1, 2] {
        crate::tso::with_mode(mode, || fuzz(SEED, 8192));
    }
}

#[test]
fn fuzz_fast() {
    fuzz(SEED, 8192);
}

#[test]
#[ignore = "20M differential cases on ARM64"]
fn fuzz_long() {
    let cases = std::env::var("BLACK_DIFF_CASES").map_or(20_000_000, |v| v.parse().unwrap());
    let seed = std::env::var("BLACK_DIFF_SEED").map_or(SEED, |v| {
        u64::from_str_radix(v.trim_start_matches("0x"), 16).unwrap()
    });
    fuzz(seed, cases);
}

#[test]
fn control_transfers() {
    let mut h = Harness::new();
    for bytes in [
        &[0xe8, 0x20, 0, 0, 0][..],   // call rel32
        &[0xff, 0xd1],                // call rcx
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
