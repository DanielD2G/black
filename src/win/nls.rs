use super::*;
use windows::{Call, Callback};

pub(super) mod geo;
pub(super) mod languages;
mod number;
use languages::Language;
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

pub(super) const INVARIANT: u32 = 0x7f;

pub(super) fn valid_id(id: u32) -> bool {
    id == INVARIANT || languages::by_id(id).is_some()
}

fn default_id(id: u32) -> bool {
    matches!(id, 0 | 0x400 | 0x800)
}

pub(super) fn supported_id(id: u32) -> bool {
    default_id(id) || valid_id(id)
}

/// The conventions of a supported identifier. The invariant ones start from English.
pub(super) fn language(id: u32) -> &'static Language {
    if default_id(id) {
        languages::user()
    } else {
        languages::by_id(id).unwrap_or(&languages::all()[0])
    }
}

pub(super) fn geo(id: u32) -> Option<&'static Language> {
    languages::all().iter().find(|l| l.geo.parse() == Ok(id))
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
        return defaults.then(|| languages::user().id);
    }
    // Programs name the language in every comparison, so this does not allocate.
    let name = compare::text(img, ptr, -1)?;
    let mut ascii = [0u8; 32];
    for (dst, [lo, hi]) in ascii.get_mut(..name.len())?.iter_mut().zip(name) {
        if *hi != 0 || !lo.is_ascii() {
            return None;
        }
        *dst = *lo;
    }
    let name = std::str::from_utf8(&ascii[..name.len()]).ok()?;
    if name.is_empty() {
        return Some(INVARIANT);
    }
    if name.eq_ignore_ascii_case("!x-sys-default-locale") {
        return defaults.then(|| languages::user().id);
    }
    languages::by_name(name).map(|(id, _)| id)
}

pub(super) fn valid_name(img: &Image, ptr: u64) -> bool {
    lookup(img, ptr, false).is_some()
}

pub(super) fn convert(img: &mut Image, cpu: &Cpu, to_name: bool) -> Result<u64> {
    let (a, b, c, d) = (cpu.gpr[1], cpu.gpr[2], cpu.gpr[8] as i32, cpu.gpr[9] as u32);
    if !to_name {
        return match named_id(img, a) {
            Some(id) if id != INVARIANT && b as u32 & ALLOW_NEUTRAL == 0 => {
                Ok(language(id).id.into())
            }
            Some(id) => Ok(id as u64),
            None => fail(img, 87),
        };
    }
    if !supported_id(a as u32) || c < 0 || (c != 0 && b == 0) {
        return fail(img, 87);
    }
    let id = a as u32;
    let known = language(id);
    let name = match id {
        INVARIANT => "",
        _ if d & ALLOW_NEUTRAL != 0 && id == known.parent => known.neutral,
        _ => known.name,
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

impl System {
    pub(super) fn enumerate_locales(
        &mut self,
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
        const SPECIFIC: u32 = 0x21;
        const NEUTRAL: u32 = 0x11;
        let mut names = Vec::new();
        if ex {
            names.push((String::new(), SPECIFIC));
            for l in languages::all() {
                if languages::by_id(l.parent).is_some_and(|first| first.id == l.id) {
                    names.push((l.neutral.into(), NEUTRAL));
                }
                names.push((l.name.into(), SPECIFIC));
            }
            names.retain(|(_, kind)| flags == 0 || kind & flags != 0);
        } else if flags == 0 || flags & 3 != 0 {
            names.extend(
                languages::all()
                    .iter()
                    .map(|l| (format!("{:08x}", l.id), 0)),
            );
        }
        const SLOT: u64 = 20;
        if self.locale_names == 0 {
            self.locale_names = self.alloc(img, SLOT * (2 * languages::all().len() as u64 + 1))?;
        }
        let mut batch = Vec::with_capacity(names.len());
        for (i, (name, kind)) in names.into_iter().enumerate() {
            let ptr = self.locale_names + SLOT * i as u64;
            paths::write(img, ptr, &name, !op.ends_with('A'), name.len())?;
            batch.push(Call {
                proc,
                args: [ptr, kind.into(), if ex { cpu.gpr[8] } else { 0 }, 0],
            });
        }
        if !batch.is_empty() {
            self.windows.pending = Some(Callback::Locales(batch));
        }
        Ok(1)
    }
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
        for id in [0, 0x400, 0x800, 0x436] {
            assert_eq!(
                invoke(&mut img, "kernel32.dll!IsValidLocale", &[id, 2]),
                (0, 123)
            );
        }
        let long = "en-US-".repeat(8);
        for name in ["!x-sys-default-locale", "af-ZA", "\u{165}n", &long] {
            let units = name.encode_utf16().count();
            paths::write(&mut img, p, name, true, units).unwrap();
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
                &[0x436, p, 10, 0]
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
        assert_eq!(invoke(&mut img, a, &[0x436, 1, p, 8]), (0, 87));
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

    #[test]
    fn defaults_follow_the_player_and_named_languages_do_not() {
        languages::with_user("es-MX", || {
            let mut img = crate::tests::vm(&[0xc3]).image;
            let p = img.stack - 1024;
            for (name, id) in [
                ("GetUserDefaultLCID", 0x80a),
                ("GetSystemDefaultLCID", 0x80a),
                ("GetUserDefaultLangID", 0x80a),
                ("GetSystemDefaultLangID", 0x80a),
                ("GetUserDefaultUILanguage", 0x80a),
                ("GetSystemDefaultUILanguage", 0x80a),
                ("GetThreadLocale", 0x80a),
                ("GetThreadUILanguage", 0x80a),
            ] {
                assert_eq!(
                    invoke(&mut img, &format!("kernel32.dll!{name}"), &[]).0,
                    id,
                    "{name}"
                );
            }
            // LOCALE_SISO639LANGNAME of the user, of the system and of English.
            for (id, code) in [(0x400, "es"), (0x800, "es"), (0x409, "en")] {
                let args = [id, 0x59, p, 16];
                assert_eq!(invoke(&mut img, "kernel32.dll!GetLocaleInfoA", &args).0, 3);
                assert_eq!(string(&img, p, false).unwrap(), code);
            }
            let args = [p, 16];
            let name = "kernel32.dll!GetUserDefaultLocaleName";
            assert_eq!(invoke(&mut img, name, &args).0, 6);
            assert_eq!(string(&img, p, true).unwrap(), "es-MX");
        });
    }
}

#[test]
fn windows_geo_returns_a_terminated_country_code() {
    languages::with_user("es-MX", || {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let out = img.stack - 256;
        let (id, _) = invoke(&mut img, "kernel32.dll!GetUserGeoID", &[16]);
        assert_eq!(id, 166);
        assert_eq!(
            invoke(&mut img, "kernel32.dll!GetGeoInfoW", &[id, 4, out, 3, 0]).0,
            3
        );
        assert_eq!(string(&img, out, true).unwrap(), "MX");
        assert_eq!(
            invoke(&mut img, "kernel32.dll!GetGeoInfoW", &[id, 4, out, 2, 0]),
            (0, 122)
        );
    });
}
