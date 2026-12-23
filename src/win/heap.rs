use super::*;

mod crt;
pub(crate) use crt::Op;
pub(crate) mod native;
mod process;
mod walk;

const ZERO: u32 = 8;
const IN_PLACE: u32 = 16;
const PAGE: u64 = 4096;
const CHUNK: u64 = 65536;

#[derive(Default)]
pub(super) struct Heap {
    native: native::Native,
    can_cache: bool,
    cache: Option<Bins>,
    maximum: u64,
    committed: u64,
    regions: BTreeSet<u64>,
    large: BTreeMap<u64, u64>,
    live: BTreeMap<u64, u64>,
    free: BTreeMap<u64, u64>,
    by_size: BTreeSet<(u64, u64)>,
}

#[derive(Default)]
struct Bins {
    bytes: u64,
    slots: BTreeMap<u64, Vec<u64>>,
}

fn failure(img: &mut Image, error: u32, result: u64) -> Result<u64> {
    set_error(img, error)?;
    Ok(result)
}

#[inline(always)]
fn capacity(size: u64) -> u64 {
    size.max(1).next_multiple_of(16)
}

// Wine uses a 16-bit count of 16-byte units, including an 8-byte header.
fn large_block(size: u64) -> bool {
    size > u16::MAX as u64 * 16 - PAGE - 16 - 8
}

impl Heap {
    fn insert(&mut self, ptr: u64, len: u64) {
        if len != 0 {
            self.free.insert(ptr, len);
            self.by_size.insert((len, ptr));
        }
    }

    fn take(&mut self, ptr: u64, len: u64) {
        let available = self.free.remove(&ptr).unwrap();
        self.by_size.remove(&(available, ptr));
        self.insert(ptr + len, available - len);
    }

    fn release(&mut self, mut ptr: u64, mut len: u64) -> (u64, u64) {
        // Adjacent reservations can have unrelated host backing.
        if !self.regions.contains(&ptr)
            && let Some((&prev, &n)) = self.free.range(..ptr).next_back()
            && prev + n == ptr
        {
            self.take(prev, n);
            ptr = prev;
            len += n;
        }
        let end = ptr + len;
        if !self.regions.contains(&end)
            && let Some(&n) = self.free.get(&end)
        {
            self.take(end, n);
            len += n;
        }
        self.insert(ptr, len);
        (ptr, len)
    }

    fn recycle(&mut self, ptr: u64, len: u64) -> Option<(u64, u64)> {
        if let Some(cache) = &mut self.cache
            && len <= 16384
            && cache.bytes + len <= 256 * 1024
        {
            let bin = cache.slots.entry(len).or_default();
            if bin.len() < 8 {
                bin.push(ptr);
                cache.bytes += len;
                return None;
            }
        }
        Some(self.release(ptr, len))
    }

    fn drain_cache(&mut self) {
        if let Some(cache) = &mut self.cache
            && cache.bytes != 0
        {
            cache.bytes = 0;
            for (len, slots) in std::mem::take(&mut cache.slots) {
                for ptr in slots {
                    self.release(ptr, len);
                }
            }
        }
    }

    fn best_fit(&self, len: u64) -> Option<u64> {
        self.by_size.range((len, 0)..).next().map(|&(_, ptr)| ptr)
    }

    fn valid(&self, size: u64) -> bool {
        size <= 256 << 20 && (self.maximum == 0 || !large_block(size))
    }

    fn resize(&mut self, ptr: u64, old: u64, size: u64) -> bool {
        let end = ptr + capacity(old);
        let next = ptr + capacity(size);
        if let Some(&room) = self.large.get(&ptr) {
            if size > room {
                return false;
            }
        } else if large_block(size) {
            return false;
        } else if next < end {
            self.release(next, end - next);
        } else if next > end {
            if self.regions.contains(&end) || self.live.range(end..next).next().is_some() {
                return false;
            }
            if self.free.get(&end).copied().unwrap_or(0) < next - end {
                self.drain_cache();
                if self.free.get(&end).copied().unwrap_or(0) < next - end {
                    return false;
                }
            }
            self.take(end, next - end);
        }
        self.live.insert(ptr, size);
        true
    }
}

