use super::*;

const LIMIT: usize = 128 << 20;
const CHUNK: usize = MAX & !3;

fn header(sequence: u32, count: usize, bytes: usize) -> [u8; 16] {
    let words = [READBACK, sequence, count as u32, bytes as u32];
    let mut data = [0; 16];
    for (out, word) in data.as_chunks_mut::<4>().0.iter_mut().zip(words) {
        *out = word.to_le_bytes();
    }
    data
}

struct Destination {
    op: memory::Operation,
    row: usize,
    pitch: usize,
    bytes: usize,
}

pub(super) fn place(dest: &mut [u8], row: usize, pitch: usize, offset: usize, mut data: &[u8]) {
    if row == pitch {
        dest[offset..offset + data.len()].copy_from_slice(data);
        return;
    }
    let mut col = offset % row;
    let mut start = offset / row * pitch + col;
    while !data.is_empty() {
        let n = data.len().min(row - col);
        dest[start..start + n].copy_from_slice(&data[..n]);
        data = &data[n..];
        start += pitch - col;
        col = 0;
    }
}

#[derive(Default)]
pub(super) struct Downloads {
    images: Vec<Destination>,
    total: usize,
    received: usize,
    index: usize,
    offset: usize,
    started: bool,
    data: Vec<u8>,
    count: u64,
    bytes: u64,
}

impl Downloads {
    pub(super) fn register(
        &mut self,
        mem: &mut memory::Memory,
        op: memory::Operation,
        [w, h, depth, format]: [u32; 4],
    ) -> Result<()> {
        let memory::Operation::Texture {
            pitch,
            len,
            upload: false,
            ..
        } = op
        else {
            return Err("invalid D3D12 display readback".into());
        };
        let (row, rows) = layout::packed_rows(format, w, h).ok_or("invalid display footprint")?;
        let row = row as usize;
        let bytes = row * rows as usize * depth as usize;
        if bytes == 0
            || bytes > LIMIT - self.total
            || layout::transfer_len_3d(format, w, h, depth, pitch) != Some(len)
        {
            return Err("invalid D3D12 display readback extent or budget".into());
        }
        mem.readback(&op)?;
        self.images.push(Destination {
            op,
            row,
            pitch: pitch as usize,
            bytes,
        });
        self.total += bytes;
        Ok(())
    }

    pub(super) fn size(&self) -> u32 {
        self.total as u32
    }

    fn begin_receive(&mut self, link: &mut Link, sequence: u32, wait: bool) -> Result<bool> {
        if self.total == 0 {
            return Ok(true);
        }
        if !self.started {
            let mut prefix = [0; 16];
            if !link
                .receive_exact(&mut prefix, wait)
                .map_err(|e| format!("D3D12 readback header: {e}"))?
            {
                return Ok(false);
            }
            if prefix != header(sequence, self.images.len(), self.total) {
                return Err("invalid D3D12 readback header".into());
            }
            self.started = true;
            if self.data.len() < self.total.min(CHUNK) {
                self.data.resize(self.total.min(CHUNK), 0);
            }
        }
        Ok(true)
    }

    // Blocking transport jobs never touch the guest or mapped heap. The
    // registration budget bounds this scratch allocation, even after a
    // partial non-blocking read by GetCompletedValue.
    pub(super) fn buffer(&mut self, link: &mut Link, sequence: u32) -> Result<()> {
        self.begin_receive(link, sequence, true)?;
        let bytes = self.total - self.received;
        self.data.resize(bytes, 0);
        for chunk in self.data.chunks_mut(CHUNK) {
            link.receive_exact(chunk, true)
                .map_err(|e| format!("D3D12 readback data: {e}"))?;
        }
        Ok(())
    }

    pub(super) fn apply(&mut self, mem: &mut memory::Memory) -> Result<()> {
        let bytes = self.total - self.received;
        if bytes > 0 {
            self.place_chunk(mem, bytes)?;
            self.finish();
        }
        Ok(())
    }

    pub(super) fn receive(
        &mut self,
        link: &mut Link,
        sequence: u32,
        mem: &mut memory::Memory,
        wait: bool,
    ) -> Result<bool> {
        if !self.begin_receive(link, sequence, wait)? {
            return Ok(false);
        }
        while self.received < self.total {
            let size = (self.total - self.received).min(CHUNK);
            let data = &mut self.data[..size];
            if !link
                .receive_exact(data, wait)
                .map_err(|e| format!("D3D12 readback data: {e}"))?
            {
                return Ok(false);
            }
            self.place_chunk(mem, size)?;
            self.received += size;
        }
        self.finish();
        Ok(true)
    }

