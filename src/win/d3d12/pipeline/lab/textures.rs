use super::resources::{bytes, extended_bytes};
use super::validate::slot;
use super::*;
use d3d11::lab::word;

const PREFIX: usize = 28;
const CHUNK: usize = (MAX - PREFIX) & !3;
const EXTENDED_PREFIX: usize = 36;
const EXTENDED_CHUNK: usize = (MAX - EXTENDED_PREFIX) & !3;

unsafe extern "C" {
    fn black_surface_create12(
        g: *mut c_void,
        w: u32,
        h: u32,
        format: u32,
        flags: u32,
        out: *mut *mut c_void,
    ) -> i32;
    fn black_mip_create12(
        g: *mut c_void,
        w: u32,
        h: u32,
        levels: u32,
        format: u32,
        flags: u32,
        out: *mut *mut c_void,
    ) -> i32;
    fn black_volume_create12(
        g: *mut c_void,
        w: u32,
        h: u32,
        depth: u32,
        format: u32,
        flags: u32,
        out: *mut *mut c_void,
    ) -> i32;
    fn black_surface_view12(g: *mut c_void, s: *mut c_void, format: u32) -> i32;
    fn black_surface_release12(g: *mut c_void, s: *mut c_void);
    fn black_surface_clear12(g: *mut c_void, s: *mut c_void, format: u32, color: *const f32)
    -> i32;
}

#[derive(Clone, Copy, PartialEq)]
struct Extension {
    depth: u32,
    levels: u32,
    size: usize,
}

#[derive(Default, Clone, Copy)]
struct Entry {
    raw: *mut c_void,
    desc: [u32; 3],
    extension: Option<Extension>,
    sequence: u32,
    flags: u32,
    line: bool,
    x4: bool,
    readable: bool,
    alternate: bool,
}

impl Entry {
    fn size(&self) -> usize {
        self.extension.map_or_else(
            || bytes(self.desc) * if self.x4 { 4 } else { 1 },
            |e| e.size,
        )
    }

    fn view(&self, id: u32) -> Result<u32> {
        let format = views(self.desc[2])[usize::from(id & ALTERNATE_VIEW != 0)];
        if format == 0 || self.x4 && id & ALTERNATE_VIEW != 0 {
            return Err("invalid alternate D3D12 display view".into());
        }
        Ok(format)
    }

    fn allocate(&mut self, gpu: *mut c_void) -> Result<()> {
        let [w, h, format] = self.desc;
        let mut raw = std::ptr::null_mut();
        let result = unsafe {
            match self.extension {
                Some(Extension {
                    depth: 0, levels, ..
                }) => black_mip_create12(gpu, w, h, levels, format, self.flags, &mut raw),
                Some(volume) => {
                    black_volume_create12(gpu, w, h, volume.depth, format, self.flags, &mut raw)
                }
                None if self.x4 => {
                    surfaces::black_msaa_create12(gpu, w, h, format, self.flags, 4, &mut raw)
                }
                None if format == 40 && self.flags == 0 => {
                    black_surface_create12(gpu, w, h, format, 2, &mut raw)
                }
                None => black_surface_create12(gpu, w, h, format, self.flags, &mut raw),
            }
        };
        vk(result, "display texture")?;
        if let Err(e) = vk(
            unsafe {
                black_surface_view12(gpu, raw, if format == 39 { 40 } else { views(format)[0] })
            },
            "display texture view",
        ) {
            unsafe { black_surface_release12(gpu, raw) };
            return Err(e);
        }
        self.raw = raw;
        Ok(())
    }
}

fn sampled_color(format: u32) -> bool {
    layout::sampled_view(views(format)[0])
}

fn valid_line([_, h, format]: [u32; 3]) -> bool {
    h == 1 && matches!(format, 27..=29 | 87 | 90 | 91)
}

#[derive(Default)]
pub(super) struct Textures {
    images: Vec<Entry>,
    page: Page,
    pending: Option<(usize, usize)>,
    pending_rows: Option<[u32; 2]>,
    allocated: usize,
}

struct Packet<'a> {
    sequence: u32,
    index: usize,
    desc: [u32; 3],
    line: bool,
    extension: Option<Extension>,
    offset: usize,
    rows: Option<[u32; 2]>,
    size: usize,
    data: &'a [u8],
}

impl Textures {
    pub(super) fn ready(&self) -> Result<()> {
        if self.pending.is_some() {
            return Err("incomplete D3D12 display texture".into());
        }
        Ok(())
    }

    fn lookup(&self, id: u32) -> Result<(&Entry, u32)> {
        self.ready()?;
        let index = slot(id & !ALTERNATE_VIEW, MAX_TEXTURES)?;
        let image = self
            .images
            .get(index)
            .filter(|e| {
                !e.raw.is_null()
                    && !e.x4
                    && !matches!(e.desc[2], 20 | 40)
                    && (e.readable || e.desc[2] == 39)
            })
            .ok_or("missing D3D12 display texture")?;
        let format = image.view(id)?;
        Ok((image, if format == 39 { 41 } else { format }))
    }

    pub(super) fn image(&self, id: u32) -> Result<(*mut c_void, u32, [u32; 3])> {
        self.ready()?;
        if let Some(entry) = self.images.get(slot(id & !ALTERNATE_VIEW, MAX_TEXTURES)?)
            && entry.desc[2] == 40
        {
            if id & ALTERNATE_VIEW != 0
                || entry.x4
                || entry.flags != 2
                || entry.raw.is_null()
                || !entry.readable
                || entry.extension.is_some()
                || entry.line
            {
                return Err("invalid D3D12 display depth readback".into());
            }
            return Ok((entry.raw, 40, [entry.desc[0], entry.desc[1], 1]));
        }
        let (image, format) = self.lookup(id)?;
        let depth = image.extension.map_or(1, |e| e.depth);
        if image.desc[2] == 39 {
            return Err("unsupported D3D12 display depth readback".into());
        }
        if depth == 0 {
            return Err("unsupported D3D12 display mip chain readback".into());
        }
        let [w, h, _] = image.desc;
        Ok((image.raw, format, [w, h, depth]))
    }

    pub(super) fn sample(
        &mut self,
        gpu: *mut c_void,
        id: u32,
        layers: u32,
    ) -> Result<(*mut c_void, u32)> {
        let (image, format) = self.lookup(id)?;
        let expected = if image.line {
            d3d11::Binding::TEXTURE1D
        } else if image.extension.is_some_and(|e| e.depth != 0) {
            u32::MAX - 1
        } else {
            1
        };
        if layers != expected {
            return Err("D3D12 display texture dimension mismatch".into());
        }
        let raw = image.raw;
        if id & ALTERNATE_VIEW != 0 {
            let entry = &mut self.images[(id & !ALTERNATE_VIEW) as usize - 1];
            if !entry.alternate {
                vk(
                    unsafe { black_surface_view12(gpu, raw, format) },
                    "alternate display texture view",
                )?;
                entry.alternate = true;
            }
        }
        Ok((raw, format))
    }

