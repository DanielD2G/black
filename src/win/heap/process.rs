use super::*;

impl System {
    fn release_dedicated(&mut self, img: &mut Image, ptr: u64, size: usize) -> Result<()> {
        let len = heap_size(size as u64);
        if len >= 1 << 20
            && self.reservations.get(&ptr) == Some(&len)
            && let Some(bin) = self.recycled.get_mut(&len)
            && bin.last() == Some(&ptr)
        {
            bin.pop();
            if bin.is_empty() {
                self.recycled.remove(&len);
            }
            self.virtual_free(img, ptr, 0, 0x8000)?;
        }
        Ok(())
    }

    pub(in crate::win) fn heap_free_bytes(&mut self, img: &mut Image, ptr: u64) -> Result<bool> {
        let Some(size) = self.free(ptr) else {
            return Ok(false);
        };
        self.release_dedicated(img, ptr, size)?;
        Ok(true)
    }

    fn return_tail(&mut self, start: u64, len: u64) {
        if len == 0 {
            return;
        }
        let extra = if len >= 1 << 20 { len % PAGE } else { 0 };
        self.recycled.entry(len - extra).or_default().push(start);
        if extra != 0 {
            self.recycled
                .entry(extra)
                .or_default()
                .push(start + len - extra);
        }
    }

    // The process allocator indexes recycled blocks by size. Inspect addresses only
    // on an in-place miss, and leave every bin intact until the whole span fits.
    fn reclaim_neighbors(&mut self, start: u64, end: u64) -> bool {
        if let Some(bin) = self.recycled.get_mut(&(end - start))
            && bin.last() == Some(&start)
        {
            bin.pop();
            return true;
        }
        if self.allocations.range(start..end).next().is_some() {
            return false;
        }
        self.drain_threads();
        let mut candidates = Vec::new();
        for (&size, bin) in &self.recycled {
            for &p in bin {
                if (start..end).contains(&p) {
                    candidates.push((p, size));
                }
            }
        }
        candidates.sort_unstable();
        let mut cursor = start;
        for (p, size) in candidates {
            if p != cursor {
                return false;
            }
            cursor += size;
        }
        if cursor < end {
            if cursor != self.heap || end > self.heap_end {
                return false;
            }
            self.heap = end;
        }
        for bin in self.recycled.values_mut() {
            bin.retain(|p| !(start..end).contains(p));
        }
        self.return_tail(end, cursor.saturating_sub(end));
        true
    }

    pub(in crate::win) fn heap_reallocate(
        &mut self,
        img: &mut Image,
        ptr: u64,
        size: u64,
        flags: u32,
    ) -> Result<u64> {
        let Some(&old) = self.allocations.get(&ptr) else {
            return Ok(0);
        };
        if size > 256 << 20 {
            return Ok(0);
        }
        let end = ptr + heap_size(old as u64);
        let next = ptr + heap_size(size);
        if next < end && end != self.heap {
            self.return_tail(next, end - next);
        } else if next > end && end != self.heap && flags & IN_PLACE != 0 {
            let Ok(p) = img.writable(ptr, size as usize) else {
                return Ok(0);
            };
            if !self.reclaim_neighbors(end, next) {
                return Ok(0);
            }
            if flags & ZERO != 0 {
                img.mem[p + old..p + size as usize].fill(0);
            }
        } else {
            let dst = self.reallocate(img, ptr, size, flags)?;
            if dst != 0 && dst != ptr {
                self.release_dedicated(img, ptr, old)?;
            }
            return Ok(dst);
        }
        self.allocations.insert(ptr, size as usize);
        Ok(ptr)
    }

    pub(super) fn process_heap_call(
        &mut self,
        op: &str,
        cpu: &Cpu,
        img: &mut Image,
    ) -> Result<u64> {
        let (ptr, size) = (cpu.gpr[8], cpu.gpr[9]);
        if op == "HeapFree" && self.fast_heap.put_local(img.tid, ptr) {
            return Ok(1);
        }
        if op == "HeapAlloc"
            && let Some(addr) = self.fast_heap.take_local(img, ptr)
        {
            return Ok(addr);
        }
        if matches!(op, "HeapFree" | "HeapReAlloc") {
            self.adopt(ptr);
        }
        match op {
            "HeapAlloc" => {
                let dst = self.alloc(img, ptr)?;
                Ok(self.publish(dst, img.tid))
            }
            "HeapReAlloc" => {
                if !self.allocations.contains_key(&ptr) {
                    return failure(img, 87, 0);
                }
                let dst = self.heap_reallocate(img, ptr, size, cpu.gpr[2] as u32)?;
                if dst == 0 {
                    failure(img, 8, 0)
                } else {
                    Ok(self.publish(dst, img.tid))
                }
            }
            "HeapFree" if self.heap_free_bytes(img, ptr)? => Ok(1),
            "HeapFree" => failure(img, 87, 0),
            "HeapSize" | "HeapValidate" => {
                let n = self
                    .aligned
                    .get(&ptr)
                    .map(|&(_, size)| size)
                    .or_else(|| self.allocations.get(&ptr).copied())
                    .or_else(|| self.native_block(ptr).map(|b| b.size as usize))
                    .or_else(|| self.global.pointer_size(ptr));
                if op == "HeapValidate" {
                    Ok(u64::from(ptr == 0 || n.is_some()))
                } else if let Some(n) = n {
                    Ok(n as u64)
                } else {
                    failure(img, 87, u64::MAX)
                }
            }
            "HeapDestroy" => failure(img, 6, 0),
            _ => Err(format!("unknown process heap operation {op}")),
        }
    }
}
