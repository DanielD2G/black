use super::*;

const MAX: usize = 1023;

fn units(image: &Image, ptr: u64, wide: bool, limit: usize, out: &mut Vec<u16>) -> Result<()> {
    if !wide {
        out.extend(
            byte_string(image, ptr, limit, Some(limit))?
                .iter()
                .copied()
                .map(cp1252_decode),
        );
    } else if limit > 0 {
        let p = image.offset(ptr, 2)?;
        let bytes = &image.mem[p..image.mem.end(p).min(p + limit * 2)];
        let values = bytes.as_chunks::<2>().0;
        let len = values.iter().position(|x| *x == [0; 2]).unwrap_or(limit);
        image.offset(ptr, (len + usize::from(len < limit)) * 2)?;
        out.extend(values[..len].iter().copied().map(u16::from_le_bytes));
    }
    Ok(())
}

fn take(fmt: &mut &[u16], c: u8) -> bool {
    if fmt.first().copied() == Some(u16::from(c)) {
        *fmt = &fmt[1..];
        true
    } else {
        false
    }
}

fn decimal(fmt: &mut &[u16]) -> usize {
    let mut n = 0;
    while let Some(&d @ 48..=57) = fmt.first() {
        n = (n * 10 + (d - 48) as usize).min(MAX);
        *fmt = &fmt[1..];
    }
    n
}

pub(super) fn format(image: &mut Image, cpu: &Cpu, wide: bool, list: bool) -> Result<u64> {
    let mut spec = Vec::new();
    units(image, cpu.gpr[2], wide, MAX + 1, &mut spec)?;
    let mut fmt = &spec[..];
    let mut result = Vec::with_capacity(spec.len().min(MAX));
    let mut nargs = 0;
    let mut next = || -> Result<u64> {
        let i = nargs;
        nargs += 1;
        if !list && i < 2 {
            return Ok(cpu.gpr[8 + i]);
        }
        let (base, slot) = if list {
            (cpu.gpr[8], i)
        } else {
            (cpu.gpr[4], i + 3)
        };
        image.read64(
            base.checked_add(slot as u64 * 8)
                .ok_or("wsprintf arguments")?,
        )
    };
    while let Some((&c, tail)) = fmt.split_first() {
        if result.len() >= MAX {
            break;
        }
        fmt = tail;
        if c != 37 || take(&mut fmt, b'%') {
            result.push(c);
            continue;
        }
        let left = take(&mut fmt, b'-');
        let alt = take(&mut fmt, b'#');
        let zero = take(&mut fmt, b'0');
        let mut width = decimal(&mut fmt);
        let precision = if take(&mut fmt, b'.') {
            decimal(&mut fmt)
        } else {
            0
        };
        let mut modifier = 0;
        let mut long = false;
        if take(&mut fmt, b'I') {
            if take(&mut fmt, b'6') {
                if !take(&mut fmt, b'4') {
                    return Err("invalid wsprintf size".into());
                }
                long = true;
            } else if take(&mut fmt, b'3') {
                if !take(&mut fmt, b'2') {
                    return Err("invalid wsprintf size".into());
                }
            } else {
                long = true;
            }
        } else {
            for key in *b"lhw" {
                if take(&mut fmt, key) {
                    modifier = key;
                    break;
                }
            }
        }
        let Some((&token, tail)) = fmt.split_first() else {
            break;
        };
        let Ok(kind) = u8::try_from(token) else {
            continue;
        };
        fmt = tail;
        let begin = result.len();
        match kind {
            b's' | b'S' | b'c' | b'C' => {
                let arg = next()?;
                let source = match modifier {
                    b'h' => false,
                    b'l' => true,
                    b'w' if kind.eq_ignore_ascii_case(&b's') => wide || kind == b's',
                    _ => wide == kind.is_ascii_lowercase(),
                };
                if kind.eq_ignore_ascii_case(&b'c') {
                    result.push(if source {
                        arg as u16
                    } else {
                        cp1252_decode(arg as u8)
                    });
                } else {
                    let max = if precision == 0 { MAX } else { precision };
                    if arg == 0 {
                        result.extend("(null)".encode_utf16().take(max));
                    } else {
                        units(image, arg, source, max.min(MAX - begin), &mut result)?;
                    }
                }
            }
            b'd' | b'i' | b'u' | b'x' | b'X' | b'p' => {
                let arg = next()?;
                let signed = matches!(kind, b'd' | b'i');
                let hex = matches!(kind, b'x' | b'X' | b'p');
                let mut value = if long || kind == b'p' {
                    arg
                } else if signed {
                    (arg as i32 as i64) as u64
                } else {
                    arg as u32 as u64
                };
                if signed && (value as i64) < 0 {
                    result.push(45);
                    value = value.wrapping_neg();
                }
                if kind == b'p' {
                    width = 2 * crate::wow::word() as usize;
                }
                let alphabet = if kind == b'x' {
                    b"0123456789abcdef"
                } else {
                    b"0123456789ABCDEF"
                };
                if hex && alt {
                    result.extend([48, if kind == b'x' { 120 } else { 88 }]);
                }
                let start = result.len();
                loop {
                    let radix = if hex { 16 } else { 10 };
                    result.push(u16::from(alphabet[(value % radix) as usize]));
                    value /= radix;
                    if value == 0 {
                        break;
                    }
                }
                let digits = if !left && (zero || kind == b'p') {
                    precision.max(width)
                } else {
                    precision
                };
                result.resize(result.len().max(begin + digits), 48);
                result[start..].reverse();
            }
            _ => result.push(token),
        }
        if result.len() < begin + width {
            let pad = begin + width - result.len();
            result.resize(begin + width, 32);
            if !left {
                result[begin..].rotate_right(pad);
            }
        }
    }
    result.truncate(MAX);
    let len = result.len();
    result.push(0);
    if wide {
        let p = image.writable(cpu.gpr[1], result.len() * 2)?;
        for (out, unit) in image.mem[p..p + result.len() * 2]
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(result)
        {
            *out = unit.to_le_bytes();
        }
    } else {
        let p = image.writable(cpu.gpr[1], result.len())?;
        for (out, unit) in image.mem[p..p + result.len()].iter_mut().zip(result) {
            *out = cp1252_encode(unit).unwrap_or(b'?');
        }
    }
    Ok(if len == MAX { 1024 } else { len as u64 })
}
