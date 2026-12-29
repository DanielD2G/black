use super::{
    clipper::{Areas, Bounds, bounds, intersect},
    surface::{Format, Rect},
    *,
};

const FILL: u32 = 0x400;
const FX: u32 = 0x800;
const DST: u32 = 0x2000;
const SRC: u32 = 0x8000;
const ROP: u32 = 0x20000;

#[derive(Clone, Copy)]
struct Region {
    start: usize,
    pitch: usize,
    format: Format,
    width: usize,
    height: usize,
}

impl Region {
    fn new(s: Surface, rect: Rect, base: usize) -> Self {
        Self {
            start: base + rect.y * s.pitch + rect.x * s.mode.format.bytes(),
            pitch: s.pitch,
            format: s.mode.format,
            width: rect.w,
            height: rect.h,
        }
    }

    fn line(self) -> usize {
        self.width * self.format.bytes()
    }

    fn end(self) -> usize {
        self.start + (self.height - 1) * self.pitch + self.line()
    }

    fn snapshot(self, mem: &crate::pe::arena::Arena) -> Vec<u8> {
        let line = self.line();
        let src = &mem[self.start..self.end()];
        if self.pitch == line || self.height == 1 {
            return src.to_vec();
        }
        // A narrow self-blit may span the entire surface. Skip the gaps.
        let mut pixels = Vec::with_capacity(self.height * line);
        for row in src.chunks(self.pitch) {
            pixels.extend_from_slice(&row[..line]);
        }
        pixels
    }

    fn fill(self, mem: &mut crate::pe::arena::Arena, color: u32) {
        let bytes = self.format.bytes();
        let line = self.line();
        let dst = &mut mem[self.start..self.end()];
        let pattern = color.to_le_bytes();
        if self.pitch == line && pattern[..bytes].iter().all(|&n| n == pattern[0]) {
            dst.fill(pattern[0]);
            return;
        }
        let first = &mut dst[..line];
        match bytes {
            1 => first.fill(pattern[0]),
            2 => first.as_chunks_mut::<2>().0.fill([pattern[0], pattern[1]]),
            3 => first
                .as_chunks_mut::<3>()
                .0
                .fill([pattern[0], pattern[1], pattern[2]]),
            _ => first.as_chunks_mut::<4>().0.fill(pattern),
        }
        for y in 1..self.height {
            dst.copy_within(..line, y * self.pitch);
        }
    }

    fn copy(self, src: Self, mem: &mut crate::pe::arena::Arena) {
        let n = self.line();
        if self.pitch == n && src.pitch == n {
            mem.copy_within(src.start..src.end(), self.start);
            return;
        }
        let backwards = self.start > src.start && self.start < src.end();
        for row in 0..self.height {
            let y = if backwards {
                self.height - 1 - row
            } else {
                row
            };
            let begin = src.start + y * src.pitch;
            mem.copy_within(begin..begin + n, self.start + y * self.pitch);
        }
    }
}

fn pixel(data: &[u8], size: usize) -> u32 {
    match size {
        1 => data[0] as u32,
        2 => u16::from_le_bytes([data[0], data[1]]) as u32,
        3 => u32::from_le_bytes([data[0], data[1], data[2], 0]),
        _ => word(data, 0),
    }
}

fn convert(value: u32, from: Format, to: Format, palette: Option<&Palette>) -> u32 {
    if from == to {
        return value;
    }
    let five = |n: u32| ((n & 31) << 3) | ((n & 31) >> 2);
    let six = |n: u32| ((n & 63) << 2) | ((n & 63) >> 4);
    let rgb = match from {
        Format::Indexed => {
            let i = value as usize * 4;
            let entry = &palette.unwrap().entries[i..i + 4];
            u32::from_le_bytes([entry[2], entry[1], entry[0], 0])
        }
        Format::Rgb555 => five(value >> 10) << 16 | five(value >> 5) << 8 | five(value),
        Format::Rgb565 => five(value >> 11) << 16 | six(value >> 5) << 8 | five(value),
        _ => value & 0xffffff,
    };
    match to {
        Format::Rgb565 => (rgb >> 8) & 0xf800 | (rgb >> 5) & 0x7e0 | (rgb >> 3) & 31,
        Format::Rgb555 => (rgb >> 9) & 0x7c00 | (rgb >> 6) & 0x3e0 | (rgb >> 3) & 31,
        Format::Argb => rgb | 0xff000000,
        _ => rgb,
    }
}

#[derive(Default)]
struct Effects {
    mirror_x: bool,
    mirror_y: bool,
    src_key: Option<(u32, u32)>,
    dst_key: Option<(u32, u32)>,
}

struct Target<'a> {
    surface: Surface,
    start: usize,
    requested: Bounds,
    full: Bounds,
    areas: Areas<'a>,
}

