use super::*;

pub(in crate::win::d3d11) const SET_DEPTH: u32 = 57;
pub(in crate::win::d3d11) const CLEAR_DEPTH: u32 = 58;
pub(in crate::win::d3d11) const SET_COLOR: u32 = 62;
pub(in crate::win::d3d11) const CLEAR_COLOR: u32 = 63;
const TEXTURE: u32 = 100;
const VIEW: u32 = 101;
const SAMPLER: u32 = 102;
const UNIFORM: u32 = 103;
const PIXELS: u32 = 104;
pub(super) const CONSTANTS: u32 = 105;
pub(super) const RELEASE: u32 = 106;
pub(super) const STAGE_BUFFER: u32 = 107;
pub(in crate::win::d3d11) const STAGE_COPY: u32 = 108;
pub(super) const COPY: u32 = 109;
const ATTACHMENT_VIEW: u32 = 110;

const MAX_OBJECTS: usize = 4096;
const MAX_UPLOAD: usize = TRANSFER_BYTES as usize;

fn sampler([filter, u, v, w, bias, option, min, max]: [u32; 8]) -> Option<Kind> {
    let [lod, lower, upper] = [bias, min, max].map(f32::from_bits);
    // Anisotropy and comparison are mutually exclusive in the supported filter set.
    let (aniso, compare) = if filter & 0x80 != 0 {
        if !(1..=8).contains(&option) {
            return None;
        }
        (1, option)
    } else {
        (option, 0)
    };
    if ![u, v, w].iter().all(|v| (1..=3).contains(v))
        || (filter != 0x55 && filter & !0x95 != 0)
        || (filter == 0x55 && !(1..=16).contains(&aniso))
        || !(-16.0..16.0).contains(&lod)
        || !lower.is_finite()
        || !upper.is_finite()
        || lower > upper
    {
        return None;
    }
    Some(Sampler([
        filter, u, v, w, bias, aniso, compare, 0, 0, 0, 0, min, max,
    ]))
}

pub(super) fn attachment_view(
    client: &mut lab::Client,
    id: u32,
    source: u32,
    format: u32,
) -> Result<()> {
    if id as usize >= MAX_OBJECTS {
        return Err("D3D11 display material ID limit".into());
    }
    client.record(ATTACHMENT_VIEW, &[id, source, format], &[])
}

pub(super) fn create(client: &mut lab::Client, id: u32, source: u32, kind: Kind) -> Result<i32> {
    if id as usize >= MAX_OBJECTS {
        return Err("D3D11 display material ID limit".into());
    }
    match kind {
        Texture {
            width,
            height,
            depth,
            format,
            levels,
            layers,
            misc,
            bind,
            samples,
            ..
        } => {
            // A 3D UAV remains a volume even if the caller also requested
            // render-target access. Only 2D attachments use that flag here.
            let (format, bind) = if depth != 0 {
                (image_format(bind, format), bind & !0x20)
            } else {
                (format, bind)
            };
            let args = [
                id, width, height, format, levels, layers, misc, depth, bind, samples,
            ];
            client.record(TEXTURE, &args[..9 + usize::from(samples != 1)], &[])?;
        }
        View {
            unordered,
            dimension,
            base,
            count,
            first_layer,
            layer_count,
            ..
        } => client.record(
            VIEW,
            &[
                id,
                source,
                base,
                count,
                first_layer,
                layer_count,
                dimension,
                u32::from(unordered),
            ],
            &[],
        )?,
        Sampler([filter, u, v, w, bias, aniso, compare, _, _, _, _, min, max]) => {
            let option = if filter & 0x80 != 0 { compare } else { aniso };
            if sampler([filter, u, v, w, bias, option, min, max]).is_none() {
                return Ok(-8);
            }
            client.record(SAMPLER, &[id, filter, u, v, w, bias, option, min, max], &[])?;
        }
        ShaderBuffer([size, 1, 8, 0, buffer::STRUCTURED, stride]) => {
            client.record(UNIFORM, &[id, size, stride], &[])?
        }
        ShaderBuffer([size, 0, bind @ (0x80 | 0x88), 0, buffer::STRUCTURED, stride]) => {
            client.record(UNIFORM, &[id, size, stride, bind], &[])?
        }
        Uniform(size) if size != 0 && size <= 65536 && size.is_multiple_of(16) => {
            client.record(UNIFORM, &[id, size], &[])?
        }
        _ => return Err("unsupported D3D11 display resource".into()),
    }
    Ok(0)
}

pub(super) fn send_pixels(
    client: &mut lab::Client,
    id: u32,
    sub: u32,
    rect: [u32; 4],
    row: u32,
    [pitch, slice]: [u32; 2],
    src: &[u8],
) -> Result<()> {
    let [x, y, width, height] = rect;
    let args = [id, sub, x, y, width, height];
    if slice == 0 && (pitch == row || src.len() == row as usize) {
        return client.record(PIXELS, &args, src);
    }
    let packed = pack_pixels(
        src,
        row,
        pitch,
        if slice == 0 {
            src.len()
        } else {
            slice as usize
        },
    )?;
    client.record(PIXELS, &args, &packed)
}

// Neither row nor slice padding belongs to the image.
pub(super) fn pack_pixels(src: &[u8], row: u32, pitch: u32, slice: usize) -> Result<Vec<u8>> {
    let (row, pitch) = (row as usize, pitch as usize);
    if row == 0 || pitch < row || slice == 0 {
        return Err("invalid D3D11 display pixel pitch".into());
    }
    let last = src.len() % slice;
    let span = if last == 0 { slice } else { last };
    if span < row || !(span - row).is_multiple_of(pitch) {
        return Err("invalid D3D11 display slice size".into());
    }
    let size = src.len().div_ceil(slice) * span.div_ceil(pitch) * row;
    if size > MAX_UPLOAD {
        return Err("oversized D3D11 display upload".into());
    }
    let mut packed = Vec::with_capacity(size);
    for plane in src.chunks(slice) {
        if row == pitch {
            packed.extend_from_slice(&plane[..span]);
        } else {
            for chunk in plane[..span].chunks(pitch) {
                packed.extend_from_slice(&chunk[..row]);
            }
        }
    }
    Ok(packed)
}

#[cfg(feature = "apk")]
pub(in crate::win::d3d11) use receiver::Resources;

#[cfg(feature = "apk")]
mod receiver {
    use super::*;

    use staging::receiver as transfer;
    unsafe extern "C" {
        fn black_gpu_material_pressure11(raw: *mut c_void, out: *mut u8, capacity: usize) -> i32;
    }

    fn create_material(raw: *mut c_void, id: u32, source: u32, kind: Kind) -> Result<()> {
        let mut drained = false;
        loop {
            let status = kind.create(raw, id, source, None)?;
            if status != -2 {
                return check(status, "display material creation");
            }
            let mut text = [0u8; 384];
            let recoverable =
                unsafe { black_gpu_material_pressure11(raw, text.as_mut_ptr(), text.len()) };
            let detail = std::ffi::CStr::from_bytes_until_nul(&text)
                .ok()
                .and_then(|s| s.to_str().ok())
                .unwrap_or("cause=unknown");
            let resource = match kind {
                Texture {
                    bind: 0x40 | 0x48, ..
                } => "depth",
                Texture { bind: 0x28, .. } => "color",
                Texture { .. } => "texture",
                View { .. } => "view",
                Sampler(_) => "sampler",
                ShaderBuffer(_) => "structured",
                Uniform(_) => "uniform",
                Staging { .. } => "staging",
            };
            let error = || {
                format!(
                    "Vulkan display material creation returned {status} type={resource} {detail} drained={drained}"
                )
            };
            if drained || recoverable == 0 {
                return Err(error());
            }
            // Only the budget check failed. No driver object was created for this ID.
            let mut pending = 0;
            check(
                unsafe { black_gpu_flush11(raw, &mut pending) },
                "pressure flush",
            )
            .map_err(|e| format!("{} {e}", error()))?;
            if pending == 0 {
                return Err(error());
            }
            check(unsafe { black_gpu_resume11(raw, 1) }, "pressure resume")
                .map_err(|e| format!("{} {e}", error()))?;
            drained = true;
        }
    }

    struct Entry {
        kind: Kind,
        views: u32,
        initialized: Vec<u16>,
    }

    #[derive(Copy, Clone, PartialEq, Eq)]
    struct Color {
        id: u32,
        format: u32,
        size: (u32, u32),
    }

    #[derive(Default)]
    pub(in crate::win::d3d11) struct Resources {
        slots: Vec<Option<Entry>>,
        bound_depth: Option<(u32, u32, u32)>,
        depth_face: u32,
        bound_color: Option<Color>,
        additional: [Option<Color>; 7],
    }

    fn header<const N: usize>(data: &[u8]) -> Result<[u32; N]> {
        let bytes = data
            .first_chunk::<4>()
            .ok_or("missing D3D11 display material ID")?;
        if data.len() != 4 * N || u32::from_le_bytes(*bytes) as usize >= MAX_OBJECTS {
            return Err("invalid D3D11 display material header".into());
        }
        Ok(std::array::from_fn(|i| {
            u32::from_le_bytes(data[i * 4..i * 4 + 4].try_into().unwrap())
        }))
    }

