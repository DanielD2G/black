use super::*;
use nls::languages::Language;

const QUOTE: u16 = b'\'' as u16;
const DATE_STYLES: u32 = 1 | 2 | 8 | 0x80;
const NO_OVERRIDE: u32 = 0x8000_0000;
const NO_MINUTES: u32 = 1;
const NO_SECONDS: u32 = 2;
const NO_MARKER: u32 = 4;
const FORCE_24: u32 = 8;

fn parts(img: &Image, ptr: u64, date: bool) -> Option<[u16; 8]> {
    if ptr == 0 {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
        return local(now.as_secs() as i64, now.subsec_millis() as u16);
    }
    let p = img.offset(ptr, 16).ok()?;
    let mut data: [u8; 16] = img.mem[p..p + 16].try_into().ok()?;
    if date {
        data[8..].fill(0);
        return system_time(file_time(&data)?);
    }
    let fields = std::array::from_fn(|i| u16::from_le_bytes([data[2 * i], data[2 * i + 1]]));
    let [_, _, _, _, h, m, s, ms] = fields;
    (h < 24 && m < 60 && s < 60 && ms < 1000).then_some(fields)
}

pub(in crate::win) fn default_pattern(date: bool, flags: u32, id: u32) -> Option<&'static str> {
    let known = nls::language(id);
    let invariant = id == nls::INVARIANT;
    if !date {
        return Some(if invariant { "HH:mm:ss" } else { known.time });
    }
    Some(match flags & DATE_STYLES {
        0 | 1 if invariant => "MM/dd/yyyy",
        0 | 1 => known.short_date,
        2 if invariant => "dddd, dd MMMM yyyy",
        2 => known.long_date,
        8 if invariant => "yyyy MMMM",
        8 => known.year_month,
        0x80 if invariant => "MMMM dd",
        0x80 => known.month_day,
        _ => return None,
    })
}

/// Whether a pattern numbers the day, beside which some languages decline the month.
fn numbers_day(fmt: impl Iterator<Item = u16>) -> bool {
    let (mut quoted, mut run) = (false, 0);
    for c in fmt.chain([0]) {
        if c == b'd' as u16 && !quoted {
            run += 1;
            continue;
        }
        if matches!(run, 1 | 2) {
            return true;
        }
        run = 0;
        quoted ^= c == QUOTE;
    }
    false
}

impl FormatText {
    fn text(&mut self, text: &str) -> FormatResult {
        text.encode_utf16().try_for_each(|c| self.unit(c))
    }

    fn windows_pattern(
        &mut self,
        fmt: impl Iterator<Item = u16> + Clone,
        date: bool,
        flags: u32,
        parts: [u16; 8],
        known: &'static Language,
    ) -> FormatResult {
        let declined = date && known.genitive != "-" && numbers_day(fmt.clone());
        let [year, month, weekday, day, hour, minute, second, _] = parts;
        let tokens = if date { "yMd" } else { "Hhmst" };
        let mut fmt = fmt.peekable();
        let mut last = 0;
        let mut skip = false;
        while let Some(c) = fmt.next() {
            if c == QUOTE {
                while let Some(v) = fmt.next() {
                    if v == QUOTE && fmt.next_if_eq(&QUOTE).is_none() {
                        break;
                    }
                    if !skip {
                        self.unit(v)?;
                    }
                }
                continue;
            }
            if date && c == b'g' as u16 {
                self.ascii("AD")?;
                continue;
            }
            if c > 127 || !tokens.as_bytes().contains(&(c as u8)) {
                if !skip || c == b' ' as u16 {
                    self.unit(c)?;
                }
                continue;
            }
            let mut n = 1;
            while fmt.next_if_eq(&c).is_some() {
                n += 1;
            }
            let token = c as u8;
            let omit = match token {
                b'm' => flags & NO_MINUTES != 0,
                b's' => flags & (NO_SECONDS | NO_MINUTES) != 0,
                b't' => flags & NO_MARKER != 0,
                _ => false,
            };
            if omit {
                self.truncate(last);
                skip = true;
                continue;
            }
            skip = false;
            let number = match token {
                b'y' => {
                    self.number(i32::from(if n <= 2 { year % 100 } else { year }), 2, b'0')?;
                    continue;
                }
                b'M' if n <= 2 => month,
                b'd' if n <= 2 => day,
                b'M' | b'd' => {
                    let (month, day) = (month as usize - 1, (weekday as usize + 6) % 7);
                    self.text(match (token, n) {
                        (b'M', 3) => Language::item(known.short_months, month),
                        (b'M', _) if declined => known.month_of_day(month),
                        (b'M', _) => Language::item(known.months, month),
                        (_, 3) => Language::item(known.short_days, day),
                        _ => Language::item(known.days, day),
                    })?;
                    continue;
                }
                b'h' if flags & FORCE_24 == 0 => (hour + 11) % 12 + 1,
                b'h' | b'H' => hour,
                b'm' => minute,
                b's' => second,
                b't' => {
                    let marker = if hour < 12 { known.am } else { known.pm };
                    if n == 1 {
                        marker
                            .encode_utf16()
                            .take(1)
                            .try_for_each(|c| self.unit(c))?;
                    } else {
                        self.text(marker)?;
                    }
                    continue;
                }
                _ => unreachable!(),
            };
            self.number(number.into(), n.min(2), b'0')?;
            last = self.len;
        }
        Ok(())
    }
}

