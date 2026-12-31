use super::*;

pub(super) mod counters;
mod extended;
#[cfg(any(target_os = "android", test))]
pub(super) mod pressure;

const IMAGE: u32 = 0x1000000;
const PRIVATE: u32 = 0x20000;
const MAPPED: u32 = 0x40000;
const COMMIT: u32 = 0x1000;
const RESERVE: u32 = 0x2000;
const FREE: u32 = 0x10000;
const TOP_DOWN: u32 = 0x100000;
const RESET: u32 = 0x80000;
const RESET_UNDO: u32 = 0x1000000;
const USER_END: u64 = 0x7fff_ffff_0000;

fn protection(value: u32, image: bool) -> Option<u8> {
    let base = value & 0xff;
    let modifier = value & 0x700;
    if !base.is_power_of_two()
        || !image && matches!(base, 8 | 0x80)
        || value & !0x4000_07ff != 0
        || value & 0x4000_0000 != 0 && base < 0x10
        || modifier != 0 && (base == 1 || !modifier.is_power_of_two())
        || image && modifier == 0x100
    {
        return None;
    }
    Some(crate::pe::page_rights(value.into()))
}

use crate::pe::{MAX_WINDOWS, Window};

const GRANULARITY: u64 = 65536;
const PAGE: u64 = 4096;
const BASE: u64 = 0x200000000;
// Above the usual places of the program and its DLLs.
const NARROW_BASE: u64 = 0x2000_0000;
// Reservations from here on show how a program lays out its memory.
const VAST: u64 = 1 << 30;
// More RAM than this is not shown.
const MAX_RAM: u64 = 12 << 30;

// Ranges of the address space that something owns, by their first address.
#[derive(Default)]
pub(super) struct Reservations {
    ranges: BTreeMap<u64, u64>,
    // No free granule lies between BASE and this address.
    full: std::cell::Cell<u64>,
    // (size, start) of a first fit from either end. No earlier aligned
    // start can fit this size or larger. The start itself must be checked.
    bottom: std::cell::Cell<(u64, u64)>,
    top: std::cell::Cell<(u64, u64)>,
}

impl std::ops::Deref for Reservations {
    type Target = BTreeMap<u64, u64>;

    fn deref(&self) -> &Self::Target {
        &self.ranges
    }
}

impl Reservations {
    pub(super) fn insert(&mut self, base: u64, len: u64) {
        self.ranges.insert(base, len);
        // Sequential reservations can start beyond the one just placed.
        if self.full.get() == base {
            self.full.set((base + len).next_multiple_of(GRANULARITY));
        }
    }

    pub(super) fn remove(&mut self, base: &u64) -> Option<u64> {
        let len = self.ranges.remove(base)?;
        self.freed(*base, *base + len);
        Some(len)
    }

    fn resize(&mut self, base: u64, len: u64) {
        let old = self.ranges.insert(base, len).unwrap();
        if len < old {
            self.freed(base + len, base + old);
        }
    }

    fn freed(&self, start: u64, end: u64) {
        self.full
            .set(self.full.get().min(start & !(GRANULARITY - 1)));
        // A new fit must touch the bytes just freed. From below it can
        // begin in a smaller gap immediately before them. From above the
        // last possible start is the last byte freed, rounded down later.
        let (size, p) = self.bottom.get();
        if size != 0 && p + size > start {
            let first = start.saturating_sub(size - 1).next_multiple_of(GRANULARITY);
            self.bottom.set((size, first));
        }
        let (size, p) = self.top.get();
        if size != 0 && end > p {
            self.top.set((size, end - 1));
        }
    }
}

#[derive(Default)]
pub(super) struct Private {
    // Allocated only when an image page needs flags the byte table cannot hold.
    image_flags: Option<Vec<u32>>,
    areas: BTreeMap<u64, Area>,
    committed: u64,
    mapped: u64,
    peak_committed: u64,
    log: Option<Log>,
}

struct Log {
    // By the call and its error.
    refusals: BTreeMap<(String, u32), u64>,
    write: Box<dyn Fn(String)>,
}

#[derive(Clone, Copy)]
struct Area {
    original: u32,
    first: u16,
    count: u16,
    used: u64,
}

#[derive(Clone, Copy)]
enum Change {
    Commit(u64),
    Protect(u64, usize),
    Decommit,
}

fn invalid(img: &mut Image, code: u32) -> Result<u64> {
    set_error(img, code)?;
    Ok(0)
}

pub(super) fn last_error(img: &Image) -> Result<u32> {
    Ok(img.read64(img.teb + 0x68)? as u32)
}

impl Area {
    // Only edit creates private windows. Each reservation occupies one
    // sorted run in the otherwise unordered list of views. Changes to other
    // runs can shift it, so first is only a hint. Both ends must still fit.
    fn cached_windows(
        &self,
        views: &[Window],
        base: u64,
        size: u64,
    ) -> Option<std::ops::Range<usize>> {
        const { assert!(MAX_WINDOWS <= u16::MAX as usize) };
        let count = self.count as usize;
        if count == 0 {
            return Some(views.len()..views.len());
        }
        let first = self.first as usize;
        let run = views.get(first..first + count)?;
        (run[0].start.wrapping_sub(base) < size && run[count - 1].start.wrapping_sub(base) < size)
            .then_some(first..first + count)
    }

    fn windows(&self, views: &[Window], base: u64, size: u64) -> std::ops::Range<usize> {
        self.cached_windows(views, base, size).unwrap_or_else(|| {
            let first = views
                .iter()
                .position(|w| w.start.wrapping_sub(base) < size)
                .unwrap();
            first..first + self.count as usize
        })
    }
}

fn piece(w: Window, start: u64, end: u64) -> Window {
    Window {
        start,
        size: end - start,
        offset: w.offset + (start - w.start) as usize,
        ..w
    }
}

impl Private {
    pub(super) fn from_environment() -> Self {
        let write = |line| eprintln!("{line}");
        Self {
            log: std::env::var_os("BLACK_LOG").map(|_| Log {
                refusals: BTreeMap::new(),
                write: Box::new(write),
            }),
            ..Self::default()
        }
    }

    /// Says in the log what the program asked for in vain. It may ask again and again, so
    /// after a while not every time. One that tries many places does not hide another call.
    pub(super) fn complain(&mut self, call: &str, error: u32, what: impl FnOnce() -> String) {
        if let Some(log) = &mut self.log {
            let count = log.refusals.entry((call.to_owned(), error)).or_default();
            *count += 1;
            if *count <= 64 || count.is_power_of_two() {
                (log.write)(format!("compat {} count={count}", what()));
            }
        }
    }

    #[cfg(test)]
    pub(super) fn listen(&mut self) -> std::rc::Rc<std::cell::RefCell<Vec<String>>> {
        let lines = std::rc::Rc::<std::cell::RefCell<Vec<_>>>::default();
        let sink = lines.clone();
        self.log = Some(Log {
            refusals: BTreeMap::new(),
            write: Box::new(move |line| sink.borrow_mut().push(line)),
        });
        lines
    }

    fn total_commit(&self) -> u64 {
        self.committed + self.mapped
    }

    pub(super) fn take_section(&mut self, size: u64) -> bool {
        if size > commit_limit().saturating_sub(self.total_commit()) {
            return false;
        }
        self.mapped += size;
        true
    }

    pub(super) fn release_section(&mut self, size: u64) {
        self.mapped -= size;
    }

    fn set_committed(&mut self, bytes: u64) {
        self.committed = bytes;
        self.peak_committed = self.peak_committed.max(bytes);
    }

    fn owner(&self, reservations: &BTreeMap<u64, u64>, addr: u64, end: u64) -> Option<(u64, u64)> {
        let (&base, &len) = reservations.range(..=addr).next_back()?;
        (end > addr && end <= base + len && self.areas.contains_key(&base)).then_some((base, len))
    }
}

impl System {
    pub(super) fn memory_end(&self) -> u64 {
        if crate::wow::enabled() {
            self.module_base
        } else {
            self.module_base - GRANULARITY
        }
    }

