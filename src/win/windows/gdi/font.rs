use std::ops::Range;
use std::sync::OnceLock;

fn word(data: &[u8], p: usize) -> Option<usize> {
    Some(u16::from_be_bytes(data.get(p..p + 2)?.try_into().ok()?) as usize)
}
fn signed(data: &[u8], p: usize) -> Option<f32> {
    Some(word(data, p)? as i16 as f32)
}
fn dword(data: &[u8], p: usize) -> Option<usize> {
    Some(u32::from_be_bytes(data.get(p..p + 4)?.try_into().ok()?) as usize)
}

pub(super) struct Font {
    data: Vec<u8>,
    loca: Range<usize>,
    glyf: Range<usize>,
    cmap: Range<usize>,
    hmtx: Range<usize>,
    wide: bool,
    advances: usize,
    units: f32,
    ascent: f32,
    descent: f32,
}

pub(super) struct Size {
    pub face: &'static Font,
    pub scale: f32,
    pub ascent: i32,
    pub height: i32,
}

pub(super) struct Mask {
    pub x: i32,
    pub y: i32,
    pub width: usize,
    pub alpha: Vec<u8>,
}

impl Font {
    fn load(style: usize) -> Option<Font> {
        let weight = ["Regular", "Bold", "Italic", "BoldItalic"][style];
        let suffix = ["", " Bold", " Italic", " Bold Italic"][style];
        for file in [
            format!("/system/fonts/Roboto-{weight}.ttf"),
            format!("/system/fonts/RobotoStatic-{weight}.ttf"),
            format!("/System/Library/Fonts/Supplemental/Arial{suffix}.ttf"),
            format!("/usr/share/fonts/truetype/liberation2/LiberationSans-{weight}.ttf"),
            "/system/fonts/Roboto-Regular.ttf".into(),
            "/system/fonts/Roboto-VF.ttf".into(),
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf".into(),
        ] {
            if let Ok(data) = std::fs::read(file)
                && let Some(font) = Font::parse(data)
            {
                return Some(font);
            }
        }
        None
    }

    pub fn size(style: usize, height: i32) -> Option<Size> {
        static FACES: [OnceLock<Option<Font>>; 4] = [const { OnceLock::new() }; 4];
        let face = FACES
            .get(style)?
            .get_or_init(|| Font::load(style))
            .as_ref()?;
        let requested = if height == 0 { -16 } else { height };
        if !(-256..=256).contains(&requested) {
            return None;
        }
        let cell = face.ascent - face.descent;
        let scale = requested.abs() as f32 / if requested < 0 { face.units } else { cell };
        Some(Size {
            face,
            scale,
            ascent: (face.ascent * scale).round() as i32,
            height: ((cell * scale).round() as i32).max(1),
        })
    }

    fn parse(data: Vec<u8>) -> Option<Self> {
        let table = |tag: &[u8; 4]| {
            let dir = data.get(12..12 + word(&data, 4)? * 16)?;
            let entry = dir.as_chunks::<16>().0.iter().find(|e| &e[..4] == tag)?;
            let start = dword(entry, 8)?;
            let end = start + dword(entry, 12)?;
            (end <= data.len()).then_some(start..end)
        };
        let head = &data[table(b"head")?];
        let metrics = &data[table(b"hhea")?];
        let units = word(head, 18)? as f32;
        let wide = word(head, 50)? == 1;
        let ascent = signed(metrics, 4)?;
        let descent = signed(metrics, 6)?;
        let advances = word(metrics, 34)?;
        if units < 16. || ascent <= descent || advances == 0 {
            return None;
        }
        let map = table(b"cmap")?;
        let encoding = &data[map.clone()];
        let mut chosen = None;
        for i in 0..word(encoding, 2)? {
            let p = 4 + 8 * i;
            let platform = word(encoding, p)?;
            let id = word(encoding, p + 2)?;
            if platform != 0 && !(platform == 3 && matches!(id, 1 | 10)) {
                continue;
            }
            let pos = dword(encoding, p + 4)?;
            let format = word(encoding, pos)?;
            let length = match format {
                4 => word(encoding, pos + 2)?,
                12 => dword(encoding, pos + 4)?,
                _ => continue,
            };
            if pos + length <= encoding.len() {
                chosen = Some(map.start + pos..map.start + pos + length);
                if format == 12 {
                    break;
                }
            }
        }
        Some(Self {
            loca: table(b"loca")?,
            glyf: table(b"glyf")?,
            hmtx: table(b"hmtx")?,
            cmap: chosen?,
            data,
            wide,
            advances,
            units,
            ascent,
            descent,
        })
    }

