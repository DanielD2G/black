use crate::{
    native::Cpu,
    pe::{Image, Result},
};

const DESC: usize = 56;
const PLACED: usize = 32;
const DEFAULT: u64 = 65536;
const MSAA: u64 = 4194304;
const SMALL: u64 = 4096;
const MAX_SUBRESOURCES: u32 = 30720;

// Bit order matches black_gpu_sample_formats12. The first format is the typeless resource.
pub(super) fn sample_family(format: u32) -> Option<(u32, u32)> {
    Some(match format {
        53 | 54 => (53, 1024),
        60 | 61 => (60, 1),
        48 | 49 => (48, 2),
        70..=72 => (70, 4),
        73..=75 => (73, 8),
        76..=78 => (76, 16),
        79..=81 => (79, 32),
        82..=84 => (82, 64),
        94..=96 => (94, 128),
        97..=99 => (97, 256),
        33..=35 => (33, 512),
        _ => return None,
    })
}

pub(super) fn sampled_view(format: u32) -> bool {
    matches!(
        format,
        2 | 10 | 11 | 16 | 24 | 26 | 28 | 29 | 41 | 56 | 87 | 91
    ) || sample_family(format).is_some_and(|(base, _)| format != base)
}

pub(super) fn packed_rows(format: u32, w: u32, h: u32) -> Option<(u32, u32)> {
    let f = Format::parse(format)?;
    let columns = 1 + (w.checked_sub(1)? >> f.block_x);
    Some((
        columns.checked_mul(f.bytes)?,
        1 + (h.checked_sub(1)? >> f.block_y),
    ))
}

pub(super) fn transfer_len(format: u32, w: u32, h: u32, pitch: u32) -> Option<u64> {
    transfer_len_3d(format, w, h, 1, pitch)
}

pub(super) fn transfer_len_3d(format: u32, w: u32, h: u32, depth: u32, pitch: u32) -> Option<u64> {
    let (row, rows) = packed_rows(format, w, h)?;
    // The final row of the last slice does not require padding.
    let preceding = rows.checked_mul(depth)?.checked_sub(1)?;
    (pitch >= row).then(|| u64::from(preceding) * u64::from(pitch) + u64::from(row))
}

#[derive(Clone, Copy)]
struct Format {
    id: u32,
    block_x: u32,
    block_y: u32,
    bytes: u32,
}

impl Format {
    fn parse(id: u32) -> Option<Self> {
        let (bw, bh, bytes): (u32, u32, u32) = match id {
            1..=4 => (1, 1, 16),
            5..=8 => (1, 1, 12),
            9..=22 | 102 => (1, 1, 8),
            23..=47 | 67 | 87..=93 | 100 | 101 => (1, 1, 4),
            48..=59 | 85 | 86 | 104 | 105 | 115 => (1, 1, 2),
            60..=65 | 103 => (1, 1, 1),
            66 => (8, 1, 1),
            68 | 69 | 107 => (2, 1, 4),
            108 | 109 => (2, 1, 8),
            70..=72 | 79..=81 => (4, 4, 8),
            73..=78 | 82..=84 | 94..=99 => (4, 4, 16),
            _ => return None,
        };
        Some(Self {
            id,
            block_x: bw.ilog2(),
            block_y: bh.ilog2(),
            bytes,
        })
    }

    fn planar(self) -> bool {
        matches!(self.id, 19..=22 | 44..=47 | 103..=105)
    }

    fn plane(self, second: bool) -> (u32, u32, u32) {
        match (self.id, second) {
            (19..=22 | 44..=47, false) => (39, 4, 0),
            (19..=22 | 44..=47, true) => (60, 1, 0),
            (103, false) => (60, 1, 0),
            (103, true) => (48, 2, 1),
            (104 | 105, false) => (53, 2, 0),
            (104 | 105, true) => (33, 4, 1),
            _ => (self.id, self.bytes, 0),
        }
    }
}

struct Layout {
    format: Format,
    width: u64,
    height: u32,
    depth: u32,
    layers: u32,
    mips: u32,
    samples: u32,
    alignment: u64,
    row_major: bool,
}

struct Level {
    format: u32,
    width: u32,
    height: u32,
    depth: u32,
    rows: u32,
    row_bytes: u32,
    pitch: u32,
}

