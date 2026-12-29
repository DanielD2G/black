use super::*;
use iced_x86::Mnemonic as M;

#[path = "differential/x87.rs"]
mod x87;

#[test]
fn system_and_integer() {
    let mut h = Harness::new();
    for bytes in [
        &b"\x9c\x48\x01\xd1\x9d\x9f"[..],
        b"\x66\x9c\x48\x01\xd1\x66\x9d\x9e",
        b"\x8c\xd8\x8e\xd8\x8c\x47\x04\x8e\x47\x04",
        b"\x0f\xae\x1f\x0f\xae\x17",
        b"\xc8\x20\x00\x00\xc9",
        b"\x66\xc8\x00\x00\x00",
        b"\xf3\x48\x0f\xbd\xc2",
        b"\xf3\x0f\xbc\xc1",
        b"\x66\xf3\x0f\xb8\xc1",
        b"\x48\x0f\x38\xf0\x07\x66\x0f\x38\xf1\x47\x08",
        b"\xc4\xe2\xf0\xf2\xc2",
        b"\xc4\xe2\xf0\xf7\xc2",
        b"\xc4\xe2\xf0\xf5\xc2",
        b"\xc4\xe2\xf3\xf5\xc2",
        b"\xc4\xe2\xf2\xf5\xc2",
        b"\xc4\xe2\xf3\xf6\xc2",
        b"\xc4\xe2\xf1\xf7\xc2",
        b"\xc4\xe2\xf3\xf7\xc2",
        b"\xc4\xe2\xf2\xf7\xc2",
        b"\xc4\xe3\xfb\xf0\xc1\x3f",
    ] {
        h.check(
            &Program {
                bytes: bytes.to_vec(),
                taken: false,
            },
            SEED,
            STATES,
            &mut Stats::default(),
        );
    }
}

#[test]
fn cpuid_matches_vm() {
    let program = Program {
        bytes: vec![0x0f, 0xa2],
        taken: false,
    };
    let code = flow::publish_once(&program.compile());
    for leaf in [0, 1, 2, 4, 7, 11, 13, 0x80000000, 0x80000001, u32::MAX] {
        for sub in [0, 1, 2, 3, 0x1234] {
            for avx in [true, false] {
                let mut cpu = Cpu {
                    processor: 3,
                    avx,
                    ..Cpu::default()
                };
                cpu.gpr[0] = u64::from(leaf) | 1 << 60;
                cpu.gpr[1] = u64::from(sub) | 1 << 48;
                cpu.set_flags(0xad5);
                let flags = cpu.flags();
                // SAFETY: CPUID has no guest memory operands.
                assert_eq!(unsafe { code.run(&mut cpu, std::ptr::null_mut()) }, IP + 2);
                let g = cpu.gpr;
                assert_eq!(
                    [g[0], g[3], g[1], g[2]],
                    crate::vm::cpuid_result(leaf, sub, 3, avx).map(u64::from),
                    "{leaf} {sub} {avx}"
                );
                assert_eq!(cpu.flags(), flags);
            }
        }
    }
}