    fn place_chunk(&mut self, mem: &mut memory::Memory, size: usize) -> Result<()> {
        let mut src = &self.data[..size];
        while !src.is_empty() {
            let image = &self.images[self.index];
            let n = src.len().min(image.bytes - self.offset);
            place(
                mem.readback(&image.op)?,
                image.row,
                image.pitch,
                self.offset,
                &src[..n],
            );
            self.offset += n;
            if self.offset == image.bytes {
                self.index += 1;
                self.offset = 0;
            }
            src = &src[n..];
        }
        Ok(())
    }

    fn finish(&mut self) {
        self.count += self.images.len() as u64;
        self.bytes += self.total as u64;
        self.images.clear();
        self.total = 0;
        self.received = 0;
        self.offset = 0;
        self.index = 0;
        self.started = false;
    }

    pub(super) fn report(&self) {
        if self.count != 0 {
            println!("readback12 images={} bytes={}", self.count, self.bytes);
        }
    }
}

#[cfg(feature = "apk")]
unsafe extern "C" {
    fn black_lab_download12(
        gpu: *mut c_void,
        src: *mut c_void,
        heap: *mut c_void,
        offset: u64,
        pitch: u32,
        mip: u32,
    ) -> i32;
}

#[cfg(feature = "apk")]
#[derive(Default)]
pub(super) struct Staging {
    heap: *mut c_void,
    capacity: usize,
    expected: usize,
    used: usize,
    count: usize,
    end: usize,
    moves: Vec<(usize, usize, usize)>,
}

#[cfg(feature = "apk")]
impl Staging {
    pub(super) fn begin(&mut self, total: u32) -> Result<()> {
        if self.used != 0 || total as usize > LIMIT {
            return Err("invalid D3D12 readback size".into());
        }
        self.expected = total as usize;
        Ok(())
    }

    pub(super) fn copy(
        &mut self,
        gpu: *mut c_void,
        src: *mut c_void,
        extent: [u32; 4],
    ) -> Result<()> {
        self.copy_level(gpu, src, extent, 0)
    }

    pub(super) fn copy_level(
        &mut self,
        gpu: *mut c_void,
        src: *mut c_void,
        [w, h, depth, format]: [u32; 4],
        mip: u32,
    ) -> Result<()> {
        if !layout::sampled_view(format) && !(format == 40 && !src.is_null() && depth == 1) {
            return Err("invalid D3D12 readback format".into());
        }
        let (row, rows) = layout::packed_rows(format, w, h).ok_or("invalid display footprint")?;
        let bytes = row as usize * rows as usize * depth as usize;
        if bytes == 0 || bytes > self.expected - self.used || self.count >= MAX_COMMANDS {
            return Err("D3D12 readback exceeds declared size".into());
        }
        // A Vulkan buffer offset must align to the texel block of the next image.
        let start = self.end.next_multiple_of(16);
        let required = self.expected + 15 * self.expected.min(MAX_COMMANDS);
        if required > self.capacity {
            if !self.heap.is_null() {
                unsafe { memory::black_heap_release12(gpu, self.heap) };
            }
            self.heap = std::ptr::null_mut();
            self.capacity = self
                .expected
                .next_power_of_two()
                .max(required.next_multiple_of(65536));
            vk(
                unsafe {
                    memory::black_heap_create12(gpu, 3, self.capacity as u64, 0, &mut self.heap)
                },
                "display readback heap",
            )?;
        }
        vk(
            unsafe { black_lab_download12(gpu, src, self.heap, start as u64, row, mip) },
            "display image readback",
        )?;
        if start != self.used {
            self.moves.push((start, self.used, bytes));
        }
        self.end = start + bytes;
        self.used += bytes;
        self.count += 1;
        Ok(())
    }

    pub(super) fn ready(&self) -> Result<()> {
        if self.used != self.expected {
            return Err("incomplete D3D12 display readback".into());
        }
        Ok(())
    }

    fn packed(&mut self) -> Result<&[u8]> {
        let ptr = unsafe { memory::black_lab_readback12(self.heap, 0, self.end) };
        if ptr.is_null() {
            return Err("unmapped D3D12 display readback".into());
        }
        // The fence has signalled. Strip any inter-image padding before transmission.
        for (src, dst, len) in self.moves.drain(..) {
            unsafe { std::ptr::copy(ptr.add(src), ptr.add(dst), len) };
        }
        Ok(unsafe { std::slice::from_raw_parts(ptr, self.used) })
    }

