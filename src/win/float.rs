use std::io::Write;

const THREE_DIGIT_EXPONENTS: u64 = 0x10;
const STANDARD_ROUNDING: u64 = 0x20;

#[derive(Clone, Copy, Default)]
pub struct Flags {
    pub alternate: bool,
    pub sign: u8,
    pub zeros: usize,
}

pub fn write(
    out: &mut Vec<u8>,
    bits: u64,
    spec: u8,
    precision: Option<usize>,
    options: u64,
    flags: Flags,
) {
    let begin = out.len();
    let value = f64::from_bits(bits).abs();
    if bits >> 63 != 0 {
        out.push(b'-');
    } else if flags.sign != 0 {
        out.push(flags.sign);
    }
    let start = out.len();
    if !value.is_finite() {
        out.extend_from_slice(if value.is_infinite() {
            b"inf"
        } else if bits == 0xfff8_0000_0000_0000 {
            b"nan(ind)"
        } else if bits & (1 << 51) == 0 {
            b"nan(snan)"
        } else {
            b"nan"
        });
        if spec.is_ascii_uppercase() {
            out[start..].make_ascii_uppercase();
        }
        return;
    }

    let p = precision.unwrap_or(6);
    let kind = spec.to_ascii_lowercase();
    if kind == b'f' {
        write!(out, "{value:.p$}").unwrap();
        if options & STANDARD_ROUNDING == 0 {
            adjust_half(out, value.to_bits(), p as i32);
        }
        if flags.alternate && p == 0 {
            out.push(b'.');
        }
    } else if kind == b'g'
        && !flags.alternate
        && value < (1u64 << 53) as f64
        && value == (value as u64) as f64
        && (value < 10.0 || (value as u64).ilog10() < p.max(1) as u32)
    {
        if value < 10.0 {
            out.push(b'0' + value as u8);
        } else {
            write!(out, "{}", value as u64).unwrap();
        }
    } else {
        // %g chooses notation after rounding. Move the decimal point in those
        // same digits to avoid rounding twice near powers of ten.
        let general = kind == b'g';
        let frac = if general { p.saturating_sub(1) } else { p };
        // Every binary64 is a multiple of 2^-1074. Extra significant
        // digits would only add zeros that %g immediately removes.
        let frac = if general && !flags.alternate {
            frac.min(1074)
        } else {
            frac
        };
        write!(out, "{value:.frac$e}").unwrap();
        let sep = out.iter().rposition(|&c| c == b'e').unwrap();
        let mut exp = 0;
        for &c in &out[sep + 1..] {
            if c != b'-' {
                exp = exp * 10 + i32::from(c - b'0');
            }
        }
        if out[sep + 1] == b'-' {
            exp = -exp;
        }
        out.truncate(sep);
        if options & STANDARD_ROUNDING == 0 {
            adjust_half(out, value.to_bits(), frac as i32 - exp);
        }
        if general && !flags.alternate && frac != 0 {
            while out.last() == Some(&b'0') {
                out.pop();
            }
            if out.last() == Some(&b'.') {
                out.pop();
            }
        }
        if general && (-4..p.max(1) as i32).contains(&exp) {
            fixed(out, start, exp, flags.alternate);
        } else {
            if flags.alternate && frac == 0 {
                out.push(b'.');
            }
            out.push(if spec.is_ascii_uppercase() {
                b'E'
            } else {
                b'e'
            });
            out.push(if exp < 0 { b'-' } else { b'+' });
            let n = exp.unsigned_abs();
            if n >= 100 || options & THREE_DIGIT_EXPONENTS != 0 {
                out.push(b'0' + (n / 100) as u8);
            }
            out.push(b'0' + (n / 10 % 10) as u8);
            out.push(b'0' + (n % 10) as u8);
        }
    }
    let pad = flags.zeros.saturating_sub(out.len() - begin);
    if pad != 0 {
        prepend_zeros(out, start, pad);
    }
}

fn prepend_zeros(out: &mut Vec<u8>, start: usize, n: usize) {
    let end = out.len();
    out.resize(end + n, b'0');
    out.copy_within(start..end, start + n);
    out[start..start + n].fill(b'0');
}

fn fixed(out: &mut Vec<u8>, start: usize, exp: i32, alternate: bool) {
    if exp == 0 {
        if alternate && out.len() == start + 1 {
            out.push(b'.');
        }
        return;
    }
    if out.len() > start + 1 {
        out.remove(start + 1);
    }
    if exp < 0 {
        prepend_zeros(out, start, (1 - exp) as usize);
        out[start + 1] = b'.';
    } else {
        let point = start + exp as usize + 1;
        if point < out.len() {
            out.insert(point, b'.');
        } else {
            out.resize(point, b'0');
            if alternate {
                out.push(b'.');
            }
        }
    }
}

