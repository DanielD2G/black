use super::*;
use crate::win::load::frame::Cost;

const CHUNK: usize = (MAX - 20) & !3;

const PAGE: usize = 4096;

#[derive(Default)]
struct Region {
    id: u32,
    capacity: u32,
    offset: u32,
    bytes: Vec<u8>,
}

#[derive(Default)]
pub(super) struct GeometryCache(Vec<Region>);

impl GeometryCache {
    fn update(
        &mut self,
        id: u32,
        capacity: u32,
        offset: u32,
        data: &[u8],
        mut send: impl FnMut(u32, &[u8]) -> Result<()>,
    ) -> Result<()> {
        let end = offset + data.len() as u32;
        let cache = (4 * PAGE..=2 << 20).contains(&data.len());
        // The receiver replaces a slot on capacity change. Other writes preserve disjoint bytes.
        for slot in &mut self.0 {
            if slot.id == id
                && (slot.capacity != capacity
                    || ((!cache || slot.offset != offset)
                        && slot.offset < end
                        && offset < slot.offset + slot.bytes.len() as u32))
            {
                slot.id = 0;
            }
        }
        if !cache {
            return send(offset, data);
        }
        // Remove the mirror before sending. A partially failed upload must never leave a cache hit.
        let mut region =
            if let Some(i) = self.0.iter().position(|s| s.id == id && s.offset == offset) {
                self.0.remove(i)
            } else {
                let mut slot = if let Some(i) = self.0.iter().position(|s| s.id == 0) {
                    self.0.remove(i)
                } else if self.0.len() == 8 {
                    self.0.remove(0)
                } else {
                    Region::default()
                };
                slot.bytes.clear();
                slot
            };
        for (i, part) in data.chunks(CHUNK).enumerate() {
            let start = i * CHUNK;
            let mut lo = start;
            let mut hi = start + part.len();
            if let Some(old) = region.bytes.get(start..hi) {
                if old == part {
                    continue;
                }
                while hi - lo >= PAGE && region.bytes[lo..lo + PAGE] == data[lo..lo + PAGE] {
                    lo += PAGE;
                }
                while hi - lo >= PAGE && region.bytes[hi - PAGE..hi] == data[hi - PAGE..hi] {
                    hi -= PAGE;
                }
            }
            send(offset + lo as u32, &data[lo..hi])?;
            if hi > region.bytes.len() {
                region.bytes.reserve_exact(data.len() - region.bytes.len());
                region.bytes.truncate(lo);
                region.bytes.extend_from_slice(&data[lo..hi]);
                continue;
            }
            region.bytes[lo..hi].copy_from_slice(&data[lo..hi]);
        }
        region.bytes.truncate(data.len());
        region.id = id;
        region.offset = offset;
        region.capacity = capacity;
        self.0.push(region);
        Ok(())
    }
}

fn bounds(values: impl Iterator<Item = u32>) -> (u32, u32) {
    values.fold((u32::MAX, 0), |(lo, hi), i| (lo.min(i), hi.max(i)))
}

pub(super) fn record(
    ranges: &mut Vec<Range<u64>>,
    state: &State,
    args: &Args,
    slots: u32,
    img: &Image,
    buffers: &Uploads,
) -> Result<()> {
    // Indirect arguments and mapped indices can both change after Close.
    let (first, last) = if args.indexed {
        let index = state.index;
        let span = args.span(index);
        let len = (span.count * span.width) as usize;
        let start = (u64::from(index.id) << 32) + u64::from(span.start);
        ranges.push(start..start + len as u64);
        if slots == 0 {
            return Ok(());
        }
        let buffer = buffers.get(index.id)?;
        if span.start as usize + len > buffer.size {
            return Err("D3D12 index range outside allocation".into());
        }
        let p = img.offset(buffer.address + u64::from(span.start), len)?;
        let data = &img.mem[p..p + len];
        let (lo, hi) = if span.width == 2 {
            bounds(
                data.as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&v| u16::from_le_bytes(v) as u32),
            )
        } else {
            bounds(
                data.as_chunks::<4>()
                    .0
                    .iter()
                    .map(|&v| u32::from_le_bytes(v)),
            )
        };
        (
            i64::from(lo) + i64::from(args.base),
            i64::from(hi) + i64::from(args.base),
        )
    } else {
        if slots == 0 {
            return Ok(());
        }
        (
            i64::from(args.first),
            i64::from(args.first) + i64::from(args.count) - 1,
        )
    };
    // Lab accepts only per-vertex stream zero, with every attribute inside the stride.
    let s = state.streams[0];
    let base = u64::from(s.id) << 32;
    let start = base + u64::from(s.offset);
    let end = base + u64::from(state.limits[0]);
    let stride = u64::from(s.stride);
    if first >= 0 && last >= first && (last as u64 + 1) * stride <= end - start {
        ranges.push(start + first as u64 * stride..start + (last as u64 + 1) * stride);
    } else {
        // The last attribute can fit a partial stride. Leave validation to the receiver.
        ranges.push(start..end);
    }
    Ok(())
}