impl Target<'_> {
    fn parts(&self) -> impl Iterator<Item = (Region, usize, usize)> {
        self.areas.rects().iter().filter_map(|&clip| {
            let [left, top, right, bottom] =
                intersect(intersect(self.full, self.requested)?, clip)?;
            let rect = Rect {
                x: left as usize,
                y: top as usize,
                w: (right - left) as usize,
                h: (bottom - top) as usize,
            };
            Some((
                Region::new(self.surface, rect, self.start),
                left.abs_diff(self.requested[0]) as usize,
                top.abs_diff(self.requested[1]) as usize,
            ))
        })
    }
}

fn sample(pos: usize, src: usize, dst: usize, mirror: bool) -> usize {
    let pos = if mirror { dst - 1 - pos } else { pos };
    pos * src / dst
}

impl Effects {
    // The scale and mirrors still apply to the entire request. Only pack
    // the source box reached by visible pixels, before writing any piece.
    fn sampled_region(
        &self,
        src: Region,
        target: &Target<'_>,
        width: usize,
        height: usize,
    ) -> Option<(Region, usize)> {
        if target.surface.clipper == 0 {
            return Some((src, 0));
        }
        let [l, t, r, b] = target
            .parts()
            .map(|(part, x, y)| [x, y, x + part.width - 1, y + part.height - 1])
            .reduce(|[l, t, r, b], [x, y, u, v]| [l.min(x), t.min(y), r.max(u), b.max(v)])?;
        let x = |p| sample(p, src.width, width, self.mirror_x);
        let y = |p| sample(p, src.height, height, self.mirror_y);
        let (x0, x1, y0, y1) = (x(l), x(r), y(t), y(b));
        let left = x0.min(x1) * src.format.bytes();
        let top = y0.min(y1);
        let crop = Region {
            start: src.start + top * src.pitch + left,
            width: x0.abs_diff(x1) + 1,
            height: y0.abs_diff(y1) + 1,
            ..src
        };
        Some((crop, top * crop.line() + left))
    }

    fn transform(
        &self,
        mem: &mut crate::pe::arena::Arena,
        src: Region,
        target: Target<'_>,
        palette: Option<&Palette>,
    ) {
        let [l, t, r, b] = target.requested;
        let width = r.abs_diff(l) as usize;
        let height = b.abs_diff(t) as usize;
        let plain = src.format == target.surface.mode.format
            && width == src.width
            && height == src.height
            && self.src_key.is_none()
            && self.dst_key.is_none()
            && !self.mirror_x
            && !self.mirror_y;
        let overlap = src.start < target.start + target.surface.bytes() && target.start < src.end();
        // All clipped pieces must sample the same pre-blit pixels, including aliased guest mappings.
        let (snapshot, pitch, origin) = if overlap
            && (!plain || src.pitch != target.surface.pitch || target.areas.rects().len() > 1)
        {
            let Some((crop, origin)) = self.sampled_region(src, &target, width, height) else {
                return;
            };
            (Some(crop.snapshot(mem)), crop.line(), origin)
        } else {
            (None, src.pitch, 0)
        };
        let sb = src.format.bytes();
        let mut columns = Vec::new();
        let mut row = Vec::new();
        for (dst, x0, y0) in target.parts() {
            if plain {
                if let Some(data) = &snapshot {
                    let line = dst.line();
                    for y in 0..dst.height {
                        let from = (y0 + y) * pitch + x0 * sb - origin;
                        let to = dst.start + y * dst.pitch;
                        mem[to..to + line].copy_from_slice(&data[from..from + line]);
                    }
                    continue;
                }
                dst.copy(
                    Region {
                        start: src.start + y0 * src.pitch + x0 * sb,
                        width: dst.width,
                        height: dst.height,
                        ..src
                    },
                    mem,
                );
                continue;
            }
            // Only allocate for visible pixels, even if most of the
            // requested rectangle is outside the surface.
            let db = dst.format.bytes();
            columns.clear();
            columns.extend(
                (0..dst.width).map(|x| sample(x0 + x, src.width, width, self.mirror_x) * sb),
            );
            let first = columns[0].min(columns[dst.width - 1]);
            let last = columns[0].max(columns[dst.width - 1]) + sb;
            row.resize(dst.width, 0);
            for y in 0..dst.height {
                let sy = sample(y0 + y, src.height, height, self.mirror_y);
                let from = sy * pitch + first;
                let to = dst.start + y * dst.pitch;
                let pixels = match &snapshot {
                    Some(data) => &data[from - origin..from - origin + last - first],
                    None => &mem[src.start + from..src.start + from + last - first],
                };
                // Finish gathering the source before borrowing the destination.
                for (p, &x) in row.iter_mut().zip(&columns) {
                    *p = pixel(&pixels[x - first..], sb);
                }
                let dest = &mut mem[to..to + dst.line()];
                for (out, &p) in dest.chunks_exact_mut(db).zip(&row) {
                    if self.src_key.is_some_and(|(lo, hi)| (lo..=hi).contains(&p))
                        || self
                            .dst_key
                            .is_some_and(|(lo, hi)| !(lo..=hi).contains(&pixel(out, db)))
                    {
                        continue;
                    }
                    let data = convert(p, src.format, dst.format, palette).to_le_bytes();
                    out.copy_from_slice(&data[..db]);
                }
            }
        }
    }
}

