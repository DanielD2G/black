use super::*;

mod bitmap;
mod dib;
mod font;
mod region;
mod section;
mod stretch;
mod text;
use bitmap::{Bitmap, Surfaces};
use stretch::StretchMode;

const WHITE: u32 = 0xffffff;
const INVALID: u64 = u32::MAX as u64;
const STOCK: u64 = 0xed_0000;
const DC_BRUSH: u64 = STOCK + 18;
const SYSTEM_BRUSH: u64 = STOCK + 256;
const SYSTEM_FONT: u64 = STOCK + 13;
const OBJECT: u64 = 0xeb_0000;
const DEFAULT_BITMAP: u64 = 0xec_0000;

enum Brush {
    Solid(u32),
    Hollow,
}

fn system_color(index: u32) -> Option<u32> {
    Some(match index {
        0 | 4 | 10 | 11 | 15 | 19 | 22 | 30 => 0xc8d0d4,
        1 => 0xa56e3a,
        2 | 13 | 29 => 0x6a240a,
        3 | 12 | 16 | 17 => 0x808080,
        5 | 9 | 14 | 20 => WHITE,
        6 | 7 | 8 | 18 | 23 => 0,
        21 => 0x404040,
        24 => 0xe1ffff,
        25 => 0xb5b5b5,
        26 => 0xc80000,
        27 => 0xf0caa6,
        28 => 0xc0c0c0,
        _ => return None,
    })
}

#[derive(Clone, Copy, PartialEq)]
enum Target {
    Display,
    Window(u64),
    Memory(u64),
}

#[derive(Clone, Copy)]
struct Dc {
    target: Target,
    font: u64,
    brush: u64,
    brush_color: u32,
    brush_origin: [i32; 2],
    stretch: StretchMode,
    foreground: u32,
    background: u32,
    mode: u32,
}

impl Dc {
    fn new(target: Target) -> Self {
        Self {
            target,
            font: SYSTEM_FONT,
            brush: STOCK,
            brush_color: WHITE,
            brush_origin: [0; 2],
            stretch: StretchMode::BlackOnWhite,
            foreground: 0,
            background: WHITE,
            mode: 2,
        }
    }

    fn key(self) -> u64 {
        match self.target {
            Target::Display | Target::Window(0) => DESKTOP_HWND,
            Target::Memory(id) | Target::Window(id) => id,
        }
    }
}

#[derive(Default)]
pub(super) struct Gdi {
    dc: BTreeMap<u64, Dc>,
    sections: BTreeMap<u64, section::Section>,
    gamma: Option<Box<[u8; 1536]>>,
    next_dc: u16,
    next_gdi: u16,
    brushes: BTreeMap<u64, u32>,
    fonts: BTreeMap<u64, [u8; 92]>,
    bitmaps: Surfaces,
    #[cfg(target_os = "android")]
    gl_front: Option<(u64, crate::win::wgl::Front)>,
    regions: BTreeMap<u64, region::Region>,
    window_regions: BTreeMap<u64, region::Region>,
    region_rects: usize,
    objects: usize,
    text: text::Cache,
}

fn stock_font(id: u64) -> bool {
    matches!(id.wrapping_sub(STOCK), 10..=14 | 16 | 17)
}
fn default_bitmap(dc: u64) -> u64 {
    DEFAULT_BITMAP + (dc & 0xffff)
}

impl Gdi {
    fn open(&mut self, target: Target) -> Option<u64> {
        if self.dc.len() >= 256 {
            return None;
        }
        let id = loop {
            self.next_dc = self.next_dc.wrapping_add(1);
            let dc = 0xcc_0000 + self.next_dc as u64;
            if !self.dc.contains_key(&dc) {
                break dc;
            }
        };
        let target = if matches!(target, Target::Memory(_)) {
            let bitmap = default_bitmap(id);
            if !self.bitmaps.ensure(bitmap, 1, 1, true) {
                return None;
            }
            Target::Memory(bitmap)
        } else {
            target
        };
        self.dc.insert(id, Dc::new(target));
        Some(id)
    }

