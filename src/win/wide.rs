use super::*;

fn raw(img: &Image, ptr: u64) -> Result<(usize, &[[u8; 2]])> {
    let p = img.offset(ptr, 2)?;
    let end = if p < img.main_len {
        img.main_len
    } else {
        let w = img
            .windows
            .iter()
            .find(|w| {
                crate::pe::page_rights(w.protection) != 1
                    && ptr.wrapping_sub(w.start) < w.size.saturating_sub(1)
            })
            .ok_or("unmapped wide string")?;
        w.offset + w.size as usize
    };
    Ok((p, img.mem[p..end].as_chunks().0))
}

fn span(img: &Image, ptr: u64, count: usize) -> Result<(usize, usize)> {
    let (p, units) = raw(img, ptr)?;
    let len = match units.iter().take(count).position(|&x| x == [0, 0]) {
        Some(n) => n,
        None if count <= units.len() => count,
        None => return Err("unterminated wide string".into()),
    };
    Ok((p, len * 2))
}

pub(super) fn compare(img: &mut Image, op: &str, a: u64, b: u64, count: usize) -> Result<u64> {
    let fold = !matches!(op, "wcscmp" | "wcsncmp");
    if fold && (a == 0 || b == 0) {
        convert::errno(img, 22)?;
        return Ok(i32::MAX as u64);
    }
    let count = if matches!(op, "_wcsicmp" | "wcscmp") {
        usize::MAX
    } else {
        count
    };
    if count == 0 {
        return Ok(0);
    }
    let (_, left) = raw(img, a)?;
    let (_, right) = raw(img, b)?;
    let n = count.min(left.len()).min(right.len());
    let value = |[lo, hi]: [u8; 2]| {
        if fold && hi == 0 {
            i32::from(lo.to_ascii_lowercase())
        } else {
            i32::from(u16::from_le_bytes([lo, hi]))
        }
    };
    for (&x, &y) in left[..n].iter().zip(&right[..n]) {
        if x != y {
            let difference = value(x) - value(y);
            if difference != 0 {
                let plain = op == "wcscmp";
                let result = if plain {
                    difference.signum()
                } else {
                    difference
                };
                return Ok(result as u32 as u64);
            }
        } else if x == [0, 0] {
            return Ok(0);
        }
    }
    if n == count {
        return Ok(0);
    }
    Err("unterminated wide comparison".into())
}

pub(super) fn copy_string(img: &mut Image, dst: u64, src: u64, append: bool) -> Result<u64> {
    let offset = if append {
        span(img, dst, usize::MAX)?.1
    } else {
        0
    };
    let (start, len) = span(img, src, usize::MAX)?;
    let out = img.writable(dst, offset + len + 2)?;
    img.mem.copy_within(start..start + len + 2, out + offset);
    Ok(dst)
}

pub(super) fn copy(img: &mut Image, dst: u64, src: u64, count: usize) -> Result<u64> {
    if count == 0 {
        return Ok(dst);
    }
    let size = count.checked_mul(2).ok_or("wide copy overflow")?;
    let out = img.writable(dst, size)?;
    let (start, bytes) = span(img, src, count)?;
    img.mem.copy_within(start..start + bytes, out);
    img.mem[out + bytes..out + size].fill(0);
    Ok(dst)
}

