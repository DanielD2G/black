//! Precise side exits from translated guest memory accesses.
#![cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
#[cfg(target_os = "macos")]
pub(crate) use super::watch::StoreMap;
use super::{Cpu, Dispatch};
mod crash;
#[cfg(any(test, all(target_os = "android", feature = "apk")))]
mod probe;
mod thread;
use std::ffi::c_void;
use std::num::NonZeroU32;
use std::ptr;
use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering::SeqCst};
use std::sync::{Mutex, Once, OnceLock};

#[derive(Clone, Copy, Debug)]
pub(crate) struct FaultSite {
    pub word: usize,
    pub ip: u64,
    pub completed: u64,
    /// What tier two has yet to add to the register of RSP.
    pub stack: i32,
}

/// Where a published tier-two region keeps RSP, see jit2::physical.
const RSP: usize = 20;

/// What an x87 region holds in registers at the site on this word. The stub
/// behind the exit takes it in x1..x3, see arm::x87::region.
pub(crate) type Held = (usize, [u64; 3]);

// A worker can enter a translation published by another host thread.
// Writers serialize removal. Signal readers follow immutable nodes. Retain
// each unlinked node until all readers that could have seen it have left.
struct Bucket {
    head: AtomicPtr<Chunk>,
    readers: AtomicUsize,
}

fn bucket(pc: usize) -> &'static Bucket {
    static TABLE: [Bucket; 4096] = [const {
        Bucket {
            head: AtomicPtr::new(ptr::null_mut()),
            readers: AtomicUsize::new(0),
        }
    }; 4096];
    &TABLE[(pc >> 14) & 4095]
}

// Publication splits code at every 16 KiB boundary. Keep just the offset
// in that bucket and reserve one count for the speculative side exit.
#[derive(Clone, Copy)]
struct Recovery {
    count: u64,
    stack: i32,
    ip: u64,
}

impl Recovery {
    fn completed(self) -> u64 {
        self.count.wrapping_sub(1)
    }
}

use std::sync::atomic::{
    AtomicU8,
    Ordering::{Acquire, Relaxed, Release},
};

// A writer appends records from one 16 KiB page, then releases the new end.
// Only the first byte of a record changes later, to retire it. A signal
// never waits for the writer.
struct Chunk {
    // Immutable even after the first record retires.
    base_ip: u64,
    page: usize,
    next: AtomicPtr<Chunk>,
    slot: NonZeroU32,
    end: AtomicUsize,
    data: Box<[AtomicU8]>,
}

// Only writers need the slot number. Signal readers still walk the stable
// chunk pointers in the bucket, even while the slot table grows.
static WRITERS: Mutex<Writers> = Mutex::new(Writers {
    slots: Vec::new(),
    free: None,
    live: 0,
});
static BYTES: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn bytes() -> usize {
    BYTES.load(Relaxed)
}

// One slot per chunk, not per record. A registration keeps its slot alive
// until it retires the last record. Multi-page registrations own their parts.
pub(crate) struct Registration {
    slot: NonZeroU32,
    index: u32,
}

enum Slot {
    Free(Option<NonZeroU32>),
    Chunk { ptr: AtomicPtr<Chunk>, records: u32 },
    Parts(Box<[Registration]>),
}

struct Writers {
    slots: Vec<Slot>,
    free: Option<NonZeroU32>,
    live: usize,
}

impl Writers {
    fn insert(&mut self, make: impl FnOnce(NonZeroU32) -> Slot) -> NonZeroU32 {
        let id = self.free.unwrap_or_else(|| {
            let n = u32::try_from(self.slots.len() + 1).expect("too many fault record chunks");
            NonZeroU32::new(n).unwrap()
        });
        let value = make(id);
        if self.free.is_some() {
            let slot = &mut self.slots[id.get() as usize - 1];
            let Slot::Free(next) = *slot else {
                unreachable!()
            };
            self.free = next;
            *slot = value;
        } else {
            let cap = self.slots.capacity();
            self.slots.push(value);
            if cap != self.slots.capacity() {
                BYTES.fetch_add((self.slots.capacity() - cap) * size_of::<Slot>(), Relaxed);
            }
        }
        self.live += 1;
        id
    }

    fn remove(&mut self, id: NonZeroU32) -> Slot {
        let slot = &mut self.slots[id.get() as usize - 1];
        let old = std::mem::replace(slot, Slot::Free(self.free));
        self.free = Some(id);
        self.live -= 1;
        if self.live == 0 {
            BYTES.fetch_sub(self.slots.capacity() * size_of::<Slot>(), Relaxed);
            self.slots = Vec::new();
            self.free = None;
        }
        old
    }
}

// The tag may be cleared while a reader skips this record. Its length
// therefore lives in a separate, immutable byte (zero introduces a u32).
const TIER2: u8 = 2;
const CONTINUES: u8 = 4;
const HAS_HELD: u8 = 8;
const EXIT_FIRST: u8 = 16;
const EXIT_LAST: u8 = 32;
const IP16: u8 = 64;
const IP32: u8 = 128;
// Long length, two offsets in the page, full guest address.
const HEADER: usize = 6 + 4 + 8;

impl Chunk {
    fn record<'a>(
        &self,
        mut tag: u8,
        span: std::ops::Range<usize>,
        ip: u64,
        data: &'a mut [u8],
    ) -> &'a [u8] {
        // Nearby translations usually belong to the same module. Only
        // write the low bytes that differ from the first IP in the chunk.
        let diff = ip ^ self.base_ip;
        let width = if diff <= u16::MAX as u64 {
            tag |= IP16;
            2
        } else if diff <= u32::MAX as u64 {
            tag |= IP32;
            4
        } else {
            8
        };
        let from = HEADER - width - 4;
        data[from..from + 2].copy_from_slice(&((span.start - self.page) as u16).to_le_bytes());
        data[from + 2..from + 4].copy_from_slice(&((span.end - self.page) as u16).to_le_bytes());
        data[from + 4..HEADER].copy_from_slice(&diff.to_le_bytes()[..width]);
        if let Ok(len) = u8::try_from(data.len() - from + 2) {
            data[from - 2] = tag;
            data[from - 1] = len;
            &data[from - 2..]
        } else {
            let len = u32::try_from(data.len() - from + 6).unwrap();
            data[from - 6] = tag;
            data[from - 5] = 0;
            data[from - 4..from].copy_from_slice(&len.to_le_bytes());
            &data[from - 6..]
        }
    }
}

