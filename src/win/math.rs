use super::*;

#[link(name = "m")]
unsafe extern "C" {
    pub(crate) fn lgamma_r(x: f64, sign: *mut i32) -> f64;
    fn ldexp(x: f64, exponent: i32) -> f64;
    fn ldexpf(x: f32, exponent: i32) -> f32;
    pub(crate) fn frexp(x: f64, exponent: *mut i32) -> f64;
    pub(crate) fn frexpf(x: f32, exponent: *mut i32) -> f32;
    pub(crate) fn modf(x: f64, whole: *mut f64) -> f64;
    pub(crate) fn modff(x: f32, whole: *mut f32) -> f32;
    pub(crate) fn erf(x: f64) -> f64;
    pub(crate) fn erff(x: f32) -> f32;
    pub(crate) fn nextafter(x: f64, y: f64) -> f64;
    pub(crate) fn nextafterf(x: f32, y: f32) -> f32;
}

// Windows long is 32 bits even on x64. Bound the rounded value before
// converting, since Rust saturates out-of-range float-to-integer casts.
#[inline]
pub(crate) fn rounded(bits: u64, single: bool, wide: bool) -> Option<u64> {
    let x = if single {
        f64::from(f32::from_bits(bits as u32))
    } else {
        f64::from_bits(bits)
    };
    let z = x.round();
    let min = if wide {
        i64::MIN as f64
    } else {
        i32::MIN as f64
    };
    if !(min..-min).contains(&z) {
        return None;
    }
    Some(if wide {
        z as i64 as u64
    } else {
        z as i32 as u32 as u64
    })
}

pub(super) fn round_integer(cpu: &Cpu, image: &mut Image, function: &str) -> Result<u64> {
    let wide = function.starts_with("ll");
    if let Some(value) = rounded(cpu.ymm[0][0], function.ends_with('f'), wide) {
        return Ok(value);
    }
    convert::errno(image, 33)?;
    Ok(if wide {
        i64::MIN as u64
    } else {
        i32::MIN as u32 as u64
    })
}

pub(super) fn split(cpu: &mut Cpu, image: &mut Image, function: &str) -> Result<()> {
    let width = if function == "modf" { 8 } else { 4 };
    let p = image.writable(cpu.gpr[2], width)?;
    let bits = cpu.ymm[0][0];
    macro_rules! split {
        ($op:ident, $ty:ty, $init:expr) => {{
            let mut output = $init;
            let result = unsafe { $op(<$ty>::from_bits(bits as _), &mut output) };
            image.mem[p..p + width].copy_from_slice(&output.to_le_bytes());
            result.to_bits() as u64
        }};
    }
    cpu.ymm[0][0] = match function {
        "frexp" => split!(frexp, f64, 0i32),
        "frexpf" => split!(frexpf, f32, 0i32),
        "modf" => split!(modf, f64, 0f64),
        "modff" => split!(modff, f32, 0f32),
        _ => unreachable!(),
    };
    Ok(())
}

pub(super) fn scale_binary(cpu: &mut Cpu, image: &mut Image, single: bool) -> Result<()> {
    // The second argument occupies RDX even though the first is in XMM0.
    let exponent = cpu.gpr[2] as i32;
    let bits = cpu.ymm[0][0];
    let range_error = if single {
        let x = f32::from_bits(bits as u32);
        let y = unsafe { ldexpf(x, exponent) };
        cpu.ymm[0][0] = u64::from(y.to_bits());
        x.is_finite() && x != 0.0 && (y.is_infinite() || y == 0.0)
    } else {
        let x = f64::from_bits(bits);
        let y = unsafe { ldexp(x, exponent) };
        cpu.ymm[0][0] = y.to_bits();
        x.is_finite() && x != 0.0 && (y.is_infinite() || y == 0.0)
    };
    if range_error {
        let p = image.writable(image.teb + 0x6050, 4)?;
        image.mem[p..p + 4].copy_from_slice(&34u32.to_le_bytes());
    }
    Ok(())
}

