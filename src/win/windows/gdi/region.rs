use super::*;

type Rect = [i32; 4];
const MAX_RECTS: usize = 65536;
const MAX_TOTAL: usize = 1 << 20;
const HEADER: usize = 32;

fn ordered([x, y, u, v]: Rect) -> Rect {
    [x.min(u), y.min(v), x.max(u), y.max(v)]
}

#[derive(Clone, Default, PartialEq, Debug)]
pub(super) struct Region {
    bounds: Rect,
    rects: Vec<Rect>,
}

impl Region {
    pub(super) fn len(&self) -> usize {
        self.rects.len()
    }

    fn kind(&self) -> u64 {
        self.len().min(2) as u64 + 1
    }

    fn single(rect: Rect) -> Self {
        let bounds = ordered(rect);
        if bounds[0] == bounds[2] || bounds[1] == bounds[3] {
            return Self::default();
        }
        Self {
            bounds,
            rects: vec![bounds],
        }
    }

    fn contains(&self, x: i32, y: i32) -> bool {
        let index = self
            .rects
            .partition_point(|&[_, top, right, bottom]| bottom <= y || top <= y && right <= x);
        self.rects
            .get(index)
            .is_some_and(|&[left, top, _, _]| left <= x && top <= y)
    }

    fn intersects(&self, rect: Rect) -> bool {
        let [x, y, u, v] = ordered(rect);
        let [left, top, right, bottom] = self.bounds;
        if right <= x || left >= u || bottom <= y || top >= v {
            return false;
        }
        if (x == u || y == v) && self.contains(x, y) {
            return true;
        }
        let start = self.rects.partition_point(|r| r[3] <= y);
        self.rects[start..]
            .iter()
            .take_while(|r| r[1] < v)
            .any(|r| r[0] < u && x < r[2])
    }

    fn offset(&mut self, x: i32, y: i32) -> Option<u64> {
        if self.rects.is_empty() {
            return Some(1);
        }
        let shift = [x, y, x, y];
        for (n, d) in self.bounds.into_iter().zip(shift) {
            n.checked_add(d)?;
        }
        for r in self.rects.iter_mut().chain([&mut self.bounds]) {
            for (n, d) in r.iter_mut().zip(shift) {
                *n += d;
            }
        }
        Some(self.kind())
    }

    // Active x edges hold coverage deltas for each operand. Adjacent bands
    // coalesce only if their entire ordered list of horizontal spans agrees.
    fn sweep(a: &[Rect], b: &[Rect], mode: u32) -> Option<Self> {
        let mut events = Vec::with_capacity((a.len() + b.len()) * 2);
        for (operand, rects) in [a, b].into_iter().enumerate() {
            for &[l, t, r, bottom] in rects {
                if l < r && t < bottom {
                    events.push((t, l, r, operand, 1i32));
                    events.push((bottom, l, r, operand, -1));
                }
            }
        }
        events.sort_unstable();
        let mut active = BTreeMap::<i32, [i32; 2]>::new();
        let mut rects = Vec::<Rect>::new();
        let mut spans = Vec::new();
        let mut last = 0;
        let mut budget = 4usize << 20;
        let mut events = events.into_iter().peekable();
        while let Some((y, l, r, which, delta)) = events.next() {
            for (x, d) in [(l, delta), (r, -delta)] {
                let values = active.entry(x).or_default();
                values[which] += d;
                if *values == [0, 0] {
                    active.remove(&x);
                }
            }
            let Some(&(next, ..)) = events.peek() else {
                break;
            };
            if next == y || active.is_empty() {
                continue;
            }
            budget = budget.checked_sub(active.len())?;
            spans.clear();
            let mut level = [0; 2];
            let mut left = None;
            for (&x, changes) in &active {
                level[0] += changes[0];
                level[1] += changes[1];
                let [p, q] = level.map(|n| n > 0);
                let selected = match mode {
                    1 => p && q,
                    2 => p || q,
                    3 => p ^ q,
                    4 => p && !q,
                    _ => return None,
                };
                if selected {
                    left.get_or_insert(x);
                } else if let Some(l) = left.take() {
                    spans.push([l, y, x, next]);
                }
            }
            if spans.is_empty() {
                continue;
            }
            if rects.len() - last == spans.len()
                && rects[last][3] == y
                && rects[last..]
                    .iter()
                    .zip(&spans)
                    .all(|(a, b)| a[0] == b[0] && a[2] == b[2])
            {
                for r in &mut rects[last..] {
                    r[3] = next;
                }
            } else {
                if rects.len() + spans.len() > MAX_RECTS {
                    return None;
                }
                last = rects.len();
                rects.extend_from_slice(&spans);
            }
        }
        let mut bounds = rects.first().copied().unwrap_or_default();
        for r in &rects {
            bounds[0] = bounds[0].min(r[0]);
            bounds[2] = bounds[2].max(r[2]);
            bounds[3] = r[3];
        }
        Some(Self { bounds, rects })
    }

