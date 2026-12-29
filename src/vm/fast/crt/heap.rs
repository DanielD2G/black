use super::super::Context;
use super::{Cpu, Handler, State};
use crate::win::heap::{
    Op,
    native::{Block, Cache, Pool},
};
use std::sync::atomic::{
    AtomicU64,
    Ordering::{AcqRel, Acquire, Relaxed, Release},
};

pub(super) fn resolve(op: &str, kernel: bool) -> Option<Handler> {
    if kernel {
        return Some(match op {
            "HeapAlloc" => heap_alloc,
            "HeapReAlloc" => heap_resize,
            "HeapSize" => heap_size,
            "HeapFree" => heap_free,
            _ => return None,
        });
    }
    if op.starts_with("_aligned_") && !*super::super::options::ALIGNED {
        return None;
    }
    Some(match Op::parse(op)? {
        Op::Alloc | Op::New => malloc,
        Op::Calloc => calloc,
        Op::Realloc => realloc,
        Op::Free | Op::AlignedFree => free,
        Op::Size | Op::AlignedSize => size,
        Op::AlignedAlloc => aligned_alloc,
        Op::AlignedRealloc => aligned_resize,
        Op::AlignedRecalloc => recalloc::<false>,
        Op::OffsetAlloc => offset_alloc,
        Op::OffsetRealloc => offset_resize,
        Op::OffsetRecalloc => recalloc::<true>,
    })
}

// The permission map, cache and metadata page are pinned for one flight.
// Reuse their checked addresses for a repeated ordinary allocation. Never
// cache ownership: a remote free or an in-place growth may have claimed it.
#[derive(Clone, Copy)]
pub(super) struct Recent {
    heap: Option<u64>,
    ptr: u64,
    size: u64,
    value: u64,
    slot: usize,
    live: usize,
    out: usize,
}

impl Recent {
    #[inline(always)]
    fn reuse(self, request: &Request) -> Option<u64> {
        if self.heap != request.heap {
            return None;
        }
        // SAFETY: prepare discards this record before replacing any view.
        let (slot, live) = unsafe {
            (
                &*(self.slot as *const AtomicU64),
                &*(self.live as *const AtomicU64),
            )
        };
        match request.action {
            Action::Resize(0, size, (16, 0), _) if size == self.size => {
                slot.compare_exchange(self.ptr, 0, Acquire, Relaxed).ok()?;
                unsafe { (self.out as *mut u8).write_bytes(0, size as usize) };
                live.store(self.value, Release);
                Some(self.ptr)
            }
            Action::Free(ptr) if ptr == self.ptr && slot.load(Relaxed) == 0 => {
                live.compare_exchange(self.value, 0, AcqRel, Acquire).ok()?;
                slot.store(ptr, Release);
                Some(request.heap.is_some() as u64)
            }
            _ => None,
        }
    }
}

impl State {
    #[inline(always)]
    fn run(&self, ctx: &Context, request: Request) -> Option<u64> {
        if let Some(recent) = self.recent.get()
            && let Some(result) = recent.reuse(&request)
        {
            return Some(result);
        }
        let pool = self.pool.as_deref()?;
        let (pool, cache) = match request.heap {
            Some(heap) if heap != pool.handle => self.private.get(heap)?,
            _ => (pool, self.cache.as_ref()),
        };
        match request.action {
            Action::Size(ptr) => Some(pool.get(ptr)?.size),
            Action::Free(0) => Some(request.heap.is_some() as u64),
            Action::Free(ptr) => {
                pool.recycle(ptr, cache)?;
                Some(request.heap.is_some() as u64)
            }
            Action::Resize(ptr, size, align, flags) => {
                self.resize((cache, pool), ctx, request.heap, (ptr, size), align, flags)
            }
        }
    }

