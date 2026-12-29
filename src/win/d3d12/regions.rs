use super::*;

#[derive(Clone, Copy)]
pub(super) struct Footprint {
    pub(super) offset: u64,
    pub(super) pitch: u32,
    pub(super) format: u32,
    pub(super) size: [u32; 3],
    pub(super) rows: u32,
    pub(super) len: u64,
}

impl Footprint {
    pub(super) fn parse([lo, hi, format, w, h, d, pitch]: [u32; 7]) -> CallResult<Self> {
        let offset = u64::from(lo) | u64::from(hi) << 32;
        if !pitch.is_multiple_of(256) || !offset.is_multiple_of(512) || pitch > i32::MAX as u32 {
            return Err("invalid D3D12 placed footprint alignment".into());
        }
        if matches!(format, 19..=22 | 44..=47 | 66 | 68 | 69 | 100..=115 | 130 | 191) {
            return Err(CallError::Failure(
                "unsupported D3D12 packed or planar footprint".into(),
            ));
        }
        let len =
            layout::transfer_len_3d(format, w, h, d, pitch).ok_or("short D3D12 footprint row")?;
        let (_, rows) = layout::packed_rows(format, w, h).unwrap();
        Ok(Self {
            offset,
            pitch,
            format,
            size: [w, h, d],
            rows,
            len,
        })
    }

    /// Describes the texels of a footprint as the compressed blocks of the image they
    /// belong to, when one of them carries the bytes of one block.
    fn convert(&mut self, image: u32, region: &mut CopyRegion, upload: bool) {
        let bytes = |format| layout::packed_rows(format, 1, 1).map(|(bytes, _)| bytes);
        let block = block_size(image);
        if block == block_size(self.format) || block == 1 || bytes(image) != bytes(self.format) {
            return;
        }
        self.format = image;
        let scale = |v: &mut [u32]| v.iter_mut().for_each(|n| *n = n.saturating_mul(block));
        scale(&mut self.size[..2]);
        match &mut region.bounds {
            Some(bounds) if upload => {
                scale(&mut bounds[..2]);
                scale(&mut bounds[3..5]);
            }
            _ if !upload => scale(&mut region.dst[..2]),
            _ => {}
        }
    }

    fn start(self, [x, y, z]: [u32; 3]) -> Result<u64> {
        let block = block_size(self.format);
        let bytes = layout::packed_rows(self.format, 1, 1).unwrap().0;
        let row = u64::from(z) * u64::from(self.rows) + u64::from(y / block);
        self.offset
            .checked_add(row * u64::from(self.pitch) + u64::from(x / block) * u64::from(bytes))
            .ok_or_else(|| "D3D12 footprint offset overflow".into())
    }
}

pub(super) fn block_size(format: u32) -> u32 {
    if matches!(format, 70..=84 | 94..=99) {
        4
    } else {
        1
    }
}

#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub(super) struct Area {
    pub(super) src: [u32; 3],
    pub(super) dst: [u32; 3],
    pub(super) size: [u32; 3],
}

impl CopyRegion {
    /// A box without texels copies nothing.
    pub(super) fn empty(&self) -> bool {
        let empty = |b: [u32; 6]| (0..3).any(|i| b[i + 3] <= b[i]);
        self.bounds.is_some_and(empty)
    }

    fn checked(self, source: [u32; 3], target: [u32; 3], format: u32) -> Result<Area> {
        self.converted(source, target, format, format)
    }

    // A footprint holds whole blocks, while a small mip ends inside its last one.
    // Only what the mip has of that block moves.
    fn uploaded(mut self, source: [u32; 3], target: [u32; 3], format: u32) -> Result<Area> {
        let block = block_size(format);
        let Some(bounds) = self.bounds.as_mut().filter(|_| block > 1) else {
            return self.checked(source, target, format);
        };
        let mut held = source;
        for i in 0..2 {
            let room = target[i].saturating_sub(self.dst[i]);
            let n = bounds[i + 3].saturating_sub(bounds[i]);
            if room < n && n <= room.next_multiple_of(block) && bounds[i + 3] <= source[i] {
                bounds[i + 3] = bounds[i] + room;
                held[i] = bounds[i + 3];
            }
        }
        self.checked(held, target, format)
    }

