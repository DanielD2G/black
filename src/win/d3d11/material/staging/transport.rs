use super::*;

pub(super) fn stage(
    m: &mut Material,
    client: &mut lab::Client,
    img: &Image,
    key: (u64, u32),
    addr: u64,
    mip: Mip,
    r: StageCopy,
) -> Result<()> {
    let state = if let Some(existing) = m.readback.get_mut(&key) {
        existing
    } else {
        let id = m.free_ids.last().copied().unwrap_or(m.next);
        let format = if mip.depth == 0 {
            mip.format
        } else {
            storage::image_format(mip.format)
        };
        client.record(
            display::STAGE_BUFFER,
            &[id, mip.width, mip.height, mip.depth, format],
            &[],
        )?;
        m.commit_id();
        m.readback.entry(key).or_insert(Readback {
            id,
            dirty: false,
            direct: false,
        })
    };
    let preserve = if !state.dirty && (r.width, r.height) != (mip.width, mip.height) {
        let start = img.offset(addr, mip.size as usize)?;
        &img.mem[start..start + mip.size as usize]
    } else {
        &[]
    };
    client.record(
        display::STAGE_COPY,
        &[
            state.id, r.src, r.level, r.x, r.y, r.width, r.height, r.offset, r.pitch,
        ],
        preserve,
    )?;
    state.dirty = true;
    Ok(())
}

pub(super) fn copy(client: &mut lab::Client, c: TextureCopy) -> Result<()> {
    client.record(
        display::COPY,
        &[
            c.src,
            c.dst,
            c.src_layer,
            c.dst_layer,
            c.layers,
            c.src_mip,
            c.dst_mip,
            c.levels,
            c.sx,
            c.sy,
            c.dx,
            c.dy,
            c.width,
            c.height,
        ],
        &[],
    )
}

#[cfg(feature = "apk")]
pub(in crate::win::d3d11::material) mod receiver {
    use super::*;

    fn stage_layout(
        width: u32,
        height: u32,
        depth: u32,
        format: u32,
        block: TexelBlock,
    ) -> Result<Layout> {
        if !(1..=TEXTURE_SIDE).contains(&width)
            || !(1..=TEXTURE_SIDE).contains(&height)
            || !matches!(block.bytes, 1 | 2 | 4 | 8 | 16)
            || !matches!(block.dim, 1 | 4)
            || (depth != 0
                && (!matches!((format, block.bytes), (10, 8) | (28 | 29, 4) | (61, 1))
                    || block.dim != 1
                    || !valid_volume(width, height, depth, 1)))
        {
            return Err("invalid D3D11 display staging format or extent".into());
        }
        let layout = Layout {
            width,
            height,
            depth,
            levels: 1,
            format,
            block,
        };
        if layout.mip(0).size > 64 << 20 {
            return Err("oversized D3D11 display staging buffer".into());
        }
        Ok(layout)
    }

    pub(in crate::win::d3d11::material) fn buffer(
        raw: *mut c_void,
        [id, width, height, depth, format]: [u32; 5],
    ) -> Result<Kind> {
        let block = unsafe { black_gpu_sample_layout(raw, format) };
        let layout = stage_layout(width, height, depth, format, block)?;
        check(
            unsafe { black_gpu_stage_buffer(raw, id, layout.mip(0).size) },
            "display staging buffer",
        )?;
        Ok(Staging {
            layout,
            access: READ,
            locked: 0,
        })
    }

    fn stage_region(
        layout: Layout,
        dirty: bool,
        args: [u32; 9],
        preserve: usize,
    ) -> Result<StageCopy> {
        let [_, src, level, x, y, width, height, offset, pitch] = args;
        let mip = layout.mip(0);
        if pitch != mip.pitch
            || offset >= mip.size
            || !offset.is_multiple_of(mip.block)
            || (mip.depth != 0 && (offset != 0 || (width, height) != (mip.width, mip.height)))
        {
            return Err("invalid D3D11 display staging destination".into());
        }
        let dx = (offset % pitch) / mip.block * mip.dim;
        let dy = offset / pitch * mip.dim;
        if width > TEXTURE_SIDE || height > TEXTURE_SIDE {
            return Err("oversized display staging region".into());
        }
        let [dw, dh] = mip.destination(dx, dy, width, height);
        mip.region(dx, dy, dw, dh)?;
        let partial = width != mip.width || height != mip.height;
        // Recycled staging buffers must be completely overwritten before the first read.
        let expected = if !dirty && partial {
            mip.size as usize
        } else {
            0
        };
        if preserve != expected {
            return Err("invalid display staging contents".into());
        }
        Ok(StageCopy {
            src,
            level,
            x,
            y,
            width,
            height,
            offset,
            pitch,
        })
    }