    fn surface(&self, b: &[u8]) -> Result<(usize, Entry)> {
        self.ready()?;
        if b.len() != PREFIX
            || !matches!(
                word(b, 0),
                SURFACE
                    | MSAA_SURFACE
                    | EMPTY_TEXTURE
                    | LINE_SURFACE
                    | EMPTY_LINE
                    | VOLUME_SURFACE
                    | MIP_SURFACE
            )
        {
            return Err("invalid D3D12 display surface record".into());
        }
        let sequence = word(b, 4);
        let index = slot(word(b, 8), MAX_TEXTURES)?;
        let desc @ [w, h, format] = [12, 16, 20].map(|i| word(b, i));
        let packed = word(b, 24);
        let (flags, extension) = if word(b, 0) == MIP_SURFACE {
            let levels = packed >> 16;
            if packed & 65535 != 4 || !surfaces::float_mip_format(format) {
                return Err("invalid D3D12 display mip usage".into());
            }
            let size = extended_bytes(desc, 0, levels).ok_or("invalid D3D12 display mip levels")?;
            (
                4,
                Some(Extension {
                    depth: 0,
                    levels,
                    size,
                }),
            )
        } else if word(b, 0) == VOLUME_SURFACE {
            let depth = packed >> 16;
            if !surfaces::float_volume(format) || packed & 65535 != 4 || depth == 0 {
                return Err("invalid D3D12 display volume usage".into());
            }
            let size =
                extended_bytes(desc, depth, 1).ok_or("invalid D3D12 display volume extent")?;
            (
                4,
                Some(Extension {
                    depth,
                    levels: 1,
                    size,
                }),
            )
        } else {
            (packed, None)
        };
        let empty = matches!(word(b, 0), EMPTY_TEXTURE | EMPTY_LINE);
        let line = word(b, 0) & LINE != 0;
        let x4 = word(b, 0) == MSAA_SURFACE;
        let valid = if extension.is_some() {
            true
        } else if x4 {
            matches!(
                (format, flags),
                (9 | 10 | 27 | 28 | 87 | 90, 1) | (39 | 40, 2)
            )
        } else if line {
            valid_line(desc) && flags == u32::from(!empty)
        } else if empty {
            flags == 0 && sampled_color(format)
        } else {
            matches!(
                (format, flags),
                (
                    RGBA16_UNORM | 24 | 26
                        ..=28
                            | 34
                            | RG16_UNORM
                            | R32_FLOAT
                            | RG32_FLOAT
                            | 48
                            | 49
                            | 53
                            | 54
                            | 56
                            | 60
                            | 61,
                    1 | 4 | 5
                ) | (10 | RGBA32_FLOAT, 1 | 5)
                    | (29 | 87 | 90 | 91, 1)
                    | (20 | 39 | 40, 2)
            )
        };
        if sequence == 0
            || sequence < self.page.sequence
            || !(1..=4096).contains(&w)
            || !(1..=4096).contains(&h)
            || !valid
            || self.images.get(index).is_some_and(|e| !e.raw.is_null())
        {
            return Err("invalid D3D12 display surface extent, slot or usage".into());
        }
        let size = extension.map_or_else(|| bytes(desc) * if x4 { 4 } else { 1 }, |v| v.size);
        if size > MAX_TEXTURE_BYTES - self.allocated {
            return Err("D3D12 display texture cache full".into());
        }
        Ok((
            index,
            Entry {
                desc,
                sequence,
                flags,
                extension,
                line,
                x4,
                // The native bind initializes never-written committed SRVs on first read.
                readable: empty,
                ..Default::default()
            },
        ))
    }

    pub(super) fn create(&mut self, gpu: *mut c_void, b: &[u8]) -> Result<()> {
        let (index, mut entry) = self.surface(b)?;
        entry.allocate(gpu)?;
        self.page.frame(entry.sequence);
        self.allocated += entry.size();
        if self.images.len() <= index {
            self.images.resize(index + 1, Entry::default());
        }
        self.images[index] = entry;
        Ok(())
    }

    fn writable_mips(&self, id: u32) -> Result<&Entry> {
        self.ready()?;
        self.images
            .get(slot(id, MAX_TEXTURES)?)
            .filter(|e| {
                !e.raw.is_null()
                    && !e.x4
                    && !e.line
                    && e.flags == 4
                    && surfaces::float_mip_format(e.desc[2])
                    && e.extension
                        .is_some_and(|ext| ext.depth == 0 && ext.levels > 1)
            })
            .ok_or_else(|| "invalid D3D12 display mip surface".into())
    }

    pub(super) fn mip(&self, id: u32, mip: u32, read: bool) -> Result<(*mut c_void, [u32; 4])> {
        let e = self.writable_mips(id)?;
        if mip >= e.extension.unwrap().levels || read && !e.readable {
            return Err("invalid D3D12 display mip access".into());
        }
        let [w, h, format] = e.desc;
        Ok((e.raw, [(w >> mip).max(1), (h >> mip).max(1), 1, format]))
    }

    pub(super) fn copy_mip(
        &mut self,
        gpu: *mut c_void,
        id: u32,
        mip: u32,
        source: u32,
    ) -> Result<()> {
        let out = self.writable_mips(id)?;
        let levels = out.extension.unwrap().levels;
        let [w, h, format] = out.desc;
        let (range, desc, extension) = if mip == u32::MAX {
            (0..levels, out.desc, out.extension)
        } else if mip < levels {
            (
                mip..mip + 1,
                [(w >> mip).max(1), (h >> mip).max(1), format],
                None,
            )
        } else {
            return Err("invalid D3D12 display mip copy".into());
        };
        let src = self
            .images
            .get(slot(source, MAX_TEXTURES)?)
            .filter(|e| {
                !e.raw.is_null()
                    && e.readable
                    && !e.x4
                    && !e.line
                    && e.flags == 0
                    && e.desc == desc
                    && e.extension == extension
            })
            .ok_or("invalid D3D12 display mip staging image")?;
        for (from, level) in range.enumerate() {
            vk(
                unsafe {
                    surfaces::black_surface_copy12(gpu, out.raw, level, src.raw, from as u32)
                },
                "display mip copy",
            )?;
        }
        self.written(id)
    }