    fn texture(raw: *mut c_void, data: &[u8]) -> Result<Kind> {
        let (data, samples) = if data.len() == 40 {
            let [_, _, _, _, _, 1, 0, 0, 0x40 | 0x48, samples @ (2 | 4 | 8)] = header(data)? else {
                return Err("invalid D3D11 display multisample attachment".into());
            };
            (&data[..36], samples)
        } else {
            (data, 1)
        };
        let [_, width, height, format, levels, layers, misc, depth, bind] = header(data)?;
        if matches!(bind, 0x28 | 0x40 | 0x48) {
            let bytes = attachment::block_bytes(bind, format)
                .ok_or("invalid D3D11 display attachment format")?;
            if !(1..=4096).contains(&width)
                || !(1..=4096).contains(&height)
                || [levels, depth] != [1, 0]
                || !attachment::valid_layers(bind, width, height, layers, misc)
                || samples > 1 && width * height * samples * bytes > 256 << 20
            {
                return Err("invalid D3D11 display attachment".into());
            }
            return Ok(Texture {
                samples,
                width,
                height,
                depth,
                format,
                levels,
                layers,
                misc,
                block: TexelBlock { bytes, dim: 1 },
                bind,
            });
        }
        if !(1..=TEXTURE_SIDE).contains(&width)
            || !(1..=TEXTURE_SIDE).contains(&height)
            || !(1..=2048).contains(&layers)
            || !matches!(misc, 0 | 4)
            || (misc == 4 && (width != height || !layers.is_multiple_of(6)))
            || !(1..=width.max(height).max(depth).ilog2() + 1).contains(&levels)
            || !matches!(bind, 8 | 0x80 | 0x88)
            || ((depth != 0 || bind & 0x80 != 0) && (layers != 1 || misc != 0))
            || (depth != 0 && !matches!(format, 10 | 28 | 29))
            || (bind & 0x80 != 0 && format != 28 && !(depth != 0 && format == 10))
            || (depth != 0 && !valid_volume(width, height, depth, levels))
        {
            return Err("invalid D3D11 display texture extent".into());
        }
        let block = unsafe { black_gpu_sample_layout(raw, format) };
        if block.bytes == 0
            || !matches!(block.dim, 1 | 4)
            || (misc == 4 && layers > 6 && unsafe { black_gpu_cube_array11(raw) } == 0)
            || (bind & 0x80 != 0 && !storage::writable(raw, format))
        {
            return Err("unsupported D3D11 display texture format".into());
        }
        let size = |i: u32| {
            (width >> i).max(1).div_ceil(block.dim) as usize
                * (height >> i).max(1).div_ceil(block.dim) as usize
                * (depth >> i).max(1) as usize
                * block.bytes as usize
        };
        if block.dim == 1 && size(0) > MAX_UPLOAD
            || layers > 1 && (0..levels).map(size).sum::<usize>() * layers as usize > 256 << 20
        {
            return Err("oversized D3D11 display texture".into());
        }
        Ok(Texture {
            samples: 1,
            width,
            height,
            depth,
            format,
            levels,
            layers,
            misc,
            block,
            bind,
        })
    }

    fn binding(kind: &Kind, b: &Binding) -> bool {
        let slot = b.number % STAGE_SLOTS;
        if b.number >= 2 * STAGE_SLOTS || slot >= BUFFER_BASE + 14 {
            return false;
        }
        if let ShaderBuffer([_, _, 8 | 0x88, 0, buffer::STRUCTURED, stride]) = kind {
            return slot < SAMPLER_BASE && b.layers == Binding::RAW && b.vectors == stride / 4;
        }
        if slot >= BUFFER_BASE {
            return b.layers == 0
                && b.vectors != 0
                && matches!(kind, Uniform(size) if b.vectors<=size/16);
        }
        if b.vectors != 0 {
            return false;
        }
        if slot >= SAMPLER_BASE {
            let Sampler(desc) = kind else {
                return false;
            };
            return b.layers
                == if desc[0] & 0x80 != 0 {
                    Binding::COMPARISON
                } else {
                    0
                };
        }
        if matches!(b.layers, Binding::COMPARISON | Binding::CUBE_COMPARISON) {
            let expected = if b.layers == Binding::COMPARISON {
                4
            } else {
                9
            };
            return matches!(kind, View { dimension, format: 21 | 41 | 46 | 56, unordered: false, .. }
                if *dimension == expected);
        }
        let expected = match kind {
            Texture {
                bind: 0x28 | 0x40 | 0x48 | 0x80,
                ..
            }
            | View {
                unordered: true, ..
            } => return false,
            Texture { depth: 1.., .. } | View { dimension: 8, .. } => u32::MAX - 1,
            Texture {
                misc: 4, layers: 6, ..
            }
            | View { dimension: 9, .. } => 6,
            Texture { misc: 4, .. } | View { dimension: 10, .. } => return false,
            Texture { layers: 1, .. } | View { dimension: 4, .. } => 1,
            Texture { .. } | View { dimension: 5, .. } => u32::MAX,
            _ => return false,
        };
        b.layers == expected
    }

    impl Resources {
        fn entry(&self, id: u32) -> Result<&Entry> {
            self.slots
                .get(id as usize)
                .and_then(Option::as_ref)
                .ok_or_else(|| "missing D3D11 display material".into())
        }

        fn get(&self, id: u32) -> Result<&Entry> {
            let entry = self.entry(id)?;
            if matches!(
                entry.kind,
                Texture {
                    bind: 0x40 | 0x48,
                    ..
                }
            ) {
                return Err("D3D11 depth texture requires a typed view".into());
            }
            Ok(entry)
        }

        fn color_texture(&self, id: u32, format: u32) -> Result<Color> {
            match self.entry(id)?.kind {
                Texture {
                    width,
                    height,
                    format: base,
                    bind: 0x28,
                    ..
                } if attachment::view_format(base, format, false) == Some(format) => Ok(Color {
                    id,
                    format,
                    size: (width, height),
                }),
                _ => Err("invalid D3D11 display color texture or view".into()),
            }
        }

        fn color(&self, gpu: &Graphics, swap: bool, id: u32, format: u32) -> Result<Option<Color>> {
            if id != u32::MAX {
                return self.color_texture(id, format).map(Some);
            }
            match format {
                0 => Ok(None),
                29 if swap && gpu.format == 28 => Ok(Some(Color {
                    id,
                    format,
                    size: (gpu.width, gpu.height),
                })),
                _ => Err("invalid D3D11 display primary view".into()),
            }
        }

        pub(in crate::win::d3d11) fn color_count(&self) -> usize {
            1 + self.additional.iter().flatten().count()
        }

        pub(in crate::win::d3d11) fn set_colors(
            &mut self,
            gpu: &mut Graphics,
            pairs: &[[u32; 2]],
        ) -> Result<()> {
            if !(2..=8).contains(&pairs.len()) {
                return Err("D3D11 display color count".into());
            }
            let first = self.color_texture(pairs[0][0], pairs[0][1])?;
            let mut additional = [None; 7];
            for (i, &[id, format]) in pairs.iter().enumerate().skip(1) {
                let color = self.color_texture(id, format)?;
                if color.size != first.size || pairs[..i].iter().any(|p| p[0] == id) {
                    return Err("incompatible or aliased D3D11 display colors".into());
                }
                additional[i - 1] = Some(color);
            }
            gpu.bind_colors(pairs)?;
            self.bound_color = Some(first);
            self.additional = additional;
            Ok(())
        }

        pub(in crate::win::d3d11) fn set_color(
            &mut self,
            gpu: &mut Graphics,
            swap: bool,
            id: u32,
            format: u32,
        ) -> Result<bool> {
            let next = if (id, format) == (u32::MAX, u32::MAX) {
                Some(Color {
                    id,
                    format,
                    size: (0, 0),
                })
            } else {
                self.color(gpu, swap, id, format)?
            };
            if next == self.bound_color && self.additional[0].is_none() {
                return Ok(false);
            }
            gpu.bind_color(id, format)?;
            let key = |color: Option<Color>| {
                color.map_or((gpu.format, (gpu.width, gpu.height)), |c| {
                    (c.format, c.size)
                })
            };
            let changed = self.additional[0].is_some() || key(next) != key(self.bound_color);
            self.additional = [None; 7];
            self.bound_color = next;
            Ok(changed)
        }

        pub(in crate::win::d3d11) fn auxiliary(&self) -> bool {
            self.bound_color
                .is_some_and(|c| c.id != u32::MAX || c.format == u32::MAX)
        }

        pub(in crate::win::d3d11) fn written(&mut self) {
            for color in self
                .bound_color
                .iter()
                .chain(self.additional.iter().flatten())
                .filter(|c| c.id != u32::MAX)
            {
                self.slots[color.id as usize].as_mut().unwrap().initialized[0] = 1;
            }
        }

        pub(in crate::win::d3d11) fn clear_color(
            &mut self,
            gpu: &mut Graphics,
            swap: bool,
            id: u32,
            format: u32,
            rgba: [f32; 4],
        ) -> Result<()> {
            self.color(gpu, swap, id, format)?;
            if (id == u32::MAX && gpu.width == 0) || !rgba.iter().all(|v| v.is_finite()) {
                return Err("invalid D3D11 display color clear".into());
            }
            gpu.clear_color(id, format, rgba)?;
            if id != u32::MAX {
                self.slots[id as usize].as_mut().unwrap().initialized[0] = 1;
            }
            Ok(())
        }

        fn depth_size(&self, id: u32, face: u32) -> Result<(u32, u32)> {
            match self.entry(id)?.kind {
                Texture {
                    width,
                    height,
                    bind: 0x40 | 0x48,
                    layers,
                    ..
                } if face < layers => Ok((width, height)),
                _ => Err("expected D3D11 display depth texture".into()),
            }
        }

        pub(in crate::win::d3d11) fn set_depth(
            &mut self,
            gpu: &mut Graphics,
            id: u32,
            face: u32,
        ) -> Result<bool> {
            let next = if id == u32::MAX && face == 0 {
                None
            } else {
                let (w, h) = self.depth_size(id, face)?;
                Some((id, w, h))
            };
            if next == self.bound_depth && face == self.depth_face {
                return Ok(false);
            }
            gpu.bind_depth(id, face, false)?;
            self.depth_face = face;
            self.bound_depth = next;
            Ok(true)
        }