    pub(in crate::win::d3d11::material) fn stage(
        raw: *mut c_void,
        layout: Layout,
        dirty: bool,
        args: [u32; 9],
        preserve: &[u8],
    ) -> Result<()> {
        let region = stage_region(layout, dirty, args, preserve.len())?;
        let src_bytes = if preserve.is_empty() {
            std::ptr::null()
        } else {
            preserve.as_ptr()
        };
        check(
            unsafe { black_gpu_stage_copy(raw, args[0], &region, src_bytes) },
            "display staging copy",
        )
    }

    pub(in crate::win::d3d11::material) fn read(
        gpu: &mut Graphics,
        id: u32,
        layout: Layout,
        wait: bool,
        out: &mut [u8],
    ) -> Result<bool> {
        if out.len() != layout.mip(0).size as usize {
            return Err("incorrect display staging size".into());
        }
        let mut pending = 0;
        let code = unsafe {
            black_gpu_stage_read(
                gpu.raw,
                id,
                out.as_mut_ptr(),
                out.len(),
                i32::from(wait),
                &mut pending,
            )
        };
        gpu.submitted = pending != 0;
        if !wait && code == 1 {
            return Ok(false);
        }
        check(code, "display staging read")?;
        Ok(true)
    }

    fn texture(kind: Kind) -> Result<(Layout, u32)> {
        match kind {
            Texture {
                width,
                height,
                depth,
                levels,
                format,
                block,
                layers,
                ..
            } if depth == 0
                || (layers == 1
                    && matches!(format, 10 | 28 | 29 | 61)
                    && valid_volume(width, height, depth, levels)) =>
            {
                Ok((
                    Layout {
                        width,
                        height,
                        depth,
                        levels,
                        format,
                        block,
                    },
                    layers,
                ))
            }
            _ => Err("invalid display copy texture".into()),
        }
    }

    pub(in crate::win::d3d11::material) fn check_source(
        src: Kind,
        initialized: &[u16],
        layout: Layout,
        [_, _, sub, x, y, w, h, _, _]: [u32; 9],
    ) -> Result<()> {
        let (a, layers) = texture(src)?;
        if sub >= a.levels * layers || family(a.format) != family(layout.format) {
            return Err("D3D11 display staging source mismatch".into());
        }
        let mip = sub % a.levels;
        let layer = sub / a.levels;
        if initialized
            .get(layer as usize)
            .is_none_or(|bits| bits & (1 << mip) == 0)
        {
            return Err("uninitialized D3D11 display staging source".into());
        }
        let sm = a.mip(mip);
        sm.region(x, y, w, h)?;
        sm.check_volume(layout.mip(0), w, h)
    }

    pub(in crate::win::d3d11::material) fn check_copy_source(
        src: Kind,
        initialized: &[u16],
        [_, dst, layer, _, layers, mip, _, levels, ..]: [u32; 14],
    ) -> Result<bool> {
        let (a, n) = texture(src)?;
        if layers == 0
            || layers > n
            || layer > n - layers
            || levels == 0
            || levels > a.levels
            || mip > a.levels - levels
            || initialized.len() != n as usize
        {
            return Err("invalid display copy source range".into());
        }
        let required = ((1u16 << levels) - 1) << mip;
        let missing = initialized[layer as usize..(layer + layers) as usize]
            .iter()
            .any(|mask| mask & required != required);
        if missing && dst == u32::MAX {
            return Err("uninitialized D3D11 display copy source".into());
        }
        Ok(missing)
    }

    pub(in crate::win::d3d11::material) fn mark_copy_source(
        initialized: &mut [u16],
        [_, _, layer, _, layers, mip, _, levels, ..]: [u32; 14],
    ) {
        let required = ((1u16 << levels) - 1) << mip;
        for mask in &mut initialized[layer as usize..(layer + layers) as usize] {
            *mask |= required;
        }
    }