    #[inline(always)]
    fn resize(
        &self,
        (cache, pool): (&Cache, &Pool),
        ctx: &Context,
        heap: Option<u64>,
        (ptr, size): (u64, u64),
        (align, offset): (u64, u64),
        flags: u32,
    ) -> Option<u64> {
        let mut next = Block::new(size, align, offset)?;
        let old = if ptr == 0 { None } else { Some(pool.get(ptr)?) };
        if let Some(block) = old {
            next.place(block.base, align, offset);
            if block.class() == next.class() && (next.addr() == ptr || flags & 16 == 0) {
                let out = ctx.write(next.base, next.bytes as usize)?;
                let len = block.size.min(size) as usize;
                let src = if next.addr() != ptr {
                    Some(ctx.read(ptr, len)?)
                } else {
                    None
                };
                if !pool.claim(block) {
                    return None;
                }
                // A changed offset may move the payload within the same
                // backing. Copy overlapping data before clearing the padding.
                let start = (next.addr() - next.base) as usize;
                unsafe {
                    if let Some(src) = src {
                        std::ptr::copy(src, out.add(start), len);
                        out.write_bytes(0, start);
                        out.add(start + len)
                            .write_bytes(0, next.bytes as usize - start - len);
                    } else if flags & 8 != 0 && size > block.size {
                        out.add(start + len).write_bytes(0, size as usize - len);
                    }
                }
                pool.put(next);
                return Some(next.addr());
            }
            if flags & 16 != 0 {
                return None;
            }
        }
        // Validate both views before consuming a cached block. Only this
        // thread may refill its own slot. A slow in-place growth can drain it.
        let slot = cache.slot(next.class())?;
        let base = match slot.load(Acquire) {
            0 => pool.refill(next.class(), cache)?,
            base => base,
        };
        next.place(base, align, offset);
        let out = ctx.write(next.base, next.bytes as usize)?;
        let copy = if let Some(block) = old {
            let len = block.size.min(size) as usize;
            let src = ctx.read(ptr, len)?;
            let old_slot = cache.slot(block.class())?;
            if old_slot.load(Relaxed) != 0 && !pool.make_room(block.class(), old_slot) {
                return None;
            }
            Some((src, len, block, old_slot))
        } else {
            None
        };
        if slot.swap(0, Acquire) == 0 {
            return None;
        }
        if let Some((_, _, block, _)) = copy
            && !pool.claim(block)
        {
            slot.store(next.base, Release);
            return None;
        }
        // Match System::alloc, which also clears recycled backing/padding.
        unsafe {
            out.write_bytes(0, next.bytes as usize);
            if let Some((src, len, block, old_slot)) = copy {
                std::ptr::copy(src, out.add((next.addr() - next.base) as usize), len);
                old_slot.store(block.base, Release);
            }
        }
        let live = pool.put(next);
        if ptr == 0 && align == 16 && offset == 0 {
            self.recent.set(Some(Recent {
                heap,
                ptr: next.base,
                size,
                value: next.pack(),
                slot: std::ptr::from_ref(slot) as usize,
                live: std::ptr::from_ref(live) as usize,
                out: out as usize,
            }));
        }
        Some(next.addr())
    }
}

enum Action {
    Free(u64),
    Size(u64),
    Resize(u64, u64, (u64, u64), u32),
}
struct Request {
    heap: Option<u64>,
    action: Action,
}

#[inline(always)]
fn handle(cpu: &mut Cpu, heap: Option<u64>, action: Action) -> u32 {
    // SAFETY: pinned per-thread state is borrowed only during this JIT flight.
    let Some(state) = (unsafe { (cpu.fast.crt as *const State).as_ref() }) else {
        return 1;
    };
    let Some(result) = state.run(&cpu.fast, Request { heap, action }) else {
        return 1;
    };
    cpu.gpr[0] = result;
    0
}

