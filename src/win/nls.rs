use super::*;
use windows::{Call, Callback, Windows};

mod number;
pub(super) use number::number;

pub(super) struct FormatText {
    local: [u16; 128],
    spill: Vec<u16>,
    pub(super) len: usize,
    limit: usize,
    overflow: u32,
}

impl FormatText {
    pub(super) fn new(limit: usize, overflow: u32) -> Self {
        Self {
            local: [0; 128],
            spill: Vec::new(),
            len: 0,
            limit,
            overflow,
        }
    }

    pub(super) fn windows() -> Self {
        Self::new(1 << 20, 122)
    }

    pub(super) fn truncate(&mut self, len: usize) {
        self.len = len;
        self.spill.truncate(len.saturating_sub(self.local.len()));
    }

    pub(super) fn units(&self) -> impl DoubleEndedIterator<Item = u16> + '_ {
        self.local.iter().take(self.len).chain(&self.spill).copied()
    }

    pub(super) fn unit(&mut self, c: u16) -> std::result::Result<(), u32> {
        if self.len == self.limit {
            return Err(self.overflow);
        }
        if let Some(slot) = self.local.get_mut(self.len) {
            *slot = c;
        } else {
            self.spill.push(c);
        }
        self.len += 1;
        Ok(())
    }

    pub(super) fn write<const REVERSE: bool>(
        &self,
        img: &mut Image,
        dst: u64,
        cap: usize,
        ansi: bool,
    ) -> Result<u64> {
        let needed = self.len + 1;
        if cap == 0 {
            return Ok(needed as u64);
        }
        let n = needed.min(cap);
        let width = if ansi { 1 } else { 2 };
        let Ok(p) = img.writable(dst, n * width) else {
            return fail(img, 87);
        };
        let out = &mut img.mem[p..p + n * width];
        let mut iter = self.units();
        let units = std::iter::from_fn(|| {
            if REVERSE {
                iter.next_back()
            } else {
                iter.next()
            }
        })
        .chain([0]);
        if ansi {
            for (dst, c) in out.iter_mut().zip(units) {
                *dst = cp1252_encode(c).unwrap_or(b'?');
            }
        } else {
            for (dst, c) in out.as_chunks_mut::<2>().0.iter_mut().zip(units) {
                *dst = c.to_le_bytes();
            }
            out[n * 2 - 2..].fill(0);
        }
        if n < needed {
            return fail(img, 122);
        }
        Ok(needed as u64)
    }
}

const ALLOW_NEUTRAL: u32 = 0x0800_0000;

pub(super) fn valid_id(id: u32) -> bool {
    matches!(id, 9 | 0x7f | 0x409)
}

pub(super) fn supported_id(id: u32) -> bool {
    valid_id(id) || matches!(id, 0 | 0x400 | 0x800)
}

pub(super) fn resolve(img: &Image, value: u64, named: bool) -> Option<u32> {
    if named {
        named_id(img, value)
    } else {
        supported_id(value as u32).then_some(value as u32)
    }
}

pub(super) fn named_id(img: &Image, ptr: u64) -> Option<u32> {
    lookup(img, ptr, true)
}

fn lookup(img: &Image, ptr: u64, defaults: bool) -> Option<u32> {
    if ptr == 0 {
        return defaults.then_some(0x409);
    }
    let name = compare::text(img, ptr, -1)?;
    let (expected, id): (&[u8], _) = match name.len() {
        0 => return Some(0x7f),
        2 => (b"en", 9),
        5 => (b"en-us", 0x409),
        21 if defaults => (b"!x-sys-default-locale", 0x409),
        _ => return None,
    };
    name.iter()
        .zip(expected)
        .all(|([c, hi], expected)| *hi == 0 && c.eq_ignore_ascii_case(expected))
        .then_some(id)
}

pub(super) fn valid_name(img: &Image, ptr: u64) -> bool {
    lookup(img, ptr, false).is_some()
}

pub(super) fn convert(img: &mut Image, cpu: &Cpu, to_name: bool) -> Result<u64> {
    let (a, b, c, d) = (cpu.gpr[1], cpu.gpr[2], cpu.gpr[8] as i32, cpu.gpr[9] as u32);
    if !to_name {
        return match named_id(img, a) {
            Some(9) if b as u32 & ALLOW_NEUTRAL == 0 => Ok(0x409),
            Some(id) => Ok(id as u64),
            None => fail(img, 87),
        };
    }
    if !supported_id(a as u32) || c < 0 || (c != 0 && b == 0) {
        return fail(img, 87);
    }
    let name = match a as u32 {
        9 if d & ALLOW_NEUTRAL != 0 => "en",
        0x7f => "",
        _ => "en-US",
    };
    if c != 0 {
        if c as usize <= name.len() {
            return fail(img, 122);
        }
        paths::write(img, b, name, true, name.len())?;
    }
    Ok(name.len() as u64 + 1)
}

fn fail(img: &mut Image, code: u32) -> Result<u64> {
    set_error(img, code)?;
    Ok(0)
}

