use super::*;

mod indexed;

const RGB: u32 = 0;
const BITFIELDS: u32 = 3;
const HEADER: usize = 40;

fn swap_rb(pixel: u32) -> u32 {
    let [r, g, b, x] = pixel.to_le_bytes();
    u32::from_le_bytes([b, g, r, x])
}

impl Bitmap {
    fn read_ddb(&mut self, bytes: &[u8], pitch: usize) {
        for (row, src) in self
            .pixels
            .chunks_exact_mut(self.w)
            .zip(bytes.chunks_exact(pitch))
        {
            if self.mono {
                for (x, out) in row.iter_mut().enumerate() {
                    *out = if src[x / 8] & (0x80 >> (x % 8)) == 0 {
                        0
                    } else {
                        WHITE
                    };
                }
            } else {
                for (out, &pixel) in row.iter_mut().zip(src.as_chunks::<4>().0) {
                    *out = swap_rb(u32::from_le_bytes(pixel));
                }
            }
        }
    }

    fn write_dib(&self, bytes: &mut [u8], bits: usize, start: usize, top_down: bool) {
        let pitch = (self.w * bits).div_ceil(32) * 4;
        // StartScan counts from the bottom even when the requested block is top-down.
        let bottom = self.h - start;
        let top = bottom - bytes.len() / pitch;
        for (i, row) in bytes.chunks_exact_mut(pitch).enumerate() {
            let y = if top_down { top + i } else { bottom - 1 - i };
            let src = &self.pixels[y * self.w..(y + 1) * self.w];
            match bits {
                1 => {
                    row.fill(0);
                    for (x, &pixel) in src.iter().enumerate() {
                        if pixel != 0 {
                            row[x / 8] |= 0x80 >> (x % 8);
                        }
                    }
                }
                8 => {
                    row[self.w..].fill(0);
                    for (dst, &pixel) in row.iter_mut().zip(src) {
                        *dst = indexed::index(pixel);
                    }
                }
                24 => {
                    row[self.w * 3..].fill(0);
                    for (dst, &pixel) in row.as_chunks_mut::<3>().0.iter_mut().zip(src) {
                        dst.copy_from_slice(&swap_rb(pixel).to_le_bytes()[..3]);
                    }
                }
                32 => {
                    for (dst, &pixel) in row.as_chunks_mut::<4>().0.iter_mut().zip(src) {
                        *dst = swap_rb(pixel).to_le_bytes();
                    }
                }
                _ => unreachable!(),
            }
        }
    }
}

impl Gdi {
    pub(super) fn create_bitmap(
        &mut self,
        cpu: &Cpu,
        img: &mut Image,
        indirect: bool,
    ) -> Result<u64> {
        let a = cpu.gpr[1];
        let (width, height, planes, depth, ptr) = if indirect {
            if img.offset(a, 32).is_err() || read32(img, a)? != 0 {
                return bad(img, 87);
            }
            let layout = read32(img, a + 16)?;
            (
                read32(img, a + 4)?,
                read32(img, a + 8)?,
                layout & 0xffff,
                layout >> 16,
                img.read64(a + 24)?,
            )
        } else {
            (
                a as u32,
                cpu.gpr[2] as u32,
                cpu.gpr[8] as u32,
                cpu.gpr[9] as u32,
                stack(img, cpu, 5)?,
            )
        };
        let (w, h, bits, ptr) = if width == 0 || height == 0 {
            (1, 1, 1, 0)
        } else {
            let w = (width as i32).unsigned_abs() as usize;
            let h = (height as i32).unsigned_abs() as usize;
            if planes != 1
                || !matches!(depth, 1 | 32)
                || !bitmap::valid(w, h, self.bitmaps.available())
            {
                return bad(img, 87);
            }
            (w, h, depth as usize, ptr)
        };
        let pitch = (w * bits).div_ceil(16) * 2;
        let src = if ptr != 0 {
            let Ok(p) = img.offset(ptr, pitch * h) else {
                return bad(img, 87);
            };
            Some(&img.mem[p..p + pitch * h])
        } else {
            None
        };
        let Some(id) = self.allocate() else {
            return bad(img, 8);
        };
        if !self.bitmaps.ensure(id, w, h, bits == 1) {
            return bad(img, 8);
        }
        if let Some(data) = src {
            self.bitmaps.get_mut(id).unwrap().read_ddb(data, pitch);
        }
        self.objects += 1;
        Ok(id)
    }

