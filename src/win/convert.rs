use super::*;
use nls::languages::Language;

mod digits;
pub(super) use digits::digits;

pub(super) fn errno(img: &mut Image, code: u32) -> Result<()> {
    let p = img.writable(img.teb + 0x6050, 4)?;
    img.mem[p..p + 4].copy_from_slice(&code.to_le_bytes());
    Ok(())
}

pub(super) fn integer(img: &mut Image, cpu: &Cpu, op: &str) -> Result<u64> {
    let src = cpu.gpr[1];
    let simple = !op.contains("str") && !op.contains("wcs");
    let end = if simple { 0 } else { cpu.gpr[2] };
    let wide = op.contains('w');
    let step = if wide { 2 } else { 1 };
    let radix = if simple { 10 } else { cpu.gpr[8] as u32 };
    let unsigned = op.contains("tou");
    let bits = if op.ends_with("ll") || op.ends_with("64") {
        64
    } else {
        32
    };
    if end != 0 {
        img.put64(end, src)?
    }
    if radix == 1 || radix > 36 || src == 0 {
        errno(img, 22)?;
        return Ok(0);
    }
    let p = img.offset(src, step)?;
    let bytes = &img.mem[p..];
    let get = |i: usize| {
        let j = i * step;
        if i >= 1 << 20 || wide && bytes.get(j + 1) != Some(&0) {
            0
        } else {
            bytes.get(j).copied().unwrap_or(0)
        }
    };
    let (value, i, overflow, consumed) = parse_integer(get, radix, unsigned, bits);
    img.offset(src, (i + 1) * step)?;
    if end != 0 && consumed {
        img.put64(end, src + (i * step) as u64)?
    }
    if overflow {
        errno(img, 34)?;
    }
    Ok(value)
}

pub(crate) fn parse_integer(
    get: impl Fn(usize) -> u8,
    mut radix: u32,
    unsigned: bool,
    bits: u32,
) -> (u64, usize, bool, bool) {
    let mut i = 0;
    while matches!(get(i), 9..=13 | 32) {
        i += 1
    }
    let neg = get(i) == b'-';
    i += usize::from(neg || get(i) == b'+');
    if (radix == 16 || radix == 0)
        && get(i) == b'0'
        && matches!(get(i + 1), b'x' | b'X')
        && get(i + 2).is_ascii_hexdigit()
    {
        radix = 16;
        i += 2;
    } else if radix == 0 {
        radix = if get(i) == b'0' { 8 } else { 10 }
    }
    let start = i;
    let mask = u64::MAX >> (64 - bits);
    let max = if unsigned {
        mask
    } else {
        (mask >> 1) + u64::from(neg)
    };
    let mut n = 0u64;
    let mut overflow = false;
    while let Some(digit) = (get(i) as char).to_digit(radix) {
        let (v, over) = n.overflowing_mul(radix as u64);
        let (v, carry) = v.overflowing_add(digit as u64);
        overflow |= over || carry || v > max;
        n = v;
        i += 1;
    }
    if i == start {
        return (0, i, false, false);
    }
    if overflow {
        n = max;
    }
    if neg && (!unsigned || !overflow) {
        n = n.wrapping_neg() & mask;
    }
    (n, i, overflow, true)
}

pub(super) fn floating(img: &mut Image, cpu: &mut Cpu, op: &str) -> Result<u64> {
    let src = cpu.gpr[1];
    let end = if matches!(op, "atof" | "_wtof") {
        0
    } else {
        cpu.gpr[2]
    };
    let single = matches!(op, "strtof" | "wcstof");
    let (bits, consumed, range) = if src == 0 {
        errno(img, 22)?;
        (0, 0, false)
    } else if matches!(op, "wcstod" | "wcstof" | "_wtof") {
        read_float::<2>(img, src, single)?
    } else {
        read_float::<1>(img, src, single)?
    };
    if end != 0 {
        img.put64(end, src + consumed as u64)?;
    }
    if range {
        errno(img, 34)?;
    }
    cpu.ymm[0][0] = bits;
    Ok(cpu.gpr[0])
}

