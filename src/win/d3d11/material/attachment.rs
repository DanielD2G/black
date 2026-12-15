use super::*;
use crate::win::d3d11::target::RENDER_TARGET_VIEW;

mod depth;
const DEPTH_VIEW: u128 = 0xb6a9844fb925adaf48c318769fdac92a;
const D32_S8: u32 = 20;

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
    ) -> i32;
    fn black_gpu_attachment_srv11(gpu: *mut c_void, id: u32, source: u32, format: u32) -> i32;
    fn black_gpu_set_colors11(gpu: *mut c_void, pairs: *const u32, count: u32) -> i32;
    fn black_gpu_set_target11(gpu: *mut c_void, id: u32, format: u32) -> i32;
    fn black_gpu_clear_target11(gpu: *mut c_void, id: u32, format: u32, rgba: *const f32) -> i32;
}

#[derive(Clone, Copy)]
struct Attachment {
    texture: u64,
    id: u32,
    format: u32,
    refs: u32,
    face: Option<u32>,
}

#[derive(Default)]
pub(super) struct Attachments {
    views: HashMap<u64, Attachment>,
    selected: u64,
    additional: [u64; 3],
    depth: u64,
    writing: u64,
    writing_depth: u64,
}

pub(super) fn valid_layers(bind: u32, width: u32, height: u32, layers: u32, misc: u32) -> bool {
    (layers, misc) == (1, 0) || (bind, layers, misc) == (0x48, 6, 4) && width == height
}

pub(super) fn block_bytes(bind: u32, format: u32) -> Option<u32> {
    match (bind, format) {
        (0x40, 19 | D32_S8) | (0x48, 19) | (0x28, 9 | 10) => Some(8),
        (0x28, 27..=29) => Some(4),
        _ => None,
    }
}

pub(super) fn view_format(base: u32, requested: u32, swap: bool) -> Option<u32> {
    let format = if requested == 0 { base } else { requested };
    match (base, format) {
        (9 | 10, 10) | (27, 28 | 29) | (28, 28) | (29, 29) => Some(format),
        (28, 29) if swap => Some(format),
        _ => None,
    }
}

pub(super) fn sample_format(base: u32, requested: u32) -> Option<u32> {
    if base == 19 {
        (requested == 21).then_some(21)
    } else {
        view_format(base, requested, false)
    }
}

pub(super) fn sampled_view(texture: u64, format: u32) -> Kind {
    sampled_layers(texture, format, 1, 1)
}

pub(super) fn sampled_layers(texture: u64, format: u32, layers: u32, samples: u32) -> Kind {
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
        base: 0,
        count: 1,
        first_layer: 0,
        layer_count: layers,
    }
}

pub(super) fn srv(
    raw: *mut c_void,
    id: u32,
    source: u32,
    format: u32,
    #[cfg(feature = "lab")] remote: Option<&mut lab::Client>,
) -> Result<()> {
    #[cfg(feature = "lab")]
    if let Some(client) = remote {
        return display::attachment_view(client, id, source, format);
    }
    if format == 21 {
        return check(
            unsafe { black_gpu_depth_srv11(raw, id, source) },
            "depth attachment SRV",
        );
    }
    check(
        unsafe { black_gpu_attachment_srv11(raw, id, source, format) },
        "color attachment SRV",
    )
}

impl Graphics {
    pub(super) fn bind_colors(&mut self, pairs: &[[u32; 2]]) -> Result<()> {
        #[cfg(feature = "lab")]
        if let Some(client) = &mut self.draw.remote {
            return client.record(display::SET_COLOR, pairs.as_flattened(), &[]);
        }
        check(
            unsafe {
                black_gpu_set_colors11(self.raw, pairs.as_flattened().as_ptr(), pairs.len() as u32)
            },
            "bind color attachments",
        )
    }

    pub(super) fn bind_color(&mut self, id: u32, format: u32) -> Result<()> {
        #[cfg(feature = "lab")]
        if let Some(client) = &mut self.draw.remote {
            return client.record(display::SET_COLOR, &[id, format], &[]);
        }
        check(
            unsafe { black_gpu_set_target11(self.raw, id, format) },
            "bind color attachment",
        )
    }

