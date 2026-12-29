use super::*;

#[derive(Clone, Copy)]
pub(super) struct Settings {
    pub scissor: bool,
    cull: u32,
    shade: u32,
    lighting: bool,
    z_write: bool,
    blend: bool,
    src: u32,
    dst: u32,
    write_mask: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            scissor: false,
            cull: 3,
            shade: 2,
            lighting: true,
            z_write: true,
            blend: false,
            src: 2,
            dst: 1,
            write_mask: 15,
        }
    }
}

impl Settings {
    pub fn set(&mut self, state: u32, v: u32) -> D9Result<()> {
        match state {
            7 | 15 | 28 if v == 0 => (),
            8 if v == 3 => (),
            9 if matches!(v, 1 | 2) => self.shade = v,
            14 => self.z_write = v != 0,
            19 | 20 if matches!(v, 1 | 2 | 5 | 6) => {
                if state == 19 {
                    self.src = v;
                } else {
                    self.dst = v;
                }
            }
            22 if (1..=3).contains(&v) => self.cull = v,
            27 => self.blend = v != 0,
            137 => self.lighting = v != 0,
            168 if v <= 15 => self.write_mask = v,
            171 if v == 1 => (),
            174 => self.scissor = v != 0,
            _ => return Err(UNAVAILABLE),
        }
        Ok(())
    }

    pub fn get(self, state: u32) -> D9Result<u32> {
        Ok(match state {
            7 | 15 | 28 => 0,
            8 => 3,
            9 => self.shade,
            14 => self.z_write as u32,
            19 => self.src,
            20 => self.dst,
            22 => self.cull,
            27 => self.blend as u32,
            137 => self.lighting as u32,
            168 => self.write_mask,
            171 => 1,
            174 => self.scissor as u32,
            _ => return Err(UNAVAILABLE),
        })
    }

    fn factors(self, alpha: u8) -> [u32; 2] {
        let factor = |mode| match mode {
            1 => 0,
            2 => 255,
            5 => u32::from(alpha),
            _ => 255 - u32::from(alpha),
        };
        [factor(self.src), factor(self.dst)]
    }

    fn blend_flat(self, span: &mut [[u8; 4]], src: [u8; 4], opaque: bool) {
        let [a, b] = self.factors(src[3]).map(|v| v as u16);
        // Both terms fit u16. A sum above 65535 already rounds to full intensity.
        let weighted = src.map(|v| u16::from(v) * a + 127);
        for pixel in span {
            for i in 0..4 {
                let sum = weighted[i].saturating_add(u16::from(pixel[i]) * b);
                pixel[i] = (sum / 255).min(255) as u8;
            }
            if opaque {
                pixel[3] = 255;
            }
        }
    }

    fn apply(self, pixel: &mut [u8; 4], src: [u8; 4], opaque: bool) {
        let [a, b] = self.factors(src[3]);
        for (i, bit) in [4, 2, 1, 8].into_iter().enumerate() {
            if self.write_mask & bit == 0 {
                continue;
            }
            pixel[i] = if self.blend {
                ((src[i] as u32 * a + pixel[i] as u32 * b + 127) / 255).min(255) as u8
            } else {
                src[i]
            };
        }
        if opaque {
            pixel[3] = 255;
        }
    }
}

#[derive(Clone, Copy)]
struct Vertex {
    x: i64,
    y: i64,
    color: [u8; 4],
}

impl Vertex {
    fn read(data: &[u8]) -> D9Result<Self> {
        let [x, y, z, rhw] = std::array::from_fn(|i| f32::from_bits(word(data, i * 4)));
        if !(x.abs() <= 65536.0 && y.abs() <= 65536.0 && (0.0..=1.0).contains(&z) && rhw == 1.0) {
            return Err(INVALID);
        }
        Ok(Self {
            x: (x * 16.0).round() as i64,
            y: (y * 16.0).round() as i64,
            color: word(data, 16).to_le_bytes(),
        })
    }
}

