use super::*;
use crate::{
    jit2::{ExitKind, flow},
    native::Cpu,
};
use iced_x86::{Decoder, DecoderOptions};

const IP: u64 = 0x1000;

fn select(bytes: &[u8], live: u32) -> Emit {
    let mut e = Emit::default();
    for i in Decoder::with_ip(64, bytes, IP, DecoderOptions::NONE) {
        e.ip = i.ip();
        assert!(emit(&mut e, &i, live & i.rflags_modified()), "{i:?}");
        e.count += 1;
    }
    e
}

fn code(bytes: &[u8]) -> flow::Published {
    let mut e = select(bytes, !0);
    e.exit(ExitKind::Direct(IP + bytes.len() as u64), None);
    flow::publish_once(&e)
}

fn run(block: &flow::Published, cpu: &mut Cpu, mem: &mut [u64; 16]) -> u64 {
    // All guest memory operands in these tests are within the aligned buffer.
    unsafe { block.run(cpu, mem.as_mut_ptr().cast()) }
}

fn reg(block: &flow::Published, cpu: &mut Cpu) {
    assert_ne!(run(block, cpu, &mut [0; 16]), IP);
}

#[test]
fn byte_alu_all_inputs_including_carry_and_high_registers() {
    for op in [0x00, 0x10, 0x18, 0x28, 0x38] {
        let block = code(&[op, 0xdc]); // AH, BL
        let mut cpu = Cpu::default();
        for x in 0..=255u64 {
            for y in 0..=255u64 {
                for c in 0..=1 {
                    cpu.set_flags(c);
                    cpu.gpr[0] = 0xabcd_00fe | x << 8;
                    cpu.gpr[3] = 0x1234_5600 | y;
                    reg(&block, &mut cpu);
                    let borrow = if op == 0x10 || op == 0x18 { c } else { 0 };
                    let sub = op >= 0x18;
                    let full = if sub {
                        x.wrapping_sub(y + borrow)
                    } else {
                        x + y + borrow
                    };
                    let r = full & 255;
                    let overflow = (x ^ r) & (if sub { x ^ y } else { y ^ r }) & 128;
                    let f = (full >> 8 & 1)
                        | (u64::from(r.count_ones() % 2 == 0) << 2)
                        | ((x ^ y ^ r) & 16)
                        | (u64::from(r == 0) << 6)
                        | (r & 128)
                        | (overflow << 4);
                    assert_eq!(cpu.flags() & 0x8d5, f, "{op:x} {x} {y} {c}");
                    assert_eq!(
                        cpu.gpr[0],
                        0xabcd_00fe | (if op == 0x38 { x } else { r }) << 8
                    );
                }
            }
        }
    }
}

#[test]
fn moves_stack_and_condition_consumers_preserve_unwritten_bits() {
    let block = code(&[
        0x0f, 0xbe, 0xcc, // movsx ecx,ah
        0x48, 0x0f, 0xbf, 0xd1, // movsx rdx,cx
        0x0f, 0xb6, 0xdc, // movzx ebx,ah
        0x48, 0x8d, 0x74, 0x59, 0x20, // lea rsi,[rcx+rbx*2+32]
        0x54, 0x8f, 0x04, 0x24, // push rsp; pop [rsp]
        0x0f, 0x9a, 0xc4, // setp ah
        0x48, 0x0f, 0x4a, 0xd8, // cmovp rbx,rax
        0x0f, 0x45, 0xd0, // cmovne edx,eax (false still zero-extends)
    ]);
    let mut cpu = Cpu::default();
    cpu.gpr[0] = 0x1234_56fe_80ab;
    cpu.gpr[4] = 64;
    cpu.set_flags(0x8d5);
    let mut mem = [0; 16];
    run(&block, &mut cpu, &mut mem);
    assert_eq!(cpu.flags() & 0x8d5, 0x8d5);
    assert_eq!(
        cpu.gpr[..5],
        [
            0x1234_56fe_01ab,
            0xffff_ff80,
            0xffff_ff80,
            0x1234_56fe_01ab,
            64
        ]
    );
    assert_eq!(cpu.gpr[6], 0x1_0000_00a0);
    assert_eq!(&mem[7..9], &[64, 64]);
}