pub(super) fn enumerate(
    windows: &mut Windows,
    img: &mut Image,
    cpu: &Cpu,
    op: &str,
) -> Result<u64> {
    let proc = cpu.gpr[1];
    let flags = cpu.gpr[2] as u32;
    let ex = op == "EnumSystemLocalesEx";
    if !windows::proc_valid(img, proc) || ex && cpu.gpr[9] != 0 {
        return fail(img, 87);
    }
    let p = windows::temp(cpu.gpr[4])?;
    let mut batch = Vec::new();
    if ex {
        for (i, (name, kind)) in [("", 0x21), ("en", 0x11), ("en-US", 0x21)]
            .into_iter()
            .enumerate()
        {
            if flags == 0 || kind & flags != 0 {
                let ptr = p + 16 * i as u64;
                paths::write(img, ptr, name, true, name.len())?;
                batch.push(Call {
                    proc,
                    args: [ptr, kind as u64, cpu.gpr[8], 0],
                });
            }
        }
    } else if flags == 0 || flags & 3 != 0 {
        paths::write(img, p, "00000409", op.ends_with('W'), 8)?;
        batch.push(Call {
            proc,
            args: [p, 0, 0, 0],
        });
    }
    if !batch.is_empty() {
        windows.pending = Some(Callback::Locales(batch));
    }
    Ok(1)
}

#[cfg(test)]
pub(super) fn invoke(img: &mut Image, name: &str, args: &[u64]) -> (u64, u32) {
    let mut sys = System::new(img);
    let mut cpu = Cpu::default();
    cpu.gpr[4] = img.stack - 128;
    for (&reg, &arg) in [1, 2, 8, 9].iter().zip(args) {
        cpu.gpr[reg] = arg;
    }
    for i in 4..9 {
        img.put64(
            cpu.gpr[4] + 8 * (i + 1) as u64,
            args.get(i).copied().unwrap_or(0),
        )
        .unwrap();
    }
    set_error(img, 123).unwrap();
    sys.call(name, &mut cpu, img, false, b"").unwrap();
    (cpu.gpr[0], img.read64(img.teb + 0x68).unwrap() as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concrete_ids_and_default_selectors_are_distinct() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let p = img.stack - 1024;
        for (name, id) in [("", 0x7f), ("EN", 9), ("en-us", 0x409)] {
            paths::write(&mut img, p, name, true, name.len()).unwrap();
            assert_eq!(
                invoke(&mut img, "kernel32.dll!IsValidLocaleName", &[p]),
                (1, 123)
            );
            assert_eq!(
                invoke(&mut img, "kernel32.dll!IsValidLocale", &[id, 1]),
                (1, 123)
            );
            assert_eq!(
                invoke(
                    &mut img,
                    "kernel32.dll!LocaleNameToLCID",
                    &[p, ALLOW_NEUTRAL as u64]
                ),
                (id, 123)
            );
        }
        for id in [0, 0x400, 0x800, 0x407] {
            assert_eq!(
                invoke(&mut img, "kernel32.dll!IsValidLocale", &[id, 2]),
                (0, 123)
            );
        }
        for name in ["!x-sys-default-locale", "de-DE"] {
            paths::write(&mut img, p, name, true, name.len()).unwrap();
            assert_eq!(
                invoke(&mut img, "kernel32.dll!IsValidLocaleName", &[p]),
                (0, 123)
            );
        }
        assert_eq!(
            invoke(
                &mut img,
                "kernel32.dll!LCIDToLocaleName",
                &[9, p, 2, ALLOW_NEUTRAL as u64]
            ),
            (0, 122)
        );
        assert_eq!(
            invoke(
                &mut img,
                "kernel32.dll!LCIDToLocaleName",
                &[0x407, p, 10, 0]
            ),
            (0, 87)
        );
        assert_eq!(
            invoke(&mut img, "kernel32.dll!EnumSystemLocalesW", &[0, 0]),
            (0, 87)
        );
    }

    #[test]
    fn locale_info_uses_the_callers_units_and_checks_types_before_querying_size() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let p = img.stack - 1024;
        let name = p - 64;
        let ex = "kernelbase.dll!GetLocaleInfoEx";
        paths::write(&mut img, name, "en", true, 2).unwrap();
        assert_eq!(invoke(&mut img, ex, &[name, 0x5c, p, 3]), (3, 123));
        assert_eq!(string(&img, p, true).unwrap(), "en");
        assert_eq!(invoke(&mut img, ex, &[name, 0x20000071, p, 2]), (2, 123));
        assert_eq!(img.read64(p).unwrap() as u32, 1);
        assert_eq!(invoke(&mut img, ex, &[name, 0x2000001f, 0, 0]), (0, 1004));
        let a = "kernel32.dll!GetLocaleInfoA";
        assert_eq!(invoke(&mut img, a, &[0x7f, 20, p, 2]), (2, 123));
        assert_eq!(img.read64(p).unwrap() as u16, 0xa4);
        assert_eq!(invoke(&mut img, a, &[0x409, 0x20000001, p, 3]), (0, 122));
        assert_eq!(invoke(&mut img, a, &[0x409, 0x20000001, p, 4]), (4, 123));
        assert_eq!(img.read64(p).unwrap() as u32, 0x409);
        assert_eq!(invoke(&mut img, a, &[0x407, 1, p, 8]), (0, 87));
    }

    #[test]
    fn locale_info_calendar_names_begin_with_monday() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let p = img.stack - 1024;
        for (id, key, expected) in [
            (0x409, 0x2a, "Monday"),
            (9, 0x37, "Sun"),
            (0x409, 0x43, "December"),
            (0x409, 0x44, "Jan"),
            (0x7f, 0x1003, "HH:mm:ss"),
            (0x7f, 0x78, "MMMM dd"),
            (0x7f, 20, "¤"),
            (0x7f, 1, "007f"),
            (0x7f, 9, "0409"),
            (0x409, 0x100f, ""),
            (0x409, 0x1006, "MMMM yyyy"),
        ] {
            assert_eq!(
                invoke(&mut img, "kernelbase.dll!GetLocaleInfoW", &[id, key, p, 64]),
                (expected.encode_utf16().count() as u64 + 1, 123)
            );
            assert_eq!(string(&img, p, true).unwrap(), expected);
        }
    }
}