        pub(in crate::win::d3d11) fn validate_depth(&self, w: u32, h: u32) -> Result<()> {
            if self.bound_color.is_some_and(|c| c.format == u32::MAX) {
                return self
                    .bound_depth
                    .map(|_| ())
                    .ok_or_else(|| "missing D3D11 depth target".into());
            }
            if let Some((id, ..)) = self.bound_depth
                && matches!(self.entry(id)?.kind, Texture { samples: 2.., .. })
            {
                return Err("D3D11 display color and depth sample counts differ".into());
            }
            let size = self.bound_color.map_or((w, h), |c| c.size);
            if self.bound_depth.is_some_and(|(_, dw, dh)| (dw, dh) != size) {
                return Err("D3D11 display color and depth dimensions differ".into());
            }
            Ok(())
        }

        pub(in crate::win::d3d11) fn clear_depth(
            &self,
            gpu: &mut Graphics,
            data: &[u8],
        ) -> Result<()> {
            let [id, flags, bits, stencil, face] = if data.len() == 16 {
                let [id, flags, bits, stencil] = header(data)?;
                [id, flags, bits, stencil, 0]
            } else {
                header(data)?
            };
            let depth = f32::from_bits(bits);
            self.depth_size(id, face)?;
            if !(1..=3).contains(&flags) || !(0.0..=1.0).contains(&depth) || stencil > 255 {
                return Err("invalid D3D11 display depth clear".into());
            }
            gpu.clear_depth(id, flags, depth, stencil, face)
        }

        fn view(&self, data: &[u8]) -> Result<Kind> {
            let [
                _,
                source,
                base,
                count,
                first_layer,
                layer_count,
                dimension,
                access,
            ] = header(data)?;
            let Texture {
                format,
                levels,
                layers,
                misc,
                depth,
                bind,
                ..
            } = self.get(source)?.kind
            else {
                return Err("D3D11 display view requires a texture".into());
            };
            if base >= levels || count == 0 || count > levels - base {
                return Err("invalid D3D11 display mip range".into());
            }
            let valid = match access {
                0 => {
                    matches!(bind, 8 | 0x88)
                        && first_layer < layers
                        && layer_count != 0
                        && layer_count <= layers - first_layer
                        && match dimension {
                            4 => depth == 0 && layers == 1,
                            5 => depth == 0,
                            8 => depth != 0,
                            9 => misc == 4 && first_layer == 0 && layer_count == 6,
                            10 => {
                                misc == 4
                                    && first_layer.is_multiple_of(6)
                                    && layer_count.is_multiple_of(6)
                            }
                            _ => false,
                        }
                }
                1 => {
                    bind & 0x80 != 0
                        && count == 1
                        && first_layer == 0
                        && layer_count == (depth >> base).max(1)
                        && dimension == if depth == 0 { 4 } else { 8 }
                }
                _ => false,
            };
            if !valid {
                return Err("invalid D3D11 display texture view".into());
            }
            Ok(View {
                texture: u64::from(source),
                unordered: access == 1,
                dimension,
                format,
                base,
                count,
                first_layer,
                layer_count,
            })
        }

        fn create(&mut self, raw: *mut c_void, op: u32, data: &[u8], id: u32) -> Result<()> {
            let index = id as usize;
            if index > self.slots.len() || self.slots.get(index).is_some_and(Option::is_some) {
                return Err("nonsequential or occupied D3D11 display material ID".into());
            }
            let kind = match op {
                TEXTURE => texture(raw, data)?,
                STAGE_BUFFER => transfer::buffer(raw, header(data)?)?,
                VIEW => self.view(data)?,
                ATTACHMENT_VIEW => {
                    let [_, source, format] = header(data)?;
                    let Texture {
                        bind: bind @ (0x28 | 0x48),
                        format: base,
                        layers,
                        samples,
                        ..
                    } = self.entry(source)?.kind
                    else {
                        return Err("expected D3D11 display sampled attachment".into());
                    };
                    if attachment::sample_format(bind, base, format) != Some(format) {
                        return Err("invalid D3D11 display attachment SRV".into());
                    }
                    attachment::srv(raw, id, source, format, bind == 0x48, [0, 1], None)?;
                    attachment::sampled_layers(u64::from(source), format, layers, samples)
                }
                SAMPLER => {
                    let [_, f, u, v, w, bias, option, min, max] = header(data)?;
                    sampler([f, u, v, w, bias, option, min, max])
                        .ok_or("invalid D3D11 display sampler")?
                }
                UNIFORM if matches!(data.len(), 12 | 16) => {
                    let [_, size, stride] = header(&data[..12])?;
                    let (usage, bind) = if data.len() == 16 {
                        let [bind @ (0x80 | 0x88)] = header(&data[12..])? else {
                            return Err("invalid D3D11 display structured access".into());
                        };
                        (0, bind)
                    } else {
                        (1, 8)
                    };
                    if size == 0
                        || size > 64 << 20
                        || !(4..=2048).contains(&stride)
                        || !stride.is_multiple_of(4)
                        || !size.is_multiple_of(stride)
                    {
                        return Err("invalid D3D11 display structured buffer".into());
                    }
                    ShaderBuffer([size, usage, bind, 0, buffer::STRUCTURED, stride])
                }
                UNIFORM => {
                    let [_, size] = header(data)?;
                    if !(1..=65536).contains(&size) || !size.is_multiple_of(16) {
                        return Err("invalid D3D11 display uniform buffer size".into());
                    }
                    Uniform(size)
                }
                _ => return Err("unknown D3D11 display material operation".into()),
            };
            let source = match kind {
                View { texture, .. } => texture as u32,
                _ => 0,
            };
            if !matches!(op, STAGE_BUFFER | ATTACHMENT_VIEW) {
                create_material(raw, id, source, kind)?;
            }
            if matches!(kind, View { .. }) {
                self.slots[source as usize].as_mut().unwrap().views += 1;
            }
            if index == self.slots.len() {
                self.slots.push(None);
            }
            self.slots[index] = Some(Entry::new(kind));
            Ok(())
        }

        fn release(&mut self, raw: *mut c_void, id: u32) -> Result<()> {
            let entry = self.entry(id)?;
            if self.bound_depth.is_some_and(|(bound, ..)| bound == id) {
                return Err("D3D11 display depth texture still bound".into());
            }
            if self.bound_color.is_some_and(|c| c.id == id)
                || self.additional.iter().flatten().any(|c| c.id == id)
            {
                return Err("D3D11 display color texture still bound".into());
            }
            if entry.views != 0 {
                return Err("D3D11 display texture still referenced by views".into());
            }
            let kind = entry.kind;
            check(
                unsafe { black_gpu_material_release(raw, id) },
                "display material release",
            )?;
            if let View { texture, .. } = kind {
                self.slots[texture as usize].as_mut().unwrap().views -= 1;
            }
            self.slots[id as usize] = None;
            Ok(())
        }

        fn shader_resource(&self, id: u32) -> Result<&Entry> {
            let entry = self.get(id)?;
            if let View { texture, .. } = entry.kind
                && (self.bound_color.is_some_and(|c| u64::from(c.id) == texture)
                    || self
                        .additional
                        .iter()
                        .flatten()
                        .any(|c| u64::from(c.id) == texture)
                    || self
                        .bound_depth
                        .is_some_and(|(id, ..)| u64::from(id) == texture))
            {
                return Err("D3D11 display shader reads the active render target".into());
            }
            Ok(entry)
        }

        fn graphics_binding(&self, id: u32, b: &Binding) -> Result<bool> {
            let entry = self.shader_resource(id)?;
            if let Uniform(_) = entry.kind {
                return Ok(graphics_uniform(b));
            }
            if b.number >= 2 * STAGE_SLOTS {
                let slot = b.number - 2 * STAGE_SLOTS;
                if let ShaderBuffer([_, 0, 0x80 | 0x88, 0, buffer::STRUCTURED, stride]) = entry.kind
                {
                    return Ok((self.color_count() as u32..8).contains(&slot)
                        && b.layers == Binding::RAW
                        && stride / 4 == b.vectors
                        && entry.initialized[0] != 0);
                }
                return Ok((self.color_count() as u32..8).contains(&slot)
                    && b.vectors == 0
                    && b.layers == 1
                    && matches!(
                        entry.kind,
                        View {
                            dimension: 4,
                            format: 28,
                            count: 1,
                            unordered: true,
                            ..
                        }
                    ));
            }
            if let View {
                texture,
                dimension: 6,
                format: 21 | 41 | 46 | 56,
                unordered: false,
                ..
            } = entry.kind
            {
                let Texture {
                    samples: samples @ (2 | 4 | 8),
                    bind: 0x48,
                    ..
                } = self.entry(texture as u32)?.kind
                else {
                    return Err("invalid multisampled depth source".into());
                };
                return Ok(b.vectors == 0
                    && (STAGE_SLOTS..STAGE_SLOTS + SAMPLER_BASE).contains(&b.number)
                    && b.layers == Binding::MSAA_BASE + samples);
            }
            Ok(entry.matches_binding(b))
        }

