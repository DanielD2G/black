use super::*;
use crate::win::d3d11::target::RENDER_TARGET_VIEW;

mod depth;
pub(super) use depth::black_gpu_clear_depth11;
/// The option of a texture whose levels the GPU makes from the first one.
pub(super) const GENERATE_MIPS: u32 = 1;
const DEPTH_VIEW: u128 = 0xb6a9844fb925adaf48c318769fdac92a;

/// A typeless depth format, with the typed views of its attachment and of its
/// depth plane. `depth_formats11` in `depth11.h` lists the same ones.
pub(in crate::win::d3d11) struct DepthFormat {
    pub base: u32,
    pub view: u32,
    pub sampled: u32,
    bytes: u32,
}

const DEPTHS: [DepthFormat; 4] = [
    DepthFormat::new(19, 20, 21, 8),
    DepthFormat::new(44, 45, 46, 4),
    DepthFormat::new(39, 40, 41, 4),
    DepthFormat::new(53, 55, 56, 2),
];

impl DepthFormat {
    const fn new(base: u32, view: u32, sampled: u32, bytes: u32) -> Self {
        Self {
            base,
            view,
            sampled,
            bytes,
        }
    }

    /// The entry of any of its formats.
    pub fn any(format: u32) -> Option<&'static Self> {
        DEPTHS
            .iter()
            .find(|d| [d.base, d.view, d.sampled].contains(&format))
    }

    /// The entry of a depth texture, which is typeless or has its view format.
    fn of(texture: u32) -> Option<&'static Self> {
        DEPTHS.iter().find(|d| [d.base, d.view].contains(&texture))
    }
}

/// Whether an attachment view of this format is a depth one.
fn depth_view(format: u32) -> bool {
    DEPTHS.iter().any(|d| d.view == format)
}

unsafe extern "C" {
    pub(super) fn black_gpu_depth11(
        gpu: *mut c_void,
        id: u32,
        w: u32,
        h: u32,
        format: u32,
        bind: u32,
        layers: u32,
        samples: u32,
    ) -> i32;
    fn black_gpu_depth_srv11(gpu: *mut c_void, id: u32, source: u32) -> i32;
    pub(super) fn black_gpu_attachment11(
        gpu: *mut c_void,
        id: u32,
        w: u32,
        h: u32,
        format: u32,
        levels: u32,
        storage: u32,
    ) -> i32;
    fn black_gpu_attachment_srv11(
        gpu: *mut c_void,
        id: u32,
        source: u32,
        format: u32,
        base: u32,
        count: u32,
    ) -> i32;
    fn black_gpu_set_colors11(
        gpu: *mut c_void,
        pairs: *const u32,
        mips: *const u32,
        count: u32,
    ) -> i32;
    fn black_gpu_set_target11(gpu: *mut c_void, id: u32, format: u32, mip: u32) -> i32;
    fn black_gpu_clear_target11(
        gpu: *mut c_void,
        id: u32,
        format: u32,
        mip: u32,
        rgba: *const f32,
    ) -> i32;
}

#[derive(Clone, Copy)]
struct Attachment {
    texture: u64,
    id: u32,
    format: u32,
    refs: u32,
    face: Option<u32>,
    array_rtv: bool,
    mip: u32,
    /// First W slice and number of slices for a volume RTV at level zero.
    slices: Option<[u32; 2]>,
    /// The read-only flags of a depth view.
    read: u32,
}

#[derive(Default)]
pub(super) struct Attachments {
    views: Numbers<u64, Attachment>,
    /// The first bound view, the other ones packed, and all of them by slot.
    selected: u64,
    additional: [u64; 7],
    slots: [u64; 8],
    depth: u64,
    writing: u64,
    writing_depth: u64,
    /// How many views have an integer format.
    integers: u32,
}

impl Attachments {
    /// More than the single view of slot 0 is bound.
    fn several(&self) -> bool {
        self.slots[1..].iter().any(|v| *v != 0)
    }
}

pub(super) fn valid_layers(bind: u32, width: u32, height: u32, layers: u32, misc: u32) -> bool {
    (layers, misc) == (1, 0)
        || (bind, layers, misc) == (0x28, 1, GENERATE_MIPS)
        || (bind, layers, misc) == (0x48, 6, 4) && width == height
}