// VEX.128/256 forms with independent destination and sources. Inverted
// R/vvvv/B fields make both the high registers and all alias cases reachable.
pub(super) fn program(r: &mut Random) -> Program {
    let mut bytes = Vec::new();
    if r.next() & 3 == 0 {
        // Signed words keep arithmetic exact for every memory bit pattern.
        // Round trip through m64fp, repeat with both pop and non-pop forms.
        for _ in 0..1 + r.next() % 3 {
            let offset = r.next() as u8 & 63;
            bytes.extend([0xdf, 0x47, offset, 0xdf, 0x47, offset + 2]);
            bytes.extend(if r.next() & 1 == 0 {
                [0xde, 0xc1]
            } else {
                [0xde, 0xc9]
            });
            bytes.extend([0xdd, 0x5f, 80, 0xdd, 0x47, 80, 0xdb, 0x5f, 88]);
        }
        return Program {
            bytes,
            taken: false,
        };
    }
    for _ in 0..4 + r.next() % 14 {
        let x = r.next() as u32;
        let d = (x & 15) as u8;
        let a = ((x >> 4) & 15) as u8;
        let b = ((x >> 8) & 15) as u8;
        let wide = (x >> 12) & 1 != 0;
        let memory = x & 8192 != 0;
        let prefix = u8::from(wide) << 2;
        let w = ((x >> 8) & 128) as u8;
        let kind = r.next() % 12;
        let (map, pp, opcode) = match kind {
            0..=3 => (
                1,
                if wide {
                    (x >> 16) as u8 & 1
                } else {
                    (x >> 16) as u8 & 3
                },
                [0x58, 0x59, 0x5c, 0x5e][(x >> 18) as usize & 3],
            ),
            4 => (
                1,
                1,
                [0xd4, 0xfe, 0xfc, 0xfd, 0xf8, 0xf9, 0xfa, 0xfb][(x >> 16) as usize & 7],
            ),
            5 => (1, 1, [0xdb, 0xdf, 0xeb, 0xef][(x >> 16) as usize & 3]),
            6 => (
                1,
                1,
                [0x60, 0x61, 0x62, 0x63, 0x68, 0x69, 0x6a, 0x6b][(x >> 16) as usize & 7],
            ),
            7 => (2, 1, [0, 0x29, 0x37, 0x40][(x >> 16) as usize & 3]),
            8..=9 => (
                2,
                1 | w,
                0x98 + ((x >> 16) % 3) as u8 * 16
                    + ((x >> 18) as u8 & 6)
                    + u8::from(!wide && x & 0x100000 != 0),
            ),
            10 => (1, 0, 0xc6),
            _ => {
                bytes.extend([0xc5, 0xf8 | prefix, 0x10, 0x07 | ((d & 7) << 3)]);
                bytes.extend([0xc5, 0xf8 | prefix, 0x11, 0x47 | ((d & 7) << 3), 32]);
                continue;
            }
        };
        let rm = if memory { 7 } else { b };
        bytes.extend([
            0xc4,
            map | 0x40 | ((!d & 8) << 4) | ((!rm & 8) << 2),
            pp | prefix | (!a & 15) << 3,
            opcode,
            if memory { 7 } else { 0xc0 | b & 7 } | ((d & 7) << 3),
        ]);
        if opcode == 0xc6 {
            bytes.push((x >> 24) as u8);
        }
    }
    Program {
        bytes,
        taken: false,
    }
}

#[test]
fn vex_regions() {
    let mut h = Harness::new();
    let mut seeds = Random(SEED);
    let mut stats = Stats::default();
    for _ in 0..160 {
        let seed = seeds.next();
        h.check(&program(&mut Random(seed)), seed, STATES, &mut stats);
    }
}

