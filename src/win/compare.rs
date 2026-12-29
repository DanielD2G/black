use super::*;
use std::cmp::Ordering;

const IGNORE_CASE: u32 = 0x1;
const LINGUISTIC_IGNORE_CASE: u32 = 0x10;
const STRING_SORT: u32 = 0x1000;
const LINGUISTIC_CASING: u32 = 0x0800_0000;
const FLAGS: u32 = IGNORE_CASE | LINGUISTIC_IGNORE_CASE | STRING_SORT | LINGUISTIC_CASING;

type Wide = [[u8; 2]];

pub(super) fn text(img: &Image, ptr: u64, count: i32) -> Option<&Wide> {
    if ptr == 0 {
        return None;
    }
    if count >= 0 {
        let len = count as usize * 2;
        let p = img.offset(ptr, len).ok()?;
        return Some(img.mem[p..p + len].as_chunks().0);
    }
    let p = img.offset(ptr, 2).ok()?;
    let end = if p < img.main_len {
        img.main_len
    } else {
        let w = img.windows.iter().find(|w| {
            ptr.wrapping_sub(w.start) < w.size && crate::pe::page_rights(w.protection) != 1
        })?;
        w.offset + w.size as usize
    };
    let chars: &Wide = img.mem[p..end].as_chunks().0;
    let n = chars.iter().position(|c| *c == [0, 0])?;
    Some(&chars[..n])
}

fn upper(c: u16) -> u16 {
    if c < 128 {
        return (c as u8).to_ascii_uppercase() as u16;
    }
    let Some(ch) = char::from_u32(c as u32) else {
        return c;
    };
    let mut chars = ch.to_uppercase();
    match (chars.next(), chars.next()) {
        (Some(u), None) if u.len_utf16() == 1 => u as u16,
        _ => c,
    }
}

fn ordinal(a: &Wide, b: &Wide, ignore_case: bool) -> Ordering {
    for (&x, &y) in a.iter().zip(b) {
        if x == y {
            continue;
        }
        let (x, y) = (u16::from_le_bytes(x), u16::from_le_bytes(y));
        if !ignore_case {
            return x.cmp(&y);
        }
        let order = upper(x).cmp(&upper(y));
        if order != Ordering::Equal {
            return order;
        }
    }
    a.len().cmp(&b.len())
}

fn latin(c: u16) -> (u16, u16) {
    let accent = [0x300, 0x301, 0x302, 0x303, 0x308, 0x30a];
    let simple = [0x300, 0x301, 0x302, 0x308];
    let (base, mark) = match c {
        0xc0..=0xc5 => (b'A', accent[(c - 0xc0) as usize]),
        0xc7 => (b'C', 0x327),
        0xc8..=0xcb => (b'E', simple[(c - 0xc8) as usize]),
        0xcc..=0xcf => (b'I', simple[(c - 0xcc) as usize]),
        0xd1 => (b'N', 0x303),
        0xd2..=0xd6 => (b'O', accent[(c - 0xd2) as usize]),
        0xd9..=0xdc => (b'U', simple[(c - 0xd9) as usize]),
        0xdd => (b'Y', 0x301),
        0x178 => (b'Y', 0x308),
        _ => return (c, 0),
    };
    (base as u16, mark)
}

fn letter<T: Copy>(
    s: &mut &[T],
    word: bool,
    marks: &mut bool,
    decode: impl Fn(T) -> u16,
) -> Option<(u16, u16, bool)> {
    while let Some((&bytes, rest)) = s.split_first() {
        *s = rest;
        let c = decode(bytes);
        if matches!(c, 0 | 0xad | 0x640) {
            continue;
        }
        if word && matches!(c, 0x27 | 0x2d) {
            *marks = true;
            continue;
        }
        let u = upper(c);
        let (base, mut accent) = if u < 128 { (u, 0) } else { latin(u) };
        if accent == 0
            && let Some((&next, rest)) = s.split_first()
            && let mark @ 0x300..=0x36f = decode(next)
        {
            accent = mark;
            *s = rest;
        }
        return Some((base, accent, c == u));
    }
    None
}

fn english<T: Copy + Eq>(
    a: &[T],
    b: &[T],
    flags: u32,
    decode: impl Fn(T) -> u16 + Copy,
) -> Ordering {
    let word = flags & STRING_SORT == 0;
    let ignore_case = flags & (IGNORE_CASE | LINGUISTIC_IGNORE_CASE) != 0;
    if ignore_case
        && a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            x == y || {
                let (x, y) = (decode(*x), decode(*y));
                x | y < 128 && (x as u8).eq_ignore_ascii_case(&(y as u8))
            }
        })
    {
        return Ordering::Equal;
    }
    let (mut left, mut right) = (a, b);
    let (mut accent, mut case) = (Ordering::Equal, Ordering::Equal);
    let mut marks = false;
    loop {
        match (
            letter(&mut left, word, &mut marks, decode),
            letter(&mut right, word, &mut marks, decode),
        ) {
            (Some((x, ax, cx)), Some((y, ay, cy))) => {
                if x != y {
                    let primary = |u: u16| (u >= 128 || (u as u8).is_ascii_alphanumeric(), u);
                    return primary(x).cmp(&primary(y));
                }
                accent = accent.then(ax.cmp(&ay));
                if !ignore_case {
                    case = case.then(cx.cmp(&cy));
                }
            }
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (None, None) => break,
        }
    }
    let order = accent.then(case);
    if marks && order == Ordering::Equal {
        // English word sort defers hyphens and apostrophes until after letter weights.
        let marks = |(i, c): (usize, T)| match decode(c) {
            unit @ (0x27 | 0x2d) => Some((std::cmp::Reverse(i), unit)),
            _ => None,
        };
        return a
            .iter()
            .copied()
            .enumerate()
            .filter_map(marks)
            .cmp(b.iter().copied().enumerate().filter_map(marks));
    }
    order
}

