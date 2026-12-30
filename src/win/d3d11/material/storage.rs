use super::*;

unsafe extern "C" {
    fn black_gpu_formatless11(gpu: *const c_void) -> i32;
    fn black_gpu_storage_format11(gpu: *mut c_void, format: u32) -> u32;
    pub(super) fn black_gpu_load_layout11(gpu: *mut c_void, format: u32) -> TexelBlock;
}

/// The typed formats of a typeless one, as `storage_members11` in `material.h` lists them.
fn members(base: u32) -> &'static [u32] {
    match base {
        1 => &[2, 3, 4],
        9 => &[10, 11, 12, 13, 14],
        15 => &[16, 17, 18],
        23 => &[24, 25],
        27 => &[28, 29, 30, 31, 32],
        33 => &[34, 35, 36, 37, 38],
        39 => &[41, 42, 43],
        48 => &[49, 50, 51, 52],
        53 => &[54, 56, 57, 58, 59],
        60 => &[61, 62, 63, 64],
        90 => &[87, 91],
        _ => &[],
    }
}

/// The format of the image behind a texture that shaders write.
pub(super) fn image_format(base: u32) -> u32 {
    members(base).first().copied().unwrap_or(base)
}

/// The format of a view of such a texture. Zero asks for the one of the texture.
pub(super) fn view_format(base: u32, requested: u32) -> Option<u32> {
    let format = if requested == 0 { base } else { requested };
    match members(base) {
        [] => (format == base).then_some(base),
        members => members.contains(&format).then_some(format),
    }
}

/// Bits per channel of the formats that shaders read as integers, and whether they have a sign.
fn channels(format: u32) -> Option<(&'static [u32], bool)> {
    Some(match format {
        3 | 4 => (&[32; 4], format == 4),
        12 | 14 => (&[16; 4], format == 14),
        17 | 18 => (&[32; 2], format == 18),
        25 => (&[10, 10, 10, 2], false),
        30 | 32 => (&[8; 4], format == 32),
        36 | 38 => (&[16; 2], format == 38),
        42 | 43 => (&[32], format == 43),
        50 | 52 => (&[8; 2], format == 52),
        57 | 59 => (&[16], format == 59),
        62 | 64 => (&[8], format == 64),
        _ => return None,
    })
}

pub(super) fn integer(format: u32) -> bool {
    channels(format).is_some()
}

/// The texel that a clear to this color leaves: whole numbers within the range of the channel.
fn texel(format: u32, color: [f32; 4]) -> Option<([u8; 16], usize)> {
    let (widths, signed) = channels(format)?;
    let (mut packed, mut at) = (0u128, 0);
    for (&bits, value) in widths.iter().zip(color) {
        let value = if signed {
            let high = (1i64 << (bits - 1)) - 1;
            (value as i64).clamp(-high - 1, high) as u64
        } else {
            (value as u64).min((1 << bits) - 1)
        };
        packed |= u128::from(value & ((1 << bits) - 1)) << at;
        at += bits;
    }
    Some((packed.to_le_bytes(), at as usize / 8))
}

/// Whether shaders can write a texture of this format through some view.
pub(in crate::win::d3d11) fn writable(raw: *mut c_void, format: u32) -> bool {
    unsafe { black_gpu_storage_format11(raw, image_format(format)) != 0 }
}

/// Whether a shader can leave the format of what it writes to the bound view.
pub(in crate::win::d3d11) fn formatless(raw: *mut c_void) -> bool {
    unsafe { black_gpu_formatless11(raw) != 0 }
}

/// What a format can do beyond being sampled and drawn to.
pub(in crate::win::d3d11) fn support(raw: *mut c_void, format: u32) -> u32 {
    if members(format).is_empty() && writable(raw, format) {
        // Integer textures can also be loaded and copied. Report raster support
        // separately, since it depends on color attachment capabilities.
        0x2000000
            | if integer(format) {
                0x20 | 0x100 | 0x1000 | 0x20000
            } else {
                0
            }
    } else {
        0
    }
}

impl Graphics {
    /// Pack whole-number clear values before uploading to the integer view.
    #[cold]
    pub(super) fn clear_integer11(
        &mut self,
        texture: u64,
        format: u32,
        mip: u32,
        color: [f32; 4],
    ) -> Result<()> {
        #[cfg(feature = "lab")]
        if self.draw.remote.is_some() {
            return Err("D3D11 integer target on the display lab".into());
        }
        let (texel, size) = texel(format, color).ok_or("D3D11 integer target format")?;
        let Some(&Object {
            kind: Texture { width, height, .. },
            id,
            ..
        }) = self.material.objects.get(&texture)
        else {
            return Err("missing D3D11 output texture".into());
        };
        let (width, height) = ((width >> mip).max(1), (height >> mip).max(1));
        let pixels = texel[..size].repeat((width * height) as usize);
        let source = Pixels {
            data: pixels.as_ptr(),
            size: pixels.len(),
            pitch: width * size as u32,
            slice: 0,
        };
        check(
            unsafe { black_gpu_pixels(self.raw, id, mip, 1, std::ptr::null(), &source) },
            "clear integer attachment",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_clears_saturate_each_channel() {
        let clear = |format, color| {
            let (bytes, size) = texel(format, color).unwrap();
            bytes[..size].to_vec()
        };
        assert_eq!(clear(62, [300., 0., 0., 0.]), [255]);
        assert_eq!(clear(64, [-300., 0., 0., 0.]), [0x80]);
        assert_eq!(clear(42, [7.9, 1., 1., 1.]), 7u32.to_le_bytes());
        assert_eq!(clear(42, [-1., 1., 1., 1.]), [0; 4]);
        assert_eq!(clear(43, [-2., 1., 1., 1.]), (-2i32).to_le_bytes());
        assert_eq!(clear(42, [1e20, 0., 0., 0.]), [255; 4]);
        assert_eq!(clear(36, [1., 2., 3., 4.]), [1, 0, 2, 0]);
        assert_eq!(clear(25, [1023., 0., 1., 9.]), 0xc01003ffu32.to_le_bytes());
        assert_eq!(
            clear(3, [1., 2., 3., f32::NAN]),
            [1u32, 2, 3, 0].map(u32::to_le_bytes).concat()
        );
        assert!(texel(41, [0.; 4]).is_none());
    }

    #[test]
    fn views_stay_in_the_family_of_the_texture() {
        assert_eq!(view_format(39, 42), Some(42));
        assert_eq!(view_format(39, 0), None);
        assert_eq!(view_format(39, 28), None);
        assert_eq!(view_format(42, 0), Some(42));
        assert_eq!(view_format(42, 41), None);
        assert_eq!(view_format(28, 29), None);
        for base in 1..=99 {
            for &format in members(base) {
                assert!(members(format).is_empty());
                assert_eq!(integer(format), channels(format).is_some());
            }
            assert!(!integer(image_format(base)) || members(base).is_empty());
        }
    }
}