#[test]
fn vector_transfers_and_conversions() {
    let mut h = Harness::new();
    for bytes in [
        &b"\xc5\xf8\x77"[..],
        b"\xc5\xfc\x77",
        b"\x0f\x50\xc0\x66\x0f\x50\xc9\x66\x0f\xd7\xd3",
        b"\x66\x0f\x38\x14\xc1\x66\x0f\x38\x15\xca",
        b"\xc4\xe3\x75\x4a\xc2\x00\xc4\xe3\x7d\x4c\xc9\x20",
        b"\x66\x0f\x38\x1e\xc1\xc4\xe2\x7d\x1c\xc9",
        b"\xc5\xf2\x10\xc0\xc5\xf3\x10\xd1",
        b"\xc5\xfa\x10\x07\xc5\xfb\x11\x47\x08",
        b"\xc4\xe1\xf2\x2a\xc2\xc5\xfa\x2c\xc8",
        b"\xc4\xe2\x7d\x18\x07\xc4\xe2\x7d\x19\x0f",
        b"\xc4\xe3\x7d\x19\xc0\x01\xc4\xe3\x75\x18\xc0\x01",
        b"\xc5\xfc\x5b\xd0\xc5\xfd\x5b\xc2",
        b"\xc5\xfc\x5a\xc0\xc5\xfd\x5a\xc0",
        b"\xc4\xe2\x7d\x31\xc0\xc4\xe2\x7d\x32\xd1",
        b"\xc4\xe2\x7d\x13\xc0\xc4\xe3\x7d\x1d\xc0\x02",
        b"\xc4\xe3\x79\x1d\x07\x03\xc4\xe2\x79\x13\x17",
        b"\xc5\xfa\x5a\xc1\xc5\xf3\x5a\xc0",
        b"\xc5\xfa\x51\xc1\xc5\xf9\x2e\xc1",
        b"\xc5\xfd\x72\xe1\x09\xc5\xf5\x73\xd8\x05",
        b"\xc5\xf5\xd2\xc2\xc5\xfd\xd7\xc0",
        b"\xc5\xfc\x50\xc0\xc5\xfd\x50\xc9",
        b"\xc5\xf4\xc2\xc0\x08\xc5\xf3\xc2\xc0\x0d",
        b"\xc4\xe2\x7d\x9a\xc0\xc4\xe2\x7d\x96\xc0",
    ] {
        h.check(
            &Program {
                bytes: bytes.to_vec(),
                taken: false,
            },
            SEED,
            STATES,
            &mut Stats::default(),
        );
    }
}

#[test]
fn cold_x87_and_packed_operations() {
    let mut h = Harness::new();
    for bytes in [
        &b"\xd9\xe8\xdf\x07\xd9\xf8\xdf\xe0\xdb\xe2"[..],
        b"\xd9\xe8\xd8\x17\xde\x1f",
        b"\xd9\xe8\xda\x27\xde\x0f\xda\x37\xd9\xe8\xdb\xe9",
        b"\xd9\xe8\x66\xd9\x37\xd9\x77\x10",
        b"\xd9\x3f\xd9\x2f\x9b",
        b"\x48\x83\xe7\xf0\x0f\xae\x07",
        b"\x44\x0f\x51\xe9\x66\x44\x0f\x51\xd1",
        b"\x66\x0f\xf6\x07\x66\x0f\x3a\x0f\xc1\x09",
        b"\x0f\x28\x07\x0f\x53\xc8\x0f\x29\x4f\x10",
    ] {
        h.check(
            &Program {
                bytes: bytes.to_vec(),
                taken: false,
            },
            SEED,
            STATES,
            &mut Stats::default(),
        );
    }
}

#[test]
fn x87_and_mmx() {
    let mut h = Harness::new();
    for bytes in [
        &b"\x0f\x6f\x07\x0f\x6f\xc8\x0f\x7f\x4f\x08\x0f\x77"[..],
        b"\x48\x0f\x6e\xc0\x48\x0f\x7e\xc1",
        b"\xdb\x2f\xdb\x7f\x10",
        b"\xd9\xe8\xdd\xc0\xd9\xf7\xd9\xf6",
        b"\xd9\xe8\xd9\xee\xde\xc1\xd9\x1f",
        b"\xdb\x07\xdd\x5f\x08\xdd\x47\x08\xd8\xc0\xdf\x7f\x10",
        b"\xdf\x2f\xd9\xc0\xdd\xd9",
        b"\xdf\x07\xd9\x5f\x08\xd9\x47\x08\xd8\x4f\x08\xdb\x5f\x10",
    ] {
        h.check(
            &Program {
                bytes: bytes.to_vec(),
                taken: false,
            },
            SEED,
            STATES,
            &mut Stats::default(),
        );
    }
}