#[test]
fn live_flags_and_dead_flags_select_different_forms() {
    let chain = [
        0x45, 0x89, 0xc1, 0x41, 0xc1, 0xe1, 13, 0x45, 0x31, 0xc1, 0x45, 0x89, 0xca, 0x41, 0xc1,
        0xea, 17, 0x45, 0x31, 0xca, 0x45, 0x89, 0xd0, 0x41, 0xc1, 0xe0, 5, 0x45, 0x31, 0xd0,
    ];
    let e = select(&chain, 0);
    assert_eq!(e.count, 9);
    assert!(e.words.len() <= 9);
    assert_eq!(select(&[0x41, 0xf6, 0xc2, 4], F::ZF).words.len(), 1);
    // Even a 64-bit TEST uses a W-register AND for a low mask.
    let test = select(&[0x48, 0xa9, 4, 0, 0, 0], u32::MAX);
    assert_eq!(test.words.len(), 2);
    let test = flow::publish_once(&test);
    let mut state = Cpu::default();
    state.gpr[0] = u64::MAX;
    unsafe {
        test.run(&mut state, std::ptr::null_mut());
    }
    assert_eq!(state.flags() & 0x8d5, 0);
    assert_eq!(
        select(&[0x48, 0x81, 0xf9, 0, 0x40, 0, 0], F::ZF)
            .words
            .len(),
        1
    );
    let mut cpu = Cpu::default();
    let mut x = 19u32;
    cpu.gpr[8] = x.into();
    let fast = flow::publish_once(&e);
    for _ in 0..1000 {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        run(&fast, &mut cpu, &mut [0; 16]);
        assert_eq!(cpu.gpr[8], x as u64);
    }
}

#[test]
fn wide_division_commits_only_representable_quotients() {
    for signed in [false, true] {
        let block = code(&[0x48, 0xf7, if signed { 0xfb } else { 0xf3 }]);
        let mut seed = 79u64;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            seed
        };
        for (hi, lo, b) in [
            (0, 1, 0),
            (0, 9, 3),
            (0, 1 << 63, 1),
            (0, 1 << 63, !0),
            (!0, 1 << 63, !0),
            (!0, 1 << 63, 1),
            (1, 0, 2),
            (1 << 63, 0, !0),
        ]
        .into_iter()
        .chain((0..2048).map(|_| (next(), next(), next())))
        {
            let n = ((hi as u128) << 64) | lo as u128;
            let expected = if signed {
                let d = b as i64 as i128;
                (n as i128)
                    .checked_div(d)
                    .and_then(|q| Some((i64::try_from(q).ok()? as u64, (n as i128 % d) as u64)))
            } else {
                n.checked_div(b as u128)
                    .and_then(|q| Some((u64::try_from(q).ok()?, (n % b as u128) as u64)))
            };
            let mut cpu = Cpu::default();
            cpu.set_flags(0x8d5);
            cpu.gpr[0] = lo;
            cpu.gpr[2] = hi;
            cpu.gpr[3] = b;
            let ip = run(&block, &mut cpu, &mut [0; 16]);
            assert_eq!(
                ip == IP,
                expected.is_none(),
                "{signed} {hi:x}:{lo:x} / {b:x}"
            );
            assert_eq!((cpu.gpr[0], cpu.gpr[2]), expected.unwrap_or((lo, hi)));
            assert_eq!(cpu.flags() & 0x8d5, 0x8d5);
        }
    }
}

#[test]
fn products_detect_signed_and_unsigned_overflow() {
    for (bytes, signed) in [([0x48, 0xf7, 0xe3], false), ([0x48, 0xf7, 0xeb], true)] {
        let block = code(&bytes);
        for x in [0, 1, 2, !0, 1 << 63] {
            for y in [0, 1, 2, !0, 1 << 63] {
                let mut cpu = Cpu::default();
                cpu.gpr[0] = x;
                cpu.gpr[3] = y;
                reg(&block, &mut cpu);
                let p = if signed {
                    ((x as i64 as i128) * (y as i64 as i128)) as u128
                } else {
                    (x as u128) * (y as u128)
                };
                let overflow = if signed {
                    i64::try_from(p as i128).is_err()
                } else {
                    p > u64::MAX as u128
                };
                assert_eq!((cpu.gpr[2], cpu.gpr[0]), ((p >> 64) as u64, p as u64));
                assert_eq!(cpu.flags() & 0x801, if overflow { 0x801 } else { 0 });
            }
        }
    }
}

