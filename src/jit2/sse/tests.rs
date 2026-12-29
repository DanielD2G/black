mod bench;

use super::*;
use crate::{jit2::flow, native::Cpu};
use iced_x86::{Decoder, DecoderOptions};

fn select(bytes: &[u8]) -> Emit {
    let mut e = Emit::default();
    for i in Decoder::with_ip(64, bytes, 0x1000, DecoderOptions::NONE) {
        e.ip = i.ip();
        assert!(emit(&mut e, &i, i.rflags_modified()), "{i:?}");
        e.count += 1;
    }
    e
}

fn run(bytes: &[u8], cpu: &mut Cpu, mem: &mut [u8; 64]) {
    let code = flow::publish_once(&select(bytes));
    // All memory operands in these programs refer to the 64-byte buffer.
    unsafe { code.run(cpu, mem.as_mut_ptr()) };
}

fn words(values: [u32; 4]) -> [u64; 2] {
    unsafe { std::mem::transmute(values) }
}

fn floats(values: [f32; 4]) -> [u64; 2] {
    words(values.map(f32::to_bits))
}

fn binary(code: &[u8], a: [u64; 2], b: [u64; 2]) -> [u64; 2] {
    let mut cpu = Cpu::default();
    cpu.set_flags(0x8d5);
    cpu.ymm[0] = [a[0], a[1], 123, 456];
    cpu.ymm[1] = [b[0], b[1], 789, 321];
    let saved = cpu.clone();
    run(code, &mut cpu, &mut [0; 64]);
    assert_eq!(cpu.flags(), saved.flags());
    assert_eq!(cpu.ymm[0][2..], saved.ymm[0][2..]);
    assert_eq!(cpu.ymm[1..], saved.ymm[1..]);
    cpu.ymm[0][..2].try_into().unwrap()
}

#[test]
fn audio_and_matrix_hot_paths() {
    let row = [
        0x0f, 0x28, 0xc1, // movaps xmm0,xmm1
        0x0f, 0xc6, 0xc1, 0xaa, // shufps xmm0,xmm1,0xaa
        0x0f, 0x59, 0x00, // mulps xmm0,[rax]
        0x0f, 0x58, 0xc1, // addps xmm0,xmm1
        0x0f, 0x11, 0x40, 0x11, // movups [rax+17],xmm0
    ];
    let e = select(&row);
    assert_eq!(e.words.len(), 6);
    assert_eq!(
        e.sites
            .iter()
            .map(|x| (x.word, x.completed))
            .collect::<Vec<_>>(),
        [(1, 2), (5, 4)]
    );
    let mut cpu = Cpu::default();
    cpu.ymm[1][..2].copy_from_slice(&floats([1., 2., 3., 4.]));
    let mut mem = [0u8; 64];
    mem[..16].copy_from_slice(&[2f32, 4., 6., 8.].map(f32::to_le_bytes).concat());
    run(&row, &mut cpu, &mut mem);
    assert_eq!(
        mem[17..33],
        [7f32, 14., 21., 28.].map(f32::to_le_bytes).concat()
    );

    let mix = [
        0xf3, 0x0f, 0x5b, 0xc0, // cvttps2dq xmm0,xmm0
        0xf3, 0x0f, 0x5b, 0xd1, // cvttps2dq xmm2,xmm1
        0x66, 0x0f, 0x6b, 0xc2, // packssdw xmm0,xmm2
    ];
    assert!(select(&mix).words.len() <= 9);
    cpu.ymm[0][..2].copy_from_slice(&floats([0., -12.9, -32769., 32768.]));
    cpu.ymm[1][..2].copy_from_slice(&floats([f32::NAN, f32::INFINITY, 2147483648., 1.99]));
    run(&mix, &mut cpu, &mut mem);
    let pcm: [i16; 8] = unsafe { std::mem::transmute([cpu.ymm[0][0], cpu.ymm[0][1]]) };
    assert_eq!(pcm, [0, -12, -32768, 32767, -32768, -32768, -32768, 1]);
}