fn key(
    flags: u32,
    requested: u32,
    value: Option<u32>,
    fx: &[u8],
    at: usize,
) -> DdResult<Option<(u32, u32)>> {
    match (flags & requested != 0, flags & (requested << 1) != 0) {
        (true, true) => Err(INVALID),
        (true, false) => value.map(|n| Some((n, n))).ok_or(INVALID),
        (false, true) => Ok(Some((word(fx, at), word(fx, at + 4)))),
        _ => Ok(None),
    }
}

impl State {
    pub(super) fn blit(
        &self,
        windows: &windows::Windows,
        img: &mut Image,
        cpu: &Cpu,
        dst: Surface,
        fast: bool,
    ) -> DdResult<u64> {
        let [b, c, d] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let e = stack(cpu, img, 40)?;
        let f = stack(cpu, img, 48)?;
        if dst.locked {
            return Err(BUSY);
        }
        if fast && dst.clipper != 0 {
            return Err(dd_error(574));
        }
        let start = img.writable(dst.pixels, dst.bytes()).map_err(|_| INVALID)?;
        let full = [0, 0, dst.mode.width as i32, dst.mode.height as i32];
        let requested = if !fast && b != 0 {
            bounds(read(img, b, 16)?)
        } else {
            full
        };
        if requested[0] >= requested[2]
            || requested[1] >= requested[3]
            || dst.clipper == 0 && intersect(requested, full) != Some(requested)
        {
            return Err(BAD_RECT);
        }
        let mut target = Target {
            surface: dst,
            start,
            requested,
            full,
            areas: self.areas(windows, dst, full)?,
        };
        let (src_ptr, src_rect, flags) = if fast {
            if f as u32 & !0x33 != 0 {
                return Err(UNSUPPORTED);
            }
            (
                d,
                e,
                if f & 1 != 0 { SRC } else { 0 } | if f & 2 != 0 { DST } else { 0 },
            )
        } else {
            (c, d, e as u32)
        };
        if flags & !(FILL | FX | DST | DST << 1 | SRC | SRC << 1 | ROP | 0x09000200) != 0 {
            return Err(UNSUPPORTED);
        }
        let fx = if flags & (FILL | FX | ROP | DST << 1 | SRC << 1) != 0 {
            let data = read(img, f, 128)?;
            if word(data, 0) != 128 {
                return Err(INVALID);
            }
            data
        } else {
            &[]
        };
        let fill = if flags & FILL != 0 {
            if src_ptr != 0 || flags & ROP != 0 {
                return Err(INVALID);
            }
            Some(word(fx, 104))
        } else if flags & ROP != 0 {
            match word(fx, 8) {
                0x00cc0020 => None,
                0x00000042 => Some(0),
                0x00ff0062 => Some(u32::MAX),
                _ => return Err(dd_error(280)),
            }
        } else {
            None
        };
        if let Some(color) = fill {
            if flags & (DST | DST << 1 | SRC | SRC << 1 | FX) != 0 {
                return Err(UNSUPPORTED);
            }
            for (part, _, _) in target.parts() {
                part.fill(&mut img.mem, color);
            }
            return Ok(0);
        }
        let src = *self.surface(src_ptr).map_err(|_| INVALID)?;
        if src.locked {
            return Err(BUSY);
        }
        let source = img.offset(src.pixels, src.bytes()).map_err(|_| INVALID)?;
        let sr = src.rect(img, src_rect)?;
        if fast {
            let (x, y) = (b as u32 as usize, c as u32 as usize);
            if x + sr.w > dst.mode.width || y + sr.h > dst.mode.height {
                return Err(BAD_RECT);
            }
            target.requested = [x as i32, y as i32, (x + sr.w) as i32, (y + sr.h) as i32];
        }
        let transform = if flags & FX != 0 { word(fx, 4) } else { 0 };
        if transform & !0x1e != 0 {
            return Err(UNSUPPORTED);
        }
        let effects = Effects {
            mirror_x: (transform & 2 != 0) ^ (transform & 16 != 0),
            mirror_y: (transform & 4 != 0) ^ (transform & 16 != 0),
            src_key: key(flags, SRC, src.keys[1], fx, 120)?,
            dst_key: key(flags, DST, dst.keys[0], fx, 112)?,
        };
        let palette = if src.mode.format != dst.mode.format && src.mode.format == Format::Indexed {
            let Some(Object {
                kind: Kind::Palette(p),
                ..
            }) = self.objects.get(&src.palette)
            else {
                return Err(NO_PALETTE);
            };
            Some(p.as_ref())
        } else if dst.mode.format == Format::Indexed && src.mode.format != Format::Indexed {
            return Err(UNSUPPORTED);
        } else {
            None
        };
        effects.transform(&mut img.mem, Region::new(src, sr, source), target, palette);
        Ok(0)
    }
}