    fn address(&self, img: &Image, hint: u64, len: u64) -> Option<(u64, u64)> {
        if len == 0 || len > self.memory_end() || hint >= self.memory_end() {
            return None;
        }
        let start = hint & !(GRANULARITY - 1);
        let n = (hint - start + len).next_multiple_of(PAGE);
        let limit = self.memory_end();
        if hint != 0 {
            return (start >= GRANULARITY && self.vacant(img, start, start + n))
                .then_some((start, n));
        }
        let base = if crate::wow::enabled() {
            NARROW_BASE
        } else {
            BASE
        };
        for first in [base, GRANULARITY] {
            let mut p = first;
            let mut full = first == base;
            if full {
                p = p.max(self.reservations.full.get());
                let (size, at) = self.reservations.bottom.get();
                if n >= size && at > p {
                    p = at;
                    full = false;
                }
            }
            let mut following = None;
            while p + n <= limit {
                let taken = if p < img.base + img.main_len as u64 && p + n > img.base {
                    following = None;
                    Some((img.base, img.main_len as u64))
                } else if let Some(ref mut iter) = following {
                    Iterator::next(iter)
                        .map(|(&start, &len)| (start, len))
                        .filter(|&(start, _)| start < p + n)
                } else {
                    let below = self.reservations.range(..p + n).next_back();
                    below
                        .map(|(&start, &len)| (start, len))
                        .filter(|(start, len)| start + len > p)
                };
                if full {
                    self.reservations.full.set(p);
                }
                let Some((start, len)) = taken else {
                    if first == base && !full && n > GRANULARITY {
                        self.reservations.bottom.set((n, p));
                    }
                    return Some((p, n));
                };
                // The range below another one can still be free for a smaller request.
                full &= start <= p;
                // Once a small request skips a gap, walk the following
                // reservations in order. Large probes can jump over many
                // small reservations with a single predecessor lookup.
                if n > 8 * len.max(GRANULARITY) {
                    following = None;
                } else if !full && following.is_none() {
                    following = Some(self.reservations.range(start + len..));
                }
                p = (start + len).next_multiple_of(GRANULARITY);
            }
        }
        None
    }

    fn find_top(&self, img: &Image, low: u64, mut end: u64, size: u64, align: u64) -> Option<u64> {
        let standard = align == GRANULARITY && end == self.memory_end();
        let (previous, at) = self.reservations.top.get();
        if standard && previous != 0 && size >= previous {
            end = end.min(at + size);
        }
        while let Some(last) = end.checked_sub(size) {
            let start = last & !(align - 1);
            if start < low {
                break;
            }
            if start < img.base + img.main_len as u64 && start + size > img.base {
                end = img.base;
            } else if let Some((&p, &len)) = self.reservations.range(..start + size).next_back()
                && p + len > start
            {
                end = p;
            } else {
                if standard {
                    self.reservations.top.set((size, start));
                }
                return Some(start);
            }
        }
        None
    }

    fn vacant(&self, img: &Image, start: u64, end: u64) -> bool {
        end <= self.memory_end()
            && !(start < img.base + img.main_len as u64 && end > img.base)
            && self
                .reservations
                .range(..end)
                .next_back()
                .is_none_or(|(&p, &size)| p + size <= start)
    }

    /// Gives back what a committed reservation has from `len` on, addresses included.
    pub(super) fn trim(&mut self, img: &mut Image, base: u64, len: u64) -> Result<bool> {
        let old = self.reservations[&base];
        if len < old {
            let area = (base, old);
            if self.edit(img, area, base + len, base + old, Change::Decommit)? == 0 {
                return Ok(false);
            }
            self.reservations.resize(base, len);
        }
        Ok(true)
    }

    /// The opposite, if nothing is in the way.
    pub(super) fn extend(&mut self, img: &mut Image, base: u64, len: u64) -> Result<bool> {
        let (old, end) = (self.reservations[&base], base + len);
        if len > old {
            if !self.vacant(img, base + old, end) {
                return Ok(false);
            }
            let change = Change::Commit(4);
            if self.edit(img, (base, len), base + old, end, change)? == 0 {
                return Ok(false);
            }
            self.reservations.resize(base, len);
        }
        Ok(true)
    }

    pub(in crate::win) fn reserve_view(
        &mut self,
        img: &mut Image,
        hint: u64,
        span: u64,
    ) -> Result<u64> {
        let Some((p, n)) = self.address(img, hint, span) else {
            return invalid(img, 487);
        };
        self.reservations.insert(p, n);
        Ok(p)
    }

    pub(crate) fn consume_guard(&mut self, img: &mut Image, addr: u64) -> Result<bool> {
        let start = addr & !(PAGE - 1);
        let Some(end) = start.checked_add(PAGE) else {
            return Ok(false);
        };
        let Some(area) = self.private.owner(&self.reservations, start, end) else {
            return Ok(false);
        };
        let Some(w) = img
            .windows
            .iter()
            .find(|w| start.wrapping_sub(w.start) < w.size && w.protection & 0x100 != 0)
        else {
            return Ok(false);
        };
        let p = w.protection & !0x100;
        Ok(self.edit(img, area, start, end, Change::Commit(p))? != 0)
    }

    pub(super) fn refused(
        &mut self,
        call: &str,
        hint: u64,
        size: u64,
        kind: u32,
        protect: u32,
        error: u32,
    ) {
        self.private.complain(call, error, || {
            format!(
                "memory refused call={call} hint={hint:#x} size={size:#x} kind={kind:#x} protect={protect:#x} error={error}"
            )
        });
    }

    pub fn virtual_alloc(
        &mut self,
        img: &mut Image,
        hint: u64,
        len: u64,
        kind: u32,
        protect: u32,
    ) -> Result<u64> {
        self.allocate("VirtualAlloc", img, hint, len, kind, protect)
    }

    /// The same for a call with another name.
    fn allocate(
        &mut self,
        call: &str,
        img: &mut Image,
        hint: u64,
        len: u64,
        kind: u32,
        protect: u32,
    ) -> Result<u64> {
        let at = self.obtain(img, hint, len, kind, protect)?;
        if at == 0 {
            self.refused(call, hint, len, kind, protect, last_error(img)?);
        } else if len >= VAST
            && (hint == 0 || kind & RESERVE != 0)
            && let Some(log) = &self.private.log
        {
            (log.write)(format!(
                "compat memory reserve size={len:#x} kind={kind:#x} protect={protect:#x} at={at:#x}"
            ));
        }
        Ok(at)
    }

    fn obtain(
        &mut self,
        img: &mut Image,
        hint: u64,
        len: u64,
        kind: u32,
        protect: u32,
    ) -> Result<u64> {
        if kind & (0x2000_0000 | 0x0040_0000) != 0 {
            return invalid(img, 1314);
        }
        let reset = matches!(kind, RESET | RESET_UNDO);
        if !reset && !matches!(kind & !TOP_DOWN, 0x1000 | 0x2000 | 0x3000)
            || protection(protect, false).is_none()
            || len == 0
            || hint >= USER_END
        {
            return invalid(img, 87);
        }
        let limit = self.memory_end();
        if hint >= limit || len > limit - hint {
            return invalid(img, if hint == 0 && !reset { 8 } else { 487 });
        }
        let reserve = !reset && (hint == 0 || kind & RESERVE != 0);
        let (base, n, start, end) = if reserve {
            let address = if hint == 0 && kind & TOP_DOWN != 0 {
                let n = len.next_multiple_of(PAGE);
                self.find_top(img, GRANULARITY, limit, n, GRANULARITY)
                    .map(|p| (p, n))
            } else {
                self.address(img, hint, len)
            };
            let Some((base, n)) = address else {
                return invalid(img, if hint == 0 { 8 } else { 487 });
            };
            if self.private.areas.len() >= 65536 {
                return invalid(img, 8);
            }
            self.reservations.insert(base, n);
            self.private.areas.insert(
                base,
                Area {
                    original: protect,
                    first: 0,
                    count: 0,
                    used: 0,
                },
            );
            (base, n, base, base + n)
        } else {
            let start = hint & !(PAGE - 1);
            let end = (hint + len).next_multiple_of(PAGE);
            let Some((base, n)) = self.private.owner(&self.reservations, start, end) else {
                return invalid(img, 487);
            };
            (base, n, start, end)
        };
        if reset {
            // Keeping every byte also makes RESET_UNDO possible.
            if img
                .mem
                .page_span(start as usize, (end - start) as usize)
                .contains(&0)
            {
                return invalid(img, 487);
            }
            return Ok(start);
        }
        if kind & COMMIT != 0 {
            let ok = self.edit(img, (base, n), start, end, Change::Commit(protect as u64))?;
            if ok == 0 {
                if reserve {
                    self.reservations.remove(&base);
                    self.private.areas.remove(&base);
                }
                return Ok(0);
            }
        }
        Ok(start)
    }