#[test]
fn scalar_merge_load_and_gpr_widths() {
    let a = [0xaaaa_bbbb_1234_5678, 42];
    let b = [0x8877_6655_4433_2211, 24];
    assert_eq!(
        binary(&[0xf3, 15, 16, 0xc1], a, b),
        [0xaaaa_bbbb_4433_2211, 42]
    );
    assert_eq!(binary(&[0xf2, 15, 17, 0xc8], a, b), [b[0], 42]);
    assert_eq!(binary(&[0xf3, 15, 0x7e, 0xc1], a, b), [b[0], 0]);
    let mut cpu = Cpu::default();
    cpu.ymm[0] = [!0; 4];
    cpu.ymm[1] = [!0; 4];
    cpu.gpr[9] = 0x1122_3344_8899_aabb;
    let mut mem = [0x12; 64];
    run(
        &[
            0xf3, 15, 16, 0, // movss xmm0,[rax]
            0xf2, 15, 16, 0x48, 4, // movsd xmm1,[rax+4]
            0x66, 0x4d, 15, 0x6e, 0xf9, // movq xmm15,r9
            0x66, 0x45, 15, 0x7e, 0xf9, // movd r9d,xmm15
            0x66, 0x44, 15, 0x7f, 0x78, 16, // movdqa [rax+16],xmm15
        ],
        &mut cpu,
        &mut mem,
    );
    assert_eq!(cpu.ymm[0], [0x12121212, 0, !0, !0]);
    assert_eq!(cpu.ymm[1], [0x1212121212121212, 0, !0, !0]);
    assert_eq!(cpu.gpr[9], 0x8899_aabb);
    assert_eq!(&mem[16..32], &0x1122_3344_8899_aabbu128.to_le_bytes());
}

#[test]
fn arithmetic_and_min_max_keep_the_right_bits() {
    let a = floats([4., 2., 3., 4.]);
    let b = floats([9., 3., 2., 1.]);
    for (op, want) in [
        (0x58, 13.),
        (0x59, 36.),
        (0x5c, -5.),
        (0x5e, 4. / 9.),
        (0x51, 3.),
    ] {
        assert_eq!(
            binary(&[0xf3, 15, op, 0xc1], a, b),
            floats([want, 2., 3., 4.])
        );
    }
    let nan = f32::from_bits(0x7fc01234);
    let a = floats([-0., 5., nan, 2.]);
    let b = floats([0., nan, 3., 1.]);
    assert_eq!(binary(&[15, 0x5d, 0xc1], a, b), b);
    assert_eq!(binary(&[15, 0x5f, 0xc1], a, b), floats([0., nan, 3., 2.]));
    let a = [(-0f64).to_bits(), 4f64.to_bits()];
    let b = [0, 9f64.to_bits()];
    assert_eq!(binary(&[0xf2, 15, 0x5f, 0xc1], a, b), [0, a[1]]);
    assert_eq!(binary(&[0x66, 15, 0x51, 0xc1], a, b), [0, 3f64.to_bits()]);
}

#[test]
fn comparisons_include_unordered_and_clear_auxiliary_carry() {
    let a = floats([2., 3., 4., f32::NAN]);
    let b = floats([3., 3., 3., 3.]);
    for (pred, bits) in [2, 1, 3, 8, 13, 14, 12, 7].into_iter().enumerate() {
        let mask = std::array::from_fn(|n| if bits & (1 << n) != 0 { !0 } else { 0 });
        assert_eq!(binary(&[15, 0xc2, 0xc1, pred as u8], a, b), words(mask));
        assert_eq!(
            binary(&[0xf3, 15, 0xc2, 0xc1, pred as u8], a, b),
            [a[0] & 0xffffffff00000000 | u64::from(mask[0]), a[1]]
        );
    }
    for (left, want) in [(2., 1), (3., 0x40), (4., 0), (f64::NAN, 0x45)] {
        let mut cpu = Cpu::default();
        cpu.set_flags(0x8d5);
        cpu.ymm[0][0] = left.to_bits();
        cpu.ymm[1][0] = 3f64.to_bits();
        run(&[0x66, 15, 0x2e, 0xc1], &mut cpu, &mut [0; 64]);
        assert_eq!(cpu.flags() & 0x8d5, want);
    }
    for (left, right, want) in [(0, 0, 0x41), (1, 2, 0x40), (1, 3, 0), (3, 1, 1)] {
        let mut cpu = Cpu::default();
        cpu.set_flags(0x8d5);
        cpu.ymm[0][1] = left << 60;
        cpu.ymm[1][1] = right << 60;
        run(&[0x66, 15, 0x38, 0x17, 0xc1], &mut cpu, &mut [0; 64]);
        assert_eq!(cpu.flags() & 0x8d5, want);
    }
}