#[test]
fn byte_shifts_and_rotations_with_masked_counts() {
    for op in [0, 1, 2, 3, 4, 5, 7] {
        let block = code(&[0xd2, 0xc0 | op << 3]);
        for n in 0..=65 {
            for x in [0, 1, 0x80, 0x91, 0xff] {
                for carry in 0..=1 {
                    let mut cpu = Cpu::default();
                    cpu.set_flags(0x8d4 | carry);
                    cpu.gpr[0] = 0xface_0000 | x;
                    cpu.gpr[1] = n;
                    reg(&block, &mut cpu);
                    let mut c = carry;
                    let mut r = x;
                    for _ in 0..n & 31 {
                        let (bit, into) = match op {
                            0 => (r >> 7, r >> 7),
                            1 => (r & 1, r & 1),
                            2 => (r >> 7, c),
                            3 => (r & 1, c),
                            4 => (r >> 7, 0),
                            5 => (r & 1, 0),
                            _ => (r & 1, r >> 7),
                        };
                        c = bit;
                        r = if op & 1 == 0 {
                            (r << 1) & 255 | into
                        } else {
                            r >> 1 | into << 7
                        };
                    }
                    assert_eq!(cpu.gpr[0], 0xface_0000 | r, "{op} {x} {n} {carry}");
                    if op < 4 || n & 31 < 8 {
                        assert_eq!(cpu.flags() & 1, c, "{op} {x} {n} {carry}");
                    }
                    if n & 31 == 0 {
                        assert_eq!(cpu.flags() & 0x8d5, 0x8d4 | carry);
                    }
                    if op < 4 {
                        assert_eq!(cpu.flags() & 0xd4, 0xd4);
                    }
                    if n & 31 == 1 {
                        let of = if op & 1 == 0 {
                            r >> 7 ^ c
                        } else if op < 4 {
                            (r >> 7 ^ r >> 6) & 1
                        } else {
                            (x ^ r) >> 7
                        };
                        assert_eq!(cpu.flags() >> 11 & 1, of, "{op} {x} {n} {carry}");
                    }
                }
            }
        }
    }
}

#[test]
fn lse_exchange_arithmetic_and_signed_bit_index() {
    if !std::arch::is_aarch64_feature_detected!("lse") {
        return;
    }
    let mut mem = [0; 16];
    let mut cpu = Cpu::default();
    cpu.gpr[7] = 8;
    cpu.gpr[3] = 5;
    cpu.gpr[1] = !0;
    cpu.set_flags(1);
    mem[1] = !0;
    let block = code(&[
        0xf0, 0x48, 0x11, 0x1f, // lock adc [rdi],rbx
        0xf0, 0x48, 0x0f, 0xc1, 0x1f, // lock xadd [rdi],rbx
        0xf0, 0x48, 0xf7, 0x1f, // lock neg [rdi]
        0xf0, 0x48, 0x0f, 0xab, 0x0f, // lock bts [rdi],rcx
        0x48, 0x87, 0x1f, // xchg [rdi],rbx
    ]);
    run(&block, &mut cpu, &mut mem);
    assert_eq!(cpu.gpr[3], (-10i64) as u64);
    assert_eq!(mem[..2], [1 << 63, 5]);
    assert_eq!(cpu.flags() & 1, 0);
    let cas = code(&[0xf0, 0x48, 0x0f, 0xb1, 0x1f]);
    for eq in [false, true] {
        run(&cas, &mut cpu, &mut mem);
        assert_eq!(cpu.flags() & 64 != 0, eq);
        assert_eq!(cpu.gpr[0], 5);
        assert_eq!(mem[1], if eq { cpu.gpr[3] } else { 5 });
    }
    cpu.gpr[7] = 1;
    let before = cpu.clone();
    assert_eq!(run(&cas, &mut cpu, &mut mem), IP);
    assert_eq!(cpu, before);
}

