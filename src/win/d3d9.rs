use super::{Cpu, DESKTOP_MODE, DISPLAY_MONITOR, Image, System};
use std::collections::BTreeMap;
mod raster;
mod surface;
use surface::{Rect, Surface};

type D9Result<T> = Result<T, u64>;
const INVALID: u64 = 0x8876086c;
const UNAVAILABLE: u64 = 0x8876086a;
const NOT_FOUND: u64 = 0x88760866;
const VIDEO_OOM: u64 = 0x8876017c;
const OOM: u64 = 0x8007000e;
const NO_INTERFACE: u64 = 0x80004002;
const A8R8G8B8: u32 = 21;
const X8R8G8B8: u32 = 22;
const MAX_MEMORY: usize = 128 << 20;
const MAX_PRIMITIVES: usize = 65535;
const MAX_VERTEX_INDEX: usize = (1 << 20) - 1;
const MAX_STRIDE: usize = 2048;
const UNKNOWN: u128 = 0x00000000_0000_0000_c000_000000000046;
const D3D9: u128 = 0x81bdcbca_64d4_426d_ae8d_ad0147f4275c;
const DEVICE: u128 = 0xd0223b96_bf7a_43fd_92bd_a43b0d82b9eb;
const RESOURCE: u128 = 0x05eec05d_8f7d_4362_b999_d1baf357c704;
const SURFACE: u128 = 0x0cfbaf3a_9ff6_429a_99b3_a2796af8b89b;

fn read(img: &Image, ptr: u64, len: usize) -> D9Result<&[u8]> {
    let at = img.offset(ptr, len).map_err(|_| INVALID)?;
    Ok(&img.mem[at..at + len])
}

fn output(img: &mut Image, ptr: u64, len: usize) -> D9Result<&mut [u8]> {
    let at = img.writable(ptr, len).map_err(|_| INVALID)?;
    Ok(&mut img.mem[at..at + len])
}

fn word(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(data[at..at + 4].try_into().unwrap())
}

fn put(data: &mut [u8], at: usize, n: u32) {
    data[at..at + 4].copy_from_slice(&n.to_le_bytes());
}

fn write(img: &mut Image, ptr: u64, values: &[u32]) -> D9Result<u64> {
    let data = output(img, ptr, 4 * values.len())?;
    for (i, &value) in values.iter().enumerate() {
        put(data, i * 4, value);
    }
    Ok(0)
}

fn pointer(img: &mut Image, ptr: u64, value: u64) -> D9Result<()> {
    img.put64(ptr, value).map_err(|_| INVALID)
}

fn stack(cpu: &Cpu, img: &Image, n: u64) -> D9Result<u64> {
    img.read64(cpu.gpr[4].checked_add(n * 8).ok_or(INVALID)?)
        .map_err(|_| INVALID)
}

fn iid(img: &Image, ptr: u64) -> D9Result<u128> {
    let mut bytes = <[u8; 16]>::try_from(read(img, ptr, 16)?).unwrap();
    bytes[..4].reverse();
    bytes[4..6].reverse();
    bytes[6..8].reverse();
    Ok(u128::from_be_bytes(bytes))
}

const FACTORY_METHODS: &[(usize, &str)] = &[
    (4, "GetAdapterCount"),
    (5, "GetAdapterIdentifier"),
    (6, "GetAdapterModeCount"),
    (7, "EnumAdapterModes"),
    (8, "GetAdapterDisplayMode"),
    (9, "CheckDeviceType"),
    (10, "CheckDeviceFormat"),
    (11, "CheckDeviceMultiSampleType"),
    (14, "GetDeviceCaps"),
    (15, "GetAdapterMonitor"),
    (16, "CreateDevice"),
];
const DEVICE_METHODS: &[(usize, &str)] = &[
    (3, "TestCooperativeLevel"),
    (4, "GetAvailableTextureMem"),
    (6, "GetDirect3D"),
    (7, "GetDeviceCaps"),
    (8, "GetDisplayMode"),
    (9, "GetCreationParameters"),
    (12, "Zero"),
    (15, "GetNumberOfSwapChains"),
    (18, "GetBackBuffer"),
    (28, "CreateRenderTarget"),
    (30, "UpdateSurface"),
    (32, "GetRenderTargetData"),
    (34, "StretchRect"),
    (35, "ColorFill"),
    (36, "CreateOffscreenPlainSurface"),
    (37, "SetRenderTarget"),
    (38, "GetRenderTarget"),
    (41, "BeginScene"),
    (42, "EndScene"),
    (43, "Clear"),
    (47, "SetViewport"),
    (48, "GetViewport"),
    (57, "SetRenderState"),
    (58, "GetRenderState"),
    (75, "SetScissorRect"),
    (76, "GetScissorRect"),
    (78, "GetSoftwareVertexProcessing"),
    (83, "DrawPrimitiveUP"),
    (84, "DrawIndexedPrimitiveUP"),
    (89, "SetFVF"),
    (90, "GetFVF"),
];
const SURFACE_METHODS: &[(usize, &str)] = &[
    (3, "GetDevice"),
    (7, "Zero"),
    (8, "Zero"),
    (10, "GetType"),
    (11, "GetContainer"),
    (12, "GetDesc"),
    (13, "LockRect"),
    (14, "UnlockRect"),
];
const TABLES: [(usize, &[(usize, &str)]); 3] = [
    (17, FACTORY_METHODS),
    (119, DEVICE_METHODS),
    (17, SURFACE_METHODS),
];
const COM: [&str; 3] = ["QueryInterface", "AddRef", "Release"];