struct Edge {
    step: i64,
    row: i64,
    origin: i64,
    min: i64,
}

impl Edge {
    fn new(a: Vertex, b: Vertex) -> Self {
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        // D3D9 samples integer pixel centers and includes top and left edges only.
        let inclusive = dy < 0 || dy == 0 && dx > 0;
        Self {
            step: -dy * 16,
            row: dx * 16,
            origin: dy * a.x - dx * a.y,
            min: i64::from(!inclusive),
        }
    }

    fn restrict(&self, y: i64, lo: &mut i64, hi: &mut i64) {
        let k = self.origin + self.row * y - self.min;
        if self.step > 0 {
            *lo = (*lo).max(-k.div_euclid(self.step));
        } else if self.step < 0 {
            *hi = (*hi).min(k.div_euclid(-self.step) + 1);
        } else if k < 0 {
            *hi = *lo;
        }
    }
}

struct Canvas<'a> {
    pixels: &'a mut [[u8; 4]],
    width: usize,
    opaque: bool,
    clip: Rect,
    settings: Settings,
}

impl Canvas<'_> {
    fn triangle(&mut self, [a, mut b, mut c]: [Vertex; 3]) {
        let area = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
        if area == 0 || self.settings.cull == 3 && area < 0 || self.settings.cull == 2 && area > 0 {
            return;
        }
        if area < 0 {
            std::mem::swap(&mut b, &mut c);
        }
        let area = area.abs();
        let edges = [Edge::new(b, c), Edge::new(c, a), Edge::new(a, b)];
        let [left, top, right, bottom] = self.clip.0.map(i64::from);
        let first = top.max((a.y.min(b.y).min(c.y) + 15).div_euclid(16));
        let last = bottom.min((a.y.max(b.y).max(c.y) + 15).div_euclid(16));
        let flat = self.settings.shade == 1 || a.color == b.color && b.color == c.color;
        // A channel numerator is affine along the scanline. Move the
        // weighted sums and division setup outside the pixel loop.
        let weighted = |w: [i64; 3]| -> [i64; 4] {
            std::array::from_fn(|i| {
                w[0] * i64::from(a.color[i])
                    + w[1] * i64::from(b.color[i])
                    + w[2] * i64::from(c.color[i])
            })
        };
        // With 56 fractional bits, rounding the start and step up adds
        // less than 8192 units over a span (the maximum surface width).
        // Coordinates are at most 2^20, so area <= 2^43 and adjacent
        // rational values are at least 2^56 / 2^43 = 8192 units apart.
        // The high byte therefore gives exactly the integer quotient.
        let fixed = |v: i64| {
            let d = i128::from(area);
            ((i128::from(v) << 56) + d - 1).div_euclid(d) as u64
        };
        let delta = weighted(edges.each_ref().map(|e| e.step));
        let mut fixed_step = None;
        for y in first..last {
            let (mut lo, mut hi) = (left, right);
            for edge in &edges {
                edge.restrict(y, &mut lo, &mut hi);
            }
            if hi <= lo {
                continue;
            }
            let row = y as usize * self.width;
            let span = &mut self.pixels[row + lo as usize..row + hi as usize];
            if flat && !self.settings.blend && self.settings.write_mask == 15 {
                let mut value = a.color;
                if self.opaque {
                    value[3] = 255;
                }
                span.fill(value);
                continue;
            }
            if flat && self.settings.write_mask == 15 {
                self.settings.blend_flat(span, a.color, self.opaque);
                continue;
            }
            if flat {
                for pixel in span {
                    self.settings.apply(pixel, a.color, self.opaque);
                }
                continue;
            }
            let weights = edges.each_ref().map(|e| e.origin + e.row * y + e.step * lo);
            let mut sums = weighted(weights).map(|v| v + area / 2);
            // For short spans the fixed-point setup costs more than direct division.
            if span.len() <= 16 {
                for pixel in span {
                    self.settings
                        .apply(pixel, sums.map(|v| (v / area) as u8), self.opaque);
                    for i in 0..4 {
                        sums[i] += delta[i];
                    }
                }
                continue;
            }
            // Negative slopes use two's complement so adding them subtracts.
            let step = fixed_step.get_or_insert_with(|| delta.map(fixed));
            let mut sums = sums.map(fixed);
            for pixel in span {
                let color = sums.map(|v| (v >> 56) as u8);
                self.settings.apply(pixel, color, self.opaque);
                for i in 0..4 {
                    sums[i] = sums[i].wrapping_add(step[i]);
                }
            }
        }
    }
}