#[test]
fn crt_binary_scale_uses_integer_exponent_and_preserves_signed_zero() {
    let mut image = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&image);
    let mut cpu = Cpu::default();
    let p = image.writable(image.teb + 0x6050, 4).unwrap();
    for (op, x, n, want, err) in [
        ("ldexp", 1.5f64, -3, 0.1875f64, 0u32),
        ("ldexp", 1., -1074, f64::from_bits(1), 0),
        ("ldexp", 1., -1075, 0., 34),
        ("ldexp", -0., i32::MAX, -0., 0),
        ("ldexp", -1., 1024, f64::NEG_INFINITY, 34),
        ("ldexpf", 1., -149, f32::from_bits(1) as f64, 0),
        ("scalbnf", -1., i32::MIN, -0., 34),
        ("scalbn", 0.5, 1024, f64::from_bits(2046 << 52), 0),
        ("_scalb", f64::INFINITY, -10, f64::INFINITY, 0),
    ] {
        let bits = |v: f64| {
            if op.ends_with('f') {
                u64::from((v as f32).to_bits())
            } else {
                v.to_bits()
            }
        };
        image.mem[p..p + 4].fill(0);
        cpu.gpr[4] = image.stack - 64;
        cpu.gpr[0] = 42;
        cpu.gpr[2] = 0x1234_5678_0000_0000 | n as u32 as u64;
        cpu.ymm[0][0] = bits(x);
        cpu.ymm[1][0] = 38.0f64.to_bits();
        sys.call(
            &format!("api-ms-win-crt-math-l1-1-0.dll!{op}"),
            &mut cpu,
            &mut image,
            false,
            b"",
        )
        .unwrap();
        assert_eq!(cpu.ymm[0][0], bits(want), "{op}({x}, {n})");
        assert_eq!(cpu.gpr[0], 42);
        assert_eq!(image.mem[p..p + 4], err.to_le_bytes());
    }
}

/// The class of a number, with the values of `FP_NAN` and its companions.
pub(super) fn class(bits: u64, single: bool) -> u64 {
    use std::num::FpCategory::*;
    let class = if single {
        f32::from_bits(bits as u32).classify()
    } else {
        f64::from_bits(bits).classify()
    };
    let code: i16 = match class {
        Infinite => 1,
        Nan => 2,
        Zero => 0,
        Normal => -1,
        Subnormal => -2,
    };
    code as u16 as u64
}

pub(super) fn scalar(cpu: &mut Cpu, function: &str) {
    macro_rules! evaluate {
        ($op:expr, $ty:ty, $erf:ident, $next:ident) => {{
            let x = <$ty>::from_bits(cpu.ymm[0][0] as _);
            let y = <$ty>::from_bits(cpu.ymm[1][0] as _);
            match $op {
                "sinh" => x.sinh(),
                "cosh" => x.cosh(),
                "tanh" => x.tanh(),
                "asinh" => x.asinh(),
                "erf" => unsafe { $erf(x) },
                "nextafter" => unsafe { $next(x, y) },
                "sin" => x.sin(),
                "cos" => x.cos(),
                "tan" => x.tan(),
                "atan2" => x.atan2(y),
                "hypot" => x.hypot(y),
                "atan" => x.atan(),
                "acos" => x.acos(),
                "asin" => x.asin(),
                "pow" => x.powf(y),
                "exp" => x.exp(),
                "expm1" => x.exp_m1(),
                "log1p" => x.ln_1p(),
                "lgamma" => unsafe { lgamma_r(f64::from(x), &mut 0) as $ty },
                "log" => x.ln(),
                "sqrt" => x.sqrt(),
                "fmod" => x % y,
                "ceil" => x.ceil(),
                "floor" => x.floor(),
                "round" => x.round(),
                "trunc" => x.trunc(),
                "log2" => x.log2(),
                "log10" => x.log10(),
                "exp2" => x.exp2(),
                "fabs" => x.abs(),
                "fmin" => x.min(y),
                "fmax" => x.max(y),
                "copysign" => x.copysign(y),
                _ => unreachable!(),
            }
        }};
    }
    let function = function.strip_prefix('_').unwrap_or(function);
    cpu.ymm[0][0] = if let Some(op) = function.strip_suffix('f').filter(|_| function != "erf") {
        u64::from(evaluate!(op, f32, erff, nextafterf).to_bits())
    } else {
        evaluate!(
            match function {
                "log1pl" => "log1p",
                "expm1l" => "expm1",
                "lgammal" => "lgamma",
                "copysignl" => "copysign",
                _ => function,
            },
            f64,
            erf,
            nextafter
        )
        .to_bits()
    };
}

