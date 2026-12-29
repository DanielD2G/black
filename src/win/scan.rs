use super::*;

fn ascii<const N: usize>(c: &[u8; N]) -> u8 {
    if N == 2 && c[1] != 0 { 0xff } else { c[0] }
}

pub(crate) fn scanset<const N: usize>(
    fmt: &mut std::iter::Peekable<std::slice::Iter<'_, [u8; N]>>,
    input: &[[u8; N]],
) -> Result<usize> {
    let unit = |c: &[u8; N]| {
        if N == 1 {
            c[0] as usize
        } else {
            u16::from_le_bytes([c[0], c[1]]) as usize
        }
    };
    let inverted = fmt.next_if(|c| ascii(c) == b'^').is_some();
    let mut small = [0u64; 4];
    let mut large;
    let bits: &mut [u64] = if N == 1 {
        &mut small
    } else {
        large = vec![0; 1024];
        &mut large
    };
    let mut first = true;
    loop {
        let c = fmt.next().ok_or("unclosed scanf character set")?;
        if !first && ascii(c) == b']' {
            break;
        }
        first = false;
        let start = unit(c);
        let mut end = start;
        if fmt.peek().is_some_and(|c| ascii(c) == b'-')
            && fmt.clone().nth(1).is_some_and(|c| ascii(c) != b']')
        {
            fmt.next();
            end = unit(fmt.next().unwrap());
        }
        for x in start.min(end)..=start.max(end) {
            bits[x / 64] |= 1 << (x % 64);
        }
    }
    Ok(input
        .iter()
        .take_while(|c| {
            let x = unit(c);
            (bits[x / 64] & (1 << (x % 64)) != 0) != inverted
        })
        .count())
}

pub(crate) fn integer<const N: usize>(bytes: &[[u8; N]], op: u8) -> Option<(usize, u64)> {
    let sign = bytes.first().map(ascii);
    let neg = sign == Some(b'-');
    let mut i = usize::from(neg || sign == Some(b'+'));
    let b = &bytes[i..];
    let zero = b.first().map(ascii) == Some(b'0');
    let hex = zero && matches!(b.get(1).map(ascii), Some(b'x' | b'X'));
    let base = match op {
        b'o' => 8,
        b'x' | b'X' | b'p' => 16,
        b'i' if hex => 16,
        b'i' if zero => 8,
        _ => 10,
    };
    if base == 16 && hex {
        i += 2
    }
    let start = i;
    let mut value = 0u64;
    while let Some(d) = bytes
        .get(i)
        .and_then(|ch| (ascii(ch) as char).to_digit(base))
    {
        value = value.saturating_mul(base.into()).saturating_add(d.into());
        i += 1;
    }
    (i != start).then_some((i, if neg { value.wrapping_neg() } else { value }))
}