#[test]
fn conversions_respect_mxcsr_and_integer_indefinite() {
    for (mode, expected) in [
        [2, -2, 2, -2],
        [1, -2, 2, -3],
        [2, -1, 3, -2],
        [1, -1, 2, -2],
    ]
    .into_iter()
    .enumerate()
    {
        let mut cpu = Cpu::default();
        cpu.set_flags(0x8d5);
        cpu.mxcsr = 0x1f80 | (mode as u64) << 13;
        cpu.ymm[1][..2].copy_from_slice(&floats([1.5, -1.5, 2.5, -2.5]));
        run(
            &[0x66, 15, 0x5b, 0xc1, 0xf3, 15, 0x2d, 0xc1],
            &mut cpu,
            &mut [0; 64],
        );
        assert_eq!(cpu.ymm[0][..2], words(expected.map(|v| v as u32)));
        assert_eq!(cpu.gpr[0], expected[0] as u64);
        assert_eq!(cpu.flags() & 0x8d5, 0x8d5);
    }
    for val in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN, 2f64.powi(63)] {
        let mut cpu = Cpu::default();
        cpu.ymm[1][0] = val.to_bits();
        cpu.ymm[1][1] = (-5.7f64).to_bits();
        run(
            &[0xf2, 0x48, 15, 0x2c, 0xc1, 0x66, 15, 0xe6, 0xc1],
            &mut cpu,
            &mut [0; 64],
        );
        assert_eq!(cpu.gpr[0], 1 << 63);
        assert_eq!(cpu.ymm[0][..2], words([1 << 31, (-5i32) as u32, 0, 0]));
    }
}

#[test]
fn shuffles_keep_original_lanes_even_with_aliases() {
    let a = [1, 2, 3, 4];
    let b = [5, 6, 7, 8];
    for mask in 0..=255u8 {
        let src = |n: usize| usize::from((mask >> (2 * n)) & 3);
        let shuffle = |left: [u32; 4]| words([left[src(0)], left[src(1)], b[src(2)], b[src(3)]]);
        assert_eq!(
            binary(&[15, 0xc6, 0xc1, mask], words(a), words(b)),
            shuffle(a)
        );
        assert_eq!(
            binary(&[0x66, 15, 0x70, 0xc0, mask], words(b), words(a)),
            shuffle(b)
        );
    }
    assert_eq!(
        binary(
            &[0xf2, 15, 0x70, 0xc0, 0x1b],
            [0x123456789abcdef0, 9],
            [0, 0]
        ),
        [0xdef09abc56781234, 9]
    );
    assert_eq!(
        binary(
            &[0xf3, 15, 0x70, 0xc1, 0x1b],
            [0, 0],
            [9, 0x123456789abcdef0]
        ),
        [9, 0xdef09abc56781234]
    );
    assert_eq!(
        binary(
            &[0x66, 15, 0x38, 0, 0xc1],
            [0x0706050403020100, 0x0f0e0d0c0b0a0908],
            [0x8081023304050607, !0]
        ),
        [0x0000020304050607, 0]
    );
}

#[test]
fn packed_integer_masks_and_aliases() {
    let a = words([1, 2, 3, 4]);
    let b = words([5, 6, 7, 8]);
    assert_eq!(binary(&[0x66, 15, 0x62, 0xc1], a, b), words([1, 5, 2, 6]));
    assert_eq!(binary(&[0x66, 15, 0x6a, 0xc1], a, b), words([3, 7, 4, 8]));
    assert_eq!(
        binary(&[0x66, 15, 0x6b, 0xc0], a, b),
        [0x0004000300020001; 2]
    );
    assert_eq!(
        binary(&[0x66, 15, 0x38, 0x40, 0xc1], a, b),
        words([5, 12, 21, 32])
    );
    assert_eq!(
        binary(&[0x66, 15, 0xdf, 0xc1], a, b),
        [!a[0] & b[0], !a[1] & b[1]]
    );
    assert_eq!(binary(&[0x66, 15, 0x66, 0xc1], a, b), [0; 2]);
}