#[test]
fn pause_budget_and_rotation() {
    let p = Program {
        bytes: vec![0xf3, 0x90],
        taken: false,
    };
    let code = flow::publish_once(&p.compile());
    for pause_switch in [false, true] {
        let mut cpu = Cpu {
            pause_switch,
            remaining: 7,
            ..Cpu::default()
        };
        // SAFETY: no guest memory operand.
        let next = unsafe { code.run(&mut cpu, std::ptr::null_mut()) };
        assert_eq!(
            (next, cpu.trap, cpu.remaining),
            (IP + 2, if pause_switch { 4 } else { 0 }, 7)
        );
    }
}

#[test]
fn x87_exceptions_leave_before_the_instruction() {
    let p = Program {
        bytes: vec![0xd8, 0xc0],
        taken: false,
    };
    let code = flow::publish_once(&p.compile());
    for control in [0x37f, 0x27f, 0x27e, 0x37b] {
        // The empty stack is what the first two stop at.
        let mut cpu = Cpu {
            x87_control: control,
            ..Cpu::default()
        };
        if control & 0x3f != 0x3f {
            cpu.x87.used = 1;
        }
        let mut before = cpu.clone();
        before.trap = 1;
        // SAFETY: no guest memory operand.
        let next = unsafe { code.run(&mut cpu, std::ptr::null_mut()) };
        assert_eq!(next, IP);
        assert_eq!(cpu, before);
    }
}

// Reproduce the upper-half policy on ARM64 with
// cargo test --locked --profile iterate --lib upper_half_bench -- --ignored --nocapture
#[test]
#[ignore = "paired ARM64 dependency-chain measurement"]
fn upper_half_bench() {
    use crate::jit2::{ExitKind, extended::emit};
    const COUNT: usize = 64;
    const REPS: u64 = 50_000;
    let mut decoder = Decoder::with_ip(64, b"\xc5\xfd\xd4\xc1", IP, DecoderOptions::NONE);
    let i = decoder.decode(); // vpaddq ymm0,ymm0,ymm1
    let mut baseline = Emit::default();
    let mut chained = Emit::default();
    let mut single = Emit::default();
    assert!(emit(&mut single, &i, 0));
    let start = Instant::now();
    for _ in 0..COUNT {
        assert!(emit(&mut chained, &i, 0));
        baseline.words.extend_from_slice(&single.words);
    }
    let compile = start.elapsed();
    for e in [&mut baseline, &mut chained] {
        e.exit(ExitKind::Direct(i.next_ip()), None);
    }
    let start = Instant::now();
    let code = [flow::publish_once(&baseline), flow::publish_once(&chained)];
    let publish = start.elapsed();
    let mut samples = [Vec::new(), Vec::new()];
    for pair in 0..10 {
        for variant in [pair & 1, 1 - (pair & 1)] {
            let mut cpu = Cpu::default();
            cpu.ymm[1] = [1, 2, 3, 4];
            let start = Instant::now();
            for _ in 0..REPS {
                // SAFETY: register-only arithmetic and a fixed direct exit.
                unsafe {
                    code[variant].run(&mut cpu, std::ptr::null_mut());
                }
            }
            let elapsed = start.elapsed();
            assert_eq!(cpu.ymm[0], cpu.ymm[1].map(|x| x * REPS * COUNT as u64));
            if pair > 0 {
                samples[variant].push(elapsed.as_nanos());
            }
        }
    }
    let [reload, reuse] = samples.map(|mut v| {
        v.sort_unstable();
        v[v.len() / 2] as f64 / (COUNT as f64 * REPS as f64)
    });
    println!(
        "vpaddq chain={COUNT} compile_us={} publish_us={} reload_words={} reuse_words={} reload_ns/op={reload:.3} reuse_ns/op={reuse:.3}",
        compile.as_micros(),
        publish.as_micros(),
        baseline.words.len(),
        chained.words.len()
    );
}

