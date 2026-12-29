use super::*;

const BACK: u32 = 4;
const COMPLEX: u32 = 8;
const FLIP: u32 = 16;
const FRONT: u32 = 32;
const PRIMARY: u32 = 0x200;
const SYSTEM: u32 = 0x800;
const VIDEO: u32 = 0x4000;
const VISIBLE: u32 = 0x8000;
const LOCAL: u32 = 0x10000000;
const PIXEL_FORMAT: u64 = dd_error(145);
const NOT_FLIPPABLE: u64 = dd_error(582);

pub(super) fn interface(idx: usize) -> u64 {
    if idx == 1 { 0 } else { idx as u64 * 8 }
}

fn header_size(count: usize) -> u64 {
    (OBJECT_SIZE * count as u64).next_multiple_of(16)
}

fn desc_size(idx: usize) -> usize {
    if idx == 2 || idx == V7 { 136 } else { 120 }
}

fn descriptor(img: &mut Image, ptr: u64, size: usize) -> DdResult<&mut [u8]> {
    if word(read(img, ptr, 4)?, 0) as usize != size {
        return Err(INVALID);
    }
    output(img, ptr, size)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Format {
    Indexed,
    Rgb555,
    Rgb565,
    Bgr,
    Xrgb,
    Argb,
}

impl Format {
    pub(super) fn bytes(self) -> usize {
        match self {
            Self::Indexed => 1,
            Self::Rgb555 | Self::Rgb565 => 2,
            Self::Bgr => 3,
            Self::Xrgb | Self::Argb => 4,
        }
    }

    fn masks(self) -> [u32; 4] {
        match self {
            Self::Indexed => [0; 4],
            Self::Rgb555 => [0x7c00, 0x3e0, 0x1f, 0],
            Self::Rgb565 => [0xf800, 0x7e0, 0x1f, 0],
            Self::Bgr | Self::Xrgb => [0xff0000, 0xff00, 0xff, 0],
            Self::Argb => [0xff0000, 0xff00, 0xff, 0xff000000],
        }
    }

    fn parse(pf: &[u8]) -> DdResult<Self> {
        let flags = word(pf, 4);
        if word(pf, 0) != 32 || flags & !0x61 != 0 {
            return Err(PIXEL_FORMAT);
        }
        let format = match (word(pf, 12), flags) {
            (8, 0x20 | 0x60) => Self::Indexed,
            (16, 0x40) if word(pf, 16) == 0x7c00 => Self::Rgb555,
            (16, 0x40) => Self::Rgb565,
            (24, 0x40) => Self::Bgr,
            (32, 0x40) => Self::Xrgb,
            (32, 0x41) => Self::Argb,
            _ => return Err(PIXEL_FORMAT),
        };
        for (i, mask) in format.masks().into_iter().enumerate() {
            if mask != 0 && word(pf, 16 + 4 * i) != mask {
                return Err(PIXEL_FORMAT);
            }
        }
        Ok(format)
    }

    fn describe(self, out: &mut [u8]) {
        put(out, 0, 32);
        put(
            out,
            4,
            match self {
                Self::Indexed => 0x60,
                Self::Argb => 0x41,
                _ => 0x40,
            },
        );
        put(out, 8, 0);
        put(out, 12, self.bytes() as u32 * 8);
        for (i, mask) in self.masks().into_iter().enumerate() {
            put(out, 16 + 4 * i, mask);
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Mode {
    pub width: usize,
    pub height: usize,
    pub format: Format,
    pub hz: u32,
}

impl Default for Mode {
    fn default() -> Self {
        Self {
            width: DESKTOP_MODE.width as usize,
            height: DESKTOP_MODE.height as usize,
            format: Format::Xrgb,
            hz: DESKTOP_MODE.hz,
        }
    }
}

impl Mode {
    pub(super) fn new(w: u32, h: u32, bits: u32, hz: u32) -> DdResult<Self> {
        if !(1..=16384).contains(&w) || !(1..=16384).contains(&h) || hz > 1000 {
            return Err(dd_error(120));
        }
        let format = match bits {
            8 => Format::Indexed,
            15 => Format::Rgb555,
            16 => Format::Rgb565,
            24 => Format::Bgr,
            32 => Format::Xrgb,
            _ => return Err(dd_error(120)),
        };
        Ok(Self {
            width: w as usize,
            height: h as usize,
            format,
            hz: if hz == 0 { DESKTOP_MODE.hz } else { hz },
        })
    }

    fn pitch(self) -> usize {
        (self.width * self.format.bytes()).next_multiple_of(4)
    }

    fn write(self, out: &mut [u8], pitch: usize) {
        out.fill(0);
        put(out, 0, out.len() as u32);
        put(out, 4, 0x4100e);
        put(out, 8, self.height as u32);
        put(out, 12, self.width as u32);
        put(out, 16, pitch as u32);
        put(out, 24, self.hz);
        self.format.describe(&mut out[80..112]);
    }

    pub(super) fn describe(self, img: &mut Image, ptr: u64, idx: usize) -> DdResult<()> {
        self.write(descriptor(img, ptr, desc_size(idx))?, self.pitch());
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(super) struct Surface {
    pub owner: u64,
    pub root: u64,
    pub count: usize,
    pub caps: u32,
    pub mode: Mode,
    pub pitch: usize,
    pub pixels: u64,
    pub locked: bool,
    pub palette: u64,
    pub clipper: u64,
    pub keys: [Option<u32>; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Rect {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

impl Surface {
    pub(super) fn bytes(&self) -> usize {
        self.pitch * self.mode.height
    }

    pub(super) fn rect(&self, img: &Image, ptr: u64) -> DdResult<Rect> {
        if ptr == 0 {
            return Ok(Rect {
                x: 0,
                y: 0,
                w: self.mode.width,
                h: self.mode.height,
            });
        }
        let r = read(img, ptr, 16)?;
        let [x, y, right, bottom] = std::array::from_fn(|i| word(r, i * 4) as usize);
        if x >= right || y >= bottom || right > self.mode.width || bottom > self.mode.height {
            return Err(BAD_RECT);
        }
        Ok(Rect {
            x,
            y,
            w: right - x,
            h: bottom - y,
        })
    }

    fn describe(&self, out: &mut [u8], addr: u64) {
        self.mode.write(out, self.pitch);
        let mut flags = 0x100f;
        if self.caps & FLIP != 0 {
            flags |= 0x20;
            if self.caps & FRONT != 0 {
                put(out, 20, self.count as u32 - 1);
            }
        }
        for (i, key) in self.keys.iter().enumerate() {
            if let Some(value) = *key {
                flags |= [0x4000, 0x10000][i];
                put(out, 56 + 16 * i, value);
                put(out, 60 + 16 * i, value);
            }
        }
        put(out, 4, flags);
        put(out, 24, 0);
        out[40..48].copy_from_slice(&addr.to_le_bytes());
        put(out, 112, self.caps);
    }
}

impl System {
    pub(super) fn dd_modes(
        &mut self,
        img: &mut Image,
        idx: usize,
        filter: u64,
        context: u64,
        proc: u64,
        flags: u32,
    ) -> DdResult<u64> {
        if !windows::proc_valid(img, proc) {
            return Err(INVALID);
        }
        let size = desc_size(idx);
        let filter = if filter == 0 {
            [0; 5]
        } else {
            let input = read(img, filter, size)?;
            if word(input, 0) as usize != size {
                return Err(INVALID);
            }
            [4, 12, 8, 92, 24].map(|i| word(input, i))
        };
        let current = self.ddraw.mode;
        let mut sizes = vec![(current.width, current.height)];
        for size in [
            (DESKTOP_MODE.width as usize, DESKTOP_MODE.height as usize),
            (640, 480),
            (800, 600),
            (1024, 768),
            (1280, 720),
        ] {
            if !sizes.contains(&size) {
                sizes.push(size);
            }
        }
        let slot = usize::from(size == 136);
        if self.ddraw.modes[slot] == 0 {
            self.ddraw.modes[slot] = self.alloc(img, 6 * 3 * size as u64).map_err(|_| OOM)?;
        }
        let mut calls = Vec::new();
        for (i, format) in [Format::Xrgb, Format::Rgb565, Format::Indexed]
            .into_iter()
            .enumerate()
        {
            for (j, &(width, height)) in sizes.iter().enumerate() {
                if filter[0] & 4 != 0 && filter[1] != width as u32
                    || filter[0] & 2 != 0 && filter[2] != height as u32
                    || filter[0] & 0x1000 != 0 && filter[3] != format.bytes() as u32 * 8
                    || filter[0] & 0x40000 != 0 && filter[4] != current.hz
                {
                    continue;
                }
                let mode = Mode {
                    width,
                    height,
                    format,
                    hz: if flags & 1 != 0 { current.hz } else { 0 },
                };
                let ptr = self.ddraw.modes[slot] + ((i * 6 + j) * size) as u64;
                mode.write(output(img, ptr, size)?, mode.pitch());
                calls.push(Call {
                    proc,
                    args: [ptr, context, 0, 0],
                });
            }
        }
        if !calls.is_empty() {
            self.windows.pending = Some(Callback::Enumerate(calls));
        }
        Ok(0)
    }

    pub(super) fn dd_create_surface(
        &mut self,
        img: &mut Image,
        base: u64,
        idx: usize,
        desc: u64,
        out: u64,
    ) -> DdResult<u64> {
        let input = read(img, desc, desc_size(idx))?;
        if word(input, 0) as usize != input.len() {
            return Err(INVALID);
        }
        let flags = word(input, 4);
        let mut caps = word(input, 112);
        let primary = caps & PRIMARY != 0;
        let flip = caps & FLIP != 0;
        let external = flags & 0x800 != 0;
        let backs = word(input, 20) as usize;
        if caps & (FRONT | BACK) != 0
            || caps & (SYSTEM | VIDEO) == SYSTEM | VIDEO
            || flip != (caps & COMPLEX != 0)
            || flip != (flags & 0x20 != 0)
            || flip && backs == 0
            || external && (caps & SYSTEM == 0 || flip)
            || flags & 0x20000 != 0
        {
            return Err(INVALID_CAPS);
        }
        if caps & !(0x40 | PRIMARY | FLIP | COMPLEX | SYSTEM | VIDEO | LOCAL) != 0
            || input.len() == 136 && word(input, 116) != 0
        {
            return Err(UNSUPPORTED);
        }
        if primary {
            if matches!(self.ddraw.objects[&base].kind, Kind::Draw { primary, .. } if primary != 0)
            {
                return Err(dd_error(564));
            }
            if flip && self.ddraw.exclusive != base {
                return Err(NO_EXCLUSIVE);
            }
            caps |= VISIBLE;
        }
        if caps & SYSTEM == 0 {
            caps |= VIDEO | LOCAL;
        }
        if flip {
            caps |= FRONT;
        }
        let mut mode = self.ddraw.mode;
        if flags & 6 == 6 {
            mode.width = word(input, 12) as usize;
            mode.height = word(input, 8) as usize;
            if mode.width == 0 || mode.height == 0 {
                return Err(INVALID);
            }
            if mode.width > 16384 || mode.height > 16384 {
                return Err(dd_error(480));
            }
        } else if !primary {
            return Err(INVALID);
        }
        if flags & 0x1000 != 0 {
            mode.format = Format::parse(&input[80..112])?;
        }
        let mut keys = [None; 2];
        for (i, key) in keys.iter_mut().enumerate() {
            if flags & [0x4000, 0x10000][i] != 0 {
                let low = word(input, 56 + i * 16);
                if low != word(input, 60 + i * 16) {
                    return Err(dd_error(220));
                }
                *key = Some(low);
            }
        }
        let mut pitch = mode.pitch();
        let user_pixels = if external {
            pitch = word(input, 16) as usize;
            if idx < 2
                || flags & 8 == 0
                || !pitch.is_multiple_of(4)
                || pitch < mode.width * mode.format.bytes()
                || pitch * mode.height > VIDEO_MEMORY
            {
                return Err(INVALID);
            }
            let addr = u64::from_le_bytes(input[40..48].try_into().unwrap());
            img.writable(addr, pitch * mode.height)
                .map_err(|_| INVALID)?;
            addr
        } else {
            0
        };
        let count = if flip { backs + 1 } else { 1 };
        if count > 16 || self.ddraw.objects.len() + count > 4096 {
            return Err(OOM);
        }
        let stride = pitch * mode.height;
        let total = if external { 0 } else { stride * count };
        if caps & VIDEO != 0 && total > VIDEO_MEMORY - self.ddraw.video_bytes {
            return Err(dd_error(380));
        }
        if total > VIDEO_MEMORY {
            return Err(OOM);
        }
        let table = self.dd_table(img, 1)?;
        let header = header_size(count);
        let root = self.alloc(img, header + total as u64).map_err(|_| OOM)?;
        let owner = base + idx as u64 * 8;
        for i in 0..count {
            let id = root + OBJECT_SIZE * i as u64;
            for j in 0..SURFACE.len() {
                pointer(img, id + 8 * j as u64, table)?;
            }
            let pixels = if external {
                user_pixels
            } else {
                root + header + (stride * i) as u64
            };
            let caps = if i == 0 {
                caps
            } else {
                (caps & !(FRONT | PRIMARY | VISIBLE)) | if i == 1 { BACK } else { 0 }
            };
            let surface = Surface {
                owner,
                root,
                count,
                caps,
                mode,
                pitch,
                pixels,
                locked: false,
                palette: 0,
                clipper: 0,
                keys,
            };
            self.ddraw.objects.insert(
                id,
                Object {
                    refs: [0; 5],
                    kind: Kind::Surface(surface),
                },
            );
        }
        if caps & VIDEO != 0 {
            self.ddraw.video_bytes += total;
        }
        if primary
            && let Kind::Draw { primary, .. } = &mut self.ddraw.objects.get_mut(&base).unwrap().kind
        {
            *primary = root;
        }
        self.ddraw.add_ref(base, idx);
        self.ddraw.return_ref(img, out, root + interface(idx))
    }

    pub(super) fn dd_destroy_chain(&mut self, root: Surface) -> DdResult<()> {
        if root.caps & VIDEO != 0 {
            self.ddraw.video_bytes -= root.bytes() * root.count;
        }
        if root.caps & PRIMARY != 0 {
            let (owner, _) = self.ddraw.lookup(root.owner)?;
            if let Kind::Draw { primary, .. } =
                &mut self.ddraw.objects.get_mut(&owner).unwrap().kind
            {
                *primary = 0;
            }
        }
        for i in 0..root.count {
            let item = if i == 0 {
                root
            } else {
                let obj = self
                    .ddraw
                    .objects
                    .remove(&(root.root + OBJECT_SIZE * i as u64))
                    .unwrap();
                let Kind::Surface(s) = obj.kind else {
                    unreachable!()
                };
                s
            };
            for child in [item.palette, item.clipper] {
                if child != 0 {
                    self.dd_release(child)?;
                }
            }
        }
        self.dd_release(root.owner)?;
        Ok(())
    }

    pub(super) fn dd_gdi_surface(
        &mut self,
        img: &mut Image,
        primary: u64,
        idx: usize,
        out: Option<u64>,
    ) -> DdResult<u64> {
        if let Some(ptr) = out {
            pointer(img, ptr, 0)?;
        }
        if primary == 0 {
            return Err(NOT_FOUND);
        }
        let front = *self.ddraw.surface(primary)?;
        // GDI follows the original pixel allocation as Flip rotates the buffers.
        let mut gdi = primary;
        if front.count > 1 {
            let pixels = primary + header_size(front.count);
            for i in 0..front.count {
                let id = primary + OBJECT_SIZE * i as u64;
                if self.ddraw.surface(id)?.pixels == pixels {
                    gdi = id;
                    break;
                }
            }
        }
        match out {
            Some(ptr) => self.ddraw.return_ref(img, ptr, gdi + interface(idx)),
            None if front.count == 1 => Err(NOT_FLIPPABLE),
            None if gdi == primary => Ok(0),
            None => self.dd_flip(primary, gdi, front),
        }
    }

    fn dd_flip(&mut self, base: u64, src: u64, s: Surface) -> DdResult<u64> {
        if s.caps & (FRONT | FLIP) != FRONT | FLIP {
            return Err(NOT_FLIPPABLE);
        }
        if s.caps & PRIMARY != 0 && self.ddraw.lookup(s.owner)?.0 != self.ddraw.exclusive {
            return Err(NO_EXCLUSIVE);
        }
        let mut addrs = [0; 16];
        for (i, addr) in addrs[..s.count].iter_mut().enumerate() {
            let item = self.ddraw.surface(base + OBJECT_SIZE * i as u64)?;
            if item.locked {
                return Err(BUSY);
            }
            *addr = item.pixels;
        }
        if src == 0 {
            addrs[..s.count].rotate_left(1);
        } else {
            let (target, _) = self.ddraw.lookup(src).map_err(|_| NOT_FLIPPABLE)?;
            if !(base + OBJECT_SIZE..base + s.count as u64 * OBJECT_SIZE).contains(&target) {
                return Err(NOT_FLIPPABLE);
            }
            addrs.swap(0, ((target - base) / OBJECT_SIZE) as usize);
        }
        for (i, addr) in addrs[..s.count].iter().enumerate() {
            self.ddraw.surface_mut(base + OBJECT_SIZE * i as u64).pixels = *addr;
        }
        Ok(0)
    }

    pub(super) fn dd_surface_call(
        &mut self,
        name: &str,
        cpu: &Cpu,
        img: &mut Image,
        base: u64,
        idx: usize,
    ) -> DdResult<u64> {
        let [b, c] = [cpu.gpr[2], cpu.gpr[8]];
        let s = *self.ddraw.surface(base)?;
        let size = desc_size(idx);
        match name {
            "GetSurfaceDesc" => s.describe(descriptor(img, b, size)?, 0),
            "GetCaps" => {
                let data = output(img, b, if size == 136 { 16 } else { 4 })?;
                data.fill(0);
                put(data, 0, s.caps);
            }
            "GetPixelFormat" => s.mode.format.describe(descriptor(img, b, 32)?),
            "GetDDInterface" => return self.ddraw.return_ref(img, b, s.owner),
            "Lock" => {
                let desc_len = word(read(img, c, 4)?, 0) as usize;
                if !matches!(desc_len, 120 | 136) {
                    return Err(INVALID);
                }
                output(img, c, desc_len)?[40..48].fill(0);
                let rect = s.rect(img, b).map_err(|_| INVALID)?;
                if s.locked {
                    return Err(BUSY);
                }
                img.writable(s.pixels, s.bytes()).map_err(|_| INVALID)?;
                let addr = s.pixels + (s.pitch * rect.y + s.mode.format.bytes() * rect.x) as u64;
                s.describe(output(img, c, desc_len)?, addr);
                self.ddraw.surface_mut(base).locked = true;
            }
            "Unlock" => {
                if !s.locked {
                    return Err(dd_error(584));
                }
                self.ddraw.surface_mut(base).locked = false;
            }
            "Blt" | "BltFast" => {
                return self
                    .ddraw
                    .blit(&self.windows, img, cpu, s, name == "BltFast");
            }
            "GetBltStatus" | "GetFlipStatus" => {
                if !matches!(b as u32, 1 | 2) {
                    return Err(INVALID);
                }
                if s.locked {
                    return Err(BUSY);
                }
            }
            "GetAttachedSurface" => {
                pointer(img, c, 0)?;
                if s.count == 1 {
                    return Err(NOT_FOUND);
                }
                let query = read(img, b, if idx == V7 { 16 } else { 4 })?;
                let requested = word(query, 0);
                let next = s.root + (base - s.root + OBJECT_SIZE) % (s.count as u64 * OBJECT_SIZE);
                if self.ddraw.surface(next)?.caps & requested != requested
                    || idx == V7 && word(query, 4) != 0
                {
                    return Err(NOT_FOUND);
                }
                return self.ddraw.return_ref(img, c, next + idx as u64 * 8);
            }
            "Flip" => return self.dd_flip(base, b, s),
            "SetColorKey" | "GetColorKey" => {
                let key = match b as u32 & !1 {
                    2 => 0,
                    8 => 1,
                    _ => return Err(INVALID),
                };
                if name == "GetColorKey" {
                    let value = s.keys[key].ok_or(dd_error(215))?;
                    pointer(img, c, u64::from(value) * 0x100000001)?;
                } else {
                    self.ddraw.surface_mut(base).keys[key] = if c == 0 {
                        None
                    } else {
                        let data = read(img, c, 8)?;
                        if b & 1 != 0 && word(data, 0) != word(data, 4) {
                            return Err(dd_error(220));
                        }
                        Some(word(data, 0))
                    };
                }
            }
            "GetClipper" => {
                pointer(img, b, 0)?;
                if s.clipper == 0 {
                    return Err(dd_error(568));
                }
                return self.ddraw.return_ref(img, b, s.clipper);
            }
            "SetClipper" => {
                if b != 0 {
                    if !matches!(
                        self.ddraw.objects.get(&b),
                        Some(Object {
                            kind: Kind::Clipper(_),
                            ..
                        })
                    ) {
                        return Err(INVALID);
                    }
                    self.ddraw.add_ref(b, 0);
                }
                if s.clipper != 0 {
                    self.dd_release(s.clipper)?;
                }
                self.ddraw.surface_mut(base).clipper = b;
            }
            "GetPalette" => {
                pointer(img, b, 0)?;
                if s.palette == 0 {
                    return Err(NO_PALETTE);
                }
                return self.ddraw.return_ref(img, b, s.palette);
            }
            "SetPalette" => {
                if s.mode.format != Format::Indexed {
                    return Err(PIXEL_FORMAT);
                }
                if b != 0 {
                    let Some(Object {
                        kind: Kind::Palette(p),
                        ..
                    }) = self.ddraw.objects.get(&b)
                    else {
                        return Err(INVALID);
                    };
                    if p.flags & 0x400 != 0 {
                        return Err(dd_error(592));
                    }
                    self.ddraw.add_ref(b, 0);
                }
                if s.palette != 0 {
                    self.dd_release(s.palette)?;
                }
                self.ddraw.surface_mut(base).palette = b;
            }
            "IsLost" | "Restore" => (),
            _ => return Err(UNSUPPORTED),
        }
        Ok(0)
    }
}
