use super::*;

unsafe extern "C" {
    fn black_gpu_set_depth11(gpu: *mut c_void, id: u32, face: u32, read_only: u32) -> i32;
    pub(in crate::win::d3d11::material) fn black_gpu_clear_depth11(
        gpu: *mut c_void,
        id: u32,
        flags: u32,
        depth: f32,
        stencil: u32,
        face: u32,
    ) -> i32;
}

/// The flags that make depth, stencil or both read-only.
const READ_ONLY: u32 = 3;

fn valid_view(base: u32, desc: [u32; 4]) -> bool {
    let [format, 3, 0..=READ_ONLY, 0] = desc else {
        return false;
    };
    DepthFormat::of(base).is_some_and(|d| format == d.view || format == 0 && base == d.view)
}

impl Graphics {
    pub(in crate::win::d3d11::material) fn bind_depth(
        &mut self,
        id: u32,
        face: u32,
        read_only: bool,
    ) -> Result<()> {
        #[cfg(feature = "lab")]
        if let Some(client) = &mut self.draw.remote {
            let args = [id, face];
            return client.record(display::SET_DEPTH, &args[..1 + usize::from(face != 0)], &[]);
        }
        check(
            unsafe { black_gpu_set_depth11(self.raw, id, face, read_only.into()) },
            "bind depth attachment",
        )
    }

    pub(in crate::win::d3d11::material) fn clear_depth(
        &mut self,
        id: u32,
        flags: u32,
        depth: f32,
        stencil: u32,
        face: u32,
    ) -> Result<()> {
        #[cfg(feature = "lab")]
        if let Some(client) = &mut self.draw.remote {
            let args = [id, flags, depth.to_bits(), stencil, face];
            return client.record(
                display::CLEAR_DEPTH,
                &args[..4 + usize::from(face != 0)],
                &[],
            );
        }
        check(
            unsafe { black_gpu_clear_depth11(self.raw, id, flags, depth, stencil, face) },
            "clear depth attachment",
        )
    }

    fn depth_view(&self, ptr: u64) -> Result<Attachment> {
        self.material
            .attachments
            .views
            .get(&ptr)
            .copied()
            .filter(|a| depth_view(a.format))
            .ok_or_else(|| "unknown D3D11 DSV".into())
    }

    pub(super) fn output_size(&self, ptr: u64) -> Result<(u32, u32)> {
        if ptr == self.view {
            return Ok((self.width, self.height));
        }
        let view = self
            .material
            .attachments
            .views
            .get(&ptr)
            .ok_or("unknown D3D11 output view")?;
        if view.id == u32::MAX {
            return Ok((self.width, self.height));
        }
        match self.material.objects.get(&view.texture).map(|o| o.kind) {
            Some(Texture { width, height, .. }) => {
                Ok(((width >> view.mip).max(1), (height >> view.mip).max(1)))
            }
            _ => Err("missing D3D11 output texture".into()),
        }
    }
}

impl Graphics {
    pub(in crate::win::d3d11) fn get_outputs11(
        &mut self,
        img: &mut Image,
        count: u32,
        colors: u64,
        depth: u64,
    ) -> Result<()> {
        let state = &mut self.material.attachments;
        if count as usize > state.slots.len() {
            return Err("D3D11 RTV count".into());
        }
        if colors != 0 && count != 0 {
            img.writable(colors, count as usize * 8)?;
        }
        if depth != 0 {
            img.writable(depth, 8)?;
        }
        // The default view uses a separate reference count and no offscreen slot.
        let mut slots = state.slots;
        if self.draw.render_target && state.selected == 0 {
            slots[0] = self.view;
        }
        let mut write = |out: u64, view: u64| -> Result<()> {
            if view != 0 {
                if view == self.view {
                    self.target_refs.retain(true)?;
                } else {
                    let a = state
                        .views
                        .get_mut(&view)
                        .ok_or("missing D3D11 output view")?;
                    a.refs = a
                        .refs
                        .checked_add(1)
                        .ok_or("D3D11 attachment view reference overflow")?;
                }
            }
            img.put64(out, view)
        };
        if colors != 0 {
            for (i, view) in slots.into_iter().take(count as usize).enumerate() {
                write(colors + i as u64 * 8, view)?;
            }
        }
        if depth != 0 {
            write(depth, state.depth)?;
        }
        Ok(())
    }