    pub fn glyph(&self, ch: char) -> u16 {
        self.lookup(ch as usize).unwrap_or(0)
    }

    fn lookup(&self, c: usize) -> Option<u16> {
        let table = &self.data[self.cmap.clone()];
        if word(table, 0)? == 12 {
            let groups = table
                .get(16..16 + 12 * dword(table, 12)?)?
                .as_chunks::<12>()
                .0;
            let i = groups
                .partition_point(|g| u32::from_be_bytes(g[4..8].try_into().unwrap()) < c as u32);
            let g = groups.get(i)?;
            u16::try_from(dword(g, 8)? + c.checked_sub(dword(g, 0)?)?).ok()
        } else {
            let size = word(table, 6)?;
            let ends = table.get(14..14 + size)?.as_chunks::<2>().0;
            let i = ends.partition_point(|p| (u16::from_be_bytes(*p) as usize) < c);
            if i == ends.len() {
                return None;
            }
            let pos = 16 + size + 2 * i;
            let delta = word(table, pos + size)?;
            let offset = word(table, pos + 2 * size)?;
            let relative = c.checked_sub(word(table, pos)?)?;
            let base = if offset == 0 {
                c
            } else {
                word(table, pos + 2 * size + offset + relative * 2)?
            };
            Some(if base == 0 { 0 } else { (base + delta) as u16 })
        }
    }

    fn glyph_data(&self, id: u16) -> Option<&[u8]> {
        let loca = &self.data[self.loca.clone()];
        let offset = |n: usize| {
            if self.wide {
                dword(loca, 4 * n)
            } else {
                Some(2 * word(loca, 2 * n)?)
            }
        };
        let i = id as usize;
        self.data[self.glyf.clone()].get(offset(i)?..offset(i + 1)?)
    }

    fn outline(&self, id: u16, m: [f32; 6], depth: usize, edges: &mut Vec<Edge>) -> Option<()> {
        if depth > 8 || edges.len() > 8192 {
            return None;
        }
        let data = self.glyph_data(id)?;
        if data.is_empty() {
            return Some(());
        }
        let count = word(data, 0)? as i16;
        let [a, b, c, d, x, y] = m;
        if count < 0 {
            let mut p = 10;
            loop {
                let flags = word(data, p)?;
                let next = word(data, p + 2)? as u16;
                p += 4;
                if flags & 2 == 0 {
                    return None;
                }
                let (tx, ty) = if flags & 1 != 0 {
                    p += 4;
                    (signed(data, p - 4)?, signed(data, p - 2)?)
                } else {
                    p += 2;
                    (
                        *data.get(p - 2)? as i8 as f32,
                        *data.get(p - 1)? as i8 as f32,
                    )
                };
                let mut factor = || {
                    p += 2;
                    Some(signed(data, p - 2)? / 16384.)
                };
                let (xx, xy, yx, yy) = if flags & 8 != 0 {
                    let s = factor()?;
                    (s, 0., 0., s)
                } else if flags & 64 != 0 {
                    (factor()?, 0., 0., factor()?)
                } else if flags & 128 != 0 {
                    (factor()?, factor()?, factor()?, factor()?)
                } else {
                    (1., 0., 0., 1.)
                };
                self.outline(
                    next,
                    [
                        a * xx + c * xy,
                        b * xx + d * xy,
                        a * yx + c * yy,
                        b * yx + d * yy,
                        a * tx + c * ty + x,
                        b * tx + d * ty + y,
                    ],
                    depth + 1,
                    edges,
                )?;
                if flags & 32 == 0 {
                    return Some(());
                }
            }
        }
        if count == 0 {
            return Some(());
        }
        let end = 10 + count as usize * 2;
        let n = word(data, end - 2)? + 1;
        if n > 8192 {
            return None;
        }
        let mut p = end + 2 + word(data, end)?;
        let mut flags = Vec::with_capacity(n);
        while flags.len() < n {
            let flag = *data.get(p)?;
            p += 1;
            let num = if flag & 8 != 0 {
                p += 1;
                *data.get(p - 1)? as usize + 1
            } else {
                1
            };
            if num + flags.len() > n {
                return None;
            }
            flags.resize(flags.len() + num, flag);
        }
        let mut points = vec![[0.; 2]; n];
        for axis in 0..2 {
            let mut pos = 0.;
            for (pt, &flag) in points.iter_mut().zip(&flags) {
                let same = flag & (16 << axis) != 0;
                if flag & (2 << axis) != 0 {
                    let v = *data.get(p)? as f32;
                    p += 1;
                    pos += if same { v } else { -v };
                } else if !same {
                    pos += signed(data, p)?;
                    p += 2;
                }
                pt[axis] = pos;
            }
        }
        for pt in &mut points {
            let [px, py] = *pt;
            *pt = [a * px + c * py + x, b * px + d * py + y];
        }
        let mut start = 0;
        for i in 0..count as usize {
            let end = word(data, 10 + i * 2)? + 1;
            if end <= start || end > n {
                return None;
            }
            contour(edges, &points[start..end], &flags[start..end]);
            start = end;
        }
        Some(())
    }
}

