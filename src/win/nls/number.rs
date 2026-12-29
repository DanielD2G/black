use super::*;

const LIMIT: usize = 1 << 16;
const INVALID: u32 = 87;
const NO_OVERRIDE: u32 = 0x8000_0000;
type RenderResult = std::result::Result<(), u32>;

#[derive(Clone, Copy)]
enum Text<'a> {
    Ansi(&'a [u8]),
    Wide(&'a [[u8; 2]]),
    /// A separator or symbol of a language, without surrogates.
    Known(&'static str),
}

impl<'a> Text<'a> {
    fn read(img: &'a Image, ptr: u64, ansi: bool) -> Option<Self> {
        if ptr == 0 {
            return None;
        }
        if ansi {
            Some(Self::Ansi(byte_string(img, ptr, LIMIT, None).ok()?))
        } else {
            Some(Self::Wide(
                compare::text(img, ptr, -1).filter(|s| s.len() < LIMIT)?,
            ))
        }
    }

    fn len(self) -> usize {
        match self {
            Self::Ansi(s) => s.len(),
            Self::Wide(s) => s.len(),
            Self::Known(s) => s.chars().count(),
        }
    }

    fn at(self, i: usize) -> u16 {
        match self {
            Self::Ansi(s) => cp1252_decode(s[i]),
            Self::Wide(s) => u16::from_le_bytes(s[i]),
            Self::Known(s) => s.chars().nth(i).map_or(0, |c| c as u16),
        }
    }

    fn prepend(self, out: &mut FormatText) -> RenderResult {
        for i in (0..self.len()).rev() {
            out.unit(self.at(i))?;
        }
        Ok(())
    }
}

struct Format<'a> {
    digits: usize,
    leading: bool,
    grouping: u32,
    decimal: Text<'a>,
    thousands: Text<'a>,
    negative: u32,
    positive: u32,
    symbol: Option<Text<'a>>,
}

impl<'a> Format<'a> {
    fn read(img: &'a Image, ptr: u64, ansi: bool, currency: bool, id: u32) -> Option<Self> {
        if ptr == 0 {
            let known = language(id);
            let invariant = id == INVARIANT;
            return Some(Self {
                digits: if currency {
                    known.currency_digits.parse().unwrap_or(2)
                } else {
                    2
                },
                leading: true,
                grouping: 3,
                decimal: Text::Known(known.decimal),
                thousands: Text::Known(known.thousands),
                negative: if currency {
                    known.negative.parse().unwrap_or(0)
                } else {
                    1
                },
                positive: known.positive.parse().unwrap_or(0),
                symbol: currency.then_some(Text::Known(if invariant {
                    "¤"
                } else {
                    known.currency
                })),
            });
        }

        // The x64 ABI pads the three UINTs before the two separator pointers.
        let p = img.offset(ptr, if currency { 48 } else { 40 }).ok()?;
        let word = |offset: usize| {
            u32::from_le_bytes(img.mem[p + offset..p + offset + 4].try_into().unwrap())
        };
        let field = |offset: usize| {
            let ptr = u64::from_le_bytes(img.mem[p + offset..p + offset + 8].try_into().unwrap());
            Text::read(img, ptr, ansi)
        };
        let digits = word(0) as usize;
        if digits >= LIMIT {
            return None;
        }
        Some(Self {
            digits,
            leading: word(4) != 0,
            grouping: word(8),
            decimal: field(16)?,
            thousands: field(24)?,
            negative: word(32),
            positive: if currency { word(36) } else { 0 },
            symbol: if currency { Some(field(40)?) } else { None },
        })
    }

    fn order(&self, negative: bool) -> Option<&'static str> {
        const NUMBER: [&str; 5] = ["(n)", "-n", "- n", "n-", "n -"];
        const POSITIVE: [&str; 4] = ["$n", "n$", "$ n", "n $"];
        const NEGATIVE: [&str; 16] = [
            "($n)", "-$n", "$-n", "$n-", "(n$)", "-n$", "n-$", "n$-", "-n $", "-$ n", "n $-",
            "$ n-", "$ -n", "n- $", "($ n)", "(n $)",
        ];
        match (self.symbol.is_some(), negative) {
            (false, false) => Some("n"),
            (false, true) => NUMBER.get(self.negative as usize).copied(),
            (true, false) => POSITIVE.get(self.positive as usize).copied(),
            (true, true) => NEGATIVE.get(self.negative as usize).copied(),
        }
    }

    fn render(&self, value: Text, out: &mut FormatText) -> RenderResult {
        let negative = value.len() != 0 && value.at(0) == b'-' as u16;
        let order = self.order(negative).ok_or(INVALID)?;
        let mut start = negative as usize;
        let mut point = value.len();
        for i in start..value.len() {
            match value.at(i) {
                48..=57 => (),
                46 if point == value.len() => point = i,
                _ => return Err(INVALID),
            }
        }
        while start < point && value.at(start) == b'0' as u16 {
            start += 1;
        }

        for token in order.bytes().rev() {
            match token {
                b'$' => self.symbol.ok_or(INVALID)?.prepend(out)?,
                b'n' => self.magnitude(value, start, point, out)?,
                c => out.unit(c.into())?,
            }
        }
        Ok(())
    }

    fn magnitude(
        &self,
        value: Text,
        start: usize,
        point: usize,
        out: &mut FormatText,
    ) -> RenderResult {
        let fraction = point + 1;
        let end = fraction + self.digits;
        let mut carry = end < value.len() && value.at(end) >= b'5' as u16;
        let mut digit = |out: &mut FormatText, i: usize| {
            let mut d = if i < value.len() {
                value.at(i)
            } else {
                b'0' as u16
            };
            if carry {
                carry = d == b'9' as u16;
                d = if carry { b'0' as u16 } else { d + 1 };
            }
            out.unit(d)
        };
        for i in (fraction..end).rev() {
            digit(out, i)?;
        }
        if self.digits != 0 {
            self.decimal.prepend(out)?;
        }

        let mut right = point;
        for width in groups(self.grouping) {
            if right == start {
                break;
            }
            let left = right.saturating_sub(width).max(start);
            for i in (left..right).rev() {
                digit(out, i)?;
            }
            right = left;
            if right > start {
                self.thousands.prepend(out)?;
            }
        }
        // Wine groups the original significant digits before prepending a final carry.
        if carry || start == point && self.leading {
            out.unit(if carry { b'1' } else { b'0' } as u16)?;
        }
        Ok(())
    }
}