impl Registration {
    fn append(
        page: usize,
        tag: u8,
        span: std::ops::Range<usize>,
        ip: u64,
        data: &mut [u8],
    ) -> Self {
        let mut writers = WRITERS.lock().unwrap();
        let head = &bucket(page).head;
        let mut node = head.load(SeqCst);
        let len = data.len();
        // Size for the widest header before choosing the base IP.
        // Only inspect the newest chunk. Pages are filled sequentially.
        let at = match unsafe { node.as_ref() } {
            Some(c) if c.page == page && c.end.load(Relaxed) + len <= c.data.len() => {
                c.end.load(Relaxed)
            }
            _ => {
                writers.insert(|slot| {
                    node = Box::into_raw(Box::new(Chunk {
                        slot,
                        base_ip: ip,
                        page,
                        next: AtomicPtr::new(node),
                        end: AtomicUsize::new(0),
                        data: unsafe {
                            Box::<[AtomicU8]>::new_zeroed_slice(len.max(1024)).assume_init()
                        },
                    }));
                    Slot::Chunk {
                        ptr: AtomicPtr::new(node),
                        records: 0,
                    }
                });
                BYTES.fetch_add(size_of::<Chunk>() + len.max(1024), Relaxed);
                head.store(node, SeqCst);
                0
            }
        };
        let c = unsafe { &*node };
        let bytes = c.record(tag, span, ip, data);
        let len = bytes.len();
        for (dst, &byte) in c.data[at..at + len].iter().zip(bytes) {
            dst.store(byte, Relaxed);
        }
        let Slot::Chunk { records, .. } = &mut writers.slots[c.slot.get() as usize - 1] else {
            unreachable!()
        };
        *records += 1;
        c.end.store(at + len, Release);
        Self {
            slot: c.slot,
            index: at as u32,
        }
    }

    #[cfg(test)]
    fn shares_storage(&self, other: &Self) -> bool {
        self.slot == other.slot
    }

    pub(super) fn new(
        publication: usize,
        offset: usize,
        exit: usize,
        ip: u64,
        mut sites: Vec<FaultSite>,
    ) -> Self {
        sites.sort_unstable_by_key(|site| site.word);
        let range = publication + offset * 4..publication + (exit + 1) * 4;
        Self::publish(
            publication,
            publication + exit * 4,
            &sites,
            &[],
            false,
            range,
            ip,
        )
    }

    fn publish(
        publication: usize,
        exit: usize,
        sites: &[FaultSite],
        held: &[Held],
        tier2: bool,
        range: std::ops::Range<usize>,
        ip: u64,
    ) -> Self {
        let part = |page: usize| {
            let span = range.start.max(page)..range.end.min(page + 16384);
            let before = |pc| sites.partition_point(|s| publication + 4 * s.word < pc);
            let ahead = |pc| held.partition_point(|h| publication + 4 * h.0 < pc);
            let held = &held[ahead(span.start)..ahead(span.end)];
            let sites = &sites[before(span.start)..before(span.end)];
            let mut data = Vec::with_capacity(24 + 5 * sites.len());
            let mut tag = if tier2 { TIER2 } else { 1 };
            // Fill the header backwards once we know the chunk's base IP.
            data.extend([0; HEADER]);
            if span.start != range.start {
                tag |= CONTINUES;
                put(&mut data, (span.start - range.start) as u64);
            }
            if exit == span.start {
                tag |= EXIT_FIRST;
            } else if exit.wrapping_add(4) == span.end {
                tag |= EXIT_LAST;
            } else {
                put(&mut data, signed(exit.wrapping_sub(span.start) as u64));
            }
            if !held.is_empty() {
                tag |= HAS_HELD;
                put(&mut data, held.len() as u64);
            }
            for &(word, values) in held {
                put(&mut data, (publication + word * 4 - page) as u64);
                for value in values {
                    put(&mut data, value);
                }
            }
            let mut prev = (span.start, ip);
            for s in sites {
                let pc = publication + 4 * s.word;
                // Most accesses are a few words apart, in the same or
                // next guest instruction. A zero count is a retry.
                let words = (pc - prev.0) / 4;
                let delta = s.ip.wrapping_sub(prev.1);
                let count = s.completed.wrapping_add(1);
                if words < 32
                    && delta < 16
                    && count < 16
                    && s.stack & 7 == 0
                    && (-16..=8).contains(&s.stack)
                {
                    // Low bit clear, then 5 bits of distance and 2 of
                    // stack adjustment in units of eight bytes, biased by 2.
                    let stack = (s.stack / 8 + 2) as u8;
                    data.push((words as u8) << 1 | stack << 6);
                    data.push(delta as u8 | (count as u8) << 4);
                } else {
                    // A full record starts with an odd varint. The
                    // distance is bounded by the 16 KiB page.
                    put(&mut data, (words as u64) << 1 | 1);
                    put(&mut data, signed(delta));
                    put(&mut data, count);
                    put(&mut data, signed(s.stack as u64));
                }
                prev = (pc, s.ip);
            }
            Self::append(page, tag, span, ip, &mut data)
        };
        let start = range.start & !16383;
        if !range.is_empty() && range.end - start <= 16384 {
            return part(start);
        }
        let parts: Box<[Registration]> = (start..range.end).step_by(16384).map(part).collect();
        BYTES.fetch_add(size_of_val(&*parts), Relaxed);
        let slot = WRITERS.lock().unwrap().insert(|_| Slot::Parts(parts));
        Self { slot, index: 0 }
    }
}

fn signed(value: u64) -> u64 {
    (value << 1) ^ ((value as i64 >> 63) as u64)
}

fn put(data: &mut Vec<u8>, mut value: u64) {
    while value >= 128 {
        data.push(value as u8 | 128);
        value >>= 7;
    }
    data.push(value as u8);
}