// Legacy UCRT rounds exact ties away from zero. For x = m * 2^b, m odd,
// x * 10^d is an even integer plus 1/2 iff b+d = -1 and m * 5^d is an
// integer congruent to 1 mod 4. Only those ties need changing after ties-even.
pub(super) fn adjust_half(out: &mut [u8], magnitude: u64, d: i32) {
    let e = (magnitude >> 52) as i32;
    let significand = (magnitude & ((1 << 52) - 1)) | (u64::from(e != 0) << 52);
    let shift = significand.trailing_zeros();
    if e.max(1) - 1075 + shift as i32 + d != -1 || significand == 0 {
        return;
    }
    let m = significand >> shift;
    if m & 3 == 1 && (d >= 0 || (d >= -22 && m.is_multiple_of(5u64.pow(-d as u32)))) {
        *out.last_mut().unwrap() += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn format(value: f64, spec: u8, p: Option<usize>, options: u64, flags: Flags) -> String {
        let mut out = b"x=".to_vec();
        write(&mut out, value.to_bits(), spec, p, options, flags);
        assert_eq!(&out[..2], b"x=");
        String::from_utf8(out.split_off(2)).unwrap()
    }

    fn simple(value: f64, spec: u8, p: Option<usize>) -> String {
        format(value, spec, p, 0, Flags::default())
    }

    #[test]
    fn significant_digits_and_notation() {
        assert_eq!(simple(1234.56789, b'g', None), "1234.57");
        assert_eq!(simple(1200.0, b'g', Some(3)), "1.2e+03");
        assert_eq!(simple(1200.0, b'g', Some(4)), "1200");
        assert_eq!(simple(0.000099999999, b'g', Some(5)), "0.0001");
        assert_eq!(simple(0.0000123, b'G', None), "1.23E-05");
        assert_eq!(simple(999.9, b'g', Some(3)), "1e+03");
        assert_eq!(simple(9.99, b'g', Some(0)), "1e+01");
        assert_eq!(simple(-9.0, b'g', Some(0)), "-9");
        assert_eq!(simple(10.0, b'g', Some(0)), "1e+01");
        assert_eq!(simple(0.0, b'g', Some(0)), "0");
        assert_eq!(simple(-0.0, b'g', None), "-0");
        assert_eq!(simple(4.5, b'E', None), "4.500000E+00");
        assert_eq!(simple(0.0, b'e', Some(0)), "0e+00");
        assert_eq!(simple(f64::MAX, b'g', None), "1.79769e+308");
        assert_eq!(simple(f64::from_bits(1), b'g', None), "4.94066e-324");
        assert_eq!(simple(0.125, b'g', Some(4096)), "0.125");
    }

    #[test]
    fn ucrt_halfway_rounding() {
        for (value, spec, p, legacy, standard) in [
            (2.5, b'f', 0, "3", "2"),
            (-0.125, b'f', 2, "-0.13", "-0.12"),
            (125.0, b'g', 2, "1.3e+02", "1.2e+02"),
            (1250.0, b'E', 1, "1.3E+03", "1.2E+03"),
            (101.0, b'g', 2, "1e+02", "1e+02"),
            (0.375, b'g', 2, "0.38", "0.38"),
            (2.5f64.next_down(), b'e', 0, "2e+00", "2e+00"),
            (2.5f64.next_up(), b'e', 0, "3e+00", "3e+00"),
        ] {
            assert_eq!(simple(value, spec, Some(p)), legacy);
            assert_eq!(
                format(value, spec, Some(p), STANDARD_ROUNDING, Flags::default()),
                standard
            );
        }
    }

    #[test]
    fn alternate_padding_and_legacy_exponents() {
        let alt = Flags {
            alternate: true,
            ..Flags::default()
        };
        assert_eq!(format(0.0, b'g', None, 0, alt), "0.00000");
        assert_eq!(format(12.0, b'g', Some(2), 0, alt), "12.");
        assert_eq!(format(3.0, b'g', Some(0), 0, alt), "3.");
        assert_eq!(format(0.012, b'g', Some(4), 0, alt), "0.01200");
        assert_eq!(format(2e7, b'G', Some(0), 0, alt), "2.E+07");
        assert_eq!(
            format(2.0, b'e', Some(0), THREE_DIGIT_EXPONENTS, alt),
            "2.e+000"
        );
        let padded = Flags {
            sign: b'+',
            zeros: 10,
            alternate: false,
        };
        assert_eq!(format(1.25, b'f', Some(2), 0, padded), "+000001.25");
        assert_eq!(format(-0.0, b'E', Some(1), 0, padded), "-000.0E+00");
    }

    #[test]
    fn special_values() {
        assert_eq!(simple(f64::INFINITY, b'g', None), "inf");
        assert_eq!(simple(f64::NEG_INFINITY, b'E', None), "-INF");
        assert_eq!(simple(f64::NAN, b'f', None), "nan");
        assert_eq!(
            simple(f64::from_bits(0x7ff0_0000_0000_0001), b'G', None),
            "NAN(SNAN)"
        );
        assert_eq!(
            simple(f64::from_bits(0xfff8_0000_0000_0000), b'e', None),
            "-nan(ind)"
        );
    }
}