impl System {
    fn create_heap(&mut self, img: &mut Image, flags: u32, initial: u64, max: u64) -> Result<u64> {
        if flags & !1 != 0 || (max != 0 && initial > max) || initial > 12 << 30 || max > 1 << 40 {
            set_error(img, 87)?;
            return Ok(0);
        }
        let maximum = max.next_multiple_of(PAGE);
        let first = initial.max(PAGE).next_multiple_of(PAGE);
        let (base, committed) = if maximum == 0 {
            let bytes = first.max(CHUNK);
            (self.virtual_alloc(img, 0, bytes, 0x3000, 4)?, bytes)
        } else {
            let base = self.virtual_alloc(img, 0, maximum, 0x2000, 4)?;
            if base != 0 && self.virtual_alloc(img, base, first, 0x1000, 4)? == 0 {
                self.virtual_free(img, base, 0, 0x8000)?;
                return Ok(0);
            }
            (base, first)
        };
        if base == 0 {
            return Ok(0);
        }
        let mut heap = Heap {
            can_cache: maximum == 0 && flags & 1 == 0,
            maximum,
            committed,
            ..Heap::default()
        };
        heap.regions.insert(base);
        heap.insert(base + 16, committed - 16);
        self.private_heaps.insert(base, heap);
        self.fast_heap.epoch += 1;
        Ok(base)
    }

    fn grow_heap(&mut self, img: &mut Image, handle: u64, bytes: u64) -> Result<bool> {
        let heap = &self.private_heaps[&handle];
        let (hint, len, kind) = if heap.maximum == 0 {
            (0, bytes.next_multiple_of(CHUNK), 0x3000)
        } else {
            let remaining = heap.maximum - heap.committed;
            if remaining == 0 {
                return Ok(false);
            }
            (
                handle + heap.committed,
                bytes.next_multiple_of(CHUNK).min(remaining),
                0x1000,
            )
        };
        let base = self.virtual_alloc(img, hint, len, kind, 4)?;
        if base == 0 {
            return Ok(false);
        }
        let heap = self.private_heaps.get_mut(&handle).unwrap();
        if hint == 0 {
            heap.regions.insert(base);
        }
        heap.committed += len;
        heap.release(base, len);
        Ok(true)
    }

    fn private_alloc(&mut self, img: &mut Image, handle: u64, size: u64) -> Result<u64> {
        let heap = self.private_heaps.get_mut(&handle).unwrap();
        if !heap.valid(size) {
            return Ok(0);
        }
        if large_block(size) {
            let len = size.next_multiple_of(CHUNK);
            let ptr = self.virtual_alloc(img, 0, len, 0x3000, 4)?;
            if ptr != 0 {
                let heap = self.private_heaps.get_mut(&handle).unwrap();
                heap.large.insert(ptr, len);
                heap.live.insert(ptr, size);
                heap.committed += len;
            }
            return Ok(ptr);
        }
        let len = capacity(size);
        if let Some(cache) = &mut heap.cache
            && let Some(ptr) = cache.slots.get_mut(&len).and_then(Vec::pop)
        {
            cache.bytes -= len;
            heap.live.insert(ptr, size);
            return Ok(ptr);
        }
        let mut ptr = heap.best_fit(len);
        if ptr.is_none() && heap.cache.as_ref().is_some_and(|cache| cache.bytes > 0) {
            heap.drain_cache();
            ptr = heap.best_fit(len);
        }
        if ptr.is_none() {
            heap.drain_private();
            ptr = heap.best_fit(len);
        }
        if ptr.is_none() && self.grow_heap(img, handle, len)? {
            ptr = self.private_heaps[&handle].best_fit(len);
        }
        let Some(ptr) = ptr else { return Ok(0) };
        let heap = self.private_heaps.get_mut(&handle).unwrap();
        heap.take(ptr, len);
        heap.live.insert(ptr, size);
        Ok(ptr)
    }

    fn private_free(&mut self, img: &mut Image, handle: u64, ptr: u64) -> Result<u64> {
        let heap = self.private_heaps.get_mut(&handle).unwrap();
        let Some(size) = heap.live.remove(&ptr) else {
            return failure(img, 87, 0);
        };
        let base = if let Some(len) = heap.large.remove(&ptr) {
            heap.committed -= len;
            ptr
        } else if let Some((base, len)) = heap.recycle(ptr, capacity(size))
            && len >= CHUNK
            && base != handle
            && heap.regions.contains(&base)
            && self.reservations.get(&base) == Some(&len)
        {
            heap.take(base, len);
            heap.regions.remove(&base);
            heap.committed -= len;
            base
        } else {
            return Ok(1);
        };
        self.virtual_free(img, base, 0, 0x8000)
    }

