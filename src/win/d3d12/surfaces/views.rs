use super::*;

// Use the SRV dimension numbering for all views. DSV dimensions start one lower.
const SAMPLE: u32 = 4;
const STORAGE: u32 = 8;
const COLOR: u32 = 16;
const DEPTH: u32 = 32;

unsafe extern "C" {
    fn black_image_view12(gpu: *mut c_void, image: *mut c_void, desc: *const u32) -> i32;
}

fn remaining(first: u32, count: u32, limit: u32) -> Option<u32> {
    let left = limit.checked_sub(first)?;
    let count = if count == u32::MAX { left } else { count };
    (count != 0 && count <= left).then_some(count)
}

impl Surface {
    /// ResourceMinLODClamp is absolute. Views with no effective clamp can
    /// share the ordinary native view and shader.
    pub(in crate::win::d3d12) fn min_lod(view: &[u32; 10]) -> u32 {
        let word = match view[1] {
            2 | 8 | 9 => 6,
            3 | 10 => 8,
            4 => 7,
            5 => 9,
            _ => return 0,
        };
        if view[word] == 0 {
            return 0;
        }
        let value = f32::from_bits(view[word]);
        // The D3D LOD calculation has eight fractional bits. In particular,
        // a clamp half a step past the last level makes the view empty.
        let min = (value * 256.0).round() / 256.0;
        if min > view[4] as f32 {
            min.to_bits()
        } else {
            0
        }
    }

    fn default_dimension(&self) -> u32 {
        let array = u32::from(self.layers.max(self.image_layers()) > 1);
        match self.desc[0] {
            2 => 2 + array,
            4 => 8,
            _ if self.desc[9] > 1 => 6 + array,
            _ => 4 + array,
        }
    }

    fn dimension_ok(&self, dim: u32) -> bool {
        let base = self.default_dimension();
        dim == base
            || base < 8 && base.is_multiple_of(2) && dim == base + 1
            // A plain view of an array reads its first slice.
            || base < 8 && !base.is_multiple_of(2) && dim == base - 1
            || base == 5 && matches!(dim, 9 | 10) && self.desc[4] == self.desc[6]
    }

    fn create_view(&self, gpu: *mut c_void, mut desc: [u32; 7]) -> Result<()> {
        if self.raw.is_null() {
            // Remote lab textures materialize on first local use.
            return Ok(());
        }
        if self.layers > 1 {
            // Split attachments are individual images with one local layer.
            desc[1] = 4;
            desc[4] = 0;
            desc[5] = 1;
        }
        vk(
            unsafe { black_image_view12(gpu, self.raw, desc.as_ptr()) },
            "D3D12 image view",
        )
    }

    pub(in crate::win::d3d12) fn dsv(
        &self,
        gpu: *mut c_void,
        img: &mut Image,
        desc: u64,
        ptr: u64,
    ) -> Result<()> {
        let layers = self.layers.max(self.image_layers());
        let view = if desc == 0 {
            [self.desc[8], self.default_dimension() - 1, 0, 0, 0, layers]
        } else {
            words::<6>(img, desc)?
        };
        let [format, dimension, flags, a, b, c] = view;
        let format = if format == 0 { self.desc[8] } else { format };
        if self.desc[12] & ALLOW_DEPTH == 0 || depth_format(self.desc[8]) != Some(format) {
            return Err("D3D12 surface lacks depth support".into());
        }
        let (mip, first, count) = match dimension {
            2 | 4 => (a, b, c),
            5 => (0, 0, 1),
            6 if desc == 0 => (0, 0, layers),
            6 => (0, a, b),
            _ => (a, 0, 1),
        };
        if !(1..=6).contains(&dimension)
            || !self.dimension_ok(dimension + 1)
            || mip >= self.desc[7] >> 16
            || flags > if matches!(format, 20 | 45) { 3 } else { 1 }
        {
            return Err(format!("unsupported D3D12 depth view {:x?}", &view[..4]));
        }
        let count = remaining(first, count, layers).ok_or("invalid D3D12 depth slice range")?;
        self.create_view(gpu, [format, dimension + 1, mip, 1, first, count, DEPTH])?;
        img.put64(ptr, self.key.handle)?;
        img.put64(ptr + 8, self.key.serial)?;
        swap::write(img, ptr + 16, &[format, flags | mip << 8, first, count])
    }