/// Bytes per texel and the typed views of a color texture, primary first.
/// `color_members11` in `material.h` lists the same members for the image.
fn color_views(base: u32) -> Option<(u32, &'static [u32])> {
    Some(match base {
        1 | 2 => (16, &[2]),
        9 => (8, &[10, 11]),
        10 => (8, &[10]),
        11 => (8, &[11]),
        13 => (8, &[13]),
        15 | 16 => (8, &[16]),
        23 | 24 => (4, &[24]),
        26 => (4, &[26]),
        27 => (4, &[28, 29, 31]),
        28 => (4, &[28]),
        29 => (4, &[29]),
        31 => (4, &[31]),
        33 => (4, &[34, 35]),
        34 => (4, &[34]),
        35 => (4, &[35]),
        37 => (4, &[37]),
        39 => (4, &[41, 42]),
        41 => (4, &[41]),
        42 => (4, &[42]),
        48 | 49 => (2, &[49]),
        51 => (2, &[51]),
        53 => (2, &[54, 56]),
        54 => (2, &[54]),
        56 => (2, &[56]),
        58 => (2, &[58]),
        60 | 61 => (1, &[61]),
        63 => (1, &[63]),
        87 => (4, &[87]),
        90 => (4, &[87, 91]),
        91 => (4, &[91]),
        _ => return None,
    })
}

pub(super) fn block_bytes(bind: u32, format: u32) -> Option<u32> {
    match (bind, format) {
        (0x40, _) => DepthFormat::of(format).map(|d| d.bytes),
        (0x48, _) => DEPTHS.iter().find(|d| d.base == format).map(|d| d.bytes),
        (0x28, _) => color_views(format).map(|v| v.0),
        _ => None,
    }
}

pub(super) fn view_format(base: u32, requested: u32, swap: bool) -> Option<u32> {
    let format = if requested == 0 { base } else { requested };
    let typed = color_views(base).is_some_and(|v| v.1.contains(&format));
    (typed || (base, format, swap) == (28, 29, true)).then_some(format)
}

pub(super) fn sample_format(bind: u32, base: u32, requested: u32) -> Option<u32> {
    if bind == 0x48 {
        DEPTHS
            .iter()
            .find(|d| (d.base, d.sampled) == (base, requested))
            .map(|d| d.sampled)
    } else {
        view_format(base, requested, false)
    }
}

pub(super) fn sampled_view(texture: u64, format: u32) -> Kind {
    sampled_layers(texture, format, 1, 1)
}

pub(super) fn sampled_layers(texture: u64, format: u32, layers: u32, samples: u32) -> Kind {
    sampled_levels(texture, format, layers, samples, [0, 1])
}

fn sampled_levels(
    texture: u64,
    format: u32,
    layers: u32,
    samples: u32,
    [base, count]: [u32; 2],
) -> Kind {
    View {
        texture,
        unordered: false,
        dimension: if samples > 1 {
            6
        } else if layers == 6 {
            9
        } else {
            4
        },
        format,
        base,
        count,
        first_layer: 0,
        layer_count: layers,
    }
}

pub(super) fn srv(
    raw: *mut c_void,
    id: u32,
    source: u32,
    format: u32,
    depth: bool,
    [base, count]: [u32; 2],
    #[cfg(feature = "lab")] remote: Option<&mut lab::Client>,
) -> Result<()> {
    #[cfg(feature = "lab")]
    if let Some(client) = remote {
        return display::attachment_view(client, id, source, format);
    }
    if depth {
        return check(
            unsafe { black_gpu_depth_srv11(raw, id, source) },
            "depth attachment SRV",
        );
    }
    check(
        unsafe { black_gpu_attachment_srv11(raw, id, source, format, base, count) },
        "color attachment SRV",
    )
}

impl Graphics {
    pub(super) fn bind_colors(&mut self, pairs: &[[u32; 2]], mips: &[u32; 8]) -> Result<()> {
        #[cfg(feature = "lab")]
        if let Some(client) = &mut self.draw.remote {
            return client.record(display::SET_COLOR, pairs.as_flattened(), &[]);
        }
        check(
            unsafe {
                black_gpu_set_colors11(
                    self.raw,
                    pairs.as_flattened().as_ptr(),
                    mips.as_ptr(),
                    pairs.len() as u32,
                )
            },
            "bind color attachments",
        )
    }