    fn data(&self, img: &mut Image, cap: u32, dst: u64) -> Result<u64> {
        let payload = self.len() * 16;
        let size = HEADER + payload;
        if dst == 0 {
            return Ok(size as u64);
        }
        if (cap as usize) < size {
            return bad(img, 122);
        }
        let Ok(start) = img.writable(dst, size) else {
            return bad(img, 87);
        };
        let header = [HEADER as i32, 1, self.len() as i32, payload as i32];
        for (out, r) in img.mem[start..start + size]
            .as_chunks_mut::<16>()
            .0
            .iter_mut()
            .zip([header, self.bounds].iter().chain(&self.rects))
        {
            for (word, n) in out.as_chunks_mut::<4>().0.iter_mut().zip(r) {
                *word = n.to_le_bytes();
            }
        }
        Ok(size as u64)
    }
}

impl Gdi {
    pub(in crate::win::windows) fn in_shape(&self, hwnd: u64, x: i32, y: i32) -> bool {
        self.window_regions
            .get(&hwnd)
            .is_none_or(|r| r.contains(x, y))
    }

    pub(super) fn clear_shape(&mut self, hwnd: u64) {
        if let Some(shape) = self.window_regions.remove(&hwnd) {
            self.region_rects -= shape.len();
        }
    }

    pub(super) fn set_shape(&mut self, hwnd: u64, id: u64) -> bool {
        if id == 0 {
            self.clear_shape(hwnd);
            return true;
        }
        let Some(region) = self.regions.remove(&id) else {
            return false;
        };
        // SetWindowRgn consumes the handle, but its rectangles still count against the quota.
        self.objects -= 1;
        self.clear_shape(hwnd);
        self.window_regions.insert(hwnd, region);
        true
    }

    pub(super) fn copy_shape(&mut self, img: &mut Image, hwnd: u64, id: u64) -> Result<u64> {
        let Some(shape) = self.window_regions.get(&hwnd) else {
            return Ok(0);
        };
        let Some(dst) = self.regions.get_mut(&id) else {
            return bad(img, 6);
        };
        let total = self.region_rects - dst.len() + shape.len();
        if total > MAX_TOTAL {
            return bad(img, 8);
        }
        self.region_rects = total;
        *dst = shape.clone();
        Ok(dst.kind())
    }

    fn create_region(&mut self, img: &mut Image, region: Region) -> Result<u64> {
        if self.region_rects + region.len() > MAX_TOTAL {
            return bad(img, 8);
        }
        let Some(id) = self.allocate() else {
            return bad(img, 8);
        };
        self.region_rects += region.len();
        self.regions.insert(id, region);
        self.objects += 1;
        Ok(id)
    }

    fn import_region(&mut self, img: &mut Image, xform: u64, size: u32, src: u64) -> Result<u64> {
        if xform != 0 {
            let Ok(i) = img.offset(xform, 24) else {
                return bad(img, 87);
            };
            if !img.mem[i..i + 24]
                .as_chunks::<4>()
                .0
                .iter()
                .map(|w| f32::from_le_bytes(*w))
                .eq([1.0, 0.0, 0.0, 1.0, 0.0, 0.0])
            {
                return bad(img, 50);
            }
        }
        if src == 0 || size < HEADER as u32 {
            return bad(img, 87);
        }
        let Ok([32, 1, count, _]) = display::read_rect(img, src) else {
            return bad(img, 87);
        };
        if count < 0 || count as usize > MAX_RECTS {
            return bad(img, 87);
        }
        let size_needed = HEADER + 16 * count as usize;
        if (size as usize) < size_needed {
            return bad(img, 87);
        }
        let Ok(i) = img.offset(src, size_needed) else {
            return bad(img, 87);
        };
        let rects: Vec<_> = img.mem[i + HEADER..i + size_needed]
            .as_chunks::<16>()
            .0
            .iter()
            .map(|bytes| {
                std::array::from_fn(|j| {
                    i32::from_le_bytes(bytes[4 * j..4 * j + 4].try_into().unwrap())
                })
            })
            .collect();
        let Some(region) = Region::sweep(&rects, &[], 2) else {
            return bad(img, 8);
        };
        self.create_region(img, region)
    }

