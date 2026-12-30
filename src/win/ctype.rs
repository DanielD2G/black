const UPPER: u8 = 1;
const LOWER: u8 = 2;
const DIGIT: u8 = 4;
const SPACE: u8 = 8;
const PUNCT: u8 = 16;
const CONTROL: u8 = 32;
const BLANK: u8 = 64;
const HEX: u8 = 128;
const ALPHA: u8 = UPPER | LOWER;
const GRAPH: u8 = ALPHA | DIGIT | PUNCT;

const FLAGS: [u8; 256] = {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 128 {
        let c = i as u8;
        table[i] = match c {
            9..=13 => CONTROL | SPACE,
            32 => SPACE | BLANK,
            b'0'..=b'9' => DIGIT | HEX,
            b'A'..=b'F' => UPPER | HEX,
            b'a'..=b'f' => LOWER | HEX,
            _ if c.is_ascii_uppercase() => UPPER,
            _ if c.is_ascii_lowercase() => LOWER,
            _ if c.is_ascii_control() => CONTROL,
            _ => PUNCT,
        };
        i += 1;
    }
    table
};

/// Whether a unit past ASCII is a punctuation mark or a symbol, by the blocks that hold them.
fn wide_mark(unit: u16, ch: char) -> bool {
    matches!(
        unit,
        0xa1..=0xbf
            | 0xd7
            | 0xf7
            | 0x2010..=0x2027
            | 0x2030..=0x205e
            | 0x20a0..=0x20c0
            | 0x2100..=0x214f
            | 0x2190..=0x23ff
            | 0x2500..=0x27bf
            | 0x3001..=0x3020
            | 0x30fb
            | 0xff01..=0xff0f
            | 0xff1a..=0xff20
            | 0xff3b..=0xff40
            | 0xff5b..=0xff65
    ) && !ch.is_alphanumeric()
}

/// The CT_CTYPE1 word of a UTF-16 unit, as GetStringTypeW returns it.
pub(super) fn wide_flags(unit: u16) -> u16 {
    let ch = char::from_u32(unit.into()).unwrap_or(char::REPLACEMENT_CHARACTER);
    let mut flags = 0x200;
    for (bit, present) in [
        (UPPER, ch.is_uppercase()),
        (LOWER, ch.is_lowercase()),
        (DIGIT, ch.is_ascii_digit()),
        (SPACE, ch.is_whitespace()),
        (PUNCT, ch.is_ascii_punctuation() || wide_mark(unit, ch)),
        (CONTROL, ch.is_control()),
        (BLANK, matches!(ch, ' ' | '\t')),
        (HEX, ch.is_ascii_hexdigit()),
    ] {
        if present {
            flags |= u16::from(bit);
        }
    }
    flags | (u16::from(ch.is_alphabetic()) << 8)
}

/// The iswalpha family. WEOF has no class.
pub(super) fn wide_classify(op: &str, unit: u16, mask: u64) -> u64 {
    const LETTER: u16 = 0x100;
    if unit == u16::MAX {
        return 0;
    }
    let flags = wide_flags(unit);
    let print = LETTER | u16::from(DIGIT | PUNCT);
    let bits = match op {
        "iswalpha" => LETTER,
        "iswalnum" => LETTER | u16::from(DIGIT),
        "iswascii" => return u64::from(unit < 128),
        "iswblank" => u16::from(BLANK),
        "iswcntrl" => u16::from(CONTROL),
        "iswdigit" => u16::from(DIGIT),
        "iswgraph" => print,
        "iswlower" => u16::from(LOWER),
        "iswprint" if flags & u16::from(SPACE | CONTROL) == u16::from(SPACE) => u16::from(SPACE),
        "iswprint" => print,
        "iswpunct" => u16::from(PUNCT),
        "iswspace" => u16::from(SPACE),
        "iswupper" => u16::from(UPPER),
        "iswxdigit" => u16::from(HEX),
        _ => mask as u16,
    };
    u64::from(flags & bits)
}

pub(super) fn locale_flags(c: u8) -> u16 {
    let flags = FLAGS[c as usize];
    // Black's __pctype_func also exposes C1_ALPHA for alphabetic bytes.
    u16::from(flags) | (u16::from(flags & ALPHA != 0) << 8)
}

#[inline]
pub(crate) fn byte_import(name: &str) -> Option<(&str, &str)> {
    let (dll, op) = name.split_once('!')?;
    const PRIVATE: &str = "api-ms-win-crt-private-l1-1-0.dll";
    const UCRT: &str = "ucrtbase.dll";
    Some(match (dll, op) {
        // Wine's kernel32 imports these registry entry points. KernelBase
        // also hosts the public version and process information exports.
        (
            "kernel32.dll",
            "RegCloseKey" | "RegOpenKeyExA" | "RegOpenKeyExW" | "RegEnumValueA" | "RegEnumValueW"
            | "RegQueryValueExA" | "RegQueryValueExW",
        ) => ("advapi32.dll", op),
        (
            "kernelbase.dll",
            "GetFileVersionInfoSizeW"
            | "GetFileVersionInfoSizeA"
            | "GetFileVersionInfoW"
            | "GetFileVersionInfoA"
            | "VerQueryValueW"
            | "VerQueryValueA",
        ) => ("version.dll", op),
        ("kernelbase.dll", "GetProcessMemoryInfo") => ("psapi.dll", op),
        // CRT contracts are hosted by the UCRT, including descriptor imports
        // emitted against the math contract by some x64 toolchains.
        ("api-ms-win-crt-math-l1-1-0.dll", "_fdopen" | "_wfdopen") => (UCRT, op),
        (PRIVATE, "strchr" | "strrchr" | "strstr" | "wcschr" | "wcsrchr") => (UCRT, op),
        (
            PRIVATE | UCRT,
            "_o_malloc"
            | "_o_free"
            | "_o_calloc"
            | "_o_realloc"
            | "_o__callnewh"
            | "_o__initialize_onexit_table"
            | "_o__register_onexit_function"
            | "_o__execute_onexit_table"
            | "_o___pctype_func"
            | "_o__isctype"
            | "_o__stricmp"
            | "_o__strnicmp"
            | "_o__tolower"
            | "_o__toupper"
            | "_o_isalnum"
            | "_o_isalpha"
            | "_o_isblank"
            | "_o_iscntrl"
            | "_o_isdigit"
            | "_o_isgraph"
            | "_o_islower"
            | "_o_isprint"
            | "_o_ispunct"
            | "_o_isspace"
            | "_o_isupper"
            | "_o_isxdigit"
            | "_o_strcoll"
            | "_o_tolower"
            | "_o_toupper"
            | "_o_iswspace"
            | "_o_iswxdigit",
        ) => (UCRT, &op[3..]),
        _ => (dll, op),
    })
}