#[test]
fn scan_count_and_bmi_cover_zero_and_mask_boundaries() {
    for (op, prefix) in [
        (0xbc, true),
        (0xbd, true),
        (0xb8, true),
        (0xbc, false),
        (0xbd, false),
    ] {
        let mut bytes = vec![0x66];
        if prefix {
            bytes.push(0xf3);
        }
        bytes.extend([0x0f, op, 0xc3]);
        let block = code(&bytes);
        for x in [0u16, 1, 2, 3, 0x8000, 0x8001, !0] {
            let mut cpu = Cpu::default();
            cpu.gpr[0] = !0;
            cpu.gpr[3] = 0x1234_0000 | u64::from(x);
            cpu.set_flags(0x8d5);
            reg(&block, &mut cpu);
            let n = match (op, prefix) {
                (0xb8, _) => x.count_ones(),
                (_, false) if x == 0 => 65535,
                (0xbc, _) => x.trailing_zeros(),
                (0xbd, false) => 15 - x.leading_zeros(),
                _ => x.leading_zeros(),
            };
            assert_eq!(cpu.gpr[0], !65535u64 | u64::from(n), "{bytes:x?} {x:x}");
            if op == 0xb8 {
                assert_eq!(cpu.flags() & 0x8d5, u64::from(x == 0) << 6);
            } else if prefix {
                assert_eq!(cpu.flags() & 65, u64::from(x == 0) | u64::from(n == 0) << 6);
            } else {
                assert_eq!(cpu.flags() & 64, u64::from(x == 0) << 6);
            }
        }
    }
    let extract = code(&[0xc4, 0xe2, 0xc8, 0xf7, 0xc3]);
    let bzhi = code(&[0xc4, 0xe2, 0xc8, 0xf5, 0xc3]);
    let pdep = code(&[0xc4, 0xe2, 0xcb, 0xf5, 0xc3]);
    let pext = code(&[0xc4, 0xe2, 0xca, 0xf5, 0xc3]);
    for x in [0u64, 1, 0x8110_a800_ef00_ee33, !0] {
        let mut cpu = Cpu::default();
        cpu.gpr[3] = x;
        for y in [0, 1, 32, 63, 64, 255, 0x0307, 0x4010, 0xffff] {
            cpu.gpr[6] = y;
            reg(&extract, &mut cpu);
            let masked = |n: u64| if n >= 64 { !0u64 } else { (1u64 << n) - 1 };
            assert_eq!(
                cpu.gpr[0],
                x.checked_shr(y as u8 as u32).unwrap_or(0) & masked(y >> 8)
            );
            reg(&bzhi, &mut cpu);
            assert_eq!(cpu.gpr[0], x & masked(y & 255));
            assert_eq!(cpu.flags() & 1, u64::from(y & 255 >= 64));
            let flags = cpu.flags();
            reg(&pdep, &mut cpu);
            cpu.gpr[6] = cpu.gpr[0];
            reg(&pext, &mut cpu);
            assert_eq!(cpu.gpr[0], y & masked(x.count_ones().into()));
            assert_eq!(cpu.flags(), flags);
        }
    }
}

#[test]
fn paired_compare_exchange_checks_both_words_and_preserves_flags() {
    if !std::arch::is_aarch64_feature_detected!("lse") {
        return;
    }
    #[repr(align(16))]
    struct Pair([u64; 16]);
    let mut mem = Pair([0; 16]);
    let block = code(&[0xf0, 0x48, 0x0f, 0xc7, 0x0f]);
    mem.0[..2].copy_from_slice(&[7, 9]);
    let mut cpu = Cpu::default();
    cpu.gpr[..4].copy_from_slice(&[7, 3, 8, 4]);
    cpu.set_flags(0x8d5);
    run(&block, &mut cpu, &mut mem.0);
    assert_eq!(cpu.gpr[..4], [7, 3, 9, 4]);
    assert_eq!(cpu.flags() & 0x8d5, 0x895);
    assert_eq!(mem.0[..2], [7, 9]);
    run(&block, &mut cpu, &mut mem.0);
    assert_eq!(mem.0[..2], [4, 3]);
    assert_eq!(cpu.flags() & 0x8d5, 0x8d5);
}