pub(super) fn scan<const N: usize>(img: &mut Image, cpu: &Cpu) -> Result<u64> {
    let [options, src, cap, pattern] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
    let mut args = img.read64(cpu.gpr[4].checked_add(48).ok_or("scanf stack")?)?;
    let p = img.offset(pattern, N)?;
    let n = img.mem[p..]
        .as_chunks::<N>()
        .0
        .iter()
        .take(4096)
        .position(|c| *c == [0; N])
        .ok_or("missing scanf terminator")?;
    img.offset(pattern, (n + 1) * N)?;
    // Output pointers can alias the format. Preserve its original code units.
    let source = &img.mem[p..p + n * N];
    let mut local = [0u8; 128];
    let spill;
    let format = if source.len() <= local.len() {
        local[..source.len()].copy_from_slice(source);
        &local[..source.len()]
    } else {
        spill = source.to_vec();
        &spill
    };
    let mut fmt = format.as_chunks::<N>().0.iter().peekable();
    if src == 0 || cap == 0 {
        return Ok(u32::MAX.into());
    }
    let start = img.offset(src, N)?;
    let limit = (cap as usize).min(1 << 20);
    let len = img.mem[start..]
        .as_chunks::<N>()
        .0
        .iter()
        .take(limit)
        .take_while(|&&b| b != [0; N])
        .count();
    img.offset(src, (len + usize::from(len < limit)) * N)?;
    let mut pos = 0;
    let mut done = 0u64;
    let eof = |n: u64| if n == 0 { u32::MAX as u64 } else { n };
    while let Some(ch) = fmt.next() {
        let bytes = img.mem[start..start + len * N].as_chunks::<N>().0;
        if ascii(ch).is_ascii_whitespace() {
            while pos < len && ascii(&bytes[pos]).is_ascii_whitespace() {
                pos += 1
            }
            continue;
        }
        if ascii(ch) != b'%' || fmt.next_if(|c| ascii(c) == b'%').is_some() {
            if pos == len {
                return Ok(eof(done));
            }
            if bytes[pos] != *ch {
                break;
            }
            pos += 1;
            continue;
        }
        let skip = fmt.next_if(|c| ascii(c) == b'*').is_some();
        let mut width = 0usize;
        while let Some(d) = fmt.next_if(|c| ascii(c).is_ascii_digit()).map(ascii) {
            width = width.saturating_mul(10).saturating_add((d - b'0') as usize);
        }
        let modifier = fmt.next_if(|c| b"hljztIwL".contains(&ascii(c))).map(ascii);
        let size = match modifier {
            Some(b'h') => {
                if fmt.next_if(|c| ascii(c) == b'h').is_some() {
                    1
                } else {
                    2
                }
            }
            Some(b'l') => {
                if fmt.next_if(|c| ascii(c) == b'l').is_some() {
                    8
                } else {
                    4
                }
            }
            Some(b'I') if fmt.next_if(|c| ascii(c) == b'3').is_some() => {
                if fmt.next().map(ascii) != Some(b'2') {
                    return Err("scanf length".into());
                }
                4
            }
            Some(b'I') if fmt.next_if(|c| ascii(c) == b'6').is_some() => {
                if fmt.next().map(ascii) != Some(b'4') {
                    return Err("scanf length".into());
                }
                8
            }
            // The size of an address.
            Some(b'z' | b't' | b'I') => crate::wow::word() as usize,
            Some(_) => 8,
            None => 4,
        };
        let op = fmt.next().map(ascii).ok_or("incomplete scanf pattern")?;
        let character = matches!(op, b'c' | b'C');
        if !character && op != b'[' {
            while pos < len && ascii(&bytes[pos]).is_ascii_whitespace() {
                pos += 1
            }
        }
        if pos == len {
            return Ok(eof(done));
        }
        let count = (len - pos).min(if width > 0 {
            width
        } else if character {
            1
        } else {
            usize::MAX
        });
        let field = &bytes[pos..pos + count];
        if matches!(op, b's' | b'S' | b'[') || character {
            let wide = match (modifier, size) {
                (None, _) => (N == 2 && options & 2 != 0) ^ op.is_ascii_uppercase(),
                (Some(b'h'), 2) => false,
                (Some(b'l'), 4) | (Some(b'w'), _) => true,
                _ => return Err("unsupported scanf character width".into()),
            };
            if !skip && wide != (N == 2) {
                return Err("unsupported scanf character width".into());
            }
            let n = if op == b'[' {
                let n = scanset(&mut fmt, field)?;
                if n == 0 {
                    break;
                }
                n
            } else if character {
                count
            } else {
                field
                    .iter()
                    .take_while(|c| !ascii(c).is_ascii_whitespace())
                    .count()
            };
            let terminated = usize::from(!character);
            if !skip {
                let dst = img.read64(args)?;
                args += 8;
                if options & 1 != 0 {
                    let capacity = img.read64(args)? as u32 as usize;
                    args += 8;
                    if capacity < n + terminated {
                        if terminated != 0 && capacity != 0 {
                            let at = img.writable(dst, N)?;
                            img.mem[at..at + N].fill(0);
                        }
                        return Ok(done);
                    }
                }
                let p = img.writable(dst, (n + terminated) * N)?;
                img.mem
                    .copy_within(start + pos * N..start + (pos + n) * N, p);
                if terminated != 0 {
                    img.mem[p + n * N..p + (n + 1) * N].fill(0);
                }
            }
            pos += n;
        } else if modifier != Some(b'w') && b"diuoxXp".contains(&op) {
            let Some((n, value)) = integer(field, op) else {
                break;
            };
            if !skip {
                let width = if op == b'p' {
                    crate::wow::word() as usize
                } else {
                    size
                };
                let dst = img.read64(args)?;
                args += 8;
                let p = img.writable(dst, width)?;
                img.mem[p..p + width].copy_from_slice(&value.to_le_bytes()[..width]);
            }
            pos += n;
        } else if matches!(modifier, None | Some(b'l' | b'L')) && b"aefgAEFG".contains(&op) {
            // The width can cut a number short, so parse a terminated copy
            // of the characters that could belong to one.
            let mut text: Vec<u8> = field
                .iter()
                .map(ascii)
                .take_while(|c| c.is_ascii_alphanumeric() || b"+-._()".contains(c))
                .collect();
            text.push(0);
            let single = modifier.is_none();
            let (value, n, _) = super::convert::parse_float::<1>(&text, single)?;
            if n == 0 {
                break;
            }
            if !skip {
                let width = if single { 4 } else { 8 };
                let dst = img.read64(args)?;
                args += 8;
                let p = img.writable(dst, width)?;
                img.mem[p..p + width].copy_from_slice(&value.to_le_bytes()[..width]);
            }
            pos += n;
        } else {
            return Err(format!("unsupported scanf conversion {op:#x}"));
        }
        done += u64::from(!skip);
    }
    Ok(done)
}