    pub(super) fn bind_color(&mut self, id: u32, format: u32, mip: u32) -> Result<()> {
        #[cfg(feature = "lab")]
        if let Some(client) = &mut self.draw.remote {
            return client.record(display::SET_COLOR, &[id, format], &[]);
        }
        check(
            unsafe { black_gpu_set_target11(self.raw, id, format, mip) },
            "bind color attachment",
        )
    }

    pub(super) fn clear_color(
        &mut self,
        id: u32,
        format: u32,
        mip: u32,
        color: [f32; 4],
    ) -> Result<()> {
        #[cfg(feature = "lab")]
        if let Some(client) = &mut self.draw.remote {
            let [r, g, b, a] = color.map(f32::to_bits);
            return client.record(display::CLEAR_COLOR, &[id, format, r, g, b, a], &[]);
        }
        check(
            unsafe { black_gpu_clear_target11(self.raw, id, format, mip, color.as_ptr()) },
            "clear color attachment",
        )
    }
}

impl Material {
    pub(in crate::win::d3d11) fn extra_view(&self, ptr: u64) -> bool {
        !self.attachments.views.is_empty() && self.attachments.views.contains_key(&ptr)
    }

    pub(in crate::win::d3d11) fn extra_bound(&self) -> bool {
        self.attachments.selected != 0
    }

    pub(in crate::win::d3d11) fn offscreen_bound(&self) -> bool {
        self.attachments.writing != 0
    }

    pub(in crate::win::d3d11) fn color_count(&self) -> usize {
        self.attachments
            .slots
            .iter()
            .rposition(|v| *v != 0)
            .map_or(1, |last| last + 1)
    }

    pub(super) fn conflicts_with_output(&self, object: u64, color: bool) -> bool {
        let a = &self.attachments;
        if color && a.writing == 0 && self.target_reads.contains_key(&object) {
            return true;
        }
        if a.writing == 0 && a.writing_depth == 0 {
            return false;
        }
        let Some(View {
            texture,
            base,
            count,
            ..
        }) = self.objects.get(&object).map(|o| o.kind)
        else {
            return false;
        };
        let overlaps = |v: &u64| {
            let view = &a.views[v];
            view.texture == texture && (base..base + count).contains(&view.mip)
        };
        texture == a.writing_depth
            || (texture == a.writing && overlaps(&a.selected))
            || a.additional.iter().take_while(|v| **v != 0).any(overlaps)
    }

    /// The native ID, then width, height, layers and samples of a depth texture.
    pub(super) fn depth_texture(&self, ptr: u64) -> Option<(u32, [u32; 4])> {
        let obj = self.objects.get(&ptr)?;
        let Texture {
            bind: 0x40 | 0x48,
            width,
            height,
            layers,
            samples,
            ..
        } = obj.kind
        else {
            return None;
        };
        Some((obj.id, [width, height, layers, samples]))
    }

    fn attachment(&self, ptr: u64) -> Option<(u32, u32, u32)> {
        let obj = self.objects.get(&ptr)?;
        let Texture {
            format,
            depth,
            bind: 0x28 | 0x48 | 0xa8,
            ..
        } = obj.kind
        else {
            return None;
        };
        Some((obj.id, format, depth))
    }
}

impl Graphics {
    pub(in crate::win::d3d11) fn set_attachment11(&mut self, view: u64) -> Result<()> {
        self.select_color11(view, false)
    }

    /// Keep renderable targets, including typed R32_UINT outputs.
    #[cold]
    pub(super) fn float_outputs11(&self, views: &[u64]) -> ([u64; 8], usize) {
        let state = &self.material.attachments;
        let mut kept = [0; 8];
        for (kept, view) in kept.iter_mut().zip(views) {
            if !(state.views.get(view))
                .is_some_and(|a| a.format != 42 && storage::integer(a.format))
            {
                *kept = *view;
            } else {
                imports::note("D3D11 draws to integer targets are lost");
            }
        }
        let used = kept.iter().rposition(|v| *v != 0).map_or(0, |i| i + 1);
        (kept, used)
    }