pub(super) fn upper(img: &mut Image, ptr: u64) -> Result<u64> {
    if ptr == 0 {
        convert::errno(img, 22)?;
        return Ok(0);
    }
    let (_, bytes) = span(img, ptr, usize::MAX)?;
    let p = img.writable(ptr, bytes)?;
    for [lo, hi] in img.mem[p..p + bytes].as_chunks_mut::<2>().0 {
        if *hi == 0 {
            lo.make_ascii_uppercase();
        }
    }
    Ok(ptr)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(img: &mut Image, ptr: u64, units: &[u16]) {
        let p = img.writable(ptr, units.len() * 2).unwrap();
        for (dst, ch) in img.mem[p..].as_chunks_mut::<2>().0.iter_mut().zip(units) {
            *dst = ch.to_le_bytes();
        }
    }

    #[test]
    fn unbounded_copies_preserve_code_units_and_the_end_of_the_buffer() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let a = img.stack - 513;
        let b = img.stack - 257;
        write(&mut img, a, &[1, 2, 3, 4, 5, 6]);
        write(&mut img, b, &[0xd800, 0x41, 0]);
        for op in ["wcscpy", "wcscat"] {
            let name = format!("api-ms-win-crt-string-l1-1-0.dll!{op}");
            assert_eq!(nls::invoke(&mut img, &name, &[a, b]).0, a);
        }
        assert_eq!(img.read64(a).unwrap(), 0x0041_d800_0041_d800);
        assert_eq!(img.read32(a + 8).unwrap(), 6 << 16);
        let find = "api-ms-win-crt-private-l1-1-0.dll!wcschr";
        assert_eq!(nls::invoke(&mut img, find, &[a, 0x41]).0, a + 2);
        assert_eq!(nls::invoke(&mut img, find, &[a, 0]).0, a + 8);
        let last = "api-ms-win-crt-private-l1-1-0.dll!wcsrchr";
        assert_eq!(nls::invoke(&mut img, last, &[a, 0x41]).0, a + 6);
    }

    #[test]
    fn guest_wide_comparisons_observe_c_locale_and_unsigned_unit_order() {
        let mut v = crate::tests::vm(&[0xc3]);
        let mut sys = System::new(&v.image);
        let a = v.image.stack - 129;
        let b = v.image.stack - 97;
        write(&mut v.image, a, &[0x41, 0xd800, 0xe4, 0, 7]);
        write(&mut v.image, b, &[0x61, 0xd800, 0xc4, 0, 8]);
        for (op, n, expected) in [
            ("_wcsicmp", 0, 32),
            ("_wcsnicmp", 2, 0),
            ("_wcsnicmp", 3, 32),
            ("wcsncmp", 1, -32),
            ("wcsncmp", 0, 0),
        ] {
            v.cpu.gpr[4] = v.image.stack;
            v.cpu.gpr[1] = a;
            v.cpu.gpr[2] = b;
            v.cpu.gpr[8] = n;
            sys.call(
                &format!("api-ms-win-crt-string-l1-1-0.dll!{op}"),
                &mut v.cpu,
                &mut v.image,
                false,
                &[],
            )
            .unwrap();
            assert_eq!(v.cpu.gpr[0], expected as u32 as u64);
        }
        write(&mut v.image, b, &[0x61, 0xd800, 0xe4, 0, 8]);
        assert_eq!(compare(&mut v.image, "_wcsicmp", a, b, 0), Ok(0));
        write(&mut v.image, a, &[0x0100]);
        write(&mut v.image, b, &[0x00ff]);
        assert_eq!(compare(&mut v.image, "wcsncmp", a, b, 1), Ok(1));
    }

    #[test]
    fn narrow_upper_returns_the_original_pointer_and_stops_at_nul() {
        let mut v = crate::tests::vm(&[0xc3]);
        let mut sys = System::new(&v.image);
        let src = v.image.stack - 128;
        for dll in [
            "api-ms-win-crt-string-l1-1-0.dll",
            "ucrtbase.dll",
            "msvcrt.dll",
        ] {
            v.image
                .put64(src, u64::from_le_bytes(*b"ig_01\xff\0x"))
                .unwrap();
            for ptr in [src, 0] {
                v.cpu.gpr[4] = v.image.stack;
                v.cpu.gpr[1] = ptr;
                sys.call(
                    &format!("{dll}!_strupr"),
                    &mut v.cpu,
                    &mut v.image,
                    false,
                    &[],
                )
                .unwrap();
                assert_eq!(v.cpu.gpr[0], ptr);
            }
            assert_eq!(v.image.read64(src).unwrap().to_le_bytes(), *b"IG_01\xff\0x");
        }
    }

    #[test]
    fn upper_and_copy_preserve_unpaired_surrogates_padding_and_sentinels() {
        let mut v = crate::tests::vm(&[0xc3]);
        let mut sys = System::new(&v.image);
        let src = v.image.stack - 160;
        let dst = v.image.stack - 128;
        write(&mut v.image, src, &[0x61, 0xdc61, 0xdf, 0, 0x62]);
        v.cpu.gpr[4] = v.image.stack;
        v.cpu.gpr[1] = src;
        sys.call("ucrtbase.dll!_wcsupr", &mut v.cpu, &mut v.image, false, &[])
            .unwrap();
        assert_eq!(v.cpu.gpr[0], src);
        assert_eq!(v.image.read64(src).unwrap(), 0x00df_dc61_0041);
        assert_eq!(v.image.read64(src + 8).unwrap() as u16, 0x62);
        write(&mut v.image, dst, &[0xeeee; 8]);
        v.cpu.gpr[4] = v.image.stack;
        v.cpu.gpr[1] = dst;
        v.cpu.gpr[2] = src;
        v.cpu.gpr[8] = 2;
        sys.call(
            "api-ms-win-crt-string-l1-1-0.dll!wcsncpy",
            &mut v.cpu,
            &mut v.image,
            false,
            &[],
        )
        .unwrap();
        assert_eq!(v.cpu.gpr[0], dst);
        assert_eq!(v.image.read64(dst).unwrap(), 0xeeee_eeee_dc61_0041);
        assert_eq!(copy(&mut v.image, dst, src, 6), Ok(dst));
        assert_eq!(v.image.read64(dst).unwrap(), 0x00df_dc61_0041);
        assert_eq!(v.image.read64(dst + 8).unwrap(), 0xeeee_eeee_0000_0000);
    }

    #[test]
    fn bounded_operations_stop_at_count_nul_or_first_mismatch() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let end = img.base + img.main_len as u64 - 2;
        let dst = img.stack - 32;
        write(&mut img, end, &[0x61]);
        write(&mut img, dst, &[0x62, 0, 0, 0]);
        assert_eq!(
            compare(&mut img, "_wcsicmp", end, dst, 0),
            Ok(u32::MAX as u64)
        );
        assert_eq!(compare(&mut img, "_wcsnicmp", end, end, 1), Ok(0));
        assert_eq!(compare(&mut img, "wcsncmp", 0, 0, 0), Ok(0));
        assert!(compare(&mut img, "wcsncmp", end, end, 2).is_err());
        assert!(upper(&mut img, end).is_err());
        assert!(copy(&mut img, dst, end, 2).is_err());
        assert!(copy(&mut img, dst, end, usize::MAX).is_err());
        assert!(copy(&mut img, end, dst, 2).is_err());
        assert_eq!(img.read64(dst).unwrap(), 0x62);
        assert_eq!(copy(&mut img, 0, 0, 0), Ok(0));
        assert_eq!(copy(&mut img, dst, end, 1), Ok(dst));
        assert_eq!(img.read64(dst).unwrap(), 0x61);
        write(&mut img, end, &[0]);
        assert_eq!(copy(&mut img, dst, end, 4), Ok(dst));
        assert_eq!(img.read64(dst).unwrap(), 0);
        assert_eq!(
            compare(&mut img, "_wcsnicmp", 0, dst, 0),
            Ok(i32::MAX as u64)
        );
        assert_eq!(img.read64(img.teb + 0x6050).unwrap() as u32, 22);
        convert::errno(&mut img, 0).unwrap();
        assert_eq!(upper(&mut img, 0), Ok(0));
        assert_eq!(img.read64(img.teb + 0x6050).unwrap() as u32, 22);
    }

    #[test]
    fn wide_spans_start_in_the_first_view_that_contains_a_full_unit() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let offset = img.mem.len();
        img.mem.resize(offset + 8192, 0);
        let first = crate::pe::Window {
            start: 0x6900_0000_0000,
            size: 4096,
            offset,
            protection: 4,
        };
        let ptr = first.start + first.size - 1;
        img.windows.extend([
            first,
            crate::pe::Window {
                start: ptr,
                offset: offset + 4096,
                ..first
            },
        ]);
        write(&mut img, ptr, &[0x61, 0x62, 0]);
        assert_eq!(span(&img, ptr, 3), Ok((offset + 4096, 4)));
        assert_eq!(upper(&mut img, ptr), Ok(ptr));
        assert_eq!(img.read64(ptr), Ok(0x00420041));
    }
}