#[test]
fn scan_respects_width_suppression_and_output_sizes() {
    let mut v = crate::tests::vm(&[0xc3]);
    let img = &mut v.image;
    let cpu = &mut v.cpu;
    let sp = img.stack - 1024;
    let src = sp + 128;
    let pattern = sp + 256;
    let args = sp + 384;
    let out = sp + 512;
    let text = "  -17 0x43 32 abcd";
    let fmt = "%hd %x %*u %3s";
    paths::write(img, src, text, false, text.len()).unwrap();
    paths::write(img, pattern, fmt, false, fmt.len()).unwrap();
    cpu.gpr[4] = sp;
    cpu.gpr[2] = src;
    cpu.gpr[8] = u64::MAX;
    cpu.gpr[9] = pattern;
    img.put64(sp + 48, args).unwrap();
    for i in 0..3 {
        img.put64(args + 8 * i, out + 8 * i).unwrap();
        img.put64(out + 8 * i, u64::MAX).unwrap();
    }
    assert_eq!(scan::<1>(img, cpu), Ok(3));
    assert_eq!(img.read64(out).unwrap(), (-17i64) as u64);
    assert_eq!(img.read64(out + 8).unwrap(), 0xffff_ffff_0000_0043);
    assert_eq!(string(img, out + 16, false).unwrap(), "abc");
    cpu.gpr[8] = 9;
    assert_eq!(scan::<1>(img, cpu), Ok(2));
    cpu.gpr[8] = 2;
    assert_eq!(scan::<1>(img, cpu), Ok(u32::MAX as u64));
}

