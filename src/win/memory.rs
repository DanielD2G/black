use super::*;

pub(super) mod counters;

const LIMIT: u64 = 0x7fff_ffff_0000;
const IMAGE: u32 = 0x1000000;
const PRIVATE: u32 = 0x20000;
const MAPPED: u32 = 0x40000;
const COMMIT: u32 = 0x1000;
const RESERVE: u32 = 0x2000;
const FREE: u32 = 0x10000;

use crate::pe::{MAX_WINDOWS, Window};

const GRANULARITY: u64 = 65536;
const PAGE: u64 = 4096;
const BASE: u64 = 0x200000000;
const MAX_RESERVE: u64 = 1 << 40;
pub(super) const COMMIT_LIMIT: u64 = 12 << 30;
const SLACK: u64 = 2 << 30;
const LOCAL: u64 = 1 << 30;

#[derive(Default)]
pub(super) struct Private {
    areas: BTreeMap<u64, Area>,
    free: BTreeMap<usize, usize>,
    committed: u64,
    mapped: u64,
    peak_committed: u64,
    backed: u64,
}

#[derive(Clone, Copy)]
struct Area {
    original: u32,
    offset: Option<usize>,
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

fn insert(regions: &mut Vec<Window>, w: Window) {
    if w.size == 0 {
        return;
    }
    if let Some(last) = regions.last_mut()
        && last.start + last.size == w.start
        && last.offset + last.size as usize == w.offset
        && last.protection == w.protection
    {
        last.size += w.size;
        return;
    }
    regions.push(w)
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
    fn total_commit(&self) -> u64 {
        self.committed + self.mapped
    }

    pub(super) fn take_section(&mut self, img: &mut Image, size: u64) -> Option<usize> {
        if size > COMMIT_LIMIT - self.total_commit() {
            return None;
        }
        let offset = self.take(img, size as usize, None)?;
        self.mapped += size;
        Some(offset)
    }

    pub(super) fn release_section(&mut self, img: &mut Image, offset: usize, size: u64) {
        img.mem.discard(offset, size as usize);
        self.give(offset, size as usize);
        self.mapped -= size;
    }

    fn set_committed(&mut self, bytes: u64) {
        self.committed = bytes;
        self.peak_committed = self.peak_committed.max(bytes);
    }

    fn take(&mut self, img: &mut Image, bytes: usize, preferred: Option<usize>) -> Option<usize> {
        let top = img.mem.len();
        let chosen = preferred
            .and_then(|p| {
                if p == top && img.mem.try_reserve(bytes).is_ok() {
                    return Some((p, 0, p));
                }
                let (&start, &len) = self.free.range(..=p).next_back()?;
                (p + bytes <= start + len).then_some((start, len, p))
            })
            .or_else(|| {
                self.free
                    .iter()
                    .filter(|&(_, n)| *n >= bytes)
                    .min_by_key(|&(_, n)| *n)
                    .map(|(&s, &n)| (s, n, s))
            });
        let (start, len, p) = chosen.unwrap_or_else(|| {
            self.free
                .last_key_value()
                .filter(|&(&s, &n)| s + n == top)
                .map_or((top, 0, top), |(&s, &n)| (s, n, s))
        });
        if p + bytes > top {
            img.mem.try_reserve(p + bytes - top).ok()?;
            img.mem.resize(p + bytes, 0);
        }
        if len != 0 {
            self.free.remove(&start);
            if p > start {
                self.free.insert(start, p - start);
            }
            if p + bytes < start + len {
                self.free.insert(p + bytes, start + len - p - bytes);
            }
        }
        self.backed += bytes as u64;
        Some(p)
    }

    fn give(&mut self, mut start: usize, len: usize) {
        if len == 0 {
            return;
        }
        let mut end = start + len;
        self.backed -= len as u64;
        if let Some((&prev, &size)) = self.free.range(..start).next_back() {
            assert!(prev + size <= start);
            if prev + size == start {
                self.free.remove(&prev);
                start = prev;
            }
        }
        if let Some((&next, &size)) = self.free.range(start..).next() {
            assert!(end <= next);
            if next == end {
                self.free.remove(&next);
                end += size;
            }
        }
        self.free.insert(start, end - start);
    }

    // Guest-adjacent commits can be backed out of order in a sparse reservation.
    // Coalesce small runs so that an unaligned load still fits one guard.
    fn join_sparse(&mut self, img: &mut Image, windows: &mut Vec<Window>, addr: u64) {
        let Some(mut lo) = windows
            .iter()
            .position(|w| addr.wrapping_sub(w.start) < w.size)
        else {
            return;
        };
        let mut hi = lo + 1;
        let adjacent = |i: usize| {
            windows[i].start + windows[i].size == windows[i + 1].start
                && windows[i].protection == windows[i + 1].protection
        };
        while lo > 0 && adjacent(lo - 1) {
            lo -= 1;
        }
        while hi < windows.len() && adjacent(hi - 1) {
            hi += 1;
        }
        if hi - lo < 2 {
            return;
        }
        let first = windows[lo];
        let length = windows[hi - 1].start + windows[hi - 1].size - first.start;
        if length > 1 << 20 {
            return;
        }
        let Some(offset) = self.take(img, length as usize, None) else {
            return;
        };
        for w in &windows[lo..hi] {
            let n = w.size as usize;
            img.mem.copy_within(
                w.offset..w.offset + n,
                offset + (w.start - first.start) as usize,
            );
            img.mem.discard(w.offset, n);
            self.give(w.offset, n);
        }
        windows[lo] = Window {
            offset,
            size: length,
            ..first
        };
        windows.drain(lo + 1..hi);
    }

    fn owner(&self, reservations: &BTreeMap<u64, u64>, addr: u64, end: u64) -> Option<(u64, u64)> {
        let (&base, &len) = reservations.range(..=addr).next_back()?;
        (end > addr && end <= base + len && self.areas.contains_key(&base)).then_some((base, len))
    }
}

impl System {
    fn address(&self, img: &Image, hint: u64, len: u64) -> Option<(u64, u64)> {
        if len == 0 || len > MAX_RESERVE || hint >= LIMIT {
            return None;
        }
        let mut start = hint & !(GRANULARITY - 1);
        let n = (hint - start + len).next_multiple_of(PAGE);
        if hint == 0 {
            start = BASE;
            for (&p, &bytes) in &self.reservations {
                if start < img.base + img.main_len as u64 && start + n > img.base {
                    start = (img.base + img.main_len as u64).next_multiple_of(GRANULARITY);
                }
                if start + n <= p {
                    break;
                }
                if p + bytes > start {
                    start = (p + bytes).next_multiple_of(GRANULARITY);
                }
            }
            if start < img.base + img.main_len as u64 && start + n > img.base {
                start = (img.base + img.main_len as u64).next_multiple_of(GRANULARITY);
            }
        }
        if start < GRANULARITY
            || start + n > LIMIT
            || start < img.base + img.main_len as u64 && start + n > img.base
            || self
                .reservations
                .range(..start + n)
                .next_back()
                .is_some_and(|(&p, &size)| p + size > start)
        {
            return None;
        }
        Some((start, n))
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

    pub(crate) fn virtual_preserves_code(&self, img: &Image, cpu: &Cpu, op: &str) -> bool {
        let [addr, mut len, kind, out] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let data = |ptr, n| !img.touches_code(ptr, n, cpu.watch_end);
        if !data(img.teb + 0x68, 4) {
            return false;
        }
        match op {
            "VirtualQuery" => return data(len, 48),
            "VirtualQueryEx" => return data(kind, 48),
            "VirtualAlloc" => {
                if out & 0x60 != 0 {
                    return false;
                }
                if addr == 0 {
                    return true;
                }
            }
            "VirtualFree" => {
                if len == 0 {
                    let Some(&span) = self.reservations.get(&addr) else {
                        return false;
                    };
                    len = span;
                }
            }
            "VirtualProtect" => {
                if kind & 0x60 != 0 || !data(out, 4) {
                    return false;
                }
            }
            _ => return false,
        }
        // Windows changes page permissions for the whole span, including partial pages.
        let start = addr & !(PAGE - 1);
        addr.checked_add(len)
            .and_then(|end| end.checked_next_multiple_of(PAGE))
            .is_some_and(|end| data(start, end - start))
    }

    // Sparse reservations can have contiguous guest pages in separate arena ranges.
    // Repair an actual boundary access once, without probing both pages on every SIMD store.
    #[cold]
    pub(crate) fn join_boundary(&mut self, img: &mut Image, addr: u64) -> bool {
        let Some((i, &left)) = img
            .windows
            .iter()
            .enumerate()
            .find(|(_, w)| addr.wrapping_sub(w.start) < w.size)
        else {
            return false;
        };
        let edge = left.start + left.size;
        if edge - addr >= 512 || !matches!(left.protection, 2 | 4) {
            return false;
        }
        let Some((j, &right)) = img
            .windows
            .iter()
            .enumerate()
            .find(|(_, w)| w.start == edge && w.protection == left.protection)
        else {
            return false;
        };
        let Some((base, _)) = self
            .private
            .owner(&self.reservations, left.start, edge + right.size)
        else {
            return false;
        };
        if self.private.areas[&base].offset.is_some() {
            return false;
        }
        let from = edge - left.size.min(GRANULARITY);
        let to = edge + right.size.min(GRANULARITY);
        let keep_left = left.start < from;
        let keep_right = to < edge + right.size;
        if img.windows.len() - 1 + usize::from(keep_left) + usize::from(keep_right) > MAX_WINDOWS {
            return false;
        }
        let mut pair = vec![piece(left, from, edge), piece(right, edge, to)];
        self.private.join_sparse(img, &mut pair, edge);
        if pair.len() != 1 {
            return false;
        }
        img.windows.remove(i.max(j));
        img.windows.remove(i.min(j));
        if keep_left {
            img.windows.push(piece(left, left.start, from));
        }
        img.windows.push(pair[0]);
        if keep_right {
            img.windows.push(piece(right, to, edge + right.size));
        }
        true
    }

    pub fn virtual_alloc(
        &mut self,
        img: &mut Image,
        hint: u64,
        len: u64,
        kind: u32,
        protect: u32,
    ) -> Result<u64> {
        if !matches!(kind, 0x1000 | 0x2000 | 0x3000)
            || !matches!(protect, 1 | 2 | 4 | 0x20 | 0x40)
            || len == 0
            || len > MAX_RESERVE
            || hint >= LIMIT
        {
            return invalid(img, 87);
        }
        let reserve = hint == 0 || kind & RESERVE != 0;
        let (base, n, start, end) = if reserve {
            let Some((base, n)) = self.address(img, hint, len) else {
                return invalid(img, 487);
            };
            if self.private.areas.len() >= 65536 {
                return invalid(img, 8);
            }
            self.reservations.insert(base, n);
            self.private.areas.insert(
                base,
                Area {
                    original: protect,
                    offset: None,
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
        if !matches!(kind, 0x4000 | 0x8000) || kind == 0x8000 && len != 0 {
            return invalid(img, 87);
        }
        if ptr >= LIMIT || len > LIMIT - ptr {
            return invalid(img, 487);
        }
        let start = ptr & !(PAGE - 1);
        let end = (ptr + len.max(1)).next_multiple_of(PAGE);
        let Some((base, n)) = self.private.owner(&self.reservations, start, end) else {
            return invalid(img, 487);
        };
        // A live thread still owns this reservation, even when its context is suspended.
        if len == 0 && ptr != base || kind == 0x8000 && self.tls.has_teb(base) {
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

    pub(super) fn protect_private(
        &mut self,
        img: &mut Image,
        start: u64,
        end: u64,
        prot: u64,
        old: u64,
    ) -> Result<Option<u64>> {
        let Some(area) = self.private.owner(&self.reservations, start, end) else {
            return Ok(None);
        };
        let out = img.writable(old, 4)?;
        self.edit(img, area, start, end, Change::Protect(prot, out))
            .map(Some)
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
        let len = end - start;
        if area.used == 0 {
            let Change::Commit(protection) = change else {
                return if matches!(change, Change::Protect(..)) {
                    invalid(img, 487)
                } else {
                    Ok(1)
                };
            };
            if img.windows.len() >= MAX_WINDOWS || len > COMMIT_LIMIT - self.private.total_commit()
            {
                return invalid(img, 8);
            }
            // Reserve contiguous arena offsets lazily. Very sparse guest reservations only pay for committed spans.
            let full = n == len
                || n <= LOCAL
                    && self.private.backed - self.private.total_commit() + n - len <= SLACK;
            if full {
                area.offset = self.private.take(img, n as usize, None);
            }
            let offset = if let Some(offset) = area.offset {
                offset + (start - base) as usize
            } else if let Some(offset) = self.private.take(img, len as usize, None) {
                offset
            } else {
                return invalid(img, 8);
            };
            img.windows.push(Window {
                start,
                size: len,
                offset,
                protection,
            });
            area.used = len;
            self.private.set_committed(self.private.committed + len);
            self.private.areas.insert(base, area);
            return Ok(1);
        }
        if matches!(change, Change::Decommit)
            && len == n
            && let Some(offset) = area.offset
        {
            img.mem.discard(offset, n as usize);
            self.private.give(offset, n as usize);
            self.private.committed -= area.used;
            self.private.areas.insert(
                base,
                Area {
                    used: 0,
                    offset: None,
                    ..area
                },
            );
            img.windows.retain(|w| w.start.wrapping_sub(base) >= n);
            return Ok(1);
        }
        if let Change::Commit(p) = change
            && img
                .windows
                .iter()
                .any(|w| w.start <= start && end <= w.start + w.size && w.protection == p)
        {
            return Ok(1);
        }
        let mut old = img
            .windows
            .iter()
            .copied()
            .filter(|w| w.start.wrapping_sub(base) < n)
            .collect::<Vec<_>>();
        old.sort_unstable_by_key(|w| w.start);
        let covered = old
            .iter()
            .map(|w| end.min(w.start + w.size).saturating_sub(start.max(w.start)))
            .sum::<u64>();
        let prot = match change {
            Change::Protect(_, _) if covered != len => return invalid(img, 487),
            Change::Commit(_) if len - covered > COMMIT_LIMIT - self.private.total_commit() => {
                return invalid(img, 8);
            }
            Change::Decommit if covered == 0 => return Ok(1),
            Change::Commit(p) | Change::Protect(p, _) => Some(p),
            Change::Decommit => None,
        };
        let mut out = Vec::with_capacity(old.len() + 2);
        let mut cursor = start;
        let mut taken = Vec::new();
        let mut previous = 0;
        let new_size = if prot.is_some() { len } else { 0 };
        let total = self.private.committed - covered + new_size;
        let size = area.used - covered + new_size;
        for w in &old {
            let lo = start.max(w.start);
            let hi = end.min(w.start + w.size);
            if lo >= hi {
                out.push(*w);
                continue;
            }
            if lo == start {
                previous = w.protection;
            }
            if w.start < lo {
                out.push(piece(*w, w.start, lo));
            }
            if let Some(protection) = prot {
                if cursor < lo {
                    out.push(Window {
                        start: cursor,
                        size: lo - cursor,
                        offset: usize::MAX,
                        protection,
                    });
                }
                out.push(Window {
                    protection,
                    ..piece(*w, lo, hi)
                });
            }
            cursor = hi;
            if hi < w.start + w.size {
                out.push(piece(*w, hi, w.start + w.size));
            }
        }
        if let Some(protection) = prot
            && cursor < end
        {
            out.push(Window {
                start: cursor,
                size: end - cursor,
                offset: usize::MAX,
                protection,
            });
        }
        out.sort_unstable_by_key(|w| w.start);
        let mut merged: Vec<Window> = Vec::with_capacity(out.len());
        for (i, &raw) in out.iter().enumerate() {
            let mut w = raw;
            if w.offset == usize::MAX {
                w.offset = if let Some(offset) = area.offset {
                    offset + (w.start - base) as usize
                } else {
                    let after = merged
                        .last()
                        .filter(|prev| prev.start + prev.size == w.start)
                        .map(|prev| prev.offset + prev.size as usize);
                    let before = out
                        .get(i + 1)
                        .filter(|next| next.start == w.start + w.size)
                        .and_then(|next| next.offset.checked_sub(w.size as usize));
                    let Some(offset) = self.private.take(img, w.size as usize, after.or(before))
                    else {
                        for (p, len) in taken {
                            self.private.give(p, len);
                        }
                        return invalid(img, 8);
                    };
                    taken.push((offset, w.size as usize));
                    offset
                };
            }
            insert(&mut merged, w);
        }
        if img.windows.len() - old.len() + merged.len() > MAX_WINDOWS {
            for (p, len) in taken {
                self.private.give(p, len);
            }
            return invalid(img, 8);
        }
        if let Change::Protect(_, p) = change {
            img.mem[p..p + 4].copy_from_slice(&(previous as u32).to_le_bytes());
        }
        if matches!(change, Change::Decommit) {
            if let Some(offset) = area.offset {
                img.mem
                    .discard(offset + (start - base) as usize, len as usize);
                if size == 0 || self.private.backed - self.private.mapped - total > SLACK {
                    let mut cursor = base;
                    for w in &merged {
                        self.private.give(
                            offset + (cursor - base) as usize,
                            (w.start - cursor) as usize,
                        );
                        cursor = w.start + w.size;
                    }
                    self.private.give(
                        offset + (cursor - base) as usize,
                        (base + n - cursor) as usize,
                    );
                    area.offset = None;
                }
            } else {
                for w in &old {
                    let lo = start.max(w.start);
                    let hi = end.min(w.start + w.size);
                    if lo < hi {
                        let p = w.offset + (lo - w.start) as usize;
                        img.mem.discard(p, (hi - lo) as usize);
                        self.private.give(p, (hi - lo) as usize);
                    }
                }
            }
        }
        if area.offset.is_none() && merged.len() > 1 && prot.is_some() {
            self.private.join_sparse(img, &mut merged, start);
        }
        self.private.set_committed(total);
        area.used = size;
        self.private.areas.insert(base, area);
        if old != merged {
            img.windows.retain(|w| w.start.wrapping_sub(base) >= n);
            img.windows.extend(merged);
        }
        Ok(1)
    }

    pub(super) fn memory_status(&self, img: &mut Image, ptr: u64) -> Result<u64> {
        let (total, available) = host_memory();
        let usage = self.private.total_commit() + img.main_len as u64 + self.libraries.bytes as u64;
        let avail = available.min(total.saturating_sub(usage));
        let virtual_total = LIMIT - GRANULARITY;
        let reserved = self.reservations.values().sum::<u64>() + img.main_len as u64;
        let fields = [
            64 | ((100 * (total - avail) / total.max(1)) << 32),
            total,
            avail,
            total,
            avail,
            virtual_total,
            virtual_total.saturating_sub(reserved),
            0,
        ];
        let p = img.writable(ptr, 64)?;
        for (dst, n) in img.mem[p..p + 64]
            .as_chunks_mut::<8>()
            .0
            .iter_mut()
            .zip(fields)
        {
            *dst = n.to_le_bytes();
        }
        Ok(1)
    }
}

pub(super) fn physical_limit() -> u64 {
    static LIMIT_BYTES: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *LIMIT_BYTES.get_or_init(|| {
        let pages = unsafe { libc::sysconf(libc::_SC_PHYS_PAGES) }.max(0) as u64;
        (pages * crate::pe::arena::page_size() as u64).min(COMMIT_LIMIT)
    })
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

impl System {
    pub(super) fn query(
        &self,
        img: &mut Image,
        address: u64,
        buffer: u64,
        cap: u64,
    ) -> Result<u64> {
        if cap < 48 || address >= LIMIT {
            set_error(img, 87)?;
            return Ok(0);
        }
        let page = address & !4095;
        let (mut end, mut allocation, mut original, mut state, mut protection, mut kind) =
            (LIMIT, 0u64, 0u32, FREE, 0u32, 0u32);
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
        for w in img.windows.iter() {
            if page < w.start {
                end = end.min(w.start);
            } else if page - w.start < w.size {
                end = (w.start + w.size).next_multiple_of(4096);
                state = COMMIT;
                protection = w.protection as u32;
                if allocation == 0 {
                    allocation = w.start;
                }
                original = protection;
                kind = if self.libraries.at(page).is_some() {
                    IMAGE
                } else if self.libraries.projected(page, 1) {
                    MAPPED
                } else {
                    PRIVATE
                };
                break;
            }
        }
        if let Some(area) = self.private.areas.get(&allocation) {
            original = area.original;
            if state == COMMIT {
                let max = allocation + self.reservations[&allocation];
                while end < max {
                    let Some(next) = img
                        .windows
                        .iter()
                        .find(|w| w.start == end && w.protection as u32 == protection)
                    else {
                        break;
                    };
                    end += next.size;
                }
            }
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
            let perm = img.permissions[first];
            let count = img.permissions[first..]
                .iter()
                .take_while(|&&v| v == perm)
                .count();
            protection = perm as u32;
            if kind == IMAGE {
                original = 0x20;
            }
            end = end.min(page + 4096 * count as u64);
        } else if kind == IMAGE {
            original = 0x20;
            if page == allocation {
                protection = 2;
                end = end.min(page + 4096);
            }
            for r in img.exec.iter() {
                let start = r.start & !4095;
                if page < start {
                    end = end.min(start);
                } else if page < r.end {
                    protection = 0x20;
                    end = end.min(r.end.next_multiple_of(4096));
                }
            }
        }
        let p = img.writable(buffer, 48)?;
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
        let low = 0x10_0000_0000;
        let bases = [low, low + (1 << 39), low + (1 << 42), LIMIT - GRANULARITY];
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
        let host = img.mem.as_ptr() as u64;
        if host < LIMIT && !(img.base..img.base + img.main_len as u64).contains(&host) {
            assert_eq!(sys.query(&mut img, host, buf, 48)?, 48);
            assert_eq!(img.read64(buf + 32)? as u32, FREE);
            assert_eq!(img.read64(buf + 8)?, 0);
        }
        assert_eq!(sys.query(&mut img, low, buf, 48)?, 48);
        assert_eq!(img.read64(buf + 24)?, LIMIT - low);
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
            assert!(sys.private.backed <= len);
        }
        assert_eq!(sys.virtual_free(&mut image, base, 0, 0x4000), Ok(1));
        assert_eq!(sys.virtual_free(&mut image, base, 0, 0x4000), Ok(1));
        assert_eq!(sys.virtual_free(&mut image, base, 0, 0x8000), Ok(1));
        assert_eq!(sys.virtual_free(&mut image, base, 0, 0x8000), Ok(0));
        assert_eq!(sys.private.backed, 0);
        assert!(sys.reservations.is_empty());
    }

    #[test]
    fn huge_reservations_ignore_high_dll_bases_and_recycle_backing() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let before = img.mem.len();
        sys.reservations.insert(0x6fff_0000_0000, 65536);
        let p = sys
            .virtual_alloc(&mut img, 0, MAX_RESERVE, RESERVE, 4)
            .unwrap();
        assert_eq!(p, BASE);
        assert_eq!(img.mem.len(), before);
        let last = p + MAX_RESERVE - PAGE;
        assert_eq!(sys.virtual_alloc(&mut img, last, PAGE, COMMIT, 4), Ok(last));
        img.put64(last, 42).unwrap();
        for i in 0..64 {
            let start = p + i * (1 << 30);
            assert_eq!(
                sys.virtual_alloc(&mut img, start, 65536, COMMIT, 4),
                Ok(start)
            );
            assert_eq!(img.read64(start), Ok(0));
            img.put64(start, 456).unwrap();
            assert_eq!(sys.virtual_free(&mut img, start, 65536, 0x4000), Ok(1));
            assert_eq!(img.mem.len(), before + 65536 + 4096);
            assert_eq!(img.read64(last), Ok(42));
        }
        assert_eq!(sys.virtual_free(&mut img, last, PAGE * 2, 0x4000), Ok(0));
        assert_eq!(
            sys.virtual_alloc(&mut img, last, PAGE * 2, COMMIT, 4),
            Ok(0)
        );
        assert_eq!(
            sys.virtual_alloc(&mut img, p, COMMIT_LIMIT + PAGE, COMMIT, 4),
            Ok(0)
        );
        assert_eq!(img.read64(last), Ok(42));
        assert_eq!(sys.virtual_free(&mut img, p, 0, 0x8000), Ok(1));
        assert_eq!(sys.private.committed, 0);
        assert_eq!(sys.private.backed, 0);
        let addr = sys
            .virtual_alloc(&mut img, 0, 65536 + 4096, 0x3000, 4)
            .unwrap();
        assert_eq!(addr, BASE);
        assert_eq!(img.mem.len(), before + 65536 + 4096);
        assert_eq!(img.read64(addr), Ok(0));
        assert_eq!(
            sys.virtual_alloc(&mut img, 0, COMMIT_LIMIT + PAGE, 0x3000, 4),
            Ok(0)
        );
        assert_eq!(sys.reservations.len(), 2);
        assert_eq!(sys.virtual_free(&mut img, addr + 1, 0, 0x8000), Ok(0));
        let out = img.stack - 256;
        assert_eq!(sys.memory_status(&mut img, out), Ok(1));
        assert!(img.read64(out + 16).unwrap() <= img.read64(out + 8).unwrap());
        assert!(img.read64(out + 8).unwrap() <= COMMIT_LIMIT);
        assert!(img.read64(out).unwrap() >> 32 <= 100);
    }
    #[test]
    fn recycled_backing_and_sparse_cross_page_access() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let before = img.mem.len();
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
            assert_eq!(img.mem.len(), before + (3 * size) as usize);
            assert_eq!(img.read64(p), Ok(0));
            assert_eq!(img.read64(p + 3 * size - 8), Ok(0));
            img.put64(p + 3 * size - 8, 42).unwrap();
            assert_eq!(sys.virtual_free(&mut img, p, 0, 0x8000), Ok(1));
        }
        let p = sys
            .virtual_alloc(&mut img, 0, MAX_RESERVE, RESERVE, 4)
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
        assert_eq!(sys.private.backed, 0);
        assert_eq!(sys.private.free.len(), 1);
    }

    #[test]
    fn image_page_permissions_and_native_writes() {
        for prot in [2_u64, 4, 0x20, 0x40] {
            for crossing in [false, true] {
                let mut v = crate::tests::vm(&[0x48, 0x89, 0x03, 0xc3]);
                let mut sys = System::new(&v.image);
                let ptr = v.image.gs + 0x40000;
                let addr = ptr - u64::from(crossing) * 4;
                let out = v.image.stack - 128;
                assert_eq!(sys.protect(&mut v.image, ptr + 8, 1, prot, out), Ok(1));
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
    fn noaccess_is_committed_but_unreadable() {
        for op in [0x89, 0x8b] {
            let mut v = crate::tests::vm(&[0x48, op, 0x03, 0xc3]);
            let mut sys = System::new(&v.image);
            let p = sys.virtual_alloc(&mut v.image, 0, 16, 0x1000, 1).unwrap();
            let out = v.image.stack - 128;
            assert_eq!(sys.query(&mut v.image, p, out, 48), Ok(48));
            assert_eq!(v.image.read64(out + 32).unwrap(), 0x100001000);
            assert!(v.image.read64(p).is_err());
            v.cpu.gpr[3] = p;
            assert!(v.run().unwrap_err().contains("memory access"));
        }
    }

    #[test]
    fn virtual_effects_cover_page_edges_outputs_and_full_releases() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let mut cpu = Cpu {
            watch_end: image.entry + 512,
            ..Cpu::default()
        };
        let base = sys
            .virtual_alloc(&mut image, 0, PAGE * 3, 0x3000, 4)
            .unwrap();
        let old = image.stack - 512;
        assert_ne!(base, 0);
        assert_eq!(
            sys.protect_private(&mut image, base + PAGE, base + PAGE * 2, 0x40, old),
            Ok(Some(1))
        );
        cpu.gpr[1] = base;
        cpu.gpr[2] = 0;
        cpu.gpr[8] = 0x8000;
        assert!(!sys.virtual_preserves_code(&image, &cpu, "VirtualFree"));
        cpu.gpr[8] = 0x4000;
        cpu.gpr[2] = PAGE;
        assert!(sys.virtual_preserves_code(&image, &cpu, "VirtualFree"));
        cpu.gpr[2] += 1;
        assert!(!sys.virtual_preserves_code(&image, &cpu, "VirtualFree"));
        cpu.gpr[8] = 0x1000;
        cpu.gpr[9] = 4;
        assert!(!sys.virtual_preserves_code(&image, &cpu, "VirtualAlloc"));
        cpu.gpr[2] = 1;
        cpu.gpr[8] = 0x20;
        cpu.gpr[9] = old;
        assert!(!sys.virtual_preserves_code(&image, &cpu, "VirtualProtect"));
        cpu.gpr[8] = 2;
        assert!(sys.virtual_preserves_code(&image, &cpu, "VirtualProtect"));
        cpu.gpr[9] = image.entry;
        assert!(!sys.virtual_preserves_code(&image, &cpu, "VirtualProtect"));
        cpu.gpr[2] = image.entry;
        assert!(!sys.virtual_preserves_code(&image, &cpu, "VirtualQuery"));
        cpu.gpr[8] = image.entry;
        assert!(!sys.virtual_preserves_code(&image, &cpu, "VirtualQueryEx"));
        cpu.gpr[1] = u64::MAX - 2;
        cpu.gpr[2] = 4096;
        assert!(!sys.virtual_preserves_code(&image, &cpu, "VirtualFree"));
    }
}