    pub(crate) fn virtual_free(
        &mut self,
        img: &mut Image,
        ptr: u64,
        len: u64,
        kind: u32,
    ) -> Result<u64> {
        let done = self.release(img, ptr, len, kind)?;
        if done == 0 {
            self.refused("VirtualFree", ptr, len, kind, 0, last_error(img)?);
        }
        Ok(done)
    }

    fn release(&mut self, img: &mut Image, ptr: u64, len: u64, kind: u32) -> Result<u64> {
        if !matches!(kind, 0x4000 | 0x8000) || kind == 0x8000 && len != 0 {
            return invalid(img, 87);
        }
        if ptr >= self.memory_end() || len > self.memory_end() - ptr {
            return invalid(img, 487);
        }
        let start = ptr & !(PAGE - 1);
        let end = (ptr + len.max(1)).next_multiple_of(PAGE);
        let Some((base, n)) = self.private.owner(&self.reservations, start, end) else {
            return invalid(img, 487);
        };
        // A live thread still owns this reservation, even when its context is suspended.
        if len == 0 && ptr != base
            || kind == 0x8000 && (self.tls.has_teb(base) || self.fibers.owns_stack(base))
        {
            return invalid(img, 487);
        }
        let end = if len == 0 { base + n } else { end };
        if self.edit(img, (base, n), start, end, Change::Decommit)? == 0 {
            return Ok(0);
        }
        if kind == 0x8000 {
            self.reservations.remove(&base);
            self.private.areas.remove(&base);
        }
        Ok(1)
    }

    pub(super) fn change_memory(&mut self, img: &mut Image, cpu: &Cpu, call: &str) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let (ptr, len, arg) = if call.ends_with("Ex") {
            if self.startup.process_handle(a) != u64::MAX {
                return invalid(img, 6);
            }
            if self
                .startup
                .process_handles
                .get(&a)
                .is_some_and(|access| access & 8 == 0)
            {
                return invalid(img, 5);
            }
            (b, c, d as u32)
        } else {
            (a, b, c as u32)
        };
        if call == "VirtualFree" {
            return self.virtual_free(img, ptr, len, arg);
        }
        let (done, kind, prot) = if call == "VirtualFreeEx" {
            (self.release(img, ptr, len, arg)?, arg, 0)
        } else {
            let old = if call == "VirtualProtect" {
                d
            } else {
                img.read64(cpu.gpr[4] + 40)?
            };
            (self.protect(img, ptr, len, arg.into(), old)?, 0, arg)
        };
        if done == 0 {
            self.refused(call, ptr, len, kind, prot, last_error(img)?);
        }
        Ok(done)
    }

    pub(super) fn protect(
        &mut self,
        img: &mut Image,
        ptr: u64,
        len: u64,
        prot: u64,
        old: u64,
    ) -> Result<u64> {
        if len == 0 {
            return invalid(img, 87);
        }
        if self.libraries.projected(ptr, len) || self.maps.overlaps(ptr, len) {
            return invalid(img, 5);
        }
        let start = ptr & !(PAGE - 1);
        let main = start.wrapping_sub(img.base) < img.main_len as u64;
        self.reveal(img, start)?;
        let library = (self.libraries.at(start))
            .map(|l| (l.module.base, l.module.size as u64))
            .or_else(|| self.libraries.images.at(start));
        let Some(byte) = protection(prot as u32, main || library.is_some()) else {
            return invalid(img, 87);
        };
        let Ok(p) = img.writable(old, 4) else {
            return invalid(img, 998);
        };
        // Imitated libraries live above the space for private allocations.
        let limit = library.map_or_else(|| self.memory_end(), |(base, size)| base + size);
        if len > limit.saturating_sub(ptr) {
            return invalid(img, 487);
        }
        let end = (ptr + len).next_multiple_of(PAGE);
        if main {
            if end > img.base + img.main_len as u64 {
                return invalid(img, 487);
            }
            let first = ((start - img.base) >> 12) as usize;
            let last = ((end - img.base) >> 12) as usize;
            let flags = &mut self.private.image_flags;
            if prot != byte as u64 && flags.is_none() {
                *flags = Some(img.permissions.iter().map(|&v| u32::from(v)).collect());
            }
            let prev = flags
                .as_ref()
                .map_or(img.permissions[first] as u32, |v| v[first]);
            if !img.try_protect_pages(start, end, prot, Some((p, prev))) {
                return invalid(img, 8);
            }
            if let Some(flags) = flags {
                flags[first..last].fill(prot as u32);
            }
            img.permissions[first..last].fill(byte);
            if matches!(byte, 1 | 2 | 0x20) {
                img.readonly_end = img.readonly_end.max(end);
            }
            let mut ranges = Vec::with_capacity(img.exec.len() + 2);
            for r in img.exec.drain(..) {
                if r.end <= start || r.start >= end {
                    ranges.push(r);
                    continue;
                }
                if r.start < start {
                    ranges.push(r.start..start)
                }
                if r.end > end {
                    ranges.push(end..r.end)
                }
            }
            if byte & 0x60 != 0 {
                ranges.push(start..end)
            }
            ranges.sort_unstable_by_key(|r| r.start);
            ranges.dedup_by(|r, prev| {
                if prev.end == r.start {
                    prev.end = r.end;
                    true
                } else {
                    false
                }
            });
            img.exec = ranges.into();
            return Ok(1);
        }
        if let Some(area) = self.private.owner(&self.reservations, start, end) {
            return self.edit(img, area, start, end, Change::Protect(prot, p));
        }
        if library.is_none() {
            return invalid(img, 487);
        }
        let mut parts = Vec::with_capacity(3);
        let mut covered = 0;
        let mut removed = 0;
        let mut previous = 0;
        for &w in img
            .windows
            .iter()
            .filter(|w| start < w.start + w.size && w.start < end)
        {
            let hi = w.start + w.size;
            removed += 1;
            covered += end.min(hi) - start.max(w.start);
            if w.start <= start {
                previous = w.protection as u32;
            }
            if w.start < start {
                parts.push(piece(w, w.start, start));
            }
            if end < hi {
                parts.push(piece(w, end, hi));
            }
        }
        if covered != end - start {
            return invalid(img, 487);
        }
        if img.windows.len() - removed + parts.len() + 1 > MAX_WINDOWS {
            return invalid(img, 8);
        }
        if !img.try_protect_pages(start, end, prot, Some((p, previous))) {
            return invalid(img, 8);
        }
        img.windows
            .retain(|w| start >= w.start + w.size || w.start >= end);
        parts.push(Window {
            start,
            size: end - start,
            offset: img.mem.offset(start),
            protection: prot,
        });
        img.windows.extend(parts);
        Ok(1)
    }

    fn edit(
        &mut self,
        img: &mut Image,
        (base, n): (u64, u64),
        start: u64,
        end: u64,
        change: Change,
    ) -> Result<u64> {
        let mut area = self.private.areas[&base];
        if matches!(change, Change::Decommit) && area.used == 0 {
            return Ok(1);
        }
        let len = end - start;
        let run = area.windows(&img.windows, base, n);
        let windows = &img.windows[run.clone()];
        // Include the touching neighbors so equal permissions coalesce.
        let first = windows.partition_point(|w| w.start + w.size < start);
        let last = windows.partition_point(|w| w.start <= end);
        let old = &windows[first..last];
        let initial = old.iter().find(|w| start.wrapping_sub(w.start) < w.size);
        if let Change::Commit(p) = change
            && initial.is_some_and(|w| end <= w.start + w.size && w.protection == p)
        {
            return Ok(1);
        }
        let covered = old
            .iter()
            .map(|w| end.min(w.start + w.size).saturating_sub(start.max(w.start)))
            .sum::<u64>();
        let prot = match change {
            Change::Protect(_, _) if covered != len => return invalid(img, 487),
            Change::Commit(_)
                if len - covered > commit_limit().saturating_sub(self.private.total_commit()) =>
            {
                return invalid(img, 1455);
            }
            Change::Decommit if covered == 0 => return Ok(1),
            Change::Commit(p) | Change::Protect(p, _) => Some(p),
            Change::Decommit => None,
        };
        // A single edit leaves at most two old edges and one new span.
        let mut parts = [Window::default(); 3];
        let mut count: usize = 0;
        let mut append = |w: Window| {
            if count > 0 {
                let last = &mut parts[count - 1];
                if last.start + last.size == w.start
                    && last.offset + last.size as usize == w.offset
                    && last.protection == w.protection
                {
                    last.size += w.size;
                    return;
                }
            }
            parts[count] = w;
            count += 1;
        };
        if let Some(&w) = old.first()
            && w.start < start
        {
            append(piece(w, w.start, start));
        }
        if let Some(protection) = prot {
            append(Window {
                start,
                size: len,
                offset: img.mem.offset(start),
                protection,
            });
        }
        if let Some(&w) = old.last()
            && end < w.start + w.size
        {
            append(piece(w, end, w.start + w.size));
        }
        let merged = &parts[..count];
        if img.windows.len() - old.len() + merged.len() > MAX_WINDOWS {
            return invalid(img, 8);
        }
        let unchanged = old == merged;
        let width = old.len();
        let output = match change {
            Change::Protect(_, p) => Some((p, initial.unwrap().protection as u32)),
            _ => None,
        };
        let new_size = if prot.is_some() { len } else { 0 };
        let total = self.private.committed - covered + new_size;
        let size = area.used - covered + new_size;
        if let Some(prot) = prot {
            if !img.try_protect_pages(start, end, prot, output) {
                return invalid(img, 8);
            }
        } else {
            // Protection boundaries disappear on decommit. Unmap each
            // contiguous run once, without crossing uncommitted gaps.
            for run in old.chunk_by(|a, b| a.start + a.size == b.start) {
                let lo = start.max(run[0].start);
                let last = run.last().unwrap();
                let hi = end.min(last.start + last.size);
                if lo < hi && !img.mem.try_unmap(lo as usize, hi as usize) {
                    return invalid(img, 8);
                }
            }
        }
        area.first = run.start as u16;
        area.count = (run.len() - width + merged.len()) as u16;
        if !unchanged {
            img.windows
                .splice(run.start + first..run.start + last, merged.iter().copied());
        }
        self.private.set_committed(total);
        area.used = size;
        self.private.areas.insert(base, area);
        Ok(1)
    }

    /// The load in percent, and then the sizes in the order of both structures.
    fn memory_numbers(&self, img: &Image) -> (u64, [u64; 6]) {
        // What is committed but untouched still counts as free.
        let (total, available) = host_memory();
        let mut avail = available.min(total);
        // A device with only as much as this one shows would not count what the program uses.
        if total < real_memory() {
            let used = counters::resident_bytes().unwrap_or(0);
            avail = avail.min(total.saturating_sub(used));
        }
        let usage = self.private.total_commit() + img.main_len as u64 + self.libraries.bytes as u64;
        let virtual_total = self.memory_end() - GRANULARITY;
        let reserved = self.reservations.values().sum::<u64>() + img.main_len as u64;
        let sizes = [
            total,
            avail,
            commit_limit(),
            commit_limit().saturating_sub(usage),
            virtual_total,
            virtual_total.saturating_sub(reserved),
        ];
        (100 * (total - avail) / total.max(1), sizes)
    }

    pub(super) fn memory_status(&self, img: &mut Image, ptr: u64) -> Result<u64> {
        let (load, sizes) = self.memory_numbers(img);
        let p = img.writable(ptr, 64)?;
        let fields = [64 | load << 32].into_iter().chain(sizes).chain([0]);
        for (dst, n) in (img.mem[p..p + 64].as_chunks_mut::<8>().0.iter_mut()).zip(fields) {
            *dst = n.to_le_bytes();
        }
        Ok(1)
    }

    /// The older call. A program of 32 bits may take the sizes for signed numbers, so
    /// Windows only shows more than 2 GB to one that is made for large addresses.
    pub(super) fn old_memory_status(&self, img: &mut Image, ptr: u64) -> Result<u64> {
        let (load, sizes) = self.memory_numbers(img);
        let most = if !crate::wow::enabled() {
            u64::MAX
        } else if img.large_addresses {
            u32::MAX.into()
        } else {
            i32::MAX as u64
        };
        img.put64(ptr, 56 | load << 32)?;
        for (at, n) in (ptr + 8..).step_by(8).zip(sizes) {
            img.put64(at, n.min(most))?;
        }
        Ok(0)
    }
}