    fn texture_copy(a: Kind, b: Kind, initialized: &[u16], args: [u32; 14]) -> Result<TextureCopy> {
        let [
            src,
            dst,
            src_layer,
            dst_layer,
            layers,
            src_mip,
            dst_mip,
            levels,
            sx,
            sy,
            dx,
            dy,
            width,
            height,
        ] = args;
        let (a, na) = texture(a)?;
        let (b, nb) = texture(b)?;
        let full = layers > 1 || levels > 1;
        if family(a.format) != family(b.format)
            || initialized.len() != nb as usize
            || (src == dst && (full || (src_layer == dst_layer && src_mip == dst_mip)))
            || layers == 0
            || levels == 0
            || width == 0
            || height == 0
            || layers > na.min(nb)
            || levels > a.levels.min(b.levels)
            || src_layer > na - layers
            || dst_layer > nb - layers
            || src_mip > a.levels - levels
            || dst_mip > b.levels - levels
            || (full
                && (layers != na
                    || layers != nb
                    || levels != a.levels
                    || levels != b.levels
                    || width != a.width
                    || height != a.height
                    || width != b.width
                    || height != b.height))
        {
            return Err("invalid display texture copy".into());
        }
        let sm = a.mip(src_mip);
        let dm = b.mip(dst_mip);
        sm.check_volume(dm, width, height)?;
        sm.region(sx, sy, width, height)?;
        let [dst_width, dst_height] = dm.destination(dx, dy, width, height);
        dm.region(dx, dy, dst_width, dst_height)?;
        // The uploader clears fresh textures, but the swap buffer has no texture backing.
        if dst == u32::MAX
            && (width, height) != (dm.width, dm.height)
            && initialized[dst_layer as usize] & (1 << dst_mip) == 0
        {
            return Err("partial display copy to an uninitialized texture".into());
        }
        Ok(TextureCopy {
            src,
            dst,
            src_layer,
            dst_layer,
            layers,
            src_mip,
            dst_mip,
            levels,
            sx,
            sy,
            dx,
            dy,
            width,
            height,
            dst_width,
            dst_height,
        })
    }