pub(super) fn exports(op: &str) -> bool {
    op == "Direct3DCreate9"
        || op.strip_prefix("D9::").is_some_and(|name| {
            COM.contains(&name)
                || name == "Unsupported"
                || TABLES
                    .iter()
                    .any(|(_, methods)| methods.iter().any(|(_, method)| name == *method))
        })
}

#[derive(Default)]
pub(super) struct State {
    tables: [u64; 3],
    objects: BTreeMap<u64, Object>,
    allocated: usize,
}

#[derive(Clone, Copy)]
struct Object {
    refs: u32,
    kind: Kind,
}

#[derive(Clone, Copy)]
enum Kind {
    Factory,
    Device(Device),
    Surface(Surface),
}

#[derive(Clone, Copy)]
struct Device {
    factory: u64,
    focus: u64,
    flags: u32,
    back: u64,
    target: u64,
    viewport: [u32; 6],
    scissor: Rect,
    scene: bool,
    fvf: u32,
    settings: raster::Settings,
}

impl Device {
    fn bind(&mut self, id: u64, s: Surface) {
        self.target = id;
        self.viewport = [0, 0, s.width, s.height, 0, 1f32.to_bits()];
        self.scissor = s.full();
    }

    fn clip(self) -> Option<Rect> {
        let [x, y, w, h, _, _] = self.viewport;
        let viewport = Rect([x as i32, y as i32, (x + w) as i32, (y + h) as i32]);
        if self.settings.scissor {
            viewport.intersect(self.scissor)
        } else {
            Some(viewport)
        }
    }
}

impl State {
    fn device(&self, id: u64) -> D9Result<Device> {
        match self.objects.get(&id).map(|o| o.kind) {
            Some(Kind::Device(device)) => Ok(device),
            _ => Err(INVALID),
        }
    }

    fn surface(&self, id: u64, device: u64) -> D9Result<Surface> {
        match self.objects.get(&id).map(|o| o.kind) {
            Some(Kind::Surface(s)) if s.device == device => Ok(s),
            _ => Err(INVALID),
        }
    }

    fn add_ref(&mut self, id: u64) -> D9Result<u64> {
        let obj = self.objects.get_mut(&id).ok_or(INVALID)?;
        let retain = if obj.refs == 0
            && let Kind::Surface(s) = obj.kind
        {
            Some(s.device)
        } else {
            None
        };
        obj.refs = obj.refs.saturating_add(1);
        let value = obj.refs;
        if let Some(parent) = retain {
            self.add_ref(parent)?;
        }
        Ok(u64::from(value))
    }

    fn return_ref(&mut self, img: &mut Image, out: u64, id: u64) -> D9Result<u64> {
        pointer(img, out, id)?;
        self.add_ref(id)?;
        Ok(0)
    }
}

fn supported(format: u32) -> bool {
    matches!(format, A8R8G8B8 | X8R8G8B8)
}
fn caps(img: &mut Image, out: u64) -> D9Result<u64> {
    let data = output(img, out, 304)?;
    data.fill(0);
    put(data, 0, 1);
    put(data, 32, 0xf0);
    put(data, 36, 0x01000000);
    put(data, 44, 0x33);
    put(data, 48, 0x33);
    put(data, 56, 0x4008);
    put(data, 180, MAX_PRIMITIVES as u32);
    put(data, 184, MAX_VERTEX_INDEX as u32);
    put(data, 188, 1);
    put(data, 192, MAX_STRIDE as u32);
    put(data, 232, 1);
    put(data, 240, 1);
    put(data, 244, 0x01000100);
    Ok(0)
}