#[test]
fn mmx_string_and_vex_are_outside_legacy_xmm() {
    for bytes in [
        &[15, 0x6f, 0xc1][..],
        &[0xa5],
        &[0xa7],
        &[0xc5, 0xf8, 0x58, 0xc1],
    ] {
        let i = Decoder::new(64, bytes, DecoderOptions::NONE).decode();
        assert!(!emit(&mut Emit::default(), &i, !0));
    }
}

#[test]
fn an_operand_with_a_key_is_outside_too() {
    // aesenc128kl, aesdec128kl, aesenc256kl and aesdec256kl xmm6,[rbx+19]
    for op in 0xdc..=0xdf {
        let bytes = vec![0xf3, 15, 0x38, op, 0x73, 19];
        let i = Decoder::new(64, &bytes, DecoderOptions::NONE).decode();
        assert!(!i.is_invalid() && i.memory_size().size() > 16);
        assert!(!emit(&mut Emit::default(), &i, !0));
        let fetch = |ip| (ip == 0x1000).then(|| bytes.clone());
        assert!(crate::jit2::compile(0x1000, fetch, |_, _| false).is_none());
    }
}

#[test]
fn conversion_after_zero_uses_one_instruction_only_for_registers() {
    let bytes = [15, 0x57, 0xc0, 0xf3, 0x41, 15, 0x2a, 0xc3];
    assert_eq!(select(&bytes).words.len(), 1);
    let mut cpu = Cpu::default();
    cpu.ymm[0] = [!0; 4];
    cpu.gpr[11] = 0xffff_ffff;
    run(&bytes, &mut cpu, &mut [0; 64]);
    assert_eq!(cpu.ymm[0], [u64::from((-1f32).to_bits()), 0, !0, !0]);
    let mem = select(&[15, 0x57, 0xc0, 0xf3, 15, 0x2a, 0]);
    assert_eq!(
        (mem.sites[0].word, mem.sites[0].ip, mem.sites[0].completed),
        (1, 0x1003, 1)
    );
}

#[test]
fn crossing_access_exits_with_unmodified_registers_and_flags() {
    use crate::jit2::memory;
    let image = crate::pe::Image::parse(&crate::tests::pe(&[0xc3])).unwrap();
    let end = image.main_len;
    let saved = image.mem[end - 16..end].to_vec();
    for bytes in [
        &[15, 0x10, 0][..],         // movups xmm0,[rax]
        &[15, 0x11, 0],             // movups [rax],xmm0
        &[15, 0x2e, 0],             // ucomiss xmm0,[rax]
        &[0xf2, 0x48, 15, 0x2c, 0], // cvttsd2si rax,[rax]
    ] {
        let mut cpu = Cpu::default();
        cpu.set_flags(0x8d5);
        cpu.ymm[0] = [1, 2, 3, 4];
        cpu.gpr[0] = image.base + end as u64 - 2;
        let before = cpu.clone();
        let e = memory::with_image(&image, || select(bytes));
        let code = flow::publish_once(&e);
        let base = image.jit_base();
        // The region guard rejects this access before it crosses the end of the image.
        assert_eq!(unsafe { code.run(&mut cpu, base) }, 0x1000);
        assert_eq!(cpu.trap, 1);
        cpu.trap = 0;
        cpu.fault = 0;
        assert_eq!(cpu, before);
        assert_eq!(image.mem[end - 16..end], saved);
    }
}

