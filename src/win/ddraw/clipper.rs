use super::*;

const BAD_LIST: u64 = dd_error(110);
const NO_LIST: u64 = dd_error(205);
const MAX_INPUT: usize = 1024;
const MAX_RECTS: usize = 16384;
pub(super) type Bounds = [i32; 4];

pub(super) fn bounds(data: &[u8]) -> Bounds {
    std::array::from_fn(|i| word(data, 4 * i) as i32)
}

fn write_bounds(data: &mut [u8], r: Bounds) {
    for (i, v) in r.into_iter().enumerate() {
        put(data, 4 * i, v as u32);
    }
}

pub(super) fn intersect(a: Bounds, b: Bounds) -> Option<Bounds> {
    let rect = [
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ];
    (rect[0] < rect[2] && rect[1] < rect[3]).then_some(rect)
}

// RGNDATA contains non-overlapping horizontal bands, even when input spans overlap.
fn normalize(data: &[u8]) -> DdResult<Vec<Bounds>> {
    let mut input = Vec::with_capacity(data.len() / 16);
    for raw in data.as_chunks::<16>().0 {
        let r = bounds(raw);
        if r[0] >= r[2] || r[1] >= r[3] {
            return Err(BAD_LIST);
        }
        input.push(r);
    }
    // Bits follow x order, so each band only visits the rectangles crossing it.
    // Toggling both edges handles coincident boundaries and duplicate rectangles.
    input.sort_unstable();
    let mut events = Vec::with_capacity(input.len() * 2);
    let mut rightmost = [i32::MIN; MAX_INPUT.div_ceil(64)];
    for (i, r) in input.iter().enumerate() {
        rightmost[i / 64] = rightmost[i / 64].max(r[2]);
        events.extend([(r[1], i), (r[3], i)]);
    }
    events.sort_unstable_by_key(|&(y, _)| y);
    let mut active = [0u64; MAX_INPUT.div_ceil(64)];
    let mut out: Vec<Bounds> = Vec::new();
    let mut last = 0;
    let mut band: Vec<Bounds> = Vec::new();
    for pair in events.windows(2) {
        let (top, i) = pair[0];
        let bottom = pair[1].0;
        active[i / 64] ^= 1 << (i % 64);
        if top == bottom {
            continue;
        }
        band.clear();
        for (group, &bits) in active[..input.len().div_ceil(64)].iter().enumerate() {
            // Later intervals start no further left. Skip a whole group
            // when even its widest extent is already covered.
            if bits == 0 || band.last().is_some_and(|prev| prev[2] >= rightmost[group]) {
                continue;
            }
            let mut mask = bits;
            while mask != 0 {
                let [left, _, right, _] = input[group * 64 + mask.trailing_zeros() as usize];
                mask &= mask - 1;
                if let Some(prev) = band.last_mut()
                    && left <= prev[2]
                {
                    prev[2] = prev[2].max(right);
                } else {
                    band.push([left, top, right, bottom]);
                }
            }
        }
        if out.len() - last == band.len()
            && out[last..]
                .iter()
                .zip(&band)
                .all(|(a, b)| a[0] == b[0] && a[2] == b[2] && a[3] == b[1])
        {
            for r in &mut out[last..] {
                r[3] = bottom;
            }
        } else {
            if out.len() + band.len() > MAX_RECTS {
                return Err(OOM);
            }
            last = out.len();
            out.extend_from_slice(&band);
        }
    }
    Ok(out)
}

pub(super) enum Areas<'a> {
    Single(Bounds),
    List(&'a [Bounds]),
}

impl Areas<'_> {
    pub(super) fn rects(&self) -> &[Bounds] {
        match self {
            Self::Single(r) => std::slice::from_ref(r),
            Self::List(list) => list,
        }
    }
}

#[derive(Default)]
pub(super) struct Clipper {
    window: u64,
    region: Option<Vec<Bounds>>,
    changed: bool,
    last: Option<Bounds>,
}