#[test]
fn narrow_division_and_double_shifts() {
    for (bytes, lo, hi) in [
        (&[0xf6, 0xf3][..], 0x0402, 0),
        (&[0x66, 0xf7, 0xf3][..], 2, 4),
        (&[0xf7, 0xf3][..], 2, 4),
    ] {
        let block = code(bytes);
        let mut cpu = Cpu::default();
        cpu.gpr[0] = 18;
        cpu.gpr[3] = 7;
        reg(&block, &mut cpu);
        assert_eq!((cpu.gpr[0], cpu.gpr[2]), (lo, hi));
        cpu.gpr[3] = 0;
        let saved = cpu.clone();
        assert_eq!(run(&block, &mut cpu, &mut [0; 16]), IP);
        assert_eq!(cpu, saved);
    }
    for (left, op) in [(true, 0xa5), (false, 0xad)] {
        let block = code(&[0x48, 0x0f, op, 0xd8]);
        for n in 0..=65 {
            let mut cpu = Cpu::default();
            let a = 0xcafef00d_abcd1234;
            let b = 0x76543210_ffffaaaa;
            cpu.gpr[0] = a;
            cpu.gpr[1] = n;
            cpu.gpr[3] = b;
            cpu.set_flags(0x8d5);
            reg(&block, &mut cpu);
            let shift = n & 63;
            let expected = if shift == 0 {
                a
            } else if left {
                a << shift | b >> (64 - shift)
            } else {
                a >> shift | b << (64 - shift)
            };
            assert_eq!(cpu.gpr[0], expected);
            if shift == 0 {
                assert_eq!(cpu.flags() & 0x8d5, 0x8d5);
            } else {
                assert_eq!(
                    cpu.flags() & 1,
                    (a >> if left { 64 - shift } else { shift - 1 }) & 1
                );
            }
        }
    }
}

// Reproduce with cargo test --locked --profile iterate --lib jit2::int::tests::scattered -- --ignored --nocapture
// Isolate the inner loop of tools/bench/core.c, excluding seed(), digest(), VM
// dispatch and arena guards. Compare against selecting every flag at every step.
#[test]
#[ignore = "paired ARM64 timing"]
fn scattered() {
    use std::time::Instant;
    const N: u32 = 1 << 20;
    let mut bytes = vec![
        0x45, 0x89, 0xc1, 0x41, 0xc1, 0xe1, 13, 0x45, 0x31, 0xc1, 0x45, 0x89, 0xca, 0x41, 0xc1,
        0xea, 17, 0x45, 0x31, 0xca, 0x45, 0x89, 0xd0, 0x41, 0xc1, 0xe0, 5, 0x45, 0x31, 0xd0, 0x45,
        0x89, 0xc1, 0x41, 0x31, 0xd1, // r9d = x ^ i
        0x45, 0x89, 0xc2, 0x41, 0x81, 0xe2, 0xff, 0x3f, 0, 0, // r10d = x & 16383
        0x46, 0x01, 0x0c, 0x91, // add [rcx+r10*4],r9d
        0xff, 0xc2, 0x39, 0xd0, // inc edx, cmp eax,edx
    ];
    let mut baseline = select(&bytes, !0);
    baseline.emit(0x54000001 | ((baseline.words.len() as u32).wrapping_neg() & 0x7ffff) << 5);
    bytes.extend([0x75, (bytes.len() as u8 + 2).wrapping_neg()]);
    let start = Instant::now();
    let mut region = crate::jit2::compile(
        IP,
        |ip| Some(bytes.get((ip - IP) as usize..)?.to_vec()),
        |_, _| true,
    )
    .unwrap();
    let compile = start.elapsed();
    assert_eq!(region.count, baseline.count + 1);
    let back = region.exits.pop().unwrap();
    assert_eq!(back.kind, ExitKind::Direct(IP));
    region.words[back.word] = 0x14000000 | ((back.word as u32).wrapping_neg() & 0x3ffffff);
    let start = Instant::now();
    let blocks = [flow::publish_once(&baseline), flow::publish_once(&region)];
    let publish = start.elapsed();
    let mut expected = vec![0u32; 16384];
    let mut x = 19u32;
    for i in 0..N {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        let p = &mut expected[x as usize & 16383];
        *p = p.wrapping_add(x ^ i);
    }
    let mut times = [[0.; 9]; 2];
    for pass in 0..10 {
        for side in [pass & 1, 1 - (pass & 1)] {
            let mut cpu = Cpu::default();
            let mut mem = vec![0u32; 16384];
            cpu.gpr[8] = 19;
            cpu.gpr[0] = N.into();
            let start = Instant::now();
            // The guest index is masked to the allocated 16384-word table.
            unsafe { blocks[side].run(&mut cpu, mem.as_mut_ptr().cast()) };
            let elapsed = start.elapsed();
            assert_eq!(cpu.gpr[2], u64::from(N));
            assert_eq!(cpu.gpr[8], u64::from(x));
            assert_eq!(cpu.flags() & 0x8d5, 0x44);
            assert_eq!(mem, expected);
            if pass != 0 {
                times[side][pass - 1] = elapsed.as_secs_f64() * 1e9 / f64::from(N);
            }
        }
    }
    let [all, optimized] = times.map(|mut v| {
        v.sort_by(f64::total_cmp);
        v[4]
    });
    eprintln!(
        "scattered compile={compile:?} publish_pair={publish:?} x86={} arm_all={} arm_region={} arm/x86={:.3} all_ns={all:.3} region_ns={optimized:.3} x={x:08x}",
        region.count,
        baseline.words.len(),
        region.words.len(),
        region.words.len() as f64 / region.count as f64
    );
}