    pub(super) fn heap_information(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [handle, class, buf, len] =
            [cpu.gpr[1], cpu.gpr[2] as u32 as u64, cpu.gpr[8], cpu.gpr[9]];
        let process = handle == img.process_heap();
        let private = self.private_heaps.get_mut(&handle);
        if !process && private.is_none() {
            set_error(img, 6)?;
            return Ok(0);
        }
        if class != 0 {
            set_error(img, 87)?;
            return Ok(0);
        }
        let query = op == "HeapQueryInformation";
        if query {
            let returned = img.read64(cpu.gpr[4] + 40)?;
            if returned != 0 {
                img.put64(returned, 4)?;
            }
        }
        if len < 4 || buf == 0 {
            set_error(img, 122)?;
            return Ok(0);
        }
        if query {
            let value = if process || private.is_some_and(|h| h.cache.is_some()) {
                2u32
            } else {
                0
            };
            let p = img.writable(buf, 4)?;
            img.mem[p..p + 4].copy_from_slice(&value.to_le_bytes());
        } else {
            let p = img.offset(buf, 4)?;
            if img.mem[p..p + 4] != 2u32.to_le_bytes()
                || private.as_ref().is_some_and(|h| !h.can_cache)
            {
                set_error(img, 87)?;
                return Ok(0);
            }
            if let Some(heap) = private {
                heap.cache.get_or_insert_with(Bins::default);
            }
        }
        Ok(1)
    }