#[test]
fn widening_and_high_products_preserve_signedness() {
    assert_eq!(
        binary(&[0x66, 15, 0x38, 0x22, 0xc1], [0; 2], [0xff80, 0]),
        [(-128i64) as u64, !0]
    );
    assert_eq!(
        binary(&[0x66, 15, 0x38, 0x32, 0xc1], [0; 2], [0xff80, 0]),
        [128, 255]
    );
    let a = [0x8000800080008000; 2];
    assert_eq!(binary(&[0x66, 15, 0xf5, 0xc1], a, a), words([1 << 31; 4]));
    let b = [0x0002000200020002; 2];
    assert_eq!(binary(&[0x66, 15, 0xe5, 0xc1], a, b), [!0; 2]);
    assert_eq!(
        binary(&[0x66, 15, 0xe4, 0xc1], a, b),
        [0x0001000100010001; 2]
    );
    assert_eq!(
        binary(
            &[0x66, 15, 0x38, 0x28, 0xc1],
            words([!0, 4, 3, 5]),
            words([2, 6, 7, 8])
        ),
        [!1, 21]
    );
    let mut cpu = Cpu::default();
    cpu.gpr[0] = 62;
    run(&[0x66, 15, 0x38, 0x32, 0], &mut cpu, &mut [0xaa; 64]);
    assert_eq!(cpu.ymm[0], [0xaa, 0xaa, 0, 0]);
}

#[test]
fn sqrt_keeps_sign_and_payload_for_scalars_and_in_place_vectors() {
    let input = words([0xbf800000, 0x80000000, 0x7f800021, 0xff800042]);
    let expected = words([0xffc00000, 0x80000000, 0x7fc00021, 0xffc00042]);
    assert_eq!(binary(&[15, 0x51, 0xc0], input, [0; 2]), expected);
    assert_eq!(
        binary(&[0xf3, 15, 0x51, 0xc1], [!0; 2], input),
        [0xffff_ffff_ffc0_0000, !0]
    );
    let input = [f64::NEG_INFINITY.to_bits(), 0xfff0_0000_0000_0001];
    let expected = [0xfff8_0000_0000_0000, 0xfff8_0000_0000_0001];
    assert_eq!(binary(&[0x66, 15, 0x51, 0xc0], input, [0; 2]), expected);
    assert_eq!(
        binary(&[0xf2, 15, 0x51, 0xc1], [!0; 2], input),
        [expected[0], !0]
    );
    assert_eq!(
        binary(&[0xf2, 15, 0x51, 0xc1], [!0; 2], [input[1], 0]),
        [expected[1], !0]
    );
}

#[test]
fn shifts_saturate_counts_and_horizontal_add_keeps_lane_order() {
    let a = 0x1234567890abcdef_0011223344556677u128;
    for shift in [0, 1, 7, 8, 15, 16, 31, 32, 64, 255] {
        for (op, left) in [(0xd8, false), (0xf8, true)] {
            let mut cpu = Cpu::default();
            cpu.ymm[0] = [a as u64, (a >> 64) as u64, 2, 3];
            run(&[0x66, 0xf, 0x73, op, shift], &mut cpu, &mut [0; 64]);
            let n = u32::from(shift) * 8;
            let out = if left {
                a.checked_shl(n)
            } else {
                a.checked_shr(n)
            }
            .unwrap_or(0);
            assert_eq!(cpu.ymm[0], [out as u64, (out >> 64) as u64, 2, 3]);
        }
        let mut cpu = Cpu::default();
        cpu.ymm[0] = [a as u64, (a >> 64) as u64, 2, 3];
        run(&[0x66, 0xf, 0x72, 0xe0, shift], &mut cpu, &mut [0; 64]);
        let vals = words(
            [0x44556677u32, 0x00112233, 0x90abcdef, 0x12345678]
                .map(|x| ((x as i32) >> shift.min(31)) as u32),
        );
        assert_eq!(&cpu.ymm[0][..2], &vals);
    }
    let floats = |a: [f32; 4]| words(a.map(f32::to_bits));
    assert_eq!(
        binary(
            &[0xf2, 15, 0x7c, 0xc1],
            floats([1., 2., 3., 4.]),
            floats([5., 6., 7., 8.])
        ),
        floats([3., 7., 11., 15.])
    );
}