#[test]
fn protected_store_preserves_flags_registers_and_memory() {
    use crate::jit2::memory;
    let mut image = crate::pe::Image::parse(&crate::tests::pe(&[0xc3])).unwrap();
    image.readonly_end = image.base + 4096;
    image.permissions[0] = 2;
    let original = image.mem[..4096].to_vec();
    let base = image.jit_base();
    image.sync_memory();
    assert_eq!(
        unsafe { libc::mprotect(base.add(image.base as usize).cast(), 16384, libc::PROT_READ) },
        0
    );
    let mut cpu = Cpu {
        ..Default::default()
    };
    cpu.gpr[0] = image.base + 128;
    cpu.gpr[3] = 27;
    cpu.gpr[4] = image.stack - 16;
    cpu.set_flags(0x8d5);
    let saved = cpu.clone();
    for bytes in [
        &[0x48, 0x11, 0x18][..],   // adc [rax],rbx
        &[0x48, 0xd1, 0x20],       // shl [rax],1
        &[0x48, 0x0f, 0xb1, 0x18], // cmpxchg [rax],rbx
        &[0x0f, 0x9a, 0x00],       // setp [rax]
        &[0x8f, 0x00],             // pop [rax]
    ] {
        let block = memory::with_image(&image, || code(bytes));
        // The read is allowed. Only the guarded write to page zero must bail.
        assert_eq!(unsafe { block.run(&mut cpu, base) }, IP, "{bytes:x?}");
        assert_eq!(cpu.trap, 1);
        cpu.trap = 0;
        cpu.fault = 0;
        assert_eq!(cpu, saved);
    }
    if std::arch::is_aarch64_feature_detected!("lse") {
        let block = memory::with_image(&image, || code(&[0xf0, 0x48, 0x0f, 0xc1, 0x18]));
        assert_eq!(unsafe { block.run(&mut cpu, base) }, IP);
        assert_eq!(cpu.trap, 1);
        cpu.trap = 0;
        cpu.fault = 0;
        assert_eq!(cpu, saved);
        cpu.gpr[0] = image.stack - 16;
        image.put64(cpu.gpr[0], 15).unwrap();
        // The same published LSE access is valid on a writable aligned slot.
        assert_eq!(unsafe { block.run(&mut cpu, base) }, IP + 5);
        assert_eq!(cpu.gpr[3], 15);
        assert_eq!(image.read64(cpu.gpr[0]), Ok(42));
    }
    assert_eq!(image.mem[..4096], original);
}