    pub(super) fn send(&mut self, link: &mut Link, sequence: u32) -> Result<()> {
        if self.used == 0 {
            return Ok(());
        }
        let info = header(sequence, self.count, self.used);
        let bytes = self.packed()?;
        send(link, &info)?;
        for part in bytes.chunks(CHUNK) {
            send(link, part)?;
        }
        self.count = 0;
        self.used = 0;
        self.end = 0;
        self.expected = 0;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(all(feature = "apk", black_mac_vulkan))]
    #[test]
    fn mixed_gpu_downloads_omit_alignment_and_zero_unwritten_texels() -> Result<()> {
        let mut gpu = Graphics::default();
        assert!(dxgi::Catalog::default().device(0, &mut gpu.raw)?);
        let mut textures = textures::Textures::default();
        let mut staging = Staging::default();
        staging.begin(15 + 8 + 6)?;
        for (id, w, h, format, len) in [(1, 5, 3, 61, 15), (2, 1, 1, 10, 8), (3, 3, 1, 49, 0)] {
            let mut b = Vec::new();
            let op = if len == 0 { EMPTY_TEXTURE } else { TEXTURE };
            append(&mut b, [op, 1, id, w, h, format, 0]);
            if len == 0 {
                textures.create(gpu.raw, &b)?;
            } else {
                b.resize(b.len() + len, id as u8);
                textures.upload(gpu.raw, &b)?;
            }
            let (src, _, _) = textures.image(id)?;
            staging.copy(gpu.raw, src, [w, h, 1, format])?;
        }
        staging.ready()?;
        vk(
            unsafe { black_gpu_submit12(gpu.raw, 0) },
            "display test submit",
        )?;
        vk(
            unsafe { black_gpu_complete(gpu.raw, 1) },
            "display test fence",
        )?;
        let packed = staging.packed()?;
        assert_eq!(&packed[..15], &[1; 15]);
        assert_eq!(&packed[15..23], &[2; 8]);
        assert_eq!(&packed[23..], &[0; 6]);
        Ok(())
    }

    #[cfg(all(feature = "apk", black_mac_vulkan))]
    #[test]
    fn packed_hdr_surface_roundtrips_clear_through_a_sampled_view() -> Result<()> {
        let mut gpu = Graphics::default();
        assert!(dxgi::Catalog::default().device(0, &mut gpu.raw)?);
        let mut textures = textures::Textures::default();
        let mut b = Vec::new();
        append(&mut b, [SURFACE, 1, 1, 7, 5, 26, 5]);
        textures.create(gpu.raw, &b)?;
        assert!(textures.output(1, 4).is_err());
        textures.clear_color(gpu.raw, 1, &[2., 1., 0.25, 0.])?;
        textures.written(1)?;
        let (src, format) = textures.sample(gpu.raw, 1, 1)?;
        assert_eq!(format, 26);
        let mut staging = Staging::default();
        staging.begin(7 * 5 * 4)?;
        staging.copy(gpu.raw, src, [7, 5, 1, format])?;
        staging.ready()?;
        vk(
            unsafe { black_gpu_submit12(gpu.raw, 0) },
            "packed HDR submit",
        )?;
        vk(
            unsafe { black_gpu_complete(gpu.raw, 1) },
            "packed HDR fence",
        )?;
        let pixel: u32 = 0x400 | (0x3c0 << 11) | (0x1a0 << 22);
        assert_eq!(staging.packed()?, pixel.to_le_bytes().repeat(7 * 5));
        Ok(())
    }

    #[cfg(all(feature = "apk", black_mac_vulkan))]
    #[test]
    fn r8_volume_views_and_downloads_keep_each_depth_slice() -> Result<()> {
        let mut gpu = Graphics::default();
        assert!(dxgi::Catalog::default().device(0, &mut gpu.raw)?);
        let mut textures = textures::Textures::default();
        let mut staging = Staging::default();
        let pixels: Vec<u8> = (0..105).collect();
        staging.begin(210)?;
        for (id, format) in [(1, 60), (2, 61)] {
            let mut b = Vec::new();
            append(&mut b, [EXTENDED_TEXTURE, 1, id, 5, 3, format, 7, 1, 0]);
            b.extend_from_slice(&pixels);
            textures.upload(gpu.raw, &b)?;
            let (src, typed, [w, h, depth]) = textures.image(id)?;
            assert_eq!([w, h, depth, typed], [5, 3, 7, 61]);
            assert_eq!(textures.sample(gpu.raw, id, u32::MAX - 1)?, (src, 61));
            assert!(textures.sample(gpu.raw, id, 1).is_err());
            assert!(
                textures
                    .sample(gpu.raw, id | ALTERNATE_VIEW, u32::MAX - 1)
                    .is_err()
            );
            staging.copy(gpu.raw, src, [w, h, depth, typed])?;
        }
        staging.ready()?;
        vk(
            unsafe { black_gpu_submit12(gpu.raw, 0) },
            "volume copy submit",
        )?;
        vk(
            unsafe { black_gpu_complete(gpu.raw, 1) },
            "volume copy fence",
        )?;
        assert_eq!(staging.packed()?, pixels.repeat(2));
        Ok(())
    }