    pub(in crate::win::d3d12) fn rtv(
        &self,
        gpu: *mut c_void,
        img: &mut Image,
        desc: u64,
        ptr: u64,
    ) -> Result<()> {
        let dim = self.default_dimension();
        let view = if desc != 0 {
            words::<6>(img, desc)?
        } else if dim == 7 {
            [0, dim, 0, self.image_layers(), 0, 0]
        } else {
            [0, dim, 0, 0, self.desc[7] & 65535, 0]
        };
        let [format, dim, a, b, c, d] = view;
        let format = if format == 0 { self.desc[8] } else { format };
        let (mip, first, count, plane) = match dim {
            3 | 8 => (a, b, c, 0),
            4 => (a, 0, 1, b),
            5 => (a, b, c, d),
            6 => (0, 0, 1, 0),
            7 => (0, a, b, 0),
            _ => (a, 0, 1, 0),
        };
        if dim > 8
            || !self.dimension_ok(dim)
            || self.desc[12] & ALLOW_RTV == 0
            || !color_view(self.desc[8], format)
            || mip >= self.desc[7] >> 16
            || plane != 0
        {
            return Err(format!("unsupported D3D12 surface RTV {view:x?}"));
        }
        let limit = if dim == 8 {
            ((self.desc[7] & 65535) >> mip).max(1)
        } else {
            self.image_layers()
        };
        let count = remaining(first, count, limit).ok_or("invalid D3D12 RTV range")?;
        // The array view of a lone layer is the view that every draw looks for.
        let dim = match dim {
            3 | 5 | 7 if self.image_layers() == 1 => dim - 1,
            _ => dim,
        };
        self.create_view(gpu, [format, dim, mip, 1, first, count, COLOR])?;
        img.put64(ptr, self.key.handle)?;
        img.put64(ptr + 8, self.key.serial)?;
        swap::write(img, ptr + 16, &[format, first, count, mip])
    }

    pub(in crate::win::d3d12) fn dxil_view(
        &self,
        serial: u64,
        format: u32,
        uav: bool,
        pixel: bool,
        resident: bool,
    ) -> Result<*mut c_void> {
        if self.key.serial != serial {
            return Err("expired D3D12 DXIL texture".into());
        }
        if self.raw.is_null() {
            return Err(memory::UNBACKED.into());
        }
        let plane = u32::from(
            matches!(format, 22 | 47)
                || matches!(self.desc[8], 103..=105 | 130) && matches!(format, 49 | 35),
        );
        if !self.shader_format(format, plane) && !(uav && self.words(format)) {
            return Err("incompatible D3D12 DXIL texture view".into());
        }
        #[cfg(feature = "lab")]
        self.require_local()?;
        if uav {
            if self.desc[12] & ALLOW_UAV == 0
                || self.desc[9] != 1
                || matches!(format, 29 | 91 | 93)
                || !resident && !self.access(UAV)
            {
                return Err(self.denied("UAV", UAV, format));
            }
            return self.draw_target();
        }
        if self.desc[12] & DENY_SRV != 0
            || !resident && !self.access(if pixel { 0x80 } else { 0x40 })
        {
            return Err(self.denied("SRV", if pixel { 0x80 } else { 0x40 }, format));
        }
        Ok(self.raw)
    }

    fn denied(&self, kind: &str, required: u32, format: u32) -> String {
        format!(
            "invalid D3D12 DXIL texture {kind} access: serial={:x} required={required:#x} state={:#x} promoted={:?} view={format} desc={:?}",
            self.key.serial,
            self.state,
            self.promoted.get(),
            &self.desc[..]
        )
    }