fn ansi(img: &Image, ptr: u64, count: i32) -> Option<&[u8]> {
    if ptr == 0 {
        return None;
    }
    if count < 0 {
        return byte_string(img, ptr, img.mem.len(), None).ok();
    }
    let len = count as usize;
    let p = img.offset(ptr, len).ok()?;
    Some(&img.mem[p..p + len])
}

fn fail(img: &mut Image, error: u32) -> Result<u64> {
    set_error(img, error)?;
    Ok(0)
}

pub(super) fn call(op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
    let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
    let sp = cpu.gpr[4];
    let fifth = img.read64(sp + 40)?;
    let binary = op == "CompareStringOrdinal";
    let (x, nx, y, ny, flags) = if binary {
        if fifth as u32 > 1 || (b as i32) < -1 || (d as i32) < -1 {
            return fail(img, 87);
        }
        (a, b as i32, c, d as i32, fifth as u32)
    } else {
        let mask = if op == "CompareStringA" {
            FLAGS | 0x4000_0000
        } else {
            FLAGS
        };
        if b as u32 & !mask != 0 {
            return fail(img, 1004);
        }
        let valid = match op {
            "CompareStringA" | "CompareStringW" => nls::supported_id(a as u32),
            "CompareStringEx" => {
                nls::named_id(img, a).is_some()
                    && img.read64(sp + 56)? == 0
                    && img.read64(sp + 64)? == 0
                    && img.read64(sp + 72)? == 0
            }
            _ => false,
        };
        if !valid {
            return fail(img, 87);
        }
        (c, d as i32, fifth, img.read64(sp + 48)? as i32, b as u32)
    };
    if op == "CompareStringA" {
        let (Some(a), Some(b)) = (ansi(img, x, nx), ansi(img, y, ny)) else {
            return fail(img, 87);
        };
        return Ok(if a == b {
            2
        } else {
            (english(a, b, flags, cp1252_decode) as i32 + 2) as u64
        });
    }
    let (Some(a), Some(b)) = (text(img, x, nx), text(img, y, ny)) else {
        return fail(img, 87);
    };
    let order = if a == b {
        Ordering::Equal
    } else if binary {
        ordinal(a, b, flags != 0)
    } else {
        english(a, b, flags, u16::from_le_bytes)
    };
    Ok((order as i32 + 2) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    const Z: u64 = u32::MAX as u64;

    fn store(img: &mut Image, addr: u64, s: &str) {
        paths::write(img, addr, s, true, s.encode_utf16().count()).unwrap();
    }

    use nls::invoke;

    #[test]
    fn ansi_uses_codepage_and_exact_byte_lengths() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let (x, y) = (img.stack - 511, img.stack - 319);
        let op = "kernel32.dll!CompareStringA";
        for (ptr, bytes) in [(x, [0x9c, 0xe9, 0, b'x']), (y, [0x8c, 0xc9, 0, b'a'])] {
            let p = img.writable(ptr, 4).unwrap();
            img.mem[p..p + 4].copy_from_slice(&bytes);
        }
        for (flags, len, expected) in [
            (1, Z, 2),
            (0x40000001, 2, 2),
            (1, 4, 3),
            (0, 2, 1),
            (0, 0, 2),
        ] {
            assert_eq!(
                invoke(&mut img, op, &[0x409, flags, x, len, y, len]),
                (expected, 123)
            );
        }
        assert_eq!(invoke(&mut img, op, &[0x409, 8, x, 2, y, 2]), (0, 1004));
        assert_eq!(invoke(&mut img, op, &[0x409, 0, x, 2, 0, 0]), (0, 87));
        let end = img.base + img.main_len as u64 - 1;
        let p = img.writable(end, 1).unwrap();
        img.mem[p] = 0x9c;
        assert_eq!(invoke(&mut img, op, &[0x409, 0, end, 1, x, 1]), (2, 123));
        assert_eq!(invoke(&mut img, op, &[0x409, 0, end, Z, x, 1]), (0, 87));
    }

    #[test]
    fn ordinal_counts_utf16_units_and_embedded_nuls() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let (x, y) = (img.stack - 511, img.stack - 319);
        let op = "kernel32.dll!CompareStringOrdinal";
        store(&mut img, x, "A\0x");
        store(&mut img, y, "a\0b");
        for (a, b, ignore, result) in [
            (Z, Z, 0, 1),
            (Z, Z, 1, 2),
            (3, 3, 1, 3),
            (0, 0, 0, 2),
            (0, Z, 1, 1),
            (Z, 0, 0, 3),
            (2, 1, 1, 3),
        ] {
            assert_eq!(invoke(&mut img, op, &[x, a, y, b, ignore]), (result, 123));
        }
        store(&mut img, x, "é😀");
        store(&mut img, y, "É😃");
        assert_eq!(invoke(&mut img, op, &[x, 2, y, 2, 1]), (2, 123));
        assert_eq!(invoke(&mut img, op, &[x, 3, y, 3, 1]), (1, 123));
        store(&mut img, x, "Ā");
        store(&mut img, y, "ÿ");
        assert_eq!(invoke(&mut img, op, &[x, Z, y, Z, 0]), (3, 123));
        store(&mut img, x, "ß");
        store(&mut img, y, "s");
        assert_ne!(invoke(&mut img, op, &[x, Z, y, Z, 1]).0, 2);
    }

    #[test]
    fn linguistic_uses_name_or_lcid_and_compares_letters_before_case() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let (x, y, lang) = (img.stack - 512, img.stack - 384, img.stack - 256);
        let ex = "kernelbase.dll!CompareStringEx";
        let w = "kernel32.dll!CompareStringW";
        store(&mut img, x, "École");
        store(&mut img, y, "éCOLE!");
        for name in ["", "EN-us", "en", "!x-sys-default-locale"] {
            store(&mut img, lang, name);
            assert_eq!(invoke(&mut img, ex, &[lang, 1, x, Z, y, 5]), (2, 123));
        }
        assert_eq!(invoke(&mut img, ex, &[0, 0x08000010, x, Z, y, 5]), (2, 123));
        for id in [0x400, 0x800, 0x409, 0x7f] {
            assert_eq!(invoke(&mut img, w, &[id, 1, x, Z, y, 5]), (2, 123));
        }
        for (a, b, flags, result) in [
            ("READme.txt", "readme.TXT", 1, 2),
            ("A", "Ł", 1, 1),
            ("a", "A", 0, 1),
            ("aZ", "Ab", 0, 3),
            ("A", "aX", 0, 1),
            ("ab", "a-b", 0, 1),
            ("a-z", "ab", 0, 3),
            ("a-z", "ab", 0x1000, 1),
            ("", "", 0, 2),
            ("", "X", 0, 1),
            ("útil", "vent", 0, 1),
            ("café", "cafe", 1, 3),
            ("café", "cafe\u{301}", 0, 2),
        ] {
            store(&mut img, x, a);
            store(&mut img, y, b);
            assert_eq!(
                invoke(&mut img, ex, &[0, flags, x, Z, y, Z]),
                (result, 123),
                "{a:?} {b:?}"
            );
        }
        store(&mut img, x, "a\0b");
        store(&mut img, y, "ab");
        assert_eq!(invoke(&mut img, w, &[0x409, 0, x, 3, y, Z]), (2, 123));
        assert_eq!(invoke(&mut img, w, &[0x409, 0, x, Z - 1, y, Z]), (1, 123));
    }

    #[test]
    fn invalid_input_rejected_without_scanning_outside_guest_memory() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let x = img.stack - 512;
        let end = img.base + img.main_len as u64 - 2;
        let op = "kernel32.dll!CompareStringOrdinal";
        let ex = "kernelbase.dll!CompareStringEx";
        store(&mut img, x, "dv-MV");
        let i = img.writable(end, 2).unwrap();
        img.mem[i..i + 2].copy_from_slice(&[b'd', 0]);
        assert_eq!(invoke(&mut img, op, &[end, 1, x, 1, 0]), (2, 123));
        for args in [
            [end, Z, x, Z, 0],
            [end, 2, x, 1, 1],
            [0, 0, x, Z, 0],
            [x, Z, x, Z, 2],
            [x, Z - 1, x, Z, 1],
            [x, Z, x, i32::MAX as u64, 0],
        ] {
            assert_eq!(invoke(&mut img, op, &args), (0, 87));
        }
        assert_eq!(invoke(&mut img, ex, &[x, 0, x, Z, x, Z]), (0, 87));
        assert_eq!(
            invoke(&mut img, ex, &[0, 0x80000000, x, Z, x, Z]),
            (0, 1004)
        );
        assert_eq!(
            invoke(
                &mut img,
                "kernel32.dll!CompareStringW",
                &[0x436, 0, x, Z, x, Z]
            ),
            (0, 87)
        );
        for i in 6..9 {
            let mut args = [0, 0, x, Z, x, Z, 0, 0, 0];
            args[i] = x;
            assert_eq!(invoke(&mut img, ex, &args), (0, 87));
        }
    }
}