    pub(super) fn clear_output(&self, id: u32) -> Result<(*mut c_void, u32, [u32; 2])> {
        self.ready()?;
        let image = self
            .images
            .get(slot(id, MAX_TEXTURES)?)
            .filter(|e| !e.raw.is_null() && !e.x4 && !e.line && e.flags & 4 != 0)
            .ok_or("invalid D3D12 display UAV clear output")?;
        let [w, h, resource] = image.desc;
        let format = views(resource)[0];
        if let Some(ext) = image.extension {
            if !surfaces::float_volume(format)
                || image.flags != 4
                || ext.depth == 0
                || ext.levels != 1
            {
                return Err("unsupported D3D12 display volume clear".into());
            }
        } else if format != RGBA8 && !(matches!(format, 10 | RGBA32_FLOAT) && image.flags == 5) {
            return Err("unsupported D3D12 display UAV clear format".into());
        }
        Ok((image.raw, format, [w, h]))
    }
    pub(super) fn output(&self, id: u32, flag: u32) -> Result<(*mut c_void, u32, [u32; 2])> {
        self.ready()?;
        let e = self
            .images
            .get(slot(id, MAX_TEXTURES)?)
            .filter(|e| {
                !e.raw.is_null()
                    && e.extension.is_none()
                    && matches!(flag, 1 | 2 | 4)
                    && e.flags & flag != 0
            })
            .ok_or("invalid D3D12 display texture output")?;
        let [w, h, format] = e.desc;
        let format = views(format)[0];
        if flag == 4 && !matches!(format, RGBA8 | R32_FLOAT | RG32_FLOAT) {
            return Err("unsupported D3D12 display storage format".into());
        }
        Ok((e.raw, format, [w, h]))
    }

    pub(super) fn check_samples(&self, id: u32, x4: bool) -> Result<()> {
        let actual = if id == 0 {
            false
        } else {
            self.images
                .get(slot(id, MAX_TEXTURES)?)
                .filter(|e| !e.raw.is_null())
                .ok_or("invalid D3D12 display surface")?
                .x4
        };
        if actual != x4 {
            return Err("D3D12 display sample count mismatch".into());
        }
        Ok(())
    }

    pub(super) fn resolve(
        &mut self,
        gpu: *mut c_void,
        src: u32,
        dst: u32,
        format: u32,
        display: [u32; 2],
    ) -> Result<()> {
        let (source, color, size) = self.output(src, 1)?;
        self.check_samples(src, true)?;
        if format != color
            || !matches!(format, 10 | RGBA8 | BGRA8)
            || (dst == 0 && format == 10)
            || !self.images[src as usize - 1].readable
        {
            return Err("invalid D3D12 display resolve source".into());
        }
        let (target, target_color, extent) = if dst == 0 {
            (std::ptr::null_mut(), format, display)
        } else {
            self.output(dst, 1)?
        };
        self.check_samples(dst, false)?;
        if color != target_color || extent != size {
            return Err("invalid D3D12 display resolve destination".into());
        }
        vk(
            unsafe { surfaces::black_surface_resolve12(gpu, target, source, format) },
            "display resolve",
        )?;
        if dst != 0 {
            self.written(dst)?;
        }
        Ok(())
    }

    pub(super) fn clear_color(&self, gpu: *mut c_void, id: u32, rgba: &[f32; 4]) -> Result<()> {
        let slot = id & !ALTERNATE_VIEW;
        let (surface, _, _) = self.output(slot, 1)?;
        let format = self.images[slot as usize - 1].view(id)?;
        vk(
            unsafe { black_surface_clear12(gpu, surface, format, rgba.as_ptr()) },
            "display surface clear",
        )
    }

    pub(super) fn prepare_draw(&self, gpu: *mut c_void, id: u32) -> Result<()> {
        let (surface, format, _) = self.output(id, 1)?;
        if !matches!(
            format,
            10 | R10G10B10A2_UNORM
                | R11G11B10_FLOAT
                | RG8_UNORM
                | RG16_FLOAT
                | RG16_UNORM
                | RGBA32_FLOAT
                | RG32_FLOAT
                | R32_FLOAT
                | R16_FLOAT
                | R16_UNORM
                | RGBA16_UNORM
                | RGBA8
                | BGRA8
                | 61
        ) {
            return Err("invalid D3D12 display render target format".into());
        }
        // A first draw can leave pixels or color channels untouched.
        if !self.images[id as usize - 1].readable {
            vk(
                unsafe { black_surface_clear12(gpu, surface, format, [0f32; 4].as_ptr()) },
                "initialize display target",
            )?;
        }
        Ok(())
    }

    pub(super) fn prepare_depth(
        &mut self,
        gpu: *mut c_void,
        id: u32,
        size: [u32; 2],
        x4: bool,
    ) -> Result<*mut c_void> {
        let (depth, format, extent) = self.output(id, 2)?;
        if self.images[id as usize - 1].x4 != x4 {
            return Err("D3D12 display depth sample mismatch".into());
        }
        if extent != size {
            return Err("D3D12 display depth extent mismatch".into());
        }
        let entry = &mut self.images[id as usize - 1];
        if !entry.readable {
            vk(
                unsafe {
                    surfaces::black_surface_clear_depth_stencil12(
                        gpu,
                        depth,
                        if format == 20 { 3 } else { 1 },
                        0.,
                        0,
                    )
                },
                "initialize display depth",
            )?;
            entry.readable = true;
        }
        Ok(depth)
    }

    pub(super) fn copy_color(&mut self, gpu: *mut c_void, source: u32, target: u32) -> Result<()> {
        self.ready()?;
        let src = self
            .images
            .get(slot(source, MAX_TEXTURES)?)
            .filter(|e| {
                (matches!(e.desc[2], 10 | RGBA32_FLOAT)
                    || (e.flags == 0 && matches!(e.desc[2], RGBA8 | R32_FLOAT | RG32_FLOAT)))
                    && !e.raw.is_null()
                    && e.readable
                    && !e.x4
                    && !e.line
                    && e.extension.is_none()
                    && matches!(e.flags, 0 | 1 | 5)
            })
            .ok_or("invalid D3D12 display color copy source")?;
        let usage = if matches!(src.desc[2], RGBA8 | R32_FLOAT | RG32_FLOAT) {
            4
        } else {
            1
        };
        let (dst, format, [w, h]) = self.output(target, usage)?;
        self.check_samples(target, false)?;
        if src.raw == dst || src.desc != [w, h, format] {
            return Err("mismatched D3D12 display color images".into());
        }
        vk(
            unsafe { surfaces::black_surface_copy12(gpu, dst, 0, src.raw, 0) },
            "display color copy",
        )?;
        self.written(target)
    }

    pub(super) fn copy_depth(&mut self, gpu: *mut c_void, source: u32, target: u32) -> Result<()> {
        self.ready()?;
        let src = self
            .images
            .get(slot(source, MAX_TEXTURES)?)
            .filter(|e| {
                e.desc[2] == 40
                    && !e.raw.is_null()
                    && e.readable
                    && !e.x4
                    && !e.line
                    && e.extension.is_none()
                    && matches!(e.flags, 0 | 2)
            })
            .ok_or("invalid D3D12 display depth source")?;
        let (dst, format, [w, h]) = self.output(target, 2)?;
        self.check_samples(target, false)?;
        if src.raw == dst || format != 40 || src.desc != [w, h, format] {
            return Err("mismatched D3D12 display depth images".into());
        }
        vk(
            unsafe { surfaces::black_surface_copy12(gpu, dst, 0, src.raw, 0) },
            "display depth copy",
        )?;
        self.written(target)
    }