fn real_memory() -> u64 {
    let pages = unsafe { libc::sysconf(libc::_SC_PHYS_PAGES) }.max(0) as u64;
    pages * crate::pe::arena::page_size() as u64
}

pub(super) fn physical_limit() -> u64 {
    static LIMIT_BYTES: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *LIMIT_BYTES.get_or_init(|| {
        let shown = std::env::var("BLACK_SYSTEM_MEMORY")
            .ok()
            .and_then(|mb| mb.parse::<u64>().ok())
            .filter(|mb| (1024..MAX_RAM >> 20).contains(mb))
            .map_or(MAX_RAM, |mb| mb << 20);
        real_memory().min(shown)
    })
}

/// How much the program may commit: as on a PC, a page file joins the RAM.
pub(super) fn commit_limit() -> u64 {
    2 * physical_limit()
}

pub(super) fn host_memory() -> (u64, u64) {
    let page = crate::pe::arena::page_size() as u64;
    let total = physical_limit();
    #[cfg(target_os = "macos")]
    let available = {
        static HOST: std::sync::OnceLock<libc::mach_port_t> = std::sync::OnceLock::new();
        unsafe extern "C" {
            fn mach_host_self() -> libc::mach_port_t;
        }
        let host = *HOST.get_or_init(|| unsafe { mach_host_self() });
        let mut count = libc::HOST_VM_INFO64_COUNT;
        let mut stats = std::mem::MaybeUninit::<libc::vm_statistics64_data_t>::zeroed();
        let ok = unsafe {
            libc::host_statistics64(
                host,
                libc::HOST_VM_INFO64,
                stats.as_mut_ptr().cast(),
                &mut count,
            )
        };
        if ok == 0 {
            let stats = unsafe { stats.assume_init() };
            (stats.free_count as u64 + stats.inactive_count as u64) * page
        } else {
            0
        }
    };
    #[cfg(not(target_os = "macos"))]
    let available = {
        use std::io::Read;
        let mut buf = [0u8; 512];
        std::fs::File::open("/proc/meminfo")
            .and_then(|mut f| f.read(&mut buf))
            .ok()
            .and_then(|n| std::str::from_utf8(&buf[..n]).ok())
            .and_then(|s| {
                s.lines()
                    .find_map(|line| line.strip_prefix("MemAvailable:"))
            })
            .and_then(|v| v.split_ascii_whitespace().next()?.parse::<u64>().ok())
            .and_then(|n| n.checked_mul(1024))
            .unwrap_or_else(|| {
                unsafe { libc::sysconf(libc::_SC_AVPHYS_PAGES) }.max(0) as u64 * page
            })
    };
    (total, available)
}

#[unsafe(no_mangle)]
extern "C" fn black_host_memory(total: &mut u64, available: &mut u64) {
    (*total, *available) = host_memory();
}