#[test]
fn pop_rsp_uses_the_loaded_value_and_lea_ignores_segments() {
    let mut cpu = Cpu::default();
    cpu.gpr[4] = 32;
    cpu.gs = 0x1000;
    cpu.gpr[3] = 8;
    let mut mem = [0; 16];
    mem[4] = 99;
    mem[5] = 72;
    let bytes = [0x58, 0x5c, 0x65, 0x48, 0x8d, 0x5c, 0x5b, 0x20]; // pop rax; pop rsp; lea rbx,gs:[rbx*3+32]
    let block = code(&bytes);
    run(&block, &mut cpu, &mut mem);
    assert_eq!((cpu.gpr[0], cpu.gpr[4], cpu.gpr[3]), (99, 72, 56));
    assert_eq!(select(&bytes[..2], !0).words.len(), 3);
}

#[test]
fn widened_imul_compares_the_entire_sign_extended_word() {
    let block = code(b"\x0f\xaf\xc3"); // imul eax,ebx
    for a in [0, 1, -1, 1 << 16, i32::MIN, i32::MAX] {
        for b in [0, 1, -1, -2, 1 << 16, i32::MIN, i32::MAX] {
            let mut c = Cpu::default();
            c.gpr[0] = a as u64;
            c.gpr[3] = b as u64;
            reg(&block, &mut c);
            let (p, overflow) = a.overflowing_mul(b);
            assert_eq!(c.gpr[0], p as u32 as u64);
            assert_eq!(c.flags() & 0x801, if overflow { 0x801 } else { 0 });
        }
    }
}

#[test]
fn narrow_unsigned_immediate_compares_keep_carry_and_zero() {
    for (bytes, shift, width, bound) in [
        (&[0x3c, 26][..], 0, 8, 26),
        (&[0x80, 0xfc, 200][..], 8, 8, 200),
        (&[0x66, 0x3d, 0x20, 0x08][..], 0, 16, 2080),
    ] {
        let mut e = select(bytes, F::CF | F::ZF);
        assert_eq!(e.words.len(), 2);
        e.exit(ExitKind::Direct(IP + bytes.len() as u64), None);
        let code = flow::publish_once(&e);
        let mut cpu = Cpu::default();
        for x in 0..1u64 << width {
            let value = !(((1u64 << width) - 1) << shift) | (x << shift);
            cpu.gpr[0] = value;
            reg(&code, &mut cpu);
            assert_eq!(cpu.gpr[0], value);
            assert_eq!(
                cpu.flags() & 65,
                u64::from(x < bound) | (u64::from(x == bound) << 6)
            );
        }
    }
}

#[test]
fn a_read_and_its_write_name_the_operand_twice() {
    use crate::jit2::{memory, order};
    if order::features() & 3 != 3 {
        return;
    }
    // inc dword [rbp-4]. Another thread may report the site in between.
    let build = |ip: u64, report: bool| {
        let i = Decoder::with_ip(64, b"\xff\x45\xfc", ip, DecoderOptions::NONE).decode();
        let mut e = Emit {
            ip,
            ..Emit::default()
        };
        let place = load(&mut e, &i, 32, A);
        if report {
            order::unaligned(ip);
        }
        store(&mut e, &i, 32, OUT, place);
        (e.words, e.sites.len())
    };
    order::PRESUME.set(true);
    order::set_flat(true);
    let [aligned, reported] = crate::tso::with_mode(1, || {
        memory::concurrent(|| [build(0x7357_1000, false), build(0x7357_2000, true)])
    });
    order::PRESUME.set(false);
    order::set_flat(false);
    // ldapur w0,[x13,#-4]; stlur w2,[x13,#-4]
    assert_eq!(aligned, (vec![0x995f_c1a0, 0x991f_c1a2], 2));
    // sub x6,x13,#4; dmb ishst; str w2,[x27,x6]
    let store = [0xd100_11a6, 0xd503_3abf, 0xb826_6b62];
    assert_eq!(reported.0[..1], [0x995f_c1a0]);
    assert_eq!((&reported.0[1..], reported.1), (&store[..], 2));
}