impl Drop for Registration {
    fn drop(&mut self) {
        let mut writers = WRITERS.lock().unwrap();
        let slot = &mut writers.slots[self.slot.get() as usize - 1];
        let (chunk, last) = match slot {
            Slot::Chunk { ptr, records } => {
                *records -= 1;
                (*ptr.get_mut(), *records == 0)
            }
            Slot::Parts(_) => {
                let Slot::Parts(parts) = writers.remove(self.slot) else {
                    unreachable!()
                };
                // Each part reenters this lock.
                drop(writers);
                BYTES.fetch_sub(size_of_val(&*parts), Relaxed);
                drop(parts);
                return;
            }
            Slot::Free(_) => unreachable!(),
        };
        // The slot remains occupied until the last record has been retired
        // and all signal readers have left the bucket.
        let c = unsafe { &*chunk };
        c.data[self.index as usize].store(0, Release);
        if !last {
            return;
        }
        let bucket = bucket(c.page);
        let mut link = &bucket.head;
        while link.load(SeqCst) != chunk {
            link = unsafe { &(*link.load(SeqCst)).next };
        }
        link.store(c.next.load(SeqCst), SeqCst);
        while bucket.readers.load(SeqCst) != 0 {
            std::hint::spin_loop();
        }
        BYTES.fetch_sub(size_of::<Chunk>() + c.data.len(), Relaxed);
        writers.remove(self.slot);
        unsafe { drop(Box::from_raw(chunk)) }
    }
}

struct Cursor<'a>(&'a [AtomicU8]);

impl Cursor<'_> {
    fn take<const N: usize>(&mut self) -> [u8; N] {
        let (bytes, rest) = self.0.split_at(N);
        self.0 = rest;
        std::array::from_fn(|i| bytes[i].load(Relaxed))
    }

    fn get(&mut self) -> u64 {
        let mut value = 0;
        let mut shift = 0;
        loop {
            let byte = self.0[0].load(Relaxed);
            self.0 = &self.0[1..];
            value |= u64::from(byte & 127) << shift;
            if byte < 128 {
                return value;
            }
            shift += 7;
        }
    }

    fn delta(&mut self) -> u64 {
        let n = self.get();
        (n >> 1) ^ 0u64.wrapping_sub(n & 1)
    }
}

impl Chunk {
    fn find(&self, pc: usize) -> Option<Location> {
        let mut data = &self.data[..self.end.load(Acquire)];
        while !data.is_empty() {
            let tag = data[0].load(Acquire);
            let short = data[1].load(Relaxed);
            let (len, header) = if short == 0 {
                let bytes = std::array::from_fn(|i| data[2 + i].load(Relaxed));
                (u32::from_le_bytes(bytes) as usize, 6)
            } else {
                (short as usize, 2)
            };
            let (record, tail) = data.split_at(len);
            data = tail;
            if tag == 0 {
                continue;
            }
            let pos = |at: usize| {
                self.page
                    + u16::from_le_bytes([record[at].load(Relaxed), record[at + 1].load(Relaxed)])
                        as usize
            };
            let (from, to) = (pos(header), pos(header + 2));
            if !(from..to).contains(&pc) {
                continue;
            }
            let mut cursor = Cursor(&record[header + 4..]);
            let diff = if tag & IP16 != 0 {
                u16::from_le_bytes(cursor.take()) as u64
            } else if tag & IP32 != 0 {
                u32::from_le_bytes(cursor.take()) as u64
            } else {
                u64::from_le_bytes(cursor.take())
            };
            let ip = self.base_ip ^ diff;
            let block = if tag & CONTINUES != 0 {
                from - cursor.get() as usize
            } else {
                from
            };
            let exit = if tag & EXIT_FIRST != 0 {
                from
            } else if tag & EXIT_LAST != 0 {
                to.wrapping_sub(4)
            } else {
                from.wrapping_add(cursor.delta() as usize)
            };
            let mut held = None;
            let count = if tag & HAS_HELD != 0 { cursor.get() } else { 0 };
            for _ in 0..count {
                let at = self.page + cursor.get() as usize;
                let values = std::array::from_fn(|_| cursor.get());
                if at == pc {
                    held = Some(values)
                }
            }
            let (mut at, mut guest) = (from, ip);
            let mut site = None;
            while !cursor.0.is_empty() {
                let first = cursor.0[0].load(Relaxed);
                let (count, stack) = if first & 1 == 0 {
                    at += usize::from((first >> 1) & 31) * 4;
                    let second = cursor.0[1].load(Relaxed);
                    cursor.0 = &cursor.0[2..];
                    guest = guest.wrapping_add(u64::from(second & 15));
                    (u64::from(second >> 4), (i32::from(first >> 6) - 2) * 8)
                } else {
                    at += (cursor.get() as usize >> 1) * 4;
                    guest = guest.wrapping_add(cursor.delta());
                    (cursor.get(), cursor.delta() as i32)
                };
                if at > pc {
                    break;
                }
                if at == pc {
                    site = Some(Recovery {
                        ip: guest,
                        count,
                        stack,
                    });
                }
            }
            return Some(Location {
                site,
                held,
                exit,
                tier2: tag & TIER2 != 0,
                ip,
                block,
                #[cfg(target_os = "macos")]
                fallthrough: to - pc > 4,
            });
        }
        None
    }
}

struct Location {
    site: Option<Recovery>,
    held: Option<[u64; 3]>,
    #[cfg(target_os = "macos")]
    fallthrough: bool,
    exit: usize,
    tier2: bool,
    ip: u64,
    block: usize,
}

fn lookup(pc: usize) -> Option<Location> {
    let bucket = bucket(pc);
    bucket.readers.fetch_add(1, SeqCst);
    let mut link = bucket.head.load(SeqCst);
    let mut found = None;
    while let Some(c) = unsafe { link.as_ref() } {
        if c.page == pc & !16383
            && pc.is_multiple_of(4)
            && let Some(loc) = c.find(pc)
        {
            found = Some(loc);
            break;
        }
        link = c.next.load(SeqCst);
    }
    bucket.readers.fetch_sub(1, SeqCst);
    found
}

/// Signal-safe: the guest block and tier of a translated host PC.
pub(crate) fn translated(pc: usize) -> Option<(u64, bool)> {
    lookup(pc & !3).map(|loc| (loc.ip, loc.tier2))
}

