use super::*;

fn word(b: &[u8], p: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(p..p + 2)?.try_into().ok()?) as usize)
}

fn dword(b: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(p..p + 4)?.try_into().ok()?) as usize)
}

fn color(bgr: &[u8]) -> u32 {
    u32::from_le_bytes([bgr[2], bgr[1], bgr[0], 0])
}

impl Bitmap {
    pub(super) fn fill(&mut self, [left, top, right, bottom]: [i32; 4], color: u32) {
        let x = left.max(0);
        let end = right.min(self.w as i32);
        if x >= end {
            return;
        }
        for y in top.max(0)..bottom.min(self.h as i32) {
            let base = y as usize * self.w;
            self.pixels[base + x as usize..base + end as usize].fill(color);
        }
    }

    pub(super) fn decode(data: &[u8], requested: [i32; 2], available: usize) -> Option<Self> {
        let header = dword(data, 0)?;
        let width = dword(data, 4)?;
        let height = dword(data, 8)? as i32;
        let rows = height.unsigned_abs() as usize;
        let bits = word(data, 14)?;
        if !matches!(header, 40 | 108 | 124)
            || word(data, 12)? != 1
            || dword(data, 16)? != 0
            || !matches!(bits, 1 | 4 | 8 | 24 | 32)
            || !valid(width, rows, MAX_PIXELS)
        {
            return None;
        }
        let used = dword(data, 32)?;
        let colors = if bits <= 8 && used == 0 {
            1 << bits
        } else {
            used
        };
        if colors > 256 {
            return None;
        }
        let mut palette = [0; 256];
        for (out, p) in palette.iter_mut().zip(
            data.get(header..header + colors * 4)?
                .as_chunks::<4>()
                .0
                .iter(),
        ) {
            *out = color(p);
        }
        let pitch = (width * bits).div_ceil(32) * 4;
        let offset = header + colors * 4;
        let bytes = data.get(offset..offset + pitch * rows)?;
        let [w, h] = requested;
        let w = if w == 0 { width } else { w as usize };
        let h = if h == 0 { rows } else { h as usize };
        if !valid(w, h, available) {
            return None;
        }
        let mut pixels = Vec::with_capacity(w * h);
        for y in 0..h {
            let line = y * rows / h;
            let start = if height < 0 { line } else { rows - 1 - line } * pitch;
            let row = &bytes[start..start + pitch];
            if w == width && bits >= 24 {
                if bits == 24 {
                    pixels.extend(row[..width * 3].as_chunks::<3>().0.iter().map(|p| color(p)));
                } else {
                    pixels.extend(row[..width * 4].as_chunks::<4>().0.iter().map(|p| color(p)));
                }
                continue;
            }
            for x in 0..w {
                let sx = x * width / w;
                let value = if bits >= 24 {
                    color(&row[sx * (bits / 8)..])
                } else {
                    let shift = 8 - bits - (sx * bits) % 8;
                    let index = (row[sx * bits / 8] as usize >> shift) & ((1 << bits) - 1);
                    *palette[..colors].get(index)?
                };
                pixels.push(value);
            }
        }
        Some(Self {
            w,
            h,
            mono: false,
            pixels,
        })
    }
}

#[derive(Default)]
pub(super) struct Surfaces {
    maps: std::collections::HashMap<u64, Bitmap>,
    total: usize,
}

pub(super) struct Bitmap {
    pub w: usize,
    pub h: usize,
    pub mono: bool,
    pub pixels: Vec<u32>,
}

const MAX_PIXELS: usize = 32 << 20;
pub(super) fn valid(w: usize, h: usize, available: usize) -> bool {
    (1..=16384).contains(&w) && (1..=16384).contains(&h) && w * h <= available
}

impl Surfaces {
    pub fn available(&self) -> usize {
        MAX_PIXELS - self.total
    }
    pub fn get(&self, key: u64) -> Option<&Bitmap> {
        self.maps.get(&key)
    }
    pub fn get_mut(&mut self, key: u64) -> Option<&mut Bitmap> {
        self.maps.get_mut(&key)
    }
    pub fn pair(&mut self, dest: u64, source: u64) -> Option<(&mut Bitmap, &Bitmap)> {
        let [dst, src] = self.maps.get_disjoint_mut([&dest, &source]);
        Some((dst?, src?))
    }
    pub fn remove(&mut self, key: u64) -> bool {
        if let Some(old) = self.maps.remove(&key) {
            self.total -= old.pixels.len();
            true
        } else {
            false
        }
    }
    pub fn insert(&mut self, key: u64, map: Bitmap) {
        self.remove(key);
        self.total += map.pixels.len();
        self.maps.insert(key, map);
    }
    pub fn ensure(&mut self, key: u64, w: usize, h: usize, mono: bool) -> bool {
        let old = self.maps.get(&key);
        if old.is_some_and(|p| (p.w, p.h, p.mono) == (w, h, mono)) {
            return true;
        }
        if !valid(w, h, self.available() + old.map_or(0, |p| p.pixels.len())) {
            return false;
        }
        self.insert(
            key,
            Bitmap {
                w,
                h,
                mono,
                pixels: vec![0; w * h],
            },
        );
        true
    }