    // One block of either format carries the same bytes, so a texel of an integer
    // image can stand for a whole compressed block of the other.
    fn converted(self, source: [u32; 3], target: [u32; 3], from: u32, to: u32) -> Result<Area> {
        let [w, h, d] = source;
        let [x, y, z, r, b, f] = self.bounds.unwrap_or([0, 0, 0, w, h, d]);
        let src = [x, y, z];
        let end = [r, b, f];
        let mut size = [0; 3];
        for i in 0..3 {
            let [block, other] = if i < 2 { [from, to].map(block_size) } else { [1; 2] };
            let n = end[i].saturating_sub(src[i]);
            let (out, room) = if block == other {
                (n, target[i])
            } else {
                (n.div_ceil(block) * other, target[i].next_multiple_of(other))
            };
            if n == 0
                || end[i] > source[i]
                || out > room
                || self.dst[i] > room - out
                || !src[i].is_multiple_of(block)
                || !self.dst[i].is_multiple_of(other)
                || (!n.is_multiple_of(block)
                    && (end[i] != source[i] || block == other && self.dst[i] + n != target[i]))
            {
                return Err(format!(
                    "invalid D3D12 copy region {self:?} source={source:?} target={target:?}"
                ));
            }
            size[i] = n;
        }
        Ok(Area {
            src,
            dst: self.dst,
            size,
        })
    }
}

pub(super) enum Region {
    Images {
        src: surfaces::Reference,
        from: u32,
        dst: surfaces::Reference,
        to: u32,
        area: Area,
    },
    Transfer {
        surface: Option<surfaces::Reference>,
        mip: u32,
        buffer: memory::Reference,
        footprint: Footprint,
        area: Area,
        upload: bool,
    },
}

unsafe extern "C" {
    fn black_copy_box12(
        raw: *mut c_void,
        dst: *mut c_void,
        to: u32,
        src: *mut c_void,
        from: u32,
        area: *const Area,
    ) -> i32;
}

impl Region {
    pub(super) fn primary(&self) -> bool {
        matches!(self, Self::Transfer { surface: None, .. })
    }
    /// Whether it reads or writes an image.
    pub(super) fn names(&self, image: surfaces::Reference) -> bool {
        match *self {
            Self::Images { src, dst, .. } => src == image || dst == image,
            Self::Transfer { surface, .. } => surface == Some(image),
        }
    }
    /// The image that it writes.
    pub(super) fn target(&self) -> Option<surfaces::Reference> {
        match *self {
            Self::Images { dst, .. } => Some(dst),
            Self::Transfer {
                surface, upload, ..
            } => surface.filter(|_| upload),
        }
    }
    pub(super) fn execute(&self, g: &mut Graphics, img: &dyn Guest) -> Result<()> {
        let lookup = |key: surfaces::Reference, sub, state| {
            let s = g
                .surfaces
                .get(&key.handle)
                .filter(|s| s.key == key)
                .ok_or("expired D3D12 region texture")?;
            s.region_target(sub, state)
        };
        match *self {
            Self::Images {
                src,
                from,
                dst,
                to,
                area,
            } => {
                let input = lookup(src, from, COPY_SOURCE)?;
                let output = lookup(dst, to, COPY_DEST)?;
                vk(
                    unsafe { black_copy_box12(g.raw, output, to, input, from, &area) },
                    "copy image region",
                )
            }
            Self::Transfer {
                surface,
                mip,
                buffer,
                footprint,
                area,
                upload,
            } => {
                let state = if upload { COPY_DEST } else { COPY_SOURCE };
                if let Some(key) = surface
                    && let Some(s) = g
                        .surfaces
                        .get(&key.handle)
                        .filter(|s| s.key == key && s.raw.is_null())
                    && g.memory.paged_image(key.handle)
                {
                    s.copy_access(state, mip)?;
                    return g
                        .memory
                        .paged_box(g.raw, img, key.handle, mip, buffer, footprint, area, upload);
                }
                let target = match surface {
                    Some(s) => lookup(s, mip, state)?,
                    None if g.state & state == state => std::ptr::null_mut(),
                    None => return Err("invalid D3D12 back buffer copy state".into()),
                };
                g.memory
                    .transfer_box(g.raw, img, target, mip, buffer, footprint, area, upload)
            }
        }
    }
}