#[test]
fn x87_rounding_direction_and_precision() {
    let mut h = Harness::new();
    for value in [
        0.1f64,
        -0.1,
        1.5,
        -2.5,
        3.75,
        -3.75,
        1.0 + f64::EPSILON,
        123.456789,
    ] {
        for tail in [
            &b"\xdb\x5f\x08"[..], // FISTP
            b"\xd9\x5f\x08",      // FSTP single
            b"\xd9\xe8\xde\xc1",  // FADDP
            b"\xdc\x0f",          // FMUL
        ] {
            let mut bytes = vec![0x48, 0xb8];
            bytes.extend(value.to_le_bytes());
            bytes.extend([0x48, 0x89, 7, 0xdd, 7]);
            bytes.extend(tail);
            h.check(
                &Program {
                    bytes,
                    taken: false,
                },
                SEED,
                STATES,
                &mut Stats::default(),
            );
        }
    }
}

#[test]
fn packed_counts_and_lane_aliases() {
    let mut h = Harness::new();
    for bytes in [
        &b"\x66\x0f\xf2\xc1\x66\x0f\xe2\xca"[..],
        b"\x66\x0f\xc5\xc1\x07\x66\x0f\xc4\xc8\x01",
        b"\xc4\xe3\x71\x22\xc0\x03\xc4\xe3\x79\x16\x07\x03",
        b"\xc4\xe3\x75\x46\xc0\x20\xc4\xe3\x7d\x06\xc1\x81",
        b"\xc4\xe2\x75\x04\xc0\xc4\xe2\x7d\x0b\xc1",
        b"\x66\x0f\x38\x04\xc1\x66\x0f\x38\x09\xca",
        b"\xc4\xe2\x75\x47\xc0\xc4\xe2\xfd\x45\xc1",
    ] {
        h.check(
            &Program {
                bytes: bytes.to_vec(),
                taken: false,
            },
            SEED,
            STATES,
            &mut Stats::default(),
        );
    }
}

#[test]
fn retry_keeps_registers_flags_and_split_stores_intact() {
    for bytes in [
        &b"\x8e\xdb"[..],    // mov ds,bx with an invalid selector
        b"\xd8\xc0",         // fadd st,st with an empty stack
        b"\xc5\xfc\x11\x07", // vmovups [rdi],ymm0 across a page
        b"\xdb\x7f\x0c",     // fstp m80fp across a page
    ] {
        let mut p = Program {
            bytes: vec![0x39, 0xc0],
            taken: false,
        };
        if bytes[0] == 0xdb {
            p.bytes.extend([0xd9, 0xe8]);
        }
        let retry = IP + p.bytes.len() as u64;
        p.bytes.extend(bytes);
        p.bytes.extend([0x31, 0xff]);
        let code = flow::publish_once(&p.compile());
        let mut cpu = Cpu {
            x87_control: 0x27f,
            ..Cpu::default()
        };
        cpu.gpr[3] = 0xffff;
        cpu.gpr[7] = 4080;
        cpu.ymm[0] = [10, 11, 12, 13];
        let mut mem = [0xa5; 8192];
        // SAFETY: both sides of the boundary are inside this test's array.
        let next = unsafe { code.run(&mut cpu, mem.as_mut_ptr()) };
        assert_eq!(
            (next, cpu.flags(), cpu.gpr[7]),
            (retry, 0x246, 4080),
            "{p:02x?}"
        );
        assert!(mem.iter().all(|&b| b == 0xa5));
        if bytes[0] == 0xdb {
            assert_eq!(cpu.x87.used, 0x80);
        }
    }
}

#[test]
fn aes_with_aliased_and_aligned_keys() {
    if !std::arch::is_aarch64_feature_detected!("aes") {
        return;
    }
    let mut h = Harness::new();
    for bytes in [
        &b"\x66\x0f\x38\xdc\xc1\x66\x0f\x3a\xdf\xc9\x01"[..],
        b"\x48\x83\xe7\xf0\x66\x0f\x38\xdc\x37\x66\x0f\x38\xdd\xf6",
        b"\x48\x83\xe7\xf0\x66\x0f\x38\xde\x07\x66\x0f\x38\xdf\xc0\x66\x0f\x38\xdb\x3f",
    ] {
        h.check(
            &Program {
                bytes: bytes.to_vec(),
                taken: false,
            },
            SEED,
            STATES,
            &mut Stats::default(),
        );
    }
}