    /// A shader can write whole words to a typeless color of 32 bits. Render targets
    /// of a single level stay without it, see `words12`.
    fn words(&self, format: u32) -> bool {
        self.desc[12] & ALLOW_UAV != 0
            && (self.desc[12] & ALLOW_RTV == 0 || self.desc[7] >> 16 > 1)
            && matches!(self.desc[8], 23 | 27 | 33 | 90 | 92)
            && matches!(format, 41..=43)
    }

    fn shader_format(&self, format: u32, plane: u32) -> bool {
        let flags = self.desc[12];
        match self.desc[8] {
            103 | 130 => matches!((format, plane), (61, 0) | (49, 1)),
            104 | 105 => matches!((format, plane), (56, 0) | (35, 1)),
            // A shader reads the planes of a typed depth texture like those of a typeless one.
            19 | 20 | 44 | 45 => matches!(
                (self.desc[8], format, plane),
                (19 | 20, 21, 0) | (19 | 20, 22, 1) | (44 | 45, 46, 0) | (44 | 45, 47, 1)
            ),
            resource if flags & ALLOW_DEPTH != 0 => {
                matches!(
                    (resource, format, plane),
                    (39 | 40, 41, 0) | (53 | 55, 56, 0)
                )
            }
            // D3D12 also lets a shader read a typed UNORM color as sRGB, or the reverse.
            resource => {
                plane == 0
                    && (color_view(resource, format)
                        || matches!(
                            (resource, format),
                            (28 | 29, 28 | 29)
                                | (87 | 91, 87 | 91)
                                | (71 | 72, 71 | 72)
                                | (74 | 75, 74 | 75)
                                | (77 | 78, 77 | 78)
                                | (98 | 99, 98 | 99)
                        ))
            }
        }
    }

    pub(in crate::win::d3d12) fn shader_range(&self, v: &[u32; 10], uav: bool) -> Option<[u32; 7]> {
        let [format, dim, mapping, _, a, b, c, d, e, _] = *v;
        let flags = self.desc[12];
        let layers = self.layers.max(self.image_layers());
        if !self.dimension_ok(dim) {
            return None;
        }
        let (mip, levels, first, count, plane) = if uav {
            if flags & ALLOW_UAV == 0 || matches!(format, 29 | 91 | 93) {
                return None;
            }
            match dim {
                2 => (mapping, 1, 0, 1, 0),
                3 => (mapping, 1, v[3], a, 0),
                4 => (mapping, 1, 0, 1, v[3]),
                5 => (mapping, 1, v[3], a, b),
                8 if mapping < self.desc[7] >> 16 => {
                    let depth = ((self.desc[7] & 65535) >> mapping).max(1);
                    let count = remaining(v[3], a, depth)?;
                    return self
                        .shader_format(format, 0)
                        .then_some([format, dim, mapping, 1, v[3], count, STORAGE]);
                }
                _ => return None,
            }
        } else {
            if flags & DENY_SRV != 0
                || mapping >> 12 != 1
                || (0..4).any(|i| ((mapping >> (3 * i)) & 7) > 5)
            {
                return None;
            }
            // 1D and multisampled descriptors have no PlaneSlice field.
            let aspect = u32::from(matches!(format, 22 | 47));
            match dim {
                2 => (a, b, 0, 1, aspect),
                3 => (a, b, c, d, aspect),
                4 => (a, b, 0, 1, c),
                5 => (a, b, c, d, e),
                6 => (0, 1, 0, 1, aspect),
                7 => (0, 1, a, b, aspect),
                8 => (a, b, 0, 1, 0),
                9 => (a, b, 0, 6, 0),
                10 if c.is_multiple_of(6) => (a, b, c, remaining(c / 6, d, layers / 6)? * 6, 0),
                _ => return None,
            }
        };
        let valid = self.shader_format(format, plane) || uav && plane == 0 && self.words(format);
        valid.then_some([
            format,
            dim,
            mip,
            remaining(mip, levels, self.desc[7] >> 16)?,
            first,
            remaining(first, count, layers)?,
            if uav { STORAGE } else { SAMPLE },
        ])
    }