    fn select_colors11(&mut self, views: &[u64]) -> Result<()> {
        let state = &self.material.attachments;
        let first = views.iter().position(|v| *v != 0).unwrap_or(0);
        let size = self.output_size(views[first])?;
        let mut pairs = [[u32::MAX, 0]; 8];
        let mut textures = [0; 8];
        let mut mips = [0; 8];
        for (i, view) in views.iter().enumerate().filter(|(_, v)| **v != 0) {
            let a = state
                .views
                .get(view)
                .filter(|a| a.id != u32::MAX && !depth_view(a.format) && a.refs != u32::MAX)
                .ok_or("D3D11 multiple outputs require offscreen color views")?;
            if self.output_size(*view)? != size || textures[..i].contains(&a.texture) {
                return Err("incompatible or aliased D3D11 color outputs".into());
            }
            pairs[i] = [a.id, a.format];
            textures[i] = a.texture;
            mips[i] = a.mip;
        }
        let mut slots = [0; 8];
        slots[..views.len()].copy_from_slice(views);
        if state.slots == slots {
            return Ok(());
        }
        let mut additional = [0; 7];
        for (out, view) in additional
            .iter_mut()
            .zip(views[first + 1..].iter().filter(|v| **v != 0))
        {
            *out = *view;
        }
        for i in (0..views.len()).filter(|i| views[*i] != 0) {
            self.unbind_sampled11(sampled_levels(textures[i], pairs[i][1], 1, 1, [mips[i], 1]))?;
        }
        self.bind_colors(&pairs[..views.len()], &mips)?;
        self.draw.output.0 = u64::from_le_bytes(pairs.map(|p| p[1] as u8));
        self.draw.render_target = true;
        let state = &mut self.material.attachments;
        state.slots = slots;
        let previous = std::mem::replace(&mut state.selected, views[first]);
        let rest = std::mem::replace(&mut state.additional, additional);
        state.writing = textures[first];
        for view in views.iter().filter(|v| **v != 0) {
            state.views.get_mut(view).unwrap().refs += 1;
        }
        for old in std::iter::once(previous).chain(rest).filter(|v| *v != 0) {
            self.release_attachment11(old)?;
        }
        Ok(())
    }

    fn select_color11(&mut self, view: u64, depth_only: bool) -> Result<()> {
        let previous = self.material.attachments.selected;
        let extra = view != 0 && view != self.view;
        if previous == 0 && !extra {
            if (self.draw.output.0 == u64::MAX) != depth_only {
                let format = if depth_only { u32::MAX } else { 0 };
                self.bind_color(u32::MAX, format, 0)?;
                self.draw.output.0 = if depth_only { u64::MAX } else { 0 };
            }
            self.draw.render_target = view != 0;
            if view != 0 {
                self.bind_target11()?;
            }
            return Ok(());
        }
        if previous == view && !self.material.attachments.several() {
            return Ok(());
        }
        let (id, format, texture, mip) = if extra {
            let a = self
                .material
                .attachments
                .views
                .get(&view)
                .filter(|a| !depth_view(a.format))
                .ok_or("unknown D3D11 RTV")?;
            (a.id, a.format, a.texture, a.mip)
        } else if depth_only {
            (u32::MAX, u32::MAX, 0, 0)
        } else {
            (u32::MAX, 0, 0, 0)
        };
        if id != u32::MAX {
            self.unbind_sampled11(sampled_levels(texture, format, 1, 1, [mip, 1]))?;
        } else if view != 0 {
            self.bind_target11()?;
        }
        self.bind_color(id, format, mip)?;
        self.draw.output.0 = match format {
            u32::MAX => u64::MAX,
            _ if format == self.format => 0,
            _ => format.into(),
        };
        self.draw.render_target = view != 0;
        let state = &mut self.material.attachments;
        state.selected = if extra { view } else { 0 };
        state.slots = [state.selected, 0, 0, 0, 0, 0, 0, 0];
        state.writing = if id == u32::MAX { 0 } else { texture };
        if extra {
            let a = state.views.get_mut(&view).unwrap();
            a.refs = a
                .refs
                .checked_add(1)
                .ok_or("D3D11 attachment view reference overflow")?;
        }
        let rest = std::mem::take(&mut state.additional);
        for old in std::iter::once(previous).chain(rest).filter(|v| *v != 0) {
            self.release_attachment11(old)?;
        }
        Ok(())
    }

    fn release_attachment11(&mut self, view: u64) -> Result<u64> {
        let views = &mut self.material.attachments.views;
        let a = views
            .get_mut(&view)
            .ok_or("D3D11 unknown attachment view")?;
        a.refs -= 1;
        if a.refs != 0 {
            return Ok(a.refs.into());
        }
        let Attachment {
            texture, format, ..
        } = views.remove(&view).unwrap();
        if storage::integer(format) {
            self.material.attachments.integers -= 1;
        }
        self.forget_metadata(view);
        self.trash.push(view);
        if texture == self.target {
            self.release_target11(false)?;
        } else {
            self.release_material11(texture)?;
        }
        Ok(0)
    }