impl System {
    pub(super) fn query(
        &mut self,
        img: &mut Image,
        address: u64,
        buffer: u64,
        cap: u64,
    ) -> Result<u64> {
        let limit = if crate::wow::enabled() {
            crate::wow::LIMIT
        } else {
            self.memory_end()
        };
        if cap < 48 {
            return invalid(img, 24);
        }
        self.reveal(img, address)?;
        // The images of the libraries that Black imitates lie above it.
        if address >= limit && self.libraries.images.at(address).is_none() {
            set_error(img, 87)?;
            return Ok(0);
        }
        let page = address & !4095;
        let (mut end, mut allocation, mut original, mut state, mut protection, mut kind) =
            (limit, 0u64, 0u32, FREE, 0u32, 0u32);
        let mut region = |start: u64, len: u64, perm: u32, ty: u32| {
            if page < start {
                end = end.min(start);
            } else if page - start < len {
                end = (start + len).next_multiple_of(4096);
                allocation = start;
                original = perm;
                state = if perm == 0 { RESERVE } else { COMMIT };
                protection = perm;
                kind = ty;
            }
        };
        region(img.base, img.gs - img.base, 4, IMAGE);
        region(
            img.gs,
            img.main_len as u64 - (img.gs - img.base),
            4,
            PRIVATE,
        );
        // Reservations do not overlap. Only the owner or next base can bound a free run.
        if let Some((&base, &len)) = self
            .reservations
            .range(..=page)
            .next_back()
            .filter(|&(&base, &len)| page - base < len)
            .or_else(|| self.reservations.range(page..).next())
        {
            region(base, len, 0, PRIVATE);
        }
        let library = self.libraries.images.at(page);
        if let Some((base, size)) = library {
            region(base, size, 0x20, IMAGE);
        }
        // Private windows already merge adjacent pages with equal rights.
        // After a protection change the global index may be cold. If this
        // reservation moved, fall back to the usual shared lookup for walks.
        let area = self.private.areas.get(&allocation);
        let view = if let Some(run) =
            area.and_then(|a| a.cached_windows(&img.windows, allocation, end - allocation))
        {
            let windows = &img.windows[run];
            windows.get(windows.partition_point(|w| w.start + w.size <= page))
        } else {
            img.windows.at_or_after(page)
        };
        if let Some(w) = view {
            if page < w.start {
                end = end.min(w.start);
            } else {
                end = (w.start + w.size).next_multiple_of(4096);
                state = COMMIT;
                protection = w.protection as u32;
                if allocation == 0 {
                    allocation = w.start;
                }
                original = protection;
                kind = if self.libraries.at(page).is_some() || library.is_some() {
                    IMAGE
                } else if self.libraries.projected(page, 1) {
                    MAPPED
                } else {
                    PRIVATE
                };
            }
        }
        if let Some(area) = area {
            original = area.original;
        }
        if let Some((base, span, access)) = self.maps.region(page) {
            allocation = base;
            end = base + span;
            original = access;
            state = COMMIT;
            protection = access;
            kind = MAPPED;
        }
        if page.wrapping_sub(img.base) < img.main_len as u64 {
            let first = ((page - img.base) >> 12) as usize;
            let (perm, count) = if let Some(flags) = &self.private.image_flags {
                let perm = flags[first];
                (
                    perm,
                    flags[first..].iter().take_while(|&&v| v == perm).count(),
                )
            } else {
                let perm = img.permissions[first];
                (
                    perm as u32,
                    img.permissions[first..]
                        .iter()
                        .take_while(|&&v| v == perm)
                        .count(),
                )
            };
            protection = perm;
            if kind == IMAGE {
                original = 0x20;
            }
            end = end.min(page + 4096 * count as u64);
        } else if kind == IMAGE {
            original = 0x20;
        }
        if state == FREE {
            protection = 1;
        }
        let Ok(p) = img.writable(buffer, 48) else {
            return invalid(img, 998);
        };
        let fields = [
            page,
            allocation,
            original as u64,
            end - page,
            state as u64 | ((protection as u64) << 32),
            kind as u64,
        ];
        for (word, n) in img.mem[p..p + 48]
            .as_chunks_mut::<8>()
            .0
            .iter_mut()
            .zip(fields)
        {
            *word = n.to_le_bytes();
        }
        Ok(48)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_map_ignores_host_storage_and_does_not_fold_high_bits() -> Result<()> {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let buf = img.stack - 128;
        let low = 0x3_0000_0000;
        let limit = sys.memory_end();
        let bases = [low, low + (1 << 31), low + (1 << 34), limit - GRANULARITY];
        for (i, &base) in bases.iter().enumerate().rev() {
            assert_eq!(
                sys.virtual_alloc(&mut img, base, GRANULARITY, RESERVE, 4)?,
                base
            );
            let page = base + i as u64 * PAGE;
            assert_eq!(sys.virtual_alloc(&mut img, page, PAGE, COMMIT, 4)?, page);
            img.put64(page, !base)?;
        }
        for (i, &base) in bases.iter().enumerate() {
            let page = base + i as u64 * PAGE;
            assert_eq!(img.read64(page)?, !base);
            assert_eq!(sys.query(&mut img, page + 31, buf, 48)?, 48);
            assert_eq!(img.read64(buf)?, page);
            assert_eq!(img.read64(buf + 8)?, base);
            assert_eq!(img.read64(buf + 24)?, PAGE);
            assert_eq!(img.read64(buf + 32)? as u32, COMMIT);
            assert_eq!(img.read64(buf + 40)? as u32, PRIVATE);
            if let Some(&next) = bases.get(i + 1) {
                let gap = base + GRANULARITY;
                assert_eq!(sys.query(&mut img, gap, buf, 48)?, 48);
                assert_eq!(img.read64(buf + 32)? as u32, FREE);
                assert_eq!(img.read64(buf + 24)?, next - gap);
            }
        }
        for &base in &bases {
            assert_eq!(sys.virtual_free(&mut img, base, 0, 0x8000)?, 1);
        }
        let host = img.jit_base() as u64;
        if host < limit && !(img.base..img.base + img.main_len as u64).contains(&host) {
            assert_eq!(sys.query(&mut img, host, buf, 48)?, 48);
            assert_eq!(img.read64(buf + 32)? as u32, FREE);
            assert_eq!(img.read64(buf + 8)?, 0);
        }
        assert_eq!(sys.query(&mut img, low, buf, 48)?, 48);
        assert_eq!(img.read64(buf + 24)?, limit - low);
        Ok(())
    }

    #[test]
    fn private_edits_match_pages_after_other_views_shift() -> Result<()> {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        const PAGES: usize = 32;
        let mut pages = [[0u32; PAGES]; 6];
        let mut bases = [0; 6];
        let out = img.stack - 512;
        let mut seed = 57u64;
        let mut next = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            (seed >> 32) as usize % n
        };
        for base in &mut bases {
            *base = sys.virtual_alloc(&mut img, 0, PAGES as u64 * PAGE, RESERVE, 4)?;
            assert_ne!(*base, 0);
        }
        for i in 0..4096 {
            let slot = next(bases.len());
            let base = bases[slot];
            let first = next(PAGES);
            let last = first + 1 + next(PAGES - first);
            let requested = &mut pages[slot][first..last];
            let ptr = base + first as u64 * PAGE;
            let len = (last - first) as u64 * PAGE;
            let prot = [1, 2, 4, 0x20, 0x104, 0x204][next(6)];
            match next(5) {
                0 => {
                    assert_eq!(sys.virtual_free(&mut img, ptr + 1, len - 2, 0x4000)?, 1);
                    requested.fill(0);
                }
                1 | 2 => {
                    assert_eq!(sys.virtual_alloc(&mut img, ptr, len, COMMIT, prot)?, ptr);
                    requested.fill(prot);
                }
                _ => {
                    let valid = !requested.contains(&0);
                    img.put32(out, 0xdeadbeef)?;
                    assert_eq!(
                        sys.protect(&mut img, ptr + 1, len - 2, prot.into(), out)?,
                        valid as u64
                    );
                    if valid {
                        assert_eq!(img.read32(out)?, requested[0]);
                        requested.fill(prot);
                    } else {
                        assert_eq!(last_error(&img)?, 487);
                        assert_eq!(img.read32(out)?, 0xdeadbeef);
                    }
                }
            }
            if i % 16 == 0 {
                img.windows.order();
            }
            let mut committed = 0;
            let mut count = 0;
            for (&base, state) in bases.iter().zip(&pages) {
                let mut addr = base;
                for span in state.chunk_by(|a, b| a == b) {
                    let bytes = span.len() as u64 * PAGE;
                    if span[0] != 0 {
                        committed += bytes;
                        count += 1;
                        let w = img.windows.iter().find(|w| w.start == addr).unwrap();
                        assert_eq!(
                            (w.size, w.offset, w.protection),
                            (bytes, img.mem.offset(addr), span[0].into())
                        );
                    }
                    assert_eq!(sys.query(&mut img, addr + 3, out, 48)?, 48);
                    assert_eq!(img.read64(out + 8)?, base);
                    assert_eq!(img.read64(out + 24)?, bytes);
                    assert_eq!(
                        img.read32(out + 32)?,
                        if span[0] == 0 { RESERVE } else { COMMIT }
                    );
                    assert_eq!(img.read32(out + 36)?, span[0]);
                    addr += bytes;
                }
            }
            assert_eq!(sys.private.committed, committed);
            assert_eq!(img.windows.len(), count);
        }
        for base in bases {
            assert_eq!(sys.virtual_free(&mut img, base, 0, 0x8000)?, 1);
        }
        assert!(img.windows.is_empty());
        Ok(())
    }

