use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum StretchMode {
    BlackOnWhite = 1,
    WhiteOnBlack = 2,
    ColorOnColor = 3,
    Halftone = 4,
}

const COPY: u32 = 0xcc0020;
const AND: u32 = 0x8800c6;
const OR: u32 = 0xee0086;
const XOR: u32 = 0x660046;

impl Windows {
    pub(super) fn stretch_blt(&mut self, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let Some(dst) = self.surface_dc(cpu.gpr[1]) else {
            return bad(img, 6);
        };
        let [x, y, w, h] = [
            cpu.gpr[2] as i32,
            cpu.gpr[8] as i32,
            cpu.gpr[9] as i32,
            stack(img, cpu, 5)? as i32,
        ];
        let rop = stack(img, cpu, 11)? as u32 & 0x3fff_ffff;
        match rop {
            0x42 | 0xff0062 | 0xf00021 => {
                let (left, right) = bounds(x, w);
                let (top, bottom) = bounds(y, h);
                let rect = [left, top, right, bottom].map(|v| v.clamp(0, i32::MAX as i64) as i32);
                if rop == 0xf00021 {
                    return self.gdi.paint(dst, rect, dst.brush, img);
                }
                let map = self.gdi.bitmaps.get_mut(dst.key()).unwrap();
                let color = if rop == 0x42 {
                    0
                } else if map.mono {
                    WHITE
                } else {
                    u32::MAX
                };
                map.fill(rect, color);
                return Ok(1);
            }
            COPY | AND | OR | XOR => (),
            _ => return bad(img, 50),
        }
        let Some(src) = self.surface_dc(stack(img, cpu, 6)?) else {
            return bad(img, 6);
        };
        let input = [
            stack(img, cpu, 7)? as i32,
            stack(img, cpu, 8)? as i32,
            stack(img, cpu, 9)? as i32,
            stack(img, cpu, 10)? as i32,
        ];
        match self.gdi.bitmaps.stretch(dst, src, [x, y, w, h], input, rop) {
            Ok(()) => Ok(1),
            Err(code) => bad(img, code),
        }
    }
}