    pub(in crate::win::d3d11) fn clear_attachment11(
        &mut self,
        view: u64,
        color: [f32; 4],
    ) -> Result<()> {
        let (id, format, mip) = if view == self.view {
            (u32::MAX, 0, 0)
        } else {
            let a = self
                .material
                .attachments
                .views
                .get(&view)
                .filter(|a| !depth_view(a.format))
                .ok_or("unknown D3D11 RTV")?;
            (a.id, a.format, a.mip)
        };
        if id == u32::MAX {
            self.material.invalidate_target_reads();
        } else if storage::integer(format) {
            let texture = self.material.attachments.views[&view].texture;
            return self.clear_integer11(texture, format, mip, color);
        }
        self.clear_color(id, format, mip, color)
    }
}

impl System {
    pub(in crate::win::d3d11) fn create_attachment11(
        &mut self,
        img: &mut Image,
        desc: [u32; 11],
        initial: u64,
        out: u64,
    ) -> Result<u64> {
        if out != 0 {
            img.put64(out, 0)?;
        }
        if desc[5] != 1
            && (desc[6] != 0
                || initial != 0
                || desc[2] != 1
                || desc[3] != 1
                || desc[7] != 0
                || desc[9] != 0
                || desc[10] != 0
                || block_bytes(desc[8], desc[4]).is_none())
        {
            return Ok(dxgi::INVALID_ARG);
        }
        let [
            width @ 1..=4096,
            height @ 1..=4096,
            mips,
            layers,
            format,
            samples,
            0,
            0,
            bind,
            0,
            misc,
        ] = desc
        else {
            return Err(format!("unsupported D3D11 attachment {desc:x?}"));
        };
        let full = width.max(height).ilog2() + 1;
        let levels = if mips == 0 { full } else { mips };
        if !valid_layers(bind, width, height, layers, misc)
            || levels > full
            || levels != 1 && bind != 0x28
            || samples != 1
                && (!matches!(bind, 0x40 | 0x48)
                    || layers != 1
                    || unsafe { black_gpu_depth_samples11(self.gpu.raw, format, samples) } == 0)
        {
            return Ok(dxgi::INVALID_ARG);
        }
        let bytes = block_bytes(bind, format)
            .ok_or_else(|| format!("unsupported D3D11 attachment {desc:x?}"))?;
        if samples > 1 && width * height * samples * bytes > 256 << 20
            || (bind == 0x48 || samples > 1)
                && unsafe {
                    black_gpu_sampled_depth_supported11(self.gpu.raw, format, width, height)
                } == 0
        {
            return Ok(dxgi::INVALID_ARG);
        }
        let supported = if bind == 0x28 {
            unsafe { black_gpu_color_supported11(self.gpu.raw, format) }
        } else {
            unsafe { black_gpu_depth_supported11(self.gpu.raw, format) }
        };
        if supported == 0 {
            return Ok(dxgi::INVALID_ARG);
        }
        if initial != 0 && bind != 0x28 {
            return Err("unsupported D3D11 attachment initial data".into());
        }
        #[cfg(feature = "lab")]
        if levels != 1 && self.gpu.draw.remote.is_some() {
            return Err("D3D11 color texture with several levels on the display lab".into());
        }
        if out == 0 {
            return Ok(1);
        }
        let kind = Texture {
            samples,
            width,
            height,
            format,
            depth: 0,
            levels,
            layers,
            bind,
            misc,
            block: TexelBlock { bytes, dim: 1 },
        };
        let m = &mut self.gpu.material;
        let id = m.free_ids.last().copied().unwrap_or(m.next);
        let status = kind.create(
            self.gpu.raw,
            id,
            0,
            #[cfg(feature = "lab")]
            self.gpu.draw.remote.as_deref_mut(),
        )?;
        if matches!(status, -1 | -2) {
            if self.guest_debug {
                eprintln!(
                    "compat D3D11 attachment exhausted status={status} id={id} size={width}x{height} format={format} bind={bind:#x}"
                );
            }
            return Ok(0x8007000e);
        }
        check(
            status,
            if bind & 0x40 != 0 {
                "depth attachment"
            } else {
                "color attachment"
            },
        )?;
        let object = Object::new(kind, id, 0);
        self.gpu.fill_material11(img, &object, initial)?;
        self.gpu.material.commit_id();
        self.add_material11(img, object, out)
    }

