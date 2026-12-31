use super::*;

/// The C runtime locales that Black offers: "C", and the user's language with
/// one of the code pages that the conversion functions support.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Locale {
    page: u32,
}

const CATEGORIES: [&str; 5] = [
    "LC_COLLATE",
    "LC_CTYPE",
    "LC_MONETARY",
    "LC_NUMERIC",
    "LC_TIME",
];
const COLLATE: usize = 0;
const CTYPE: usize = 1;
const MONETARY: usize = 2;
const NUMERIC: usize = 3;
// Offsets inside the block that locale_field hands out.
const NAMES: u64 = 192;
const STRINGS: u64 = 256;
const TYPES: u64 = 512;

impl Locale {
    fn parse(name: &str) -> Option<Self> {
        if matches!(name, "" | "C" | "POSIX") {
            return Some(Self::default());
        }
        let (language, page) = name.split_once('.').unwrap_or((name, "ACP"));
        let user = ["", "English_United States", "English", "en-US", "en_US"];
        // A name that GetUserDefaultLocaleName gave must be valid here too, and it keeps the
        // decimal point: programs also read their own files with this locale.
        let player = nls::languages::user().name;
        if !user
            .iter()
            .chain([&player])
            .any(|v| v.eq_ignore_ascii_case(language))
        {
            return None;
        }
        let page = match page.to_ascii_uppercase().as_str() {
            "ACP" | "1252" => 1252,
            "OCP" | "437" => 437,
            "UTF8" | "UTF-8" | "65001" => 65001,
            _ => return None,
        };
        Some(Self { page })
    }

    fn name(self) -> String {
        match self.page {
            0 => "C".into(),
            65001 => "English_United States.utf8".into(),
            page => format!("English_United States.{page}"),
        }
    }
}

fn combined(all: &[Locale; 5]) -> String {
    if all.iter().all(|v| *v == all[0]) {
        return all[0].name();
    }
    let parts: Vec<_> = CATEGORIES
        .iter()
        .zip(all)
        .map(|(key, v)| format!("{key}={}", v.name()))
        .collect();
    parts.join(";")
}

fn select(category: u32, name: &str, mut all: [Locale; 5]) -> Option<[Locale; 5]> {
    if category != 0 {
        *all.get_mut(category as usize - 1)? = Locale::parse(name)?;
    } else if name.contains('=') {
        for part in name.split(';') {
            let (key, value) = part.split_once('=')?;
            all[CATEGORIES.iter().position(|v| *v == key)?] = Locale::parse(value)?;
        }
    } else {
        all = [Locale::parse(name)?; 5];
    }
    Some(all)
}

impl System {
    pub(super) fn set_locale(
        &mut self,
        img: &mut Image,
        category: u32,
        name: u64,
        wide: bool,
    ) -> Result<u64> {
        if category > 5 {
            return Ok(0);
        }
        if name != 0 {
            let name = string(img, name, wide)?;
            let Some(next) = select(category, &name, self.locales) else {
                return Ok(0);
            };
            if next != self.locales {
                self.locales = next;
                self.publish_locale(img)?;
            }
        }
        let text = match category {
            0 => combined(&self.locales),
            n => self.locales[n as usize - 1].name(),
        };
        // Each category and character width keeps its own result.
        const SLOT: u64 = 512;
        if self.locale_text == 0 {
            self.locale_text = self.alloc(img, 12 * SLOT)?;
        }
        let ptr = self.locale_text + (2 * u64::from(category) + u64::from(wide)) * SLOT;
        paths::write(img, ptr, &text, wide, text.len())?;
        Ok(ptr)
    }

    pub(super) fn byte_to_wide(&self, byte: u32) -> u64 {
        const WEOF: u64 = 0xffff;
        let Ok(byte) = u8::try_from(byte) else {
            return WEOF;
        };
        match self.locales[CTYPE].page {
            0 => byte.into(),
            65001 if !byte.is_ascii() => WEOF,
            437 => console::decode(byte).into(),
            _ => cp1252_decode(byte).into(),
        }
    }

    pub(super) fn wide_to_multibyte(
        &self,
        img: &mut Image,
        dst: u64,
        unit: u16,
        state: u64,
    ) -> Result<u64> {
        // None of the supported code pages uses shift sequences.
        if state != 0 {
            img.put32(state, 0)?;
        }
        if dst == 0 {
            return Ok(1);
        }
        let mut bytes = [0; 4];
        let len = match self.locales[CTYPE].page {
            65001 => char::from_u32(unit.into()).map(|c| c.encode_utf8(&mut bytes).len()),
            page => {
                let byte = match page {
                    0 => u8::try_from(unit).ok(),
                    437 => (0..=255).find(|&b| console::decode(b) == unit),
                    _ => cp1252_encode(unit),
                };
                byte.map(|b| {
                    bytes[0] = b;
                    1
                })
            }
        };
        let Some(len) = len else {
            convert::errno(img, 42)?;
            return Ok(u64::MAX);
        };
        let p = img.writable(dst, len)?;
        img.mem[p..p + len].copy_from_slice(&bytes[..len]);
        Ok(len as u64)
    }

    pub(super) fn locale_field(&mut self, img: &mut Image, op: &str) -> Result<u64> {
        match op {
            "___lc_codepage_func" => return Ok(self.locales[CTYPE].page.into()),
            "___lc_collate_cp_func" => return Ok(self.locales[COLLATE].page.into()),
            "___mb_cur_max_func" => {
                return Ok(if self.locales[CTYPE].page == 65001 {
                    4
                } else {
                    1
                });
            }
            _ => (),
        }
        if self.locale_data == 0 {
            self.locale_data = self.alloc(img, 1024)?;
            let table = img.writable(self.locale_data + TYPES, 512)?;
            for c in 0..=127u8 {
                let flags = ctype::locale_flags(c);
                let p = table + 2 * c as usize;
                img.mem[p..p + 2].copy_from_slice(&flags.to_le_bytes());
            }
            self.publish_locale(img)?;
        }
        Ok(self.locale_data
            + match op {
                "__pctype_func" => TYPES,
                "___lc_locale_name_func" => NAMES,
                _ => 0,
            })
    }

