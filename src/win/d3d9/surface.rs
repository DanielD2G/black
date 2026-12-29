use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Rect(pub [i32; 4]);

impl Rect {
    pub fn read(img: &Image, ptr: u64) -> D9Result<Self> {
        let raw = read(img, ptr, 16)?;
        Ok(Self(std::array::from_fn(|i| word(raw, i * 4) as i32)))
    }

    pub fn intersect(self, other: Self) -> Option<Self> {
        let [x, y, r, b] = self.0;
        let [u, v, w, h] = other.0;
        let rect = [x.max(u), y.max(v), r.min(w), b.min(h)];
        (rect[0] < rect[2] && rect[1] < rect[3]).then_some(Self(rect))
    }

    fn width(self) -> usize {
        (self.0[2] - self.0[0]) as usize
    }
    fn height(self) -> usize {
        (self.0[3] - self.0[1]) as usize
    }
}

#[derive(Clone, Copy)]
pub(super) struct Surface {
    pub device: u64,
    pub width: u32,
    pub height: u32,
    pub format: u32,
    pub pool: u32,
    pub render: bool,
    pub lockable: bool,
    pub locked: bool,
    pub pixels: u64,
}

impl Surface {
    pub fn new(
        device: u64,
        width: u32,
        height: u32,
        format: u32,
        pool: u32,
        render: bool,
        lockable: bool,
    ) -> Self {
        Self {
            device,
            width,
            height,
            format,
            pool,
            render,
            lockable,
            locked: false,
            pixels: 0,
        }
    }
    pub fn bytes(self) -> usize {
        self.width as usize * self.height as usize * 4
    }
    pub fn full(self) -> Rect {
        Rect([0, 0, self.width as i32, self.height as i32])
    }
    pub fn buffer(self, img: &mut Image) -> D9Result<&mut [[u8; 4]]> {
        if self.locked {
            return Err(INVALID);
        }
        Ok(output(img, self.pixels, self.bytes())?
            .as_chunks_mut::<4>()
            .0)
    }

    fn rect(self, img: &Image, ptr: u64) -> D9Result<Rect> {
        if ptr == 0 {
            return Ok(self.full());
        }
        let rect = Rect::read(img, ptr)?;
        if self.full().intersect(rect) == Some(rect) {
            Ok(rect)
        } else {
            Err(INVALID)
        }
    }

    fn fill(self, pixels: &mut [[u8; 4]], rect: Rect, value: u32) {
        let color = if self.format == X8R8G8B8 {
            value | 0xff000000
        } else {
            value
        };
        let [x, y, right, bottom] = rect.0.map(|n| n as usize);
        let width = self.width as usize;
        if x == 0 && right == width {
            pixels[y * width..bottom * width].fill(color.to_le_bytes());
        } else {
            for row in y..bottom {
                pixels[row * width + x..row * width + right].fill(color.to_le_bytes());
            }
        }
    }

    pub fn clear(self, dev: Device, cpu: &Cpu, img: &mut Image) -> D9Result<u64> {
        let count = cpu.gpr[2] as u32 as usize;
        let ptr = cpu.gpr[8];
        if cpu.gpr[9] as u32 != 1 || count > 65536 {
            return Err(INVALID);
        }
        let color = stack(cpu, img, 5)? as u32;
        let Some(clip) = dev.clip() else { return Ok(0) };
        if count == 0 || ptr == 0 {
            self.fill(self.buffer(img)?, clip, color);
        } else {
            let rects: Vec<_> = read(img, ptr, count * 16)?
                .as_chunks::<16>()
                .0
                .iter()
                .filter_map(|r| {
                    clip.intersect(Rect(std::array::from_fn(|i| word(r, i * 4) as i32)))
                })
                .collect();
            let pixels = self.buffer(img)?;
            for r in rects {
                self.fill(pixels, r, color);
            }
        }
        Ok(0)
    }
}

impl System {
    pub(super) fn d9_surface(&mut self, img: &mut Image, mut s: Surface) -> D9Result<u64> {
        if !(1..=8192).contains(&s.width) || !(1..=8192).contains(&s.height) {
            return Err(INVALID);
        }
        if !supported(s.format) {
            return Err(UNAVAILABLE);
        }
        if s.bytes() > MAX_MEMORY - self.d3d9.allocated {
            return Err(VIDEO_OOM);
        }
        let id = self.d9_alloc(img, 2, s.bytes())?;
        s.pixels = id + 16;
        self.d3d9.allocated += s.bytes();
        self.d3d9.objects.insert(
            id,
            Object {
                refs: 0,
                kind: Kind::Surface(s),
            },
        );
        Ok(id)
    }

    pub(super) fn d9_create_surface(
        &mut self,
        name: &str,
        cpu: &Cpu,
        img: &mut Image,
    ) -> D9Result<u64> {
        let rt = name == "CreateRenderTarget";
        let index = if rt { 8 } else { 6 };
        let out = stack(cpu, img, index)?;
        pointer(img, out, 0)?;
        if stack(cpu, img, index + 1)? != 0 {
            return Err(UNAVAILABLE);
        }
        let param = stack(cpu, img, 5)? as u32;
        let (pool, lockable) = if rt {
            if param != 0 || stack(cpu, img, 6)? as u32 != 0 {
                return Err(UNAVAILABLE);
            }
            (0, stack(cpu, img, 7)? as u32 != 0)
        } else {
            if !matches!(param, 0 | 2 | 3) {
                return Err(INVALID);
            }
            (param, true)
        };
        let s = Surface::new(
            cpu.gpr[1],
            cpu.gpr[2] as u32,
            cpu.gpr[8] as u32,
            cpu.gpr[9] as u32,
            pool,
            rt,
            lockable,
        );
        let id = self.d9_surface(img, s)?;
        self.d3d9.return_ref(img, out, id)
    }