#[test]
fn scan_reads_floats_with_width_suppression_and_both_sizes() {
    fn check<const N: usize>() {
        let mut v = crate::tests::vm(&[0xc3]);
        let img = &mut v.image;
        let cpu = &mut v.cpu;
        let sp = img.stack - 1024;
        let (src, pattern, args, out) = (sp + 128, sp + 320, sp + 512, sp + 640);
        cpu.gpr[4] = sp;
        cpu.gpr[2] = src;
        cpu.gpr[8] = u64::MAX;
        cpu.gpr[9] = pattern;
        img.put64(sp + 48, args).unwrap();
        for i in 0..3 {
            img.put64(args + 8 * i, out + 8 * i).unwrap();
        }
        let mut run = |text: &str, fmt: &str| {
            for i in 0..3 {
                img.put64(out + 8 * i, u64::MAX).unwrap();
            }
            paths::write(img, src, text, N == 2, text.len()).unwrap();
            paths::write(img, pattern, fmt, N == 2, fmt.len()).unwrap();
            let n = scan::<N>(img, cpu).unwrap();
            (n, [0, 1, 2].map(|i| img.read64(out + 8 * i).unwrap()))
        };
        let single = |v: f32| 0xffff_ffff_0000_0000 | u64::from(v.to_bits());
        let (n, v) = run(" 1.5,-2e3 0.1", "%f,%lf %*f");
        assert_eq!((n, v[0], v[1]), (2, single(1.5), (-2000f64).to_bits()));
        let (n, v) = run("12.75", "%4f%d");
        assert_eq!((n, v[0], v[1] as u32), (2, single(12.7), 5));
        let (n, v) = run("7 x", "%g %e");
        assert_eq!((n, v[0], v[1]), (1, single(7.0), u64::MAX));
        assert_eq!(run("", "%f").0, u64::from(u32::MAX));
    }
    check::<1>();
    check::<2>();
}

#[test]
fn secure_scan_bounds_string_and_rejects_wide_writes() {
    let mut v = crate::tests::vm(&[0xc3]);
    let img = &mut v.image;
    let cpu = &mut v.cpu;
    let sp = img.stack - 512;
    let (src, pattern, args, dst) = (sp + 128, sp + 160, sp + 192, sp + 224);
    paths::write(img, src, "four", false, 4).unwrap();
    paths::write(img, pattern, "%s", false, 2).unwrap();
    cpu.gpr[1] = 1;
    cpu.gpr[2] = src;
    cpu.gpr[4] = sp;
    cpu.gpr[8] = u64::MAX;
    cpu.gpr[9] = pattern;
    img.put64(sp + 48, args).unwrap();
    img.put64(args, dst).unwrap();
    img.put64(args + 8, 4).unwrap();
    img.put64(dst, u64::MAX).unwrap();
    assert_eq!(scan::<1>(img, cpu), Ok(0));
    assert_eq!(img.read64(dst).unwrap(), u64::MAX - 255);
    img.put64(args + 8, 5).unwrap();
    assert_eq!(scan::<1>(img, cpu), Ok(1));
    assert_eq!(string(img, dst, false).unwrap(), "four");
    paths::write(img, pattern, "%ls", false, 3).unwrap();
    assert!(scan::<1>(img, cpu).is_err());
    assert_eq!(string(img, dst, false).unwrap(), "four");
}

#[test]
fn utf16_scan_counts_units_matches_literals_and_preserves_other_bytes() {
    let mut v = crate::tests::vm(&[0xc3]);
    let img = &mut v.image;
    let sp = img.stack - 1024;
    let (src, pattern, args, out) = (sp + 129, sp + 321, sp + 560, sp + 640);
    v.cpu.gpr[4] = sp;
    v.cpu.gpr[2] = src;
    v.cpu.gpr[9] = pattern;
    img.put64(sp + 48, args).unwrap();
    for i in 0..3 {
        img.put64(args + 8 * i, out + 8 * i).unwrap();
        img.put64(out + 8 * i, u64::MAX).unwrap();
    }
    let mut run = |s: &str, fmt: &str, cap: u64| {
        paths::write(img, src, s, true, s.encode_utf16().count()).unwrap();
        paths::write(img, pattern, fmt, true, fmt.encode_utf16().count()).unwrap();
        v.cpu.gpr[8] = cap;
        scan::<2>(img, &v.cpu)
    };
    assert_eq!(run("VID_12aF", "VID_%4X", 4), Ok(u32::MAX as u64));
    assert_eq!(run("PID_12aF", "VID_%4X", 8), Ok(0));
    assert_eq!(run("VID_\u{0134}3", "VID_%4X", 8), Ok(0));
    assert_eq!(
        run(
            "🧭% 7 -2 0x12af 12345678900",
            "🧭%% %*u %hd %i %I64u",
            u64::MAX
        ),
        Ok(3)
    );
    assert_eq!(img.read64(out).unwrap(), u64::MAX - 1);
    assert_eq!(img.read64(out + 8).unwrap(), 0xffff_ffff_0000_12af);
    assert_eq!(img.read64(out + 16).unwrap(), 12345678900);
}