impl Client {
    pub(super) fn upload_geometry(
        &mut self,
        pipeline: &mut Pipeline,
        ctx: &Resources,
    ) -> Result<()> {
        let start = self.geometry_stats.as_ref().map(|_| Stamp::now());
        pipeline.upload_target(true);
        Pipeline::upload_with(
            &mut self.ranges,
            &mut pipeline.uploaded,
            ctx.image,
            ctx.uploads,
            |id, size, offset, data| {
                if id as usize > MAX_BUFFERS || size > MAX_BUFFER_SIZE {
                    return Err("unsupported D3D12 lab geometry size or slot".into());
                }
                self.geometry_cache
                    .update(id, size, offset, data, |first, bytes| {
                        for (i, chunk) in bytes.chunks(CHUNK).enumerate() {
                            self.resources.clear();
                            append(
                                &mut self.resources,
                                [UPLOAD, self.sequence, id, size, first + (i * CHUNK) as u32],
                            );
                            self.resources.extend_from_slice(chunk);
                            send(&mut self.link, &self.resources)?;
                        }
                        if let Some(stats) = &mut self.geometry_stats {
                            stats.sent += bytes.len() as u64;
                            stats.packets += bytes.len().div_ceil(CHUNK) as u64;
                        }
                        Ok(())
                    })
            },
        )?;
        if let (Some(stats), Some(start)) = (&mut self.geometry_stats, start) {
            stats.geometry.add(start, Stamp::now());
            Pipeline::merge_ranges(&mut pipeline.ranges);
            stats.views += bytes(&pipeline.ranges);
            stats.selected += bytes(&self.ranges);
        }
        Ok(())
    }
}

fn bytes(ranges: &[Range<u64>]) -> u64 {
    ranges.iter().map(|r| r.end - r.start).sum()
}

#[derive(Default)]
pub(super) struct Stats {
    first: Option<Instant>,
    frame: u32,
    views: u64,
    selected: u64,
    sent: u64,
    packets: u64,
    textures: u64,
    geometry: Cost,
    pub(super) batch: Cost,
    pub(super) batch_bytes: u64,
    pub(super) texture: Cost,
    pub(super) texture_packets: u64,
    pub(super) first_bytes: u64,
    pub(super) changed_bytes: u64,
    pub(super) repeated_bytes: u64,
    pub(super) row_saved_bytes: u64,
    pub(super) row_updates: u64,
    pub(super) row_identical: u64,
    pub(super) deferred: u32,
    pub(super) polls: u64,
    pub(super) overlap_us: u64,
}

