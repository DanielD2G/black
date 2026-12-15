use super::*;

unsafe extern "C" {
    fn black_gpu_set_depth11(gpu: *mut c_void, id: u32, face: u32) -> i32;
    fn black_gpu_clear_depth11(
        gpu: *mut c_void,
        id: u32,
        flags: u32,
        depth: f32,
        stencil: u32,
        face: u32,
    ) -> i32;
}

fn valid_view(base: u32, desc: [u32; 4]) -> bool {
    matches!(
        (base, desc),
        (19 | D32_S8, [D32_S8, 3, 0, 0]) | (D32_S8, [0, 3, 0, 0])
    )
}

impl Graphics {
    pub(in crate::win::d3d11::material) fn bind_depth(&mut self, id: u32, face: u32) -> Result<()> {
        #[cfg(feature = "lab")]
        if let Some(client) = &mut self.draw.remote {
            let args = [id, face];
            return client.record(display::SET_DEPTH, &args[..1 + usize::from(face != 0)], &[]);
        }
        check(
            unsafe { black_gpu_set_depth11(self.raw, id, face) },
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
            .filter(|a| a.format == D32_S8)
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
            Some(Texture { width, height, .. }) => Ok((width, height)),
            _ => Err("missing D3D11 output texture".into()),
        }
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
        let face = if *layers == 6 {
            if desc == 0 {
                return Ok(dxgi::INVALID_ARG);
            }
            let [D32_S8, 4, 0, 0, face @ 0..=5, 1] = words(img, desc)? else {
                return Ok(dxgi::INVALID_ARG);
            };
            Some(face)
        } else if *samples > 1 {
            if desc == 0 {
                if *format != D32_S8 {
                    return Ok(dxgi::INVALID_ARG);
                }
            } else if !matches!(words(img, desc)?, [D32_S8, 5, 0]) {
                return Ok(dxgi::INVALID_ARG);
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
            None
        };
        if out == 0 {
            return Ok(1);
        }
        self.new_attachment_view11(img, texture, *id, D32_S8, face, out)
    }

    pub(in crate::win::d3d11) fn set_outputs11(&mut self, views: &[u64], depth: u64) -> Result<()> {
        let color = views.first().copied().unwrap_or(0);
        let state = &self.gpu.material.attachments;
        let previous = state.depth;
        if depth == previous && views.len() <= 1 && state.additional[0] == 0 {
            if depth == 0 {
                return self.set_attachment11(color);
            }
            if color != 0
                && self.gpu.draw.render_target
                && (color == state.selected || (color == self.gpu.view && state.selected == 0))
            {
                return Ok(());
            }
        }
        let (id, writing, face) = if depth != 0 {
            let a = self.gpu.depth_view(depth)?;
            if color != 0
                && matches!(
                    self.gpu.material.objects[&a.texture].kind,
                    Texture { samples: 2.., .. }
                )
            {
                return Err("D3D11 color and depth sample counts differ".into());
            }
            if color != 0 && self.gpu.output_size(color)? != self.gpu.output_size(depth)? {
                return Err("D3D11 color and depth dimensions differ".into());
            }
            if depth != previous && a.refs == u32::MAX {
                return Err("D3D11 depth view reference overflow".into());
            }
            let sampled = matches!(
                self.gpu.material.objects[&a.texture].kind,
                Texture { bind: 0x48, .. }
            );
            (
                a.id,
                if sampled { a.texture } else { 0 },
                a.face.unwrap_or(0),
            )
        } else {
            (u32::MAX, 0, 0)
        };
        if views.len() > 1 {
            self.select_colors11(views)?;
        } else {
            self.select_color11(color, color == 0 && depth != 0)?;
        }
        if previous != depth {
            if writing != 0 {
                self.unbind_sampled11(sampled_view(writing, 21))?;
            }
            self.gpu.bind_depth(id, face)?;
            let state = &mut self.gpu.material.attachments;
            state.depth = depth;
            state.writing_depth = writing;
            self.gpu.draw.output.1 = depth != 0;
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
        let a = self.gpu.depth_view(view)?;
        if !(1..=3).contains(&flags) {
            return Err("unsupported D3D11 depth clear flags".into());
        }
        let depth = if flags & 1 == 0 || depth.is_nan() {
            0.
        } else {
            depth.clamp(0., 1.)
        };
        self.gpu
            .clear_depth(a.id, flags, depth, stencil.into(), a.face.unwrap_or(0))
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
                unsafe { black_gpu_attachment11(gpu.raw, id, 4096, 4096, 28) },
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
            gpu.bind_depth(3, 0)?;
            gpu.bind_depth(2, 0)?;
            check(
                unsafe { black_gpu_material_release(gpu.raw, 3) },
                "release additional depth",
            )?;
        }
        Ok(())
    }

    #[test]
    fn typeless_depth_requires_typed_view() {
        assert!(valid_view(19, [20, 3, 0, 0]));
        assert!(valid_view(20, [20, 3, 0, 0]));
        assert!(valid_view(20, [0, 3, 0, 0]));
        for bad in [
            [0, 3, 0, 0],
            [19, 3, 0, 0],
            [20, 4, 0, 0],
            [20, 3, 1, 0],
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
        assert_eq!(sample_format(19, 21), Some(21));
        assert_eq!(view_format(19, 21, false), None);
        assert_eq!(sample_format(20, 21), None);
        for format in [0, 19, 20, 22, 28] {
            assert_eq!(sample_format(19, format), None);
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