    pub(super) fn window_dc(&mut self, hwnd: u64) -> Option<u64> {
        self.open(Target::Window(hwnd))
    }
    pub(super) fn display_dc(&mut self) -> Option<u64> {
        self.open(Target::Display)
    }
    pub(super) fn window_from_dc(&self, id: u64) -> Option<u64> {
        let dc = *self.dc.get(&id)?;
        matches!(dc.target, Target::Window(_)).then(|| dc.key())
    }

    pub(super) fn has_dc(&self, dc: u64) -> bool {
        self.dc.contains_key(&dc)
    }
    pub(super) fn release(&mut self, hwnd: u64, dc: u64) -> bool {
        if !self
            .dc
            .get(&dc)
            .is_some_and(|d| d.target == Target::Window(hwnd))
        {
            return false;
        }
        self.dc.remove(&dc);
        true
    }
    pub(super) fn remove_window(&mut self, hwnd: u64) {
        #[cfg(target_os = "android")]
        if self.gl_front.as_ref().is_some_and(|(id, _)| *id == hwnd) {
            self.gl_front = None;
        }
        self.dc.retain(|_, dc| dc.target != Target::Window(hwnd));
        self.bitmaps.remove(hwnd);
        self.clear_shape(hwnd);
    }
    fn brush(&self, id: u64) -> Option<Brush> {
        let color = match id.wrapping_sub(STOCK) {
            0 | 18 => WHITE,
            1 => 0xc0c0c0,
            2 => 0x808080,
            3 => 0x404040,
            4 => 0,
            5 => return Some(Brush::Hollow),
            256..=286 => system_color((id - SYSTEM_BRUSH) as u32)?,
            _ => *self.brushes.get(&id)?,
        };
        Some(Brush::Solid(color))
    }
    fn paint(&mut self, dc: Dc, rect: [i32; 4], brush: u64, img: &mut Image) -> Result<u64> {
        let Some(color) = self.brush(brush) else {
            return bad(img, 6);
        };
        if let Brush::Solid(color) = color {
            let color = if brush == DC_BRUSH {
                dc.brush_color
            } else {
                color
            };
            let map = self.bitmaps.get_mut(dc.key()).unwrap();
            if map.mono && !matches!(color, 0 | WHITE) {
                return bad(img, 50);
            }
            map.fill(rect, color);
        }
        Ok(1)
    }
    fn allocate(&mut self) -> Option<u64> {
        if self.objects >= 4096 {
            return None;
        }
        loop {
            self.next_gdi = self.next_gdi.wrapping_add(1);
            let id = OBJECT + self.next_gdi as u64;
            if !self.fonts.contains_key(&id)
                && !self.brushes.contains_key(&id)
                && !self.regions.contains_key(&id)
                && self.bitmaps.get(id).is_none()
            {
                return Some(id);
            }
        }
    }
    fn select(&mut self, dc: u64, handle: u64) -> u64 {
        let Some(&old) = self.dc.get(&dc) else {
            return 0;
        };
        if self.brush(handle).is_some() {
            return std::mem::replace(&mut self.dc.get_mut(&dc).unwrap().brush, handle);
        }
        if self.fonts.contains_key(&handle) || stock_font(handle) {
            return std::mem::replace(&mut self.dc.get_mut(&dc).unwrap().font, handle);
        }
        let Target::Memory(bitmap) = old.target else {
            return 0;
        };
        if handle == bitmap {
            return bitmap;
        }
        if !(handle == default_bitmap(dc) || (OBJECT..DEFAULT_BITMAP).contains(&handle))
            || self.bitmaps.get(handle).is_none()
            || self.dc.values().any(|d| d.target == Target::Memory(handle))
        {
            return 0;
        }
        self.dc.get_mut(&dc).unwrap().target = Target::Memory(handle);
        bitmap
    }
    fn delete(&mut self, id: u64) -> bool {
        if ((STOCK..=STOCK + 19).contains(&id) && id != STOCK + 9)
            || (SYSTEM_BRUSH..=SYSTEM_BRUSH + 30).contains(&id)
        {
            return true;
        }
        if !(OBJECT..DEFAULT_BITMAP).contains(&id)
            || self
                .dc
                .values()
                .any(|d| d.font == id || d.brush == id || d.target == Target::Memory(id))
        {
            return false;
        }
        if let Some(region) = self.regions.remove(&id) {
            self.region_rects -= region.len();
            self.objects -= 1;
            return true;
        }
        if self.fonts.remove(&id).is_some()
            || self.brushes.remove(&id).is_some()
            || self.bitmaps.remove(id)
        {
            self.objects -= 1;
            return true;
        }
        false
    }
    fn object(&self, img: &mut Image, id: u64, cap: u32, dst: u64, ansi: bool) -> Result<u64> {
        let mut bytes = [0; 92];
        let word = crate::wow::word() as usize;
        let size = if let Some(brush) = self.brush(id) {
            match brush {
                Brush::Hollow => bytes[0] = 1,
                Brush::Solid(color) => bytes[4..8].copy_from_slice(&color.to_le_bytes()),
            }
            let size = 8 + word;
            if dst == 0 {
                size
            } else {
                (cap as usize).min(size)
            }
        } else if let Some(font) = self.fonts.get(&id) {
            bytes = *font;
            92
        } else if stock_font(id) {
            bytes = text::default_font();
            92
        } else if (OBJECT..STOCK).contains(&id)
            && let Some(map) = self.bitmaps.get(id)
        {
            let pitch = if map.mono {
                map.w.div_ceil(16) * 2
            } else {
                map.w * 4
            };
            for (field, value) in bytes[4..16]
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip([map.w, map.h, pitch])
            {
                field.copy_from_slice(&(value as u32).to_le_bytes());
            }
            bytes[16] = 1;
            bytes[18] = if map.mono { 1 } else { 32 };
            let bits = 20usize.next_multiple_of(word);
            if let Some(section) = self.sections.get(&id) {
                bytes[12..16].copy_from_slice(&(section.pitch as u32).to_le_bytes());
                bytes[18] = section.bits as u8;
                bytes[bits..bits + word].copy_from_slice(&section.addr.to_le_bytes()[..word]);
            }
            bits + word
        } else {
            return bad(img, 6);
        };
        let size = if ansi && size == 92 {
            for i in 0..32 {
                let offset = 28 + i * 2;
                let unit = u16::from_le_bytes([bytes[offset], bytes[offset + 1]]);
                bytes[28 + i] = cp1252_encode(unit).unwrap_or(b'?');
                if unit == 0 {
                    bytes[29 + i..60].fill(0);
                    break;
                }
            }
            if dst == 0 { 60 } else { (cap as usize).min(60) }
        } else {
            size
        };
        if dst != 0 {
            if (cap as usize) < size {
                return bad(img, 122);
            }
            let Ok(p) = img.writable(dst, size) else {
                return bad(img, 87);
            };
            img.mem[p..p + size].copy_from_slice(&bytes[..size]);
        }
        Ok(size as u64)
    }
}