        #[cold]
        fn mismatch(&self, id: u32, b: &Binding) -> String {
            let mut message = format!(
                "D3D11 display material binding mismatch slot={} layers={} vectors={} id={id}",
                b.number, b.layers, b.vectors
            );
            if let Ok(entry) = self.entry(id) {
                let detail = match entry.kind {
                    Uniform(size) => format!("uniform bytes={size}"),
                    ShaderBuffer([size, _, bind, _, _, stride]) => {
                        format!("buffer bytes={size} bind={bind:#x} stride={stride}")
                    }
                    Sampler(desc) => format!("sampler filter={:#x}", desc[0]),
                    View {
                        dimension,
                        format,
                        unordered,
                        layer_count,
                        ..
                    } => {
                        format!(
                            "view dim={dimension} fmt={format} uav={unordered} layers={layer_count}"
                        )
                    }
                    Texture {
                        format,
                        depth,
                        samples,
                        layers,
                        bind,
                        misc,
                        ..
                    } => {
                        format!(
                            "texture fmt={format} depth={depth} samples={samples} layers={layers} bind={bind:#x} misc={misc:#x}"
                        )
                    }
                    Staging { .. } => "staging".to_owned(),
                };
                message.push_str(&format!(
                    " actual={detail} init={:?}",
                    entry.initialized.first()
                ));
            }
            message
        }

        pub(in crate::win::d3d11) fn bind(
            &self,
            raw: *mut c_void,
            bindings: &[Binding],
            ids: &[u32],
        ) -> Result<()> {
            if raw.is_null() || ids.len() != bindings.len() || ids.len() > 64 {
                return Err("D3D11 display binding count".into());
            }
            if ids.is_empty() {
                return Ok(());
            }
            for (&id, b) in ids.iter().zip(bindings) {
                if !self.graphics_binding(id, b)? {
                    return Err(self.mismatch(id, b));
                }
            }
            check(
                unsafe { black_gpu_bind(raw, ids.as_ptr(), ids.len() as u32) },
                "display shader descriptors",
            )
        }

        pub(in crate::win::d3d11) fn validate_compute(
            &self,
            bindings: &[Binding],
            ids: &[u32],
        ) -> Result<()> {
            if ids.len() != bindings.len() || ids.is_empty() || ids.len() > 64 {
                return Err("invalid D3D11 display compute binding count".into());
            }
            let mut seen = [0u64; 3];
            // SRVs and UAVs can arrive in either order. Keep outputs at the end.
            let mut ranges = [(0u32, 0u16); 64];
            let (mut reads, mut outputs) = (0, ranges.len());
            for (&id, b) in ids.iter().zip(bindings) {
                if b.number >= STAGE_SLOTS + 8 {
                    return Err("invalid D3D11 display compute slot".into());
                }
                let bits = &mut seen[b.number as usize / 64];
                let bit = 1u64 << (b.number % 64);
                if *bits & bit != 0 {
                    return Err("duplicate D3D11 display compute slot".into());
                }
                *bits |= bit;
                let entry = self.shader_resource(id)?;
                if (SAMPLER_BASE..STAGE_SLOTS).contains(&b.number) {
                    if !entry.matches_binding(b) {
                        return Err("invalid D3D11 display compute sampler or constants".into());
                    }
                    continue;
                }
                let output = b.number >= STAGE_SLOTS;
                let (source, base, count, volume) = match entry.kind {
                    // A full SRV borrows the ID of its texture.
                    Texture {
                        bind: 8 | 0x88,
                        levels,
                        layers: 1,
                        depth,
                        ..
                    } if !output => (id, 0, levels, depth != 0),
                    View {
                        texture,
                        base,
                        count,
                        unordered,
                        dimension: dim @ (4 | 8),
                        ..
                    } if unordered == output => (texture as u32, base, count, dim == 8),
                    _ => return Err("invalid D3D11 display compute image".into()),
                };
                if b.vectors != 0 || b.layers != if volume { u32::MAX - 1 } else { 1 } {
                    return Err("D3D11 display compute image dimension mismatch".into());
                }
                let mask = ((1u16 << count) - 1) << base;
                if output {
                    outputs -= 1;
                    ranges[outputs] = (source, mask);
                } else {
                    let image = self.entry(source)?;
                    // Vulkan initializes a fresh DSV before the first shader read.
                    if !matches!(image.kind, Texture { bind: 0x48, .. })
                        && image.initialized[0] & mask != mask
                    {
                        return Err("D3D11 display compute reads an unwritten mip".into());
                    }
                    ranges[reads] = (source, mask);
                    reads += 1;
                }
            }
            if outputs == ranges.len() {
                return Err("missing D3D11 display compute output".into());
            }
            for i in outputs..ranges.len() {
                let (id, mask) = ranges[i];
                if ranges[..reads]
                    .iter()
                    .chain(&ranges[i + 1..])
                    .any(|&(other, mips)| id == other && mask & mips != 0)
                {
                    return Err("overlapping D3D11 display compute views".into());
                }
            }
            Ok(())
        }

        /// Makes zeros of the levels that nobody wrote and a compute shader is about to read.
        pub(in crate::win::d3d11) fn fill_sources(
            &mut self,
            raw: *mut c_void,
            bindings: &[Binding],
            ids: &[u32],
        ) -> Result<()> {
            for (&id, _) in ids
                .iter()
                .zip(bindings)
                .filter(|(_, b)| b.number < SAMPLER_BASE)
            {
                let (source, mask) = match self.shader_resource(id)?.kind {
                    Texture { levels, .. } => (id, (1u16 << levels) - 1),
                    View {
                        texture,
                        base,
                        count,
                        ..
                    } => (texture as u32, ((1u16 << count) - 1) << base),
                    _ => continue,
                };
                if self.entry(source)?.initialized[0] & mask == mask {
                    continue;
                }
                match unsafe { black_gpu_fill_view11(raw, id) } {
                    0 => {}
                    1 => self.slots[source as usize].as_mut().unwrap().initialized[0] |= mask,
                    code => check(code, "fill unwritten display texture")?,
                }
            }
            Ok(())
        }

        pub(in crate::win::d3d11) fn mark_outputs(&mut self, bindings: &[Binding], ids: &[u32]) {
            for (&id, b) in ids.iter().zip(bindings) {
                if b.number >= STAGE_SLOTS
                    && let View {
                        texture,
                        base,
                        unordered: true,
                        ..
                    } = self.slots[id as usize].as_ref().unwrap().kind
                {
                    self.slots[texture as usize].as_mut().unwrap().initialized[0] |= 1 << base;
                }
            }
        }

        fn entry_mut(&mut self, id: u32) -> Result<&mut Entry> {
            self.slots
                .get_mut(id as usize)
                .and_then(Option::as_mut)
                .filter(|entry| {
                    !matches!(
                        entry.kind,
                        Texture {
                            bind: 0x40 | 0x48,
                            ..
                        }
                    )
                })
                .ok_or_else(|| "unknown display destination".into())
        }
        pub(in crate::win::d3d11) fn read(
            &mut self,
            gpu: &mut Graphics,
            id: u32,
            wait: bool,
            out: &mut [u8],
        ) -> Result<bool> {
            let entry = self.entry_mut(id)?;
            let Staging { layout, .. } = entry.kind else {
                return Err("display read requires staging".into());
            };
            if entry.initialized[0] == 0 {
                return Err("display read without copy".into());
            }
            let ready = transfer::read(gpu, id, layout, wait, out)?;
            if ready {
                entry.initialized[0] = 0;
            }
            Ok(ready)
        }
        pub(in crate::win::d3d11) fn execute(
            &mut self,
            gpu: &Graphics,
            drawn: &mut bool,
            op: u32,
            data: &[u8],
        ) -> Result<()> {
            let raw = gpu.raw;
            if raw.is_null() || data.len() < 4 {
                return Err("missing D3D11 display device or resource ID".into());
            }
            if op == COPY {
                let payload = data
                    .first_chunk::<56>()
                    .filter(|_| data.len() == 56)
                    .ok_or("invalid display texture copy size")?;
                let args = std::array::from_fn(|i| lab::word(payload, i * 4));
                let target = || Texture {
                    samples: 1,
                    width: gpu.width,
                    height: gpu.height,
                    format: gpu.format,
                    depth: 0,
                    layers: 1,
                    levels: 1,
                    misc: 0,
                    bind: 0x20,
                    block: TexelBlock { bytes: 4, dim: 1 },
                };
                let (source, missing) = if args[0] == u32::MAX {
                    if !*drawn {
                        return Err("display copy from empty target".into());
                    }
                    (target(), false)
                } else {
                    let s = self.get(args[0])?;
                    (
                        s.kind,
                        transfer::check_copy_source(s.kind, &s.initialized, args)?,
                    )
                };
                if args[1] == u32::MAX {
                    if gpu.width == 0 || args[0] == u32::MAX {
                        return Err("invalid display target copy".into());
                    }
                    transfer::copy(raw, source, target(), &mut [u16::from(*drawn)], args)?;
                    *drawn = true;
                    return Ok(());
                }
                let dst = self.entry_mut(args[1])?;
                transfer::copy(raw, source, dst.kind, &mut dst.initialized, args)?;
                if missing {
                    // The GPU has cleared only the unreadable levels in the requested source range.
                    transfer::mark_copy_source(&mut self.entry_mut(args[0])?.initialized, args);
                }
                return Ok(());
            }
            let [id] = header(&data[..4])?;
            match op {
                RELEASE if data.len() == 4 => self.release(raw, id),
                CONSTANTS if matches!(self.get(id)?.kind, Uniform(size) | ShaderBuffer([size,_,8|0x80|0x88,0,buffer::STRUCTURED,_]) if size as usize == data.len()-4) =>
                {
                    check(
                        unsafe { black_gpu_constants(raw, id, data[4..].as_ptr(), data.len() - 4) },
                        "display constant upload",
                    )?;
                    self.entry_mut(id)?.initialized[0] = 1;
                    Ok(())
                }
                PIXELS if data.len() >= 24 => {
                    let [_, sub, x, y, width, height] = header(&data[..24])?;
                    let entry = self.entry_mut(id)?;
                    entry.upload(raw, id, sub, [x, y, width, height], &data[24..])
                }
                STAGE_COPY if data.len() >= 36 => {
                    let args = header::<9>(&data[..36])?;
                    let Staging { layout, .. } = self.get(id)?.kind else {
                        return Err("display copy destination requires staging".into());
                    };
                    if args[1] == u32::MAX {
                        if !*drawn
                            || layout.format != gpu.format
                            || args[2] != 0
                            || layout.depth != 0
                        {
                            return Err("invalid display target read".into());
                        }
                    } else {
                        let s = self.get(args[1])?;
                        transfer::check_source(s.kind, &s.initialized, layout, args)?;
                    }
                    let entry = self.entry_mut(id)?;
                    transfer::stage(raw, layout, entry.initialized[0] != 0, args, &data[36..])?;
                    entry.initialized[0] = 1;
                    Ok(())
                }
                TEXTURE | VIEW | ATTACHMENT_VIEW | SAMPLER | UNIFORM | STAGE_BUFFER => {
                    self.create(raw, op, data, id)
                }
                _ => Err("invalid D3D11 display material command".into()),
            }
        }
    }
    impl Entry {
        fn new(kind: Kind) -> Self {
            let initialized = match kind {
                Texture {
                    bind: 0x40 | 0x48, ..
                } => Vec::new(),
                Texture { layers, .. } => vec![0; layers as usize],
                Staging { .. } | Uniform(_) | ShaderBuffer(_) => vec![0],
                _ => Vec::new(),
            };
            Self {
                kind,
                views: 0,
                initialized,
            }
        }