impl Layout {
    fn parse(d: &[u32; 13]) -> Option<Self> {
        let [
            dim,
            _,
            align,
            high,
            lo,
            hi,
            height,
            count,
            id,
            samples,
            quality,
            layout,
            flags,
        ] = *d;
        let width = u64::from(lo) | u64::from(hi) << 32;
        let align = u64::from(align);
        let layers = count & 65535;
        let mut mips = count >> 16;
        if width == 0
            || height == 0
            || layers == 0
            || high != 0
            || quality != 0
            || flags & !0x1ff != 0
        {
            return None;
        }
        if dim == 1 {
            if width > 1 << 40
                || !matches!(align, 0 | DEFAULT)
                || height != 1
                || count != 0x10001
                || id != 0
                || samples != 1
                || layout != 1
                || flags & 0x23 != 0
            {
                return None;
            }
            return Some(Self {
                format: Format {
                    id,
                    block_x: 0,
                    block_y: 0,
                    bytes: 1,
                },
                width,
                height,
                depth: 1,
                layers,
                mips,
                samples,
                alignment: DEFAULT,
                row_major: true,
            });
        }
        let format = Format::parse(id)?;
        let limit = if dim == 4 { 2048 } else { 16384 };
        if !(2..=4).contains(&dim)
            || width > limit as u64
            || height > limit
            || layers > 2048
            || dim == 2 && height != 1
            || layout > 3
            || flags & 3 == 3
            || format.block_y == 2 && flags & 7 != 0
            || flags & 0x100 != 0
            || !matches!(samples, 1 | 2 | 4 | 8 | 16 | 32)
        {
            return None;
        }
        let (depth, layers) = if dim == 4 { (layers, 1) } else { (1, layers) };
        let max_mips = (width as u32).max(height).max(depth).ilog2() + 1;
        let multisample = samples != 1;
        if mips > max_mips
            || multisample
                && (dim != 3 || mips != 1 || flags & 3 == 0 || flags & 0x24 != 0 || layout == 3)
            || layout == 1
                && (dim != 3 || mips != 1 || layers != 1 || multisample || flags & 3 != 0)
            || matches!(id, 103..=105)
                && (dim != 3 || mips != 1 || multisample || (lo | height) & 1 != 0)
        {
            return None;
        }
        if mips == 0 {
            mips = max_mips;
        }
        let default = if multisample { MSAA } else { DEFAULT };
        let small = if multisample { DEFAULT } else { SMALL };
        let alignment = if align == 0 { default } else { align };
        let desc = Self {
            format,
            width,
            height,
            depth,
            layers,
            mips,
            samples,
            alignment,
            row_major: layout == 1,
        };
        if alignment != default
            && (alignment != small
                || layout != 0
                || !multisample && flags & 3 != 0
                || !desc.fits_tiles(dim, default))
        {
            return None;
        }
        Some(desc)
    }

    fn fits_tiles(&self, dim: u32, limit: u64) -> bool {
        let f = self.format;
        let bits = (self.alignment as u32 / (f.bytes * self.samples)).ilog2();
        let z = if dim == 4 { bits / 3 } else { 0 };
        let y = if dim == 2 { 0 } else { (bits - z) / 2 };
        let x = bits - y - z;
        let tiles = self.width.div_ceil(u64::from(1u32 << (f.block_x + x)))
            * u64::from(self.height.div_ceil(1u32 << (f.block_y + y)))
            * u64::from(self.depth.div_ceil(1 << z));
        tiles <= limit / self.alignment
    }

    fn level(&self, mip: u32, second: bool) -> Level {
        let f = self.format;
        let (format, bytes, subsample) = f.plane(second);
        // Ceil each mip to at least one block, including subsampled planes.
        let blocks = |n: u32, shift| 1 + ((n >> mip).saturating_sub(1) >> (shift + subsample));
        let columns = blocks(self.width as u32, f.block_x);
        let rows = blocks(self.height, f.block_y);
        let width = columns << f.block_x;
        let height = rows << f.block_y;
        let depth = (self.depth >> mip).max(1);
        let row_bytes = columns * bytes;
        let pitch = row_bytes.next_multiple_of(if f.planar() { 512 } else { 256 });
        Level {
            format,
            width,
            height,
            depth,
            rows,
            row_bytes,
            pitch,
        }
    }

    fn walk(&self, first: u32, count: u32, mut emit: impl FnMut(usize, u64, Level)) -> u64 {
        let per_plane = self.mips * self.layers;
        let mut mip = first % self.mips;
        let mut total = 0u64;
        for i in 0..count {
            let level = self.level(mip, first + i >= per_plane);
            let offset = total.next_multiple_of(512);
            // The last row of the last slice contributes only its unpadded length.
            total = offset
                + u64::from(level.depth * level.rows - 1) * u64::from(level.pitch)
                + u64::from(level.row_bytes);
            emit(i as usize, offset, level);
            mip += 1;
            if mip == self.mips {
                mip = 0;
            }
        }
        total
    }
}

pub(super) fn allocation(desc: &[u32; 13]) -> Option<(u64, u64)> {
    let d = Layout::parse(desc)?;
    let bytes = if d.format.id == 0 {
        d.width
    } else {
        // Black's virtual heap packs mip data tightly. Upload padding belongs to the copy buffer.
        let mut layer = 0u64;
        for mip in 0..d.mips {
            let l = d.level(mip, false);
            let row = if d.row_major {
                l.pitch
            } else {
                (l.width >> d.format.block_x) * d.format.bytes
            };
            layer += u64::from(row) * u64::from(l.rows) * u64::from(l.depth);
            if matches!(d.format.id, 103..=105) {
                let uv = d.level(mip, true);
                layer += u64::from(if d.row_major { uv.pitch } else { uv.row_bytes })
                    * u64::from(uv.rows);
            }
        }
        layer * u64::from(d.layers) * u64::from(d.samples)
    };
    Some((bytes.next_multiple_of(d.alignment), d.alignment))
}