fn fail(img: &mut Image, code: u32) -> Result<u64> {
    set_error(img, code)?;
    Ok(0)
}

pub(in crate::win) fn format(img: &mut Image, cpu: &Cpu, op: &str) -> Result<u64> {
    let [locale, sp, input, fmt] = [cpu.gpr[1], cpu.gpr[4], cpu.gpr[8], cpu.gpr[9]];
    let flags = cpu.gpr[2] as u32;
    let dst = img.read64(sp + 40)?;
    let cap = img.read64(sp + 48)? as i32;
    let date = op.starts_with("GetDate");
    let ansi = op.ends_with('A');
    let Some(id) = nls::resolve(img, locale, op.ends_with("Ex")) else {
        return fail(img, 87);
    };
    if cap < 0 || cap != 0 && dst == 0 || op == "GetDateFormatEx" && img.read64(sp + 56)? != 0 {
        return fail(img, 87);
    }
    let Some(default) = default_pattern(date, flags, id) else {
        return fail(img, 1004);
    };
    if fmt != 0 && (flags & NO_OVERRIDE != 0 || date && flags & DATE_STYLES != 0) {
        return fail(img, 1004);
    }
    let Some(fields) = parts(img, input, date) else {
        return fail(img, 87);
    };
    let known = nls::language(id);
    let mut text = FormatText::windows();
    let result = if fmt == 0 {
        text.windows_pattern(default.encode_utf16(), date, flags, fields, known)
    } else if ansi {
        let Ok(s) = byte_string(img, fmt, 1 << 16, None) else {
            return fail(img, 87);
        };
        text.windows_pattern(
            s.iter().copied().map(cp1252_decode),
            date,
            flags,
            fields,
            known,
        )
    } else {
        let Some(s) = compare::text(img, fmt, -1).filter(|s| s.len() < 1 << 16) else {
            return fail(img, 87);
        };
        text.windows_pattern(
            s.iter().copied().map(u16::from_le_bytes),
            date,
            flags,
            fields,
            known,
        )
    };
    if result.is_err() {
        return fail(img, 122);
    }
    text.write::<false>(img, dst, cap as usize, ansi)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nls::invoke;

    #[test]
    fn date_styles_validate_day_ignore_clock_and_recompute_weekday() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let (t, fmt, out) = (img.stack - 2048, img.stack - 1800, img.stack - 1024);
        let op = "kernel32.dll!GetDateFormatW";
        store(&mut img, t, Some([2000, 2, 5, 29, 42, 66, 71, 1050])).unwrap();
        for (id, flags, expected) in [
            (0x409, 0, "2/29/2000"),
            (0x400, 2, "Tuesday, February 29, 2000"),
            (0x800, 8, "February 2000"),
            (9, 128, "February 29"),
            (0x7f, 1, "02/29/2000"),
            (0x7f, 8, "2000 February"),
        ] {
            let n = expected.len() as u64 + 1;
            assert_eq!(invoke(&mut img, op, &[id, flags, t, 0, 0, 0]), (n, 123));
            assert_eq!(invoke(&mut img, op, &[id, flags, t, 0, out, n]), (n, 123));
            assert_eq!(string(&img, out, true).unwrap(), expected);
        }
        let pattern = "d dd ddd dddd M MM MMM MMMM y yy yyy yyyy g 'd''y' 😀";
        paths::write(&mut img, fmt, pattern, true, pattern.encode_utf16().count()).unwrap();
        let expected = "29 29 Tue Tuesday 2 02 Feb February 00 00 2000 2000 AD d'y 😀";
        assert_eq!(
            invoke(&mut img, op, &[0x409, 0, t, fmt, out, 100]),
            (expected.encode_utf16().count() as u64 + 1, 123)
        );
        assert_eq!(string(&img, out, true).unwrap(), expected);
        for (flags, pattern) in [(3, 0), (8, fmt), (0x80000000, fmt)] {
            assert_eq!(
                invoke(&mut img, op, &[0x409, flags, t, pattern, 0, 0]),
                (0, 1004)
            );
        }
        for parts in [
            [1900, 2, 0, 29, 0, 0, 0, 0],
            [2024, 4, 0, 31, 0, 0, 0, 0],
            [1600, 1, 0, 1, 0, 0, 0, 0],
        ] {
            store(&mut img, t, Some(parts)).unwrap();
            assert_eq!(invoke(&mut img, op, &[0x409, 0, t, 0, 0, 0]), (0, 87));
        }
    }

    #[test]
    fn time_omissions_and_literal_quotes_preserve_bounds() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let (t, fmt, out) = (img.stack - 2048, img.stack - 1800, img.stack - 1024);
        let op = "kernelbase.dll!GetTimeFormatEx";
        store(&mut img, t, Some([0, 0, 0, 0, 0, 3, 6, 0])).unwrap();
        for (flags, pattern, expected) in [
            (0, "h hh H HH m mm s ss t tt", "12 12 0 00 3 03 6 06 A AM"),
            (2, "h:m:s tt", "12:3 AM"),
            (2, "h.@:m.@:s.@:tt", "12.@:3AM"),
            (5, "h:mm:ss tt", "12"),
            (8, "hh:mm tt", "00:03 AM"),
            (0, "'''' 'o''clock' 'HH", "' o'clock HH"),
        ] {
            paths::write(&mut img, fmt, pattern, true, pattern.len()).unwrap();
            assert_eq!(
                invoke(&mut img, op, &[0, flags, t, fmt, out, 100]),
                (expected.len() as u64 + 1, 123)
            );
            assert_eq!(string(&img, out, true).unwrap(), expected);
        }
        let long = format!("{}HH:mm:ss tt", ".".repeat(160));
        paths::write(&mut img, fmt, &long, true, long.len()).unwrap();
        assert_eq!(invoke(&mut img, op, &[0, 2, t, fmt, out, 169]), (169, 123));
        assert_eq!(
            string(&img, out, true).unwrap(),
            format!("{}00:03 AM", ".".repeat(160))
        );
        img.put64(out, u64::MAX).unwrap();
        assert_eq!(invoke(&mut img, op, &[0, 0, t, 0, out, 3]), (0, 122));
        assert_eq!(img.read64(out).unwrap(), 0xffff_0000_0032_0031);
        for (dst, n) in [(out, u64::MAX), (0, 1), (u64::MAX, 3)] {
            assert_eq!(invoke(&mut img, op, &[0, 0, t, 0, dst, n]), (0, 87));
        }
        for i in 4..8 {
            let mut fields = [0; 8];
            fields[i] = [24, 60, 60, 1000][i - 4];
            store(&mut img, t, Some(fields)).unwrap();
            assert_eq!(invoke(&mut img, op, &[0, 0, t, 0, 0, 0]), (0, 87));
        }
    }
}