    pub(super) fn get_dibits(&self, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let id = cpu.gpr[2];
        if !self.has_dc(cpu.gpr[1]) || !(OBJECT..STOCK).contains(&id) {
            return bad(img, 6);
        }
        let Some(map) = self.bitmaps.get(id) else {
            return bad(img, 6);
        };
        let start = cpu.gpr[8] as u32 as usize;
        let count = cpu.gpr[9] as u32 as usize;
        let dst = stack(img, cpu, 5)?;
        let info = stack(img, cpu, 6)?;
        let Ok(p) = img.writable(info, HEADER) else {
            return bad(img, 87);
        };
        if stack(img, cpu, 7)? as u32 != 0 || read32(img, info)? != HEADER as u32 {
            return bad(img, 87);
        }
        let bits = (read32(img, info + 12)? >> 16) as usize;
        let lines = count.min(map.h.saturating_sub(start));
        if bits == 0 && (dst == 0 || count == 0) {
            let (depth, compression) = if map.mono { (1, RGB) } else { (32, BITFIELDS) };
            let size = (map.w * depth).div_ceil(32) * 4 * map.h;
            let words = [
                HEADER as u32,
                map.w as u32,
                map.h as u32,
                1 | ((depth as u32) << 16),
                compression,
                size as u32,
                0,
                0,
                0,
                0,
            ];
            for (field, value) in img.mem[p..p + HEADER]
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(words)
            {
                *field = value.to_le_bytes();
            }
            return Ok(map.h as u64);
        }
        let height = read32(img, info + 8)? as i32;
        let compression = read32(img, info + 16)?;
        if read32(img, info + 4)? as usize != map.w
            || height.unsigned_abs() as usize != map.h
            || read32(img, info + 12)? as u16 != 1
        {
            return bad(img, 87);
        }
        let copy = dst != 0 && count != 0;
        let colors: &[u32] = match (compression, bits) {
            (RGB, 1) if map.mono => &[0, WHITE],
            (RGB, 8) if copy => &indexed::PALETTE,
            (RGB, 24 | 32) => &[],
            (BITFIELDS, 32) if !map.mono => &[0xff0000, 0xff00, 0xff],
            _ => return bad(img, 50),
        };
        let header_size = HEADER + 4 * colors.len();
        let Ok(p) = img.writable(info, header_size) else {
            return bad(img, 87);
        };
        let pitch = (map.w * bits).div_ceil(32) * 4;
        if copy {
            if lines == 0 {
                return bad(img, 87);
            }
            let Ok(out) = img.writable(dst, pitch * lines) else {
                return bad(img, 87);
            };
            if out < p + header_size && out + pitch * lines > p {
                return bad(img, 87);
            }
            map.write_dib(
                &mut img.mem[out..out + pitch * lines],
                bits,
                start,
                height < 0,
            );
        }
        img.mem[p + 20..p + 24].copy_from_slice(&((pitch * map.h) as u32).to_le_bytes());
        img.mem[p + 32..p + 36].fill(0);
        for (field, value) in img.mem[p + HEADER..p + header_size]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(colors)
        {
            *field = value.to_le_bytes();
        }
        Ok(if copy { lines as u64 } else { 1 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monochrome_pitch_and_bit_order() {
        for w in 1usize..=65 {
            let input_pitch = w.div_ceil(16) * 2;
            let output_pitch = w.div_ceil(32) * 4;
            let mut image = Bitmap {
                w,
                h: 3,
                mono: true,
                pixels: vec![0; w * 3],
            };
            let mut input = vec![0; 3 * input_pitch];
            for y in 0..3 {
                for x in 0..w {
                    if (x + y) % 3 == 1 {
                        input[y * input_pitch + x / 8] |= 128 >> (x % 8);
                    }
                }
            }
            image.read_ddb(&input, input_pitch);
            let mut output = vec![0xab; 3 * output_pitch];
            image.write_dib(&mut output, 1, 0, false);
            for y in 0..3 {
                let line = &output[y * output_pitch..(y + 1) * output_pitch];
                for x in 0..output_pitch * 8 {
                    let bit = (line[x / 8] >> (7 - x % 8)) & 1;
                    assert_eq!(bit != 0, x < w && (x + 2 - y) % 3 == 1);
                }
            }
        }
    }

    #[test]
    fn partial_dib_order_and_padding() {
        for w in 1usize..=8 {
            let pixels: Vec<u32> = (0..w * 5).map(|i| 0xfe_20_10_00 + i as u32).collect();
            let map = Bitmap {
                w,
                h: 5,
                mono: false,
                pixels,
            };
            for bits in [24, 32] {
                let pitch = (bits * w).div_ceil(32) * 4;
                for first in 0..5 {
                    for count in 1..=5 - first {
                        for top_down in [false, true] {
                            let mut data = vec![0xff; pitch * count];
                            map.write_dib(&mut data, bits, first, top_down);
                            for (i, row) in data.chunks_exact(pitch).enumerate() {
                                let scan = if top_down { count - 1 - i } else { i };
                                let y = 4 - first - scan;
                                let mut expected = Vec::new();
                                for x in 0..w {
                                    expected.extend([0x20, 0x10, (y * w + x) as u8]);
                                    if bits == 32 {
                                        expected.push(0xfe);
                                    }
                                }
                                expected.resize(pitch, 0);
                                assert_eq!(row, expected);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn brush_selection_lifetime_and_quota() {
        let mut g = Gdi::default();
        let a = g.display_dc().unwrap();
        let b = g.window_dc(0).unwrap();
        let brush = g.allocate().unwrap();
        g.brushes.insert(brush, 0xabcdef);
        g.objects += 1;
        assert_eq!(g.select(a, brush), STOCK);
        assert_eq!(g.select(b, brush), STOCK);
        assert_eq!(g.select(a, DC_BRUSH), brush);
        assert!(!g.delete(brush));
        assert!(g.release(0, b));
        assert!(g.delete(brush));
        assert_eq!(g.objects, 0);
        assert_eq!(g.select(a, brush), 0);
        g.objects = 4096;
        assert_eq!(g.allocate(), None);
    }
}
