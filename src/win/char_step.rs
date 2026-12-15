use super::*;

pub(super) fn lead(page: u32, ch: u8) -> bool {
    match page {
        932 => matches!(ch, 0x81..=0x9f | 0xe0..=0xfc),
        936 | 949 | 950 => (0x81..=0xfe).contains(&ch),
        1361 => matches!(ch, 0x84..=0xd3 | 0xd8..=0xde | 0xe0..=0xf9),
        _ => false,
    }
}

fn next(img: &Image, page: u32, p: u64) -> Result<u64> {
    let first = img.mem[img.offset(p, 1)?];
    if first == 0 {
        return Ok(p);
    }
    let pair = lead(page, first) && img.mem[img.offset(p + 1, 1)?] != 0;
    Ok(p + 1 + u64::from(pair))
}

fn previous(img: &Image, page: u32, mut start: u64, end: u64) -> Result<u64> {
    if start == 0 || start >= end {
        return Ok(start);
    }
    if matches!(page, 932 | 936 | 949 | 950 | 1361) {
        loop {
            let p = next(img, page, start)?;
            if p == start || p >= end {
                return Ok(start);
            }
            start = p;
        }
    }
    while start < end - 1 {
        let mut n = (end - 1 - start).min(4096 - (start & 4095)) as usize;
        let offset = img.offset(start, n).or_else(|_| {
            n = 1;
            img.offset(start, 1)
        })?;
        if let Some(k) = img.mem[offset..offset + n].iter().position(|&b| b == 0) {
            return Ok(start + k as u64);
        }
        start += n as u64;
    }
    Ok(start)
}

pub(super) fn step(img: &Image, cpu: &Cpu, op: &str) -> Result<u64> {
    let [a, b, c] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
    match op {
        "CharPrevA" => previous(img, 1252, a, b),
        "CharPrevExA" => previous(img, a as u16 as u32, b, c),
        "CharNextA" => next(img, 1252, a),
        "CharNextExA" => next(img, a as u16 as u32, b),
        "CharPrevW" | "CharPrevWrapW" => Ok(if b > a { b.wrapping_sub(2) } else { b }),
        "CharNextW" | "CharNextWrapW" => {
            let p = img.offset(a, 2)?;
            Ok(a + 2 * u64::from(img.mem[p] | img.mem[p + 1] != 0))
        }
        _ => unreachable!(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lead_bytes_follow_code_page_boundaries() {
        for (cp, ranges) in [
            (932, &[(129, 159), (224, 252)][..]),
            (936, &[(129, 254)][..]),
            (949, &[(129, 254)][..]),
            (950, &[(129, 254)][..]),
            (1361, &[(132, 211), (216, 222), (224, 249)][..]),
            (1252, &[][..]),
            (65001, &[][..]),
        ] {
            for v in 0..=255 {
                assert_eq!(
                    lead(cp, v),
                    ranges.iter().any(|&(lo, hi)| (lo..=hi).contains(&v))
                );
            }
        }
    }

    #[test]
    fn previous_clamps_to_zero_across_guest_pages_and_stops_inside_a_pair() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let ptr = (img.stack & !4095) - 1;
        let off = img.writable(ptr, 6).unwrap();
        img.mem[off..off + 6].copy_from_slice(&[0x81, 0x82, 0x42, 0x81, 0, 0x43]);
        assert_eq!(previous(&img, 932, 0, u64::MAX), Ok(0));
        for (offset, expected) in [0, 0, 0, 2, 3, 4, 4].into_iter().enumerate() {
            assert_eq!(
                previous(&img, 932, ptr, ptr + offset as u64),
                Ok(ptr + expected)
            );
        }
        assert_eq!(previous(&img, 1252, ptr, u64::MAX), Ok(ptr + 4));
        assert_eq!(next(&img, 932, ptr + 3), Ok(ptr + 4));
        assert_eq!(next(&img, 932, ptr + 4), Ok(ptr + 4));
    }
}