    #[test]
    fn protection_split_checks_capacity_before_writing_old_rights() -> Result<()> {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let base = sys.virtual_alloc(&mut img, 0, 3 * PAGE, RESERVE | COMMIT, 4)?;
        let mid = base + PAGE;
        img.put32(mid, 123)?;
        img.windows.resize(MAX_WINDOWS - 1, Window::default());
        assert_eq!(sys.protect(&mut img, mid, PAGE, 2, mid)?, 0);
        assert_eq!(last_error(&img)?, 8);
        assert_eq!(img.read32(mid)?, 123);
        assert!(img.writable(mid, 4).is_ok());
        img.windows.pop();
        assert_eq!(sys.protect(&mut img, mid, PAGE, 2, mid)?, 1);
        assert_eq!(img.windows.len(), MAX_WINDOWS);
        assert_eq!(img.read32(mid)?, 4);
        assert!(img.writable(mid, 4).is_err());
        assert_eq!(sys.protect(&mut img, mid, PAGE, 4, base)?, 1);
        assert_eq!(img.read32(base)?, 2);
        assert_eq!(img.windows.len(), MAX_WINDOWS - 2);
        assert!(img.writable(base, (3 * PAGE) as usize).is_ok());
        Ok(())
    }

    #[test]
    fn commits_merge_cover_gaps_and_guard_live_neighbors() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let mut seed = 42u64;
        let mut states = [None; 32];
        let out = image.stack - 512;
        let len = 32 * PAGE;
        let base = sys.virtual_alloc(&mut image, 0, len, RESERVE, 4).unwrap();
        for i in 0..512 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            let first = ((seed >> 32) as usize) % 32;
            let end = first + 1 + (seed as usize) % (32 - first);
            let p = base + first as u64 * PAGE;
            let bytes = ((end - first) as u64) * PAGE;
            let requested = &mut states[first..end];
            match (seed >> 16) % 4 {
                0 => {
                    assert_eq!(
                        sys.virtual_free(&mut image, p + 2, bytes - 4, 0x4000),
                        Ok(1)
                    );
                    requested.fill(None);
                }
                1 => {
                    let full = requested.iter().all(Option::is_some);
                    assert_eq!(sys.protect(&mut image, p, bytes, 2, out), Ok(full as u64));
                    if full {
                        for s in requested.iter_mut().flatten() {
                            let (_, prot): &mut (u64, u64) = s;
                            *prot = 2;
                        }
                    }
                }
                _ => {
                    assert_eq!(
                        sys.virtual_alloc(&mut image, p + 1, bytes - 2, COMMIT, 4),
                        Ok(p)
                    );
                    for (j, entry) in requested.iter_mut().enumerate() {
                        let addr = p + j as u64 * PAGE;
                        assert_eq!(image.read64(addr).unwrap(), entry.map_or(0, |x| x.0));
                        image.put64(addr, i + 1).unwrap();
                        *entry = Some((i + 1, 4));
                    }
                    assert!(image.writable(p, bytes as usize).is_ok());
                }
            }
            for (j, entry) in states.iter().enumerate() {
                let ptr = base + j as u64 * PAGE;
                assert_eq!(image.read64(ptr).ok(), entry.map(|x| x.0));
                assert_eq!(
                    image.writable(ptr, 8).is_ok(),
                    entry.is_some_and(|x| x.1 == 4)
                );
                sys.query(&mut image, ptr, out, 48).unwrap();
                assert_eq!(image.read64(out + 8).unwrap(), base);
                assert_eq!(image.read64(out + 16).unwrap(), 4);
                assert_eq!(
                    image.read64(out + 32).unwrap(),
                    entry.map_or(RESERVE as u64, |x| COMMIT as u64 | (x.1 << 32))
                );
            }
            let live = states.iter().flatten().count() as u64 * PAGE;
            assert_eq!(sys.private.committed, live);
        }
        assert_eq!(sys.virtual_free(&mut image, base, 0, 0x4000), Ok(1));
        assert_eq!(sys.virtual_free(&mut image, base, 0, 0x4000), Ok(1));
        assert_eq!(sys.virtual_free(&mut image, base, 0, 0x8000), Ok(1));
        assert_eq!(sys.virtual_free(&mut image, base, 0, 0x8000), Ok(0));
        assert_eq!(sys.private.committed, 0);
        assert!(sys.reservations.is_empty());
    }

    #[test]
    fn reservation_search_matches_aligned_first_fit_after_mixed_edits() {
        fn exercise(img: &mut Image, base: u64) {
            const G: u64 = GRANULARITY;
            let mut sys = System::new(img);
            let limit = base + 96 * G;
            sys.module_base = limit + if crate::wow::enabled() { 0 } else { G };
            // Only the search uses these bounds. Leave a fallback below
            // the preferred base and put the image inside the search space.
            img.base = base + 41 * G + PAGE;
            let mut seed = 42u64;
            let mut roll = || {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                seed >> 32
            };
            for _ in 0..4096 {
                let size = (1 + roll() % 128) * PAGE;
                let fits = |&p: &u64| {
                    p + size <= limit
                        && (p + size <= img.base || p >= img.base + img.main_len as u64)
                        && sys
                            .reservations
                            .iter()
                            .all(|(&a, &n)| p + size <= a || a + n <= p)
                };
                let starts = (0..96).map(|i| base + i * G);
                let first = starts.clone().find(fits).unwrap_or(G);
                assert_eq!(sys.address(img, 0, size - 1), Some((first, size)));
                let last = starts.clone().rev().find(fits);
                assert_eq!(sys.find_top(img, base, limit, size, G), last);
                let align = G << (roll() % 4);
                let end = limit - (roll() % 256) * PAGE;
                let bounded = starts
                    .rev()
                    .filter(|p| p % align == 0 && p + size <= end)
                    .find(fits);
                assert_eq!(sys.find_top(img, base, end, size, align), bounded);

                let map = &mut sys.reservations;
                match roll() % 5 {
                    0 | 1 if !map.is_empty() => {
                        let index = roll() as usize % map.len();
                        let (&p, &n) = map.iter().nth(index).unwrap();
                        if n > PAGE && roll() % 3 == 0 {
                            map.resize(p, n - PAGE);
                        } else {
                            map.remove(&p);
                        }
                    }
                    2 if last.is_some() => map.insert(last.unwrap(), size),
                    _ if first >= base => map.insert(first, size),
                    _ => {}
                }
            }
        }

        let mut img = crate::tests::vm(&[0xc3]).image;
        exercise(&mut img, BASE);
        crate::wow::narrow(|| exercise(&mut img, NARROW_BASE));
    }

    #[test]
    fn decommit_joins_protections_but_not_holes_and_preserves_both_edges() -> Result<()> {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let base = sys.virtual_alloc(&mut img, 0, 12 * PAGE, COMMIT | RESERVE, 4)?;
        let old = img.stack - 32;
        for i in 0..12 {
            let p = base + i * PAGE;
            img.put64(p, 100 + i)?;
            if i % 2 == 1 {
                assert_eq!(sys.protect(&mut img, p, PAGE, 2, old)?, 1);
            }
        }
        assert_eq!(
            sys.virtual_free(&mut img, base + 5 * PAGE, PAGE, 0x4000)?,
            1
        );
        let stops = std::rc::Rc::new(std::cell::Cell::new(0));
        let count = stops.clone();
        img.mem.on_code_write = Some(std::rc::Rc::new(move || count.set(count.get() + 1)));
        assert_eq!(
            sys.virtual_free(&mut img, base + PAGE, 10 * PAGE, 0x4000)?,
            1
        );
        assert_eq!(stops.get(), 2);
        assert_eq!(sys.private.committed, 2 * PAGE);
        assert_eq!(img.read64(base)?, 100);
        assert_eq!(img.read64(base + 11 * PAGE)?, 111);
        assert!(img.writable(base + 11 * PAGE, 1).is_err());
        for i in 1..11 {
            assert!(img.read64(base + i * PAGE).is_err());
        }
        assert_eq!(
            sys.virtual_alloc(&mut img, base + PAGE, 10 * PAGE, COMMIT, 4)?,
            base + PAGE
        );
        for i in 1..11 {
            assert_eq!(img.read64(base + i * PAGE)?, 0);
        }
        stops.set(0);
        assert_eq!(sys.virtual_free(&mut img, base, 0, 0x8000)?, 1);
        assert_eq!(stops.get(), 1);
        assert_eq!(sys.private.committed, 0);
        Ok(())
    }

    #[test]
    fn thousands_of_blocks_fill_the_space_in_order_and_reuse_the_first_hole() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        fn alloc(sys: &mut System, img: &mut Image, len: u64) -> u64 {
            sys.virtual_alloc(img, 0, len, 0x3000, 4).unwrap()
        }
        let at = |i: u64| BASE + i * GRANULARITY;
        for i in 0..5000 {
            let len = if i % 2 == 0 { GRANULARITY } else { PAGE };
            assert_eq!(alloc(&mut sys, &mut img, len), at(i));
        }
        img.put64(at(4999), 42).unwrap();
        for i in [900, 901, 700] {
            assert_eq!(sys.virtual_free(&mut img, at(i), 0, 0x8000), Ok(1));
        }
        // A block that does not fit in a hole leaves it for a smaller one.
        assert_eq!(alloc(&mut sys, &mut img, 3 * GRANULARITY), at(5000));
        assert_eq!(alloc(&mut sys, &mut img, GRANULARITY + PAGE), at(900));
        assert_eq!(alloc(&mut sys, &mut img, PAGE), at(700));
        assert_eq!(alloc(&mut sys, &mut img, GRANULARITY), at(5003));
        assert_eq!(img.read64(at(4999)), Ok(42));
    }

    #[test]
    fn huge_reservations_ignore_high_dll_bases_and_recycle_backing() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let before = img.mem.len();
        sys.reservations.insert(0x6fff_0000_0000, 65536);
        let p = sys
            .virtual_alloc(&mut img, 0, 32 << 30, RESERVE, 4)
            .unwrap();
        assert_eq!(p, BASE);
        assert_eq!(img.mem.len(), before);
        let last = p + (32 << 30) - PAGE;
        assert_eq!(sys.virtual_alloc(&mut img, last, PAGE, COMMIT, 4), Ok(last));
        img.put64(last, 42).unwrap();
        for i in 0..31 {
            let start = p + i * (1 << 30);
            assert_eq!(
                sys.virtual_alloc(&mut img, start, 65536, COMMIT, 4),
                Ok(start)
            );
            assert_eq!(img.read64(start), Ok(0));
            img.put64(start, 456).unwrap();
            assert_eq!(sys.virtual_free(&mut img, start, 65536, 0x4000), Ok(1));
            assert_eq!(img.mem.len(), img.mem.offset(last) + 4096);
            assert_eq!(img.read64(last), Ok(42));
        }
        assert_eq!(sys.virtual_free(&mut img, last, PAGE * 2, 0x4000), Ok(0));
        assert_eq!(
            sys.virtual_alloc(&mut img, last, PAGE * 2, COMMIT, 4),
            Ok(0)
        );
        assert_eq!(
            sys.virtual_alloc(&mut img, p, commit_limit() + PAGE, COMMIT, 4),
            Ok(0)
        );
        assert_eq!(img.read64(last), Ok(42));
        assert_eq!(sys.virtual_free(&mut img, p, 0, 0x8000), Ok(1));
        assert_eq!(sys.private.committed, 0);
        let addr = sys
            .virtual_alloc(&mut img, 0, 65536 + 4096, 0x3000, 4)
            .unwrap();
        assert_eq!(addr, BASE);
        assert_eq!(img.mem.len(), img.mem.offset(last) + 4096);
        assert_eq!(img.read64(addr), Ok(0));
        assert_eq!(
            sys.virtual_alloc(&mut img, 0, commit_limit() + PAGE, 0x3000, 4),
            Ok(0)
        );
        assert_eq!(last_error(&img), Ok(1455));
        assert_eq!(sys.reservations.len(), 2);
        assert_eq!(sys.virtual_free(&mut img, addr + 1, 0, 0x8000), Ok(0));
        let out = img.stack - 256;
        assert_eq!(sys.memory_status(&mut img, out), Ok(1));
        assert!(img.read64(out + 16).unwrap() <= img.read64(out + 8).unwrap());
        assert!(img.read64(out + 8).unwrap() <= MAX_RAM);
        assert!(img.read64(out).unwrap() >> 32 <= 100);
    }
    #[test]
    fn recycled_backing_and_sparse_cross_page_access() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let size = 16 << 20;
        let mut blocks = [0u64; 3];
        for x in &mut blocks {
            *x = sys.virtual_alloc(&mut img, 0, size, 0x3000, 4).unwrap();
            img.put64(*x, 37).unwrap();
            img.put64(*x + size - 8, 42).unwrap();
        }
        for i in [0, 2, 1] {
            assert_eq!(sys.virtual_free(&mut img, blocks[i], 0, 0x8000), Ok(1));
        }
        for _ in 0..1024 {
            let p = sys.virtual_alloc(&mut img, 0, 3 * size, 0x3000, 4).unwrap();
            assert_eq!(p, blocks[0]);
            assert_eq!(img.mem.len(), img.mem.offset(p) + (3 * size) as usize);
            assert_eq!(img.read64(p), Ok(0));
            assert_eq!(img.read64(p + 3 * size - 8), Ok(0));
            img.put64(p + 3 * size - 8, 42).unwrap();
            assert_eq!(sys.virtual_free(&mut img, p, 0, 0x8000), Ok(1));
        }
        let p = sys
            .virtual_alloc(&mut img, 0, 32 << 30, RESERVE, 4)
            .unwrap();
        assert_eq!(
            sys.virtual_alloc(&mut img, p + PAGE, PAGE, COMMIT, 4),
            Ok(p + PAGE)
        );
        img.put64(p + PAGE, 42).unwrap();
        let neighbor = sys.virtual_alloc(&mut img, 0, PAGE, 0x3000, 4).unwrap();
        img.put64(neighbor, 99).unwrap();
        assert_eq!(sys.virtual_alloc(&mut img, p, 3 * PAGE, COMMIT, 4), Ok(p));
        assert_eq!(img.read64(p + PAGE - 4), Ok(42 << 32));
        assert_eq!(img.read64(p + 2 * PAGE - 4), Ok(0));
        assert_eq!(img.read64(neighbor), Ok(99));
        assert_eq!(sys.virtual_free(&mut img, p, 0, 0x8000), Ok(1));
        assert_eq!(sys.virtual_free(&mut img, neighbor, 0, 0x8000), Ok(1));
        assert_eq!(sys.private.committed, 0);
    }

    #[test]
    fn the_log_names_what_was_refused_and_very_large_reservations() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let lines = sys.private.listen();
        let mut cpu = Cpu::default();
        cpu.gpr[4] = img.stack - 512;
        let old = img.stack - 128;
        let mut call = |op: &str, args: [u64; 4], more: [u64; 3]| {
            let sp = cpu.gpr[4];
            [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]] = args;
            for (i, word) in more.into_iter().enumerate() {
                img.put64(sp + 40 + 8 * i as u64, word).unwrap();
            }
            let name = format!("kernelbase.dll!{op}");
            sys.call(&name, &mut cpu, &mut img, false, &[]).unwrap();
            cpu.gpr[4] = sp;
            cpu.gpr[0]
        };
        let none = [0; 3];
        let large = call("VirtualAlloc", [0, 1 << 30, 0x2000, 4], none);
        let small = call("VirtualAlloc", [0, (1 << 30) - PAGE, 0x2000, 4], none);
        assert!(large != 0 && small != 0);
        // A part of a reservation is not another one.
        assert_eq!(call("VirtualAlloc", [large, PAGE, 0x1000, 4], none), large);
        let two = call("VirtualAlloc2", [u64::MAX, 0, 1 << 31, 0x2000], [1, 0, 0]);
        assert_ne!(two, 0);
        // The place is taken, nothing is there, nothing is committed, and no large pages.
        assert_eq!(call("VirtualAlloc", [small, 5, 0x3000, 2], none), 0);
        assert_eq!(call("VirtualFree", [large + PAGE, 0, 0x8000, 0], none), 0);
        assert_eq!(call("VirtualProtect", [small, PAGE, 0x20, old], none), 0);
        let args = [u64::MAX, 0, 1 << 21, 0x2000_3000];
        assert_eq!(call("VirtualAlloc2", args, [4, 0, 0]), 0);
        let said = [
            format!("reserve size=0x40000000 kind=0x2000 protect=0x4 at={large:#x}"),
            format!("reserve size=0x80000000 kind=0x2000 protect=0x1 at={two:#x}"),
            format!("refused call=VirtualAlloc hint={small:#x} size=0x5 kind=0x3000 protect=0x2 error=487 count=1"),
            format!("refused call=VirtualFree hint={:#x} size=0x0 kind=0x8000 protect=0x0 error=487 count=1", large + PAGE),
            format!("refused call=VirtualProtect hint={small:#x} size=0x1000 kind=0x0 protect=0x20 error=487 count=1"),
            "refused call=VirtualAlloc2 hint=0x0 size=0x200000 kind=0x20003000 protect=0x4 error=1314 count=1".into(),
        ];
        assert_eq!(
            lines.take(),
            said.map(|line| format!("compat memory {line}"))
        );
        // One that asks again and again does not fill the log.
        for _ in 1..1000 {
            assert_eq!(call("VirtualAlloc", [small, 5, 0x3000, 2], none), 0);
        }
        let counts = lines.take().into_iter().map(|line| {
            let (_, count) = line.rsplit_once('=').unwrap();
            count.parse().unwrap()
        });
        let seen: Vec<u64> = counts.collect();
        assert_eq!(seen, (2..=64).chain([128, 256, 512]).collect::<Vec<_>>());
        // Nor does it hide what else goes wrong.
        let vast = 2 * commit_limit();
        assert_eq!(call("VirtualAlloc", [0, vast, 0x3000, 4], none), 0);
        let section = call("CreateFileMappingA", [u64::MAX, 0, 4, vast >> 32], [0; 3]);
        assert_eq!(section, 0);
        let said = lines.take();
        assert!(
            said[0].ends_with("protect=0x4 error=1455 count=1"),
            "{said:?}"
        );
        assert!(
            said[1].contains("call=CreateFileMappingA error=1455"),
            "{said:?}"
        );
    }

    #[test]
    fn image_page_permissions_and_native_writes() {
        for prot in [2_u64, 4, 0x20, 0x40] {
            for crossing in [false, true] {
                let mut v = crate::tests::vm(&[0x48, 0x89, 0x03, 0xc3]);
                let mut sys = System::new(&v.image);
                let ptr =
                    (v.image.gs + 0x40000).next_multiple_of(crate::pe::arena::page_size() as u64);
                let addr = ptr - u64::from(crossing) * 4;
                let out = v.image.stack - 128;
                assert_eq!(
                    sys.protect(
                        &mut v.image,
                        ptr + 8,
                        crate::pe::arena::page_size() as u64 - 8,
                        prot,
                        out
                    ),
                    Ok(1)
                );
                assert_eq!(v.image.read64(out).unwrap() as u32, 4);
                assert_eq!(sys.query(&mut v.image, ptr + 2, out, 48), Ok(48));
                assert_eq!(v.image.read64(out + 32).unwrap() >> 32, prot);
                let rw = matches!(prot, 4 | 0x40);
                assert_eq!(v.image.writable(addr, 8).is_ok(), rw);
                assert_eq!(v.image.code(ptr).is_ok(), prot >= 0x20);
                v.cpu.gpr[0] = 0x123456789abc;
                v.cpu.gpr[3] = addr;
                let result = v.run();
                assert_eq!(result.is_ok(), rw, "{prot:x} {result:?}");
                assert_eq!(
                    v.image.read64(addr).unwrap(),
                    if rw { 0x123456789abc } else { 0 }
                );
            }
        }
    }

    #[test]
    fn protection_of_an_imitated_library_stops_at_its_image() {
        let mut v = crate::tests::vm(&[0xc3]);
        let base = v.sys.modules["kernel32.dll"];
        let size = v.sys.imitated_size(base).unwrap();
        let out = v.image.stack - 128;
        assert_eq!(v.sys.protect(&mut v.image, base, size, 0x40, out), Ok(1));
        assert_eq!(v.image.read64(out).unwrap() as u32, 2);
        assert_eq!(v.sys.protect(&mut v.image, base, size + 1, 2, out), Ok(0));
        assert!(v.image.writable(base + size - 1, 1).is_ok());
    }

    #[test]
    fn noaccess_is_committed_but_unreadable() {
        for op in [0x89, 0x8b] {
            let mut v = crate::tests::vm(&[0x48, op, 0x03, 0xc3]);
            let p = v.sys.virtual_alloc(&mut v.image, 0, 16, 0x1000, 1).unwrap();
            let out = v.image.stack - 128;
            assert_eq!(v.sys.query(&mut v.image, p, out, 48), Ok(48));
            assert_eq!(v.image.read64(out + 32).unwrap(), 0x100001000);
            assert!(v.image.read64(p).is_err());
            v.cpu.gpr[3] = p;
            assert!(v.run().unwrap_err().contains("memory access"));
        }
    }
}

