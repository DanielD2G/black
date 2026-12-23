use super::*;

pub(super) mod clipboard;

const MOVEABLE: u32 = 0x02;
const ZEROINIT: u32 = 0x40;
const MODIFY: u32 = 0x80;
const DISCARDABLE: u32 = 0x100;
const LOCAL_DISCARDABLE: u32 = 0xf00;
const DDE_SHARE: u32 = 0x2000;
const DISCARDED: u64 = 0x4000;
const INVALID: u64 = 0x8000;
const MAX_HANDLES: usize = 65536;
const HANDLE_BASE: u64 = 0x8000_0000_0008;

#[derive(Default)]
pub(super) struct Movable {
    next: u64,
    handles: BTreeMap<u64, Block>,
    pointers: BTreeMap<u64, u64>,
}

#[derive(Clone, Copy)]
struct Block {
    ptr: u64,
    size: usize,
    locks: u8,
    attributes: u32,
}

impl Movable {
    pub(super) fn pointer_size(&self, ptr: u64) -> Option<usize> {
        let handle = self.pointers.get(&ptr)?;
        Some(self.handles.get(handle)?.size)
    }
}

fn attributes(flags: u32) -> u32 {
    if flags & LOCAL_DISCARDABLE != 0 {
        DISCARDABLE
    } else {
        0
    }
}

fn fail(image: &mut Image, error: u32, value: u64) -> Result<u64> {
    set_error(image, error)?;
    Ok(value)
}

fn heap_flags(flags: u32, pinned: bool) -> u32 {
    let zero = if flags & ZEROINIT != 0 { 8 } else { 0 };
    let inplace = pinned && flags & MOVEABLE == 0;
    zero | if inplace { 16 } else { 0 }
}

impl System {
    // Movable storage is private to the handle: a pointer returned by Lock must
    // not be independently freed and recycled behind the handle's back.
    fn save_block(&mut self, handle: u64, ptr: u64, locks: u8, attributes: u32) -> Result<u64> {
        let size = if ptr == 0 {
            0
        } else {
            let n = self
                .allocations
                .remove(&ptr)
                .ok_or("missing movable block")?;
            self.global.pointers.insert(ptr, handle);
            n
        };
        self.global.handles.insert(
            handle,
            Block {
                ptr,
                size,
                locks,
                attributes,
            },
        );
        Ok(handle)
    }

    fn free_movable(&mut self, image: &mut Image, handle: u64) -> Result<bool> {
        let Some(block) = self.global.handles.remove(&handle) else {
            return Ok(false);
        };
        if block.ptr != 0 {
            self.global.pointers.remove(&block.ptr);
            self.allocations.insert(block.ptr, block.size);
            self.heap_free_bytes(image, block.ptr)?;
        }
        Ok(true)
    }

    fn new_movable(&mut self, ptr: u64, attributes: u32) -> Result<u64> {
        let handle = HANDLE_BASE + self.global.next * 16;
        self.global.next += 1;
        self.save_block(handle, ptr, 0, attributes)
    }

    fn resize_movable(
        &mut self,
        image: &mut Image,
        handle: u64,
        block: Block,
        size: u64,
        flags: u32,
    ) -> Result<u64> {
        if flags & LOCAL_DISCARDABLE != 0
            || size == 0 && (block.locks != 0 || flags & MOVEABLE == 0)
        {
            return fail(image, 87, 0);
        }
        if size > 256 << 20 {
            return fail(image, 8, 0);
        }
        let ptr = if block.ptr == 0 {
            if size == 0 {
                return Ok(handle);
            }
            self.alloc(image, size)?
        } else {
            self.allocations.insert(block.ptr, block.size);
            let next = if size == 0 {
                self.heap_free_bytes(image, block.ptr)?;
                0
            } else {
                match self.heap_reallocate(
                    image,
                    block.ptr,
                    size,
                    heap_flags(flags, block.locks != 0),
                ) {
                    Ok(ptr) if ptr != 0 => ptr,
                    result => {
                        self.allocations.remove(&block.ptr);
                        return result.and_then(|_| fail(image, 8, 0));
                    }
                }
            };
            if next != block.ptr {
                self.global.pointers.remove(&block.ptr);
            }
            next
        };
        self.save_block(handle, ptr, block.locks, block.attributes)
    }