#[test]
fn crt_math_keeps_double_precision_and_x64_float_registers() {
    let mut image = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&image);
    let mut cpu = Cpu::default();
    for (op, x, y, want) in [
        (
            "log2",
            1.0_f64 + f64::EPSILON,
            0.0_f64,
            (1.0_f64 + f64::EPSILON).log2(),
        ),
        ("log2", 0., 0., f64::NEG_INFINITY),
        ("sinh", 0., 0., 0.),
        ("cosh", 0., 0., 1.),
        ("tanh", f64::INFINITY, 0., 1.),
        ("asinh", -0., 0., -0.),
        ("erf", f64::NEG_INFINITY, 0., -1.),
        ("ceil", 1.25, 0., 2.),
        ("pow", 5., 3., 125.),
        ("hypot", -3., 4., 5.),
        ("hypot", 0., -2., 2.),
        ("hypot", 3e30, 4e30, 5e30),
        ("hypot", 3e-30, 4e-30, 5e-30),
        ("exp2", 12., 0., 4096.),
        ("fmod", -7., 3., -1.),
    ] {
        cpu.gpr[4] = image.stack - 64;
        cpu.gpr[0] = 42;
        cpu.ymm[0][0] = x.to_bits();
        cpu.ymm[1][0] = y.to_bits();
        sys.call(
            &format!("api-ms-win-crt-math-l1-1-0.dll!{op}"),
            &mut cpu,
            &mut image,
            false,
            b"",
        )
        .unwrap();
        assert_eq!(cpu.gpr[0], 42);
        assert_eq!(f64::from_bits(cpu.ymm[0][0]), want);
        cpu.ymm[0][0] = (x as f32).to_bits() as u64;
        cpu.ymm[1][0] = (y as f32).to_bits() as u64;
        sys.call(
            &format!("api-ms-win-crt-math-l1-1-0.dll!{op}f"),
            &mut cpu,
            &mut image,
            false,
            b"",
        )
        .unwrap();
        let expected = if x == 1.0 + f64::EPSILON {
            0.
        } else {
            want as f32
        };
        assert_eq!(f32::from_bits(cpu.ymm[0][0] as u32), expected);
    }
}

#[test]
fn split_result_uses_guest_pointer_size_and_keeps_signed_parts() {
    let mut image = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&image);
    let mut cpu = Cpu::default();
    cpu.gpr[4] = image.stack - 64;
    let addr = image.gs + 0x413;
    for (name, input, returned, bytes) in [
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
        let p = image.writable(addr - 1, 10).unwrap();
        image.mem[p..p + 10].fill(0xca);
        cpu.gpr[2] = addr;
        cpu.ymm[0][0] = input;
        sys.call(
            &format!("api-ms-win-crt-math-l1-1-0.dll!{name}"),
            &mut cpu,
            &mut image,
            false,
            b"",
        )
        .unwrap();
        assert_eq!(cpu.ymm[0][0], returned, "{name}");
        assert_eq!(image.mem[p], 0xca);
        assert_eq!(image.mem[p + 1..p + 1 + bytes.len()], bytes);
        assert!(
            image.mem[p + 1 + bytes.len()..p + 10]
                .iter()
                .all(|&v| v == 0xca)
        );
        cpu.gpr[2] = u64::MAX;
        cpu.ymm[0][0] = input;
        assert!(split(&mut cpu, &mut image, name).is_err());
        assert_eq!(cpu.ymm[0][0], input);
    }
}

#[test]
fn adjacent_values_use_the_width_of_the_caller() {
    let mut cpu = Cpu::default();
    cpu.ymm[0][0] = 1f64.to_bits();
    cpu.ymm[1][0] = 2f64.to_bits();
    scalar(&mut cpu, "nextafter");
    assert_eq!(cpu.ymm[0][0], 1f64.to_bits() + 1);
    cpu.ymm[0][0] = 1f32.to_bits() as u64;
    cpu.ymm[1][0] = (-1f32).to_bits() as u64;
    scalar(&mut cpu, "nextafterf");
    assert_eq!(cpu.ymm[0][0], 1f32.to_bits() as u64 - 1);
}