impl Stats {
    pub(super) fn present(&mut self, count: u32, textures: u64) {
        let now = Instant::now();
        if let Some(first) = self.first {
            let n = count - self.frame;
            if count != 2 && n < 120 && now.duration_since(first).as_secs() < 2 {
                return;
            }
            eprintln!(
                "compat geometry12 count={count} n={n} view_bytes={} selected_bytes={} sent_bytes={} packets={} texture_bytes={}",
                self.views,
                self.selected,
                self.sent,
                self.packets,
                textures - self.textures
            );
            eprintln!(
                "compat transfer12 count={count} n={n} batch_bytes={} batch_cpu_us={} geometry_cpu_us={} texture_cpu_us={} texture_packets={} first_bytes={} changed_bytes={} repeated_bytes={} row_saved_bytes={} row_updates={} row_identical={}",
                self.batch_bytes,
                self.batch.cpu_us(),
                self.geometry.cpu_us(),
                self.texture.cpu_us(),
                self.texture_packets,
                self.first_bytes,
                self.changed_bytes,
                self.repeated_bytes,
                self.row_saved_bytes,
                self.row_updates,
                self.row_identical
            );
            if self.deferred > 0 {
                eprintln!(
                    "compat cooperative12 count={count} n={n} deferred={} polls={} ack_us={}",
                    self.deferred, self.polls, self.overlap_us
                );
            }
        }
        *self = Self {
            first: Some(now),
            frame: count,
            textures,
            ..Self::default()
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geometry_cache_preserves_overlaps_replacements_and_failed_transfers() -> Result<()> {
        let mut cache = GeometryCache::default();
        let mut dst = Vec::new();
        let mut push = |cache: &mut GeometryCache, capacity: u32, offset: u32, bytes: &[u8]| {
            let mut sent = 0;
            cache.update(1, capacity, offset, bytes, |pos, data| {
                if dst.len() != capacity as usize {
                    dst = vec![0u8; capacity as usize];
                }
                let pos = pos as usize;
                dst[pos..pos + data.len()].copy_from_slice(data);
                sent += data.len();
                Ok(())
            })?;
            assert_eq!(&dst[offset as usize..offset as usize + bytes.len()], bytes);
            Ok::<_, String>(sent)
        };
        let mut bytes = vec![7; 2 * CHUNK + PAGE];
        let cap = 4 * CHUNK as u32;
        assert_eq!(push(&mut cache, cap, 8, &bytes)?, bytes.len());
        assert_eq!(push(&mut cache, cap, 8, &bytes)?, 0);
        bytes[CHUNK + PAGE + 1] ^= 1;
        let sent = push(&mut cache, cap, 8, &bytes)?;
        assert!((1..=2 * PAGE).contains(&sent));
        assert_eq!(push(&mut cache, cap, 8, &bytes[..CHUNK])?, 0);
        assert_eq!(push(&mut cache, cap, 8, &bytes)?, bytes.len() - CHUNK);
        push(&mut cache, cap, 128, &[0; 32])?;
        assert_eq!(push(&mut cache, cap, 8, &bytes)?, bytes.len());
        push(&mut cache, cap, 0, &[0; 8])?;
        assert_eq!(push(&mut cache, cap, 8, &bytes)?, 0);
        push(&mut cache, cap + 8, 0, &[0; 8])?;
        assert_eq!(push(&mut cache, cap, 8, &bytes)?, bytes.len());
        assert!(
            cache
                .update(1, cap, 8, &vec![3; bytes.len()], |_, _| Err("send".into()))
                .is_err()
        );
        assert_eq!(push(&mut cache, cap, 8, &bytes)?, bytes.len());
        for i in 2..12 {
            cache.update(i, cap, 8, &bytes, |_, _| Ok(()))?;
        }
        assert_eq!(cache.0.len(), 8);
        assert_eq!(push(&mut cache, cap, 8, &bytes)?, bytes.len());
        Ok(())
    }

    const VERTEX: u64 = 1 << 32;
    const INDEX: u64 = 2 << 32;
    const SIZE: usize = 1 << 20;

    fn setup() -> (Image, Uploads, State, Args) {
        let img = Image::parse(&crate::tests::pe(&[0xc3])).unwrap();
        let mut uploads = Uploads::default();
        for (id, size) in [(1, SIZE), (2, 64)] {
            uploads.add(
                id,
                Buffer {
                    address: img.base + 8192 + (id - 1) * SIZE as u64,
                    size,
                    srv_serial: None,
                },
                id << 32,
            );
        }
        uploads.mapped = 1;
        let mut state = State::default();
        state.streams[0] = Stream {
            id: 1,
            offset: 128,
            stride: 32,
        };
        state.limits[0] = SIZE as u32;
        let args = Args {
            count: 3,
            instances: 1,
            first: 1,
            indexed: false,
            base: 0,
            instance_start: 0,
        };
        (img, uploads, state, args)
    }

    #[test]
    fn shared_view_only_sends_referenced_vertices_and_preserves_offsets() -> Result<()> {
        let (mut img, mut uploads, state, mut args) = setup();
        let mut ranges = Vec::new();
        let mut views = Vec::new();
        args.count = 6;
        for i in (0..37).rev() {
            args.first = 4 + i * args.count;
            record(&mut ranges, &state, &args, 1, &img, &uploads)?;
            views.push(VERTEX + 128..VERTEX + SIZE as u64);
        }
        let start = 128 + 4 * 32;
        let len = 37 * 6 * 32;
        let input: Vec<u8> = (0..len).map(|i| (i * 17) as u8).collect();
        img.mem[8192 + start..8192 + start + len].copy_from_slice(&input);
        let mut previous = Vec::new();
        let mut baseline = (0, 0);
        Pipeline::upload_with(
            &mut views,
            &mut previous,
            &img,
            &uploads,
            |_, _, _, data| {
                baseline.0 += data.len();
                baseline.1 += data.len().div_ceil(CHUNK);
                Ok(())
            },
        )?;
        assert_eq!(baseline, (SIZE - 128, 17));
        let mut selected = (0, 0);
        uploads.mapped = 0;
        for _ in 0..2 {
            Pipeline::upload_with(
                &mut ranges,
                &mut previous,
                &img,
                &uploads,
                |id, capacity, offset, data| {
                    assert_eq!((id, capacity as usize, offset as usize), (1, SIZE, start));
                    assert_eq!(data, input);
                    selected.0 += data.len();
                    selected.1 += data.len().div_ceil(CHUNK);
                    Ok(())
                },
            )?;
        }
        assert_eq!(selected, (7104, 1));
        Ok(())
    }

    #[test]
    fn reads_live_u16_and_u32_indices_with_signed_base_at_submission() -> Result<()> {
        let (mut img, uploads, mut state, mut args) = setup();
        args.indexed = true;
        args.base = -2;
        for (format, width) in [(57, 2), (42, 4)] {
            state.index = Index {
                id: 2,
                offset: 8,
                format,
                base: 0,
            };
            let offset = 8 + width;
            for first in [4u32, 8] {
                let mut ranges = Vec::new();
                let p = 8192 + SIZE + offset;
                for (i, index) in [first + 2, first + 3, first].into_iter().enumerate() {
                    let start = p + width * i;
                    img.mem[start..start + width].copy_from_slice(&index.to_le_bytes()[..width]);
                }
                record(&mut ranges, &state, &args, 1, &img, &uploads)?;
                let start = VERTEX + 128 + u64::from(first - 2) * 32;
                let indices = INDEX + offset as u64;
                assert_eq!(
                    ranges,
                    [indices..indices + 3 * width as u64, start..start + 4 * 32]
                );
            }
        }
        Ok(())
    }

    #[test]
    fn partial_stride_and_invalid_bases_keep_full_view_for_receiver_validation() -> Result<()> {
        let (img, uploads, mut state, mut args) = setup();
        state.limits[0] = 128 + 4 * 32 - 4;
        let mut ranges = Vec::new();
        record(&mut ranges, &state, &args, 1, &img, &uploads)?;
        assert_eq!(ranges[0], VERTEX + 128..VERTEX + 252);
        args.indexed = true;
        args.base = -1;
        state.index = Index {
            id: 2,
            offset: 0,
            format: 57,
            base: 0,
        };
        record(&mut ranges, &state, &args, 1, &img, &uploads)?;
        assert_eq!(ranges[2], ranges[0]);
        state.index.offset = 62;
        assert!(record(&mut ranges, &state, &args, 1, &img, &uploads).is_err());
        Ok(())
    }
}