#[test]
fn packed_loop_handles_out_of_range_and_aliased_conversions() {
    for (prefix, small) in [(0xf3, -1i32), (0x66, -2)] {
        // cvtt?ps2dq xmm0,xmm0 ; jnz start
        let bytes = [prefix, 15, 0x5b, 0xc0, 0x75, 0xfa];
        let e = crate::jit2::compile(0, |p| Some(bytes.get(p as usize..)?.to_vec()), |_, _| true)
            .unwrap();
        assert!(e.packed_limits);
        let block = flow::publish_once(&e);
        let mut cpu = Cpu::default();
        cpu.set_flags(64);
        cpu.ymm[0][..2].copy_from_slice(&floats([f32::NAN, f32::INFINITY, 2147483648., -1.75]));
        assert_eq!(unsafe { block.run(&mut cpu, std::ptr::null_mut()) }, 6);
        assert_eq!(
            cpu.ymm[0][..2],
            words([1 << 31, 1 << 31, 1 << 31, small as u32])
        );
    }
}

#[test]
fn scalar_runs_commit_live_lanes_before_packed_reads_and_faults() {
    use crate::jit2::{compile, memory};
    // mulss xmm0,xmm1; movaps xmm2,xmm0; sqrtss xmm0,xmm0; addss xmm0,xmm2
    // addsd xmm3,xmm2; divsd xmm3,xmm3; movups [rax],xmm0; movss xmm1,[rcx]
    let bytes = b"\xf3\x0f\x59\xc1\x0f\x28\xd0\xf3\x0f\x51\xc0\xf3\x0f\x58\xc2\xf2\x0f\x58\xda\xf2\x0f\x5e\xdb\x0f\x11\x00\xf3\x0f\x10\x09";
    let mut image = crate::pe::Image::parse(&crate::tests::pe(&[0xc3])).unwrap();
    let e = compile(
        0x1000,
        |p| Some(bytes.get((p - 0x1000) as usize..)?.to_vec()),
        |_, _| false,
    )
    .unwrap();
    let code = flow::publish_once(&e);
    let reference = flow::publish_once(&select(&bytes[..23]));
    for x in [1.5f32, -2.5, -0.0, f32::from_bits(0xff80_0001)] {
        let mut cpu = Cpu::default();
        cpu.gpr[0] = image.stack - 128;
        cpu.gpr[1] = image.base + image.main_len as u64;
        cpu.ymm[0] = [0x3ff0000000000000 | x.to_bits() as u64, 0xdeadbeef, 11, 12];
        cpu.ymm[1] = [2f32.to_bits() as u64, 99, 13, 14];
        cpu.ymm[2] = [7, 8, 15, 16];
        cpu.ymm[3] = [1.0f64.to_bits(), 9, 17, 18];
        let mut expected = cpu.clone();
        unsafe {
            reference.run(&mut expected, image.jit_base());
        }
        let ip = memory::run(&mut image, &mut cpu, |base, c| unsafe { code.run(c, base) }).unwrap();
        assert_eq!((ip, cpu.completed, cpu.trap), (0x101a, 7, 1));
        assert_eq!(cpu.ymm, expected.ymm);
        assert_eq!(image.read64(cpu.gpr[0]).unwrap(), expected.ymm[0][0]);
        assert_eq!(image.read64(cpu.gpr[0] + 8).unwrap(), expected.ymm[0][1]);
    }
}

