use std::sync::atomic::{AtomicU16, Ordering::Relaxed};

// RGBQUAD values. The system palette replaces both ends of the 3:3:2 cube.
pub(super) static PALETTE: [u32; 256] = {
    let first = [
        0, 0x800000, 0x008000, 0x808000, 0x000080, 0x800080, 0x008080, 0xc0c0c0, 0xc0dcc0, 0xa6caf0,
    ];
    let last = [
        0xfffbf0, 0xa0a0a4, 0x808080, 0xff0000, 0x00ff00, 0xffff00, 0x0000ff, 0xff00ff, 0x00ffff,
        0xffffff,
    ];
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let n = i as u32;
        table[i] = match i {
            0..=9 => first[i],
            246.. => last[i - 246],
            _ => ((n & 7) << 21) | ((n & 56) << 10) | (n & 192),
        };
        i += 1;
    }
    table
};

fn nearest(pixel: u32) -> u8 {
    // Wine compares the midpoint of each 5-bit channel bucket, keeping the first tie.
    let [r, g, b, _] = ((pixel & 0xf8f8f8) | 0x040404).to_le_bytes();
    // The nearest cube entry is separable unless a system color replaced it.
    let cube = usize::from(
        (r.saturating_add(16) >> 5)
            | ((g.saturating_add(16) >> 5) << 3)
            | (b.saturating_add(32) & 0xc0),
    );
    let candidates = if (10..246).contains(&cube) {
        cube..cube + 1
    } else {
        10..246
    };
    let mut best = u32::MAX;
    let mut index = 0;
    for i in (0..10).chain(candidates).chain(246..256) {
        let [blue, green, red, _] = PALETTE[i].to_le_bytes();
        let distance = u32::from(r.abs_diff(red)).pow(2)
            + u32::from(g.abs_diff(green)).pow(2)
            + u32::from(b.abs_diff(blue)).pow(2);
        if distance < best {
            best = distance;
            index = i as u8;
        }
    }
    index
}