    pub(super) fn region_call(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        match op {
            "CreateRectRgn" => {
                return self.create_region(
                    img,
                    Region::single([a as i32, b as i32, c as i32, d as i32]),
                );
            }
            "CreateRectRgnIndirect" => {
                let Ok(rect) = display::read_rect(img, a) else {
                    return bad(img, 87);
                };
                return self.create_region(img, Region::single(rect));
            }
            "ExtCreateRegion" => return self.import_region(img, a, b as u32, c),
            _ => (),
        }
        let Some(region) = self.regions.get(&a) else {
            return bad(img, 6);
        };
        let available = MAX_TOTAL - self.region_rects + region.len();
        let next = match op {
            "SetRectRgn" => {
                Region::single([b as i32, c as i32, d as i32, stack(img, cpu, 5)? as i32])
            }
            "GetRgnBox" => {
                if display::write_rect(img, b, region.bounds).is_err() {
                    return bad(img, 87);
                }
                return Ok(region.kind());
            }
            "GetRegionData" => return region.data(img, b as u32, c),
            "PtInRegion" => return Ok(region.contains(b as i32, c as i32) as u64),
            "RectInRegion" => {
                let Ok(rect) = display::read_rect(img, b) else {
                    return bad(img, 87);
                };
                return Ok(region.intersects(rect) as u64);
            }
            "EqualRgn" => {
                let Some(other) = self.regions.get(&b) else {
                    return bad(img, 6);
                };
                return Ok((region == other) as u64);
            }
            "OffsetRgn" => {
                return match self.regions.get_mut(&a).unwrap().offset(b as i32, c as i32) {
                    Some(kind) => Ok(kind),
                    None => bad(img, 87),
                };
            }
            "CombineRgn" => {
                let Some(first) = self.regions.get(&b) else {
                    return bad(img, 6);
                };
                match d as u32 {
                    5 => first.clone(),
                    mode @ 1..=4 => {
                        let Some(other) = self.regions.get(&c) else {
                            return bad(img, 6);
                        };
                        let Some(out) = Region::sweep(&first.rects, &other.rects, mode) else {
                            return bad(img, 8);
                        };
                        out
                    }
                    _ => return bad(img, 87),
                }
            }
            _ => return bad(img, 50),
        };
        if next.len() > available {
            return bad(img, 8);
        }
        let result = if op == "SetRectRgn" { 1 } else { next.kind() };
        self.region_rects = MAX_TOTAL - available + next.len();
        self.regions.insert(a, next);
        Ok(result)
    }