#[test]
fn conversion_pair_saturates_with_indefinite_lanes_and_rounding_guard() {
    use crate::jit2::{compile, memory};
    for prefix in [0x66, 0xf3] {
        // Two in-place conversions, packssdw xmm0,xmm1, jnz start.
        let bytes = [
            prefix, 15, 0x5b, 0xc0, prefix, 15, 0x5b, 0xc9, 0x66, 15, 0x6b, 0xc1, 0x75, 0xf2,
        ];
        let e = memory::with_bounds((0, 0), || {
            compile(
                0,
                |ip| Some(bytes.get(ip as usize..)?.to_vec()),
                |_, _| true,
            )
        })
        .unwrap();
        let code = flow::publish_once(&e);
        let reference = flow::publish_once(&select(&bytes[..12]));
        let mut seed = 0xe263_701d_u32;
        for mode in 0..4 {
            for sample in 0..128 {
                let mut cpu = Cpu {
                    mxcsr: 0x1f80 | (mode << 13),
                    ..Default::default()
                };
                cpu.set_flags(0x8d5);
                for v in 0..2 {
                    let input = if sample == 0 {
                        [
                            [f32::NAN, f32::INFINITY, 2147483648., -2147483648.],
                            [-32769.0, 32768.0, 1.5, -1.5],
                        ][v]
                    } else {
                        std::array::from_fn(|_| {
                            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                            f32::from_bits(seed)
                        })
                    };
                    cpu.ymm[v][..2].copy_from_slice(&floats(input));
                }
                let mut baseline = cpu.clone();
                let ip = unsafe { code.run(&mut cpu, std::ptr::null_mut()) };
                if prefix == 0x66 && mode != 0 {
                    assert_eq!(ip, 0);
                    assert_eq!(cpu, baseline);
                    continue;
                }
                unsafe { reference.run(&mut baseline, std::ptr::null_mut()) };
                assert_eq!(ip, bytes.len() as u64);
                assert_eq!(
                    cpu.ymm, baseline.ymm,
                    "sample {sample}, mode {mode}, seed {seed:x}"
                );
                assert_eq!(cpu.flags(), baseline.flags());
                assert_eq!(cpu.mxcsr, baseline.mxcsr);
                if sample == 0 {
                    assert_eq!(cpu.ymm[0][0], 0x8000_8000_8000_8000);
                }
            }
        }
    }
}

#[test]
fn indexed_multiply_uses_only_checked_invariant_inputs() {
    use crate::jit2::{compile, memory};
    for lane in 0..4 {
        let mut e = Emit {
            finite_operand: true,
            vector_source: Some(8),
            ..Default::default()
        };
        e.emit(0x3ce86b68); // ldr q8,[x27,x8]
        e.emit(0x4e040400 | lane << 19 | 16 << 5 | 17);
        let i = Decoder::new(64, b"\x0f\x59\x08", DecoderOptions::NONE).decode();
        assert!(emit(&mut e, &i, 0));
        assert_eq!(e.words.len(), 2);
        let p = flow::publish_once(&e);
        let mut a = Cpu::default();
        a.ymm[0][..2].copy_from_slice(&floats([1., 2., 3., 4.]));
        let mut data = [2., -4., 6., -8.0f32];
        unsafe { p.run(&mut a, data.as_mut_ptr().cast()) };
        assert_eq!(a.ymm[1][..2], floats(data.map(|x| x * (lane + 1) as f32)));
    }
    let mut bytes = vec![];
    for mask in [0, 0x55, 0xaa, 0xff] {
        bytes.extend([15, 0x28, 0xc8, 15, 0xc6, 0xc8, mask, 15, 0x59, 0x08]); // broadcast & multiply
    }
    bytes.extend([0x75, 0xd6]);
    let e = memory::with_bounds((0, 1), || {
        compile(
            0,
            |ip| Some(bytes.get(ip as usize..)?.to_vec()),
            |_, _| true,
        )
    })
    .unwrap();
    let p = flow::publish_once(&e);
    for v in [1., -0., f32::NAN, f32::INFINITY] {
        let mut cpu = Cpu::default();
        cpu.set_flags(64);
        let before = cpu.clone();
        let mut data = [v, 1., 2., 3.];
        let ip = unsafe { p.run(&mut cpu, data.as_mut_ptr().cast()) };
        if v.is_finite() {
            assert_eq!(ip, bytes.len() as u64);
        } else {
            assert_eq!(ip, 0);
            assert_eq!(cpu, before);
        }
    }
}