    pub(in crate::win::d3d11) fn set_outputs11(&mut self, views: &[u64], depth: u64) -> Result<()> {
        let kept;
        let views = if self.material.attachments.integers == 0 {
            views
        } else {
            kept = self.float_outputs11(views);
            &kept.0[..kept.1]
        };
        let color = views.iter().copied().find(|v| *v != 0).unwrap_or(0);
        let state = &self.material.attachments;
        let previous = state.depth;
        if depth == previous && views.len() <= 1 && !state.several() {
            if depth == 0 {
                return self.set_attachment11(color);
            }
            if color != 0
                && self.draw.render_target
                && (color == state.selected || (color == self.view && state.selected == 0))
            {
                return Ok(());
            }
        }
        let mut sampled = 0;
        let (id, writing, face, read, output) = if depth != 0 {
            let a = self.depth_view(depth)?;
            let samples = match self.material.objects[&a.texture].kind {
                Texture { samples, .. } => samples,
                _ => 1,
            };
            if color != 0 && samples > 1 {
                return Err("D3D11 color and depth sample counts differ".into());
            }
            if color != 0 && self.output_size(color)? != self.output_size(depth)? {
                return Err("D3D11 color and depth dimensions differ".into());
            }
            if depth != previous && a.refs == u32::MAX {
                return Err("D3D11 depth view reference overflow".into());
            }
            let readable = matches!(
                self.material.objects[&a.texture].kind,
                Texture { bind: 0x48, .. }
            );
            sampled = DepthFormat::of(a.format).map_or(0, |d| d.sampled);
            (
                a.id,
                if readable && a.read & 1 == 0 {
                    a.texture
                } else {
                    0
                },
                a.face.unwrap_or(0),
                a.read,
                a.format | samples << 16,
            )
        } else {
            (u32::MAX, 0, 0, 0, 0)
        };
        if views.len() > 1 {
            self.select_colors11(views)?;
        } else {
            self.select_color11(color, color == 0 && depth != 0)?;
        }
        if previous != depth {
            if writing != 0 {
                self.unbind_sampled11(sampled_view(writing, sampled))?;
            }
            self.bind_depth(id, face, read & 1 != 0)?;
            let state = &mut self.material.attachments;
            state.depth = depth;
            state.writing_depth = writing;
            self.draw.output.1 = output;
            self.draw.depth_read = read;
            if depth != 0 {
                state.views.get_mut(&depth).unwrap().refs += 1;
            }
            if previous != 0 {
                self.release_attachment11(previous)?;
            }
        }
        Ok(())
    }

    pub(in crate::win::d3d11) fn clear_depth11(
        &mut self,
        view: u64,
        flags: u32,
        depth: f32,
        stencil: u8,
    ) -> Result<()> {
        let a = self.depth_view(view)?;
        if !(1..=3).contains(&flags) {
            return Err("unsupported D3D11 depth clear flags".into());
        }
        // Read-only planes keep their contents.
        let flags = flags & !a.read;
        if flags == 0 {
            return Ok(());
        }
        let depth = if flags & 1 == 0 || depth.is_nan() {
            0.
        } else {
            depth.clamp(0., 1.)
        };
        self.clear_depth(a.id, flags, depth, stencil.into(), a.face.unwrap_or(0))
    }
}