    pub(super) fn global_memory(&mut self, op: &str, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        match self.global_call(op, cpu, image) {
            Err(e) if matches!(e.as_str(), "heap extension failed" | "guest heap exhausted") => {
                fail(image, 8, 0)
            }
            result => result,
        }
    }

    fn global_call(&mut self, op: &str, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        let [a, b, c] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
        let local = op.starts_with("Local");
        let valid = if local { 0xf72 } else { 0x7f72 };
        let name = &op[if local { 5 } else { 6 }..];
        if name == "Alloc" {
            let flags = a as u32;
            if flags & !valid != 0 {
                return fail(image, 87, 0);
            }
            let movable = flags & MOVEABLE != 0;
            if b > 256 << 20 || (movable && self.global.handles.len() >= MAX_HANDLES) {
                return fail(image, 8, 0);
            }
            if !movable {
                return self.alloc(image, if local { b } else { b.max(1) });
            }
            let ptr = if b == 0 { 0 } else { self.alloc(image, b)? };
            let share = if local { 0 } else { flags & DDE_SHARE };
            return self.new_movable(ptr, attributes(flags) | share);
        }
        // Fixed Global/Local operations also accept process heap pointers.
        self.adopt(a);
        if name == "Handle" {
            return if a == 0 {
                fail(image, 87, 0)
            } else if let Some(handle) = self.global.pointers.get(&a) {
                Ok(*handle)
            } else if self.allocations.contains_key(&a) {
                Ok(a)
            } else {
                fail(image, 6, 0)
            };
        }
        if matches!(name, "Free" | "ReAlloc") && self.windows.clipboard.owns(a) {
            return fail(image, 5, if name == "Free" { a } else { 0 });
        }
        if name == "Free" {
            if a != 0 && !self.free_movable(image, a)? && !self.heap_free_bytes(image, a)? {
                return fail(image, 6, a);
            }
            return Ok(0);
        }
        let flags = c as u32;
        if name == "ReAlloc" && flags & !(valid | MODIFY) != 0 {
            return fail(image, 87, 0);
        }
        if let Some(block) = self.global.handles.get_mut(&a) {
            return match name {
                "Flags" => {
                    let mut value = block.attributes;
                    if local && value & DISCARDABLE != 0 {
                        value |= LOCAL_DISCARDABLE;
                    }
                    let state = if block.ptr == 0 {
                        DISCARDED
                    } else {
                        block.locks.into()
                    };
                    Ok(u64::from(value) | state)
                }
                "ReAlloc" if flags & MODIFY != 0 => {
                    block.attributes |= attributes(flags);
                    Ok(a)
                }
                "ReAlloc" if !local && block.locks != 0 && (b == 0 || flags & DISCARDABLE != 0) => {
                    Ok(0)
                }
                "ReAlloc" => {
                    let block = *block;
                    self.resize_movable(image, a, block, b, flags)
                }
                "Unlock" if block.locks == 0 => fail(image, 158, 0),
                "Unlock" => {
                    block.locks -= 1;
                    if block.locks == 0 {
                        set_error(image, 0)?;
                    }
                    Ok(u64::from(block.locks != 0))
                }
                "Lock" if block.ptr == 0 => fail(image, 157, 0),
                "Size" => Ok(block.size as u64),
                "Lock" => {
                    block.locks = block.locks.saturating_add(1);
                    Ok(block.ptr)
                }
                _ => Err("unsupported movable memory operation".into()),
            };
        }
        if name == "Lock" && a == 0 {
            return Ok(0);
        }
        let size = self.allocations.get(&a).copied().or_else(|| {
            if name == "ReAlloc" {
                None
            } else {
                self.global.pointer_size(a)
            }
        });
        let Some(size) = size else {
            return fail(image, 6, if name == "Flags" { INVALID } else { 0 });
        };
        match name {
            "Flags" => Ok(0),
            "Size" => Ok(size as u64),
            "Lock" => Ok(a),
            "Unlock" if local => fail(image, 158, 0),
            "Unlock" => Ok(1),
            "ReAlloc" if flags & MODIFY != 0 => {
                if local || flags & MOVEABLE == 0 {
                    Ok(a)
                } else if self.global.handles.len() >= MAX_HANDLES {
                    fail(image, 8, 0)
                } else {
                    self.new_movable(a, attributes(flags))
                }
            }
            "ReAlloc" if flags & LOCAL_DISCARDABLE != 0 => fail(image, 87, 0),
            "ReAlloc" => {
                let next = self.heap_reallocate(image, a, b, heap_flags(flags, true))?;
                if next == 0 {
                    fail(image, 8, 0)
                } else {
                    Ok(next)
                }
            }
            _ => Err("unsupported fixed memory operation".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Guest {
        sys: System,
        img: Image,
    }

    impl Guest {
        fn new() -> Self {
            let img = crate::tests::vm(&[0xc3]).image;
            Self {
                sys: System::new(&img),
                img,
            }
        }

        fn call(&mut self, op: &str, args: &[u64]) -> u64 {
            let mut cpu = Cpu::default();
            cpu.gpr[4] = self.img.stack;
            for (reg, &arg) in [1, 2, 8].into_iter().zip(args) {
                cpu.gpr[reg] = arg;
            }
            self.sys
                .call(
                    &format!("kernel32.dll!{op}"),
                    &mut cpu,
                    &mut self.img,
                    false,
                    b"",
                )
                .unwrap();
            cpu.gpr[0]
        }

        fn failure(&mut self, op: &str, args: &[u64], value: u64, error: u64) {
            self.call("SetLastError", &[1234]);
            assert_eq!(self.call(op, args), value, "{op}");
            assert_eq!(self.call("GetLastError", &[]), error, "{op}");
        }
    }

    #[test]
    fn fixed_blocks_share_the_process_heap_and_can_become_movable() {
        let mut g = Guest::new();
        let p = g.call("GlobalAlloc", &[0x40, 17]);
        assert_ne!(p, 0);
        assert_eq!(g.call("GlobalLock", &[p]), p);
        assert_eq!(g.call("GlobalUnlock", &[p]), 1);
        assert_eq!(g.call("LocalHandle", &[p]), p);
        g.failure("LocalUnlock", &[p], 0, 158);
        let heap = g.call("GetProcessHeap", &[]);
        assert_eq!(g.call("HeapSize", &[heap, 0, p]), 17);
        g.img.put64(p, 42).unwrap();
        let guard = g.call("LocalAlloc", &[0, 16]);
        g.failure("GlobalReAlloc", &[p, 4096, 0], 0, 8);
        assert_eq!(g.call("GlobalSize", &[p]), 17);
        let moved = g.call("LocalReAlloc", &[p, 4096, 0x42]);
        assert_ne!(moved, 0);
        assert_ne!(moved, p);
        assert_eq!(g.img.read64(moved), Ok(42));
        assert_eq!(g.img.read64(moved + 4088), Ok(0));
        let handle = g.call("GlobalReAlloc", &[moved, u64::MAX, 0x82]);
        assert_ne!(handle, 0);
        assert_ne!(handle, moved);
        assert_eq!(g.call("GlobalSize", &[handle]), 4096);
        let data = g.call("GlobalLock", &[handle]);
        assert_eq!(g.img.read64(data), Ok(42));
        assert_eq!(g.call("GlobalFree", &[handle]), 0);
        assert_eq!(g.call("LocalFree", &[guard]), 0);
        assert!(g.sys.allocations.is_empty());
        assert!(g.sys.global.handles.is_empty());
        assert!(g.sys.global.pointers.is_empty());
    }

    #[test]
    fn failure_preserves_locked_data_and_recycled_addresses_drop_their_handle() {
        let mut g = Guest::new();
        let h = g.call("GlobalAlloc", &[2, 0]);
        assert_ne!(h, 0);
        assert_eq!(g.call("GlobalFlags", &[h]), DISCARDED);
        g.failure("GlobalLock", &[h], 0, 157);
        assert_eq!(g.call("GlobalReAlloc", &[h, 16, 0x42]), h);
        let ptr = g.call("GlobalLock", &[h]);
        g.img.put64(ptr, 123).unwrap();
        let guard = g.call("GlobalAlloc", &[0, 64]);
        g.failure("GlobalReAlloc", &[h, 0, 2], 0, 1234);
        g.failure("GlobalReAlloc", &[h, 1024, 0], 0, 8);
        g.failure("GlobalReAlloc", &[h, u64::MAX, 2], 0, 8);
        g.failure("GlobalFree", &[ptr], ptr, 6);
        let heap = g.call("GetProcessHeap", &[]);
        assert_eq!(g.call("HeapFree", &[heap, 0, ptr]), 0);
        assert_eq!(g.call("GlobalFlags", &[h]), 1);
        assert_eq!(g.call("GlobalHandle", &[ptr]), h);
        assert_eq!(g.img.read64(ptr), Ok(123));
        assert_eq!(g.call("GlobalReAlloc", &[h, 1024, 0x42]), h);
        assert_eq!(g.call("GlobalFlags", &[h]), 1);
        g.failure("GlobalHandle", &[ptr], 0, 6);
        let recycled = g.call("LocalAlloc", &[0x40, 16]);
        assert_eq!(recycled, ptr);
        assert_eq!(g.img.read64(ptr), Ok(0));
        assert_eq!(g.call("GlobalHandle", &[recycled]), recycled);
        let active = g.call("GlobalLock", &[h]);
        assert_eq!(g.img.read64(active), Ok(123));
        assert_eq!(g.call("GlobalUnlock", &[h]), 1);
        g.failure("GlobalUnlock", &[h], 0, 0);
        g.failure("GlobalUnlock", &[h], 0, 158);
        assert_eq!(g.call("GlobalReAlloc", &[h, 0, 2]), h);
        assert_eq!(g.call("GlobalFlags", &[h]), DISCARDED);
        g.failure("GlobalHandle", &[active], 0, 6);
        for item in [h, guard, recycled] {
            assert_eq!(g.call("GlobalFree", &[item]), 0);
        }
        g.failure("GlobalFree", &[h], h, 6);
        g.failure("GlobalFlags", &[h], INVALID, 6);
        assert!(g.sys.allocations.is_empty());
        assert!(g.sys.global.handles.is_empty());
        assert!(g.sys.global.pointers.is_empty());
    }

    #[test]
    fn exhausted_heap_returns_an_error_without_losing_movable_data() {
        let mut g = Guest::new();
        let h = g.call("LocalAlloc", &[2, 8]);
        let ptr = g.call("LocalLock", &[h]);
        g.img.put64(ptr, 27).unwrap();
        g.sys.heap_end = g.sys.heap;
        g.sys.reservations.insert(0, 0x7fff_ffff_0000);
        g.failure("GlobalAlloc", &[0, 8], 0, 8);
        g.failure("LocalReAlloc", &[h, 1 << 20, 2], 0, 8);
        assert_eq!(g.call("LocalSize", &[h]), 8);
        assert_eq!(g.call("LocalHandle", &[ptr]), h);
        assert_eq!(g.img.read64(ptr), Ok(27));
        assert_eq!(g.call("LocalFree", &[h]), 0);
        assert!(g.sys.allocations.is_empty());
    }

    #[test]
    fn invalid_requests_are_reported_without_allocating_or_touching_the_guest() {
        let mut g = Guest::new();
        for family in ["Local", "Global"] {
            let alloc = format!("{family}Alloc");
            g.failure(&alloc, &[4, 17], 0, 87);
            g.failure(&alloc, &[2, u64::MAX], 0, 8);
            for op in ["Size", "Handle", "Lock", "Unlock", "ReAlloc"] {
                g.failure(&format!("{family}{op}"), &[0x12345678, 77, 0], 0, 6);
            }
            assert_eq!(g.call(&format!("{family}Free"), &[0]), 0);
        }
        assert!(g.sys.allocations.is_empty());
        assert!(g.sys.global.handles.is_empty());
    }

    #[test]
    fn zero_size_and_modify_distinguish_local_and_global_memory() {
        let mut g = Guest::new();
        let global = g.call("GlobalAlloc", &[0, 0]);
        let local = g.call("LocalAlloc", &[0, 0]);
        assert_ne!(global, 0);
        assert_ne!(local, 0);
        assert_eq!(g.call("GlobalSize", &[global]), 1);
        assert_eq!(g.call("LocalSize", &[local]), 0);
        assert_eq!(g.call("LocalLock", &[local]), local);
        assert_eq!(g.call("LocalReAlloc", &[local, 33, 0x82]), local);
        assert_eq!(g.call("LocalSize", &[local]), 0);
        g.failure("GlobalReAlloc", &[global, 17, 0x100], 0, 87);
        g.failure("GlobalHandle", &[0], 0, 87);
        g.failure("LocalLock", &[0], 0, 1234);
        assert_eq!(g.call("LocalFree", &[local]), 0);
        assert_eq!(g.call("GlobalFree", &[global]), 0);
    }

    #[test]
    fn flags_and_lock_saturation_survive_modify_discard_and_restore() {
        let mut g = Guest::new();
        let h = g.call("GlobalAlloc", &[0x2002, 64]);
        let p = g.call("GlobalLock", &[h]);
        assert_ne!(p, 0);
        assert_eq!(g.call("GlobalFlags", &[h]), 0x2001);
        assert_eq!(g.call("GlobalReAlloc", &[h, 0, 0x180]), h);
        assert_eq!(g.call("LocalFlags", &[h]), 0x2f01);
        for _ in 0..256 {
            assert_eq!(g.call("LocalLock", &[h]), p);
        }
        assert_eq!(g.call("GlobalFlags", &[h]), 0x21ff);
        g.failure("GlobalReAlloc", &[h, 0, 2], 0, 1234);
        g.failure("LocalReAlloc", &[h, 0, 2], 0, 87);
        for _ in 1..255 {
            assert_eq!(g.call("GlobalUnlock", &[h]), 1);
        }
        g.failure("LocalUnlock", &[h], 0, 0);
        g.failure("GlobalReAlloc", &[h, 0, 0], 0, 87);
        g.failure("GlobalReAlloc", &[h, 32, 0x102], 0, 87);
        assert_eq!(g.call("GlobalSize", &[h]), 64);
        assert_eq!(g.call("GlobalReAlloc", &[h, 0, 2]), h);
        assert_eq!(g.call("GlobalFlags", &[h]), 0x6100);
        g.failure("GlobalSize", &[h], 0, 1234);
        g.failure("GlobalLock", &[h], 0, 157);
        assert_eq!(g.call("GlobalReAlloc", &[h, 128, 0x42]), h);
        assert_eq!(g.call("GlobalFlags", &[h]), 0x2100);
        assert_eq!(g.call("GlobalFree", &[h]), 0);
    }

    #[test]
    fn pinned_movable_block_shrinks_and_regrows_without_overlapping_a_neighbor() {
        let mut g = Guest::new();
        let heap = g.call("GetProcessHeap", &[]);
        let h = g.call("GlobalAlloc", &[2, 256]);
        let p = g.call("GlobalLock", &[h]);
        let guard = g.call("HeapAlloc", &[heap, 0, 16]);
        g.img.put64(guard, 55).unwrap();
        g.img.put64(p, 77).unwrap();
        g.img.put64(p + 33, 88).unwrap();
        assert_eq!(g.call("HeapValidate", &[heap, 0, p]), 1);
        assert_eq!(g.call("HeapSize", &[heap, 0, p]), 256);
        assert_eq!(g.call("GlobalSize", &[p]), 256);
        assert_eq!(g.call("LocalReAlloc", &[h, 33, 0]), h);
        assert_eq!(g.call("HeapSize", &[heap, 0, p]), 33);
        g.failure("GlobalReAlloc", &[h, 257, 0x40], 0, 8);
        assert_eq!(g.call("GlobalReAlloc", &[h, 192, 0x40]), h);
        assert_eq!(g.call("GlobalHandle", &[p]), h);
        assert_eq!(g.img.read64(p), Ok(77));
        assert_eq!(g.img.read64(p + 33), Ok(0));
        assert_eq!(g.img.read64(guard), Ok(55));
        let tail = g.call("HeapAlloc", &[heap, 0, 64]);
        assert_eq!(tail, p + 192);
        assert_eq!(g.call("HeapFree", &[heap, 0, tail]), 1);
        assert_eq!(g.call("HeapFree", &[heap, 0, guard]), 1);
        assert_eq!(g.call("GlobalFree", &[h]), 0);
        assert_eq!(g.call("HeapValidate", &[heap, 0, p]), 0);
    }

    #[test]
    fn dedicated_process_allocations_release_mappings_on_move_discard_and_free() {
        let mut g = Guest::new();
        let baseline = (g.img.windows.len(), g.sys.reservations.len());
        let heap = g.call("GetProcessHeap", &[]);
        let h = g.call("GlobalAlloc", &[2, 1 << 20]);
        let p = g.call("GlobalLock", &[h]);
        g.img.put64(p, 42).unwrap();
        assert_eq!(g.call("GlobalReAlloc", &[h, 2 << 20, 2]), h);
        assert!(g.img.offset(p, 1).is_err());
        let moved = g.call("GlobalLock", &[h]);
        assert_eq!(g.img.read64(moved), Ok(42));
        assert_eq!(g.call("GlobalUnlock", &[h]), 1);
        assert_eq!(g.call("GlobalUnlock", &[h]), 0);
        assert_eq!(g.call("GlobalReAlloc", &[h, 0, 2]), h);
        assert_eq!(g.call("GlobalFree", &[h]), 0);
        for i in 1..=32 {
            let p = g.call("HeapAlloc", &[heap, 0, (1 << 20) + i * 4096]);
            assert_ne!(p, 0);
            assert_eq!(g.call("HeapFree", &[heap, 0, p]), 1);
        }
        assert_eq!((g.img.windows.len(), g.sys.reservations.len()), baseline);
    }

    #[test]
    fn movable_handle_limit_is_shared_and_recovers_without_allocating_payloads() {
        let mut g = Guest::new();
        let first = g.call("LocalAlloc", &[2, 0]);
        assert_ne!(first, 0);
        for _ in 1..65536 {
            assert_ne!(g.sys.new_movable(0, 0).unwrap(), 0);
        }
        g.failure("GlobalAlloc", &[2, 1024], 0, 8);
        g.failure("LocalAlloc", &[2, 0], 0, 8);
        assert!(g.sys.allocations.is_empty());
        assert!(g.sys.global.pointers.is_empty());
        assert_eq!(g.call("GlobalFree", &[first]), 0);
        let replacement = g.call("GlobalAlloc", &[2, 128]);
        assert_ne!(replacement, 0);
        assert_eq!(g.call("LocalSize", &[replacement]), 128);
        assert_eq!(g.call("LocalFree", &[replacement]), 0);
    }
}