#[test]
fn reciprocal_estimates_have_the_bits_of_x86() {
    use crate::arm::vector::reciprocal::tests::table;
    // Register, aliased and memory operands.
    for code in [&[0x0f, 0x53, 0xc1][..], &[0x0f, 0x53, 0xc0], &[0x0f, 0x53, 0x00]] {
        for index in (0..2048u32).step_by(4) {
            let raw: [u32; 4] = std::array::from_fn(|lane| {
                let i = index + lane as u32;
                (i & 1) << 31 | (40 + i % 160) << 23 | i << 12 | ((i * 7) & 0xfff)
            });
            let raw = if index == 0 {
                [0, 0xff80_0000, 0x7f80_0000, 1 << 31]
            } else {
                raw
            };
            let mut cpu = Cpu::default();
            let mut mem = [0; 64];
            mem[..16].copy_from_slice(&unsafe { std::mem::transmute::<[u32; 4], [u8; 16]>(raw) });
            let v = words(raw);
            let a = if code[2] == 0xc0 { v } else { [7, 9] };
            cpu.ymm[0] = [a[0], a[1], 0, 0];
            cpu.ymm[1] = [v[0], v[1], 0, 0];
            run(code, &mut cpu, &mut mem);
            assert_eq!(
                cpu.ymm[0][..2],
                words(raw.map(|raw| table(raw).to_bits())),
                "{code:x?}, {raw:x?}"
            );
        }
    }
}

/// Division as compilers write it with fast math: a / b through RCPPS and one
/// Newton step, then truncated. The quotients are whole, and one unit in the
/// last place too much moves the negative ones to the cell before.
#[test]
fn refined_reciprocals_keep_whole_quotients() {
    let code = [
        0x0f, 0x53, 0xc8, // rcpps xmm1,xmm0
        0x0f, 0x59, 0xc1, // mulps xmm0,xmm1
        0x0f, 0x5c, 0xc4, // subps xmm0,xmm4
        0x0f, 0x5c, 0xd0, // subps xmm2,xmm0
        0x0f, 0x59, 0xd1, // mulps xmm2,xmm1
        0x0f, 0x58, 0xd1, // addps xmm2,xmm1
        0x0f, 0x59, 0xd3, // mulps xmm2,xmm3
    ];
    for cell in (-20480..=20480).step_by(512) {
        let mut cpu = Cpu::default();
        let mut set = |n: usize, v: [f32; 4]| cpu.ymm[n][..2].copy_from_slice(&floats(v));
        set(0, [39.0625, 20000., 39.0625, 20000.]);
        set(3, [cell as f32 * 39.0625, cell as f32 * 20000., 0., 39.0625]);
        set(4, [1.; 4]);
        run(&code, &mut cpu, &mut [0; 64]);
        let got = [cpu.ymm[2][0] as u32, (cpu.ymm[2][0] >> 32) as u32].map(f32::from_bits);
        assert_eq!(got, [cell as f32; 2]);
    }
}

#[test]
fn a_scalar_result_above_zeros_needs_no_merge() {
    for (code, expected) in [
        // movsd xmm1,[rax]; mulsd xmm1,xmm2; addsd xmm1,[rax+8]
        (
            &b"\xf2\x0f\x10\x08\xf2\x0f\x59\xca\xf2\x0f\x58\x48\x08"[..],
            0,
        ),
        // The same without the load, which is what zeroes the upper lane.
        (b"\xf2\x0f\x59\xca\xf2\x0f\x58\x48\x08", 2),
        // movsd xmm1,[rax]; movlhps xmm1,xmm2; mulsd xmm1,xmm2
        (b"\xf2\x0f\x10\x08\x0f\x16\xca\xf2\x0f\x59\xca", 2),
        // movsd xmm1,[rax]; movaps xmm3,xmm1; cvtsi2sd xmm3,ecx
        (b"\xf2\x0f\x10\x08\x0f\x28\xd9\xf2\x0f\x2a\xd9", 0),
        // movss xmm1,[rax]; addss xmm1,xmm2; cvtss2sd xmm1,xmm1
        (b"\xf3\x0f\x10\x08\xf3\x0f\x58\xca\xf3\x0f\x5a\xc9", 0),
        // cvtsd2ss xmm1,xmm1 behind it keeps the second word of the double.
        (b"\xf3\x0f\x10\x08\xf3\x0f\x5a\xc9\xf2\x0f\x5a\xc9", 1),
    ] {
        let e = crate::jit2::compile(
            0x1000,
            |ip| Some(code.get(ip as usize - 0x1000..)?.to_vec()),
            |_, _| false,
        )
        .unwrap();
        // INS (element)
        let merges = e.words.iter().filter(|&w| w & 0xffe0_8400 == 0x6e00_0400);
        assert_eq!(merges.count(), expected, "{code:02x?}: {:08x?}", e.words);
    }
}