fn read_float<const STEP: usize>(
    img: &Image,
    src: u64,
    single: bool,
) -> Result<(u64, usize, bool)> {
    let p = img.offset(src, STEP)?;
    let available = if src.wrapping_sub(img.base) < img.main_len as u64 {
        img.main_len - p
    } else {
        img.windows
            .iter()
            .find_map(|w| {
                let delta = src.wrapping_sub(w.start);
                (crate::pe::page_rights(w.protection) != 1
                    && delta < w.size
                    && w.offset + delta as usize == p)
                    .then(|| (w.size - delta) as usize)
            })
            .ok_or("unmapped floating-point string")?
    };
    let bytes = &img.mem[p..p + available.min(STEP << 20)];
    parse_float::<STEP>(bytes, single)
}

pub(crate) fn parse_float<const STEP: usize>(
    bytes: &[u8],
    single: bool,
) -> Result<(u64, usize, bool)> {
    let get = |i: usize| -> Result<u8> {
        let unit = bytes
            .get(i..i + STEP)
            .ok_or("unterminated floating-point string")?;
        Ok(if STEP == 2 && unit[1] != 0 {
            0
        } else {
            unit[0]
        })
    };
    let mut i = 0;
    while matches!(get(i)?, 9..=13 | 32) {
        i += STEP;
    }
    let sign_bit = if single { 1 << 31 } else { 1u64 << 63 };
    let inf = if single {
        f32::INFINITY.to_bits() as u64
    } else {
        f64::INFINITY.to_bits()
    };
    let negative = get(i)? == b'-';
    let sign = if negative { sign_bit } else { 0 };
    if negative || get(i)? == b'+' {
        i += STEP;
    }
    let prefix = |start: usize, name: &[u8]| -> Result<bool> {
        for (j, ch) in name.iter().enumerate() {
            if !get(start + j * STEP)?.eq_ignore_ascii_case(ch) {
                return Ok(false);
            }
        }
        Ok(true)
    };
    if prefix(i, b"inf")? {
        i += 3 * STEP;
        if prefix(i, b"inity")? {
            i += 5 * STEP;
        }
        return Ok((sign | inf, i, false));
    }
    if prefix(i, b"nan")? {
        i += 3 * STEP;
        let mut bits = sign | (sign_bit - 1);
        if get(i)? == b'(' {
            let mut j = i + STEP;
            while get(j)?.is_ascii_alphanumeric() || get(j)? == b'_' {
                j += STEP;
            }
            if get(j)? == b')' {
                if prefix(i, b"(snan)")? {
                    bits = sign | inf | 1;
                } else if prefix(i, b"(ind)")? {
                    bits = sign_bit | inf | ((sign_bit - inf) >> 1);
                }
                i = j + STEP;
            }
        }
        return Ok((bits, i, false));
    }
    let start = i;
    let hex = prefix(i, b"0x")?;
    if hex {
        i += 2 * STEP;
    }
    let mut dot = false;
    let mut digits = false;
    let mut nonzero = false;
    let mut mantissa = 0u64;
    let mut power = 0i32;
    loop {
        let ch = get(i)?;
        if ch == b'.' && !dot {
            dot = true;
        } else if hex {
            let Some(digit) = (ch as char).to_digit(16) else {
                break;
            };
            digits = true;
            if mantissa < 1 << 60 {
                mantissa = (mantissa << 4) | digit as u64;
            } else {
                // Preserve a sticky bit for rounding beyond the first 16 significant digits.
                mantissa |= u64::from(digit != 0);
                power += 4;
            }
            if dot {
                power -= 4;
            }
        } else if ch.is_ascii_digit() {
            digits = true;
            nonzero |= ch != b'0';
        } else {
            break;
        }
        i += STEP;
    }
    if !digits {
        return Ok(if hex {
            (sign, start + STEP, false)
        } else {
            (0, 0, false)
        });
    }
    if get(i)?.to_ascii_lowercase() == if hex { b'p' } else { b'e' } {
        let mut j = i + STEP;
        let minus = get(j)? == b'-';
        if minus || get(j)? == b'+' {
            j += STEP;
        }
        let mut exponent = 0i32;
        while let ch @ b'0'..=b'9' = get(j)? {
            if hex {
                exponent = (exponent * 10 + i32::from(ch - b'0')).min(1 << 24);
            }
            j += STEP;
            i = j;
        }
        power += if minus { -exponent } else { exponent };
    }
    let bits = if hex {
        nonzero = mantissa != 0;
        binary_float(mantissa, power, single)
    } else if STEP == 1 {
        decimal(&bytes[start..i], single)?
    } else {
        let len = (i - start) / STEP;
        let mut stack = [0u8; 128];
        let mut heap;
        let buf = if len <= stack.len() {
            &mut stack[..len]
        } else {
            heap = vec![0; len];
            &mut heap[..]
        };
        for (b, unit) in buf.iter_mut().zip(bytes[start..i].as_chunks::<STEP>().0) {
            *b = unit[0];
        }
        decimal(buf, single)?
    };
    Ok((sign | bits, i, bits == inf || bits == 0 && nonzero))
}