    pub(in crate::win::d3d12) fn shader_descriptor(
        &self,
        raw: *mut c_void,
        img: &dyn Guest,
        desc: u64,
        uav: bool,
        encoded: &mut [u8],
    ) -> Result<()> {
        let dim = self.default_dimension();
        let levels = self.desc[7] >> 16;
        let slices = self.layers.max(self.desc[7] & 65535);
        let mut view = if desc != 0 {
            words::<10>(img, desc)?
        } else if uav {
            [
                0,
                dim,
                0,
                0,
                if matches!(dim, 3 | 5 | 8) { slices } else { 0 },
                0,
                0,
                0,
                0,
                0,
            ]
        } else if self.desc[9] > 1 {
            [0, dim, 5768, 0, 0, slices, 0, 0, 0, 0]
        } else {
            [
                0,
                dim,
                5768,
                0,
                0,
                levels,
                0,
                if matches!(dim, 3 | 5) { slices } else { 0 },
                0,
                0,
            ]
        };
        if view[0] == 0 {
            view[0] = self.desc[8];
        }
        let Some(range) = self.shader_range(&view, uav) else {
            if dim == 8 && !accepts(self.desc[8], view[0]) {
                return Err(format!(
                    "incompatible D3D12 surface format {} and view {}",
                    self.desc[8], view[0]
                ));
            }
            return Err(format!(
                "unsupported D3D12 surface descriptor {view:x?} uav={uav} resource={:x?} layers={}",
                self.desc, self.layers
            ));
        };
        self.create_view(raw, range)?;
        // Keep the normalized layer count for the Vulkan descriptor writer.
        match (uav, view[1]) {
            (true, 3 | 5 | 8) => view[4] = range[5],
            (false, 3 | 5) => view[7] = range[5],
            (false, 7) => view[5] = range[5],
            (false, 10) => view[7] = range[5] / 6,
            _ => {}
        }
        // Black's own shaders read whole images. They only take a view with this mark.
        if !uav
            && view[4] == 0
            && view[5] == levels
            && matches!(view[1], 2 | 4 | 8)
            && Self::min_lod(&view) == 0
        {
            view[5] = u32::MAX;
        }
        encoded[0] = if uav { 2 } else { 1 };
        encoded[8..16].copy_from_slice(&self.key.handle.to_le_bytes());
        for (out, word) in encoded[16..56].as_chunks_mut::<4>().0.iter_mut().zip(view) {
            out.copy_from_slice(&word.to_le_bytes());
        }
        encoded[56..64].copy_from_slice(&self.key.serial.to_le_bytes());
        Ok(())
    }
}

#[test]
fn typed_unorm_colors_can_be_read_as_srgb() {
    let mut image = test_texture(0, 0);
    image.desc[7] = 0x10001;
    image.desc[9] = 1;
    for (resource, view, valid) in [
        (28, 29, true),
        (87, 91, true),
        (28, 91, false),
        (29, 28, true),
        (28, 42, false),
        (28, 30, false),
    ] {
        image.desc[8] = resource;
        let view = [view, 4, 5768, 0, 0, 1, 0, 0, 0, 0];
        assert_eq!(image.shader_range(&view, false).is_some(), valid);
        assert!(image.shader_range(&view, true).is_none());
    }
}