// Every form with registers, aliased and not, and with a vector in memory.
#[test]
fn packed_fragments_on_scratch_registers() {
    let mut h = Harness::new();
    let mut check = |bytes: Vec<u8>, direct: bool| {
        let i = Decoder::with_ip(64, &bytes, IP, DecoderOptions::NONE).decode();
        assert_eq!(i.len(), bytes.len(), "{i} {bytes:02x?}");
        assert_eq!(
            crate::jit2::extended::cold::is_direct(&i),
            direct,
            "{i} {bytes:02x?}"
        );
        let mut program = Program {
            bytes,
            taken: false,
        };
        // The flags have to survive too.
        program
            .bytes
            .splice(0..0, [0x48, 0x83, 0xe7, 0xf0, 0x48, 0x01, 0xd1]); // and rdi,-16
        h.check(&program, SEED, STATES, &mut Stats::default());
    };
    // Map, prefix, opcode, W, immediate, lengths and whether vvvv is a source.
    for (map, pp, op, w, imm, lengths, two) in [
        (1, 3, 0xd0, 0, false, 0..2, true), // vaddsubps
        (1, 1, 0xd0, 0, false, 0..2, true), // vaddsubpd
        (1, 1, 0xf6, 0, false, 0..2, true), // vpsadbw
        (2, 1, 0x0c, 0, false, 0..2, true), // vpermilps
        (2, 1, 0x0d, 0, false, 0..2, true), // vpermilpd
        (3, 1, 0x04, 0, true, 0..2, false), // vpermilps
        (3, 1, 0x05, 0, true, 0..2, false), // vpermilpd
        (3, 1, 0x0c, 0, true, 0..2, true),  // vblendps
        (3, 1, 0x0d, 0, true, 0..2, true),  // vblendpd
        (3, 1, 0x0e, 0, true, 0..2, true),  // vpblendw
        (3, 1, 0x02, 0, true, 0..2, true),  // vpblendd
        (3, 1, 0x0f, 0, true, 0..2, true),  // vpalignr
        (3, 1, 0x40, 0, true, 0..2, true),  // vdpps
        (2, 1, 0x16, 0, false, 1..2, true), // vpermps
        (2, 1, 0x36, 0, false, 1..2, true), // vpermd
        (3, 1, 0x00, 1, true, 1..2, false), // vpermq
        (3, 1, 0x01, 1, true, 1..2, false), // vpermpd
    ] {
        for l in lengths {
            for (d, a, b) in [
                (0, 1, Some(2)),
                (1, 1, Some(2)),
                (2, 1, Some(2)),
                (3, 3, Some(3)),
                (4, 5, None),
                (5, 5, None),
            ] {
                for value in [0x1bu8, 0xe4, 0x90, 0x0f, 0xf1] {
                    let v = if two { !a & 15 } else { 15 };
                    let rm = b.map_or(7, |b: u8| 0xc0 | b); // [rdi]
                    let mut bytes = vec![
                        0xc4,
                        0xe0 | map,
                        w << 7 | v << 3 | l << 2 | pp,
                        op,
                        rm | d << 3,
                    ];
                    bytes.extend(imm.then_some(value));
                    let i = Decoder::with_ip(64, &bytes, IP, DecoderOptions::NONE).decode();
                    let direct = crate::jit2::extended::cold::is_direct(&i);
                    check(bytes, direct);
                    if !direct && value == 0x1b {
                        println!("slow {i}");
                    }
                    if !imm {
                        break;
                    }
                }
            }
        }
    }
    for (bytes, two) in [
        (&b"\xf2\x0f\xd0"[..], false), // addsubps
        (b"\x66\x0f\xd0", false),      // addsubpd
        (b"\x66\x0f\xf6", false),      // psadbw
        (b"\x66\x0f\x38\x01", false),  // phaddw
        (b"\x66\x0f\x38\x02", false),  // phaddd
        (b"\x66\x0f\x38\x03", false),  // phaddsw
        (b"\x66\x0f\x3a\x0e", true),   // pblendw
        (b"\x66\x0f\x3a\x0f", true),   // palignr
        (b"\x66\x0f\x3a\x21", true),   // insertps
        (b"\x66\x0f\x3a\x40", true),   // dpps
        (b"\x66\x0f\x3a\x41", true),   // dppd
        (b"\x66\x0f\x3a\x0c", true),   // blendps
        (b"\x66\x0f\x3a\x0d", true),   // blendpd
        (b"\x66\x0f\x3a\x42", true),   // mpsadbw
        (b"\xf2\x0f\x7d", false),      // hsubps
        (b"\x66\x0f\x7d", false),      // hsubpd
        (b"\x66\x0f\x38\x05", false),  // phsubw
        (b"\x66\x0f\x38\x06", false),  // phsubd
        (b"\x66\x0f\x38\x07", false),  // phsubsw
        (b"\x66\x0f\x38\x41", false),  // phminposuw
        (b"\x0f\x38\xc8", false),      // sha1nexte
        (b"\x0f\x38\xcb", false),      // sha256rnds2
        (b"\xf2\x0f\x12", false),      // movddup
        (b"\xf3\x0f\x52", false),      // rsqrtss
    ] {
        // [rdi] is the last one.
        for modrm in [0xc1u8, 0xc0, 0xd3, 0x0f] {
            for value in [0x05u8, 0x5a, 0x90, 0xf1, 0x7f, 0x0f, 0x33, 0xfe] {
                let mut bytes = bytes.to_vec();
                bytes.push(modrm);
                bytes.extend(two.then_some(value));
                let i = Decoder::with_ip(64, &bytes, IP, DecoderOptions::NONE).decode();
                let direct = crate::jit2::extended::cold::is_direct(&i);
                if !direct {
                    println!("slow {i}");
                }
                check(bytes, direct);
            }
        }
    }
}