fn groups(mut grouping: u32) -> impl Iterator<Item = usize> {
    // An explicit trailing zero stops repetition. Interior zeros are empty groups.
    let mut width = (grouping % 10) as usize;
    if width == 0 {
        width = usize::MAX;
        grouping /= 10;
    }
    let mut widths = [0u8; 10];
    let mut count = 0;
    while grouping != 0 {
        widths[count] = (grouping % 10) as u8;
        count += 1;
        grouping /= 10;
    }
    std::iter::from_fn(move || {
        if count == 0 {
            return Some(width);
        }
        count -= 1;
        Some(widths[count] as usize)
    })
}

pub(in crate::win) fn number(img: &mut Image, cpu: &Cpu, op: &str) -> Result<u64> {
    let (locale, flags, ptr, fmt) = (cpu.gpr[1], cpu.gpr[2] as u32, cpu.gpr[8], cpu.gpr[9]);
    let dst = img.read64(cpu.gpr[4] + 40)?;
    let cap = img.read64(cpu.gpr[4] + 48)? as i32;
    let ansi = op.ends_with('A');
    let currency = op.starts_with("GetCurrency");
    let Some(id) = resolve(img, locale, op.ends_with("Ex")) else {
        return fail(img, INVALID);
    };
    if cap < 0 || cap != 0 && dst == 0 || ptr == 0 {
        return fail(img, INVALID);
    }
    if fmt != 0 && flags & NO_OVERRIDE != 0 {
        return fail(img, 1004);
    }
    let Some(format) = Format::read(img, fmt, ansi, currency, id) else {
        return fail(img, INVALID);
    };
    let Some(value) = Text::read(img, ptr, ansi) else {
        return fail(img, INVALID);
    };
    let mut text = FormatText::windows();
    if let Err(code) = format.render(value, &mut text) {
        return fail(img, code);
    }
    text.write::<true>(img, dst, cap as usize, ansi)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wide(img: &mut Image, ptr: u64, text: &str) {
        paths::write(img, ptr, text, true, text.encode_utf16().count()).unwrap();
    }

    fn formatted(fmt: &Format, input: &str) -> String {
        let mut out = FormatText::windows();
        fmt.render(Text::Ansi(input.as_bytes()), &mut out).unwrap();
        String::from_utf16(&out.units().rev().collect::<Vec<_>>()).unwrap()
    }

    #[test]
    fn decimal_rounding_uses_digits_and_retains_the_sign_of_zero() {
        let img = crate::tests::vm(&[0xc3]).image;
        let mut f = Format::read(&img, 0, false, false, 0x409).unwrap();
        for (input, expected) in [
            ("", "0.00"),
            (".", "0.00"),
            ("-", "-0.00"),
            ("-0.004999", "-0.00"),
            ("-000.005", "-0.01"),
            ("00000123.", "123.00"),
            ("1.005", "1.01"),
            ("999.995", "1000.00"),
            ("9007199254740993.995", "9,007,199,254,740,994.00"),
            (
                "1000000000000000000000000.001",
                "1,000,000,000,000,000,000,000,000.00",
            ),
        ] {
            assert_eq!(formatted(&f, input), expected, "{input}");
        }
        f.leading = false;
        assert_eq!(formatted(&f, "-0000.255"), "-.26");
        f.digits = 0;
        assert_eq!(formatted(&f, ".5"), "1");
        assert_eq!(formatted(&f, ".4"), "");
        f.digits = 160;
        assert_eq!(formatted(&f, "1.01"), format!("1.01{}", "0".repeat(158)));
        assert_eq!(
            formatted(&f, &format!("1.{}5", "9".repeat(160))),
            format!("2.{}", "0".repeat(160))
        );
    }

    #[test]
    fn grouping_decimal_encoding_distinguishes_internal_and_terminal_zeros() {
        let img = crate::tests::vm(&[0xc3]).image;
        let mut f = Format::read(&img, 0, false, false, 0x409).unwrap();
        f.digits = 0;
        for (grouping, expected) in [
            (0, "123456789"),
            (1, "1,2,3,4,5,6,7,8,9"),
            (3, "123,456,789"),
            (30, "123456,789"),
            (23, "1,234,567,89"),
            (230, "1234,567,89"),
            (203, "1,234,567,,89"),
            (2030, "1234,567,,89"),
            (2003, "1,234,567,,,89"),
            (1200, "123456,,78,9"),
            (32, "12,34,56,789"),
            (u32::MAX, "123,45,6789"),
        ] {
            f.grouping = grouping;
            assert_eq!(formatted(&f, "000123456789"), expected, "{grouping}");
        }
    }

    #[test]
    fn sign_and_symbol_orders_are_independent() {
        let img = crate::tests::vm(&[0xc3]).image;
        let mut f = Format::read(&img, 0, false, true, 0x409).unwrap();
        f.symbol = Some(Text::Ansi(b"US$"));
        f.digits = 0;
        for (i, expected) in ["US$1", "1US$", "US$ 1", "1 US$"].iter().enumerate() {
            f.positive = i as u32;
            assert_eq!(formatted(&f, "1"), *expected);
        }
        for (i, expected) in [
            "(US$1)", "-US$1", "US$-1", "US$1-", "(1US$)", "-1US$", "1-US$", "1US$-", "-1 US$",
            "-US$ 1", "1 US$-", "US$ 1-", "US$ -1", "1- US$", "(US$ 1)", "(1 US$)",
        ]
        .iter()
        .enumerate()
        {
            f.negative = i as u32;
            assert_eq!(formatted(&f, "-1"), *expected);
        }
        f.symbol = None;
        for (i, expected) in ["(1)", "-1", "- 1", "1-", "1 -"].iter().enumerate() {
            f.negative = i as u32;
            assert_eq!(formatted(&f, "-1"), *expected);
        }
    }

    #[test]
    fn x64_format_pointers_and_utf16_lengths_include_the_terminator() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let (fmt, input, out) = (img.stack - 2049, img.stack - 1601, img.stack - 1023);
        let (dec, sep, symbol) = (fmt + 65, fmt + 96, fmt + 128);
        wide(&mut img, input, "-12345.555");
        wide(&mut img, dec, "::");
        wide(&mut img, sep, " ");
        wide(&mut img, symbol, "💰");
        for (i, x) in [2 | 1 << 32, 3 | 0xffff_ffff << 32, dec, sep, 15, symbol]
            .into_iter()
            .enumerate()
        {
            img.put64(fmt + 8 * i as u64, x).unwrap();
        }
        let op = "kernelbase.dll!GetCurrencyFormatEx";
        let expected = "(12 345::56 💰)";
        let n = expected.encode_utf16().count() as u64 + 1;
        assert_eq!(invoke(&mut img, op, &[0, 0, input, fmt, 0, 0]), (n, 123));
        img.put64(out + 2 * n, u64::MAX).unwrap();
        assert_eq!(invoke(&mut img, op, &[0, 0, input, fmt, out, n]), (n, 123));
        assert_eq!(string(&img, out, true).unwrap(), expected);
        assert_eq!(img.read64(out + 2 * n).unwrap(), u64::MAX);
        img.put64(out, u64::MAX).unwrap();
        assert_eq!(invoke(&mut img, op, &[0, 0, input, fmt, out, 3]), (0, 122));
        assert_eq!(img.read64(out).unwrap(), 0xffff_0000_0031_0028);
        for (offset, bad) in [(0, u64::MAX), (16, 0), (24, u64::MAX), (32, 16), (40, 0)] {
            let old = img.read64(fmt + offset).unwrap();
            img.put64(fmt + offset, bad).unwrap();
            assert_eq!(invoke(&mut img, op, &[0, 0, input, fmt, 0, 0]), (0, 87));
            img.put64(fmt + offset, old).unwrap();
        }
    }

    #[test]
    fn invalid_values_and_invalid_spans_leave_the_destination_alone() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let (input, out) = (img.stack - 2048, img.stack - 1024);
        let op = "kernel32.dll!GetNumberFormatW";
        img.put64(out, u64::MAX).unwrap();
        for bad in [
            "+1", "1e2", "0-", "--2", "12,3", "0..", " 1", "1 ", "１２", "NaN",
        ] {
            wide(&mut img, input, bad);
            assert_eq!(invoke(&mut img, op, &[0x409, 0, input, 0, out, 4]), (0, 87));
        }
        wide(&mut img, input, "23");
        let end = img.base + img.main_len as u64 - 2;
        let p = img.writable(end, 2).unwrap();
        img.mem[p..p + 2].copy_from_slice(&[b'1', 0]);
        for args in [
            [0x409, 0, input, 0, 0, 1],
            [0x409, 0, input, 0, out, u64::MAX],
            [0x409, 0, input, 0, end, 20],
            [0x409, 0, 0, 0, out, 8],
            [0x409, 0, end, 0, out, 8],
            [0x409, 0, input, end, out, 8],
            [0x436, 0, input, 0, out, 8],
        ] {
            assert_eq!(invoke(&mut img, op, &args), (0, 87));
        }
        assert_eq!(
            invoke(
                &mut img,
                op,
                &[0x409, NO_OVERRIDE as u64, input, end, out, 8]
            ),
            (0, 1004)
        );
        assert_eq!(img.read64(out).unwrap(), u64::MAX);
    }
}