impl Clipper {
    fn areas(&self, windows: &windows::Windows) -> DdResult<Areas<'_>> {
        if self.window != 0 {
            return windows
                .surface_rect(self.window)
                .map(Areas::Single)
                .ok_or(0x80004005);
        }
        self.region.as_deref().map(Areas::List).ok_or(NO_LIST)
    }

    fn set_list(&mut self, img: &Image, ptr: u64, flags: u32) -> DdResult<u64> {
        if self.window != 0 {
            return Err(dd_error(567));
        }
        if flags != 0 {
            return Err(INVALID);
        }
        let next = if ptr == 0 {
            None
        } else {
            let head = read(img, ptr, 32)?;
            let count = word(head, 8) as usize;
            if word(head, 0) != 32
                || word(head, 4) != 1
                || count > MAX_INPUT
                || word(head, 12) as usize != 16 * count
            {
                return Err(BAD_LIST);
            }
            let raw = read(img, ptr, 32 + count * 16)?;
            Some(normalize(&raw[32..])?)
        };
        self.changed |= self.region != next;
        self.region = next;
        Ok(0)
    }

    fn get_list(
        &self,
        img: &mut Image,
        windows: &windows::Windows,
        rect: u64,
        out: u64,
        size: u64,
    ) -> DdResult<u64> {
        let filter = if rect != 0 {
            Some(bounds(read(img, rect, 16)?))
        } else {
            None
        };
        let areas = self.areas(windows)?;
        let rects = || {
            areas.rects().iter().copied().filter_map(|r| match filter {
                Some(f) => intersect(f, r),
                None => Some(r),
            })
        };
        let n = rects().count();
        let bytes = 32 + n * 16;
        let available = word(read(img, size, 4)?, 0) as usize;
        scalar(img, size, bytes as u32)?;
        if out == 0 {
            return Ok(0);
        }
        if available < bytes {
            return Err(dd_error(566));
        }
        let dst = output(img, out, bytes)?;
        put(dst, 0, 32);
        put(dst, 4, 1);
        put(dst, 8, n as u32);
        put(dst, 12, (n * 16) as u32);
        let mut union = [0; 4];
        for (i, r) in rects().enumerate() {
            write_bounds(&mut dst[32 + i * 16..], r);
            union = if i == 0 {
                r
            } else {
                [
                    union[0].min(r[0]),
                    union[1].min(r[1]),
                    union[2].max(r[2]),
                    union[3].max(r[3]),
                ]
            };
        }
        write_bounds(&mut dst[16..32], union);
        Ok(0)
    }

    pub(super) fn method(
        &mut self,
        name: &str,
        cpu: &Cpu,
        img: &mut Image,
        windows: &windows::Windows,
    ) -> DdResult<u64> {
        let [b, c, d] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        match name {
            "SetHWnd" => {
                if b as u32 != 0 {
                    return Err(INVALID);
                }
                self.changed |= self.window != c;
                self.window = c;
            }
            "GetHWnd" => pointer(img, b, self.window)?,
            "SetClipList" => return self.set_list(img, b, c as u32),
            "GetClipList" => return self.get_list(img, windows, b, c, d),
            "IsClipListChanged" => {
                let now = windows.surface_rect(self.window);
                scalar(img, b, u32::from(self.changed || self.last != now))?;
                self.changed = false;
                self.last = now;
            }
            _ => return Err(UNSUPPORTED),
        }
        Ok(0)
    }
}

impl State {
    pub(super) fn areas(
        &self,
        windows: &windows::Windows,
        dst: Surface,
        full: Bounds,
    ) -> DdResult<Areas<'_>> {
        if dst.clipper == 0 {
            return Ok(Areas::Single(full));
        }
        let Some(Object {
            kind: Kind::Clipper(clip),
            ..
        }) = self.objects.get(&dst.clipper)
        else {
            return Err(INVALID);
        };
        if clip.window != 0 && self.exclusive != 0 && self.lookup(dst.owner)?.0 == self.exclusive {
            return Ok(Areas::Single(full));
        }
        clip.areas(windows)
    }
}

impl System {
    pub(super) fn dd_clipper(
        &mut self,
        img: &mut Image,
        flags: u32,
        out: u64,
        outer: u64,
    ) -> DdResult<u64> {
        pointer(img, out, 0)?;
        if outer != 0 {
            return Err(NO_AGGREGATION);
        }
        if flags != 0 {
            return Err(INVALID);
        }
        self.dd_object(img, Kind::Clipper(Clipper::default()), 3, 0, out)
    }
}

#[test]
fn clipper_keeps_overlapping_bands_across_mask_words() {
    let mut raw = Vec::new();
    for rect in
        std::iter::repeat_n([0, 0, 10, 2], 65).chain([[1, 1, 12, 3], [1, 3, 12, 4], [1, 5, 12, 6]])
    {
        let mut bytes = [0; 16];
        write_bounds(&mut bytes, rect);
        raw.extend(bytes);
    }
    assert_eq!(
        normalize(&raw).unwrap(),
        [[0, 0, 10, 1], [0, 1, 12, 2], [1, 2, 12, 4], [1, 5, 12, 6]]
    );
}