impl Windows {
    // The display rotates its slots. Before another window can reuse them,
    // or before a GDI operation, retain the front pixels in the window DC.
    #[cfg(target_os = "android")]
    pub(in crate::win) fn sync_front(&mut self, replacing: Option<u64>) -> bool {
        if let Some((key, image)) = &self.gdi.gl_front {
            if replacing == Some(*key) {
                return true;
            }
            if let Some(map) = self.gdi.bitmaps.get_mut(*key)
                && !image.read(&mut map.pixels, map.w, map.h)
            {
                return false;
            }
            self.gdi.gl_front = None;
        }
        true
    }

    #[cfg(target_os = "android")]
    pub(in crate::win) fn set_front(&mut self, key: u64, image: Option<crate::win::wgl::Front>) {
        self.gdi.gl_front = image.map(|front| (key, front));
    }

    #[cfg(target_os = "android")]
    pub(in crate::win) fn gl_visible(&self, hwnd: u64) -> bool {
        self.items.get(&hwnd).is_some_and(|item| {
            item.style & (WS_VISIBLE | WS_MINIMIZE) == WS_VISIBLE && !item.destroying
        })
    }

    #[cfg(all(
        any(target_os = "macos", target_os = "android"),
        target_arch = "aarch64"
    ))]
    pub(in crate::win) fn gl_window(&self, id: u64) -> Option<(u64, [i32; 2])> {
        let hwnd = self.gdi.window_from_dc(id)?;
        let (w, h) = self.surface(hwnd)?;
        Some((hwnd, [w as i32, h as i32]))
    }

    #[cfg(all(
        any(target_os = "macos", target_os = "android"),
        target_arch = "aarch64"
    ))]
    pub(in crate::win) fn gl_pixels(&mut self, id: u64) -> Option<&mut [u32]> {
        let dc = self.surface_dc(id)?;
        Some(&mut self.gdi.bitmaps.get_mut(dc.key())?.pixels)
    }

    fn surface_dc(&mut self, id: u64) -> Option<Dc> {
        let dc = *self.gdi.dc.get(&id)?;
        if !matches!(dc.target, Target::Memory(_)) {
            let (w, h) = self.surface(dc.key())?;
            if !self
                .gdi
                .bitmaps
                .ensure(dc.key(), w as usize, h as usize, false)
            {
                return None;
            }
        }
        Some(dc)
    }

    pub(super) fn gdi_dispatch(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        #[cfg(target_os = "android")]
        if !self.sync_front(None) {
            return bad(img, 6);
        }
        if self.gdi.sections.is_empty() {
            return self.gdi_call(op, cpu, img);
        }
        if matches!(op, "GetPixel" | "SetPixel" | "SetPixelV")
            && let Some(value) = self.gdi.section_pixel(op, cpu, img)?
        {
            return Ok(value);
        }
        let target = self.gdi.prepare(op, cpu, img)?;
        let result = self.gdi_call(op, cpu, img)?;
        if let Some(id) = target {
            self.gdi.flush(img, id)?;
        }
        Ok(result)
    }

    pub(super) fn gdi_call(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let g = &mut self.gdi;
        match op {
            "FillRgn" | "PaintRgn" | "InvertRgn" => {
                let Some(dc) = self.surface_dc(a) else {
                    return bad(img, 6);
                };
                self.gdi.paint_region(
                    dc,
                    b,
                    match op {
                        "FillRgn" => Some(c),
                        "PaintRgn" => Some(dc.brush),
                        _ => None,
                    },
                    img,
                )
            }
            "SetWindowRgn" | "GetWindowRgn" => {
                let Some(window) = self.items.get_mut(&a).filter(|w| !w.destroying) else {
                    return bad(img, 1400);
                };
                if op == "GetWindowRgn" {
                    return g.copy_shape(img, a, b);
                }
                if !g.set_shape(a, b) {
                    return bad(img, 6);
                }
                self.stirred.stir();
                window.dirty |= c as u32 != 0;
                Ok(1)
            }
            "CreateRectRgn"
            | "CreateRectRgnIndirect"
            | "SetRectRgn"
            | "OffsetRgn"
            | "CombineRgn"
            | "GetRgnBox"
            | "PtInRegion"
            | "RectInRegion"
            | "EqualRgn"
            | "GetRegionData"
            | "ExtCreateRegion" => g.region_call(op, cpu, img),
            "CreateCompatibleDC" => {
                if a != 0 && !g.has_dc(a) {
                    return bad(img, 6);
                }
                Ok(g.open(Target::Memory(0)).unwrap_or(0))
            }
            "DeleteDC" => {
                if !g
                    .dc
                    .get(&a)
                    .is_some_and(|dc| !matches!(dc.target, Target::Window(_)))
                {
                    return bad(img, 6);
                }
                g.dc.remove(&a);
                g.bitmaps.remove(default_bitmap(a));
                Ok(1)
            }
            "SelectPalette" => {
                if !g.has_dc(a) || b != STOCK + 15 {
                    return bad(img, 6);
                }
                Ok(b)
            }
            "RealizePalette" => {
                if !g.has_dc(a) {
                    set_error(img, 6)?;
                    return Ok(INVALID);
                }
                Ok(0)
            }
            "GetDeviceGammaRamp" | "SetDeviceGammaRamp" => {
                if !g
                    .dc
                    .get(&a)
                    .is_some_and(|dc| !matches!(dc.target, Target::Memory(_)))
                {
                    return bad(img, 6);
                }
                if op.starts_with("Set") {
                    let Ok(i) = img.offset(b, 1536) else {
                        return bad(img, 998);
                    };
                    g.gamma = Some(Box::new(img.mem[i..i + 1536].try_into().unwrap()));
                } else {
                    let Ok(i) = img.writable(b, 1536) else {
                        return bad(img, 998);
                    };
                    let dst = &mut img.mem[i..i + 1536];
                    if let Some(ramp) = &g.gamma {
                        dst.copy_from_slice(&ramp[..]);
                    } else {
                        for (n, v) in dst.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                            *v = [n as u8; 2]
                        }
                    }
                }
                Ok(1)
            }
            "GetICMProfileW" => {
                if !g.has_dc(a) {
                    return bad(img, 6);
                }
                let Ok(cap) = read32(img, b) else {
                    return bad(img, 87);
                };
                let path = r"C:\Windows\System32\spool\drivers\color\sRGB Color Space Profile.icm";
                let size = path.len() as u32 + 1;
                write32(img, b, size)?;
                if cap < size {
                    return bad(img, 122);
                }
                if c != 0 {
                    paths::write(img, c, path, true, path.len())?;
                }
                Ok(1)
            }
            "DrawFrameControl" => {
                let Ok([l, t, r, y]) = display::read_rect(img, b) else {
                    return bad(img, 87);
                };
                if !matches!(c as u32, 1..=5) || r <= l || y <= t {
                    return bad(img, 87);
                }
                let Some(dc) = self.surface_dc(a) else {
                    return bad(img, 6);
                };
                let map = self.gdi.bitmaps.get_mut(dc.key()).unwrap();
                let (bright, dark) = if d & 0x200 == 0 {
                    (WHITE, 0x404040)
                } else {
                    (0x404040, WHITE)
                };
                if d & 0x800 == 0 {
                    map.fill([l, t, r, y], 0xc8d0d4)
                }
                map.fill([l, t, r, t + 1], bright);
                map.fill([l, t, l + 1, y], bright);
                map.fill([r - 1, t, r, y], dark);
                map.fill([l, y - 1, r, y], dark);
                if d & 0x2000 != 0 {
                    display::write_rect(img, b, [l + 1, t + 1, r - 1, y - 1])?
                }
                Ok(1)
            }
            "CreateIconIndirect" => {
                if img.offset(a, 32).is_err() {
                    return bad(img, 87);
                }
                let mask = img.read64(a + 16)?;
                let color = img.read64(a + 24)?;
                if g.bitmaps.get(mask).is_none() || color != 0 && g.bitmaps.get(color).is_none() {
                    return bad(img, 6);
                }
                self.icons.insert(img, read32(img, a)? != 0)
            }
            "CopyImage" => {
                let flags = stack(img, cpu, 5)? as u32;
                let Some(key) = g.allocate() else {
                    return bad(img, 8);
                };
                let Some(src) = g.bitmaps.get(a) else {
                    return bad(img, 6);
                };
                let w = if c as u32 == 0 {
                    src.w
                } else {
                    c as u32 as usize
                };
                let h = if d as u32 == 0 {
                    src.h
                } else {
                    d as u32 as usize
                };
                if !bitmap::valid(w, h, g.bitmaps.available()) {
                    return bad(img, 87);
                }
                if flags & 4 != 0 && w == src.w && h == src.h {
                    return Ok(a);
                }
                let mut pixels = Vec::with_capacity(w * h);
                for y in 0..h {
                    let base = y * src.h / h * src.w;
                    for x in 0..w {
                        pixels.push(src.pixels[base + x * src.w / w])
                    }
                }
                g.bitmaps.insert(
                    key,
                    Bitmap {
                        w,
                        h,
                        mono: src.mono,
                        pixels,
                    },
                );
                g.objects += 1;
                if flags & 8 != 0 && !g.sections.contains_key(&a) {
                    g.delete(a);
                }
                Ok(key)
            }
            "GetStockObject" => Ok(if a <= 19 && a != 9 { STOCK + a } else { 0 }),
            "CreateFontW" | "CreateFontIndirectW" => {
                let Some(id) = g.allocate() else {
                    return bad(img, 8);
                };
                let mut font = [0; 92];
                if op == "CreateFontIndirectW" {
                    let p = img.offset(a, 92)?;
                    font.copy_from_slice(&img.mem[p..p + 92]);
                    font[90..].fill(0);
                } else {
                    for (dst, word) in font[..20].as_chunks_mut::<4>().0.iter_mut().zip([
                        a,
                        b,
                        c,
                        d,
                        stack(img, cpu, 5)?,
                    ]) {
                        dst.copy_from_slice(&(word as u32).to_le_bytes());
                    }
                    for (i, v) in font[20..28].iter_mut().enumerate() {
                        *v = stack(img, cpu, 6 + i as u64)? as u8;
                    }
                    let face = stack(img, cpu, 14)?;
                    if face != 0 {
                        for (dst, v) in font[28..]
                            .as_chunks_mut::<2>()
                            .0
                            .iter_mut()
                            .zip(string(img, face, true)?.encode_utf16().take(31))
                        {
                            dst.copy_from_slice(&v.to_le_bytes());
                        }
                    }
                }
                g.fonts.insert(id, font);
                g.objects += 1;
                Ok(id)
            }
            "CreateBitmap" | "CreateBitmapIndirect" => {
                g.create_bitmap(cpu, img, op == "CreateBitmapIndirect")
            }
            "GetSysColor" | "GetSysColorBrush" => {
                let index = a as u32;
                let Some(color) = system_color(index) else {
                    return bad(img, 87);
                };
                Ok(if op == "GetSysColor" {
                    color as u64
                } else {
                    SYSTEM_BRUSH + index as u64
                })
            }
            "GetBrushOrgEx" | "SetBrushOrgEx" => {
                let Some(dc) = g.dc.get_mut(&a) else {
                    return bad(img, 6);
                };
                let set = op == "SetBrushOrgEx";
                let out = if set { d } else { b };
                if (!set || out != 0) && img.put64(out, display::pack(dc.brush_origin)).is_err() {
                    return bad(img, 87);
                }
                if set {
                    dc.brush_origin = [b as i32, c as i32];
                }
                Ok(1)
            }
            "GetDCBrushColor" | "SetDCBrushColor" => {
                let Some(dc) = g.dc.get_mut(&a) else {
                    return Ok(INVALID);
                };
                let old = dc.brush_color;
                if op == "SetDCBrushColor" {
                    if b as u32 > WHITE {
                        return Ok(INVALID);
                    }
                    dc.brush_color = b as u32;
                }
                Ok(old as u64)
            }
            "GetDIBits" => g.get_dibits(cpu, img),
            "CreateSolidBrush" => {
                if a as u32 > WHITE {
                    return bad(img, 50);
                }
                let Some(id) = g.allocate() else {
                    return bad(img, 8);
                };
                g.brushes.insert(id, a as u32);
                g.objects += 1;
                Ok(id)
            }
            "FillRect" => {
                let Ok(rect) = display::read_rect(img, b) else {
                    return bad(img, 87);
                };
                let Some(dc) = self.surface_dc(a) else {
                    return bad(img, 6);
                };
                let brush = if (1..=31).contains(&c) {
                    SYSTEM_BRUSH + c - 1
                } else {
                    c
                };
                self.gdi.paint(dc, rect, brush, img)
            }
            "CreateCompatibleBitmap" => {
                let Some(dc) = g.dc.get(&a) else {
                    return bad(img, 6);
                };
                let (w, h) = (b as i32, c as i32);
                if w < 0 || h < 0 {
                    return bad(img, 87);
                }
                let (w, h, mono) = if w == 0 || h == 0 {
                    (1, 1, true)
                } else {
                    (
                        w as usize,
                        h as usize,
                        g.bitmaps.get(dc.key()).is_some_and(|p| p.mono),
                    )
                };
                let Some(key) = g.allocate() else {
                    return bad(img, 8);
                };
                if !g.bitmaps.ensure(key, w, h, mono) {
                    return bad(img, 8);
                }
                g.objects += 1;
                Ok(key)
            }
            "LoadBitmapW" | "LoadBitmapA" | "LoadImageW" | "LoadImageA" => {
                let size = if op.starts_with("LoadImage") {
                    if c as u32 != 0 {
                        return bad(img, 1814);
                    }
                    let flags = stack(img, cpu, 6)? as u32;
                    if flags & !0x40 != 0 {
                        return bad(img, 87);
                    }
                    [d as i32, stack(img, cpu, 5)? as i32]
                } else {
                    [0, 0]
                };
                let Some(key) = g.allocate() else {
                    return bad(img, 8);
                };
                let Some(data) = resources::bitmap(img, a, b, op.ends_with('W')) else {
                    return bad(img, 1814);
                };
                let Some(map) = Bitmap::decode(data, size, g.bitmaps.available()) else {
                    return bad(img, 13);
                };
                g.bitmaps.insert(key, map);
                g.objects += 1;
                Ok(key)
            }
            "GetObjectW" | "GetObjectA" => g.object(img, a, b as u32, c, op == "GetObjectA"),
            "SelectObject" => Ok(g.select(a, b)),
            "DeleteObject" => Ok(g.delete(a) as u64),
            "GetObjectType" => Ok(if let Some(dc) = g.dc.get(&a) {
                if matches!(dc.target, Target::Memory(_)) {
                    10
                } else {
                    3
                }
            } else if a == STOCK + 15 {
                5
            } else if g.regions.contains_key(&a) {
                8
            } else if g.brush(a).is_some() {
                2
            } else if stock_font(a) || g.fonts.contains_key(&a) {
                6
            } else if (OBJECT..STOCK).contains(&a) && g.bitmaps.get(a).is_some() {
                7
            } else {
                0
            }),
            "GetCurrentObject" => {
                let Some(dc) = g.dc.get(&a) else {
                    return bad(img, 6);
                };
                Ok(match (b as u32, dc.target) {
                    (2, _) => dc.brush,
                    (5, _) => STOCK + 15,
                    (6, _) => dc.font,
                    (7, Target::Memory(id)) => id,
                    _ => 0,
                })
            }
            "GetTextColor" | "SetTextColor" | "GetBkColor" | "SetBkColor" | "GetBkMode"
            | "SetBkMode" => {
                let mode = op.ends_with("Mode");
                let Some(dc) = g.dc.get_mut(&a) else {
                    return Ok(if mode { 0 } else { INVALID });
                };
                let value = if mode {
                    &mut dc.mode
                } else if op.ends_with("TextColor") {
                    &mut dc.foreground
                } else {
                    &mut dc.background
                };
                if op.starts_with("Get") {
                    return Ok(*value as u64);
                }
                if mode && !matches!(b as u32, 1 | 2) {
                    return bad(img, 87);
                }
                Ok(std::mem::replace(value, if mode { b as u32 } else { b as u32 & WHITE }) as u64)
            }
            "SetPixel" | "SetPixelV" | "GetPixel" => {
                let failed = if op == "SetPixelV" { 0 } else { INVALID };
                let Some(dc) = self.surface_dc(a) else {
                    return Ok(failed);
                };
                let map = self.gdi.bitmaps.get_mut(dc.key()).unwrap();
                let (x, y) = (b as u32 as usize, c as u32 as usize);
                if x >= map.w || y >= map.h {
                    return Ok(failed);
                }
                let p = &mut map.pixels[y * map.w + x];
                if op != "GetPixel" {
                    *p = if map.mono {
                        if d as u32 & WHITE == WHITE { WHITE } else { 0 }
                    } else {
                        d as u32 & WHITE
                    };
                }
                Ok(if op == "SetPixelV" {
                    1
                } else {
                    (*p & WHITE) as u64
                })
            }
            "GetStretchBltMode" | "SetStretchBltMode" => {
                let mode = match (op, b as u32) {
                    ("GetStretchBltMode", _) => None,
                    (_, 1) => Some(StretchMode::BlackOnWhite),
                    (_, 2) => Some(StretchMode::WhiteOnBlack),
                    (_, 3) => Some(StretchMode::ColorOnColor),
                    (_, 4) => Some(StretchMode::Halftone),
                    _ => return bad(img, 87),
                };
                let Some(dc) = g.dc.get_mut(&a) else {
                    return bad(img, 6);
                };
                let old = dc.stretch;
                if let Some(mode) = mode {
                    dc.stretch = mode;
                }
                Ok(old as u64)
            }
            "StretchBlt" => self.stretch_blt(cpu, img),
            "BitBlt" | "PatBlt" => {
                let rop = stack(img, cpu, if op == "BitBlt" { 9 } else { 6 })? as u32;
                let [x, y, w, h] = [b as i32, c as i32, d as i32, stack(img, cpu, 5)? as i32];
                let Some(dest) = self.surface_dc(a) else {
                    return bad(img, 6);
                };
                if matches!(rop, 0x00000042 | 0x00ff0062 | 0x00f00021) {
                    if w <= 0 || h <= 0 {
                        return bad(img, 87);
                    }
                    let brush = match rop {
                        0x42 => STOCK + 4,
                        0xff0062 => STOCK,
                        _ => dest.brush,
                    };
                    return self.gdi.paint(
                        dest,
                        [x, y, x.saturating_add(w), y.saturating_add(h)],
                        brush,
                        img,
                    );
                }
                if op == "PatBlt" || rop & 0x3fffffff != 0xcc0020 {
                    return bad(img, 87);
                }
                let Some(src) = self.surface_dc(stack(img, cpu, 6)?) else {
                    return bad(img, 6);
                };
                let (sx, sy) = (stack(img, cpu, 7)? as i32, stack(img, cpu, 8)? as i32);
                Ok(self.gdi.bitmaps.blit(dest, src, [x, y, sx, sy, w, h]) as u64)
            }
            "DrawTextA"
            | "DrawTextW"
            | "GetTextMetricsW"
            | "GetTextExtentPoint32A"
            | "GetTextExtentPointW"
            | "GetTextExtentPoint32W" => self.text(op, cpu, img),
            _ => Err(format!("import user32.dll!{op}")),
        }
    }
}