/// Signal-safe: the guest thread running on this pthread, or 0.
pub(crate) fn guest_thread() -> u32 {
    thread::interrupted().map_or(0, |slot| {
        slot.tid.load(std::sync::atomic::Ordering::Relaxed)
    })
}

pub(crate) fn install() {
    thread::current();
}

#[allow(dead_code)]
pub(crate) fn set_guest_tid(tid: u32) {
    let slot = thread::current();
    // An in-flight pthread may already have swapped its image for the placeholder.
    if tid != 0 {
        slot.tid.store(tid, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Register a tier-two publication until its owner is retired. Both addresses
/// are absolute. Word indices are relative to entry. The local exit stub
/// spills the intact tier-two register file and retries x0 in tier one.
#[allow(dead_code)]
pub(crate) fn register(entry: usize, exit: usize, sites: &[FaultSite]) -> Registration {
    install();
    assert!(sites.windows(2).all(|s| s[0].word < s[1].word));
    let end = sites.last().map_or(entry, |s| entry + (s.word + 1) * 4);
    Registration::publish(
        entry,
        exit,
        sites,
        &[],
        true,
        entry..end,
        sites.first().map_or(0, |s| s.ip),
    )
}

/// The exit stub may lie in another part of the publication.
/// Both publish the entire executable range for crash attribution.
#[allow(dead_code)]
pub(crate) fn register_region(
    entry: usize,
    exit: usize,
    span: std::ops::Range<usize>,
    ip: u64,
    sites: &[FaultSite],
    held: &[Held],
) -> Registration {
    install();
    assert!(span.contains(&entry));
    assert!(sites.windows(2).all(|s| s[0].word < s[1].word));
    assert!(held.windows(2).all(|h| h[0].0 < h[1].0));
    Registration::publish(entry, exit, sites, held, true, span, ip)
}

/// An acquire or release access which leaves its 16-byte granule.
fn crosses(word: u32, addr: usize) -> bool {
    let size = 1 << (word >> 30);
    let ordered = matches!(word & 0x3fff_fc00, 0x38bf_c000 | 0x08df_fc00 | 0x089f_fc00)
        || word & 0x3f20_0c00 == 0x1900_0000;
    ordered && (addr & 15) + size > 16
}

/// Whether a generated memory instruction writes. Bit 22 tells a load from a
/// store in most of them.
fn writes(opcode: u32) -> bool {
    // LDAPR looks like an update, whose bit 22 only orders its load.
    if opcode & 0x3fff_fc00 == 0x38bf_c000 {
        return false;
    }
    // STLUR and the forms of LDAPUR, where signed loads have bit 23.
    if opcode & 0x3f20_0c00 == 0x1900_0000 {
        return opcode & 0x00c0_0000 == 0;
    }
    opcode & 0x3f20_0c00 == 0x3820_0000
        || opcode & 0x3f20_7c00 == 0x0820_7c00
        // Integer loads with a sign have bit 23 too.
        || opcode & (1 << 22) == 0 && opcode & 0x3e80_0000 != 0x3880_0000
}

struct Frame {
    cpu: *mut Cpu,
    dispatch: *const Dispatch,
    memory: *mut u8,
    #[cfg(target_os = "macos")]
    stores: *const StoreMap,
}

impl Frame {
    // A registered scalar STR [x27, Xm] has no writeback, flags, or other
    // effects. Only advance to its registered fallthrough after reproducing
    // the complete store through the alias. All other faults take the normal
    // side exit, including unaligned, exclusive and speculative operations.
    #[cfg(target_os = "macos")]
    unsafe fn retry_store(&self, pc: u64, x: &[u64], addr: usize, tier2: bool) -> bool {
        if x[27] != self.memory as u64
            || tier2 != self.dispatch.is_null()
            || x[if tier2 { 28 } else { 0 }] != self.cpu as u64
            || (!tier2 && x[4] != self.dispatch as u64)
        {
            return false;
        }
        let Some(map) = (unsafe { self.stores.as_ref() }) else {
            return false;
        };
        let word = unsafe { (pc as *const u32).read() };
        if word & 0x3fe0_ffe0 != 0x3820_6b60 {
            return false;
        }
        let Some(&va) = x.get(((word >> 16) & 31) as usize) else {
            return false;
        };
        if addr.checked_sub(self.memory as usize) != Some(va as usize) {
            return false;
        }
        let value = match word & 31 {
            31 => 0,
            reg => match x.get(reg as usize) {
                Some(&v) => v,
                None => return false,
            },
        };
        map.store(va as usize, 1 << (word >> 30), value)
    }

    // Called exclusively by the interrupted thread while the assembly owns
    // Cpu. No VM borrows, allocation or locks here.
    unsafe fn handle(
        &self,
        pc: &mut u64,
        x: &mut [u64],
        addr: usize,
        site: Recovery,
        exit: usize,
    ) -> bool {
        if x[0] != self.cpu as u64 || x[4] != self.dispatch as u64 || x[27] != self.memory as u64 {
            return false;
        }
        // A speculative probe branches to its scalar path with all state intact.
        if site.completed() == u64::MAX {
            *pc = pc.wrapping_add(site.ip.wrapping_mul(4));
            return true;
        }
        let write = writes(unsafe { (*pc as *const u32).read() });
        let va = addr.wrapping_sub(self.memory as usize);
        unsafe {
            (*self.cpu).fault = x[12];
            (*self.cpu).fault_address = va as u64;
            (*self.cpu).fault_write = write;
            (*self.cpu).completed = site.completed();
            (*self.cpu).trap = 1;
        }
        x[0] = site.ip;
        *pc = exit as u64;
        true
    }
}

pub(crate) fn run<T>(
    cpu: *mut Cpu,
    dispatch: *const Dispatch,
    memory: *mut u8,
    #[cfg(target_os = "macos")] stores: *const StoreMap,
    tid: u32,
    invoke: impl FnOnce() -> T,
) -> T {
    let slot = thread::current();
    let frame = Frame {
        cpu,
        dispatch,
        memory,
        #[cfg(target_os = "macos")]
        stores,
    };
    use std::sync::atomic::Ordering::{Acquire, Relaxed, Release};
    struct Reset(&'static thread::Slot, *mut Frame, u32);
    impl Drop for Reset {
        fn drop(&mut self) {
            self.0.active.store(self.1, Release);
            self.0.tid.store(self.2, Relaxed);
        }
    }
    let _reset = Reset(slot, slot.active.load(Acquire), slot.tid.load(Relaxed));
    // The parallel dispatcher swaps image.tid for an empty slot before
    // preparing the invocation. Retain the registered pthread id in that case.
    if tid != 0 {
        slot.tid.store(tid, Relaxed);
    }
    slot.active.store(ptr::from_ref(&frame).cast_mut(), Release);
    invoke()
}

struct Stack {
    bytes: Box<[u8]>,
    prior: libc::stack_t,
}

const SIGNALS: [i32; 7] = [
    libc::SIGSEGV,
    libc::SIGBUS,
    libc::SIGILL,
    libc::SIGFPE,
    libc::SIGTRAP,
    libc::SIGABRT,
    libc::SIGSYS,
];
static PREVIOUS: OnceLock<[libc::sigaction; SIGNALS.len()]> = OnceLock::new();

impl Stack {
    fn install() -> Option<Self> {
        static INSTALL: Once = Once::new();
        unsafe {
            let mut prior = std::mem::zeroed::<libc::stack_t>();
            assert_eq!(libc::sigaltstack(ptr::null(), &mut prior), 0);
            let stack = if prior.ss_flags & libc::SS_DISABLE != 0 || prior.ss_size < libc::SIGSTKSZ
            {
                let mut bytes = vec![0; libc::SIGSTKSZ.max(64 * 1024)].into_boxed_slice();
                let alt = libc::stack_t {
                    ss_sp: bytes.as_mut_ptr().cast(),
                    ss_size: bytes.len(),
                    ss_flags: 0,
                };
                assert_eq!(libc::sigaltstack(&alt, ptr::null_mut()), 0);
                Some(Self { bytes, prior })
            } else {
                None
            };
            INSTALL.call_once(|| {
                crash::prepare();
                // Use the public sigaction interposed by ART's sigchain.
                // Never replace the kernel handler behind its back.
                let prior = PREVIOUS.get_or_init(|| {
                    SIGNALS.map(|sig| {
                        let mut old = std::mem::zeroed();
                        assert_eq!(libc::sigaction(sig, ptr::null(), &mut old), 0);
                        old
                    })
                });
                for (sig, old) in SIGNALS.into_iter().zip(prior) {
                    let mut action: libc::sigaction = std::mem::zeroed();
                    action.sa_mask = old.sa_mask;
                    action.sa_flags = libc::SA_SIGINFO
                        | libc::SA_ONSTACK
                        | (old.sa_flags & (libc::SA_RESTART | libc::SA_NODEFER));
                    action.sa_sigaction = handler as *const () as usize;
                    assert_eq!(libc::sigaction(sig, &action, ptr::null_mut()), 0);
                }
            });
            stack
        }
    }
}

impl Drop for Stack {
    fn drop(&mut self) {
        unsafe {
            let mut current: libc::stack_t = std::mem::zeroed();
            if libc::sigaltstack(ptr::null(), &mut current) != 0
                || (current.ss_sp == self.bytes.as_mut_ptr().cast()
                    && libc::sigaltstack(&self.prior, ptr::null_mut()) != 0)
            {
                // Never leave a kernel-registered stack pointing at freed storage.
                Box::leak(std::mem::take(&mut self.bytes));
            }
        }
    }
}

unsafe extern "C" fn handler(sig: i32, info: *mut libc::siginfo_t, raw: *mut c_void) {
    unsafe {
        if !raw.is_null() && !info.is_null() {
            let ctx = &mut *raw.cast::<libc::ucontext_t>();
            #[cfg(target_vendor = "apple")]
            let (pc, x, sp) = {
                let state = &mut (*ctx.uc_mcontext).__ss;
                (&mut state.__pc, &mut state.__x, state.__sp)
            };
            #[cfg(not(target_vendor = "apple"))]
            let (pc, x, sp) = (
                &mut ctx.uc_mcontext.pc,
                &mut ctx.uc_mcontext.regs,
                ctx.uc_mcontext.sp,
            );
            if let Some(loc) = lookup(*pc as usize)
                && let Some(slot) = thread::interrupted()
            {
                #[cfg(any(test, all(target_os = "android", feature = "apk")))]
                slot.observed.store(ptr::addr_of!(sig).addr(), SeqCst);
                let code = (*info).si_code;
                // Exclude async deliveries, MTE, and other kernel diagnostics.
                if ((sig == libc::SIGSEGV && matches!(code, 1 | 2))
                    || (sig == libc::SIGBUS && matches!(code, 1..=3)))
                    && let Some(site) = loc.site
                {
                    #[cfg(target_os = "macos")]
                    if loc.fallthrough
                        && site.completed() != u64::MAX
                        && let Some(frame) = slot
                            .active
                            .load(std::sync::atomic::Ordering::Acquire)
                            .as_ref()
                        && frame.retry_store(*pc, x, (*info).si_addr() as usize, loc.tier2)
                    {
                        *pc += 4;
                        return;
                    }
                    if loc.tier2 {
                        let cpu = x[28] as *mut Cpu;
                        // Darwin reports protection faults with this code too.
                        (*cpu).jit.unaligned = sig == libc::SIGBUS
                            && code == libc::BUS_ADRALN
                            && crosses(*(*pc as *const u32), (*info).si_addr() as usize);
                        (*cpu).completed = site.completed();
                        (*cpu).fault = ((*info).si_addr() as u64).wrapping_sub(x[27]);
                        (*cpu).trap = 1;
                        x[0] = site.ip;
                        x[RSP] = x[RSP].wrapping_add_signed(site.stack.into());
                        if crate::wow::enabled() {
                            x[RSP] &= u64::from(u32::MAX);
                        }
                        *pc = loc.exit as u64;
                        if let Some(held) = loc.held {
                            x[1..4].copy_from_slice(&held);
                            x[16] = crate::arm::x87::region::RECOVER.into();
                            x[17] = std::mem::replace(
                                pc,
                                *((sp as usize + crate::jit2::flow::X87 as usize) as *const u64),
                            );
                        }
                        return;
                    }
                    if let Some(frame) = slot
                        .active
                        .load(std::sync::atomic::Ordering::Acquire)
                        .as_ref()
                        && frame.handle(pc, x, (*info).si_addr() as usize, site, loc.exit)
                    {
                        return;
                    }
                }
                crash::report(
                    sig,
                    slot.tid.load(std::sync::atomic::Ordering::Relaxed),
                    *pc,
                    &loc,
                );
            }
        }
        crate::win::files::saves::settle();
        let Some(old) = PREVIOUS.get().and_then(|prior| {
            SIGNALS
                .iter()
                .position(|s| *s == sig)
                .map(|index| &prior[index])
        }) else {
            libc::signal(sig, libc::SIG_DFL);
            libc::raise(sig);
            return;
        };
        if old.sa_flags & libc::SA_RESETHAND != 0 {
            libc::signal(sig, libc::SIG_DFL);
        }
        match old.sa_sigaction {
            libc::SIG_DFL => {
                if libc::sigaction(sig, old, ptr::null_mut()) != 0 {
                    libc::_exit(128 + sig);
                }
                libc::raise(sig);
            }
            libc::SIG_IGN => {}
            callback if old.sa_flags & libc::SA_SIGINFO != 0 => {
                let f: unsafe extern "C" fn(i32, *mut libc::siginfo_t, *mut c_void) =
                    std::mem::transmute(callback);
                f(sig, info, raw);
            }
            callback => {
                let f: unsafe extern "C" fn(i32) = std::mem::transmute(callback);
                f(sig);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::Pages;

    #[cfg(target_os = "macos")]
    #[test]
    fn chains_prior_handlers_outside_translated_code() {
        use std::sync::atomic::{AtomicI32, Ordering};

        // Process-wide signal disposition changes must not race other tests.
        const CHILD: &str = "BLACK_TEST_PRIOR_HANDLERS";
        if std::env::var_os(CHILD).is_none() {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .arg("--exact")
                .arg("native::faults::tests::chains_prior_handlers_outside_translated_code")
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            return;
        }
        static SEEN: AtomicI32 = AtomicI32::new(0);
        extern "C" fn prior(sig: i32) {
            SEEN.store(sig, Ordering::Relaxed);
        }
        unsafe extern "C" fn prior_info(sig: i32, info: *mut libc::siginfo_t, ctx: *mut c_void) {
            let mut mask = unsafe { std::mem::zeroed() };
            if !ctx.is_null()
                && !info.is_null()
                && unsafe { (*info).si_signo == sig }
                && unsafe { libc::pthread_sigmask(libc::SIG_SETMASK, ptr::null(), &mut mask) } == 0
                && unsafe { libc::sigismember(&mask, libc::SIGUSR1) } == 1
            {
                SEEN.store(-sig, Ordering::Relaxed);
            }
        }
        unsafe {
            for sig in SIGNALS {
                assert_ne!(
                    libc::signal(sig, prior as *const () as usize),
                    libc::SIG_ERR
                );
            }
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART;
            action.sa_sigaction = prior_info as *const () as usize;
            libc::sigaddset(&mut action.sa_mask, libc::SIGUSR1);
            assert_eq!(libc::sigaction(libc::SIGSEGV, &action, ptr::null_mut()), 0);
            let mut backing = vec![0u8; libc::SIGSTKSZ];
            let alt = libc::stack_t {
                ss_sp: backing.as_mut_ptr().cast(),
                ss_size: backing.len(),
                ss_flags: 0,
            };
            let mut before = std::mem::zeroed();
            assert_eq!(libc::sigaltstack(&alt, &mut before), 0);
            install();
            let mut after: libc::stack_t = std::mem::zeroed();
            assert_eq!(libc::sigaltstack(ptr::null(), &mut after), 0);
            assert_eq!(after.ss_sp, alt.ss_sp);
            for sig in SIGNALS {
                assert_eq!(libc::raise(sig), 0);
                let expected = if sig == libc::SIGSEGV { -sig } else { sig };
                assert_eq!(SEEN.swap(0, Ordering::Relaxed), expected);
            }
            assert_eq!(libc::sigaltstack(&before, ptr::null_mut()), 0);
        }
    }

    #[test]
    fn packed_ranges_cross_buckets_but_only_exact_sites_can_resume() {
        let start = 0x20_0000 - 8;
        let site = FaultSite {
            word: 2,
            ip: 0x1234,
            completed: 0,
            stack: 0,
        };
        let registration = Registration::new(start, 1, 3, 0x1200, vec![site]);
        assert!(lookup(start).is_none());
        let first = lookup(start + 4).unwrap();
        assert_eq!((first.block, first.ip), (start + 4, 0x1200));
        assert!(first.site.is_none());
        assert_eq!(lookup(start + 8).unwrap().site.unwrap().ip, site.ip);
        assert!(lookup(start + 9).is_none());
        assert!(lookup(start + 12).unwrap().site.is_none());
        assert!(lookup(start + 16).is_none());
        drop(registration);
        assert!(lookup(start + 4).is_none() && lookup(start + 8).is_none());
    }

    #[test]
    fn tier_two_fault_spills_through_registered_exit_on_another_thread() {
        let code = Pages::new()
            .publish(&[
                0xf9400765, // ldr x5, [x27, #8]
                0xd4200000, // unreachable
                0xd65f03c0, // local exit
            ])
            .unwrap();
        let entry = code.address(0);
        let sites = [FaultSite {
            word: 0,
            ip: 0x12345678,
            completed: 6,
            stack: 0,
        }];
        let registration = register(entry, entry + 8, &sites);
        std::thread::scope(|scope| {
            scope.spawn(move || {
                install();
                let mut cpu = Cpu::default();
                let next: u64;
                unsafe {
                    std::arch::asm!("blr x8",in("x8") entry,in("x27") 0usize,
                        in("x28") &mut cpu, lateout("x0") next,clobber_abi("C"));
                }
                assert_eq!(
                    (next, cpu.completed, cpu.trap, cpu.fault),
                    (0x12345678, 6, 1, 8)
                );
            });
        });
        drop(registration);
        assert!(lookup(entry).is_none());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn tier_two_store_only_resumes_at_the_next_instruction_on_private_data() {
        let mut vm = crate::tests::vm(&[0xc3]);
        let ip = vm.image.entry;
        assert!(vm.table.track(&vm.image, ip..ip + 1));
        let code = Pages::new()
            .publish(&[
                0xf82c6b65, // str x5,[x27,x12]
                0xd2800540, // mov x0,#42
                0xd65f03c0, // ret
            ])
            .unwrap();
        let entry = code.address(0);
        let _sites = register_region(
            entry,
            entry + 8,
            entry..entry + 12,
            ip,
            &[FaultSite {
                word: 0,
                ip,
                completed: 2,
                stack: 0,
            }],
            &[],
        );
        let base = vm.image.jit_base();
        let value = 0xabcdef0123456789u64;
        for (va, resume) in [(ip + 16, true), (ip + 17, false), (ip, false)] {
            let mut cpu = Cpu::default();
            let before = vm.image.read64(va).unwrap();
            let next = run(&mut cpu, ptr::null(), base, vm.image.store_map(), 1, || {
                let next: u64;
                unsafe {
                    std::arch::asm!("blr x8", in("x8") entry, in("x27") base, in("x28") &mut cpu,
                        in("x5") value, in("x12") va, lateout("x0") next, clobber_abi("C"));
                }
                next
            });
            if resume {
                assert_eq!((next, cpu.trap, vm.image.read64(va)), (42, 0, Ok(value)));
            } else {
                assert_eq!((next, cpu.trap, cpu.completed), (ip, 1, 2));
                assert_eq!(vm.image.read64(va), Ok(before));
            }
        }
        vm.image.mem.on_code_write = Some(std::rc::Rc::new(|| {}));
        assert!(vm.image.store_map().is_null());
    }

    #[test]
    fn packed_load_store_and_speculative_side_exits_preserve_counters() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let table = Dispatch::new();
        let mut pages = Pages::new();
        let publication = pages
            .publish(&[
                0xd503201f, 0xf940000c, // ldr x12, [x0]
                0xf86c6b65, // ldr x5, [x27, x12]
                0xd65f03c0, 0xf940000c, 0xf82c6b65, // str x5, [x27, x12]
                0xd65f03c0, 0xf940000c, 0xf86c6b65, 0xd65f03c0, 0xd2800540, // mov x0, #42
                0xd65f03c0,
            ])
            .unwrap();
        let load = publication.entry_with_faults(
            1,
            vec![FaultSite {
                word: 2,
                ip: 0x1234,
                completed: 3,
                stack: 0,
            }],
            3,
        );
        let store = publication.entry_with_faults(
            4,
            vec![FaultSite {
                word: 5,
                ip: 0x5678,
                completed: 7,
                stack: 0,
            }],
            6,
        );
        let probe = publication.entry_with_faults(
            7,
            vec![FaultSite {
                word: 8,
                ip: 2,
                completed: u64::MAX,
                stack: 0,
            }],
            9,
        );
        let boundary = 0x4000_0000;
        image.protect_pages(boundary - 65536, boundary, 4);
        let mut cpu = Cpu {
            remaining: 123,
            steps: 456,
            ..Default::default()
        };
        cpu.gpr[0] = boundary - 3;
        for (code, ip, done, write) in [(&load, 0x1234, 3, false), (&store, 0x5678, 7, true)] {
            assert_eq!(code.run(&mut cpu, &mut image, &table), ip);
            assert_eq!(
                (cpu.trap, cpu.fault, cpu.completed),
                (1, boundary - 3, done)
            );
            assert_eq!((cpu.fault_address, cpu.fault_write), (boundary, write));
            assert_eq!((cpu.remaining, cpu.steps), (123, 456));
        }
        let prior = cpu.clone();
        assert_eq!(probe.run(&mut cpu, &mut image, &table), 42);
        assert_eq!(cpu, prior);
    }

    #[test]
    fn only_what_writes_faults_as_a_write() {
        let loads = [
            0xb940_0020, // ldr w0,[x1]
            0xb980_0020, // ldrsw x0,[x1]
            0x38a2_6820, // ldrsb x0,[x1,x2]
            0xa940_0820, // ldp x0,x2,[x1]
            0x3dc0_0020, // ldr q0,[x1]
            0x88df_fc20, // ldar w0,[x1]
            0x885f_fc20, // ldaxr w0,[x1]
            0x38bf_c020, // ldaprb w0,[x1]
            0xb8bf_c020, // ldapr w0,[x1]
            0xf8bf_c020, // ldapr x0,[x1]
            0x9940_0020, // ldapur w0,[x1]
            0x9980_0020, // ldapursw x0,[x1]
            0x19c0_0020, // ldapursb w0,[x1]
        ];
        let stores = [
            0xb900_0020, // str w0,[x1]
            0xa900_0820, // stp x0,x2,[x1]
            0x3d80_0020, // str q0,[x1]
            0x889f_fc20, // stlr w0,[x1]
            0x8802_fc20, // stlxr w2,w0,[x1]
            0x9900_0020, // stlur w0,[x1]
            0xb822_0020, // ldadd w2,w0,[x1]
            0xb8e2_0020, // ldaddal w2,w0,[x1]
            0xb8a2_8020, // swpa w2,w0,[x1]
            0x88e2_fc20, // casal w2,w0,[x1]
            0x4822_7c20, // casp x2,x3,x0,x1,[x1]
        ];
        for (list, write) in [(&loads[..], false), (&stores[..], true)] {
            for &opcode in list {
                assert_eq!(writes(opcode), write, "{opcode:#x}");
            }
        }
    }
}

#[test]
fn retained_recovery_site_size() {
    let start = 0x30_0000;
    let sites = vec![FaultSite {
        word: 4095,
        ip: u64::MAX - 1,
        completed: u64::MAX,
        stack: i32::MIN,
    }];
    let registration = Registration::new(start, 0, 4095, 7, sites);
    let site = lookup(start + 16380).unwrap().site.unwrap();
    assert_eq!(
        (site.ip, site.completed(), site.stack),
        (u64::MAX - 1, u64::MAX, i32::MIN)
    );
    drop(registration);
    assert!(lookup(start + 16380).is_none());
}

#[test]
fn compact_and_full_sites_preserve_retries_stack_and_guest_wraparound() {
    let start = 0x731_4000;
    let ip = u64::MAX - 10;
    let mut word = 0;
    let mut guest = ip;
    let sites: Vec<_> = [
        // Distances and counts on both sides of the compact limits.
        (0, 0, u64::MAX, -16),
        (31, 15, 14, 8),
        (32, 1, 0, 0),
        (1, 16, 0, 0),
        (1, 1, 15, 0),
        (1, 1, 0, -8),
        (1, 1, 0, 0),
        (1, 1, 0, -24),
        (1, 1, 0, 16),
        (1, 1, 0, 1),
        (512, u64::MAX, u64::MAX - 1, i32::MIN),
        (1, 0, 0, i32::MAX),
        (1, 3, 1, -8),
    ]
    .into_iter()
    .map(|(distance, delta, completed, stack)| {
        word += distance;
        guest = guest.wrapping_add(delta);
        FaultSite {
            word,
            ip: guest,
            completed,
            stack,
        }
    })
    .collect();
    let _registration = Registration::new(start, 0, word + 1, ip, sites.clone());
    for expected in sites {
        let site = lookup(start + expected.word * 4).unwrap().site.unwrap();
        assert_eq!(
            (site.ip, site.completed(), site.stack),
            (expected.ip, expected.completed, expected.stack)
        );
    }
    assert!(lookup(start + 4).unwrap().site.is_none());
}

#[test]
fn fault_addresses_survive_retirement_of_the_chunk_base() {
    let start = 0x762_8000;
    let base = 0x1234_5678_9abc_def0;
    let add = |at, ip, exit| {
        let first = start + at;
        Registration::publish(first, exit, &[], &[], true, first..first + 32, ip)
    };
    let anchor = add(0, base, start);
    let cases = [
        (32, base ^ 0xffff, start + 32),
        (64, base ^ 0x1_0000, start + 92),
        (96, base ^ 0xffff_ffff, start - 8),
        (128, base ^ 0x1_0000_0000, start + 128),
        (160, !base, start + 188),
    ];
    let records = cases.map(|(at, ip, exit)| add(at, ip, exit));
    assert!(records.iter().all(|r| anchor.shares_storage(r)));
    drop(anchor);
    assert!(lookup(start).is_none());
    for (at, ip, exit) in cases {
        let loc = lookup(start + at + 4).unwrap();
        assert_eq!((loc.ip, loc.block, loc.exit), (ip, start + at, exit));
    }
}

#[test]
fn short_and_wide_fault_records_remain_skippable_after_retirement() {
    let start = 0x781_0000;
    let add = |at: usize, count: usize| {
        let sites = (0..count)
            .map(|word| FaultSite {
                word,
                ip: word as u64,
                completed: word as u64,
                stack: 0,
            })
            .collect();
        Registration::new(start + at, 0, count, 0, sites)
    };
    let short = add(0, 1);
    let wide = add(64, 80);
    let last = add(512, 2);
    assert!(short.shares_storage(&wide) && wide.shares_storage(&last));
    drop(short);
    let found = lookup(start + 64 + 79 * 4).unwrap();
    assert!(!found.tier2);
    assert_eq!(found.site.unwrap().completed(), 79);
    drop(wide);
    assert!(lookup(start + 64).is_none());
    assert_eq!(lookup(start + 516).unwrap().site.unwrap().ip, 1);
}

#[test]
fn readers_keep_their_chunk_while_writers_grow_and_reuse_slots() {
    // Pages a bucket table apart share its reader count and linked list.
    let base = 0x1421_4000usize;
    let other = base + 4096 * 16384;
    let anchor = Registration::new(base, 0, 0, 3, vec![]);
    let barrier = std::sync::Barrier::new(2);
    std::thread::scope(|threads| {
        threads.spawn(|| {
            barrier.wait();
            for _ in 0..4096 {
                assert_eq!(lookup(base).unwrap().ip, 3);
                if let Some(loc) = lookup(other) {
                    assert_eq!(loc.ip, 7);
                }
            }
        });
        barrier.wait();
        for _ in 0..8 {
            let mut active = Vec::new();
            for i in 0..256 {
                let pc = other + i * 32768;
                active.push(Registration::new(pc, 0, 4096, 7, vec![]));
                assert_eq!(lookup(pc + 16384).unwrap().ip, 7);
            }
            drop(active);
            assert!(lookup(other).is_none());
            assert!(lookup(other + 16384).is_none());
        }
    });
    drop(anchor);
    assert!(lookup(base).is_none());
}

#[test]
fn retained_registration_size() {
    assert!(
        size_of::<Registration>() <= 8,
        "{}",
        size_of::<Registration>()
    );
    let start = 0x50_0000 - 4;
    let held = [(4097, [1, 2, 3])];
    let pc = start + 4097 * 4;
    let _registration = Registration::publish(start, start, &[], &held, true, start..pc + 4, 8);
    let here = lookup(pc).unwrap();
    assert_eq!((here.block, here.held), (start, Some([1, 2, 3])));
    assert!(lookup(pc - 4).unwrap().held.is_none());
    assert!(lookup(pc + 4).is_none());
}

#[test]
fn packed_registrations_share_storage_and_retire_independently() {
    let start = 0x618_0000;
    let add = |n: usize| {
        let base = start + n * 128;
        let ip = u64::MAX - 10;
        let sites = (0..8)
            .map(|i| FaultSite {
                word: i * 2,
                ip: ip.wrapping_add(5 * i as u64),
                completed: i as u64,
                stack: -(i as i32) * 8,
            })
            .collect();
        Registration::new(base, 0, 30, ip, sites)
    };
    let mut entries: Vec<_> = (0..100).map(add).map(Some).collect();
    for n in (0..100).step_by(2) {
        entries[n] = None;
    }
    for n in 0..100 {
        let base = start + n * 128;
        let found = lookup(base + 56);
        assert_eq!(found.is_some(), n % 2 == 1);
        if let Some(loc) = found {
            let s = loc.site.unwrap();
            assert_eq!(
                (s.ip, s.completed(), s.stack, loc.exit),
                (24, 7, -56, base + 120)
            );
        }
    }
    assert!(
        entries[1]
            .as_ref()
            .unwrap()
            .shares_storage(entries[3].as_ref().unwrap())
    );
}