    pub(super) fn attachment_srv11(
        &mut self,
        img: &mut Image,
        texture: u64,
        desc: u64,
        out: u64,
    ) -> Result<u64> {
        if out != 0 {
            img.put64(out, 0)?;
        }
        let m = &mut self.gpu.material;
        let Some((source, base, 0)) = m.attachment(texture) else {
            return Err("D3D11 sampled attachment".into());
        };
        let Texture {
            levels,
            layers,
            samples,
            bind,
            ..
        } = m.objects[&texture].kind
        else {
            return Ok(dxgi::INVALID_ARG);
        };
        let mut mips = [0, levels];
        let requested = if desc == 0 {
            0
        } else if samples > 1 {
            let [format, 6] = words(img, desc)? else {
                return Ok(dxgi::INVALID_ARG);
            };
            format
        } else {
            let [format, dimension, base, count] = words(img, desc)?;
            let rest = levels.saturating_sub(base);
            if !matches!((layers, dimension), (1, 4) | (6, 9))
                || !(1..=rest).contains(&count) && (rest == 0 || count != u32::MAX)
            {
                return Ok(dxgi::INVALID_ARG);
            }
            mips = [base, count.min(rest)];
            format
        };
        let Some(format) = sample_format(bind, base, requested) else {
            return Ok(dxgi::INVALID_ARG);
        };
        let depth = bind == 0x48;
        if !depth && unsafe { black_gpu_color_supported11(self.gpu.raw, format) } == 0 {
            return Ok(dxgi::INVALID_ARG);
        }
        if out == 0 {
            return Ok(1);
        }
        let id = m.free_ids.last().copied().unwrap_or(m.next);
        srv(
            self.gpu.raw,
            id,
            source,
            format,
            depth,
            mips,
            #[cfg(feature = "lab")]
            self.gpu.draw.remote.as_deref_mut(),
        )?;
        m.commit_id();
        m.retain(texture)?;
        self.add_material11(
            img,
            Object::new(
                sampled_levels(texture, format, layers, samples, mips),
                id,
                0,
            ),
            out,
        )
    }

    pub(in crate::win::d3d11) fn attachment_rtv11(
        &mut self,
        img: &mut Image,
        texture: u64,
        desc: u64,
        out: u64,
    ) -> Result<u64> {
        if out != 0 {
            img.put64(out, 0)?;
        }
        let primary = texture == self.gpu.target;
        let (id, base, depth) = if primary {
            (u32::MAX, self.gpu.format, 0)
        } else {
            self.gpu
                .material
                .attachment(texture)
                .ok_or("unsupported D3D11 render target")?
        };
        // Compute resources may carry volume RTVs alongside the UAV.
        // Raster binding still requires a framebuffer-capable native target.
        let mut mip = 0;
        let (requested, array_rtv, slices) = if depth != 0 {
            let [format, 8, 0, first, count] = (if desc == 0 {
                [0, 8, 0, 0, depth]
            } else {
                words(img, desc)?
            }) else {
                return Ok(dxgi::INVALID_ARG);
            };
            let remaining = depth.saturating_sub(first);
            let count = if count == u32::MAX { remaining } else { count };
            if count == 0 || count > remaining {
                return Ok(dxgi::INVALID_ARG);
            }
            (format, false, Some([first, count]))
        } else if desc == 0 {
            (0, false, None)
        } else {
            match words::<3>(img, desc)? {
                [format, 4, level] => {
                    mip = level;
                    (format, false, None)
                }
                // A view of the only slice is the same attachment. Preserve its
                // array dimension for GetDesc without widening other ranges.
                [format, 5, level]
                    if !primary
                        && matches!(
                            self.gpu.material.objects[&texture].kind,
                            Texture {
                                layers: 1,
                                samples: 1,
                                depth: 0,
                                ..
                            }
                        )
                        && words::<2>(img, desc + 12)? == [0, 1] =>
                {
                    mip = level;
                    (format, true, None)
                }
                _ => return Ok(dxgi::INVALID_ARG),
            }
        };
        if mip != 0
            && (primary
                || !matches!(self.gpu.material.objects[&texture].kind,
            Texture { levels, layers: 1, samples: 1, bind: 0x28 | 0xa8, .. } if mip < levels))
        {
            return Ok(dxgi::INVALID_ARG);
        }
        if primary && (requested == 0 || requested == base) {
            return self.create_target_view11(img, desc, out);
        }
        let written = self
            .gpu
            .material
            .objects
            .get(&texture)
            .is_some_and(|o| matches!(o.kind, Texture { bind, .. } if bind & 0x80 != 0));
        let format = if written {
            storage::view_format(base, requested)
        } else {
            view_format(base, requested, primary && self.gpu.chain.buffers != 0)
        };
        let Some(format) = format else {
            return Ok(dxgi::INVALID_ARG);
        };
        if storage::integer(format) && format != 42 {
            if unsafe { storage::black_gpu_load_layout11(self.gpu.raw, format) }.bytes == 0 {
                return Ok(dxgi::INVALID_ARG);
            }
        } else if !primary && unsafe { black_gpu_color_supported11(self.gpu.raw, format) } == 0 {
            return Ok(dxgi::INVALID_ARG);
        }
        if out == 0 {
            return Ok(1);
        }
        let view = Attachment {
            texture,
            id,
            format,
            refs: 1,
            face: None,
            array_rtv,
            mip,
            slices,
            read: 0,
        };
        self.new_attachment_view11(img, view, out)
    }