    pub(super) fn d9_surface_method(
        &mut self,
        mut s: Surface,
        name: &str,
        cpu: &Cpu,
        img: &mut Image,
    ) -> D9Result<u64> {
        let [a, b, c] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
        match name {
            "GetDevice" => return self.d3d9.return_ref(img, b, s.device),
            "GetContainer" => {
                pointer(img, c, 0)?;
                if self.d3d9.device(s.device)?.back == a
                    || !matches!(iid(img, b)?, UNKNOWN | DEVICE)
                {
                    return Err(NO_INTERFACE);
                }
                return self.d3d9.return_ref(img, c, s.device);
            }
            "GetType" => return Ok(1),
            "GetDesc" => {
                return write(
                    img,
                    b,
                    &[
                        s.format,
                        1,
                        s.render as u32,
                        s.pool,
                        0,
                        0,
                        s.width,
                        s.height,
                    ],
                );
            }
            "LockRect" => {
                if s.locked || !s.lockable {
                    return Err(INVALID);
                }
                let r = s.rect(img, c)?;
                let pos = (r.0[1] as u64 * u64::from(s.width) + r.0[0] as u64) * 4;
                img.writable(s.pixels, s.bytes()).map_err(|_| INVALID)?;
                let out = output(img, b, 16)?;
                put(out, 0, s.width * 4);
                out[8..16].copy_from_slice(&(s.pixels + pos).to_le_bytes());
                s.locked = true;
            }
            "UnlockRect" if s.locked => s.locked = false,
            "UnlockRect" => return Err(INVALID),
            _ => return Err(UNAVAILABLE),
        }
        self.d3d9.objects.get_mut(&a).unwrap().kind = Kind::Surface(s);
        Ok(0)
    }
}

impl State {
    pub(super) fn transfer(&self, name: &str, cpu: &Cpu, img: &mut Image) -> D9Result<u64> {
        let [device, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let src = self.surface(b, device)?;
        if src.locked {
            return Err(INVALID);
        }
        if name == "ColorFill" {
            if src.pool != 0 {
                return Err(INVALID);
            }
            let rect = src.rect(img, c)?;
            src.fill(src.buffer(img)?, rect, d as u32);
            return Ok(0);
        }
        let readback = name == "GetRenderTargetData";
        let dest = if readback { c } else { d };
        let dst = self.surface(dest, device)?;
        if dst.locked || dest == b || dst.format != src.format {
            return Err(INVALID);
        }
        let sr = if readback {
            src.full()
        } else {
            src.rect(img, c)?
        };
        let dr = match name {
            "GetRenderTargetData" if src.render && dst.pool == 2 && src.full() == dst.full() => {
                dst.full()
            }
            "UpdateSurface" if src.pool == 2 && dst.pool == 0 => {
                let ptr = stack(cpu, img, 5)?;
                let (x, y) = if ptr == 0 {
                    (0, 0)
                } else {
                    let point = read(img, ptr, 8)?;
                    (word(point, 0) as usize, word(point, 4) as usize)
                };
                if x + sr.width() > dst.width as usize || y + sr.height() > dst.height as usize {
                    return Err(INVALID);
                }
                Rect([
                    x as i32,
                    y as i32,
                    (x + sr.width()) as i32,
                    (y + sr.height()) as i32,
                ])
            }
            "StretchRect" if src.pool == 0 && dst.pool == 0 && dst.render => {
                if stack(cpu, img, 6)? as u32 > 1 {
                    return Err(UNAVAILABLE);
                }
                dst.rect(img, stack(cpu, img, 5)?)?
            }
            _ => return Err(INVALID),
        };
        let from = img.offset(src.pixels, src.bytes()).map_err(|_| INVALID)?;
        let to = img.writable(dst.pixels, dst.bytes()).map_err(|_| INVALID)?;
        if sr == src.full() && dr == dst.full() && sr == dr {
            img.mem.copy_within(from..from + src.bytes(), to);
            return Ok(0);
        }
        // Sample pixel centers. Keep the source row borrowed only until
        // the scaled row is ready, then prepare one guest write for it.
        let mut columns = Vec::new();
        let mut row = Vec::new();
        if sr.width() != dr.width() {
            columns.extend((0..dr.width()).map(|x| (2 * x + 1) * sr.width() / (2 * dr.width())));
            row.resize(dr.width(), [0; 4]);
        }
        for y in 0..dr.height() {
            let sy = sr.0[1] as usize + (2 * y + 1) * sr.height() / (2 * dr.height());
            let source = from + 4 * (sy * src.width as usize + sr.0[0] as usize);
            let dest = to + 4 * ((dr.0[1] as usize + y) * dst.width as usize + dr.0[0] as usize);
            if sr.width() == dr.width() {
                img.mem.copy_within(source..source + 4 * sr.width(), dest);
            } else {
                let pixels = img.mem[source..source + 4 * sr.width()].as_chunks::<4>().0;
                for (pixel, &x) in row.iter_mut().zip(&columns) {
                    *pixel = pixels[x];
                }
                img.mem[dest..dest + 4 * dr.width()].copy_from_slice(row.as_flattened());
            }
        }
        Ok(0)
    }
}