        fn matches_binding(&self, b: &Binding) -> bool {
            binding(&self.kind, b) && (b.vectors == 0 || self.initialized[0] != 0)
        }

        fn upload(
            &mut self,
            raw: *mut c_void,
            id: u32,
            sub: u32,
            rect: [u32; 4],
            payload: &[u8],
        ) -> Result<()> {
            let Texture {
                samples: 1,
                width,
                height,
                depth,
                levels,
                layers,
                block,
                ..
            } = self.kind
            else {
                return Err("D3D11 display upload needs a texture".into());
            };
            if sub >= levels * layers || (depth != 0 && rect != [0; 4]) {
                return Err("invalid D3D11 display subresource".into());
            }
            let mip = sub % levels;
            let mask = &mut self.initialized[(sub / levels) as usize];
            let (w, h) = ((width >> mip).max(1), (height >> mip).max(1));
            let full = [0, 0, w, h];
            let region = if rect == [0; 4] { full } else { rect };
            let [x, y, rw, rh] = region;
            let TexelBlock { dim, bytes } = block;
            if x >= w
                || y >= h
                || rw == 0
                || rh == 0
                || rw > w - x
                || rh > h - y
                || !x.is_multiple_of(dim)
                || !y.is_multiple_of(dim)
                || (!rw.is_multiple_of(dim) && x + rw != w)
                || (!rh.is_multiple_of(dim) && y + rh != h)
            {
                return Err("invalid D3D11 display texture rectangle".into());
            }
            let pitch = rw.div_ceil(dim) * bytes;
            let rows = rh.div_ceil(dim) * (depth >> mip).max(1);
            if payload.len() != (pitch * rows) as usize || payload.len() > MAX_UPLOAD {
                return Err("invalid D3D11 display pixel payload".into());
            }
            let mut bounds = if region == full {
                std::ptr::null()
            } else {
                region.as_ptr()
            };
            let mut first = Vec::new();
            // Vulkan clears the untouched area of a fresh color attachment on the GPU.
            let (pixels, pitch) = if region != full
                && *mask & (1 << mip) == 0
                && !matches!(self.kind, Texture { bind: 0x28, .. })
            {
                let stride = w.div_ceil(dim) * bytes;
                first.resize((stride * h.div_ceil(dim)) as usize, 0);
                let start = (y / dim * stride + x / dim * bytes) as usize;
                for (dst, src) in first[start..]
                    .chunks_mut(stride as usize)
                    .zip(payload.chunks_exact(pitch as usize))
                {
                    dst[..src.len()].copy_from_slice(src);
                }
                bounds = std::ptr::null();
                (&first[..], stride)
            } else {
                (payload, pitch)
            };
            let source = Pixels {
                data: pixels.as_ptr(),
                size: pixels.len(),
                pitch,
                slice: 0,
            };
            check(
                unsafe { black_gpu_pixels(raw, id, sub, 1, bounds, &source) },
                "display texture upload",
            )?;
            *mask |= 1 << mip;
            Ok(())
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn packet(words: &[u32]) -> Vec<u8> {
            words.iter().flat_map(|n| n.to_le_bytes()).collect()
        }

        #[cfg(black_mac_vulkan)]
        #[test]
        fn display_reports_oversized_material_without_retry() -> Result<()> {
            let mut gpu = Graphics::default();
            assert!(dxgi::Catalog::default().device(0, &mut gpu.raw)?);
            let kind = Texture {
                width: 4096,
                height: 4096,
                depth: 0,
                format: 28,
                levels: 1,
                layers: 5,
                bind: 8,
                misc: 0,
                samples: 1,
                block: TexelBlock { bytes: 4, dim: 1 },
            };
            let message = create_material(gpu.raw, 0, 0, kind).unwrap_err();
            for field in [
                "returned -2",
                "type=texture",
                "cause=object-limit",
                "used=0",
                "request=335544320",
                "limit=",
                "retired=0",
                "drained=false",
            ] {
                assert!(message.contains(field), "{message}");
            }
            create_material(gpu.raw, 0, 0, Uniform(16))?;
            Ok(())
        }

        #[test]
        fn color_views_require_single_level_attachments_and_compatible_formats() -> Result<()> {
            let raw = std::ptr::null_mut();
            let desc = [0, 128, 64, 27, 1, 1, 0, 0, 0x28];
            for (i, invalid) in [
                (1, 0),
                (2, 4097),
                (3, 20),
                (3, 71),
                (4, 2),
                (5, 2),
                (6, 4),
                (7, 1),
            ] {
                let mut bad = desc;
                bad[i] = invalid;
                assert!(texture(raw, &packet(&bad)).is_err());
            }
            let b = Binding {
                number: 0,
                layers: 1,
                vectors: 0,
            };
            for base in [9, 10, 27, 28, 29] {
                let mut args = desc;
                args[3] = base;
                let mut r = Resources {
                    slots: vec![
                        Some(Entry::new(texture(raw, &packet(&args))?)),
                        Some(cube()),
                    ],
                    ..Resources::default()
                };
                assert!(!r.get(0)?.matches_binding(&b));
                assert!(r.view(&packet(&[2, 0, 0, 1, 0, 1, 4, 0])).is_err());
                for format in [0, 9, 10, 11, 27, 28, 29, 87] {
                    let valid = if matches!(base, 9 | 10) {
                        format == 10 || (base, format) == (9, 11)
                    } else {
                        matches!(format, 28 | 29) && (base == 27 || base == format)
                    };
                    assert_eq!(r.color_texture(0, format).is_ok(), valid);
                    if !valid {
                        assert!(
                            r.create(raw, ATTACHMENT_VIEW, &packet(&[2, 0, format]), 2)
                                .is_err()
                        );
                    }
                }
                for source in [1, 2, u32::MAX] {
                    assert!(
                        r.create(raw, ATTACHMENT_VIEW, &packet(&[2, source, 28]), 2)
                            .is_err()
                    );
                }
                assert!(r.create(raw, ATTACHMENT_VIEW, &packet(&[2, 0]), 2).is_err());
            }
            Ok(())
        }

        #[test]
        fn multiple_colors_reject_aliases_and_protect_every_view() -> Result<()> {
            let mut gpu = Graphics::default();
            let image = |id, width| {
                texture(gpu.raw, &packet(&[id, width, 32, 27, 1, 1, 0, 0, 0x28]))
                    .map(Entry::new)
                    .map(Some)
            };
            let mut r = Resources {
                slots: vec![
                    image(0, 64)?,
                    image(1, 64)?,
                    image(2, 32)?,
                    Some(Entry::new(attachment::sampled_view(1, 29))),
                ],
                ..Resources::default()
            };
            r.bound_color = Some(r.color_texture(0, 28)?);
            for pairs in [
                &[[0, 28]][..],
                &[[0, 28], [0, 29]],
                &[[0, 28], [2, 29]],
                &[[0, 28], [1, 29], [0, 28]],
                &[[0, 28], [1, 87]],
                &[[0, 28], [u32::MAX, 0]],
                &[[0, 28]; 5],
            ] {
                assert!(r.set_colors(&mut gpu, pairs).is_err());
                assert_eq!(r.color_count(), 1);
            }
            r.shader_resource(3)?;
            r.additional[0] = Some(r.color_texture(1, 28)?);
            assert_eq!(r.color_count(), 2);
            assert!(r.shader_resource(3).is_err());
            assert!(r.release(gpu.raw, 1).is_err());
            r.written();
            assert_eq!(r.get(0)?.initialized, [1]);
            assert_eq!(r.get(1)?.initialized, [1]);
            assert_eq!(r.get(2)?.initialized, [0]);
            Ok(())
        }

        #[test]
        fn color_output_tracks_extent_writes_and_aliases_separately_from_primary() -> Result<()> {
            let mut gpu = Graphics::default();
            let image = texture(gpu.raw, &packet(&[0, 64, 32, 27, 1, 1, 0, 0, 0x28]))?;
            let view = attachment::sampled_view(0, 29);
            let depth = texture(gpu.raw, &packet(&[2, 64, 32, 19, 1, 1, 0, 0, 0x48]))?;
            let mut r = Resources {
                slots: vec![
                    Some(Entry::new(image)),
                    Some(Entry::new(view)),
                    Some(Entry::new(depth)),
                ],
                bound_depth: Some((2, 64, 32)),
                ..Resources::default()
            };
            r.bound_color = Some(r.color_texture(0, 28)?);
            assert!(r.auxiliary());
            assert!(!r.set_color(&mut gpu, false, 0, 28)?);
            r.validate_depth(128, 128)?;
            assert!(r.shader_resource(1).is_err());
            assert!(r.release(gpu.raw, 0).is_err());
            assert!(
                r.clear_color(&mut gpu, false, 0, 28, [f32::NAN; 4])
                    .is_err()
            );
            assert!(
                r.clear_color(&mut gpu, false, u32::MAX, 0, [0.; 4])
                    .is_err()
            );
            assert_eq!(r.get(0)?.initialized, [0]);
            r.written();
            assert_eq!(r.get(0)?.initialized, [1]);
            gpu.format = 28;
            assert!(r.color(&gpu, false, u32::MAX, 29).is_err());
            r.bound_color = r.color(&gpu, true, u32::MAX, 29)?;
            assert!(!r.auxiliary());
            assert!(r.validate_depth(128, 128).is_err());
            r.shader_resource(1)?;
            gpu.format = 87;
            assert!(r.color(&gpu, true, u32::MAX, 29).is_err());
            Ok(())
        }

        #[test]
        fn depth_textures_are_single_level_and_attachment_only() -> Result<()> {
            let raw = std::ptr::null_mut();
            let desc = [0, 4096, 64, 19, 1, 1, 0, 0, 0x40];
            for (i, invalid) in [
                (0, 4096),
                (1, 0),
                (2, 4097),
                (3, 28),
                (4, 2),
                (5, 2),
                (6, 4),
                (7, 1),
            ] {
                let mut bad = desc;
                bad[i] = invalid;
                assert!(texture(raw, &packet(&bad)).is_err());
            }
            for format in [19, 20] {
                let mut args = desc;
                args[3] = format;
                let mut r = Resources {
                    slots: vec![Some(Entry::new(texture(raw, &packet(&args))?))],
                    ..Resources::default()
                };
                assert_eq!(r.depth_size(0, 0)?, (4096, 64));
                assert!(r.get(0).is_err());
                assert!(r.entry_mut(0).is_err());
                for access in [0, 1] {
                    assert!(r.view(&packet(&[1, 0, 0, 1, 0, 1, 4, access])).is_err());
                }
            }
            Ok(())
        }

        #[test]
        fn depth_srv_is_explicit_and_conflicts_with_writable_depth() -> Result<()> {
            let raw = std::ptr::null_mut();
            let depth = texture(raw, &packet(&[0, 640, 360, 19, 1, 1, 0, 0, 0x48]))?;
            let dsv = texture(raw, &packet(&[1, 640, 360, 19, 1, 1, 0, 0, 0x40]))?;
            let view = attachment::sampled_view(0, 21);
            let mut r = Resources {
                slots: vec![
                    Some(Entry::new(depth)),
                    Some(Entry::new(dsv)),
                    Some(Entry::new(view)),
                ],
                ..Resources::default()
            };
            assert_eq!(r.depth_size(0, 0)?, (640, 360));
            assert!(r.color_texture(0, 21).is_err());
            assert!(r.get(0).is_err());
            assert!(r.entry_mut(0).is_err());
            assert!(r.view(&packet(&[3, 0, 0, 1, 0, 1, 4, 0])).is_err());
            for (source, format) in [(0, 0), (0, 19), (0, 20), (0, 22), (1, 21), (2, 21)] {
                assert!(
                    r.create(raw, ATTACHMENT_VIEW, &packet(&[3, source, format]), 3)
                        .is_err()
                );
            }
            r.bound_depth = Some((1, 640, 360));
            r.shader_resource(2)?;
            r.bound_depth = Some((0, 640, 360));
            assert!(r.shader_resource(2).is_err());
            Ok(())
        }

        #[test]
        fn structured_buffers_validate_extent_and_require_a_matching_initialized_view() -> Result<()>
        {
            let mut r = Resources::default();
            for (size, stride) in [
                (0, 4),
                (4, 0),
                (8, 3),
                (32, 20),
                (4096, 4096),
                ((64 << 20) + 4, 4),
            ] {
                assert!(
                    r.create(
                        std::ptr::null_mut(),
                        UNIFORM,
                        &packet(&[0, size, stride]),
                        0
                    )
                    .is_err()
                );
            }
            let mut entry = Entry::new(ShaderBuffer([80, 1, 8, 0, buffer::STRUCTURED, 20]));
            let b = Binding {
                number: 7,
                vectors: 5,
                layers: Binding::RAW,
            };
            assert!(!entry.matches_binding(&b));
            entry.initialized[0] = 1;
            assert!(entry.matches_binding(&b));
            assert!(!entry.matches_binding(&Binding { vectors: 1, ..b }));
            assert!(entry.matches_binding(&Binding {
                number: STAGE_SLOTS,
                ..b
            }));
            assert!(!entry.matches_binding(&Binding {
                number: STAGE_SLOTS + SAMPLER_BASE,
                ..b
            }));
            assert!(!entry.matches_binding(&Binding {
                number: BUFFER_BASE,
                ..b
            }));
            assert!(!entry.matches_binding(&Binding { layers: 1, ..b }));
            Ok(())
        }

        #[test]
        fn multisample_depth_requires_typed_pixel_fetch_and_matching_sample_count() -> Result<()> {
            let raw = std::ptr::null_mut();
            let desc = [0, 64, 32, 19, 1, 1, 0, 0, 0x48, 4];
            for (i, v) in [
                (3, 20),
                (4, 2),
                (5, 6),
                (6, 4),
                (7, 1),
                (8, 0x28),
                (9, 0),
                (9, 1),
                (9, 3),
                (9, 16),
            ] {
                let mut bad = desc;
                bad[i] = v;
                assert!(texture(raw, &packet(&bad)).is_err());
            }
            assert!(texture(raw, &packet(&[0, 4096, 4096, 19, 1, 1, 0, 0, 0x48, 8])).is_err());
            for samples in [2, 4, 8] {
                let mut header = desc;
                header[9] = samples;
                let depth = texture(raw, &packet(&header))?;
                let srv = attachment::sampled_layers(0, 21, 1, samples);
                let mut r = Resources {
                    slots: vec![Some(Entry::new(depth)), Some(Entry::new(srv))],
                    ..Resources::default()
                };
                let b = Binding {
                    number: STAGE_SLOTS,
                    vectors: 0,
                    layers: Binding::MSAA_BASE + samples,
                };
                assert!(r.graphics_binding(1, &b)?);
                for (number, vectors, layers) in [
                    (0, 0, b.layers),
                    (STAGE_SLOTS + SAMPLER_BASE, 0, b.layers),
                    (STAGE_SLOTS, 1, b.layers),
                    (STAGE_SLOTS, 0, 1),
                    (STAGE_SLOTS, 0, Binding::COMPARISON),
                    (
                        STAGE_SLOTS,
                        0,
                        Binding::MSAA_BASE + if samples == 2 { 4 } else { 2 },
                    ),
                ] {
                    assert!(!r.graphics_binding(
                        1,
                        &Binding {
                            number,
                            vectors,
                            layers
                        }
                    )?);
                }
                r.bound_depth = Some((0, 64, 32));
                assert!(r.graphics_binding(1, &b).is_err());
                assert!(r.validate_depth(64, 32).is_err());
                r.bound_color = Some(Color {
                    id: u32::MAX,
                    format: u32::MAX,
                    size: (0, 0),
                });
                r.validate_depth(64, 32)?;
            }
            Ok(())
        }

        #[test]
        fn depth_bindings_and_clear_packets_are_checked_before_native_calls() -> Result<()> {
            let mut gpu = Graphics::default();
            let kind = texture(gpu.raw, &packet(&[0, 64, 32, 20, 1, 1, 0, 0, 0x40]))?;
            let mut r = Resources {
                slots: vec![Some(Entry::new(kind)), Some(cube())],
                bound_depth: Some((0, 64, 32)),
                ..Resources::default()
            };
            assert!(!r.set_depth(&mut gpu, 0, 0)?);
            for id in [1, 2, 4096] {
                assert!(r.set_depth(&mut gpu, id, 0).is_err());
            }
            assert!(r.release(gpu.raw, 0).is_err());
            r.validate_depth(64, 32)?;
            r.bound_color = Some(Color {
                id: u32::MAX,
                format: u32::MAX,
                size: (0, 0),
            });
            assert!(r.auxiliary());
            r.validate_depth(128, 128)?;
            let depth = r.bound_depth.take();
            assert!(r.validate_depth(64, 32).is_err());
            r.bound_depth = depth;
            r.bound_color = None;
            assert!(r.validate_depth(64, 33).is_err());
            assert!(r.validate_depth(63, 32).is_err());
            for args in [
                [0, 0, 0, 0],
                [0, 4, 0, 0],
                [1, 3, 0, 0],
                [2, 1, 0, 0],
                [0, 1, f32::NAN.to_bits(), 0],
                [0, 1, 1.1f32.to_bits(), 0],
                [0, 3, (-0.1f32).to_bits(), 0],
                [0, 2, 0, 256],
            ] {
                assert!(r.clear_depth(&mut gpu, &packet(&args)).is_err());
            }
            assert!(r.clear_depth(&mut gpu, &packet(&[0, 1, 0])).is_err());
            Ok(())
        }

        fn cube() -> Entry {
            cubes(1)
        }

        fn cubes(count: u32) -> Entry {
            Entry::new(Texture {
                samples: 1,
                width: 16,
                height: 16,
                levels: 3,
                layers: count * 6,
                format: 71,
                bind: 8,
                misc: 4,
                depth: 0,
                block: TexelBlock { dim: 4, bytes: 8 },
            })
        }

        #[test]
        fn cube_arrays_keep_face_ranges_distinct_from_sampleable_cubes() -> Result<()> {
            let r = Resources {
                slots: vec![Some(cubes(2)), Some(cube())],
                ..Resources::default()
            };
            let array = r.view(&packet(&[2, 0, 1, 2, 6, 6, 10, 0]))?;
            let single = r.view(&packet(&[2, 0, 1, 2, 0, 6, 9, 0]))?;
            assert!(r.view(&packet(&[2, 1, 0, 3, 0, 6, 10, 0])).is_ok());
            assert!(r.view(&packet(&[2, 0, 0, 3, 0, 12, 10, 0])).is_ok());
            for [start, count, dim] in [[6, 6, 9], [1, 6, 10], [0, 5, 10], [6, 12, 10]] {
                let view = [2, 0, 1, 1, start, count, dim, 0];
                assert!(r.view(&packet(&view)).is_err());
            }
            for layers in [1, 6, u32::MAX] {
                let b = Binding {
                    number: 0,
                    vectors: 0,
                    layers,
                };
                assert!(!binding(&array, &b));
                assert!(!binding(&r.get(0)?.kind, &b));
                assert_eq!(binding(&single, &b), layers == 6);
            }
            Ok(())
        }

        #[test]
        fn validates_dense_ids_and_live_views_before_allocating() {
            let missing = std::ptr::null_mut();
            let mut entry = cube();
            entry.views = 1;
            let mut r = Resources {
                slots: vec![Some(entry)],
                ..Resources::default()
            };
            assert!(header::<1>(&packet(&[4096])).is_err());
            assert!(header::<2>(&packet(&[0])).is_err());
            assert!(header::<1>(&packet(&[0, 0])).is_err());
            assert!(r.create(missing, UNIFORM, &packet(&[2, 16]), 2).is_err());
            assert!(r.create(missing, UNIFORM, &packet(&[0, 16]), 0).is_err());
            assert!(r.create(missing, UNIFORM, &packet(&[1, 18]), 1).is_err());
            assert!(r.release(missing, 0).is_err());
            assert!(r.release(missing, 1).is_err());
            assert!(r.view(&packet(&[1, 0, 2, 1, 0, 6, 9, 0])).is_ok());
            assert!(r.view(&packet(&[1, 0, 0, 2, 4, 2, 5, 0])).is_ok());
            for v in [
                [1, 0, 2, 2, 0, 6, 9, 0],
                [1, 0, 1, 1, 1, 6, 9, 0],
                [1, 0, 0, 2, 0, 1, 4, 0],
                [1, 0, 0, 1, 5, 2, 5, 0],
                [1, 2, 0, 1, 0, 6, 9, 0],
                [1, 0, 0, 1, 0, 6, 9, 1],
            ] {
                assert!(r.view(&packet(&v)).is_err());
            }
        }

        fn image(depth: u32, bind: u32) -> Entry {
            Entry::new(Texture {
                samples: 1,
                width: 8,
                height: 4,
                depth,
                levels: 3,
                layers: 1,
                format: 28,
                bind,
                misc: 0,
                block: TexelBlock { dim: 1, bytes: 4 },
            })
        }

        #[test]
        fn volume_upload_strips_padding_and_requires_every_slice() {
            let src = [1, 2, 0, 3, 4, 0, 0, 0, 5, 6, 0, 7, 8];
            assert_eq!(
                pack_pixels(&src, 2, 3, 8).unwrap(),
                [1, 2, 3, 4, 5, 6, 7, 8]
            );
            assert_eq!(pack_pixels(&src[..10], 2, 2, 8).unwrap(), [1, 2, 5, 6]);
            assert!(pack_pixels(&src, 3, 2, 8).is_err());
            let mut entry = image(4, 8);
            let missing = std::ptr::null_mut();
            for (sub, rect, len) in [
                (0, [0; 4], 128),
                (0, [0; 4], 513),
                (0, [0, 0, 8, 4], 512),
                (1, [0; 4], 32),
                (2, [0; 4], 16),
            ] {
                assert!(entry.upload(missing, 0, sub, rect, &vec![0; len]).is_err());
            }
            assert_eq!(entry.initialized, [0]);
        }

        #[test]
        fn rejects_invalid_storage_textures_and_volume_views() {
            let missing = std::ptr::null_mut();
            for v in [
                [0, 8, 8, 28, 1, 1, 0, 1, 0],
                [0, 8, 8, 28, 1, 2, 0, 0, 0x88],
                [0, 8, 8, 87, 1, 1, 0, 0, 0x80],
                [0, 8, 8, 29, 1, 1, 0, 1, 0x88],
                [0, 8, 8, 87, 1, 1, 0, 1, 8],
                [0, 8, 8, 28, 1, 1, 0, 2049, 8],
                [0, 256, 256, 28, 1, 1, 0, 257, 8],
            ] {
                assert!(texture(missing, &packet(&v)).is_err());
            }
            let r = Resources {
                slots: vec![Some(image(8, 0x80)), Some(image(0, 8))],
                ..Resources::default()
            };
            assert!(r.view(&packet(&[2, 0, 1, 1, 0, 4, 8, 1])).is_ok());
            for v in [
                [2, 0, 1, 1, 0, 1, 8, 0],
                [2, 0, 1, 1, 0, 1, 8, 1],
                [2, 0, 1, 1, 0, 4, 4, 1],
                [2, 0, 1, 1, 0, 4, 8, 2],
                [2, 0, 1, 2, 0, 4, 8, 1],
                [2, 0, 1, 1, 1, 4, 8, 1],
                [2, 1, 0, 1, 0, 1, 4, 1],
            ] {
                assert!(r.view(&packet(&v)).is_err());
            }
        }

        #[test]
        fn structured_outputs_require_write_access_and_matching_stride() -> Result<()> {
            let mut r = Resources::default();
            for bind in [0, 8, 0x81, 0xff] {
                assert!(
                    r.create(std::ptr::null_mut(), UNIFORM, &packet(&[0, 64, 4, bind]), 0)
                        .is_err()
                );
            }
            let b = Binding {
                number: 2 * STAGE_SLOTS + 1,
                vectors: 4,
                layers: Binding::RAW,
            };
            for (id, bind) in [8, 0x80, 0x88].into_iter().enumerate() {
                let mut e = Entry::new(ShaderBuffer([
                    64,
                    u32::from(bind == 8),
                    bind,
                    0,
                    buffer::STRUCTURED,
                    16,
                ]));
                e.initialized[0] = 1;
                r.slots.push(Some(e));
                assert_eq!(r.graphics_binding(id as u32, &b)?, bind & 0x80 != 0);
                assert_eq!(
                    r.graphics_binding(
                        id as u32,
                        &Binding {
                            number: STAGE_SLOTS,
                            ..b
                        }
                    )?,
                    bind & 8 != 0
                );
            }
            for invalid in [
                Binding { number: 320, ..b },
                Binding { number: 328, ..b },
                Binding { vectors: 3, ..b },
                Binding { layers: 1, ..b },
            ] {
                assert!(!r.graphics_binding(2, &invalid)?);
            }
            r.slots[2].as_mut().unwrap().initialized[0] = 0;
            assert!(!r.graphics_binding(2, &b)?);
            Ok(())
        }

        #[test]
        fn pixel_storage_requires_a_writable_2d_view_after_color_slots() -> Result<()> {
            let mut r = Resources {
                slots: vec![Some(image(0, 0x88)), Some(image(8, 0x88))],
                ..Resources::default()
            };
            for data in [
                [2, 0, 1, 1, 0, 1, 4, 1],
                [3, 0, 1, 1, 0, 1, 4, 0],
                [4, 1, 1, 1, 0, 4, 8, 1],
            ] {
                let kind = r.view(&packet(&data))?;
                r.slots.push(Some(Entry::new(kind)));
            }
            let b = Binding {
                number: 2 * STAGE_SLOTS + 1,
                vectors: 0,
                layers: 1,
            };
            assert!(r.graphics_binding(2, &b)?);
            for id in [0, 1, 3, 4] {
                assert!(!r.graphics_binding(id, &b)?);
            }
            for (number, vectors, layers) in [(320, 0, 1), (328, 0, 1), (321, 1, 1), (321, 0, 6)] {
                assert!(!r.graphics_binding(
                    2,
                    &Binding {
                        number,
                        vectors,
                        layers
                    }
                )?);
            }
            r.mark_outputs(&[b], &[2]);
            assert_eq!(r.entry(0)?.initialized[0], 2);
            Ok(())
        }

        #[test]
        fn compute_validates_borrowed_views_and_marks_only_output_mips() -> Result<()> {
            for (depth, dim, layers) in [(0u32, 4, 1), (8, 8, u32::MAX - 1)] {
                let mut r = Resources {
                    slots: vec![Some(image(depth, 0x88)), Some(image(depth, 8))],
                    ..Resources::default()
                };
                for (id, base, access) in [(2, 0, 0), (3, 1, 1), (4, 1, 1), (5, 2, 1), (6, 1, 0)] {
                    let slices = if access == 0 {
                        1
                    } else {
                        (depth >> base).max(1)
                    };
                    let kind = r.view(&packet(&[id, 0, base, 1, 0, slices, dim, access]))?;
                    r.slots.push(Some(Entry::new(kind)));
                }
                let [input, output, second] =
                    [0, STAGE_SLOTS, STAGE_SLOTS + 1].map(|number| Binding {
                        number,
                        layers,
                        vectors: 0,
                    });
                let b = [input, output];
                assert!(r.validate_compute(&b, &[2, 3]).is_err());
                r.entry_mut(0)?.initialized[0] = 1;
                r.validate_compute(&b, &[2, 3])?;
                r.mark_outputs(&b, &[2, 3]);
                assert_eq!(r.get(0)?.initialized, [3]);
                r.validate_compute(&[output, input], &[5, 6])?;
                r.validate_compute(&[output, second], &[3, 5])?;
                assert!(r.validate_compute(&[output, second], &[3, 4]).is_err());
                assert!(r.validate_compute(&[output, output], &[3, 5]).is_err());
                assert!(r.validate_compute(&b, &[6, 3]).is_err());
                assert!(r.validate_compute(&b, &[3, 5]).is_err());
                assert!(r.validate_compute(&b, &[2, 0]).is_err());
                assert!(r.validate_compute(&b, &[2, 6]).is_err());
                assert!(r.validate_compute(&b, &[2, 7]).is_err());
                assert!(r.validate_compute(&b, &[2]).is_err());
                assert!(
                    r.validate_compute(&[Binding { layers: 6, ..input }, output], &[2, 3])
                        .is_err()
                );
                r.entry_mut(0)?.initialized[0] = 7;
                r.entry_mut(1)?.initialized[0] = 7;
                assert!(r.validate_compute(&b, &[0, 3]).is_err());
                r.validate_compute(&b, &[1, 3])?;
                assert!(!binding(&r.get(3)?.kind, &input));
                assert!(!binding(&image(depth, 0x80).kind, &input));
            }
            Ok(())
        }

        #[test]
        fn compute_checks_sampler_slots_and_initialized_constants() -> Result<()> {
            let mut r = Resources {
                slots: vec![Some(image(0, 0x80))],
                ..Resources::default()
            };
            let view = r.view(&packet(&[1, 0, 0, 1, 0, 1, 4, 1]))?;
            let filter = sampler([0x15, 1, 2, 3, 0, 1, 0, 0]).unwrap();
            for kind in [view, filter, Uniform(64)] {
                r.slots.push(Some(Entry::new(kind)));
            }
            let mut bindings = [
                Binding {
                    number: STAGE_SLOTS,
                    layers: 1,
                    vectors: 0,
                },
                Binding {
                    number: SAMPLER_BASE + 15,
                    layers: 0,
                    vectors: 0,
                },
                Binding {
                    number: BUFFER_BASE + 13,
                    layers: 0,
                    vectors: 4,
                },
            ];
            let ids = [1, 2, 3];
            assert!(r.validate_compute(&bindings, &ids).is_err());
            r.entry_mut(3)?.initialized[0] = 1;
            r.validate_compute(&bindings, &ids)?;
            assert!(r.validate_compute(&bindings, &[1, 3, 2]).is_err());
            bindings[2].vectors = 5;
            assert!(r.validate_compute(&bindings, &ids).is_err());
            bindings[2].vectors = 4;
            bindings[2].number += 1;
            assert!(r.validate_compute(&bindings, &ids).is_err());
            Ok(())
        }

        #[test]
        fn rejects_malformed_rectangles_and_payloads_before_transfer() {
            let mut entry = cube();
            let missing = std::ptr::null_mut();
            for (sub, rect, len) in [
                (18, [0; 4], 128),
                (0, [0; 4], 127),
                (17, [0; 4], 9),
                (1, [0, 0, 4, 8], 15),
                (0, [0, 0, 0, 1], 0),
                (0, [u32::MAX, 4, 4, 4], 8),
                (0, [0, 0, 5, 4], 16),
                (0, [3, 0, 4, 4], 8),
                (1, [4, 4, 8, 4], 16),
            ] {
                assert!(entry.upload(missing, 0, sub, rect, &vec![0; len]).is_err());
            }
            assert_eq!(entry.initialized, [0; 6]);
        }

        #[test]
        fn depth_cube_checks_layers_faces_and_view_dimension() -> Result<()> {
            let mut gpu = Graphics::default();
            let desc = [0, 32, 32, 19, 1, 6, 4, 0, 0x48];
            for (offset, invalid) in [(1, 64), (3, 20), (4, 2), (5, 5), (5, 12), (6, 0), (8, 0x40)]
            {
                let mut bad = desc;
                bad[offset] = invalid;
                assert!(texture(gpu.raw, &packet(&bad)).is_err());
            }
            let image = texture(gpu.raw, &packet(&desc))?;
            let mut r = Resources {
                slots: vec![Some(Entry::new(image))],
                ..Resources::default()
            };
            for face in 0..6 {
                assert_eq!(r.depth_size(0, face)?, (32, 32));
            }
            for face in [6, u32::MAX] {
                assert!(r.set_depth(&mut gpu, 0, face).is_err());
                assert!(r.set_depth(&mut gpu, u32::MAX, face).is_err());
                assert!(
                    r.clear_depth(&mut gpu, &packet(&[0, 1, 0, 0, face]))
                        .is_err()
                );
            }
            let b = Binding {
                number: STAGE_SLOTS,
                vectors: 0,
                layers: Binding::CUBE_COMPARISON,
            };
            let depth = attachment::sampled_layers(0, 21, 6, 1);
            assert!(binding(&depth, &b));
            assert!(!binding(
                &depth,
                &Binding {
                    layers: Binding::COMPARISON,
                    ..b
                }
            ));
            assert!(!binding(&attachment::sampled_view(0, 21), &b));
            assert!(!binding(&cube().kind, &b));
            Ok(())
        }

        #[test]
        fn comparison_sampler_keeps_function_and_requires_typed_depth_view() {
            let sampler_slot = Binding {
                number: STAGE_SLOTS + SAMPLER_BASE,
                vectors: 0,
                layers: Binding::COMPARISON,
            };
            for filter in [0x80, 0x81, 0x84, 0x85, 0x90, 0x91, 0x94, 0x95] {
                for func in 0..=9 {
                    let state = sampler([filter, 3, 3, 3, 0, func, 0, f32::MAX.to_bits()]);
                    if !(1..=8).contains(&func) {
                        assert!(state.is_none());
                        continue;
                    }
                    let kind = state.unwrap();
                    assert!(matches!(kind, Sampler(d) if d[6] == func));
                    assert!(binding(&kind, &sampler_slot));
                    assert!(!binding(
                        &kind,
                        &Binding {
                            layers: 0,
                            ..sampler_slot
                        }
                    ));
                }
            }
            let plain = sampler([0x15, 3, 3, 3, 0, 1, 0, 0]).unwrap();
            assert!(!binding(&plain, &sampler_slot));
            assert!(sampler([0xd5, 3, 3, 3, 0, 4, 0, 0]).is_none());
            let image = Binding {
                number: STAGE_SLOTS,
                ..sampler_slot
            };
            assert!(binding(&attachment::sampled_view(0, 21), &image));
            assert!(!binding(&attachment::sampled_view(0, 28), &image));
            assert!(!binding(&cube().kind, &image));
        }

        #[test]
        fn graphics_constants_keep_the_declared_range_and_bound_the_slot() -> Result<()> {
            let r = Resources {
                slots: vec![Some(Entry::new(Uniform(16)))],
                ..Resources::default()
            };
            let b = Binding {
                number: STAGE_SLOTS + BUFFER_BASE + 1,
                vectors: 2,
                layers: 0,
            };
            assert!(r.graphics_binding(0, &b)?);
            assert!(r.graphics_binding(
                0,
                &Binding {
                    number: BUFFER_BASE,
                    vectors: 4096,
                    ..b
                }
            )?);
            for invalid in [
                Binding { vectors: 0, ..b },
                Binding { vectors: 4097, ..b },
                Binding {
                    number: BUFFER_BASE - 1,
                    ..b
                },
                Binding {
                    number: BUFFER_BASE + 14,
                    ..b
                },
                Binding {
                    number: 2 * STAGE_SLOTS + BUFFER_BASE,
                    ..b
                },
                Binding { layers: 1, ..b },
            ] {
                assert!(!r.graphics_binding(0, &invalid)?);
            }
            assert!(r.graphics_binding(1, &b).is_err());
            let report = r.mismatch(0, &b);
            assert!(report.contains("slot=305 layers=0 vectors=2 id=0 actual=uniform bytes=16"));
            Ok(())
        }

        #[test]
        fn validates_graphics_binding_kinds_and_sampler_fields() {
            let image = Binding {
                number: STAGE_SLOTS,
                vectors: 0,
                layers: 6,
            };
            assert!(binding(&cube().kind, &image));
            assert!(!binding(&cube().kind, &Binding { layers: 1, ..image }));
            let params = Binding {
                number: BUFFER_BASE,
                vectors: 4,
                layers: 0,
            };
            assert!(binding(&Uniform(64), &params));
            assert!(!binding(&Uniform(48), &params));
            assert!(!binding(
                &Uniform(64),
                &Binding {
                    number: 319,
                    ..params
                }
            ));
            let desc = [0x55, 1, 2, 3, 0, 4, 0, f32::MAX.to_bits()];
            let state = sampler(desc).unwrap();
            assert!(binding(
                &state,
                &Binding {
                    number: SAMPLER_BASE,
                    layers: 0,
                    vectors: 0
                }
            ));
            assert!(!binding(&state, &image));
            for (at, bad) in [
                (0, 0x88),
                (2, 0),
                (4, f32::NAN.to_bits()),
                (5, 17),
                (7, (-1f32).to_bits()),
            ] {
                let mut v = desc;
                v[at] = bad;
                assert!(sampler(v).is_none());
            }
        }
    }
}
