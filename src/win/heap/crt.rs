use super::*;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Op {
    Alloc,
    Calloc,
    Realloc,
    Free,
    Size,
    AlignedAlloc,
    AlignedRealloc,
    AlignedRecalloc,
    OffsetAlloc,
    OffsetRealloc,
    OffsetRecalloc,
    AlignedFree,
    AlignedSize,
}

impl Op {
    pub(crate) fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "malloc" | "??2@YAPEAX_K@Z" | "??_U@YAPEAX_K@Z" => Self::Alloc,
            "free" | "??3@YAXPEAX@Z" | "??_V@YAXPEAX@Z" | "??3@YAXPEAX_K@Z"
            | "??_V@YAXPEAX_K@Z" => Self::Free,
            "calloc" => Self::Calloc,
            "realloc" => Self::Realloc,
            "_msize" => Self::Size,
            "_aligned_malloc" => Self::AlignedAlloc,
            "_aligned_realloc" => Self::AlignedRealloc,
            "_aligned_recalloc" => Self::AlignedRecalloc,
            "_aligned_offset_malloc" => Self::OffsetAlloc,
            "_aligned_offset_realloc" => Self::OffsetRealloc,
            "_aligned_offset_recalloc" => Self::OffsetRecalloc,
            "_aligned_free" => Self::AlignedFree,
            "_aligned_msize" => Self::AlignedSize,
            _ => return None,
        })
    }
}

impl System {
    fn offset_alloc(
        &mut self,
        image: &mut Image,
        size: u64,
        align: u64,
        offset: u64,
    ) -> Result<u64> {
        if !align.is_power_of_two() || offset != 0 && offset >= size {
            convert::errno(image, 22)?;
            return Ok(0);
        }
        let Some(bytes) = native::Block::layout(size, align, offset).filter(|&n| n <= 256 << 20)
        else {
            return Ok(0);
        };
        if let Some(ptr) = self
            .fast_heap
            .take_aligned_local(image, size, align, offset)
        {
            return Ok(ptr);
        }
        if offset == 0 {
            return self.aligned_alloc(image, size, align);
        }
        let base = self.alloc(image, bytes)?;
        let ptr = (base + offset).next_multiple_of(align.max(8)) - offset;
        self.aligned.insert(ptr, (base, size as usize));
        Ok(ptr)
    }

    pub(in crate::win) fn crt_heap(&mut self, op: Op, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        use Op::*;
        let (a, b, c) = (cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]);
        let (op, b, c, offset) = match op {
            OffsetAlloc => (AlignedAlloc, b, c, c),
            OffsetRealloc => (AlignedRealloc, b, c, cpu.gpr[9]),
            AlignedRecalloc | OffsetRecalloc => {
                let Some(size) = b.checked_mul(c) else {
                    return Ok(0);
                };
                let offset = if op == OffsetRecalloc {
                    image.read64(cpu.gpr[4] + 40)?
                } else {
                    0
                };
                (AlignedRealloc, size, cpu.gpr[9], offset)
            }
            _ => (op, b, c, 0),
        };
        if matches!(op, Size | AlignedSize) {
            return Ok(self
                .native_block(a)
                .map(|v| v.size)
                .or_else(|| self.aligned.get(&a).map(|x| x.1 as u64))
                .or_else(|| self.allocations.get(&a).map(|&n| n as u64))
                .unwrap_or(u64::MAX));
        }
        if op == Free && self.fast_heap.put_local(image.tid, a)
            || op == AlignedFree && self.fast_heap.put_aligned_local(image.tid, a)
        {
            return Ok(0);
        }
        if matches!(op, Alloc)
            && let Some(addr) = self.fast_heap.take_local(image, a)
        {
            return Ok(addr);
        }
        if matches!(op, Free | AlignedFree | Realloc | AlignedRealloc) {
            self.adopt(a);
        }
        let result = match op {
            Alloc => self.alloc(image, a)?,
            Calloc => {
                let Some(bytes) = a.checked_mul(b) else {
                    return Ok(0);
                };
                if bytes > 256 << 20 {
                    return Ok(0);
                }
                self.alloc(image, bytes)?
            }
            AlignedAlloc => self.offset_alloc(image, a, b, offset)?,
            AlignedFree => {
                self.aligned_free(a)?;
                0
            }
            Free => {
                if a != 0 {
                    self.free(a).ok_or("invalid free")?;
                }
                0
            }
            Realloc if a == 0 => self.alloc(image, b)?,
            Realloc if b == 0 => {
                self.free(a);
                0
            }
            Realloc => self.reallocate(image, a, b, 0)?,
            AlignedRealloc if a == 0 => self.offset_alloc(image, b, c, offset)?,
            AlignedRealloc if b == 0 => {
                self.aligned_free(a)?;
                0
            }
            AlignedRealloc => {
                let len = self
                    .aligned
                    .get(&a)
                    .map(|x| x.1)
                    .or_else(|| self.allocations.get(&a).copied())
                    .ok_or("invalid aligned realloc")?
                    .min(b as usize);
                let new = self.offset_alloc(image, b, c, offset)?;
                if new != 0 {
                    let p = image.offset(a, len)?;
                    let q = image.writable(new, len)?;
                    image.mem.copy_within(p..p + len, q);
                    self.aligned_free(a)?;
                }
                new
            }
            Size | AlignedSize | OffsetAlloc | OffsetRealloc | OffsetRecalloc | AlignedRecalloc => {
                unreachable!()
            }
        };
        Ok(self.publish(result, image.tid))
    }
}
