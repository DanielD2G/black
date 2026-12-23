use super::*;
use std::ops::Bound::{Excluded, Unbounded};

const REGION: u16 = 1;
const UNCOMMITTED: u16 = 2;
const BUSY: u16 = 4;
const ENTRY: usize = 40;

fn dword_size(bytes: u64) -> [u8; 4] {
    u32::try_from(bytes).unwrap_or(u32::MAX).to_le_bytes()
}

impl System {
    // Merge live and free spans in guest address order. No iterator state
    // survives the call, so independent walks need no handles or host memory.
    pub(super) fn heap_walk(&self, img: &mut Image, handle: u64, entry: u64) -> Result<u64> {
        let process = handle == img.process_heap();
        let heap = self.private_heaps.get(&handle);
        if !process && heap.is_none() {
            return failure(img, 6, 0);
        }
        let Ok(at) = img.writable(entry, ENTRY) else {
            return failure(img, 87, 0);
        };
        let after = img.read64(entry)?;
        if after == 0 {
            // Both allocators reserve the first 16 bytes as the heap header.
            // A process heap extension does not change the initial region.
            let (committed, remaining) = match heap {
                Some(heap) if heap.maximum != 0 => (heap.committed, heap.maximum - heap.committed),
                Some(_) => {
                    let Some(&bytes) = self.reservations.get(&handle) else {
                        return failure(img, 6, 0);
                    };
                    (bytes, 0)
                }
                None => (img.stack + 0x108 - (4 << 20) - handle, 0),
            };
            let out = &mut img.mem[at..at + ENTRY];
            out.fill(0);
            out[..8].copy_from_slice(&handle.to_le_bytes());
            out[8..12].copy_from_slice(&16u32.to_le_bytes());
            out[14..16].copy_from_slice(&REGION.to_le_bytes());
            out[16..20].copy_from_slice(&dword_size(committed));
            out[20..24].copy_from_slice(&dword_size(remaining));
            out[24..32].copy_from_slice(&(handle + 16).to_le_bytes());
            out[32..40].copy_from_slice(&(handle + committed).to_le_bytes());
            return Ok(1);
        }
        // A subsequent reservation can lie below the initial heap handle.
        let after = if after == handle { 0 } else { after };
        let mut next = None;
        let mut add = |addr, size, flags| {
            if addr > after && next.is_none_or(|(last, _, _)| addr < last) {
                next = Some((addr, size, flags));
            }
        };
        let range = (Excluded(after), Unbounded);
        let native = if let Some(heap) = heap {
            if let Some((&addr, &size)) = heap.live.range(range).next() {
                add(addr, size, BUSY);
            }
            if let Some((&addr, &len)) = heap.free.range(range).next() {
                add(addr, len, 0);
            }
            if let Some(cache) = &heap.cache {
                for (&len, bin) in &cache.slots {
                    for &addr in bin {
                        add(addr, len, 0);
                    }
                }
            }
            if heap.maximum > heap.committed {
                add(
                    handle + heap.committed,
                    heap.maximum - heap.committed,
                    UNCOMMITTED,
                );
            }
            &heap.native
        } else {
            for (&addr, &size) in self.allocations.range(range) {
                if !self.aligned.values().any(|&(base, _)| base == addr) {
                    add(addr, size as u64, BUSY);
                    break;
                }
            }
            if let Some((&addr, &(_, size))) = self.aligned.range(range).next() {
                add(addr, size as u64, BUSY);
            }
            for (&len, bin) in &self.recycled {
                for &addr in bin {
                    add(addr, len, 0);
                }
            }
            if self.heap < self.heap_end {
                add(self.heap, self.heap_end - self.heap, 0);
            }
            &self.fast_heap
        };
        if let Some(block) = native.next_live(after) {
            add(block.addr(), block.size, BUSY);
        }
        native.visit_cached(|addr, len| add(addr, len, 0));
        let Some((ptr, bytes, flags)) = next else {
            return failure(img, 259, 0); // ERROR_NO_MORE_ITEMS
        };
        let out = &mut img.mem[at..at + ENTRY];
        out.fill(0);
        out[..8].copy_from_slice(&ptr.to_le_bytes());
        out[8..12].copy_from_slice(&dword_size(bytes));
        out[14..16].copy_from_slice(&flags.to_le_bytes());
        Ok(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn walk_merges_native_and_serialized_blocks_with_remote_returns() -> Result<()> {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let process = img.process_heap();
        let private = sys.create_heap(&mut img, 0, 0, 0)?;
        let cache = Arc::default();
        let pool = sys.attach_heap(&img, &cache);
        let mut heaps = native::Private::default();
        sys.prepare_private(&mut heaps, img.tid);
        let mut cpu = Cpu::default();
        let entry = img.stack - 256;
        for handle in [process, private] {
            let (pool, cache) = if handle == process {
                (pool.as_ref(), cache.as_ref())
            } else {
                heaps.get(handle).unwrap()
            };
            cpu.gpr[1] = handle;
            let mut blocks = vec![];
            for bytes in [64, 64, 63, 18000] {
                cpu.gpr[8] = bytes;
                let ptr = sys.private_heap("HeapAlloc", &cpu, &mut img)?;
                assert_ne!(ptr, 0);
                blocks.push(ptr);
            }
            for &ptr in &blocks[..2] {
                pool.recycle(ptr, cache).unwrap();
                cpu.gpr[8] = ptr;
                assert_eq!(sys.private_heap("HeapValidate", &cpu, &mut img)?, 0);
                assert_eq!(sys.private_heap("HeapSize", &cpu, &mut img)?, u64::MAX);
            }
            img.put64(entry, 0)?;
            let mut busy = BTreeMap::new();
            cpu.gpr[2] = entry;
            assert_eq!(sys.private_heap("HeapWalk", &cpu, &mut img)?, 1);
            assert_eq!(img.read64(entry)?, handle);
            assert_eq!(img.read64(entry + 8)? >> 48, REGION as u64);
            assert_eq!(img.read64(entry + 24)?, handle + 16);
            let mut last = handle;
            while sys.private_heap("HeapWalk", &cpu, &mut img)? == 1 {
                let ptr = img.read64(entry)?;
                assert!(ptr > last);
                last = ptr;
                let info = img.read64(entry + 8)?;
                if (info >> 48) & BUSY as u64 != 0 {
                    busy.insert(ptr, info as u32);
                }
            }
            assert_eq!(img.read64(img.teb + 0x68)? as u32, 259);
            assert_eq!(busy, BTreeMap::from([(blocks[2], 63), (blocks[3], 18000)]));
            let other = native::Cache::default();
            assert_eq!(pool.refill(64, &other), Some(blocks[1]));
            assert_eq!(pool.refill(64, &other), None);
            assert_eq!(pool.get(blocks[2]).unwrap().size, 63);
            cpu.gpr[2] = 0;
        }
        Ok(())
    }
}