fn read_desc(bytes: &[u8]) -> [u32; 13] {
    let (words, _) = bytes.as_chunks::<4>();
    std::array::from_fn(|i| u32::from_le_bytes(words[i]))
}

fn args<const N: usize>(image: &Image, cpu: &Cpu) -> Result<[u64; N]> {
    let start = cpu.gpr[4]
        .checked_add(40)
        .ok_or("D3D12 layout stack overflow")?;
    let p = image.offset(start, N * 8)?;
    let words = image.mem[p..p + N * 8].as_chunks::<8>().0;
    Ok(std::array::from_fn(|i| u64::from_le_bytes(words[i])))
}

pub(super) fn allocation_info(image: &mut Image, cpu: &Cpu, extended: bool) -> Result<u64> {
    let dst = cpu.gpr[2];
    let out = image.writable(dst, 16)?;
    let count = cpu.gpr[9] as u32;
    let [ptr] = args(image, cpu)?;
    let details = if extended {
        args::<2>(image, cpu)?[1]
    } else {
        0
    };
    let mut query = || -> Option<(u64, u64)> {
        if cpu.gpr[8] as u32 > 1 || !(1..=32768).contains(&count) {
            return None;
        }
        let len = count as usize * DESC;
        let p = image.offset(ptr, len).ok()?;
        let mut alignment = 1u64;
        let mut size = 0u64;
        let details = if details != 0 {
            Some(image.writable(details, 24 * count as usize).ok()?)
        } else {
            None
        };
        for i in 0..count as usize {
            let start = p + i * DESC;
            let (bytes, align) = allocation(&read_desc(&image.mem[start..start + DESC]))?;
            alignment = alignment.max(align);
            let offset = size.checked_next_multiple_of(align)?;
            size = offset.checked_add(bytes)?;
            if let Some(dst) = details {
                let start = dst + 24 * i;
                for (word, value) in image.mem[start..start + 24]
                    .as_chunks_mut::<8>()
                    .0
                    .iter_mut()
                    .zip([offset, align, bytes])
                {
                    *word = value.to_le_bytes();
                }
            }
        }
        Some((size.checked_next_multiple_of(alignment)?, alignment))
    };
    let (size, alignment) = query().unwrap_or((u64::MAX, DEFAULT));
    image.mem[out..out + 8].copy_from_slice(&size.to_le_bytes());
    image.mem[out + 8..out + 16].copy_from_slice(&alignment.to_le_bytes());
    Ok(dst)
}

pub(super) fn footprints(image: &mut Image, cpu: &Cpu) -> Result<()> {
    let first = cpu.gpr[8] as u32;
    let count = cpu.gpr[9] as u32;
    let [base, layouts, rows, sizes, bytes] = args(image, cpu)?;
    let desc = image
        .offset(cpu.gpr[2], DESC)
        .ok()
        .and_then(|p| Layout::parse(&read_desc(&image.mem[p..p + DESC])))
        .filter(|d| {
            d.samples == 1
                && d.width <= u64::from(u32::MAX - 255)
                && first.checked_add(count).is_some_and(|end| {
                    end <= MAX_SUBRESOURCES
                        && end <= d.mips * d.layers * (1 + u32::from(d.format.planar()))
                })
        });
    let Some(d) = desc else {
        if bytes != 0 {
            image.put64(bytes, u64::MAX)?;
        }
        return Ok(());
    };
    // A legal array fits below 2^52 bytes. Preflight only near the u64 boundary.
    if base > u64::MAX - (1 << 52)
        && base
            .checked_add(d.walk(first, count, |_, _, _| {}))
            .is_none()
    {
        if bytes != 0 {
            image.put64(bytes, u64::MAX)?;
        }
        return Ok(());
    }
    let output = |ptr: u64, n: usize| {
        (ptr != 0 && n != 0)
            .then(|| image.writable(ptr, n))
            .transpose()
    };
    let layouts = output(layouts, count as usize * PLACED)?;
    let rows = output(rows, count as usize * 4)?;
    let sizes = output(sizes, count as usize * 8)?;
    let bytes = output(bytes, 8)?;
    let total = d.walk(first, count, |i, offset, l| {
        if let Some(p) = layouts {
            let pos = p + i * PLACED;
            image.mem[pos..pos + 8].copy_from_slice(&(base + offset).to_le_bytes());
            let dst = image.mem[pos + 8..pos + 28].as_chunks_mut::<4>().0;
            for (word, n) in dst
                .iter_mut()
                .zip([l.format, l.width, l.height, l.depth, l.pitch])
            {
                *word = n.to_le_bytes();
            }
        }
        if let Some(p) = rows {
            let pos = p + i * 4;
            image.mem[pos..pos + 4].copy_from_slice(&l.rows.to_le_bytes());
        }
        if let Some(p) = sizes {
            let pos = p + i * 8;
            image.mem[pos..pos + 8].copy_from_slice(&u64::from(l.row_bytes).to_le_bytes());
        }
    });
    if let Some(p) = bytes {
        image.mem[p..p + 8].copy_from_slice(&total.to_le_bytes());
    }
    Ok(())
}