#[inline]
pub(super) fn index(pixel: u32) -> u8 {
    // Fixed palette, so concurrent misses compute the same value. Zero means uncached.
    static CACHE: [AtomicU16; 1 << 15] = [const { AtomicU16::new(0) }; 1 << 15];
    let key = ((pixel >> 3) & 31) | ((pixel >> 6) & 0x3e0) | ((pixel >> 9) & 0x7c00);
    let cell = &CACHE[key as usize];
    let cached = cell.load(Relaxed);
    if cached != 0 {
        return cached as u8;
    }
    let index = nearest(pixel);
    cell.store(0x100 | u16::from(index), Relaxed);
    index
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::index;

    fn checksum(bytes: impl IntoIterator<Item = u8>) -> u32 {
        bytes.into_iter().fold(0x811c9dc5, |h, x| {
            (h ^ u32::from(x)).wrapping_mul(0x01000193)
        })
    }

    #[test]
    fn indexed_palette_matches_wine_rgb555_buckets() {
        // FNV-1a from Wine's table_8 and rgb_lookup_colortable, red varying fastest.
        let pixels = (0..32768).map(|i| ((i & 31) << 3) | ((i & 0x3e0) << 6) | ((i & 0x7c00) << 9));
        assert_eq!(checksum(pixels.clone().map(index)), 0x734a6faa);
        assert_eq!(checksum(pixels.map(|p| index(p | 0xff070707))), 0x734a6faa);
        assert_eq!(index(0x808080), 164);
        assert_eq!(index(0x800000), 4);
    }

    fn header(img: &mut Image, addr: u64, w: u32, h: i32) {
        for (i, value) in [40, w, h as u32, 0x80001, 0, 0, 0, 0, 256, 0]
            .into_iter()
            .enumerate()
        {
            write32(img, addr + 4 * i as u64, value).unwrap();
        }
    }

    #[test]
    fn indexed_readback_checks_palette_and_pixels_before_writing() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut g = Gdi::default();
        let mut cpu = Cpu::default();
        cpu.gpr[1] = g.display_dc().unwrap();
        cpu.gpr[2] = g.allocate().unwrap();
        cpu.gpr[4] = img.stack;
        cpu.gpr[9] = 3;
        assert!(g.bitmaps.ensure(cpu.gpr[2], 3, 3, false));
        g.bitmaps
            .get_mut(cpu.gpr[2])
            .unwrap()
            .pixels
            .copy_from_slice(&[
                0xff, 0xff00, 0xff0000, 0, 0x808080, WHITE, 0x80332211, 0x00ccbbaa, 0x80563412,
            ]);
        let info = img.stack - 2048;
        let dst = info - 64;
        let end = img.base + img.main_len as u64;
        let p = img.writable(info - 1, 1066).unwrap();
        let out = img.writable(dst - 1, 14).unwrap();
        img.mem[out..out + 14].fill(0xaa);
        img.mem[p..p + 1066].fill(0x55);
        header(&mut img, info, 3, 3);
        header(&mut img, end - 1063, 3, 3);
        let original = img.mem[p..p + 1066].to_vec();
        img.put64(img.stack + 56, 0).unwrap();
        for (addr, data, count, err) in [
            (info, 0, 3, 50),
            (info, dst, 0, 50),
            (info, info + 1063, 3, 87),
            (info, info - 11, 3, 87),
            (info, end - 11, 3, 87),
            (end - 1063, dst, 3, 87),
        ] {
            img.put64(img.stack + 40, data).unwrap();
            img.put64(img.stack + 48, addr).unwrap();
            cpu.gpr[9] = count;
            assert_eq!(g.get_dibits(&cpu, &mut img), Ok(0));
            assert_eq!(read32(&img, img.teb + 0x68), Ok(err));
            assert_eq!(img.mem[p..p + 1066], original);
            assert_eq!(img.mem[out..out + 14], [0xaa; 14]);
        }
        img.put64(img.stack + 48, info).unwrap();
        assert_eq!(g.get_dibits(&cpu, &mut img), Ok(3));
        assert_eq!(read32(&img, info + 20), Ok(12));
        assert_eq!(read32(&img, info + 32), Ok(0));
        assert_eq!(
            checksum(img.mem[p + 41..p + 1065].iter().copied()),
            0x95196173
        );
        assert_eq!([img.mem[p], img.mem[p + 1065]], [0x55; 2]);
        assert_eq!(
            img.mem[out..out + 14],
            [0xaa, 73, 245, 81, 0, 0, 164, 255, 0, 249, 250, 252, 0, 0xaa]
        );
        header(&mut img, info, 3, -3);
        cpu.gpr[8] = 1;
        img.mem[out..out + 14].fill(0xaa);
        assert_eq!(g.get_dibits(&cpu, &mut img), Ok(2));
        assert_eq!(
            img.mem[out..out + 14],
            [
                0xaa, 249, 250, 252, 0, 0, 164, 255, 0, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa
            ]
        );
    }

    #[test]
    fn draw_text_a_indexed_compatible_bitmap() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut win = Windows::default();
        let mut cpu = Cpu::default();
        cpu.gpr[4] = img.stack;
        cpu.gpr[1] = win.gdi.display_dc().unwrap();
        cpu.gpr[2] = 47;
        cpu.gpr[8] = 24;
        let map = win.api("CreateCompatibleBitmap", &cpu, &mut img).unwrap();
        assert!(!win.gdi.bitmaps.get(map).unwrap().mono);
        let dc = win.api("CreateCompatibleDC", &cpu, &mut img).unwrap();
        let old = win.gdi.select(dc, map);
        assert_ne!(old, 0);
        cpu.gpr[1] = dc;
        cpu.gpr[2] = 0xff0000;
        assert_eq!(win.api("SetTextColor", &cpu, &mut img), Ok(0));
        let rect = img.stack - 32;
        display::write_rect(&mut img, rect, [2, 1, 46, 23]).unwrap();
        cpu.gpr[9] = rect;
        img.put64(img.stack + 40, 32).unwrap();
        cpu.gpr[2] = img.base + img.main_len as u64 - 1;
        img.mem[img.main_len - 1] = b'X';
        for n in [2, u64::MAX] {
            cpu.gpr[8] = n;
            assert_eq!(win.api("DrawTextA", &cpu, &mut img), Ok(0));
            assert_eq!(read32(&img, img.teb + 0x68), Ok(87));
        }
        cpu.gpr[2] = img.stack - 64;
        write32(&mut img, cpu.gpr[2], 0x58008048).unwrap(); // H, euro, NUL, X
        assert!(win.api("DrawTextA", &cpu, &mut img).unwrap() > 0);
        assert_eq!(win.gdi.select(dc, old), map);
        let info = img.stack - 2048;
        let dst = img.stack - 4096;
        header(&mut img, info, 47, -24);
        cpu.gpr[2] = map;
        cpu.gpr[8] = 0;
        cpu.gpr[9] = 24;
        img.put64(img.stack + 40, dst).unwrap();
        img.put64(img.stack + 48, info).unwrap();
        img.put64(img.stack + 56, 0).unwrap();
        assert_eq!(win.api("GetDIBits", &cpu, &mut img), Ok(24));
        let p = img.offset(dst, 48 * 24).unwrap();
        let mask = &img.mem[p..p + 48 * 24];
        assert!(mask.contains(&252));
        assert!(mask.contains(&255));
        assert!(mask.iter().any(|&i| !matches!(i, 0 | 252 | 255)));
        for row in mask.as_chunks::<48>().0 {
            assert_eq!(&row[..2], &[0, 0]);
            assert_eq!(&row[46..], &[0, 0]);
        }
    }
}