#[inline]
pub(crate) fn byte_classify(dll: &str, op: &str, arg: u64, mask: u64) -> Option<u64> {
    if op == "__toascii" {
        return matches!(
            dll,
            "api-ms-win-crt-convert-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll"
        )
        .then_some(arg & 127);
    }
    if !matches!(
        dll,
        "api-ms-win-crt-string-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll"
    ) {
        return None;
    }
    let n = arg as u32;
    let c = n as u8;
    let flags = if n < 256 { FLAGS[c as usize] } else { 0 };
    let bits = match op {
        "isspace" => SPACE,
        "isalpha" => ALPHA,
        "isalnum" => ALPHA | DIGIT,
        "iscntrl" => CONTROL,
        "isdigit" => DIGIT,
        "isgraph" => GRAPH,
        "islower" => LOWER,
        "isprint" => GRAPH | BLANK,
        "ispunct" => PUNCT,
        "isupper" => UPPER,
        "isxdigit" => HEX,
        "isblank" => return Some(u64::from(matches!(n, 9 | 32))),
        "isascii" | "__isascii" => return Some(u64::from(n < 128)),
        "_isctype" => return Some(u64::from(flags) & mask),
        "__iscsym" => {
            return Some(u64::from(
                n == u32::from(b'_') || flags & (ALPHA | DIGIT) != 0,
            ));
        }
        "__iscsymf" => return Some(u64::from(n == u32::from(b'_') || flags & ALPHA != 0)),
        "_tolower" => return Some(u64::from(n.wrapping_add(32))),
        "_toupper" => return Some(u64::from(n.wrapping_sub(32))),
        "tolower" | "toupper" if n == u32::MAX => return Some(u64::from(n)),
        "tolower" if n < 256 => return Some(u64::from(c.to_ascii_lowercase())),
        "toupper" if n < 256 => return Some(u64::from(c.to_ascii_uppercase())),
        _ => return None,
    };
    Some(u64::from(flags & bits != 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_crt_wrappers_use_the_runtime_heap_and_exit_tables() {
        use crate::win::{Cpu, System};
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let mut cpu = Cpu::default();
        cpu.gpr[4] = img.stack - 256;
        let table = img.stack - 512;
        let entry = img.entry;
        let mut call = |op: &str, a, b| {
            cpu.gpr[1] = a;
            cpu.gpr[2] = b;
            sys.call(
                &format!("api-ms-win-crt-private-l1-1-0.dll!_o_{op}"),
                &mut cpu,
                &mut img,
                false,
                &[],
            )
            .unwrap();
            cpu.gpr[0]
        };
        let p = call("malloc", 32, 0);
        assert_ne!(p, 0);
        call("free", p, 0);
        assert_eq!(call("_initialize_onexit_table", table, 0), 0);
        assert_eq!(call("_register_onexit_function", table, entry), 0);
        assert_eq!(sys.on_exit[&table], [entry]);
        assert!(!sys.allocations.contains_key(&p));
    }

    #[test]
    fn c_locale_byte_masks_and_case_maps() {
        for c in 0..=255u8 {
            let classify = |op, mask| byte_classify("ucrtbase.dll", op, u64::from(c), mask);
            let expected = u64::from(c.is_ascii_uppercase())
                | (u64::from(c.is_ascii_lowercase()) << 1)
                | (u64::from(c.is_ascii_digit()) << 2)
                | (u64::from(c.is_ascii_whitespace() || c == 11) << 3)
                | (u64::from(c.is_ascii_punctuation()) << 4)
                | (u64::from(c.is_ascii_control()) << 5)
                | (u64::from(c == b' ') << 6)
                | (u64::from(c.is_ascii_hexdigit()) << 7);
            for mask in 0..512 {
                assert_eq!(classify("_isctype", mask), Some(expected & mask));
            }
            assert_eq!(
                u64::from(locale_flags(c)),
                expected | (u64::from(c.is_ascii_alphabetic()) << 8)
            );
            assert_eq!(classify("toupper", 0), Some(c.to_ascii_uppercase() as u64));
            assert_eq!(classify("tolower", 0), Some(c.to_ascii_lowercase() as u64));
            assert_eq!(classify("__toascii", 0), Some(u64::from(c & 127)));
            assert_eq!(
                classify("__iscsym", 0),
                Some(u64::from(c.is_ascii_alphanumeric() || c == b'_'))
            );
            assert_eq!(
                classify("__iscsymf", 0),
                Some(u64::from(c.is_ascii_alphabetic() || c == b'_'))
            );
        }
    }
}