fn decimal(bytes: &[u8], single: bool) -> Result<u64> {
    let token = std::str::from_utf8(bytes).map_err(|_| "invalid decimal token")?;
    if single {
        token.parse::<f32>().map(|v| v.to_bits() as u64)
    } else {
        token.parse::<f64>().map(f64::to_bits)
    }
    .map_err(|_| "invalid decimal number".into())
}

fn binary_float(mantissa: u64, power: i32, single: bool) -> u64 {
    if mantissa == 0 {
        return 0;
    }
    let (fraction, bias) = if single { (23, 127) } else { (52, 1023) };
    let leading = mantissa.leading_zeros();
    let exponent = 63 - leading as i32 + power;
    if exponent > bias {
        return ((bias * 2 + 1) as u64) << fraction;
    }
    let shift = 63 - fraction + (1 - bias - exponent).max(0);
    if shift > 64 {
        return 0;
    }
    let normalized = (mantissa << leading) as u128;
    let value = normalized >> shift;
    let halfway = 1u128 << (shift - 1);
    let tail = normalized & (2 * halfway - 1);
    let round = tail > halfway || tail == halfway && value & 1 != 0;
    // Adding the implicit bit also propagates carries across subnormal/normal boundaries.
    (((exponent + bias - 1).max(0) as u64) << fraction) + value as u64 + u64::from(round)
}