// A negative extent includes the origin and excludes origin + extent.
fn bounds(origin: i32, extent: i32) -> (i64, i64) {
    let start = origin as i64;
    let end = start + extent as i64;
    if extent < 0 {
        (end + 1, start + 1)
    } else {
        (start, end)
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Sample {
    lo: usize,
    hi: usize,
    fraction: f32,
}

struct Axis {
    offset: usize,
    samples: Vec<Sample>,
}

fn axis(
    [d, dl]: [i32; 2],
    [s, sl]: [i32; 2],
    [dst, src]: [usize; 2],
    mode: StretchMode,
    horizontal: bool,
) -> Axis {
    let (left, right) = bounds(d, dl);
    let (first, end) = bounds(s, sl);
    let dw = right - left;
    let sw = end - first;
    let mut axis = Axis {
        offset: 0,
        samples: Vec::new(),
    };
    if sw == 0 || dw == 0 || first >= src as i64 || end <= 0 {
        return axis;
    }
    let reverse = (sl < 0) != (dl < 0);
    // Mirroring reverses the visible source pixels, not the side clipped off the device.
    let shift = if reverse && (first < 0 || end > src as i64) {
        let origin = s as i64 + i64::from(sl < 0);
        let project = |p: i64| (p - origin) * dl as i64 / sl as i64;
        dl as i64 - project(first.max(0)) - project(end.min(src as i64))
    } else {
        0
    };
    let visible = left.max(left + shift).max(0)..right.min(right + shift).min(dst as i64);
    axis.samples.reserve(visible.clone().count());
    for out in visible {
        let (mut lo, mut hi, mut fraction) = if mode == StretchMode::Halftone {
            let pos = (out - left - shift) * sw;
            let (whole, rem) = (pos / dw, pos % dw);
            let frac = rem as f32 / dw as f32;
            let p = if reverse {
                end - 1 - whole
            } else {
                first + whole
            };
            if !(0..src as i64).contains(&p) {
                continue;
            }
            if reverse {
                ((p - 1).max(first), p, 1.0 - frac)
            } else {
                (p, (p + 1).min(end - 1), frac)
            }
        } else {
            let i = (out - d as i64 - shift).abs();
            // Pixel centres on an exact boundary belong to the earlier scan.
            let (a, b) = if sw <= dw {
                let pixel = ((2 * i + 1) * sw - 1) / (2 * dw);
                (pixel, pixel)
            } else {
                let edge = |n: i64| (n * sw + dw / 2) / dw;
                (edge(i), edge(i + 1) - 1)
            };
            if sl > 0 {
                (first + a, first + b, 0.0)
            } else {
                (end - 1 - b, end - 1 - a, 0.0)
            }
        };
        lo = lo.max(0);
        hi = hi.min(src as i64 - 1);
        if lo > hi {
            continue;
        }
        if mode == StretchMode::ColorOnColor {
            // Wine overwrites columns while shrinking but keeps the first scanline.
            if horizontal == (sl > 0) {
                lo = hi;
            } else {
                hi = lo;
            }
        }
        if lo == hi {
            fraction = 0.0;
        }
        if axis.samples.is_empty() {
            axis.offset = out as usize;
        }
        axis.samples.push(Sample {
            lo: lo as usize,
            hi: hi as usize,
            fraction,
        });
    }
    axis
}

fn blend(a: u32, b: u32, f: f32) -> u32 {
    let channel = |shift: u32| {
        let x = ((a >> shift) & 255) as f32;
        let y = ((b >> shift) & 255) as f32;
        ((x + (y - x) * f + 0.5) as u32) << shift
    };
    channel(0) | channel(8) | channel(16)
}

struct Stretch {
    x: Axis,
    y: Axis,
    dst: Dc,
    src: Dc,
    mono: bool,
    rop: u32,
}

impl Stretch {
    fn sample(&self, input: &Bitmap, x: Sample, y: Sample) -> u32 {
        let pixel = |i: usize, j: usize| {
            let color = input.pixels[j * input.w + i];
            if self.mono == input.mono {
                color
            } else if self.mono {
                if color & WHITE == self.src.background {
                    WHITE
                } else {
                    0
                }
            } else if color == 0 {
                self.dst.foreground
            } else {
                self.dst.background
            }
        };
        if self.dst.stretch == StretchMode::Halftone {
            let line = |j| blend(pixel(x.lo, j), pixel(x.hi, j), x.fraction);
            let value = blend(line(y.lo), line(y.hi), y.fraction);
            return if self.mono {
                if value & 255 >= 128 { WHITE } else { 0 }
            } else {
                value
            };
        }
        if x.lo == x.hi && y.lo == y.hi {
            return pixel(x.lo, y.lo);
        }
        let and = self.dst.stretch == StretchMode::BlackOnWhite;
        let mut value = if and { u32::MAX } else { 0 };
        for j in y.lo..=y.hi {
            for i in x.lo..=x.hi {
                if and {
                    value &= pixel(i, j);
                } else {
                    value |= pixel(i, j);
                }
            }
        }
        value
    }

    fn rows(&self, input: &Bitmap, mut emit: impl FnMut(usize, &[u32])) {
        let mut line = vec![0; self.x.samples.len()];
        let mut last = None;
        for (j, &y) in self.y.samples.iter().enumerate() {
            if last != Some(y) {
                let mut previous = None;
                let mut value = 0;
                for (out, &x) in line.iter_mut().zip(&self.x.samples) {
                    if previous != Some(x) {
                        value = self.sample(input, x, y);
                        previous = Some(x);
                    }
                    *out = value;
                }
                last = Some(y);
            }
            emit(j, &line);
        }
    }

    fn write(&self, output: &mut Bitmap, row: usize, line: &[u32]) {
        let start = (self.y.offset + row) * output.w + self.x.offset;
        let dest = &mut output.pixels[start..start + line.len()];
        if self.rop == COPY {
            dest.copy_from_slice(line);
        } else {
            for (to, &from) in dest.iter_mut().zip(line) {
                *to = match self.rop {
                    AND => *to & from,
                    OR => *to | from,
                    XOR => *to ^ from,
                    _ => unreachable!(),
                };
            }
        }
    }
}

impl Surfaces {
    fn stretch(
        &mut self,
        mut dst: Dc,
        src: Dc,
        [dx, dy, dw, dh]: [i32; 4],
        [sx, sy, sw, sh]: [i32; 4],
        rop: u32,
    ) -> std::result::Result<(), u32> {
        let input = self.get(src.key()).ok_or(6u32)?;
        let output = self.get(dst.key()).ok_or(6u32)?;
        // GDI omits the last positive source scan when reducing an axis to one pixel.
        let sw = if dw == 1 && sw > 1 { sw - 1 } else { sw };
        let sh = if dh == 1 && sh > 1 { sh - 1 } else { sh };
        if (dw, dh) == (sw, sh) {
            if rop == COPY
                && dw > 0
                && dh > 0
                && sx >= 0
                && sy >= 0
                && sx as i64 + sw as i64 <= input.w as i64
                && sy as i64 + sh as i64 <= input.h as i64
            {
                return self
                    .blit(dst, src, [dx, dy, sx, sy, dw, dh])
                    .then_some(())
                    .ok_or(87);
            }
            dst.stretch = StretchMode::ColorOnColor;
        }
        let job = Stretch {
            x: axis([dx, dw], [sx, sw], [output.w, input.w], dst.stretch, true),
            y: axis([dy, dh], [sy, sh], [output.h, input.h], dst.stretch, false),
            dst,
            src,
            mono: output.mono,
            rop,
        };
        let width = job.x.samples.len();
        if width == 0 || job.y.samples.is_empty() {
            return Ok(());
        }
        if dst.key() == src.key() {
            let mut snapshot = Vec::new();
            snapshot
                .try_reserve_exact(width * job.y.samples.len())
                .map_err(|_| 8u32)?;
            job.rows(input, |_, line| snapshot.extend_from_slice(line));
            let output = self.get_mut(dst.key()).unwrap();
            for (j, line) in snapshot.chunks_exact(width).enumerate() {
                job.write(output, j, line);
            }
        } else {
            let (output, input) = self.pair(dst.key(), src.key()).ok_or(6u32)?;
            job.rows(input, |j, line| job.write(output, j, line));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use StretchMode::*;

    fn surface(maps: &mut Surfaces, id: u64, w: usize, pixels: &[u32], mode: StretchMode) -> Dc {
        assert!(maps.ensure(id, w, pixels.len() / w, false));
        maps.get_mut(id).unwrap().pixels.copy_from_slice(pixels);
        Dc {
            stretch: mode,
            ..Dc::new(Target::Memory(id))
        }
    }

    #[test]
    fn clipping_keeps_the_original_sampling_phase() {
        let mut maps = Surfaces::default();
        let src = surface(&mut maps, 1, 3, &[1, 2, 3, 4, 5, 6], BlackOnWhite);
        let dst = surface(&mut maps, 2, 6, &[99; 12], ColorOnColor);
        maps.stretch(dst, src, [-1, -1, 8, 4], [-1, 0, 4, 2], COPY)
            .unwrap();
        assert_eq!(
            maps.get(2).unwrap().pixels,
            [99, 1, 1, 2, 2, 3, 99, 4, 4, 5, 5, 6]
        );
        maps.stretch(dst, src, [0, 0, 5, 2], [2, 1, -3, -2], COPY)
            .unwrap();
        assert_eq!(
            maps.get(2).unwrap().pixels,
            [6, 6, 5, 4, 4, 3, 3, 3, 2, 1, 1, 6]
        );
    }

    #[test]
    fn mirror_clips_on_the_original_side_and_single_pixel_omits_the_last_scan() {
        let mut maps = Surfaces::default();
        let src = surface(&mut maps, 1, 4, &[15, 7, 3, 1], ColorOnColor);
        let dst = surface(&mut maps, 2, 6, &[99; 6], BlackOnWhite);
        maps.stretch(dst, src, [0, 0, 6, 1], [2, 0, -6, 1], COPY)
            .unwrap();
        assert_eq!(maps.get(2).unwrap().pixels, [99, 99, 99, 3, 7, 15]);
        for (x, width) in [(0, 2), (1, 3), (2, 4)] {
            maps.stretch(dst, src, [x, 0, 1, 1], [0, 0, width, 1], COPY)
                .unwrap();
        }
        assert_eq!(maps.get(2).unwrap().pixels, [15, 7, 3, 3, 7, 15]);
    }

    #[test]
    fn reduction_and_interpolation_use_destination_mode() {
        let mut maps = Surfaces::default();
        let src = surface(
            &mut maps,
            1,
            2,
            &[0xff0000, 0x00ff00, 0x0000ff, 0xffffff],
            Halftone,
        );
        let mut dst = surface(&mut maps, 2, 4, &[0; 16], BlackOnWhite);
        for (mode, expected) in [
            (WhiteOnBlack, WHITE),
            (BlackOnWhite, 0),
            (ColorOnColor, 0x0000ff),
        ] {
            dst.stretch = mode;
            maps.stretch(dst, src, [0, 0, 1, 1], [1, 1, -2, -2], COPY)
                .unwrap();
            assert_eq!(maps.get(2).unwrap().pixels[0], expected);
        }
        dst.stretch = Halftone;
        maps.stretch(dst, src, [0, 0, 4, 4], [0, 0, 2, 2], COPY)
            .unwrap();
        let pixels = &maps.get(2).unwrap().pixels;
        assert_eq!(&pixels[..4], &[0xff0000, 0x808000, 0x00ff00, 0x00ff00]);
        assert_eq!(
            [pixels[4], pixels[5], pixels[15]],
            [0x800080, 0x808080, WHITE]
        );
    }

    #[test]
    fn scaled_overlap_reads_the_original_source() {
        let mut maps = Surfaces::default();
        let dc = surface(
            &mut maps,
            1,
            4,
            &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12],
            ColorOnColor,
        );
        maps.stretch(dc, dc, [0, 0, 4, 3], [0, 0, 2, 2], COPY)
            .unwrap();
        assert_eq!(
            maps.get(1).unwrap().pixels,
            [1, 1, 2, 2, 1, 1, 2, 2, 5, 5, 6, 6]
        );
        maps.stretch(dc, dc, [3, 2, -4, -3], [0, 0, 4, 3], XOR)
            .unwrap();
        assert_eq!(
            maps.get(1).unwrap().pixels,
            [7, 7, 7, 7, 3, 3, 3, 3, 7, 7, 7, 7]
        );
    }

    #[test]
    fn mono_conversion_precedes_raster_operation() {
        let mut maps = Surfaces::default();
        let mono = surface(&mut maps, 1, 2, &[0, WHITE], BlackOnWhite);
        maps.get_mut(1).unwrap().mono = true;
        let mut color = surface(&mut maps, 2, 4, &[0xf; 4], ColorOnColor);
        color.foreground = 0x23;
        color.background = 0x51;
        maps.stretch(color, mono, [0, 0, 4, 1], [0, 0, 2, 1], AND)
            .unwrap();
        assert_eq!(maps.get(2).unwrap().pixels, [3, 3, 1, 1]);
        maps.stretch(color, mono, [0, 0, 4, 1], [0, 0, 2, 1], OR)
            .unwrap();
        assert_eq!(maps.get(2).unwrap().pixels, [0x23, 0x23, 0x51, 0x51]);
        maps.stretch(mono, color, [0, 0, 2, 1], [0, 0, 4, 1], COPY)
            .unwrap();
        assert_eq!(maps.get(1).unwrap().pixels, [0, WHITE]);
    }

    #[test]
    fn empty_and_extreme_rectangles_are_bounded_by_the_bitmap() {
        let mut maps = Surfaces::default();
        let src = surface(&mut maps, 1, 2, &[1, 2], BlackOnWhite);
        let dst = surface(&mut maps, 2, 3, &[9; 3], ColorOnColor);
        for rect in [[0, 0, 0, 1], [i32::MIN, 0, i32::MAX, 1], [0, 0, 3, 0]] {
            maps.stretch(dst, src, rect, [0, 0, 2, 1], COPY).unwrap();
        }
        assert_eq!(maps.get(2).unwrap().pixels, [9; 3]);
        maps.stretch(
            dst,
            src,
            [i32::MAX, 0, i32::MIN, 1],
            [i32::MAX, 0, i32::MIN, 1],
            COPY,
        )
        .unwrap();
        assert_eq!(maps.get(2).unwrap().pixels, [1, 2, 9]);
    }
}