#[test]
fn secure_utf16_scan_checks_character_capacity_and_terminator() {
    let mut v = crate::tests::vm(&[0xc3]);
    let img = &mut v.image;
    let sp = img.stack - 512;
    let (src, pattern, args, out) = (sp + 128, sp + 160, sp + 192, sp + 224);
    [
        v.cpu.gpr[1],
        v.cpu.gpr[2],
        v.cpu.gpr[4],
        v.cpu.gpr[8],
        v.cpu.gpr[9],
    ] = [3, src, sp, 3, pattern];
    img.put64(sp + 48, args).unwrap();
    img.put64(args, out).unwrap();
    img.put64(args + 8, 3).unwrap();
    img.put64(out, u64::MAX).unwrap();
    paths::write(img, src, "αβγδ", true, 4).unwrap();
    paths::write(img, pattern, "%s", true, 2).unwrap();
    assert_eq!(scan::<2>(img, &v.cpu), Ok(0));
    assert_eq!(img.read64(out).unwrap(), u64::MAX - 65535);
    img.put64(args + 8, 4).unwrap();
    assert_eq!(scan::<2>(img, &v.cpu), Ok(1));
    assert_eq!(string(img, out, true).unwrap(), "αβγ");
    v.cpu.gpr[1] = 1;
    paths::write(img, pattern, "%2lc", true, 4).unwrap();
    img.put64(out, u64::MAX).unwrap();
    assert_eq!(scan::<2>(img, &v.cpu), Ok(1));
    assert_eq!(img.read64(out).unwrap(), 0xffff_ffff_03b2_03b1);
}

#[test]
fn scanset_matches_delimiters_ranges_and_widths() {
    let mut v = crate::tests::vm(&[0xc3]);
    let img = &mut v.image;
    let cpu = &mut v.cpu;
    let sp = img.stack - 1024;
    let (src, pattern, args, out) = (sp + 128, sp + 256, sp + 384, sp + 512);
    cpu.gpr[4] = sp;
    cpu.gpr[2] = src;
    cpu.gpr[8] = u64::MAX;
    cpu.gpr[9] = pattern;
    img.put64(sp + 48, args).unwrap();
    img.put64(args, out).unwrap();
    img.put64(args + 8, out + 64).unwrap();
    for (source, fmt, text, number) in [
        ("  player:55", "%255[^:]:%d", "  player", 55),
        ("abcd:3", "%2[a-z]%*[^:]:%d", "ab", 3),
        ("]-D77", "%[]A-Z-]%d", "]-D", 77),
        ("value =12", "%1023[^; =] =%d", "value", 12),
    ] {
        paths::write(img, src, source, false, source.len()).unwrap();
        paths::write(img, pattern, fmt, false, fmt.len()).unwrap();
        img.put64(out + 64, 0).unwrap();
        assert_eq!(scan::<1>(img, cpu), Ok(2));
        assert_eq!(string(img, out, false).unwrap(), text);
        assert_eq!(img.read64(out + 64).unwrap(), number);
    }
    cpu.gpr[1] = 3;
    paths::write(img, src, "βγ!", true, 3).unwrap();
    paths::write(img, pattern, "%[α-ω]", true, 6).unwrap();
    img.put64(args + 8, 2).unwrap();
    assert_eq!(scan::<2>(img, cpu), Ok(0));
    assert_eq!(string(img, out, true).unwrap(), "");
    img.put64(args + 8, 3).unwrap();
    assert_eq!(scan::<2>(img, cpu), Ok(1));
    assert_eq!(string(img, out, true).unwrap(), "βγ");
    paths::write(img, pattern, "%[^β]", true, 5).unwrap();
    assert_eq!(scan::<2>(img, cpu), Ok(0));
    assert_eq!(string(img, out, true).unwrap(), "βγ");
    paths::write(img, pattern, "%[x", true, 3).unwrap();
    assert!(scan::<2>(img, cpu).is_err());
}
