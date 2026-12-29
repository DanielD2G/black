use super::*;
use crate::pe::IMPORTS;

#[test]
fn ldexp_chains_repeated_calls_and_keeps_guest_state() {
    let run = |chain| {
        // call [rip+122]; dec ebx; jne start; ret
        let mut v = crate::tests::vm(&[0xff, 0x15, 122, 0, 0, 0, 0xff, 0xcb, 0x75, 0xf6, 0xc3]);
        v.image.imports.insert(IMPORTS, "ucrtbase.dll!ldexp".into());
        v.image.put64(v.image.entry + 128, IMPORTS).unwrap();
        v.cpu.ymm[0][0] = (-1.5f64).to_bits();
        v.cpu.gpr[2] = 0x1234_5678_ffff_ffff;
        v.cpu.gpr[3] = 126;
        v.chain = chain;
        v.invoke(v.image.entry).unwrap();
        assert_eq!(v.calls, 126);
        assert_eq!(v.cpu.ymm[0][0], (-1.5 * 2f64.powi(-126)).to_bits());
        v
    };
    let fast = run(true);
    let control = run(false);
    assert_eq!(fast.cpu, control.cpu);
    assert_eq!(fast.steps, control.steps);
    assert_eq!(fast.blocks, control.blocks);
    assert!(fast.returns < 12, "{} host dispatches", fast.returns);
}

#[test]
fn scales_match_dispatch_or_decline_without_mutation() {
    let mut v = crate::tests::vm(&[0xc3]);
    for op in ["ldexp", "ldexpf", "_scalb", "scalbn", "scalbnf"] {
        let single = op.ends_with('f');
        let handler = resolve::<false>(op).unwrap();
        for (x, n, accepted) in [
            (1.5f64, -3, true),
            (-1.75, 10, true),
            (-0., i32::MAX, true),
            (0., i32::MIN, true),
            (0.5, if single { 128 } else { 1024 }, true),
            (-1., if single { -126 } else { -1022 }, true),
            (1., if single { -127 } else { -1023 }, false),
            (1., i32::MIN, false),
            (-1., i32::MAX, false),
            (f64::INFINITY, -1, false),
            (f64::NAN, 1, false),
        ] {
            let mut cpu = Cpu::default();
            cpu.gpr[4] = v.image.stack;
            cpu.gpr[2] = 0x5678_0000_0000 | u64::from(n as u32);
            cpu.ymm[0][0] = if single {
                0xabcd_0000_0000 | u64::from((x as f32).to_bits())
            } else {
                x.to_bits()
            };
            let mut control = cpu.clone();
            assert_eq!(handler(&mut cpu) == 0, accepted, "{op}({x},{n})");
            if accepted {
                v.sys
                    .call(
                        &format!("ucrtbase.dll!{op}"),
                        &mut control,
                        &mut v.image,
                        false,
                        &[],
                    )
                    .unwrap();
                control.gpr[4] -= 8;
            }
            assert_eq!(cpu, control, "{op}({x},{n})");
        }
    }
}

#[test]
fn split_checks_the_entire_guest_write_and_preserves_neighbors() {
    let mut v = crate::tests::vm(&[0xc3]);
    let mut cpu = Cpu::default();
    cpu.fast.attach(&v.image);
    let addr = v.image.gs + 0x413;
    let p = v.image.writable(addr - 1, 10).unwrap();
    for (op, input, result, bytes) in [
        (
            "frexp",
            12f64.to_bits(),
            0.75f64.to_bits(),
            4i32.to_le_bytes().to_vec(),
        ),
        (
            "frexpf",
            1,
            0.5f32.to_bits() as u64,
            (-148i32).to_le_bytes().to_vec(),
        ),
        (
            "modf",
            (-8.25f64).to_bits(),
            (-0.25f64).to_bits(),
            (-8f64).to_le_bytes().to_vec(),
        ),
        (
            "modff",
            (-3f32).to_bits() as u64,
            (-0f32).to_bits() as u64,
            (-3f32).to_le_bytes().to_vec(),
        ),
    ] {
        let handler = resolve::<false>(op).unwrap();
        v.image.mem[p..p + 10].fill(0xca);
        cpu.ymm[0][0] = input;
        cpu.gpr[2] = v.image.base + v.image.main_len as u64 - bytes.len() as u64 + 1;
        let before = cpu.clone();
        assert_eq!(handler(&mut cpu), 1);
        assert_eq!(cpu, before);
        cpu.gpr[2] = addr;
        assert_eq!(handler(&mut cpu), 0);
        assert_eq!(cpu.ymm[0][0], result);
        let mut expected = [0xca; 10];
        expected[1..=bytes.len()].copy_from_slice(&bytes);
        assert_eq!(v.image.mem[p..p + 10], expected);
    }
}

#[test]
fn round_uses_windows_integer_widths_and_retries_domain_errors() {
    let mut v = crate::tests::vm(&[0xc3]);
    let errno = v.image.teb + 0x6050;
    for (op, x, want, error) in [
        ("lround", -2.5f64, 0xffff_fffd, false),
        ("lroundf", 2.5, 3, false),
        ("lroundl", -2147483648.0, 0x8000_0000, false),
        ("llround", 4294967296.5, 0x1_0000_0001, false),
        ("llroundf", -1.5, u64::MAX - 1, false),
        ("llroundl", i64::MIN as f64, 1 << 63, false),
        ("lround", 2147483647.5, 0x8000_0000, true),
        ("llround", 2f64.powi(63), 1 << 63, true),
        ("llround", f64::NAN, 1 << 63, true),
    ] {
        v.image.put64(errno, 7).unwrap();
        let mut cpu = Cpu::default();
        cpu.gpr[4] = v.image.stack;
        cpu.ymm[0][0] = if op.ends_with('f') {
            (x as f32).to_bits() as u64
        } else {
            x.to_bits()
        };
        let mut control = cpu.clone();
        assert_eq!(resolve::<false>(op).unwrap()(&mut cpu), u32::from(error));
        if error {
            assert_eq!(cpu, control);
        } else {
            assert_eq!(cpu.gpr[0], want);
            assert_eq!(cpu.ymm, control.ymm);
        }
        v.sys
            .call(
                &format!("ucrtbase.dll!{op}"),
                &mut control,
                &mut v.image,
                false,
                &[],
            )
            .unwrap();
        assert_eq!(control.gpr[0], want);
        assert_eq!(v.image.read64(errno).unwrap(), if error { 33 } else { 7 });
    }
}