    pub(super) fn written(&mut self, id: u32) -> Result<()> {
        self.ready()?;
        let e = self
            .images
            .get_mut(slot(id, MAX_TEXTURES)?)
            .filter(|e| !e.raw.is_null() && e.flags != 0)
            .ok_or("invalid D3D12 display texture write")?;
        e.readable = true;
        Ok(())
    }

    fn take_previous(&mut self, id: u32, sequence: u32) -> Result<*mut c_void> {
        self.ready()?;
        let index = slot(id, MAX_TEXTURES)?;
        let entry = self
            .images
            .get_mut(index)
            .filter(|e| !e.raw.is_null() && e.sequence < sequence && self.page.sequence <= sequence)
            .ok_or("invalid D3D12 display texture release")?;
        self.page.frame(sequence);
        self.allocated -= entry.size();
        Ok(std::mem::take(entry).raw)
    }

    pub(super) fn release(&mut self, gpu: *mut c_void, id: u32, sequence: u32) -> Result<()> {
        let surface = self.take_previous(id, sequence)?;
        unsafe { black_surface_release12(gpu, surface) };
        Ok(())
    }

    fn parse<'a>(&self, record: &'a [u8]) -> Result<Packet<'a>> {
        if record.len() <= PREFIX {
            return Err("invalid D3D12 display texture packet".into());
        }
        let sequence = word(record, 4);
        let index = slot(word(record, 8), MAX_TEXTURES)?;
        let desc @ [w, h, format] = [12, 16, 20].map(|i| word(record, i));
        let line = word(record, 0) & LINE != 0;
        if sequence == 0
            || sequence < self.page.sequence
            || !(1..=4096).contains(&w)
            || !(1..=4096).contains(&h)
            || if word(record, 0) == DEPTH_UPLOAD {
                format != 40
            } else {
                !sampled_color(format)
            }
            || (line && !valid_line(desc))
        {
            return Err("invalid D3D12 display texture extent or format".into());
        }
        let old = self.images.get(index).copied().unwrap_or_default();
        if old.flags != 0 {
            return Err("D3D12 display upload aliases a writable texture".into());
        }
        let mut rows = None;
        let (prefix, chunk, extension) = match word(record, 0) {
            TEXTURE_ROWS if record.len() > EXTENDED_PREFIX => {
                let span @ [start, count] = [word(record, 24), word(record, 28)];
                if !resources::row_format(format)
                    || old.raw.is_null()
                    || old.desc != desc
                    || old.extension.is_some()
                    || old.line
                    || old.x4
                    || (self.pending.is_none() && !old.readable)
                    || count == 0
                    || count >= h
                    || start > h - count
                {
                    return Err("invalid D3D12 display texture rows".into());
                }
                rows = Some(span);
                (EXTENDED_PREFIX, EXTENDED_CHUNK, None)
            }
            TEXTURE | LINE_TEXTURE | DEPTH_UPLOAD => (PREFIX, CHUNK, None),
            EXTENDED_TEXTURE | LINE_MIPS if record.len() > EXTENDED_PREFIX => {
                let depth = word(record, 24);
                let levels = word(record, 28);
                if line && depth != 0 {
                    return Err("invalid D3D12 display Texture1D depth".into());
                }
                let size = match old.extension {
                    Some(e) if old.desc == desc && e.depth == depth && e.levels == levels => e.size,
                    _ => extended_bytes(desc, depth, levels)
                        .ok_or("invalid extended D3D12 display texture")?,
                };
                (
                    EXTENDED_PREFIX,
                    EXTENDED_CHUNK,
                    Some(Extension {
                        depth,
                        levels,
                        size,
                    }),
                )
            }
            _ => return Err("invalid D3D12 display texture packet".into()),
        };
        if !old.raw.is_null()
            && (old.line != line
                || (old.desc[2] == 40) != (format == 40)
                || extension != old.extension
                || (extension.is_some() && old.desc != desc))
        {
            return Err("mixed D3D12 display texture slot".into());
        }
        let size =
            extension.map_or_else(|| bytes([w, rows.map_or(h, |r| r[1]), format]), |e| e.size);
        let offset = word(record, prefix - 4) as usize;
        let data = &record[prefix..];
        if offset >= size || data.len() != chunk.min(size - offset) {
            return Err("invalid D3D12 display texture data".into());
        }
        match self.pending {
            Some((i, next))
                if i == index
                    && next == offset
                    && old.sequence == sequence
                    && old.desc == desc
                    && self.pending_rows == rows => {}
            None if offset == 0 && old.sequence != sequence => {
                if size > MAX_TEXTURE_BYTES - (self.allocated - old.size()) {
                    return Err("D3D12 display texture cache full".into());
                }
            }
            _ => return Err("out of order D3D12 display texture".into()),
        }
        Ok(Packet {
            sequence,
            index,
            desc,
            line,
            extension,
            offset,
            rows,
            size,
            data,
        })
    }

    pub(super) fn upload(&mut self, gpu: *mut c_void, record: &[u8]) -> Result<()> {
        let Packet {
            sequence,
            index,
            desc,
            line,
            extension,
            offset,
            rows,
            size,
            data,
        } = self.parse(record)?;
        let [y, height] = rows.unwrap_or_default();
        if offset == 0 {
            self.page.frame(sequence);
            self.page.reserve(gpu, size)?;
            if self.images.len() <= index {
                self.images.resize(index + 1, Entry::default());
            }
            let entry = &mut self.images[index];
            if entry.desc != desc || entry.extension != extension {
                if !entry.raw.is_null() {
                    unsafe { black_surface_release12(gpu, entry.raw) };
                }
                self.allocated -= entry.size();
                *entry = Entry::default();
                let mut replacement = Entry {
                    desc,
                    line,
                    extension,
                    ..Default::default()
                };
                replacement.allocate(gpu)?;
                *entry = replacement;
                self.allocated += size;
            }
            entry.sequence = sequence;
            entry.readable = false;
        }
        vk(
            unsafe {
                black_lab_texture12(
                    gpu,
                    self.images[index].raw,
                    self.page.raw,
                    self.page.cursor,
                    offset,
                    data.as_ptr(),
                    data.len(),
                    y,
                    height,
                )
            },
            "display texture upload",
        )?;
        let next = offset + data.len();
        if next == size {
            self.images[index].readable = true;
            self.page.cursor += size;
            self.pending = None;
            self.pending_rows = None;
        } else {
            self.pending_rows = rows;
            self.pending = Some((index, next));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet<const N: usize>(header: [u32; N], n: usize) -> Vec<u8> {
        let mut data = Vec::with_capacity(4 * N + n);
        append(&mut data, header);
        data.resize(4 * N + n, 0x82);
        data
    }

    #[test]
    fn mip_outputs_validate_levels_access_and_staging_shapes() {
        let mut cache = Textures::default();
        let valid = packet([MIP_SURFACE, 1, 1, 17, 9, 16, 3 << 16 | 4], 0);
        for (format, bits) in [
            (16, 4),
            (16, 1 << 16 | 4),
            (16, 6 << 16 | 4),
            (16, 3 << 16 | 5),
            (28, 3 << 16 | 4),
        ] {
            assert!(
                cache
                    .surface(&packet([MIP_SURFACE, 1, 1, 17, 9, format, bits], 0))
                    .is_err()
            );
        }
        let bytes = (17 * 9 + 8 * 4 + 4 * 2) * 8;
        cache.allocated = MAX_TEXTURE_BYTES - bytes + 1;
        assert!(cache.surface(&valid).is_err());
        cache.allocated -= 1;
        let (_, mut e) = cache.surface(&valid).unwrap();
        assert_eq!(e.size(), bytes);
        e.raw = std::ptr::dangling_mut();
        cache.images.push(e);
        assert!(cache.mip(1, 0, true).is_err());
        assert!(cache.mip(1, 0, false).is_ok());
        assert!(cache.mip(1, 3, false).is_err());
        assert!(cache.output(1, 4).is_err());
        assert!(cache.clear_output(1).is_err());
        cache.written(1).unwrap();
        assert_eq!(cache.mip(1, 2, true).unwrap().1, [4, 2, 1, 16]);
        assert!(cache.image(1).is_err());
        let gpu = std::ptr::null_mut();
        assert!(cache.copy_mip(gpu, 1, 0, 1).is_err());
        e.flags = 0;
        e.readable = true;
        cache.images.push(e);
        assert!(cache.copy_mip(gpu, 1, 2, 2).is_err());
        assert!(cache.copy_mip(gpu, 1, 3, 2).is_err());
        cache.images[1].extension = None;
        assert!(cache.copy_mip(gpu, 1, u32::MAX, 2).is_err());
        assert!(cache.copy_mip(gpu, 1, 2, 2).is_err());
    }

    #[test]
    fn packed_hdr_volume_output_charges_depth_and_checks_usage() {
        let mut cache = Textures::default();
        let valid = packet([VOLUME_SURFACE, 1, 1, 17, 9, 26, 5 << 16 | 4], 0);
        for (w, h, format, packed) in [
            (17, 9, 26, 4),
            (17, 9, 26, 2049 << 16 | 4),
            (17, 9, 26, 5 << 16 | 5),
            (17, 9, 61, 5 << 16 | 4),
            (2048, 2048, 26, 5 << 16 | 4),
        ] {
            assert!(
                cache
                    .surface(&packet([VOLUME_SURFACE, 1, 1, w, h, format, packed], 0))
                    .is_err()
            );
        }
        cache.allocated = MAX_TEXTURE_BYTES - 3059;
        assert!(cache.surface(&valid).is_err());
        cache.allocated -= 1;
        let (_, mut entry) = cache.surface(&valid).unwrap();
        assert_eq!(entry.size(), 3060);
        entry.raw = std::ptr::dangling_mut();
        cache.images.push(entry);
        assert!(cache.clear_output(1).is_ok());
        assert!(cache.output(1, 1).is_err());
        assert!(cache.output(1, 4).is_err());
        assert!(cache.image(1).is_err());
        cache.written(1).unwrap();
        assert_eq!(cache.image(1).unwrap().2, [17, 9, 5]);
    }

    #[test]
    fn one_row_does_not_make_a_texture_one_dimensional() {
        let mut cache = Textures::default();
        let gpu = std::ptr::null_mut();
        for (id, op, flags) in [
            (1, LINE_SURFACE, 1),
            (2, EMPTY_LINE, 0),
            (3, EMPTY_TEXTURE, 0),
        ] {
            let (_, mut entry) = cache
                .surface(&packet([op, 1, id, 512, 1, 90, flags], 0))
                .unwrap();
            entry.raw = std::ptr::dangling_mut();
            cache.allocated += entry.size();
            cache.images.push(entry);
        }
        let line = d3d11::Binding::TEXTURE1D;
        assert!(cache.sample(gpu, 1, line).is_err());
        assert_eq!(cache.output(1, 1).unwrap().2, [512, 1]);
        cache.written(1).unwrap();
        for id in [1, 2, 3] {
            assert_eq!(cache.sample(gpu, id, line).is_ok(), id != 3);
            assert_eq!(cache.sample(gpu, id, 1).is_ok(), id == 3);
            assert!(cache.sample(gpu, id, u32::MAX - 1).is_err());
            assert!(cache.output(id, 4).is_err());
            assert_eq!(cache.image(id).unwrap().1, 87);
        }
        for (op, id) in [(TEXTURE, 2), (LINE_TEXTURE, 3)] {
            let upload = packet([op, 2, id, 512, 1, 90, 0], 2048);
            assert!(cache.parse(&upload).is_err());
            cache.take_previous(id, 2).unwrap();
            assert!(cache.parse(&upload).is_ok());
        }
    }

    #[test]
    fn line_images_reject_extra_rows_volumes_and_unsupported_usages() {
        let cache = Textures::default();
        for (height, format, flags) in [(2, 90, 1), (1, 10, 1), (1, 39, 2), (1, 28, 4), (1, 27, 5)]
        {
            let surface = packet([LINE_SURFACE, 1, 1, 32, height, format, flags], 0);
            assert!(cache.surface(&surface).is_err());
        }
        for (h, format, n) in [(2, 90, 256), (1, 61, 32), (1, 10, 256)] {
            assert!(
                cache
                    .parse(&packet([LINE_TEXTURE, 1, 1, 32, h, format, 0], n))
                    .is_err()
            );
            assert!(
                cache
                    .surface(&packet([EMPTY_LINE, 1, 1, 32, h, format, 0], 0))
                    .is_err()
            );
        }
        for (depth, levels, size) in [(1, 1, 128), (0, 1, 128), (0, 2, 191), (0, 2, 193)] {
            let bad = packet([LINE_MIPS, 1, 1, 32, 1, 90, depth, levels, 0], size);
            assert!(cache.parse(&bad).is_err());
        }
        let good = packet([LINE_MIPS, 1, 1, 32, 1, 90, 0, 2, 0], 192);
        assert!(cache.parse(&good).unwrap().line);
    }

    #[test]
    fn extended_packets_charge_all_slices_and_aligned_levels() {
        for (format, depth, levels, size) in [
            (27, 1, 1, 60),
            (90, 3, 1, 180),
            (60, 3, 1, 45),
            (61, 3, 1, 45),
            (61, 0, 3, 21),
            (R32_FLOAT, 0, 3, 72),
            (RG32_FLOAT, 0, 3, 144),
            (97, 0, 3, 64),
        ] {
            let mut cache = Textures::default();
            let header = [EXTENDED_TEXTURE, 1, 1, 5, 3, format, depth, levels, 0];
            let record = packet(header, size);
            for n in 0..record.len() {
                assert!(cache.parse(&record[..n]).is_err());
            }
            assert!(cache.parse(&packet(header, size + 1)).is_err());
            cache.allocated = MAX_TEXTURE_BYTES - size + 1;
            assert!(cache.parse(&record).is_err());
            cache.allocated -= 1;
            let parsed = cache.parse(&record).unwrap();
            assert_eq!(parsed.data.len(), size);
            cache.images.push(Entry {
                raw: std::ptr::dangling_mut(),
                desc: parsed.desc,
                extension: parsed.extension,
                sequence: 1,
                readable: true,
                ..Default::default()
            });
            cache.allocated += size;
            assert_eq!(cache.images[0].size(), size);
            if depth == 0 {
                assert!(cache.image(1).is_err());
                assert!(cache.image(1 | ALTERNATE_VIEW).is_err());
            } else {
                assert_eq!(cache.image(1).unwrap().2, [5, 3, depth]);
                assert_eq!(
                    cache.image(1 | ALTERNATE_VIEW).is_ok(),
                    matches!(format, 27 | 90)
                );
            }
            for flag in [1, 2, 4] {
                assert!(cache.output(1, flag).is_err());
            }
            assert!(cache.written(1).is_err());
            assert!(cache.parse(&record).is_err());
            let mut next = header;
            next[1] = 2;
            assert!(cache.parse(&packet(next, size)).is_ok());
            cache.take_previous(1, 2).unwrap();
            assert_eq!(cache.allocated, MAX_TEXTURE_BYTES - size);
        }
    }

    #[test]
    fn extended_packets_reject_mixed_slots_and_require_contiguous_data() {
        let mut cache = Textures::default();
        let mut h = [EXTENDED_TEXTURE, 5, 1, 128, 128, 27, 3, 1, 0];
        let first = packet(h, EXTENDED_CHUNK);
        for (depth, levels) in [(0, 0), (0, 1), (0, 9), (1, 0), (2, 2), (u32::MAX, 1)] {
            let mut bad = h;
            bad[6] = depth;
            bad[7] = levels;
            assert!(cache.parse(&packet(bad, EXTENDED_CHUNK)).is_err());
        }
        assert!(cache.parse(&packet(h, CHUNK)).is_err());
        let parsed = cache.parse(&first).unwrap();
        cache.images.push(Entry {
            raw: std::ptr::dangling_mut(),
            desc: parsed.desc,
            extension: parsed.extension,
            sequence: 5,
            ..Default::default()
        });
        cache.allocated = 3 * 65536;
        cache.page.frame(5);
        cache.pending = Some((0, EXTENDED_CHUNK));
        assert!(cache.ready().is_err());
        assert!(cache.take_previous(1, 6).is_err());
        assert!(cache.parse(&first).is_err());
        h[8] = EXTENDED_CHUNK as u32;
        assert!(cache.parse(&packet(h, EXTENDED_CHUNK)).is_ok());
        for (i, v) in [
            (1, 6),
            (2, 2),
            (3, 129),
            (5, 28),
            (6, 4),
            (8, h[8] + 4),
            (8, u32::MAX),
        ] {
            let mut bad = h;
            bad[i] = v;
            assert!(cache.parse(&packet(bad, EXTENDED_CHUNK)).is_err());
        }
        cache.pending = None;
        cache.images[0].readable = true;
        let flat = packet([TEXTURE, 6, 1, 128, 128, 27, 0], CHUNK);
        let mip = packet(
            [EXTENDED_TEXTURE, 6, 1, 128, 128, 27, 0, 2, 0],
            EXTENDED_CHUNK,
        );
        assert!(cache.parse(&flat).is_err());
        assert!(cache.parse(&mip).is_err());
        cache.take_previous(1, 6).unwrap();
        assert!(cache.parse(&flat).is_ok());
        assert!(cache.parse(&mip).is_ok());
    }

    #[test]
    fn compressed_packets_keep_one_image_for_linear_and_alternate_views() {
        for (base, first, other, len) in [
            (27, 28, 29, 100),
            (90, 87, 91, 100),
            (70, 71, 72, 32),
            (73, 74, 75, 64),
            (76, 77, 78, 64),
            (79, 80, 81, 32),
            (82, 83, 84, 64),
            (94, 95, 96, 64),
            (97, 98, 99, 64),
        ] {
            let mut cache = Textures::default();
            let h = [TEXTURE, 1, 1, 5, 5, base, 0];
            let desc = cache.parse(&packet(h, len)).unwrap().desc;
            assert!(cache.parse(&packet(h, len - 1)).is_err());
            assert!(cache.parse(&packet(h, len + 1)).is_err());
            cache.images.push(Entry {
                raw: std::ptr::dangling_mut(),
                desc,
                readable: true,
                ..Default::default()
            });
            assert_eq!(cache.image(1).unwrap().1, first);
            assert_eq!(cache.image(1 | ALTERNATE_VIEW).unwrap().1, other);
            assert_eq!(view_bit(base, first), 0);
            assert_eq!(view_bit(base, other), ALTERNATE_VIEW);
            cache.images[0].desc[2] = first;
            assert!(cache.image(1 | ALTERNATE_VIEW).is_err());
            assert!(cache.image(1 | ALTERNATE_VIEW | 0x10000).is_err());
        }
    }

    #[test]
    fn staging_depth_packets_never_grant_sampling_or_write_access() {
        let mut cache = Textures::default();
        let mut header = [DEPTH_UPLOAD, 1, 1, 4, 4, 40, 0];
        assert!(cache.parse(&packet(header, 64)).is_ok());
        assert!(cache.parse(&packet(header, 60)).is_err());
        for f in [19, 20, 28, 39, 41] {
            header[5] = f;
            assert!(cache.parse(&packet(header, 64)).is_err());
        }
        let (_, mut entry) = cache
            .surface(&packet([SURFACE, 1, 1, 4, 4, 40, 2], 0))
            .unwrap();
        entry.raw = std::ptr::dangling_mut();
        entry.readable = true;
        let mut staging = entry;
        staging.flags = 0;
        cache.images.extend([entry, staging]);
        assert!(cache.lookup(2).is_err());
        assert!(cache.output(2, 2).is_err());
        assert!(cache.image(2).is_err());
        assert!(cache.written(2).is_err());
        assert!(
            cache
                .parse(&packet([DEPTH_UPLOAD, 2, 1, 4, 4, 40, 0], 64))
                .is_err()
        );
        assert!(
            cache
                .parse(&packet([TEXTURE, 2, 2, 4, 4, 28, 0], 64))
                .is_err()
        );
        assert!(cache.copy_depth(std::ptr::null_mut(), 2, 2).is_err());
        assert!(cache.copy_depth(std::ptr::null_mut(), 1, 1).is_err());
        for id in [0, u32::MAX, ALTERNATE_VIEW | 2] {
            assert!(cache.copy_depth(std::ptr::null_mut(), id, 1).is_err());
        }
    }

    #[test]
    fn depth_readbacks_require_a_written_single_sample_d32_surface() {
        let mut cache = Textures::default();
        let (_, mut entry) = cache
            .surface(&packet([SURFACE, 1, 1, 16, 8, 40, 2], 0))
            .unwrap();
        entry.raw = std::ptr::dangling_mut();
        cache.images.push(entry);
        assert!(cache.image(1).is_err());
        cache.written(1).unwrap();
        assert!(cache.image(1).is_ok());
        assert!(cache.lookup(1).is_err());
        cache.images[0].x4 = true;
        assert!(cache.image(1).is_err());
        cache.images[0].x4 = false;
        cache.images[0].flags = 1;
        assert!(cache.image(1).is_err());
        cache.images[0].flags = 2;
        cache.images[0].desc[2] = 20;
        assert!(cache.image(1).is_err());
    }

    #[test]
    fn only_typeless_depth_may_be_sampled_and_only_color_uploaded() {
        for format in [39, 40] {
            let mut cache = Textures::default();
            let h = [SURFACE, 1, 1, 16, 8, format, 2];
            let (_, mut entry) = cache.surface(&packet(h, 0)).unwrap();
            entry.raw = std::ptr::dangling_mut();
            cache.images.push(entry);
            assert!(cache.output(1, 1).is_err());
            assert!(cache.output(1, 4).is_err());
            assert!(cache.output(1, 2).is_ok());
            assert!(
                cache
                    .prepare_depth(std::ptr::null_mut(), 1, [16, 7], false)
                    .is_err()
            );
            cache.written(1).unwrap();
            assert_eq!(
                cache
                    .prepare_depth(std::ptr::null_mut(), 1, [16, 8], false)
                    .unwrap(),
                entry.raw
            );
            assert_eq!(
                cache.lookup(1).ok().map(|(_, format)| format),
                (format == 39).then_some(41)
            );
            assert_eq!(
                cache.image(1).ok(),
                (format == 40).then_some((entry.raw, 40, [16, 8, 1]))
            );
            assert!(cache.image(1 | ALTERNATE_VIEW).is_err());
        }
        let cache = Textures::default();
        for f in [39, 40, 42, 0, u32::MAX] {
            assert!(
                cache
                    .surface(&packet([EMPTY_TEXTURE, 1, 1, 1, 1, f, 0], 0))
                    .is_err()
            );
            assert!(
                cache
                    .parse(&packet([TEXTURE, 1, 1, 1, 1, f, 0], 4))
                    .is_err()
            );
        }
        for (format, len) in [(61, 1), (49, 2), (10, 8), (98, 16)] {
            let (_, entry) = cache
                .surface(&packet([EMPTY_TEXTURE, 1, 1, 1, 1, format, 0], 0))
                .unwrap();
            assert!(entry.readable);
            assert_eq!(bytes(entry.desc), len);
            assert!(
                cache
                    .parse(&packet([TEXTURE, 1, 1, 1, 1, format, 0], len))
                    .is_ok()
            );
        }
    }

    #[test]
    fn bounds_packets_and_cache_before_gpu_allocation() {
        let mut cache = Textures::default();
        let header = [TEXTURE, 1, MAX_TEXTURES as u32, 1, 1, 28, 0];
        assert!(cache.parse(&packet(header, 4)).is_ok());
        for n in 0..PREFIX + 4 {
            assert!(cache.parse(&packet(header, 4)[..n]).is_err());
        }
        for (i, v) in [
            (0, 0),
            (1, 0),
            (2, 0),
            (2, MAX_TEXTURES as u32 + 1),
            (3, 0),
            (3, 4097),
            (4, u32::MAX),
            (5, 89),
            (6, 4),
            (6, u32::MAX),
        ] {
            let mut h = header;
            h[i] = v;
            assert!(cache.parse(&packet(h, 4)).is_err());
        }
        assert!(cache.parse(&packet(header, 8)).is_err());
        cache.allocated = MAX_TEXTURE_BYTES;
        assert!(cache.parse(&packet(header, 4)).is_err());
        assert!(cache.image(0).is_err());
        assert!(cache.image(1).is_err());
    }

    #[test]
    fn evicts_only_completed_textures_from_older_frames() {
        let image = Entry {
            raw: std::ptr::dangling_mut(),
            desc: [128, 128, 29],
            sequence: 3,
            ..Default::default()
        };
        let mut cache = Textures {
            images: vec![image],
            allocated: bytes(image.desc),
            ..Default::default()
        };
        cache.pending = Some((0, CHUNK));
        assert!(cache.take_previous(1, 4).is_err());
        cache.pending = None;
        assert!(cache.take_previous(2, 4).is_err());
        assert!(cache.take_previous(1, 3).is_err());
        assert_eq!(cache.allocated, bytes(image.desc));
        assert_eq!(cache.take_previous(1, 4).unwrap(), image.raw);
        assert_eq!(cache.allocated, 0);
        assert!(cache.image(1).is_err());
        assert!(cache.take_previous(1, 4).is_err());
        assert!(
            cache
                .parse(&packet([TEXTURE, 4, 1, 1, 1, 91, 0], 4))
                .is_ok()
        );
    }

    #[test]
    fn checks_fragment_continuity_and_slot_ownership() {
        let mut cache = Textures::default();
        let start = [TEXTURE, 5, 1, 128, 128, 87, 0];
        let first = packet(start, CHUNK);
        assert!(cache.parse(&first).is_ok());
        assert!(cache.parse(&first[..first.len() - 4]).is_err());
        cache.images.push(Entry {
            raw: std::ptr::dangling_mut(),
            desc: [128, 128, 87],
            sequence: 5,
            ..Default::default()
        });
        cache.allocated = 65536;
        cache.page.sequence = 5;
        cache.pending = Some((0, CHUNK));
        assert!(cache.ready().is_err());
        assert!(cache.image(1).is_err());
        assert!(cache.parse(&first).is_err());
        let mut tail = start;
        tail[6] = CHUNK as u32;
        assert!(cache.parse(&packet(tail, 65536 - CHUNK)).is_ok());
        for (i, v) in [(1, 6), (2, 2), (5, 91), (6, tail[6] + 4)] {
            let mut h = tail;
            h[i] = v;
            assert!(cache.parse(&packet(h, 65536 - h[6] as usize)).is_err());
        }
        cache.pending = None;
        cache.images[0].readable = true;
        assert!(cache.ready().is_ok());
        assert_eq!(cache.image(1).unwrap().1, 87);
        assert!(cache.parse(&first).is_err());
        assert!(
            cache
                .parse(&packet([TEXTURE, 6, 1, 128, 128, 91, 0], CHUNK))
                .is_ok()
        );
    }

    #[test]
    fn validates_surface_records_and_the_shared_budget() {
        let mut cache = Textures::default();
        let header = [SURFACE, 1, MAX_TEXTURES as u32, 4096, 4096, 28, 5];
        let valid = packet(header, 0);
        assert!(cache.surface(&valid).is_ok());
        for n in 0..PREFIX {
            assert!(cache.surface(&valid[..n]).is_err());
        }
        assert!(cache.surface(&packet(header, 4)).is_err());
        for (field, value) in [
            (0, TEXTURE),
            (1, 0),
            (2, 0),
            (2, MAX_TEXTURES as u32 + 1),
            (3, 0),
            (4, 4097),
            (5, 29),
            (5, 87),
            (5, 90),
            (6, 0),
            (6, 2),
            (6, 9),
        ] {
            let mut h = header;
            h[field] = value;
            assert!(cache.surface(&packet(h, 0)).is_err());
        }
        cache.allocated = MAX_TEXTURE_BYTES - (64 << 20);
        assert!(cache.surface(&valid).is_ok());
        cache.allocated += 4;
        assert!(cache.surface(&valid).is_err());
        cache.allocated = 0;
        cache.pending = Some((0, CHUNK));
        assert!(cache.surface(&valid).is_err());
        cache.pending = None;
        cache.page.frame(2);
        assert!(cache.surface(&valid).is_err());
    }

    #[test]
    fn multisample_images_account_for_all_samples_and_require_a_matching_resolve() {
        for (format, stride) in [(28, 4), (87, 4), (10, 8)] {
            let mut cache = Textures::default();
            let packet4 = packet([MSAA_SURFACE, 1, 1, 32, 8, format, 1], 0);
            let (_, mut image) = cache.surface(&packet4).unwrap();
            assert_eq!(image.size(), 4 * 32 * 8 * stride);
            cache.allocated = MAX_TEXTURE_BYTES - image.size() + 1;
            assert!(cache.surface(&packet4).is_err());
            image.raw = std::ptr::dangling_mut();
            cache.images.push(image);
            assert!(cache.check_samples(1, false).is_err());
            assert!(cache.check_samples(1, true).is_ok());
            assert!(cache.check_samples(0, true).is_err());
            let gpu = std::ptr::null_mut();
            assert!(cache.resolve(gpu, 1, 0, format, [32, 8]).is_err());
            cache.written(1).unwrap();
            assert!(cache.image(1).is_err());
            assert!(cache.sample(gpu, 1, 1).is_err());
            assert!(cache.resolve(gpu, 1, 1, format, [32, 8]).is_err());
            assert!(cache.resolve(gpu, 1, 0, format, [31, 8]).is_err());
            assert!(cache.resolve(gpu, 1, 0, 26, [32, 8]).is_err());
        }
        let cache = Textures::default();
        for (format, flags) in [(28, 5), (61, 1), (40, 1), (87, 2), (26, 1)] {
            assert!(
                cache
                    .surface(&packet([MSAA_SURFACE, 1, 1, 16, 8, format, flags], 0))
                    .is_err()
            );
        }
    }

    #[test]
    fn writable_images_require_the_requested_usage_and_first_write() {
        for (format, flags) in [
            (28, 1),
            (28, 4),
            (28, 5),
            (R32_FLOAT, 4),
            (R32_FLOAT, 5),
            (RGBA32_FLOAT, 5),
            (RG32_FLOAT, 1),
            (RG32_FLOAT, 4),
            (RG32_FLOAT, 5),
            (87, 1),
            (24, 1),
            (24, 5),
            (26, 1),
            (26, 5),
            (34, 1),
            (48, 1),
            (49, 5),
            (53, 1),
            (54, 5),
            (56, 4),
            (10, 5),
            (11, 1),
            (11, 4),
            (11, 5),
            (61, 1),
            (61, 5),
        ] {
            let mut cache = Textures::default();
            let record = packet([SURFACE, 1, 1, 29, 23, format, flags], 0);
            let (_, mut image) = cache.surface(&record).unwrap();
            image.raw = std::ptr::dangling_mut();
            cache.images.push(image);
            cache.allocated = bytes(image.desc);
            let view = match format {
                48 => 49,
                53 => 54,
                _ => format,
            };
            assert!(cache.image(1).is_err());
            assert_eq!(
                cache.clear_output(1).is_ok(),
                matches!(format, RGBA8 | 10 | RGBA32_FLOAT) && flags & 4 != 0
            );
            for flag in [0, 1, 2, 4, 5] {
                let output = cache.output(1, flag);
                if (flag == 1 || flag == 4 && matches!(format, RGBA8 | R32_FLOAT | RG32_FLOAT))
                    && flags & flag != 0
                {
                    assert_eq!(output.unwrap(), (image.raw, view, [29, 23]));
                } else {
                    assert!(output.is_err());
                }
            }
            cache.written(1).unwrap();
            assert_eq!(cache.image(1).unwrap(), (image.raw, view, [29, 23, 1]));
            assert!(
                cache
                    .surface(&packet([SURFACE, 2, 1, 29, 23, format, flags], 0))
                    .is_err()
            );
            let upload = packet([TEXTURE, 2, 1, 1, 1, format, 0], bytes([1, 1, format]));
            assert!(cache.parse(&upload).is_err());
            cache.take_previous(1, 2).unwrap();
            assert!(cache.output(1, 1).is_err());
            assert!(cache.written(1).is_err());
            assert!(cache.parse(&upload).is_ok());
        }
    }

    #[test]
    fn cpu_uploads_cannot_alias_a_writable_surface() {
        let upload = Entry {
            raw: std::ptr::dangling_mut(),
            desc: [1, 1, 28],
            sequence: 1,
            readable: true,
            ..Default::default()
        };
        let mut cache = Textures {
            images: vec![upload],
            allocated: 4,
            ..Default::default()
        };
        assert!(cache.image(1).is_ok());
        assert!(cache.output(1, 1).is_err());
        assert!(cache.output(1, 4).is_err());
        assert!(cache.written(1).is_err());
        let record = packet([SURFACE, 2, 1, 1, 1, 28, 5], 0);
        assert!(cache.surface(&record).is_err());
        cache.take_previous(1, 2).unwrap();
        assert!(cache.surface(&record).is_ok());
    }

    #[test]
    fn partial_upload_requires_a_readable_exact_match_and_keeps_its_extent() {
        let mut textures = Textures::default();
        let desc = [256, 256, 28];
        let header = [TEXTURE_ROWS, 2, 1, 256, 256, 28, 10, 128, 0];
        let first = packet(header, EXTENDED_CHUNK);
        assert!(textures.parse(&first).is_err());
        textures.images.push(Entry {
            raw: std::ptr::dangling_mut(),
            desc,
            sequence: 1,
            ..Default::default()
        });
        textures.allocated = bytes(desc);
        assert!(textures.parse(&first).is_err());
        textures.images[0].readable = true;
        assert!(textures.parse(&first).is_ok());
        for (field, value) in [
            (1, 1),
            (3, 255),
            (4, 257),
            (5, 29),
            (6, 129),
            (6, u32::MAX),
            (7, 0),
            (7, 256),
            (8, 1),
        ] {
            let mut bad = header;
            bad[field] = value;
            assert!(textures.parse(&packet(bad, EXTENDED_CHUNK)).is_err());
        }
        textures.images[0].sequence = 2;
        textures.images[0].readable = false;
        textures.pending = Some((0, EXTENDED_CHUNK));
        textures.pending_rows = Some([10, 128]);
        let mut next = header;
        next[8] = EXTENDED_CHUNK as u32;
        assert!(textures.parse(&packet(next, EXTENDED_CHUNK)).is_ok());
        next[6] += 1;
        assert!(textures.parse(&packet(next, EXTENDED_CHUNK)).is_err());
    }
}
