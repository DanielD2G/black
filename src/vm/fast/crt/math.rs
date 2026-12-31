use super::{Cpu, Handler};
use crate::win::math;
use std::ops::Rem;

// For normal operands and results a power-of-two scale changes only the
// biased exponent. Keep the full signed EDX until both bounds are checked.
extern "C" fn scale<const SINGLE: bool>(cpu: &mut Cpu) -> u32 {
    let (bits, shift, mask) = if SINGLE {
        (cpu.ymm[0][0] & 0xffff_ffff, 23, 0xff)
    } else {
        (cpu.ymm[0][0], 52, 0x7ff)
    };
    let exponent = (bits >> shift) & mask;
    let delta = cpu.gpr[2] as i32 as i64;
    let adjusted = exponent.wrapping_add_signed(delta);
    if (1..mask).contains(&exponent) && (1..mask).contains(&adjusted) {
        cpu.ymm[0][0] = bits.wrapping_add((delta as u64) << shift);
    } else if bits & ((1 << shift) * (mask + 1) - 1) == 0 {
        cpu.ymm[0][0] = bits; // Either signed zero, even for extreme EDX.
    } else {
        return 1;
    }
    0
}

extern "C" fn round<const SINGLE: bool, const WIDE: bool>(cpu: &mut Cpu) -> u32 {
    let Some(z) = math::rounded(cpu.ymm[0][0], SINGLE, WIDE) else {
        return 1;
    };
    cpu.gpr[0] = z;
    0
}

// Resolve the operation and precision once, before entering the hot path.
// Exceptional results go through the CRT to honor _matherr/errno and the
// guest DLL's handling of NaN payloads and range errors.
extern "C" fn finite(cpu: &mut Cpu) -> u32 {
    cpu.gpr[0] = f64::from_bits(cpu.ymm[0][0]).is_finite().into();
    0
}

/// OWN tells our library from one that the program brought.
pub(super) fn resolve<const OWN: bool>(op: &str) -> Option<Handler> {
    if !*super::super::options::MATH {
        return None;
    }
    macro_rules! split {
        ($op:ident, $ty:ty, $out:ty) => {{
            extern "C" fn call(cpu: &mut Cpu) -> u32 {
                let x = <$ty>::from_bits(cpu.ymm[0][0] as _);
                if !x.is_finite() {
                    return 1;
                }
                let Some(dst) = cpu.fast.write(cpu.gpr[2], size_of::<$out>()) else {
                    return 1;
                };
                // libm needs aligned storage. The validated guest span may
                // be unaligned and never passes through the host ABI.
                let mut part = <$out>::default();
                let value = unsafe { math::$op(x, &mut part) };
                unsafe { dst.cast::<$out>().write_unaligned(part) };
                cpu.ymm[0][0] = value.to_bits() as u64;
                0
            }
            call
        }};
    }
    macro_rules! scalar {
        ($ty:ty, |$x:ident $(, $y:ident)?| $expr:expr $(, $method:ident)?) => {{
            extern "C" fn call<const OWN: bool>(cpu: &mut Cpu) -> u32 {
                let $x = <$ty>::from_bits(cpu.ymm[0][0] as _);
                $(let $y = <$ty>::from_bits(cpu.ymm[1][0] as _);)?
                let z = $expr;
                if !z.is_finite() || z.is_subnormal()
                    $(|| z == 0.0 && $x != 0.0 && matches!(stringify!($method), "exp" | "exp2" | "powf")
                        && !(OWN && $x.is_finite() && super::vanishes(cpu)))?
                {
                    return 1;
                }
                cpu.ymm[0][0] = z.to_bits() as u64;
                0
            }
            call::<OWN>
        }};
    }
    macro_rules! dispatch {
        ($($symbol:literal => $method:ident $(($arg:ident))?),+ $(,)?) => {
            match op {
                $($symbol => Some(scalar!(f64, |x $(, $arg)?| x.$method($($arg)?), $method)),
                  concat!($symbol, "f") => Some(scalar!(f32, |x $(, $arg)?| x.$method($($arg)?), $method)),)+
                _ => None,
            }
        }
    }
    Some(match op {
        "_finite" => finite,
        "ldexp" | "scalbn" | "_scalb" => scale::<false>,
        "ldexpf" | "scalbnf" => scale::<true>,
        "frexp" => split!(frexp, f64, i32),
        "frexpf" => split!(frexpf, f32, i32),
        "modf" => split!(modf, f64, f64),
        "modff" => split!(modff, f32, f32),
        "lround" | "lroundl" => round::<false, false>,
        "lroundf" => round::<true, false>,
        "llround" | "llroundl" => round::<false, true>,
        "llroundf" => round::<true, true>,
        "_hypot" => scalar!(f64, |x, y| x.hypot(y)),
        "erf" => scalar!(f64, |x| unsafe { math::erf(x) }),
        "erff" => scalar!(f32, |x| unsafe { math::erff(x) }),
        "nextafter" => scalar!(f64, |x, y| unsafe { math::nextafter(x, y) }),
        "nextafterf" => scalar!(f32, |x, y| unsafe { math::nextafterf(x, y) }),
        "lgamma" | "lgammal" => scalar!(f64, |x| unsafe { math::lgamma_r(x, &mut 0) }),
        "lgammaf" => scalar!(f32, |x| unsafe {
            math::lgamma_r(f64::from(x), &mut 0) as f32
        }),
        "log1pl" => scalar!(f64, |x| x.ln_1p()),
        "expm1l" => scalar!(f64, |x| x.exp_m1()),
        _ => {
            return dispatch! {
                "sin" => sin, "cos" => cos, "tan" => tan, "atan2" => atan2(y),
                "atan" => atan, "asin" => asin, "acos" => acos, "hypot" => hypot(y),
                "exp" => exp, "log" => ln, "pow" => powf(y), "sqrt" => sqrt,
                "ceil" => ceil, "floor" => floor, "round" => round, "trunc" => trunc,
                "log2" => log2, "log10" => log10, "exp2" => exp2, "fabs" => abs,
                "fmin" => min(y), "fmax" => max(y), "fmod" => rem(y),
                "sinh" => sinh, "cosh" => cosh, "tanh" => tanh, "asinh" => asinh,
                "expm1" => exp_m1, "log1p" => ln_1p,
            };
        }
    })
}

#[cfg(test)]
mod tests;