    pub(super) fn paint_region(
        &mut self,
        dc: Dc,
        id: u64,
        brush: Option<u64>,
        img: &mut Image,
    ) -> Result<u64> {
        let Some(region) = self.regions.get(&id) else {
            return bad(img, 6);
        };
        let paint = if let Some(handle) = brush {
            match self.brush(handle) {
                None => return bad(img, 6),
                Some(Brush::Hollow) => return Ok(1),
                Some(Brush::Solid(color)) => Some(if handle == DC_BRUSH {
                    dc.brush_color
                } else {
                    color
                }),
            }
        } else {
            None
        };
        let map = self.bitmaps.get_mut(dc.key()).unwrap();
        if map.mono && paint.is_some_and(|v| !matches!(v, 0 | WHITE)) {
            return bad(img, 50);
        }
        for &r in &region.rects {
            if let Some(color) = paint {
                map.fill(r, color);
            } else {
                let [l, t, r, b] = r;
                let left = l.clamp(0, map.w as i32) as usize;
                let right = r.clamp(0, map.w as i32) as usize;
                if left >= right {
                    continue;
                }
                for y in t.max(0)..b.min(map.h as i32) {
                    let row = y as usize * map.w;
                    for pixel in &mut map.pixels[row + left..row + right] {
                        *pixel ^= WHITE;
                    }
                }
            }
        }
        Ok(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_matches_independent_point_queries() {
        let mut seed = 8461u32;
        let mut operand = || {
            std::array::from_fn::<_, 7, _>(|_| {
                ordered(std::array::from_fn(|_| {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    (seed % 13) as i32 - 6
                }))
            })
        };
        for _ in 0..64 {
            let (a, b) = (operand(), operand());
            for mode in 1..=4 {
                let out = Region::sweep(&a, &b, mode).unwrap();
                assert_eq!(Region::sweep(&out.rects, &[], 2).unwrap(), out);
                for y in -7..=7 {
                    for x in -7..=7 {
                        let hit = |r: &[Rect]| {
                            r.iter()
                                .any(|&[l, t, u, v]| l <= x && x < u && t <= y && y < v)
                        };
                        let (p, q) = (hit(&a), hit(&b));
                        let expected = match mode {
                            1 => p && q,
                            2 => p || q,
                            3 => p != q,
                            _ => p && !q,
                        };
                        assert_eq!(out.contains(x, y), expected);
                        assert_eq!(out.intersects([x + 1, y + 1, x, y]), expected);
                    }
                }
            }
        }
    }

    #[test]
    fn canonical_bands_and_transactional_offsets() {
        let a = [[0, 1, 3, 2], [2, 0, 3, 1], [0, 0, 2, 1], [1, 0, 3, 2]];
        let mut r = Region::sweep(&a, &[], 2).unwrap();
        assert_eq!(r, Region::single([0, 0, 3, 2]));
        assert_eq!(r.offset(i32::MAX, -1), None);
        assert_eq!(r, Region::single([0, 0, 3, 2]));
        assert_eq!(r.offset(i32::MIN, 1), Some(2));
        let before = r.clone();
        assert_eq!(r.offset(-1, 0), None);
        assert_eq!(before, r);
    }

    #[test]
    fn bound_fragmentation() {
        let rows = (0..257)
            .map(|i| [0, 2 * i, 514, 2 * i + 1])
            .collect::<Vec<_>>();
        let cols = (0..257)
            .map(|i| [2 * i, 0, 2 * i + 1, 514])
            .collect::<Vec<_>>();
        assert_eq!(
            Region::sweep(&rows[..256], &cols[..256], 1).unwrap().len(),
            MAX_RECTS
        );
        assert!(Region::sweep(&rows, &cols, 1).is_none());
    }

    #[test]
    fn window_owns_shape_until_replaced_cleared_or_destroyed() {
        let mut g = Gdi::default();
        let mut img = crate::tests::vm(&[0xc3]).image;
        let first = g
            .create_region(&mut img, Region::single([1, 2, 8, 9]))
            .unwrap();
        let copy = g.create_region(&mut img, Region::default()).unwrap();
        assert_eq!(g.copy_shape(&mut img, 17, copy), Ok(0));
        assert!(g.set_shape(17, first));
        assert!(!g.delete(first));
        assert!(!g.set_shape(17, first));
        assert_eq!((g.objects, g.region_rects), (1, 1));
        assert_eq!(g.copy_shape(&mut img, 17, copy), Ok(2));
        assert_eq!(g.region_rects, 2);
        assert_eq!(g.regions.get_mut(&copy).unwrap().offset(20, 0), Some(2));
        assert!(g.in_shape(17, 1, 2));
        assert!(g.set_shape(17, copy));
        assert_eq!((g.objects, g.region_rects), (0, 1));
        assert!(!g.in_shape(17, 1, 2));
        assert!(g.set_shape(17, 0));
        assert!(g.window_regions.is_empty());
        assert_eq!(g.region_rects, 0);
        let last = g
            .create_region(&mut img, Region::single([0, 0, 2, 1]))
            .unwrap();
        assert!(g.set_shape(17, last));
        g.remove_window(17);
        assert!(g.window_regions.is_empty());
        assert_eq!((g.objects, g.region_rects), (0, 0));
    }

    #[test]
    fn region_handles_survive_wraparound() {
        let mut g = Gdi {
            next_gdi: u16::MAX,
            ..Default::default()
        };
        let id = g.allocate().unwrap();
        g.regions.insert(id, Region::single([0, 0, 1, 1]));
        g.region_rects = 1;
        g.objects = 1;
        g.next_gdi = u16::MAX;
        assert_ne!(g.allocate(), Some(id));
        assert!(g.delete(id));
        assert!(!g.delete(id));
        assert_eq!((g.objects, g.region_rects), (0, 0));
    }
}