fn display(img: &mut Image, out: u64) -> D9Result<u64> {
    write(
        img,
        out,
        &[
            DESKTOP_MODE.width,
            DESKTOP_MODE.height,
            DESKTOP_MODE.hz,
            X8R8G8B8,
        ],
    )
}

impl System {
    fn d9_alloc(&mut self, img: &mut Image, kind: usize, size: usize) -> D9Result<u64> {
        if self.d3d9.objects.len() >= 4096 {
            return Err(OOM);
        }
        let mut table = self.d3d9.tables[kind];
        if table == 0 {
            let module = self.module("d3d9.dll").ok_or(UNAVAILABLE)?;
            let (count, methods) = TABLES[kind];
            let mut names = vec!["Unsupported"; count];
            names[..3].copy_from_slice(&COM);
            for &(i, name) in methods {
                names[i] = name;
            }
            table = self.alloc(img, (8 * count) as u64).map_err(|_| OOM)?;
            for (i, name) in names.iter().enumerate() {
                let method = self
                    .resolve(img, module, format!("D9::{name}"))
                    .map_err(|_| OOM)?;
                pointer(img, table + 8 * i as u64, method)?;
            }
            self.d3d9.tables[kind] = table;
        }
        let id = self.alloc(img, (16 + size) as u64).map_err(|_| OOM)?;
        pointer(img, id, table)?;
        Ok(id)
    }

    fn d9_drop_surface(&mut self, id: u64) {
        if let Some(Object {
            kind: Kind::Surface(s),
            refs: 0,
        }) = self.d3d9.objects.get(&id)
        {
            self.d3d9.allocated -= s.bytes();
            self.d3d9.objects.remove(&id);
            self.free(id);
        }
    }

    fn d9_release(&mut self, id: u64) -> D9Result<u64> {
        let obj = self.d3d9.objects.get_mut(&id).ok_or(INVALID)?;
        obj.refs = obj.refs.checked_sub(1).ok_or(INVALID)?;
        if obj.refs > 0 {
            return Ok(obj.refs as u64);
        }
        match obj.kind {
            Kind::Surface(s) => {
                let dev = self.d3d9.device(s.device)?;
                // Back buffers and bound targets survive with no external references.
                if id != dev.back && id != dev.target {
                    self.d9_drop_surface(id);
                }
                self.d9_release(s.device)?;
                return Ok(0);
            }
            Kind::Device(dev) => {
                self.d9_drop_surface(dev.back);
                if dev.target != dev.back {
                    self.d9_drop_surface(dev.target);
                }
                self.d9_release(dev.factory)?;
            }
            Kind::Factory => {}
        }
        self.d3d9.objects.remove(&id);
        self.free(id);
        Ok(0)
    }