    #[test]
    fn packed_chunks_preserve_padding_and_stop_at_the_last_texel() {
        for (row, pitch, h) in [(4, 256, 3), (1036, 1280, 68), (256, 256, 257)] {
            let packed: Vec<u8> = (0..row * h).map(|i| (i % 251) as u8).collect();
            for chunk in [1, 4, row - 1, row + 3, CHUNK, packed.len()] {
                let mut output = vec![255; (h - 1) * pitch + row];
                for (i, part) in packed.chunks(chunk).enumerate() {
                    place(&mut output, row, pitch, i * chunk, part);
                }
                for (i, src) in packed.chunks(row).enumerate() {
                    assert_eq!(&output[i * pitch..i * pitch + row], src);
                    if i + 1 < h {
                        assert!(
                            output[i * pitch + row..(i + 1) * pitch]
                                .iter()
                                .all(|&v| v == 255)
                        );
                    }
                }
            }
        }
    }

    #[cfg(feature = "apk")]
    #[test]
    fn bounds_readbacks_before_allocating_or_replying() {
        let mut s = Staging::default();
        assert!(s.begin(LIMIT as u32 + 4).is_err());
        s.begin(3).unwrap();
        assert!(s.ready().is_err());
        s.begin(4).unwrap();
        assert!(s.ready().is_err());
        assert!(
            s.copy(std::ptr::null_mut(), std::ptr::null_mut(), [2, 1, 1, 28])
                .is_err()
        );
        assert!(
            s.copy(std::ptr::null_mut(), std::ptr::null_mut(), [1, 1, 1, 40])
                .is_err()
        );
        s.used = 4;
        s.ready().unwrap();
        assert!(s.begin(8).is_err());
    }

    #[cfg(all(feature = "apk", black_mac_vulkan))]
    #[test]
    fn partial_display_upload_preserves_rows_outside_the_copy_on_vulkan() -> Result<()> {
        let mut gpu = Graphics::default();
        assert!(dxgi::Catalog::default().device(0, &mut gpu.raw)?);
        let mut textures = textures::Textures::default();
        let mut packet = Vec::new();
        let mut sequence = 0;
        for (format, stride) in [(28, 1028), (49, 514), (61, 257)] {
            let mut expected = vec![0x75; 256 * stride];
            for (start, rows, byte) in [
                (0, 256, 0x75),
                (10, 128, 0x12),
                (255, 1, 0x39),
                (0, 1, 0x87),
            ] {
                sequence += 1;
                let full = rows == 256;
                let chunk = (MAX - if full { 28 } else { 36 }) & !3;
                let size = rows * stride;
                expected[start * stride..start * stride + size].fill(byte);
                for offset in (0..size).step_by(chunk) {
                    packet.clear();
                    if full {
                        append(
                            &mut packet,
                            [TEXTURE, sequence, 1, 257, 256, format, offset as u32],
                        );
                    } else {
                        append(
                            &mut packet,
                            [
                                TEXTURE_ROWS,
                                sequence,
                                1,
                                257,
                                256,
                                format,
                                start as u32,
                                rows as u32,
                                offset as u32,
                            ],
                        );
                    }
                    packet.resize(packet.len() + chunk.min(size - offset), byte);
                    textures.upload(gpu.raw, &packet)?;
                }
                textures.ready()?;
                let mut staging = Staging::default();
                staging.begin(expected.len() as u32)?;
                let (src, actual, extent) = textures.image(1)?;
                assert_eq!((actual, extent), (format, [257, 256, 1]));
                staging.copy(gpu.raw, src, [257, 256, 1, format])?;
                staging.ready()?;
                vk(
                    unsafe { black_gpu_submit12(gpu.raw, 0) },
                    "row update submit",
                )?;
                vk(
                    unsafe { black_gpu_complete(gpu.raw, 1) },
                    "row update fence",
                )?;
                assert!(staging.packed()? == expected);
            }
            textures.release(gpu.raw, 1, sequence + 1)?;
        }
        Ok(())
    }
}