    pub(in crate::win::d3d11::material) fn copy(
        raw: *mut c_void,
        a: Kind,
        b: Kind,
        initialized: &mut [u16],
        args: [u32; 14],
    ) -> Result<()> {
        let c = texture_copy(a, b, initialized, args)?;
        check(
            unsafe { black_gpu_copy_texture11(raw, &c) },
            "display texture copy",
        )?;
        for mask in &mut initialized[c.dst_layer as usize..(c.dst_layer + c.layers) as usize] {
            *mask |= ((1 << c.levels) - 1) << c.dst_mip;
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        const RGBA: TexelBlock = TexelBlock { bytes: 4, dim: 1 };

        fn image(depth: u32, layers: u32) -> Kind {
            Texture {
                samples: 1,
                width: 32,
                height: 16,
                depth,
                format: 28,
                levels: 3,
                layers,
                bind: 8,
                misc: 0,
                block: RGBA,
            }
        }

        #[test]
        fn volume_staging_limits_and_single_slice_mips() {
            let max = stage_layout(2048, 2048, 4, 28, RGBA).unwrap().mip(0);
            assert_eq!(max.size, 64 << 20);
            for (w, h, d, f) in [
                (2048, 2048, 5, 28),
                (1, 1, 2049, 28),
                (2049, 1, 1, 28),
                (0, 1, 1, 28),
                (1, 1, 1, 87),
            ] {
                assert!(stage_layout(w, h, d, f, RGBA).is_err());
            }
            assert!(stage_layout(4096, 4096, 0, 2, TexelBlock { bytes: 16, dim: 1 }).is_err());
            let src = image(7, 1);
            let one = stage_layout(8, 4, 1, 28, RGBA).unwrap();
            assert_eq!(
                stage_layout(8, 4, 1, 29, RGBA).unwrap().mip(0).size,
                one.mip(0).size
            );
            let plane = stage_layout(8, 4, 0, 28, RGBA).unwrap();
            let args = [1, 0, 2, 0, 0, 8, 4, 0, 32];
            assert_eq!(one.mip(0).size, plane.mip(0).size);
            assert!(check_source(src, &[4], one, args).is_ok());
            assert!(check_source(src, &[4], plane, args).is_err());
            assert!(check_source(image(0, 1), &[4], one, args).is_err());
            assert!(check_source(image(8, 1), &[4], one, args).is_err());
        }

        #[test]
        fn staging_requires_initialized_source_and_exact_volume() {
            let src = image(7, 1);
            let dst = stage_layout(16, 8, 3, 28, RGBA).unwrap();
            let args = [1, 0, 1, 0, 0, 16, 8, 0, 64];
            assert!(check_source(src, &[2], dst, args).is_ok());
            assert!(stage_region(dst, false, args, 0).is_ok());
            assert!(check_source(src, &[1], dst, args).is_err());
            assert!(check_source(image(7, 2), &[2, 2], dst, args).is_err());
            for (index, value) in [(2, 3), (3, 1), (4, 1), (5, 15), (6, 7), (5, u32::MAX)] {
                let mut bad = args;
                bad[index] = value;
                assert!(check_source(src, &[7], dst, bad).is_err());
            }
            for (index, value) in [(5, 0), (6, 7), (7, 4), (7, 512), (8, 128)] {
                let mut bad = args;
                bad[index] = value;
                assert!(stage_region(dst, false, bad, 0).is_err());
            }
        }

        #[test]
        fn partial_staging_preserves_unwritten_bytes_only_on_first_copy() {
            let dst = stage_layout(8, 4, 0, 28, RGBA).unwrap();
            let region = [2, 1, 0, 0, 0, 4, 2, 16, 32];
            assert!(stage_region(dst, false, region, 128).is_ok());
            assert!(stage_region(dst, false, region, 127).is_err());
            assert!(stage_region(dst, false, region, 0).is_err());
            assert!(stage_region(dst, true, region, 0).is_ok());
            assert!(stage_region(dst, true, region, 128).is_err());
            let mut over = region;
            over[7] += 4;
            assert!(stage_region(dst, false, over, 128).is_err());
        }

        #[test]
        fn first_partial_copy_requires_a_destination_that_clears_the_rest() {
            let hdr = |format, bind| Texture {
                samples: 1,
                width: 32,
                height: 16,
                depth: 0,
                format,
                levels: 1,
                layers: 1,
                bind,
                misc: 0,
                block: TexelBlock { bytes: 8, dim: 1 },
            };
            let src = hdr(9, 0x28);
            let dst = hdr(10, 0x28);
            let args = [1, 2, 0, 0, 1, 0, 0, 1, 0, 0, 16, 8, 16, 8];
            assert!(texture_copy(src, dst, &[0], args).is_ok());
            assert!(texture_copy(src, hdr(10, 8), &[0], args).is_ok());
            assert!(texture_copy(src, hdr(10, 8), &[1], args).is_ok());
            assert!(texture_copy(image(0, 1), dst, &[0], args).is_err());
            assert_eq!(check_copy_source(src, &[0], args), Ok(true));
            let mut to_swap = args;
            to_swap[1] = u32::MAX;
            assert!(texture_copy(src, dst, &[0], to_swap).is_err());
            assert!(texture_copy(src, dst, &[1], to_swap).is_ok());
            assert!(check_copy_source(src, &[0], to_swap).is_err());
            assert_eq!(check_copy_source(src, &[1], to_swap), Ok(false));
            let mut outside = args;
            outside[10] += 1;
            assert!(texture_copy(src, dst, &[0], outside).is_err());
        }

        #[test]
        fn texture_copy_checks_every_layer_and_mip_before_writing() {
            let src = image(7, 1);
            let mut args = [1, 2, 0, 0, 1, 0, 0, 3, 0, 0, 0, 0, 32, 16];
            assert_eq!(check_copy_source(src, &[7], args), Ok(false));
            assert_eq!(check_copy_source(src, &[5], args), Ok(true));
            assert!(texture_copy(src, src, &[0], args).is_ok());
            assert!(texture_copy(src, image(6, 1), &[7], args).is_err());
            for (index, value) in [
                (1, 1),
                (2, 1),
                (3, 1),
                (4, u32::MAX),
                (5, 1),
                (6, 1),
                (7, 0),
                (7, 4),
                (8, 1),
                (12, 31),
            ] {
                let mut bad = args;
                bad[index] = value;
                assert!(texture_copy(src, src, &[7], bad).is_err());
            }
            args[4] = 2;
            let array = image(0, 2);
            assert_eq!(check_copy_source(array, &[7, 7], args), Ok(false));
            assert_eq!(check_copy_source(array, &[7, 3], args), Ok(true));
            assert!(check_copy_source(array, &[7], args).is_err());
            let mut bits = [2, 1];
            mark_copy_source(&mut bits, [1, 2, 1, 0, 1, 2, 0, 1, 0, 0, 0, 0, 8, 4]);
            assert_eq!(bits, [2, 5]);
            mark_copy_source(&mut bits, args);
            assert_eq!(bits, [7, 7]);
            args[2] = u32::MAX;
            assert!(check_copy_source(array, &[7, 7], args).is_err());
        }
    }
}