extern "C" fn heap_alloc(cpu: &mut Cpu) -> u32 {
    let heap = cpu.gpr[1];
    let size = cpu.gpr[8];
    let status = handle(cpu, Some(heap), Action::Resize(0, size, (16, 0), 0));
    if status == 0 && cpu.fast.solo && cpu.jit.sites == 0 && matches!(size, 16 | 32 | 48 | 64) {
        // A successful handle pins this state, and the allocation has
        // validated write permissions and code watches for exactly size.
        let state = unsafe { &*(cpu.fast.crt as *const State) };
        let ptr = cpu.gpr[0];
        if let Some(pool) = state.pool.as_ref().filter(|p| p.handle == heap)
            && let Some(cache) = state.cache.slot(size)
            && let Some(live) = pool.live_slot(ptr)
        {
            cpu.jit.heap = [
                heap,
                ptr,
                size,
                live.load(Acquire),
                cache.as_ptr() as u64,
                live.as_ptr() as u64,
            ];
        }
    }
    status
}
extern "C" fn heap_resize(cpu: &mut Cpu) -> u32 {
    if cpu.gpr[8] == 0 {
        return 1;
    }
    handle(
        cpu,
        Some(cpu.gpr[1]),
        Action::Resize(cpu.gpr[8], cpu.gpr[9], (16, 0), cpu.gpr[2] as u32),
    )
}
extern "C" fn heap_free(cpu: &mut Cpu) -> u32 {
    handle(cpu, Some(cpu.gpr[1]), Action::Free(cpu.gpr[8]))
}
extern "C" fn heap_size(cpu: &mut Cpu) -> u32 {
    handle(cpu, Some(cpu.gpr[1]), Action::Size(cpu.gpr[8]))
}
extern "C" fn malloc(cpu: &mut Cpu) -> u32 {
    handle(cpu, None, Action::Resize(0, cpu.gpr[1], (16, 0), 0))
}
extern "C" fn calloc(cpu: &mut Cpu) -> u32 {
    let Some(n) = cpu.gpr[1].checked_mul(cpu.gpr[2]) else {
        return 1;
    };
    handle(cpu, None, Action::Resize(0, n, (16, 0), 0))
}
extern "C" fn free(cpu: &mut Cpu) -> u32 {
    handle(cpu, None, Action::Free(cpu.gpr[1]))
}
extern "C" fn size(cpu: &mut Cpu) -> u32 {
    handle(cpu, None, Action::Size(cpu.gpr[1]))
}
extern "C" fn aligned_alloc(cpu: &mut Cpu) -> u32 {
    handle(cpu, None, Action::Resize(0, cpu.gpr[1], (cpu.gpr[2], 0), 0))
}
extern "C" fn offset_alloc(cpu: &mut Cpu) -> u32 {
    handle(
        cpu,
        None,
        Action::Resize(0, cpu.gpr[1], (cpu.gpr[2], cpu.gpr[8]), 0),
    )
}
extern "C" fn realloc(cpu: &mut Cpu) -> u32 {
    resize(cpu, cpu.gpr[2], (16, 0), 0)
}
extern "C" fn aligned_resize(cpu: &mut Cpu) -> u32 {
    resize(cpu, cpu.gpr[2], (cpu.gpr[8], 0), 0)
}
extern "C" fn offset_resize(cpu: &mut Cpu) -> u32 {
    resize(cpu, cpu.gpr[2], (cpu.gpr[8], cpu.gpr[9]), 0)
}
extern "C" fn recalloc<const OFFSET: bool>(cpu: &mut Cpu) -> u32 {
    let Some(n) = cpu.gpr[2].checked_mul(cpu.gpr[8]) else {
        return 1;
    };
    let offset = if OFFSET {
        let Some(p) = cpu.gpr[4].checked_add(40).and_then(|a| cpu.fast.read(a, 8)) else {
            return 1;
        };
        unsafe { p.cast::<u64>().read_unaligned() }
    } else {
        0
    };
    resize(cpu, n, (cpu.gpr[9], offset), 8)
}
fn resize(cpu: &mut Cpu, n: u64, align: (u64, u64), flags: u32) -> u32 {
    if cpu.gpr[1] != 0 && n == 0 {
        return free(cpu);
    }
    handle(cpu, None, Action::Resize(cpu.gpr[1], n, align, flags))
}