fn vertices(cpu: &Cpu, img: &Image, indexed: bool) -> D9Result<Vec<Vertex>> {
    let primitive = cpu.gpr[2] as u32;
    let (count, ptr, stride) = if indexed {
        (
            stack(cpu, img, 5)?,
            stack(cpu, img, 8)?,
            stack(cpu, img, 9)?,
        )
    } else {
        (cpu.gpr[8], cpu.gpr[9], stack(cpu, img, 5)?)
    };
    let count = count as u32 as usize;
    let stride = stride as u32 as usize;
    if !(20..=MAX_STRIDE).contains(&stride) || count > MAX_PRIMITIVES {
        return Err(INVALID);
    }
    if count == 0 {
        return Ok(Vec::new());
    }
    let n = match primitive {
        4 => 3 * count,
        5 | 6 => count + 2,
        _ => return Err(UNAVAILABLE),
    };
    let (first, len, indices, size) = if indexed {
        let size = match stack(cpu, img, 7)? as u32 {
            101 => 2,
            102 => 4,
            _ => return Err(INVALID),
        };
        let first = cpu.gpr[8] as u32 as usize;
        let len = cpu.gpr[9] as u32 as usize;
        let indices = read(img, stack(cpu, img, 6)?, size * n)?;
        (first, len, indices, size)
    } else {
        (0, n, &[][..], 0)
    };
    if len == 0 || first + len - 1 > MAX_VERTEX_INDEX {
        return Err(INVALID);
    }
    let base = ptr.checked_add((first * stride) as u64).ok_or(INVALID)?;
    let data = read(img, base, (len - 1) * stride + 20)?;
    let mut list = Vec::with_capacity(n);
    for i in 0..n {
        let index = match size {
            2 => u16::from_le_bytes([indices[i * 2], indices[i * 2 + 1]]) as usize,
            4 => word(indices, i * 4) as usize,
            _ => i,
        };
        if !(first..first + len).contains(&index) {
            return Err(INVALID);
        }
        list.push(Vertex::read(&data[(index - first) * stride..])?);
    }
    Ok(list)
}

pub(super) fn draw(
    img: &mut Image,
    cpu: &Cpu,
    dev: Device,
    target: Surface,
    indexed: bool,
) -> D9Result<u64> {
    if !dev.scene || dev.fvf != 0x44 || target.locked {
        return Err(INVALID);
    }
    let points = vertices(cpu, img, indexed)?;
    let Some(clip) = dev.clip() else {
        return Ok(0);
    };
    let mut canvas = Canvas {
        pixels: target.buffer(img)?,
        width: target.width as usize,
        opaque: target.format == X8R8G8B8,
        clip,
        settings: dev.settings,
    };
    match cpu.gpr[2] as u32 {
        4 => {
            for &tri in points.as_chunks::<3>().0 {
                canvas.triangle(tri);
            }
        }
        5 => {
            for (i, tri) in points.windows(3).enumerate() {
                let a = i & 1;
                canvas.triangle([tri[a], tri[1 - a], tri[2]]);
            }
        }
        6 => {
            for i in 2..points.len() {
                canvas.triangle([points[0], points[i - 1], points[i]]);
            }
        }
        _ => return Err(UNAVAILABLE),
    }
    Ok(0)
}

