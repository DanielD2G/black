use super::*;

fn raw(img: &Image, ptr: u64) -> Result<(usize, &[[u8; 2]])> {
    let p = img.offset(ptr, 2)?;
    let end = if p < img.main_len {
        img.main_len
    } else {
        let w = img
            .windows
            .iter()
            .find(|w| w.protection != 1 && ptr.wrapping_sub(w.start) < w.size.saturating_sub(1))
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
    let fold = op != "wcsncmp";
    if fold && (a == 0 || b == 0) {
        convert::errno(img, 22)?;
        return Ok(i32::MAX as u64);
    }
    let count = if op == "_wcsicmp" { usize::MAX } else { count };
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
                return Ok(difference as u32 as u64);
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

pub(crate) fn preserves_code(img: &Image, cpu: &Cpu, op: &str) -> bool {
    let [a, b, n] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
    let data = |ptr, size| !img.touches_code(ptr, size, cpu.watch_end);
    match op {
        "wcsncmp" => true,
        "_wcsicmp" | "_wcsnicmp" => a != 0 && b != 0 || data(img.teb + 0x6050, 4),
        "wcsncpy" => data(a, n.saturating_mul(2)),
        "_wcsupr" if a == 0 => data(img.teb + 0x6050, 4),
        "_wcsupr" => {
            data(a, u64::MAX) || span(img, a, usize::MAX).is_ok_and(|(_, n)| data(a, n as u64))
        }
        _ => false,
    }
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

    #[test]
    fn wide_writes_track_code_ranges_in_bytes() {
        let mut v = crate::tests::vm(&[0x61, 0, 0, 0]);
        v.cpu.gpr[1] = v.image.entry - 2;
        v.cpu.gpr[8] = 1;
        assert!(preserves_code(&v.image, &v.cpu, "wcsncpy"));
        v.cpu.gpr[8] = 2;
        assert!(!preserves_code(&v.image, &v.cpu, "wcsncpy"));
        v.cpu.gpr[1] = v.image.entry;
        assert!(preserves_code(&v.image, &v.cpu, "wcsncmp"));
        assert!(!preserves_code(&v.image, &v.cpu, "_wcsupr"));
        v.cpu.gpr[1] = v.image.stack - 32;
        assert!(preserves_code(&v.image, &v.cpu, "_wcsupr"));
        assert!(preserves_code(&v.image, &v.cpu, "wcsncpy"));
    }
}