    fn new_attachment_view11(
        &mut self,
        img: &mut Image,
        attachment: Attachment,
        out: u64,
    ) -> Result<u64> {
        let texture = attachment.texture;
        let view = self.resource_object11(img, 1)?;
        if texture == self.gpu.target {
            self.gpu.target_refs.retain(false)?;
        } else {
            self.gpu.material.retain(texture)?;
        }
        let state = &mut self.gpu.material.attachments;
        state.integers += u32::from(storage::integer(attachment.format));
        state.views.insert(view, attachment);
        img.put64(out, view)?;
        Ok(0)
    }

    pub(in crate::win::d3d11) fn attachment_object11(
        &mut self,
        method: &str,
        cpu: &Cpu,
        img: &mut Image,
    ) -> Result<u64> {
        let [ptr, b, c] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
        let m = &mut self.gpu.material;
        let a = m
            .attachments
            .views
            .get_mut(&ptr)
            .ok_or("D3D11 attachment view")?;
        match method {
            "QueryInterface" | "AddRef" => {
                if method == "QueryInterface" {
                    if b == 0 || c == 0 {
                        return Ok(0x80004003);
                    }
                    let iid = dxgi::guid(img, b)?;
                    let class = if depth_view(a.format) {
                        DEPTH_VIEW
                    } else {
                        RENDER_TARGET_VIEW
                    };
                    if iid != class && !matches!(iid, dxgi::IUNKNOWN | DEVICE_CHILD | objects::VIEW)
                    {
                        img.put64(c, 0)?;
                        return Ok(0x80004002);
                    }
                    img.put64(c, ptr)?;
                }
                a.refs = a
                    .refs
                    .checked_add(1)
                    .ok_or("D3D11 attachment view reference overflow")?;
                if method == "AddRef" {
                    return Ok(a.refs.into());
                }
            }
            "Release" => return self.gpu.release_attachment11(ptr),
            "GetDesc" if a.face.is_some() => {
                objects::describe(img, b, &[a.format, 4, a.read, 0, a.face.unwrap(), 1])?
            }
            "GetDesc" if depth_view(a.format) => {
                let dim = if matches!(m.objects[&a.texture].kind, Texture { samples: 2.., .. }) {
                    5
                } else {
                    3
                };
                objects::describe(img, b, &[a.format, dim, a.read, 0, 0, 0])?
            }
            "GetDesc" => {
                let desc = match a.slices {
                    Some([first, count]) => [a.format, 8, 0, first, count],
                    None if a.array_rtv => [a.format, 5, a.mip, 0, 1],
                    None => [a.format, 4, a.mip, 0, 0],
                };
                objects::describe(img, b, &desc)?
            }
            "GetResource" => {
                let texture = a.texture;
                img.put64(b, texture)?;
                if texture == self.gpu.target {
                    self.gpu.target_refs.retain(false)?;
                } else {
                    m.retain(texture)?;
                }
            }
            _ => return Err("D3D11 attachment view interface".into()),
        }
        Ok(0)
    }
}
