use super::*;

pub(super) const BUFFER: &[&str] = &[
    "Lock",
    "Unlock",
    "GetCurrentLength",
    "SetCurrentLength",
    "GetMaxLength",
];
pub(super) const SAMPLE: &[&str] = &[
    "GetSampleFlags",
    "SetSampleFlags",
    "GetSampleTime",
    "SetSampleTime",
    "GetSampleDuration",
    "SetSampleDuration",
    "GetBufferCount",
    "GetBufferByIndex",
    "ConvertToContiguousBuffer",
    "AddBuffer",
    "RemoveBufferByIndex",
    "RemoveAllBuffers",
    "GetTotalLength",
    "CopyToBuffer",
];

#[derive(Default)]
pub(super) struct Sample {
    pub(super) time: Option<u64>,
    pub(super) duration: Option<u64>,
    pub(super) buffers: Vec<u64>,
    pub(super) flags: u32,
}

#[derive(Clone, Copy)]
pub(super) struct Buffer {
    pub(super) data: u64,
    pub(super) len: u32,
    max: u32,
}

impl Buffer {
    pub(super) fn call(&mut self, img: &mut Image, op: &str, b: u64, c: u64, d: u64) -> Hr {
        match op {
            "Lock" => {
                if b == 0 {
                    return Err(INVALID);
                }
                put64(img, b, self.data)?;
                if c != 0 {
                    put32(img, c, self.max)?;
                }
                if d != 0 {
                    put32(img, d, self.len)?;
                }
                Ok(0)
            }
            "Unlock" => Ok(0),
            "GetMaxLength" | "GetCurrentLength" if b == 0 => Err(INVALID),
            "GetMaxLength" => put32(img, b, self.max),
            "GetCurrentLength" => put32(img, b, self.len),
            "SetCurrentLength" => {
                if b as u32 > self.max {
                    return Err(INVALID);
                }
                self.len = b as u32;
                Ok(0)
            }
            _ => Err(NOT_IMPL),
        }
    }
}

impl State {
    fn sample_mut(&mut self, p: u64) -> Hr<&mut Sample> {
        match &mut self.get_mut(p)?.kind {
            Kind::Sample(s) => Ok(s),
            _ => Err(NO_INTERFACE),
        }
    }

    pub(super) fn buffer_mut(&mut self, p: u64) -> Hr<&mut Buffer> {
        match &mut self.get_mut(p)?.kind {
            Kind::Buffer(buf) => Ok(buf),
            _ => Err(NO_INTERFACE),
        }
    }

    fn buffer(&self, p: u64) -> Hr<Buffer> {
        match self.get(p)?.kind {
            Kind::Buffer(buf) => Ok(buf),
            _ => Err(NO_INTERFACE),
        }
    }

    fn total(&self, p: u64) -> Hr<u32> {
        let Kind::Sample(s) = &self.get(p)?.kind else {
            return Err(NO_INTERFACE);
        };
        s.buffers.iter().try_fold(0u32, |sum, &ptr| {
            sum.checked_add(self.buffer(ptr)?.len).ok_or(OUT_OF_MEMORY)
        })
    }

    fn copy(&mut self, img: &mut Image, p: u64, dest: u64, total: u32) -> Hr {
        let target = self.buffer(dest)?;
        if target.max < total {
            self.buffer_mut(dest)?.len = 0;
            return Err(0xc00d36b1);
        }
        let Kind::Sample(s) = &self.get(p)?.kind else {
            return Err(NO_INTERFACE);
        };
        let mut at = img
            .writable(target.data, total as usize)
            .map_err(|_| POINTER)?;
        if s.buffers.len() > 1 && s.buffers.contains(&dest) {
            return Err(INVALID);
        }
        for &ptr in &s.buffers {
            let buf = self.buffer(ptr)?;
            let len = buf.len as usize;
            let start = img.offset(buf.data, len).map_err(|_| POINTER)?;
            img.mem.copy_within(start..start + len, at);
            at += len;
        }
        self.buffer_mut(dest)?.len = total;
        Ok(0)
    }
}