pub(super) fn locale(img: &mut Image, cpu: &Cpu, op: &str) -> Result<u64> {
    const GENITIVE: u32 = 0x1000_0000;
    let wide = op != "GetLocaleInfoA";
    let Some(id) = nls::resolve(img, cpu.gpr[1], op == "GetLocaleInfoEx") else {
        set_error(img, 87)?;
        return Ok(0);
    };
    let known = nls::language(id);
    let invariant = id == nls::INVARIANT;
    let neutral = !invariant && id == known.parent && op == "GetLocaleInfoEx";
    // Windows translates the names that are for display into the language of the player.
    let native = std::ptr::eq(known, nls::languages::user());
    let ty = cpu.gpr[2] as u32;
    let key = ty & 0xffff;
    let out = cpu.gpr[8];
    let cap = cpu.gpr[9] as u32 as usize;
    if cap > i32::MAX as usize || cap != 0 && out == 0 {
        set_error(img, 87)?;
        return Ok(0);
    }
    let short_date = time::default_pattern(true, 1, id).unwrap();
    let long_date = time::default_pattern(true, 2, id).unwrap();
    let bit = |on: bool| if on { "1" } else { "0" };
    // Whether a pattern begins with the month, the day or the year.
    let order = |pattern: &str| {
        let pattern = pattern.replace("dddd", "");
        match pattern.trim_start_matches([',', ' ']).as_bytes() {
            [b'd', ..] => "1",
            [b'y', ..] => "2",
            _ => "0",
        }
    };
    let owned;
    let text = match key {
        1 if invariant => "007f",
        2 | 0x72 | 0x73 if invariant => "Invariant Language (Invariant Country)",
        3 if invariant => "IVL",
        4 | 0x1001 | 0x6f if invariant => "Invariant Language",
        6 | 8 | 0x1002 if invariant => "Invariant Country",
        7 if invariant => "",
        13 if invariant => "0",
        20 if invariant => "¤",
        21 if invariant => "XDR",
        34 | 35 | 37..=39 if invariant => "1",
        0x59 if invariant => "iv",
        0x5a if invariant => "IV",
        9 if invariant => "0409",
        1 | 9 => {
            owned = format!("{:04x}", known.id);
            &owned
        }
        2 | 0x72 | 0x73 => {
            let (language, country) = if key == 0x73 || key == 2 && native {
                (known.native_language, known.native_country)
            } else {
                (known.language, known.country)
            };
            if neutral {
                language
            } else {
                // Chinese already ends with its script between parentheses.
                owned = match language.strip_suffix(')') {
                    Some(start) => format!("{start}, {country})"),
                    None => format!("{language} ({country})"),
                };
                &owned
            }
        }
        3 => known.abbreviation,
        4 => known.native_language,
        0x6f if native => known.native_language,
        0x1001 | 0x6f => known.language,
        5 | 10 => known.calling_code,
        13 => bit(known.id == 0x409),
        18 | 36 | 0x1009 | 0x1010 => "1",
        8 => known.native_country,
        6 if native => known.native_country,
        6 | 0x1002 => known.country,
        7 => known.country_abbreviation,
        // Those of the conversions that Black has, whatever the language.
        11 => "437",
        0x1004 => "1252",
        12 => {
            if known.decimal == "," {
                ";"
            } else {
                ","
            }
        }
        14 | 22 => known.decimal,
        15 | 23 => known.thousands,
        16 | 24 => "3;0",
        17 => "2",
        25 | 26 => known.currency_digits,
        19 => "0123456789",
        20 => known.currency,
        21 => known.currency_code,
        27 => known.positive,
        28 => known.negative,
        29 => {
            let at = short_date.find(['/', '.', '-']).unwrap_or(0);
            &short_date[at..=at]
        }
        30 => ":",
        31 => short_date,
        32 => long_date,
        33 => order(short_date),
        34 => order(long_date),
        35 => bit(known.time.contains('H')),
        37 => bit(known.time.contains("HH") || known.time.contains("hh")),
        38 => bit(short_date.contains("dd")),
        39 => bit(short_date.contains("MM")),
        0x1005 => bit(known.time.starts_with('t')),
        0x100b | 0x100d => "0",
        0x100c => known.first_day,
        40 => known.am,
        41 => known.pm,
        0x2a..=0x30 => Language::item(known.days, key as usize - 0x2a),
        0x31..=0x37 => Language::item(known.short_days, key as usize - 0x31),
        0x38..=0x43 if ty & GENITIVE != 0 => known.month_of_day(key as usize - 0x38),
        0x38..=0x43 => Language::item(known.months, key as usize - 0x38),
        0x44..=0x4f => Language::item(known.short_months, key as usize - 0x44),
        0x50 => "+",
        0x51 => "-",
        0x59 => &known.name[..2],
        0x5a => known.iso_country(),
        0x5b => known.geo,
        0x5c if invariant => "",
        0x5c if neutral => known.neutral,
        0x5c => known.name,
        0x71 => bit(neutral),
        0x78 => time::default_pattern(true, 0x80, id).unwrap(),
        0x79 if invariant => "HH:mm",
        0x79 => known.short_time,
        0x1003 => time::default_pattern(false, 0, id).unwrap(),
        0x1006 => time::default_pattern(true, 8, id).unwrap(),
        0x100e | 0x100f => "",
        0x1011 => "10000",
        _ => {
            set_error(img, 1004)?;
            return Ok(0);
        }
    };
    let numeric = ty & 0x20000000 != 0;
    if numeric
        && !matches!(key, 1|5|9..=11|13|17|18|25..=28|33..=39|0x5b|0x71|0x1004|0x1005|0x1009|0x100b..=0x100d|0x1010|0x1011)
    {
        set_error(img, 1004)?;
        return Ok(0);
    }
    let n = if numeric {
        if wide { 2 } else { 4 }
    } else {
        paths::units(text, wide) + 1
    };
    if cap == 0 {
        return Ok(n as u64);
    }
    if cap < n {
        set_error(img, 122)?;
        return Ok(0);
    }
    if numeric {
        let radix = if matches!(key, 1 | 9) { 16 } else { 10 };
        let Ok(number) = u32::from_str_radix(text, radix) else {
            set_error(img, 1004)?;
            return Ok(0);
        };
        let p = img.writable(out, 4)?;
        img.mem[p..p + 4].copy_from_slice(&number.to_le_bytes());
    } else if wide || text.is_ascii() {
        paths::write(img, out, text, wide, n - 1)?;
    } else {
        let p = img.writable(out, n)?;
        for (dst, c) in img.mem[p..p + n].iter_mut().zip(text.encode_utf16()) {
            *dst = cp1252_encode(c).unwrap_or(b'?');
        }
        img.mem[p + n - 1] = 0;
    }
    Ok(n as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(img: &mut Image, text: &str, wide: bool) -> u64 {
        let src = img.stack - 4095;
        let data: Vec<u8> = if wide {
            text.encode_utf16()
                .chain([0])
                .flat_map(u16::to_le_bytes)
                .collect()
        } else {
            text.bytes().chain([0]).collect()
        };
        let offset = img.writable(src, data.len()).unwrap();
        img.mem[offset..offset + data.len()].copy_from_slice(&data);
        src
    }

    #[test]
    fn floating_end_pointer_range_and_precision() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let mut cpu = Cpu::default();
        let end = img.stack - 128;
        let inputs = [
            (" \t-12.5e+2", ",64", (-1250f64).to_bits(), false),
            ("", " +.e9", 0, false),
            ("", "-", 0, false),
            ("-.0", "e+", (-0f64).to_bits(), false),
            ("+12.", "D4", 12f64.to_bits(), false),
            ("1.0000000000000002", "ı", 1f64.to_bits() + 1, false),
            ("4.9406564584124654e-324", "", 1, false),
            ("-1e-324", "", (-0f64).to_bits(), true),
            ("1.7976931348623157e308", "", f64::MAX.to_bits(), false),
            ("-1e309", "", f64::NEG_INFINITY.to_bits(), true),
            ("-0.0e999999", "", (-0f64).to_bits(), false),
            ("-InFiNiTy", "s", f64::NEG_INFINITY.to_bits(), false),
            ("INF", "init", f64::INFINITY.to_bits(), false),
            ("NaN(A_B)", "", i64::MAX as u64, false),
            ("NaN", "(missing", i64::MAX as u64, false),
            ("-0", "x.p3", (-0f64).to_bits(), false),
            ("0x.8", "p-", 0.5f64.to_bits(), false),
            ("0x1.00000000000008p0", "", 1f64.to_bits(), false),
            ("0x1.000000000000080001", "", 1f64.to_bits() + 1, false),
            ("0x1.fffffffffffffp1023", "", f64::MAX.to_bits(), false),
            ("0x1.fffffffffffff8p1023", "", f64::INFINITY.to_bits(), true),
            ("0x1p-1075", "", 0, true),
            ("0x1.1p-1075", "", 1, false),
            ("0x1p999999999999", "", f64::INFINITY.to_bits(), true),
        ];
        for (op, wide) in [("strtod", false), ("wcstod", true)] {
            let name = format!("api-ms-win-crt-convert-l1-1-0.dll!{op}");
            for (token, suffix, bits, range) in inputs {
                errno(&mut img, 7).unwrap();
                let src = write(&mut img, &format!("{token}{suffix}"), wide);
                cpu.gpr[4] = img.stack - 64;
                cpu.gpr[0] = 99;
                cpu.gpr[1] = src;
                cpu.gpr[2] = end;
                sys.call(&name, &mut cpu, &mut img, false, &[]).unwrap();
                assert_eq!(cpu.gpr[0], 99);
                assert_eq!(cpu.ymm[0][0], bits, "{op} {token}{suffix}");
                let offset = (token.len() << usize::from(wide)) as u64;
                assert_eq!(img.read64(end), Ok(src + offset), "{op} {token}{suffix}");
                let code = img.read64(img.teb + 0x6050).unwrap() as u32;
                assert_eq!(code, if range { 34 } else { 7 }, "{op} {token}{suffix}");
            }
        }
    }

    #[test]
    fn single_precision_rounds_once_and_errors_stay_in_the_active_teb() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut cpu = Cpu::default();
        let first = img.teb;
        errno(&mut img, 12).unwrap();
        img.teb = img.stack - 0x8000;
        for (op, wide) in [("strtof", false), ("wcstof", true)] {
            for (token, bits, expected) in [
                ("1.000000059604644775390626", 1f32.to_bits() + 1, 0),
                ("0x1.000001p0", 1f32.to_bits(), 0),
                ("0x1.000003p0", 1f32.to_bits() + 2, 0),
                ("0x1.fffffep-127", f32::MIN_POSITIVE.to_bits(), 0),
                ("-0x1p-150", (-0f32).to_bits(), 34),
                ("0x1p-149", 1, 0),
                ("-1e39", f32::NEG_INFINITY.to_bits(), 34),
            ] {
                errno(&mut img, 0).unwrap();
                cpu.gpr[1] = write(&mut img, token, wide);
                floating(&mut img, &mut cpu, op).unwrap();
                assert_eq!(cpu.ymm[0][0], u64::from(bits), "{token}");
                assert_eq!(img.read64(img.teb + 0x6050).unwrap() as u32, expected);
            }
        }
        cpu.gpr[1] = 0;
        cpu.gpr[2] = img.stack - 512;
        img.put64(cpu.gpr[2], 42).unwrap();
        floating(&mut img, &mut cpu, "strtod").unwrap();
        assert_eq!(cpu.ymm[0][0], 0);
        assert_eq!(img.read64(cpu.gpr[2]), Ok(0));
        assert_eq!(img.read64(img.teb + 0x6050).unwrap() as u32, 22);
        assert_eq!(img.read64(first + 0x6050).unwrap() as u32, 12);
    }

    #[test]
    fn floating_respects_mapping_boundaries_and_optional_arguments() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut cpu = Cpu::default();
        let src = 0x0000_5000_0000_0000;
        let offset = img.mem.len();
        img.mem.extend_from_slice(b"1e+2\0");
        img.windows.push(crate::pe::Window {
            start: src,
            size: 3,
            offset,
            protection: 2,
        });
        cpu.gpr[1] = src;
        assert!(floating(&mut img, &mut cpu, "strtod").is_err());
        img.windows.last_mut().unwrap().size = 5;
        cpu.gpr[2] = src;
        assert!(floating(&mut img, &mut cpu, "strtod").is_err());
        floating(&mut img, &mut cpu, "atof").unwrap();
        assert_eq!(cpu.ymm[0][0], 100f64.to_bits());
        cpu.gpr[1] = write(&mut img, &format!("{}.875", "0".repeat(256)), true);
        floating(&mut img, &mut cpu, "_wtof").unwrap();
        assert_eq!(cpu.ymm[0][0], 0.875f64.to_bits());
        let limit = img.base + img.main_len as u64;
        img.mem[img.main_len - 2..img.main_len].copy_from_slice(b"2\0");
        cpu.gpr[1] = limit - 2;
        assert!(floating(&mut img, &mut cpu, "_wtof").is_err());
        cpu.gpr[1] = limit - 1;
        assert!(floating(&mut img, &mut cpu, "_wtof").is_err());
        cpu.gpr[1] = u64::MAX;
        assert!(floating(&mut img, &mut cpu, "strtof").is_err());
    }
}