impl System {
    pub(in crate::win::d3d11) fn attachment_dsv11(
        &mut self,
        img: &mut Image,
        texture: u64,
        desc: u64,
        out: u64,
    ) -> Result<u64> {
        if out != 0 {
            img.put64(out, 0)?;
        }
        let Some(Object {
            kind:
                Texture {
                    bind: 0x40 | 0x48,
                    format,
                    samples,
                    layers,
                    ..
                },
            id,
            ..
        }) = self.gpu.material.objects.get(&texture)
        else {
            return Ok(dxgi::INVALID_ARG);
        };
        let Some(DepthFormat { view: typed, .. }) = DepthFormat::of(*format) else {
            return Ok(dxgi::INVALID_ARG);
        };
        let mut read = 0;
        let face = if *layers == 6 {
            if desc == 0 {
                return Ok(dxgi::INVALID_ARG);
            }
            let [view, 4, flags @ 0..=READ_ONLY, 0, face @ 0..=5, 1] = words(img, desc)? else {
                return Ok(dxgi::INVALID_ARG);
            };
            if view != *typed {
                return Ok(dxgi::INVALID_ARG);
            }
            read = flags;
            Some(face)
        } else if *samples > 1 {
            if desc == 0 {
                if format != typed {
                    return Ok(dxgi::INVALID_ARG);
                }
            } else {
                let [view, 5, flags @ 0..=READ_ONLY] = words(img, desc)? else {
                    return Ok(dxgi::INVALID_ARG);
                };
                if view != *typed {
                    return Ok(dxgi::INVALID_ARG);
                }
                read = flags;
            }
            None
        } else {
            let view = if desc == 0 {
                [0, 3, 0, 0]
            } else {
                words(img, desc)?
            };
            if !valid_view(*format, view) {
                return Ok(dxgi::INVALID_ARG);
            }
            read = view[2];
            None
        };
        #[cfg(feature = "lab")]
        if read != 0 && self.gpu.draw.remote.is_some() {
            return Ok(dxgi::INVALID_ARG);
        }
        if out == 0 {
            return Ok(1);
        }
        let view = Attachment {
            texture,
            id: *id,
            format: *typed,
            refs: 1,
            face,
            array_rtv: false,
            mip: 0,
            slices: None,
            read,
        };
        self.new_attachment_view11(img, view, out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(black_mac_vulkan)]
    #[test]
    fn depth_and_color_survive_a_large_live_attachment_set() -> Result<()> {
        let mut gpu = Graphics::default();
        assert!(dxgi::Catalog::default().device(0, &mut gpu.raw)?);
        for id in [0, 1] {
            check(
                unsafe { black_gpu_attachment11(gpu.raw, id, 4096, 4096, 28, 1, 0) },
                "color attachment",
            )?;
        }
        check(
            unsafe { black_gpu_depth11(gpu.raw, 2, 4096, 4096, 20, 0x40, 1, 1) },
            "primary depth",
        )?;
        for _ in 0..2 {
            check(
                unsafe { black_gpu_depth11(gpu.raw, 3, 64, 64, 20, 0x40, 1, 1) },
                "additional depth",
            )?;
            gpu.bind_depth(3, 0, false)?;
            gpu.bind_depth(2, 0, false)?;
            check(
                unsafe { black_gpu_material_release(gpu.raw, 3) },
                "release additional depth",
            )?;
        }
        Ok(())
    }

    #[test]
    fn typeless_depth_requires_typed_view() {
        for d in &DEPTHS {
            assert!(valid_view(d.base, [d.view, 3, 0, 0]));
            assert!(valid_view(d.view, [0, 3, 0, 0]));
            assert!(!valid_view(d.base, [0, 3, 0, 0]));
            assert!(!valid_view(d.base, [d.sampled, 3, 0, 0]));
            assert!(!valid_view(28, [d.view, 3, 0, 0]));
            assert_eq!(block_bytes(0x48, d.view), None);
            assert_eq!(block_bytes(0x40, d.base), block_bytes(0x48, d.base));
            assert_eq!(sample_format(0x48, d.base, d.sampled), Some(d.sampled));
            assert_eq!(sample_format(0x48, d.base, 0), None);
            assert_eq!(sample_format(0x48, d.base, d.view), None);
        }
        assert!(!valid_view(19, [40, 3, 0, 0]));
        assert!(!valid_view(53, [54, 3, 0, 0]));
        assert_eq!(sample_format(0x48, 53, 54), None);
        assert!(valid_view(20, [20, 3, 0, 0]));
        assert!(valid_view(20, [0, 3, 0, 0]));
        assert!(valid_view(19, [20, 3, 1, 0]));
        assert!(valid_view(20, [0, 3, 3, 0]));
        for bad in [
            [0, 3, 0, 0],
            [19, 3, 0, 0],
            [20, 4, 0, 0],
            [20, 3, 4, 0],
            [20, 3, 0, 1],
        ] {
            assert!(!valid_view(19, bad));
        }
    }

    #[test]
    fn sampled_depth_requires_typeless_resource_and_explicit_depth_plane() {
        assert_eq!(block_bytes(0x48, 19), Some(8));
        for format in [20, 21, 22, 28] {
            assert_eq!(block_bytes(0x48, format), None);
        }
        assert_eq!(sample_format(0x48, 19, 21), Some(21));
        assert_eq!(view_format(19, 21, false), None);
        assert_eq!(sample_format(0x48, 20, 21), None);
        for format in [0, 19, 20, 22, 28] {
            assert_eq!(sample_format(0x48, 19, format), None);
        }
    }

    #[test]
    fn typeless_color_requires_typed_views_and_limits_srgb_to_compatible_resources() {
        assert_eq!(view_format(27, 0, false), None);
        assert_eq!(view_format(27, 28, false), Some(28));
        assert_eq!(view_format(27, 29, false), Some(29));
        assert_eq!(view_format(28, 29, false), None);
        assert_eq!(view_format(28, 29, true), Some(29));
        assert_eq!(view_format(29, 0, false), Some(29));
        assert_eq!(view_format(29, 28, false), None);
        assert_eq!(view_format(87, 29, true), None);
    }
}