    pub(super) fn clear_color(&mut self, id: u32, format: u32, color: [f32; 4]) -> Result<()> {
        #[cfg(feature = "lab")]
        if let Some(client) = &mut self.draw.remote {
            let [r, g, b, a] = color.map(f32::to_bits);
            return client.record(display::CLEAR_COLOR, &[id, format, r, g, b, a], &[]);
        }
        check(
            unsafe { black_gpu_clear_target11(self.raw, id, format, color.as_ptr()) },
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
        1 + self
            .attachments
            .additional
            .iter()
            .take_while(|v| **v != 0)
            .count()
    }

    pub(super) fn conflicts_with_output(&self, object: u64, color: bool) -> bool {
        let a = &self.attachments;
        if color && a.writing == 0 && self.target_reads.contains_key(&object) {
            return true;
        }
        (a.writing != 0 || a.writing_depth != 0)
            && matches!(self.objects.get(&object).map(|o| o.kind),
                Some(View { texture, .. }) if texture == a.writing || texture == a.writing_depth
                    || a.additional.iter().take_while(|v| **v != 0).any(|v| a.views[v].texture == texture))
    }

    fn attachment(&self, ptr: u64) -> Option<(u32, u32)> {
        let obj = self.objects.get(&ptr)?;
        let Texture {
            format,
            bind: 0x28 | 0x48,
            ..
        } = obj.kind
        else {
            return None;
        };
        Some((obj.id, format))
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
            1,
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
        if !valid_layers(bind, width, height, layers, misc)
            || samples != 1
                && (!matches!(bind, 0x40 | 0x48)
                    || layers != 1
                    || unsafe { black_gpu_depth_samples11(self.gpu.raw, samples) } == 0)
        {
            return Ok(dxgi::INVALID_ARG);
        }
        let bytes = block_bytes(bind, format)
            .ok_or_else(|| format!("unsupported D3D11 attachment {desc:x?}"))?;
        if samples > 1 && width * height * samples * bytes > 256 << 20
            || (bind == 0x48 || samples > 1)
                && unsafe { black_gpu_sampled_depth_supported11(self.gpu.raw, width, height) } == 0
        {
            return Ok(dxgi::INVALID_ARG);
        }
        if matches!(format, 9 | 10)
            && unsafe { black_gpu_color_supported11(self.gpu.raw, format) } == 0
        {
            return Ok(dxgi::INVALID_ARG);
        }
        if initial != 0 {
            return Err("unsupported D3D11 attachment initial data".into());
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
            levels: 1,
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
        m.commit_id();
        self.add_material11(img, Object::new(kind, id, 0), out)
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
        let (source, base) = m.attachment(texture).ok_or("D3D11 sampled attachment")?;
        let Texture {
            layers, samples, ..
        } = m.objects[&texture].kind
        else {
            return Ok(dxgi::INVALID_ARG);
        };
        let requested = if desc == 0 {
            0
        } else if samples > 1 {
            let [format, 6] = words(img, desc)? else {
                return Ok(dxgi::INVALID_ARG);
            };
            format
        } else {
            let [format, dimension, 0, 1 | u32::MAX] = words(img, desc)? else {
                return Ok(dxgi::INVALID_ARG);
            };
            if !matches!((layers, dimension), (1, 4) | (6, 9)) {
                return Ok(dxgi::INVALID_ARG);
            }
            format
        };
        let Some(format) = sample_format(base, requested) else {
            return Ok(dxgi::INVALID_ARG);
        };
        if out == 0 {
            return Ok(1);
        }
        let id = m.free_ids.last().copied().unwrap_or(m.next);
        srv(
            self.gpu.raw,
            id,
            source,
            format,
            #[cfg(feature = "lab")]
            self.gpu.draw.remote.as_deref_mut(),
        )?;
        m.commit_id();
        m.retain(texture)?;
        self.add_material11(
            img,
            Object::new(sampled_layers(texture, format, layers, samples), id, 0),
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
        let (id, base) = if primary {
            (u32::MAX, self.gpu.format)
        } else {
            self.gpu
                .material
                .attachment(texture)
                .ok_or("unsupported D3D11 render target")?
        };
        let requested = if desc == 0 {
            0
        } else {
            let [format, 4, 0] = words(img, desc)? else {
                return Ok(dxgi::INVALID_ARG);
            };
            format
        };
        if primary && (requested == 0 || requested == base) {
            return self.create_target_view11(img, desc, out);
        }
        let Some(format) = view_format(base, requested, primary && self.gpu.chain.buffers != 0)
        else {
            return Ok(dxgi::INVALID_ARG);
        };
        if out == 0 {
            return Ok(1);
        }
        self.new_attachment_view11(img, texture, id, format, None, out)
    }

    fn new_attachment_view11(
        &mut self,
        img: &mut Image,
        texture: u64,
        id: u32,
        format: u32,
        face: Option<u32>,
        out: u64,
    ) -> Result<u64> {
        let view = self.resource_object11(img, 1)?;
        if texture == self.gpu.target {
            self.gpu.target_refs.retain(false)?;
        } else {
            self.gpu.material.retain(texture)?;
        }
        self.gpu.material.attachments.views.insert(
            view,
            Attachment {
                texture,
                id,
                format,
                refs: 1,
                face,
            },
        );
        img.put64(out, view)?;
        Ok(0)
    }

    fn release_attachment11(&mut self, view: u64) -> Result<u64> {
        let views = &mut self.gpu.material.attachments.views;
        let a = views
            .get_mut(&view)
            .ok_or("D3D11 unknown attachment view")?;
        a.refs -= 1;
        if a.refs != 0 {
            return Ok(a.refs.into());
        }
        let texture = views.remove(&view).unwrap().texture;
        if !self.gpu.metadata.is_empty() {
            self.gpu.metadata.retain(|&(ptr, _), _| ptr != view);
        }
        self.free(view);
        if texture == self.gpu.target {
            self.release_target11(false)?;
        } else {
            self.release_material11(texture)?;
        }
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
                    let class = if a.format == D32_S8 {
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
            "Release" => return self.release_attachment11(ptr),
            "GetDesc" if a.face.is_some() => {
                objects::describe(img, b, &[D32_S8, 4, 0, 0, a.face.unwrap(), 1])?
            }
            "GetDesc" if a.format == D32_S8 => {
                let dim = if matches!(m.objects[&a.texture].kind, Texture { samples: 2.., .. }) {
                    5
                } else {
                    3
                };
                objects::describe(img, b, &[D32_S8, dim, 0, 0, 0, 0])?
            }
            "GetDesc" => objects::describe(img, b, &[a.format, 4, 0, 0, 0])?,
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

    pub(in crate::win::d3d11) fn set_attachment11(&mut self, view: u64) -> Result<()> {
        self.select_color11(view, false)
    }

    fn select_colors11(&mut self, views: &[u64]) -> Result<()> {
        let state = &self.gpu.material.attachments;
        let size = self.gpu.output_size(views[0])?;
        let mut pairs = [[0; 2]; 4];
        let mut textures = [0; 4];
        for (i, view) in views.iter().enumerate() {
            let a = state
                .views
                .get(view)
                .filter(|a| a.id != u32::MAX && a.format != D32_S8 && a.refs != u32::MAX)
                .ok_or("D3D11 multiple outputs require offscreen color views")?;
            if self.gpu.output_size(*view)? != size || textures[..i].contains(&a.texture) {
                return Err("incompatible or aliased D3D11 color outputs".into());
            }
            pairs[i] = [a.id, a.format];
            textures[i] = a.texture;
        }
        let mut additional = [0; 3];
        additional[..views.len() - 1].copy_from_slice(&views[1..]);
        if state.selected == views[0] && state.additional == additional {
            return Ok(());
        }
        for i in 0..views.len() {
            self.unbind_sampled11(sampled_view(textures[i], pairs[i][1]))?;
        }
        self.gpu.bind_colors(&pairs[..views.len()])?;
        self.gpu.draw.output.0 = u32::from_le_bytes(pairs.map(|p| p[1] as u8));
        self.gpu.draw.render_target = true;
        let state = &mut self.gpu.material.attachments;
        let previous = std::mem::replace(&mut state.selected, views[0]);
        let rest = std::mem::replace(&mut state.additional, additional);
        state.writing = textures[0];
        for view in views {
            state.views.get_mut(view).unwrap().refs += 1;
        }
        for old in std::iter::once(previous).chain(rest).filter(|v| *v != 0) {
            self.release_attachment11(old)?;
        }
        Ok(())
    }

    fn select_color11(&mut self, view: u64, depth_only: bool) -> Result<()> {
        let previous = self.gpu.material.attachments.selected;
        let extra = view != 0 && view != self.gpu.view;
        if previous == 0 && !extra {
            if (self.gpu.draw.output.0 == u32::MAX) != depth_only {
                let format = if depth_only { u32::MAX } else { 0 };
                self.gpu.bind_color(u32::MAX, format)?;
                self.gpu.draw.output.0 = format;
            }
            self.gpu.draw.render_target = view != 0;
            if view != 0 {
                self.bind_target11()?;
            }
            return Ok(());
        }
        if previous == view && self.gpu.material.attachments.additional[0] == 0 {
            return Ok(());
        }
        let (id, format, texture) = if extra {
            let a = self
                .gpu
                .material
                .attachments
                .views
                .get(&view)
                .filter(|a| a.format != D32_S8)
                .ok_or("unknown D3D11 RTV")?;
            (a.id, a.format, a.texture)
        } else if depth_only {
            (u32::MAX, u32::MAX, 0)
        } else {
            (u32::MAX, 0, 0)
        };
        if id != u32::MAX {
            self.unbind_sampled11(sampled_view(texture, format))?;
        } else if view != 0 {
            self.bind_target11()?;
        }
        self.gpu.bind_color(id, format)?;
        self.gpu.draw.output.0 = if format == self.gpu.format { 0 } else { format };
        self.gpu.draw.render_target = view != 0;
        let state = &mut self.gpu.material.attachments;
        state.selected = if extra { view } else { 0 };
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

    pub(in crate::win::d3d11) fn clear_attachment11(
        &mut self,
        view: u64,
        color: [f32; 4],
    ) -> Result<()> {
        let (id, format) = if view == self.gpu.view {
            (u32::MAX, 0)
        } else {
            let a = self
                .gpu
                .material
                .attachments
                .views
                .get(&view)
                .filter(|a| a.format != D32_S8)
                .ok_or("unknown D3D11 RTV")?;
            (a.id, a.format)
        };
        if id == u32::MAX {
            self.gpu.material.invalidate_target_reads();
        }
        self.gpu.clear_color(id, format, color)
    }
}
