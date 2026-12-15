use super::{
    Cpu, DESKTOP_MODE, Image, System,
    windows::{self, Call, Callback},
};
use std::collections::BTreeMap;

mod blit;
mod clipper;
mod surface;
use surface::{Mode, Surface};

type DdResult<T> = Result<T, u64>;
const INVALID: u64 = 0x80070057;
const POINTER: u64 = 0x80004003;
const NO_INTERFACE: u64 = 0x80004002;
const NO_AGGREGATION: u64 = 0x80040110;
const UNSUPPORTED: u64 = 0x80004001;
const OOM: u64 = 0x8007000e;
const INVALID_CAPS: u64 = dd_error(100);
const BAD_RECT: u64 = dd_error(150);
const BUSY: u64 = dd_error(430);
const NO_EXCLUSIVE: u64 = dd_error(225);
const NOT_FOUND: u64 = dd_error(255);
const NO_PALETTE: u64 = dd_error(572);
const VIDEO_MEMORY: usize = 128 << 20;

const fn dd_error(code: u64) -> u64 {
    0x88760000 | code
}

fn read(img: &Image, ptr: u64, size: usize) -> DdResult<&[u8]> {
    let pos = img.offset(ptr, size).map_err(|_| INVALID)?;
    Ok(&img.mem[pos..pos + size])
}

fn output(img: &mut Image, ptr: u64, size: usize) -> DdResult<&mut [u8]> {
    let pos = img.writable(ptr, size).map_err(|_| INVALID)?;
    Ok(&mut img.mem[pos..pos + size])
}

fn word(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(data[at..at + 4].try_into().unwrap())
}