#[test]
fn typeless_colors_can_be_written_as_words() {
    let mut image = test_texture(ALLOW_UAV, UAV);
    image.desc[7] = 0x10001;
    image.desc[9] = 1;
    for (resource, flags, format, valid) in [
        (27, ALLOW_UAV, 42, true),
        (33, ALLOW_UAV, 41, true),
        (27, ALLOW_UAV | ALLOW_RTV, 42, false),
        (28, ALLOW_UAV, 42, false),
        (9, ALLOW_UAV, 42, false),
        (27, ALLOW_UAV, 34, false),
    ] {
        image.desc[8] = resource;
        image.desc[12] = flags;
        let uav = [format, 4, 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(image.shader_range(&uav, true).is_some(), valid);
        let srv = [format, 4, 5768, 0, 0, 1, 0, 0, 0, 0];
        assert!(image.shader_range(&srv, false).is_none());
    }
}

#[test]
fn depth_stencil_planes_and_multisample_slices_are_checked() {
    let mut image = test_texture(ALLOW_DEPTH, DEPTH_READ);
    image.desc[7] = 0x10004;
    for (resource, depth, stencil) in [(19, 21, 22), (20, 21, 22), (44, 46, 47), (45, 46, 47)] {
        image.desc[8] = resource;
        image.desc[9] = 1;
        let mut view = [stencil, 5, 5768, 0, 0, 1, 2, u32::MAX, 1, 0];
        assert_eq!(
            image.shader_range(&view, false),
            Some([stencil, 5, 0, 1, 2, 2, SAMPLE])
        );
        view[8] = 0;
        assert!(image.shader_range(&view, false).is_none());
        view[0] = depth;
        assert!(image.shader_range(&view, false).is_some());
        image.desc[9] = 4;
        assert!(image.shader_range(&view, false).is_none());
        view = [stencil, 7, 5768, 0, 1, u32::MAX, 0, 0, 0, 0];
        assert_eq!(
            image.shader_range(&view, false),
            Some([stencil, 7, 0, 1, 1, 3, SAMPLE])
        );
        view[4] = 4;
        assert!(image.shader_range(&view, false).is_none());
    }
}

#[test]
fn one_dimensional_views_bound_the_mip_and_layer_independently() {
    let mut image = test_texture(ALLOW_UAV, UAV);
    image.desc = [2, 0, 0, 0, 32, 0, 1, 0x60004, 53, 1, 0, 0, ALLOW_UAV];
    let view = [57, 3, 5, 1, u32::MAX, 0, 0, 0, 0, 0];
    assert_eq!(
        image.shader_range(&view, true),
        Some([57, 3, 5, 1, 1, 3, STORAGE])
    );
    for (slot, value) in [(0, 55), (1, 5), (2, 6), (3, 4), (4, 4)] {
        let mut bad = view;
        bad[slot] = value;
        assert!(image.shader_range(&bad, true).is_none());
    }
    // A view without an array reads the first slice, whatever its component mapping.
    assert_eq!(
        image.shader_range(&[57, 2, 5, 0, 0, 0, 0, 0, 0, 0], true),
        Some([57, 2, 5, 1, 0, 1, STORAGE])
    );
    assert_eq!(
        image.shader_range(&[56, 2, 0x1000, 0, 1, 2, 0, 0, 0, 0], false),
        Some([56, 2, 1, 2, 0, 1, SAMPLE])
    );
    let srv = [56, 3, 5768, 0, 2, u32::MAX, 0, 4, 0, 0];
    assert_eq!(
        image.shader_range(&srv, false),
        Some([56, 3, 2, 4, 0, 4, SAMPLE])
    );
    image.desc[12] = DENY_SRV;
    assert!(image.shader_range(&srv, false).is_none());
    assert!(image.shader_range(&view, true).is_none());
}

#[test]
fn view_minimum_lod_uses_the_dimension_and_resource_mip_numbers() {
    for (dim, word) in [(2, 6), (3, 8), (4, 7), (5, 9), (8, 6), (9, 6), (10, 8)] {
        let mut view = [0, dim, 5768, 0, 1, 4, 0, 0, 0, 0];
        view[word] = 1.5f32.to_bits();
        assert_eq!(Surface::min_lod(&view), 1.5f32.to_bits());
        view[4] = 2;
        assert_eq!(Surface::min_lod(&view), 0);
        view[word] = (2.0f32 + 1.0 / 1024.0).to_bits();
        assert_eq!(Surface::min_lod(&view), 0);
        view[word] = (2.0f32 + 1.0 / 512.0).to_bits();
        assert_eq!(Surface::min_lod(&view), (2.0f32 + 1.0 / 256.0).to_bits());
    }
}