#[cfg(test)]
mod page_tests {
    use super::*;
    use crate::pe::arena::page_size;

    #[test]
    fn addresses_below_pe_and_above_four_gib_are_not_folded() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let limit = sys.memory_end();
        for addr in [GRANULARITY, 2 * BASE + GRANULARITY, limit - GRANULARITY] {
            assert_eq!(
                sys.virtual_alloc(&mut img, addr, PAGE, COMMIT | RESERVE, 4),
                Ok(addr)
            );
            img.put64(addr, addr).unwrap();
            let offset = img.offset(addr, 8).unwrap();
            assert_eq!(
                img.mem[offset..offset + 8].as_ptr(),
                img.jit_base().wrapping_add(addr as usize)
            );
        }
        assert_eq!(
            sys.virtual_alloc(&mut img, limit, PAGE, COMMIT | RESERVE, 4),
            Ok(0)
        );
        assert!(img.offset(limit + GRANULARITY, 1).is_err());
        assert!(img.offset(u64::MAX, 8).is_err());
        assert_eq!(img.read64(GRANULARITY), Ok(GRANULARITY));
    }

    #[test]
    fn windows_guard_is_consumed_once_and_host_union_preserves_neighbors() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let span = page_size() as u64;
        let p = sys
            .virtual_alloc(&mut img, 0, span * 2, COMMIT | RESERVE, 0x104)
            .unwrap();
        assert_ne!(p, 0);
        assert!(img.read64(p).is_err());
        assert_eq!(img.host_protection(p), libc::PROT_NONE);
        assert_eq!(sys.consume_guard(&mut img, p + 3), Ok(true));
        assert_eq!(sys.consume_guard(&mut img, p), Ok(false));
        assert!(img.read64(p + PAGE).is_err());
        assert_eq!(img.host_protection(p), libc::PROT_READ | libc::PROT_WRITE);
        assert_eq!(img.host_protection(p + span), libc::PROT_NONE);
        assert!(img.writable(p + PAGE - 4, 8).is_err());
        img.put64(p, 42).unwrap();
        assert_eq!(sys.virtual_free(&mut img, p, PAGE, 0x4000), Ok(1));
        assert_eq!(img.host_protection(p), libc::PROT_NONE);
        assert_eq!(sys.virtual_alloc(&mut img, p, PAGE, COMMIT, 2), Ok(p));
        assert_eq!(img.read64(p), Ok(0));
        assert_eq!(img.host_protection(p), libc::PROT_READ);
        assert_eq!(
            sys.virtual_alloc(&mut img, p + PAGE, PAGE, COMMIT, 4),
            Ok(p + PAGE)
        );
        assert!(img.offset(p + PAGE - 4, 8).is_ok());
        assert!(img.writable(p + PAGE - 4, 8).is_err());
        if span > PAGE {
            assert_eq!(img.host_protection(p), libc::PROT_READ | libc::PROT_WRITE);
        }
    }
}