fn put(data: &mut [u8], at: usize, value: u32) {
    data[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn scalar(img: &mut Image, ptr: u64, value: u32) -> DdResult<u64> {
    put(output(img, ptr, 4)?, 0, value);
    Ok(0)
}

fn pointer(img: &mut Image, ptr: u64, value: u64) -> DdResult<()> {
    img.put64(ptr, value).map_err(|_| INVALID)
}

fn stack(cpu: &Cpu, img: &Image, offset: u64) -> DdResult<u64> {
    img.read64(cpu.gpr[4].checked_add(offset).ok_or(INVALID)?)
        .map_err(|_| INVALID)
}

fn iid(img: &Image, ptr: u64) -> DdResult<u128> {
    let [a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p] =
        <[u8; 16]>::try_from(read(img, ptr, 16)?).unwrap();
    Ok(u128::from_be_bytes([
        d, c, b, a, f, e, h, g, i, j, k, l, m, n, o, p,
    ]))
}

const UNKNOWN: u128 = 0x00000000_0000_0000_c000_000000000046;
const DRAW: [u128; 4] = [
    0x6c14db80_a733_11ce_a521_0020af0be560,
    0xb3a6f3e0_2b43_11cf_a2de_00aa00b93356,
    0x9c59509a_39bd_11d1_8c4a_00c04fd930c5,
    0x15e65ec0_3b9c_11d2_b92f_00609797ea5b,
];
const SURFACE: [u128; 5] = [
    0x6c14db81_a733_11ce_a521_0020af0be560,
    0x57805885_6eec_11cf_9441_a82303c10e27,
    0x0b2b8630_ad35_11d0_8ea6_00609797ea5b,
    0x06675a80_3b9b_11d2_b92f_00609797ea5b,
    0xda044e00_69b2_11d0_a1d5_00aa00b8dfbb,
];
const CLIPPER: u128 = 0x6c14db85_a733_11ce_a521_0020af0be560;
const PALETTE: u128 = 0x6c14db84_a733_11ce_a521_0020af0be560;
const V7: usize = 3;
const OBJECT_SIZE: u64 = 40;

const COM: [&str; 3] = ["QueryInterface", "AddRef", "Release"];
const DRAW_METHODS: [&str; 27] = [
    "Compact",
    "CreateClipper",
    "CreatePalette",
    "CreateSurface",
    "DuplicateSurface",
    "EnumDisplayModes",
    "EnumSurfaces",
    "FlipToGDISurface",
    "GetCaps",
    "GetDisplayMode",
    "GetFourCCCodes",
    "GetGDISurface",
    "GetMonitorFrequency",
    "GetScanLine",
    "GetVerticalBlankStatus",
    "Initialize",
    "RestoreDisplayMode",
    "SetCooperativeLevel",
    "SetDisplayMode",
    "WaitForVerticalBlank",
    "GetAvailableVidMem",
    "GetSurfaceFromDC",
    "RestoreAllSurfaces",
    "TestCooperativeLevel",
    "GetDeviceIdentifier",
    "StartModeTest",
    "EvaluateMode",
];
const SURFACE_METHODS: [&str; 46] = [
    "AddAttachedSurface",
    "AddOverlayDirtyRect",
    "Blt",
    "BltBatch",
    "BltFast",
    "DeleteAttachedSurface",
    "EnumAttachedSurfaces",
    "EnumOverlayZOrders",
    "Flip",
    "GetAttachedSurface",
    "GetBltStatus",
    "GetCaps",
    "GetClipper",
    "GetColorKey",
    "GetDC",
    "GetFlipStatus",
    "GetOverlayPosition",
    "GetPalette",
    "GetPixelFormat",
    "GetSurfaceDesc",
    "Initialize",
    "IsLost",
    "Lock",
    "ReleaseDC",
    "Restore",
    "SetClipper",
    "SetColorKey",
    "SetOverlayPosition",
    "SetPalette",
    "Unlock",
    "UpdateOverlay",
    "UpdateOverlayDisplay",
    "UpdateOverlayZOrder",
    "GetDDInterface",
    "PageLock",
    "PageUnlock",
    "SetSurfaceDesc",
    "SetPrivateData",
    "GetPrivateData",
    "FreePrivateData",
    "GetUniquenessValue",
    "ChangeUniquenessValue",
    "SetPriority",
    "GetPriority",
    "SetLOD",
    "GetLOD",
];
const PALETTE_METHODS: [&str; 4] = ["GetCaps", "GetEntries", "Initialize", "SetEntries"];
const CLIPPER_METHODS: [&str; 6] = [
    "GetClipList",
    "GetHWnd",
    "Initialize",
    "IsClipListChanged",
    "SetClipList",
    "SetHWnd",
];
const METHODS: [&[&str]; 4] = [
    &DRAW_METHODS,
    &SURFACE_METHODS,
    &PALETTE_METHODS,
    &CLIPPER_METHODS,
];

pub(super) fn exports(op: &str) -> bool {
    matches!(
        op,
        "DirectDrawCreate"
            | "DirectDrawCreateEx"
            | "DirectDrawCreateClipper"
            | "DirectDrawEnumerateA"
            | "DirectDrawEnumerateW"
    ) || op
        .strip_prefix("DD::")
        .is_some_and(|name| COM.contains(&name) || METHODS.iter().any(|v| v.contains(&name)))
}

#[derive(Default)]
pub(super) struct State {
    tables: [u64; 4],
    objects: BTreeMap<u64, Object>,
    mode: Mode,
    exclusive: u64,
    video_bytes: usize,
    adapters: [u64; 2],
    modes: [u64; 2],
}

struct Object {
    refs: [u32; 5],
    kind: Kind,
}

enum Kind {
    Draw { cooperative: u32, primary: u64 },
    Surface(Surface),
    Palette(Box<Palette>),
    Clipper(clipper::Clipper),
}

struct Palette {
    owner: u64,
    flags: u32,
    entries: [u8; 1024],
}

impl Palette {
    fn write(&mut self, start: usize, data: &[u8]) {
        self.entries[start..start + data.len()].copy_from_slice(data);
        if self.flags & 0x40 == 0 {
            self.entries[..4].fill(0);
            self.entries[1020..].copy_from_slice(&[255, 255, 255, 0]);
        }
    }

    fn method(&mut self, name: &str, cpu: &Cpu, img: &mut Image) -> DdResult<u64> {
        let (flags, start, count) = (
            cpu.gpr[2],
            cpu.gpr[8] as u32 as usize,
            cpu.gpr[9] as u32 as usize,
        );
        match name {
            "GetCaps" => scalar(img, flags, self.flags),
            "GetEntries" | "SetEntries" => {
                if flags as u32 != 0 || start + count > 256 {
                    return Err(INVALID);
                }
                let ptr = stack(cpu, img, 40)?;
                if name == "SetEntries" {
                    self.write(start * 4, read(img, ptr, count * 4)?);
                } else {
                    output(img, ptr, count * 4)?
                        .copy_from_slice(&self.entries[start * 4..(start + count) * 4]);
                }
                Ok(0)
            }
            _ => Err(UNSUPPORTED),
        }
    }
}

impl Kind {
    fn ids(&self) -> &[u128] {
        match self {
            Self::Draw { .. } => &DRAW,
            Self::Surface(_) => &SURFACE,
            Self::Palette(_) => &[PALETTE],
            Self::Clipper(_) => &[CLIPPER],
        }
    }
}

impl State {
    fn lookup(&self, ptr: u64) -> DdResult<(u64, usize)> {
        let (&base, obj) = self.objects.range(..=ptr).next_back().ok_or(POINTER)?;
        let idx = ((ptr - base) / 8) as usize;
        if ptr & 7 != 0 || idx >= obj.kind.ids().len() {
            return Err(POINTER);
        }
        Ok((base, idx))
    }

    fn add_ref(&mut self, base: u64, idx: usize) -> u64 {
        let refs = &mut self.objects.get_mut(&base).unwrap().refs[idx];
        *refs = refs.saturating_add(1);
        u64::from(*refs)
    }

    fn return_ref(&mut self, img: &mut Image, out: u64, ptr: u64) -> DdResult<u64> {
        let (base, idx) = self.lookup(ptr)?;
        pointer(img, out, ptr)?;
        self.add_ref(base, idx);
        Ok(0)
    }

    fn surface(&self, ptr: u64) -> DdResult<&Surface> {
        match &self.objects[&self.lookup(ptr)?.0].kind {
            Kind::Surface(s) => Ok(s),
            _ => Err(INVALID),
        }
    }

    fn surface_mut(&mut self, base: u64) -> &mut Surface {
        let Kind::Surface(s) = &mut self.objects.get_mut(&base).unwrap().kind else {
            unreachable!()
        };
        s
    }
}

impl System {
    fn dd_table(&mut self, img: &mut Image, kind: usize) -> DdResult<u64> {
        let table = self.ddraw.tables[kind];
        if table != 0 {
            return Ok(table);
        }
        let dll = self.module("ddraw.dll").ok_or(UNSUPPORTED)?;
        let methods = METHODS[kind];
        let table = self
            .alloc(img, (3 + methods.len() as u64) * 8)
            .map_err(|_| OOM)?;
        for (i, name) in COM.iter().chain(methods).enumerate() {
            let addr = self
                .resolve(img, dll, format!("DD::{name}"))
                .map_err(|_| OOM)?;
            pointer(img, table + i as u64 * 8, addr)?;
        }
        self.ddraw.tables[kind] = table;
        Ok(table)
    }

    fn dd_object(
        &mut self,
        img: &mut Image,
        kind: Kind,
        table: usize,
        idx: usize,
        out: u64,
    ) -> DdResult<u64> {
        if self.ddraw.objects.len() >= 4096 {
            return Err(OOM);
        }
        let vtable = self.dd_table(img, table)?;
        let base = self.alloc(img, OBJECT_SIZE).map_err(|_| OOM)?;
        for i in 0..kind.ids().len() {
            pointer(img, base + i as u64 * 8, vtable)?;
        }
        self.ddraw
            .objects
            .insert(base, Object { refs: [0; 5], kind });
        self.ddraw.return_ref(img, out, base + idx as u64 * 8)
    }

    fn dd_release(&mut self, ptr: u64) -> DdResult<u64> {
        let (base, idx) = self.ddraw.lookup(ptr)?;
        let obj = self.ddraw.objects.get_mut(&base).unwrap();
        obj.refs[idx] = obj.refs[idx].checked_sub(1).ok_or(POINTER)?;
        if obj.refs != [0; 5] || matches!(&obj.kind, Kind::Surface(s) if s.root != base) {
            return Ok(obj.refs[idx] as u64);
        }
        match self.ddraw.objects.remove(&base).unwrap().kind {
            Kind::Draw { .. } => {
                if self.ddraw.exclusive == base {
                    self.ddraw.exclusive = 0;
                    self.ddraw.mode = Mode::default();
                }
            }
            Kind::Surface(root) => self.dd_destroy_chain(root)?,
            Kind::Clipper(_) => (),
            Kind::Palette(p) => {
                self.dd_release(p.owner)?;
            }
        }
        self.free(base);
        Ok(0)
    }

    pub(super) fn ddraw_call(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> u64 {
        self.direct_draw(op, cpu, img).unwrap_or_else(|hr| hr)
    }

    fn direct_draw(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> DdResult<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        match op {
            "DirectDrawCreateClipper" => return self.dd_clipper(img, a as u32, b, c),
            "DirectDrawCreate" | "DirectDrawCreateEx" => {
                pointer(img, b, 0)?;
                let ex = op.ends_with("Ex");
                if ex && iid(img, c)? != DRAW[V7] {
                    return Err(INVALID);
                }
                if (if ex { d } else { c }) != 0 {
                    return Err(NO_AGGREGATION);
                }
                if a > 2 && iid(img, a)? != 0 {
                    return Err(dd_error(561));
                }
                return self.dd_object(
                    img,
                    Kind::Draw {
                        cooperative: 0,
                        primary: 0,
                    },
                    0,
                    if ex { V7 } else { 0 },
                    b,
                );
            }
            "DirectDrawEnumerateA" | "DirectDrawEnumerateW" => {
                if !windows::proc_valid(img, a) {
                    return Err(INVALID);
                }
                let wide = usize::from(op.ends_with('W'));
                if self.ddraw.adapters[wide] == 0 {
                    let ptr = self.alloc(img, 96).map_err(|_| OOM)?;
                    for (addr, bytes) in [
                        (ptr, &b"Primary Display Driver\0"[..]),
                        (ptr + 64, &b"display\0"[..]),
                    ] {
                        let size = 1 + wide;
                        for (dst, ch) in output(img, addr, bytes.len() * size)?
                            .chunks_exact_mut(size)
                            .zip(bytes)
                        {
                            dst[0] = *ch;
                        }
                    }
                    self.ddraw.adapters[wide] = ptr;
                }
                let ptr = self.ddraw.adapters[wide];
                self.windows.pending = Some(Callback::Enumerate(vec![Call {
                    proc: a,
                    args: [0, ptr, ptr + 64, b],
                }]));
                return Ok(0);
            }
            _ => {}
        }
        let name = op.strip_prefix("DD::").ok_or(UNSUPPORTED)?;
        let (base, idx) = self.ddraw.lookup(a)?;
        let obj = &self.ddraw.objects[&base];
        match name {
            "QueryInterface" => {
                pointer(img, c, 0)?;
                let guid = iid(img, b)?;
                let slot = if guid == UNKNOWN {
                    if matches!(obj.kind, Kind::Draw { .. }) {
                        V7
                    } else {
                        0
                    }
                } else {
                    obj.kind
                        .ids()
                        .iter()
                        .position(|&id| id == guid)
                        .ok_or(NO_INTERFACE)?
                };
                return self.ddraw.return_ref(img, c, base + slot as u64 * 8);
            }
            "AddRef" => return Ok(self.ddraw.add_ref(base, idx)),
            "Release" => return self.dd_release(a),
            "Initialize" => return Err(dd_error(5)),
            _ => {}
        }
        let Kind::Draw {
            cooperative,
            primary,
        } = obj.kind
        else {
            return match &mut self.ddraw.objects.get_mut(&base).unwrap().kind {
                Kind::Palette(p) => p.method(name, cpu, img),
                Kind::Clipper(clip) => clip.method(name, cpu, img, &self.windows),
                _ => self.dd_surface_call(name, cpu, img, base, idx),
            };
        };
        let other_exclusive = self.ddraw.exclusive != 0 && self.ddraw.exclusive != base;
        let free = (VIDEO_MEMORY - self.ddraw.video_bytes) as u32;
        match name {
            "SetCooperativeLevel" => {
                let flags = c as u32;
                if flags & 0x280 != 0 {
                    return Err(UNSUPPORTED);
                }
                match flags & 0x18 {
                    8 => {
                        if self.ddraw.exclusive == base {
                            self.ddraw.exclusive = 0;
                            self.ddraw.mode = Mode::default();
                        }
                    }
                    16 if flags & 1 != 0 && self.windows.is_window(b) => {
                        if other_exclusive {
                            return Err(dd_error(581));
                        }
                        self.ddraw.exclusive = base;
                    }
                    _ => return Err(INVALID),
                }
                self.ddraw.objects.get_mut(&base).unwrap().kind = Kind::Draw {
                    cooperative: flags,
                    primary,
                };
            }
            "SetDisplayMode" | "RestoreDisplayMode" => {
                if other_exclusive {
                    return Err(NO_EXCLUSIVE);
                }
                self.ddraw.mode = if name == "SetDisplayMode" {
                    let hz = if idx == 0 {
                        0
                    } else {
                        stack(cpu, img, 40)? as u32
                    };
                    Mode::new(b as u32, c as u32, d as u32, hz)?
                } else {
                    Mode::default()
                };
            }
            "GetDisplayMode" => self.ddraw.mode.describe(img, b, idx)?,
            "GetMonitorFrequency" => return scalar(img, b, self.ddraw.mode.hz),
            "EnumDisplayModes" => {
                return self.dd_modes(img, idx, c, d, stack(cpu, img, 40)?, b as u32);
            }
            "GetAvailableVidMem" => {
                if c == 0 && d == 0 {
                    return Err(INVALID);
                }
                if c != 0 {
                    scalar(img, c, VIDEO_MEMORY as u32)?;
                }
                if d != 0 {
                    scalar(img, d, free)?;
                }
            }
            "GetCaps" => {
                if b == 0 && c == 0 {
                    return Err(INVALID);
                }
                for ptr in [b, c].into_iter().filter(|&p| p != 0) {
                    let size = word(read(img, ptr, 4)?, 0) as usize;
                    if !matches!(size, 316 | 364 | 380) {
                        return Err(INVALID);
                    }
                    let data = output(img, ptr, size)?;
                    data[4..].fill(0);
                    put(data, 4, 0xe4408240);
                    put(data, 12, 0x201);
                    put(data, 16, 0xc0);
                    put(data, 24, 4);
                    put(data, 60, VIDEO_MEMORY as u32);
                    put(data, 64, free);
                    put(data, 132, 0x4a5c);
                    if size == 380 {
                        put(data, 364, 0x4a5c);
                    }
                }
            }
            "GetFourCCCodes" => return scalar(img, b, 0),
            "GetGDISurface" => return self.dd_gdi_surface(img, primary, idx, Some(b)),
            "FlipToGDISurface" => return self.dd_gdi_surface(img, primary, idx, None),
            "CreateClipper" => return self.dd_clipper(img, b as u32, c, d),
            "CreatePalette" => {
                pointer(img, d, 0)?;
                if stack(cpu, img, 40)? != 0 {
                    return Err(NO_AGGREGATION);
                }
                if cooperative == 0 {
                    return Err(dd_error(212));
                }
                if b as u32 & !0x448 != 4 {
                    return Err(INVALID);
                }
                let mut palette = Box::new(Palette {
                    owner: a,
                    flags: b as u32,
                    entries: [0; 1024],
                });
                palette.write(0, read(img, c, 1024)?);
                self.dd_object(img, Kind::Palette(palette), 2, 0, d)?;
                self.ddraw.add_ref(base, idx);
            }
            "CreateSurface" => {
                if cooperative == 0 {
                    return Err(dd_error(212));
                }
                pointer(img, c, 0)?;
                if d != 0 {
                    return Err(NO_AGGREGATION);
                }
                return self.dd_create_surface(img, base, idx, b, c);
            }
            "TestCooperativeLevel" if other_exclusive => return Err(dd_error(581)),
            "TestCooperativeLevel" | "RestoreAllSurfaces" => (),
            _ => return Err(UNSUPPORTED),
        }
        Ok(0)
    }
}

#[cfg(test)]
mod tests;