// A trace ends at an instruction that only the baseline has, and the way there and
// back costs a hundred times the instruction. One HSUBPS took half of the
// processor in Cyberpunk 2077.
#[test]
fn packed_operations_of_the_baseline_stay_in_the_trace() {
    let mut missing = std::collections::BTreeSet::new();
    let mut count = 0;
    for map in 1..=3u8 {
        for prefix in [None, Some(0x66), Some(0xf3), Some(0xf2)] {
            for op in 0..=255u8 {
                for modrm in [0xca, 0x0f] {
                    let mut bytes: Vec<u8> = prefix.into_iter().collect();
                    bytes.push(0x0f);
                    bytes.extend([None, Some(0x38), Some(0x3a)][usize::from(map) - 1]);
                    bytes.extend([op, modrm, 0x05]);
                    let i = Decoder::with_ip(64, &bytes, IP, DecoderOptions::NONE).decode();
                    if i.is_invalid()
                        || i.op0_register().is_mm()
                        || i.op1_register().is_mm()
                        || !(i.op0_register().is_xmm() || i.op1_register().is_xmm())
                        // CPUID has no SSE4a, and the last one is for streaming single bytes.
                        || matches!(i.mnemonic(), M::Extrq | M::Insertq | M::Maskmovdqu)
                        || !crate::arm::fragment::vector(&i)
                    {
                        continue;
                    }
                    count += 1;
                    if !Emit::default().select(&i, 0, false) {
                        missing.insert(i.to_string());
                    }
                }
            }
        }
    }
    println!("{count} forms");
    assert!(missing.is_empty(), "{missing:#?}");
}