    pub(super) fn d3d9_call(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> u64 {
        self.direct3d9(op, cpu, img)
            .unwrap_or_else(|hr| if op == "Direct3DCreate9" { 0 } else { hr })
    }

    fn direct3d9(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> D9Result<u64> {
        if op == "Direct3DCreate9" {
            let id = self.d9_alloc(img, 0, 0)?;
            self.d3d9.objects.insert(
                id,
                Object {
                    refs: 1,
                    kind: Kind::Factory,
                },
            );
            return Ok(id);
        }
        let name = op.strip_prefix("D9::").ok_or(UNAVAILABLE)?;
        let [id, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let kind = self.d3d9.objects.get(&id).ok_or(INVALID)?.kind;
        match name {
            "QueryInterface" => {
                pointer(img, c, 0)?;
                let guid = iid(img, b)?;
                if guid != UNKNOWN
                    && !matches!(
                        (kind, guid),
                        (Kind::Factory, D3D9)
                            | (Kind::Device(_), DEVICE)
                            | (Kind::Surface(_), RESOURCE | SURFACE)
                    )
                {
                    return Err(NO_INTERFACE);
                }
                return self.d3d9.return_ref(img, c, id);
            }
            "AddRef" => return self.d3d9.add_ref(id),
            "Release" => return self.d9_release(id),
            "Zero" => return Ok(0),
            _ => {}
        }
        match kind {
            Kind::Factory => self.d9_factory(name, cpu, img),
            Kind::Surface(s) => self.d9_surface_method(s, name, cpu, img),
            Kind::Device(mut dev) => {
                let target = self.d3d9.surface(dev.target, id)?;
                match name {
                    "TestCooperativeLevel" => return Ok(0),
                    "GetAvailableTextureMem" => {
                        return Ok((MAX_MEMORY - self.d3d9.allocated) as u64);
                    }
                    "GetDirect3D" => return self.d3d9.return_ref(img, b, dev.factory),
                    "GetDeviceCaps" => return caps(img, b),
                    "GetDisplayMode" if b as u32 == 0 => return display(img, c),
                    "GetDisplayMode" => return Err(INVALID),
                    "GetCreationParameters" => {
                        let data = output(img, b, 24)?;
                        data.fill(0);
                        put(data, 4, 1);
                        data[8..16].copy_from_slice(&dev.focus.to_le_bytes());
                        put(data, 16, dev.flags);
                        return Ok(0);
                    }
                    "GetNumberOfSwapChains" | "GetSoftwareVertexProcessing" => return Ok(1),
                    "GetBackBuffer" => {
                        let out = stack(cpu, img, 5)?;
                        pointer(img, out, 0)?;
                        if (b | c | d) as u32 != 0 {
                            return Err(INVALID);
                        }
                        return self.d3d9.return_ref(img, out, dev.back);
                    }
                    "CreateRenderTarget" | "CreateOffscreenPlainSurface" => {
                        return self.d9_create_surface(name, cpu, img);
                    }
                    "SetRenderTarget" => {
                        if b as u32 != 0 {
                            return Err(INVALID);
                        }
                        let s = self.d3d9.surface(c, id)?;
                        if !s.render || s.locked {
                            return Err(INVALID);
                        }
                        if dev.target != c && dev.target != dev.back {
                            self.d9_drop_surface(dev.target);
                        }
                        dev.bind(c, s);
                    }
                    "GetRenderTarget" => {
                        pointer(img, c, 0)?;
                        if b as u32 != 0 {
                            return Err(if (b as u32) < 4 { NOT_FOUND } else { INVALID });
                        }
                        return self.d3d9.return_ref(img, c, dev.target);
                    }
                    "UpdateSurface" | "GetRenderTargetData" | "StretchRect" | "ColorFill" => {
                        return self.d3d9.transfer(name, cpu, img);
                    }
                    "BeginScene" | "EndScene" => {
                        let begin = name == "BeginScene";
                        if dev.scene == begin {
                            return Err(INVALID);
                        }
                        dev.scene = begin;
                    }
                    "Clear" => return target.clear(dev, cpu, img),
                    "SetViewport" => {
                        let data = read(img, b, 24)?;
                        let vp: [u32; 6] = std::array::from_fn(|i| word(data, i * 4));
                        if vp[2] == 0
                            || vp[3] == 0
                            || vp[0] as u64 + vp[2] as u64 > target.width as u64
                            || vp[1] as u64 + vp[3] as u64 > target.height as u64
                            || !vp[4..].iter().all(|&n| f32::from_bits(n).is_finite())
                        {
                            return Err(INVALID);
                        }
                        dev.viewport = vp;
                    }
                    "GetViewport" => return write(img, b, &dev.viewport),
                    "SetScissorRect" => dev.scissor = Rect::read(img, b)?,
                    "GetScissorRect" => return write(img, b, &dev.scissor.0.map(|n| n as u32)),
                    "SetRenderState" => dev.settings.set(b as u32, c as u32)?,
                    "GetRenderState" => return write(img, c, &[dev.settings.get(b as u32)?]),
                    "SetFVF" => match b as u32 {
                        0 => return Ok(0),
                        0x44 => dev.fvf = 0x44,
                        _ => return Err(UNAVAILABLE),
                    },
                    "GetFVF" => return write(img, b, &[dev.fvf]),
                    "DrawPrimitiveUP" | "DrawIndexedPrimitiveUP" => {
                        return raster::draw(
                            img,
                            cpu,
                            dev,
                            target,
                            name == "DrawIndexedPrimitiveUP",
                        );
                    }
                    _ => return Err(UNAVAILABLE),
                }
                self.d3d9.objects.get_mut(&id).unwrap().kind = Kind::Device(dev);
                Ok(0)
            }
        }
    }

    fn d9_factory(&mut self, name: &str, cpu: &Cpu, img: &mut Image) -> D9Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2] as u32 as u64, cpu.gpr[8], cpu.gpr[9]];
        match name {
            "GetAdapterCount" => return Ok(1),
            "GetAdapterMonitor" => return Ok(if b == 0 { DISPLAY_MONITOR } else { 0 }),
            "GetAdapterModeCount" => return Ok(u64::from(b == 0 && c as u32 == X8R8G8B8)),
            _ if b != 0 => return Err(INVALID),
            "GetAdapterIdentifier" => {
                let data = output(img, d, 1104)?;
                data.fill(0);
                for (at, bytes) in [
                    (0, &b"black.dll"[..]),
                    (512, &b"Black CPU rasterizer"[..]),
                    (1024, &br"\\.\DISPLAY1"[..]),
                ] {
                    data[at..at + bytes.len()].copy_from_slice(bytes);
                }
                return Ok(0);
            }
            "GetAdapterDisplayMode" => return display(img, c),
            "EnumAdapterModes" if c as u32 == X8R8G8B8 && d as u32 == 0 => {
                return display(img, stack(cpu, img, 5)?);
            }
            _ if c as u32 != 1 => return Err(UNAVAILABLE),
            "CheckDeviceType" if d as u32 == X8R8G8B8 && stack(cpu, img, 6)? as u32 != 0 => {
                let fmt = stack(cpu, img, 5)? as u32;
                if fmt != 0 && !supported(fmt) {
                    return Err(UNAVAILABLE);
                }
            }
            "CheckDeviceFormat"
                if d as u32 == X8R8G8B8
                    && stack(cpu, img, 5)? as u32 <= 1
                    && stack(cpu, img, 6)? as u32 == 1
                    && supported(stack(cpu, img, 7)? as u32) => {}
            "CheckDeviceMultiSampleType"
                if supported(d as u32)
                    && stack(cpu, img, 5)? as u32 != 0
                    && stack(cpu, img, 6)? as u32 == 0 =>
            {
                let levels = stack(cpu, img, 7)?;
                if levels != 0 {
                    write(img, levels, &[1])?;
                }
            }
            "GetDeviceCaps" => return caps(img, d),
            "CreateDevice" => {
                let flags = stack(cpu, img, 5)? as u32;
                let pp = stack(cpu, img, 6)?;
                let out = stack(cpu, img, 7)?;
                pointer(img, out, 0)?;
                let params = output(img, pp, 64)?;
                let window = u64::from_le_bytes(params[32..40].try_into().unwrap());
                let (w, h) = self
                    .windows
                    .surface(if window == 0 { d } else { window })
                    .ok_or(INVALID)?;
                let width = match word(params, 0) {
                    0 => w,
                    n => n,
                };
                let height = match word(params, 4) {
                    0 => h,
                    n => n,
                };
                let fmt = match word(params, 8) {
                    0 => X8R8G8B8,
                    n => n,
                };
                let options = word(params, 52);
                if flags & !6 != 0x20
                    || !supported(fmt)
                    || word(params, 12) > 1
                    || word(params, 16) != 0
                    || word(params, 20) != 0
                    || !matches!(word(params, 24), 1 | 3)
                    || word(params, 40) == 0
                    || word(params, 44) != 0
                    || options & !1 != 0
                {
                    return Err(UNAVAILABLE);
                }
                let id = self.d9_alloc(img, 1, 0)?;
                let s = Surface::new(id, width, height, fmt, 0, true, options & 1 != 0);
                let back = match self.d9_surface(img, s) {
                    Ok(x) => x,
                    Err(e) => {
                        self.free(id);
                        return Err(e);
                    }
                };
                let mut device = Device {
                    factory: a,
                    focus: d,
                    flags,
                    back,
                    target: back,
                    viewport: [0; 6],
                    scissor: s.full(),
                    scene: false,
                    fvf: 0,
                    settings: Default::default(),
                };
                device.bind(back, s);
                self.d3d9.objects.insert(
                    id,
                    Object {
                        refs: 1,
                        kind: Kind::Device(device),
                    },
                );
                self.d3d9.add_ref(a)?;
                write(img, pp, &[width, height, fmt, 1])?;
                pointer(img, out, id)?;
            }
            _ => return Err(UNAVAILABLE),
        }
        Ok(0)
    }
}

#[cfg(test)]
mod tests;