    /// Refresh the structures that the runtime exposes by pointer.
    fn publish_locale(&mut self, img: &mut Image) -> Result<()> {
        let base = self.locale_data;
        if base == 0 {
            return Ok(());
        }
        // Every string is wide and also reads as a narrow one: a single unit.
        let mut at = base + STRINGS;
        let mut put = |img: &mut Image, text: &str, wide: bool| -> Result<u64> {
            let ptr = at;
            paths::write(img, ptr, text, wide, text.len())?;
            at += 16;
            Ok(ptr)
        };
        let blank = put(img, "", true)?;
        let dot = put(img, ".", true)?;
        let comma = put(img, ",", true)?;
        let minus = put(img, "-", true)?;
        let dollar = put(img, "$", true)?;
        let three = put(img, "\u{3}", true)?;
        let code = put(img, "USD", false)?;
        let wide_code = put(img, "USD", true)?;
        let language = put(img, "en-US", true)?;
        for (i, v) in self.locales.iter().enumerate() {
            img.put64(
                base + NAMES + 8 * (i as u64 + 1),
                if v.page == 0 { 0 } else { language },
            )?;
        }
        let numeric = self.locales[NUMERIC].page != 0;
        let money = self.locales[MONETARY].page != 0;
        let when = |on: bool, value: u64| if on { value } else { blank };
        let lconv = [
            dot,
            when(numeric, comma),
            when(numeric, three),
            when(money, code),
            when(money, dollar),
            when(money, dot),
            when(money, comma),
            when(money, three),
            blank,
            when(money, minus),
        ];
        let wide = [
            dot,
            when(numeric, comma),
            when(money, wide_code),
            when(money, dollar),
            when(money, dot),
            when(money, comma),
            blank,
            when(money, minus),
        ];
        for (i, v) in lconv.iter().enumerate() {
            img.put64(base + 8 * i as u64, *v)?;
        }
        for (i, v) in wide.iter().enumerate() {
            img.put64(base + 88 + 8 * i as u64, *v)?;
        }
        let unset = if self.unsigned_locale { 255 } else { 127 };
        let digits = if money {
            [2, 2, 1, 0, 1, 0, 3, 0]
        } else {
            [unset; 8]
        };
        let p = img.writable(base + 80, 8)?;
        img.mem[p..p + 8].copy_from_slice(&digits);
        Ok(())
    }
}

#[test]
fn locale_names_select_code_pages_and_round_trip() {
    let c = [Locale::default(); 5];
    let page = |name| Locale::parse(name).map(|v| v.page);
    assert_eq!(page(".OCP"), Some(437));
    assert_eq!(page(".acp"), Some(1252));
    assert_eq!(page(".UTF-8"), Some(65001));
    assert_eq!(page("en-US"), Some(1252));
    assert_eq!(page("English_United States.437"), Some(437));
    assert_eq!(page("C"), Some(0));
    for bad in [".932", "Klingon", "C.437x", "."] {
        assert_eq!(page(bad), None, "{bad}");
    }
    let oem = select(0, ".OCP", c).unwrap();
    assert_eq!(combined(&oem), "English_United States.437");
    let mixed = select(2, ".utf8", c).unwrap();
    let text = combined(&mixed);
    assert!(text.starts_with("LC_COLLATE=C;LC_CTYPE=English_United States.utf8;"));
    assert!(select(0, &text, oem).unwrap() == mixed);
    assert!(select(0, "LC_CTYPE", c).is_none() && select(0, "X=C", c).is_none());
    let mexico = nls::languages::with_user("es-MX", || Locale::parse("es-mx"));
    assert_eq!(mexico.unwrap().name(), "English_United States.1252");
    assert!(Locale::parse("es-MX").is_none());
}

#[test]
fn wcrtomb_uses_the_character_locale_and_preserves_the_next_byte() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    let dst = img.stack - 512;
    let state = dst + 16;
    let op = "api-ms-win-crt-convert-l1-1-0.dll!wcrtomb";
    let mut cpu = Cpu::default();
    cpu.gpr[4] = img.stack - 128;
    for (page, unit, expected) in [
        (0, 0xe9, &[0xe9][..]),
        (0, 0, &[0]),
        (437, 0xe9, &[0x82]),
        (1252, 0x20ac, &[0x80]),
        (65001, 0x20ac, "€".as_bytes()),
        (65001, 0xd800, &[]),
        (0, 0x20ac, &[]),
    ] {
        sys.locales[CTYPE].page = page;
        img.put32(dst, u32::MAX).unwrap();
        img.put32(state, 0).unwrap();
        [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]] = [dst, unit, state];
        sys.call(op, &mut cpu, &mut img, false, &[]).unwrap();
        if expected.is_empty() {
            assert_eq!(cpu.gpr[0], u64::MAX);
            assert_eq!(img.read32(img.teb + 0x6050), Ok(42));
        } else {
            assert_eq!(cpu.gpr[0], expected.len() as u64);
        }
        let bytes = img.read32(dst).unwrap().to_le_bytes();
        assert_eq!(&bytes[..expected.len()], expected);
        assert_eq!(bytes[expected.len()], 0xff);
    }
    assert_eq!(sys.wide_to_multibyte(&mut img, 0, 0x20ac, 0), Ok(1));
}