#[test]
fn flat_blending_matches_scalar_rounding_saturation_and_xrgb() {
    for src in [1, 2, 5, 6] {
        for dst in [1, 2, 5, 6] {
            let settings = Settings {
                blend: true,
                src,
                dst,
                ..Settings::default()
            };
            for alpha in 0..=255 {
                let color = [255, 127, 255 - alpha, alpha];
                for opaque in [false, true] {
                    let mut pixels = std::array::from_fn::<_, 17, _>(|i| [i as u8 * 15; 4]);
                    let mut expected = pixels;
                    for pixel in &mut expected {
                        settings.apply(pixel, color, opaque);
                    }
                    settings.blend_flat(&mut pixels, color, opaque);
                    assert_eq!(pixels, expected);
                }
            }
        }
    }
}

#[test]
fn spans_match_per_pixel_coverage_on_clipped_fractional_triangles() {
    let mut seed = 0x93253u32;
    let mut coordinate = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        i64::from(seed >> 24) - 64
    };
    for case in 0..512 {
        let vertices = std::array::from_fn(|_| Vertex {
            x: coordinate(),
            y: coordinate(),
            color: [0xab; 4],
        });
        let mut pixels = [[0; 4]; 64];
        Canvas {
            pixels: &mut pixels,
            width: 8,
            opaque: false,
            clip: Rect([1, 2, 7, 8]),
            settings: Settings {
                cull: 1,
                ..Settings::default()
            },
        }
        .triangle(vertices);
        let [a, mut b, mut c] = vertices;
        let cross = |v: Vertex, w: Vertex, x: i64, y: i64| {
            (w.x - v.x) * (y - v.y) - (w.y - v.y) * (x - v.x)
        };
        let area = cross(a, b, c.x, c.y);
        if area < 0 {
            std::mem::swap(&mut b, &mut c);
        }
        for (i, &pixel) in pixels.iter().enumerate() {
            let (x, y) = (i as i64 % 8, i as i64 / 8);
            let inside = area != 0
                && (1..7).contains(&x)
                && y >= 2
                && [(a, b), (b, c), (c, a)].into_iter().all(|(v, w)| {
                    let distance = cross(v, w, x * 16, y * 16);
                    distance > 0 || distance == 0 && (v.y > w.y || (v.y == w.y && v.x < w.x))
                });
            assert_eq!(
                pixel,
                if inside { [0xab; 4] } else { [0; 4] },
                "triangle {case} at {x},{y}"
            );
        }
    }
}

#[test]
fn gouraud_matches_integer_rounding_across_the_widest_surface() {
    const WIDTH: usize = 8192;
    let limit = 1 << 20;
    for coords in [
        [(0, 0), (16 * WIDTH as i64 + 3, 0), (0, limit)],
        [(-limit, -limit), (limit, -limit), (limit, limit)],
    ] {
        let colors = [[255, 0, 17, 90], [0, 255, 17, 1], [100, 43, 17, 255]];
        let vertices = std::array::from_fn(|i| Vertex {
            x: coords[i].0,
            y: coords[i].1,
            color: colors[i],
        });
        let mut pixels = vec![[0; 4]; WIDTH];
        Canvas {
            pixels: &mut pixels,
            width: WIDTH,
            opaque: false,
            clip: Rect([0, 0, WIDTH as i32, 1]),
            settings: Settings::default(),
        }
        .triangle(vertices);
        let [a, b, c] = vertices;
        let edges = [Edge::new(b, c), Edge::new(c, a), Edge::new(a, b)];
        for (x, pixel) in pixels.into_iter().enumerate() {
            let weights = edges.each_ref().map(|e| e.origin + e.step * x as i64);
            let area: i64 = weights.iter().sum();
            let expected = std::array::from_fn(|i| {
                let sum: i64 = (0..3).map(|j| weights[j] * i64::from(colors[j][i])).sum();
                ((sum + area / 2) / area) as u8
            });
            assert_eq!(pixel, expected, "x = {x}");
        }
    }
}