    pub(super) fn private_heap(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [handle, b, ptr, size] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let flags = b as u32;
        if op == "HeapWalk" {
            return self.heap_walk(img, handle, b);
        }
        if op == "HeapCreate" {
            return self.create_heap(img, handle as u32, b, ptr);
        }
        if op == "HeapFree" && ptr == 0 || op == "HeapDestroy" && handle == 0 {
            return Ok(1);
        }
        if op == "HeapReAlloc" && ptr == 0 {
            return Ok(0);
        }
        if handle == img.process_heap() {
            return match self.process_heap_call(op, cpu, img) {
                Err(e)
                    if matches!(
                        e.as_str(),
                        "heap extension failed" | "guest heap exhausted" | "heap allocation limit"
                    ) =>
                {
                    failure(img, 8, 0)
                }
                result => result,
            };
        }
        let Some(heap) = self.private_heaps.get_mut(&handle) else {
            return match op {
                "HeapSize" => failure(img, 87, u64::MAX),
                "HeapFree" => failure(img, 87, 0),
                "HeapValidate" => Ok(0),
                _ => failure(img, 6, 0),
            };
        };
        if op == "HeapFree" && heap.native.put_local(img.tid, ptr) {
            return Ok(1);
        }
        if op == "HeapAlloc"
            && heap.valid(ptr)
            && let Some(addr) = heap.native.take_local(img, ptr)
        {
            return Ok(addr);
        }
        if matches!(op, "HeapReAlloc" | "HeapFree") {
            heap.adopt_private(ptr);
        }
        match op {
            "HeapDestroy" => {
                self.fast_heap.epoch += 1;
                let heap = self.private_heaps.remove(&handle).unwrap();
                for base in heap.regions.into_iter().chain(heap.large.into_keys()) {
                    if self.virtual_free(img, base, 0, 0x8000)? == 0 {
                        return Err("private heap region unavailable".into());
                    }
                }
                Ok(1)
            }
            "HeapValidate" => Ok(u64::from(ptr == 0 || heap.private_size(ptr).is_some())),
            "HeapSize" => match heap.private_size(ptr) {
                Some(size) => Ok(size),
                None => failure(img, 87, u64::MAX),
            },
            "HeapFree" => self.private_free(img, handle, ptr),
            "HeapAlloc" => {
                let dst = self.private_alloc(img, handle, ptr)?;
                if dst == 0 {
                    return failure(img, 8, 0);
                }
                if flags & ZERO != 0 && ptr != 0 && !large_block(ptr) {
                    let p = img.writable(dst, ptr as usize)?;
                    img.mem[p..p + ptr as usize].fill(0);
                }
                Ok(self.publish_private(handle, dst, img.tid))
            }
            "HeapReAlloc" => {
                let Some(&old) = heap.live.get(&ptr) else {
                    return failure(img, 87, 0);
                };
                if !heap.valid(size) {
                    return failure(img, 8, 0);
                }
                if flags & IN_PLACE != 0 && capacity(size) > capacity(old) {
                    heap.drain_private();
                }
                let end = ptr + capacity(old);
                let available_end = end + heap.free.get(&end).copied().unwrap_or_default();
                let needed = ptr + capacity(size);
                if heap.maximum > heap.committed
                    && available_end == handle + heap.committed
                    && needed > available_end
                    && needed <= handle + heap.maximum
                {
                    self.grow_heap(img, handle, needed - available_end)?;
                }
                let dst = if self
                    .private_heaps
                    .get_mut(&handle)
                    .unwrap()
                    .resize(ptr, old, size)
                {
                    ptr
                } else {
                    if flags & IN_PLACE != 0 {
                        return failure(img, 8, 0);
                    }
                    let dst = self.private_alloc(img, handle, size)?;
                    if dst == 0 {
                        return failure(img, 8, 0);
                    }
                    let n = old.min(size) as usize;
                    let src = img.offset(ptr, n)?;
                    let start = img.writable(dst, n)?;
                    img.mem.copy_within(src..src + n, start);
                    self.private_free(img, handle, ptr)?;
                    dst
                };
                if flags & ZERO != 0 && old < size && (dst == ptr || !large_block(size)) {
                    let n = (size - old) as usize;
                    let p = img.writable(dst + old, n)?;
                    img.mem[p..p + n].fill(0);
                }
                Ok(self.publish_private(handle, dst, img.tid))
            }
            _ => Err(format!("unknown heap operation {op}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_heaps_reject_foreign_blocks_and_release_all_regions() -> Result<()> {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let before = (img.windows.len(), sys.reservations.len());
        let first = sys.create_heap(&mut img, 0, 0, 0)?;
        let second = sys.create_heap(&mut img, 1, 0, 1)?;
        assert_ne!(first, second);
        let ptr = sys.private_alloc(&mut img, first, 320000)?;
        assert_ne!(ptr, 0);
        assert!(sys.free(ptr).is_none());
        assert!(sys.private_heaps[&first].regions.len() > 1);
        let mut cpu = Cpu::default();
        cpu.gpr[1] = second;
        cpu.gpr[8] = ptr;
        for (op, expected) in [
            ("HeapFree", 0),
            ("HeapValidate", 0),
            ("HeapReAlloc", 0),
            ("HeapSize", u64::MAX),
        ] {
            assert_eq!(sys.private_heap(op, &cpu, &mut img)?, expected);
        }
        assert_eq!(sys.private_alloc(&mut img, second, 4096)?, 0);
        cpu.gpr[1] = first;
        assert_eq!(sys.private_heap("HeapSize", &cpu, &mut img)?, 320000);
        for handle in [first, second] {
            cpu.gpr[1] = handle;
            assert_eq!(sys.private_heap("HeapDestroy", &cpu, &mut img)?, 1);
            assert_eq!(sys.private_heap("HeapDestroy", &cpu, &mut img)?, 0);
        }
        assert!(img.offset(ptr, 1).is_err());
        assert_eq!((img.windows.len(), sys.reservations.len()), before);
        assert_eq!(sys.create_heap(&mut img, 0, 8, 1)?, 0);
        assert_eq!(sys.create_heap(&mut img, 0, 0, u64::MAX)?, 0);
        Ok(())
    }

    #[test]
    fn adjacent_reservations_remain_separate_after_coalescing() {
        let mut heap = Heap::default();
        heap.regions.extend([0x20000, 0x30000]);
        heap.insert(0x20010, 0xfff0);
        heap.insert(0x30000, 0x10000);
        heap.take(0x20010, 0xfff0);
        heap.take(0x30000, 0x10000);
        heap.release(0x30000, 0x10000);
        heap.release(0x20010, 0xfff0);
        assert!(!heap.resize(0x20010, 0xfff0, 0x10000));
        assert_eq!(heap.free.len(), 2);
        assert_eq!(heap.by_size.len(), 2);
        heap.take(0x30000, 0x10000);
        heap.release(0x30000, 0x10000);
        assert_eq!(
            heap.by_size,
            BTreeSet::from([(0xfff0, 0x20010), (0x10000, 0x30000)])
        );
    }
}

#[cfg(test)]
mod stress;