type Point = [f32; 2];
type Edge = [Point; 2];

fn mid(a: Point, b: Point) -> Point {
    [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5]
}

fn contour(edges: &mut Vec<Edge>, points: &[Point], flags: &[u8]) {
    let n = points.len();
    let first = if flags[0] & 1 != 0 {
        points[0]
    } else if flags[n - 1] & 1 != 0 {
        points[n - 1]
    } else {
        mid(points[n - 1], points[0])
    };
    let mut from = first;
    let mut control = None;
    for i in 0..=n {
        let point = if i == n { first } else { points[i] };
        let on = i == n || flags[i] & 1 != 0;
        if let Some(ctrl) = control.take() {
            let to = if on { point } else { mid(ctrl, point) };
            let chord = mid(from, to);
            let error = (ctrl[0] - chord[0]).abs().max((ctrl[1] - chord[1]).abs());
            let steps = ((error * 4.).sqrt().ceil() as usize).clamp(1, 24);
            let start = from;
            for j in 1..=steps {
                let t = j as f32 / steps as f32;
                let u = 1. - t;
                let next = std::array::from_fn(|k| {
                    u * u * start[k] + 2. * t * u * ctrl[k] + t * t * to[k]
                });
                if from[1] != next[1] {
                    edges.push([from, next]);
                }
                from = next;
            }
        } else if on {
            if from[1] != point[1] {
                edges.push([from, point]);
            }
            from = point;
        }
        if !on {
            control = Some(point);
        }
    }
}

impl Size {
    pub fn advance(&self, g: u16) -> i32 {
        let n = (g as usize).min(self.face.advances - 1);
        let table = &self.face.data[self.face.hmtx.clone()];
        (word(table, n * 4).unwrap_or(0) as f32 * self.scale).round() as i32
    }

    pub fn render(&self, id: u16) -> Option<Mask> {
        let mut edges = Vec::new();
        self.face
            .outline(id, [self.scale, 0., 0., -self.scale, 0., 0.], 0, &mut edges)?;
        if edges.is_empty() {
            return Some(Mask {
                x: 0,
                y: 0,
                width: 1,
                alpha: Vec::new(),
            });
        }
        let mut lo = [f32::MAX; 2];
        let mut hi = [f32::MIN; 2];
        for p in edges.iter().flatten() {
            for i in 0..2 {
                lo[i] = lo[i].min(p[i].floor());
                hi[i] = hi[i].max(p[i].ceil());
            }
        }
        let width = (hi[0] - lo[0]) as usize;
        let height = (hi[1] - lo[1]) as usize;
        if !(1..=768).contains(&width) || !(1..=768).contains(&height) {
            return None;
        }
        let mut alpha = vec![0u8; width * height];
        let mut hits = Vec::new();
        // Four vertical subrows with fractional horizontal coverage and nonzero winding.
        for row in 0..height * 4 {
            let y = lo[1] + (row as f32 + 0.5) * 0.25;
            hits.clear();
            for &[[x0, y0], [x1, y1]] in &edges {
                if (y0 <= y) != (y1 <= y) {
                    let x = x0 + (x1 - x0) * ((y - y0) / (y1 - y0)) - lo[0];
                    hits.push((x, if y1 > y0 { 1 } else { -1 }));
                }
            }
            hits.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
            let mut winding = 0;
            let mut start = 0.;
            for &(x, direction) in &hits {
                if winding == 0 {
                    start = x;
                }
                winding += direction;
                if winding == 0 {
                    for col in (start as usize)..(x.ceil() as usize).min(width) {
                        let cover = x.min((col + 1) as f32) - start.max(col as f32);
                        let a = &mut alpha[row / 4 * width + col];
                        *a = a.saturating_add((cover * 63.75).round() as u8);
                    }
                }
            }
        }
        Some(Mask {
            x: lo[0] as i32,
            y: lo[1] as i32,
            width,
            alpha,
        })
    }
}