    pub fn blit(&mut self, dest: Dc, source: Dc, [dx, dy, sx, sy, w, h]: [i32; 6]) -> bool {
        let Some(dst) = self.get(dest.key()) else {
            return false;
        };
        let Some(src) = self.get(source.key()) else {
            return false;
        };
        if w <= 0 || h <= 0 {
            return false;
        }
        let x0 = dx.saturating_neg().max(0);
        let y0 = dy.saturating_neg().max(0);
        let x1 = w.min((dst.w as i32).saturating_sub(dx));
        let y1 = h.min((dst.h as i32).saturating_sub(dy));
        if x1 <= x0 || y1 <= y0 {
            return true;
        }
        if sx.saturating_add(x0) < 0
            || sy.saturating_add(y0) < 0
            || sx.saturating_add(x1) > src.w as i32
            || sy.saturating_add(y1) > src.h as i32
        {
            return false;
        }
        let len = (x1 - x0) as usize;
        let size = (y1 - y0) as usize;
        let di = (dy + y0) as usize * dst.w + (dx + x0) as usize;
        let si = (sy + y0) as usize * src.w + (sx + x0) as usize;
        if dest.key() == source.key() {
            let map = self.get_mut(dest.key()).unwrap();
            for row in 0..size {
                let off = if di > si { size - 1 - row } else { row } * map.w;
                map.pixels.copy_within(si + off..si + off + len, di + off);
            }
        } else {
            let [Some(dst), Some(src)] = self.maps.get_disjoint_mut([&dest.key(), &source.key()])
            else {
                return false;
            };
            if dst.mono == src.mono && dst.w == len && src.w == len {
                dst.pixels[di..di + len * size].copy_from_slice(&src.pixels[si..si + len * size]);
                return true;
            }
            for row in 0..size {
                let a = di + row * dst.w;
                let b = si + row * src.w;
                let out = &mut dst.pixels[a..a + len];
                let input = &src.pixels[b..b + len];
                if src.mono == dst.mono {
                    out.copy_from_slice(input);
                } else {
                    for (to, &from) in out.iter_mut().zip(input) {
                        *to = if dst.mono {
                            if from & WHITE == source.background {
                                WHITE
                            } else {
                                0
                            }
                        } else if from == 0 {
                            dest.foreground
                        } else {
                            dest.background
                        };
                    }
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dib(width: i32, height: i32, bits: u16, colors: u32, data: &[u8]) -> Vec<u8> {
        let mut out = vec![0; 40];
        out[..4].copy_from_slice(&40u32.to_le_bytes());
        out[4..8].copy_from_slice(&width.to_le_bytes());
        out[8..12].copy_from_slice(&height.to_le_bytes());
        out[12] = 1;
        out[14..16].copy_from_slice(&bits.to_le_bytes());
        out[32..36].copy_from_slice(&colors.to_le_bytes());
        out.extend_from_slice(data);
        out
    }

    #[test]
    fn dib_rows_ignore_padding_and_trailer() {
        let bytes = dib(1, 2, 24, 0, &[1, 2, 3, 255, 4, 5, 6, 254, 255, 255]);
        let image = Bitmap::decode(&bytes, [0, 0], 2).unwrap();
        assert_eq!(image.pixels, [0x40506, 0x10203]);
        let bytes = dib(1, -2, 32, 0, &[1, 2, 3, 255, 4, 5, 6, 254]);
        assert_eq!(
            Bitmap::decode(&bytes, [2, 2], 4).unwrap().pixels,
            [0x10203, 0x10203, 0x40506, 0x40506]
        );
        assert!(Bitmap::decode(&bytes, [0, 0], 1).is_none());
        for n in 0..bytes.len() {
            assert!(Bitmap::decode(&bytes[..n], [0, 0], 2).is_none());
        }
    }

    #[test]
    fn indexed_dib_rejects_invalid_palette_and_dimensions() {
        for (bits, packed) in [(1, 0x80), (4, 0x10), (8, 1)] {
            let buf = dib(2, 1, bits, 2, &[1, 2, 3, 0, 4, 5, 6, 0, packed, 0, 0, 0]);
            assert_eq!(
                Bitmap::decode(&buf, [0, 0], 2).unwrap().pixels,
                [0x40506, 0x10203]
            );
        }
        assert!(
            Bitmap::decode(&dib(1, 1, 4, 1, &[0, 0, 0, 0, 0x10, 0, 0, 0]), [0, 0], 4).is_none()
        );
        assert!(Bitmap::decode(&dib(1, i32::MIN, 32, 0, &[0; 4]), [0, 0], MAX_PIXELS).is_none());
    }

    #[test]
    fn overlap_clipping_mono_and_quota() {
        let mut maps = Surfaces::default();
        assert!(maps.ensure(1, 3, 3, false));
        assert!(maps.ensure(2, 3, 3, true));
        assert_eq!(maps.available(), MAX_PIXELS - 18);
        let dest = Dc {
            foreground: 9,
            background: 2,
            ..Dc::new(Target::Memory(1))
        };
        let other = Dc {
            target: Target::Memory(2),
            ..dest
        };
        maps.get_mut(1)
            .unwrap()
            .pixels
            .copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8, 9]);
        assert!(maps.blit(dest, dest, [0, 1, 0, 0, 3, 2]));
        assert_eq!(maps.get(1).unwrap().pixels, [1, 2, 3, 1, 2, 3, 4, 5, 6]);
        assert!(maps.blit(other, dest, [0, 0, 0, 0, 3, 1]));
        assert_eq!(maps.get(2).unwrap().pixels[..3], [0, WHITE, 0]);
        assert!(maps.blit(dest, other, [-1, 0, 0, 0, 3, 1]));
        assert_eq!(maps.get(1).unwrap().pixels[..3], [2, 9, 3]);
        assert!(!maps.blit(dest, other, [0, 0, i32::MAX, 0, 3, 1]));
        assert!(maps.remove(1) && maps.remove(2));
        assert_eq!(maps.available(), MAX_PIXELS);
    }
}