impl Graphics {
    pub(super) fn image_region(
        src: &surfaces::Surface,
        from: u32,
        dst: &surfaces::Surface,
        to: u32,
        region: CopyRegion,
    ) -> CallResult<Command> {
        let a = src
            .image_extent(from)
            .ok_or("invalid D3D12 source subresource")?;
        let b = dst
            .image_extent(to)
            .ok_or("invalid D3D12 destination subresource")?;
        let formats = [src, dst].map(|s| surfaces::mip_format(&s.desc));
        if a == b && region.full(a) && block_size(formats[0]) == block_size(formats[1]) {
            return src.copy_into(from, dst, to, region);
        }
        let [x, y] = formats.map(|f| layout::packed_rows(f, 1, 1).map(|(bytes, _)| bytes));
        if src.key == dst.key && from == to
            || (src.desc[12] | dst.desc[12]) & 2 != 0 && src.desc[8] != dst.desc[8]
            || src.desc[9] != dst.desc[9]
            || surfaces::family(formats[0]) != surfaces::family(formats[1]) && (x.is_none() || x != y)
        {
            return Err(format!(
                "incompatible D3D12 image region {region:?} src={:?}:{from}:{a:?} dst={:?}:{to}:{b:?} same={}",
                src.desc,
                dst.desc,
                src.key == dst.key
            ).into());
        }
        let area = region.converted(a, b, formats[0], formats[1])?;
        Ok(Command::Region(Box::new(Region::Images {
            src: src.key,
            from,
            dst: dst.key,
            to,
            area,
        })))
    }

    pub(super) fn copy_resource_images(&mut self, src: u64, dst: u64) -> CallResult<()> {
        let a = self
            .surfaces
            .get(&src)
            .ok_or("invalid D3D12 CopyResource source")?;
        let b = self
            .surfaces
            .get(&dst)
            .ok_or("invalid D3D12 CopyResource destination")?;
        let bytes = |s: &surfaces::Surface| layout::packed_rows(s.desc[8], 1, 1).map(|(n, _)| n);
        if let (Some(x), Some(y)) = (bytes(a), bytes(b))
            && x != y
        {
            // Direct3D leaves such a copy undefined, without losing the device.
            imports::note("D3D12 CopyResource between texels of another size");
            return Ok(());
        }
        // One texel of an integer image can stand for a compressed block of the other.
        let blocks = |s: &surfaces::Surface| {
            let block = block_size(s.desc[8]);
            [s.desc[4], s.desc[6]].map(|n| n.div_ceil(block))
        };
        let converts = block_size(a.desc[8]) != block_size(b.desc[8]);
        // Only some arrays keep their layers apart.
        let shape = |s: &surfaces::Surface| match s.desc[0] {
            4 => [s.desc[7], 1],
            _ => [s.desc[7] >> 16, s.layers.max(s.image_layers())],
        };
        if shape(a) != shape(b)
            || blocks(a) != blocks(b)
            || !converts && a.desc[4..7] != b.desc[4..7]
        {
            return Err(format!(
                "D3D12 CopyResource dimensions differ src={:?} dst={:?}",
                a.desc, b.desc
            )
            .into());
        }
        let count = (a.desc[7] >> 16) * a.layers.max(a.image_layers()) * a.planes();
        for i in 0..count {
            let layer = |id| -> Result<_> {
                let s = &self.surfaces[&id];
                let (id, sub) = s.slice(i)?;
                Ok((&self.surfaces[&id], sub))
            };
            let (source, from) = layer(src)?;
            let (target, to) = layer(dst)?;
            let region = CopyRegion {
                dst: [0; 3],
                bounds: None,
            };
            self.record(if converts {
                Self::image_region(source, from, target, to, region)?
            } else {
                source.copy_into(from, target, to, region)?
            })?;
        }
        Ok(())
    }

    pub(super) fn buffer_region(
        &self,
        target: Option<&surfaces::Surface>,
        mip: u32,
        buffer: u64,
        mut footprint: Footprint,
        mut region: CopyRegion,
        upload: bool,
    ) -> Result<Command> {
        if let Some(s) = target {
            footprint.convert(s.desc[8], &mut region, upload);
        }
        let extent = if let Some(s) = target {
            let extent = s
                .image_extent(mip)
                .ok_or("invalid D3D12 image subresource")?;
            if !s.transfer(footprint.format, extent[0], extent[1], mip) {
                return Err(format!(
                    "invalid D3D12 placed footprint format {} for {:?}:{mip}",
                    footprint.format, s.desc
                ));
            }
            extent
        } else {
            if mip != 0 || footprint.format != self.swap.format() {
                return Err("invalid D3D12 back buffer footprint".into());
            }
            [self.texture.width, self.texture.height, 1]
        };
        let mut area = if upload {
            region.uploaded(footprint.size, extent, footprint.format)?
        } else {
            region.checked(extent, footprint.size, footprint.format)?
        };
        let reference = self.memory.region_buffer(buffer, footprint, upload)?;
        let start = footprint.start(if upload { area.src } else { area.dst })?;
        let [w, h, d] = area.size;
        let (row, lines) = layout::packed_rows(footprint.format, w, h).unwrap();
        let last = u64::from(d - 1) * u64::from(footprint.rows) + u64::from(lines - 1);
        footprint.len = last * u64::from(footprint.pitch) + u64::from(row);
        footprint.offset = start;
        if upload {
            area.src = [0; 3]
        } else {
            area.dst = [0; 3]
        }
        Ok(Command::Region(Box::new(Region::Transfer {
            surface: target.map(|s| s.key),
            mip,
            buffer: reference,
            footprint,
            area,
            upload,
        })))
    }