impl System {
    pub(super) fn mf_buffer(&mut self, img: &mut Image, max: u32, mask: u32) -> Hr {
        let alignment = u64::from(mask) + 1;
        if !alignment.is_power_of_two() || alignment > 1 << 20 {
            return Err(INVALID);
        }
        let data = self
            .aligned_alloc(img, u64::from(max.max(1)), alignment)
            .map_err(|_| OUT_OF_MEMORY)?;
        let result = self.mf_object(
            img,
            Kind::Buffer(Buffer { data, len: 0, max }),
            Store::default(),
        );
        if result.is_err() {
            let _ = self.aligned_free(data);
        }
        result
    }

    fn mf_clear_buffers(&mut self, p: u64) -> Hr {
        let buffers = std::mem::take(&mut self.mf.sample_mut(p)?.buffers);
        for ptr in buffers {
            self.mf_release(ptr)?;
        }
        Ok(0)
    }

    fn mf_output_buffer(&mut self, img: &mut Image, ptr: u64, dest: u64) -> Hr {
        put64(img, dest, ptr)?;
        self.mf.retain(ptr)?;
        Ok(0)
    }

    pub(super) fn mf_sample(&mut self, img: &mut Image, op: &str, p: u64, b: u64, c: u64) -> Hr {
        let sample = self.mf.sample_mut(p)?;
        let index = b as u32 as usize;
        match op {
            "GetSampleFlags" => put32(img, b, sample.flags),
            "GetSampleTime" => put64(img, b, sample.time.ok_or(0xc00d36c8u64)?),
            "GetSampleDuration" => put64(img, b, sample.duration.ok_or(0xc00d36c9u64)?),
            "SetSampleFlags" => {
                sample.flags = b as u32;
                Ok(0)
            }
            "SetSampleTime" => {
                sample.time = Some(b);
                Ok(0)
            }
            "SetSampleDuration" => {
                sample.duration = Some(b);
                Ok(0)
            }
            "GetBufferCount" => put32(img, b, sample.buffers.len() as u32),
            "GetBufferByIndex" => {
                let ptr = *sample.buffers.get(index).ok_or(INVALID)?;
                self.mf_output_buffer(img, ptr, c)
            }
            "AddBuffer" => {
                if sample.buffers.len() >= 1024 {
                    return Err(OUT_OF_MEMORY);
                }
                self.mf.buffer(b)?;
                self.mf.retain(b)?;
                self.mf.sample_mut(p)?.buffers.push(b);
                Ok(0)
            }
            "RemoveBufferByIndex" => {
                if index >= sample.buffers.len() {
                    return Err(INVALID);
                }
                let ptr = sample.buffers.remove(index);
                self.mf_release(ptr)?;
                Ok(0)
            }
            "RemoveAllBuffers" => self.mf_clear_buffers(p),
            "GetTotalLength" => put32(img, b, self.mf.total(p)?),
            "CopyToBuffer" => self.mf.copy(img, p, b, self.mf.total(p)?),
            "ConvertToContiguousBuffer" => {
                if b != 0 {
                    out(img, b, 8)?;
                }
                let ptr = match sample.buffers.as_slice() {
                    [] => return Err(0x8000ffff),
                    [only] => *only,
                    _ => {
                        let total = self.mf.total(p)?;
                        let buffer = self.mf_buffer(img, total, 0)?;
                        if let Err(hr) = self.mf.copy(img, p, buffer, total) {
                            self.mf_release(buffer)?;
                            return Err(hr);
                        }
                        self.mf_clear_buffers(p)?;
                        self.mf.sample_mut(p)?.buffers.push(buffer);
                        buffer
                    }
                };
                if b == 0 {
                    Ok(0)
                } else {
                    self.mf_output_buffer(img, ptr, b)
                }
            }
            _ => Err(NOT_IMPL),
        }
    }
}