    pub(super) fn copy_footprints(
        &mut self,
        src: (u64, [u32; 7]),
        dst: (u64, [u32; 7]),
        region: CopyRegion,
    ) -> CallResult<()> {
        let a = Footprint::parse(src.1)?;
        let b = Footprint::parse(dst.1)?;
        if surfaces::family(a.format) != surfaces::family(b.format) || src.0 == dst.0 {
            return Err("incompatible D3D12 copy footprints".into());
        }
        let area = region.checked(a.size, b.size, a.format)?;
        let (bytes, rows) = layout::packed_rows(a.format, area.size[0], area.size[1]).unwrap();
        let source = self.memory.region_buffer(src.0, a, true)?;
        let target = self.memory.region_buffer(dst.0, b, false)?;
        let start = a.start(area.src)?;
        let end = b.start(area.dst)?;
        if (rows as usize) * (area.size[2] as usize) > LIST_LIMIT - self.commands.len() {
            return Err(CallError::Failure("too many D3D12 footprint rows".into()));
        }
        for z in 0..area.size[2] {
            for y in 0..rows {
                self.record(Command::Memory(memory::Operation::Copy {
                    src: source,
                    dst: target,
                    len: u64::from(bytes),
                    from: start + u64::from(z * a.rows + y) * u64::from(a.pitch),
                    to: end + u64::from(z * b.rows + y) * u64::from(b.pitch),
                }))?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_boxes_validate_both_ends_before_converting_to_blocks() {
        let mut region = CopyRegion {
            dst: [4, 0, 2],
            bounds: Some([4, 4, 1, 10, 8, 3]),
        };
        let area = region.checked([10, 8, 3], [10, 4, 4], 98).unwrap();
        assert_eq!(area.size, [6, 4, 2]);
        let mip = CopyRegion {
            dst: [0; 3],
            bounds: Some([4, 0, 0, 8, 4, 1]),
        };
        assert!(!mip.empty() && mip.checked([32, 32, 1], [2, 2, 1], 98).is_err());
        let last = mip.uploaded([32, 32, 1], [2, 2, 1], 98).unwrap();
        assert_eq!((last.src, last.size), ([4, 0, 0], [2, 2, 1]));
        assert!(mip.uploaded([32, 32, 1], [2, 2, 1], 28).is_err());
        let bounds = Some([128, 0, 0, 32, 32, 1]);
        assert!(CopyRegion { bounds, ..mip }.empty());
        assert!(region.checked([10, 8, 3], [11, 4, 4], 98).is_err());
        assert!(region.checked([10, 8, 3], [9, 4, 4], 98).is_err());
        region.dst[0] = u32::MAX;
        assert!(region.checked([10, 8, 3], [10, 4, 4], 28).is_err());
        region.dst = [0; 3];
        region.bounds = Some([7, 3, 0, 6, 5, 1]);
        assert!(region.checked([10, 8, 3], [10, 4, 4], 28).is_err());
    }

    #[test]
    fn compressed_volume_footprints_preserve_slice_padding() {
        let f = Footprint {
            offset: 512,
            pitch: 256,
            format: 98,
            size: [16, 12, 3],
            rows: 3,
            len: 2112,
        };
        assert_eq!(f.start([8, 4, 2]).unwrap(), 512 + 7 * 256 + 32);
    }

    #[test]
    fn regions_convert_between_blocks_and_texels() {
        let whole = |dst| CopyRegion { dst, bounds: None };
        // A 64x32 BC1 mip holds 16x8 blocks of 8 bytes, the size of an RG32 texel.
        let area = whole([4, 8, 0]).converted([16, 8, 1], [128, 64, 1], 17, 71);
        assert_eq!(area.unwrap().size, [16, 8, 1]);
        let area = whole([1, 2, 0]).converted([64, 32, 1], [32, 16, 1], 71, 17);
        assert_eq!(area.unwrap().size, [64, 32, 1]);
        assert!(whole([2, 0, 0]).converted([16, 8, 1], [128, 64, 1], 17, 71).is_err());
        assert!(whole([0; 3]).converted([16, 8, 1], [32, 64, 1], 17, 71).is_err());
        // The last block of a small mip may extend past its edge.
        assert!(whole([0; 3]).converted([1, 1, 1], [2, 2, 1], 17, 71).is_ok());
    }
}
