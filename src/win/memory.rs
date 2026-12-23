use super::*;

pub(super) mod counters;
mod extended;

const LIMIT: u64 = 1 << 36;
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
const MAX_RESERVE: u64 = LIMIT;
pub(super) const COMMIT_LIMIT: u64 = 12 << 30;

// Ranges of the address space that something owns, by their first address.
#[derive(Default)]
pub(super) struct Reservations {
    ranges: BTreeMap<u64, u64>,
    // No free granule lies between BASE and this address.
    full: std::cell::Cell<u64>,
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
    }

    pub(super) fn remove(&mut self, base: &u64) -> Option<u64> {
        let len = self.ranges.remove(base)?;
        let first = base & !(GRANULARITY - 1);
        self.full.set(self.full.get().min(first));
        Some(len)
    }
}

#[derive(Default)]
pub(super) struct Private {
    areas: BTreeMap<u64, Area>,
    committed: u64,
    mapped: u64,
    peak_committed: u64,
}

#[derive(Clone, Copy)]
struct Area {
    original: u32,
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

    pub(super) fn take_section(&mut self, size: u64) -> bool {
        if size > COMMIT_LIMIT - self.total_commit() {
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
    fn address(&self, img: &Image, hint: u64, len: u64) -> Option<(u64, u64)> {
        if len == 0 || len > MAX_RESERVE || hint >= LIMIT {
            return None;
        }
        let start = hint & !(GRANULARITY - 1);
        let n = (hint - start + len).next_multiple_of(PAGE);
        let limit = img.jit_len() as u64;
        let fits = |start: u64| {
            start >= GRANULARITY
                && start + n <= limit
                && !(start < img.base + img.main_len as u64 && start + n > img.base)
                && self
                    .reservations
                    .range(..start + n)
                    .next_back()
                    .is_none_or(|(&p, &size)| p + size <= start)
        };
        if hint != 0 {
            return fits(start).then_some((start, n));
        }
        for first in [BASE, GRANULARITY] {
            let mut p = first;
            let mut full = first == BASE;
            if full {
                p = p.max(self.reservations.full.get());
            }
            while p + n <= limit {
                let taken = if p < img.base + img.main_len as u64 && p + n > img.base {
                    Some((img.base, img.main_len as u64))
                } else {
                    let below = self.reservations.range(..p + n).next_back();
                    below.map(|(&start, &len)| (start, len)).filter(|(start, len)| start + len > p)
                };
                if full {
                    self.reservations.full.set(p);
                }
                let Some((start, len)) = taken else {
                    return Some((p, n));
                };
                // The range below another one can still be free for a smaller request.
                full &= start <= p;
                p = (start + len).next_multiple_of(GRANULARITY);
            }
        }
        None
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
        Ok(self.edit(img, area, start, end, Change::Commit(p), false)? != 0)
    }

    pub fn virtual_alloc(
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
        if !matches!(kind, 0x1000 | 0x2000 | 0x3000)
            || !matches!(protect, 1 | 2 | 4 | 0x20 | 0x40 | 0x104)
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
            let ok = self.edit(img, (base, n), start, end, Change::Commit(protect as u64), reserve)?;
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
        if len == 0 && ptr != base
            || kind == 0x8000 && (self.tls.has_teb(base) || self.fibers.owns_stack(base))
        {
            return invalid(img, 487);
        }
        let end = if len == 0 { base + n } else { end };
        if self.edit(img, (base, n), start, end, Change::Decommit, false)? == 0 {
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
        self.edit(img, area, start, end, Change::Protect(prot, out), false)
            .map(Some)
    }

    fn edit(
        &mut self,
        img: &mut Image,
        (base, n): (u64, u64),
        start: u64,
        end: u64,
        change: Change,
        fresh: bool, // Nothing in the reservation is committed yet.
    ) -> Result<u64> {
        let mut area = self.private.areas[&base];
        let len = end - start;
        if let Change::Commit(p) = change
            && !fresh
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
            .take(if fresh { 0 } else { usize::MAX })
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
        let mut previous = 0;
        for &w in &old {
            let hi = w.start + w.size;
            if start >= hi || end <= w.start {
                out.push(w);
                continue;
            }
            if w.start <= start {
                previous = w.protection;
            }
            if w.start < start {
                out.push(piece(w, w.start, start));
            }
            if end < hi {
                out.push(piece(w, end, hi));
            }
        }
        if let Some(protection) = prot {
            out.push(Window {
                start,
                size: len,
                offset: img.mem.offset(start),
                protection,
            });
        }
        out.sort_unstable_by_key(|w| w.start);
        let mut merged = Vec::with_capacity(out.len());
        for w in out {
            insert(&mut merged, w);
        }
        if img.windows.len() - old.len() + merged.len() > MAX_WINDOWS {
            return invalid(img, 8);
        }
        if let Change::Protect(_, p) = change {
            img.mem[p..p + 4].copy_from_slice(&(previous as u32).to_le_bytes());
        }
        let new_size = if prot.is_some() { len } else { 0 };
        let total = self.private.committed - covered + new_size;
        let size = area.used - covered + new_size;
        if let Some(prot) = prot {
            img.protect_pages(start, end, prot);
        } else {
            for w in &old {
                let lo = start.max(w.start);
                let hi = end.min(w.start + w.size);
                if lo < hi {
                    img.unmap_pages(lo, hi - lo);
                }
            }
        }
        self.private.set_committed(total);
        area.used = size;
        self.private.areas.insert(base, area);
        if old != merged {
            if !fresh {
                img.windows.retain(|w| w.start.wrapping_sub(base) >= n);
            }
            img.windows.extend(merged);
        }
        Ok(1)
    }

    pub(super) fn memory_status(&self, img: &mut Image, ptr: u64) -> Result<u64> {
        let (total, available) = host_memory();
        let usage = self.private.total_commit() + img.main_len as u64 + self.libraries.bytes as u64;
        let avail = available.min(total.saturating_sub(usage));
        let virtual_total = img.jit_len() as u64 - GRANULARITY;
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

#[unsafe(no_mangle)]
extern "C" fn black_host_memory(total: &mut u64, available: &mut u64) {
    (*total, *available) = host_memory();
}

impl System {
    pub(super) fn query(
        &self,
        img: &mut Image,
        address: u64,
        buffer: u64,
        cap: u64,
    ) -> Result<u64> {
        let limit = img.jit_len() as u64;
        if cap < 48 || address >= limit {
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
        let low = 0x3_0000_0000;
        let bases = [low, low + (1 << 31), low + (1 << 34), LIMIT - GRANULARITY];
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
        }
        assert_eq!(sys.virtual_free(&mut image, base, 0, 0x4000), Ok(1));
        assert_eq!(sys.virtual_free(&mut image, base, 0, 0x4000), Ok(1));
        assert_eq!(sys.virtual_free(&mut image, base, 0, 0x8000), Ok(1));
        assert_eq!(sys.virtual_free(&mut image, base, 0, 0x8000), Ok(0));
        assert_eq!(sys.private.committed, 0);
        assert!(sys.reservations.is_empty());
    }

    #[test]
    fn thousands_of_blocks_fill_the_space_in_order_and_reuse_the_first_hole() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        fn alloc(sys: &mut System, img: &mut Image, len: u64) -> u64 {
            sys.virtual_alloc(img, 0, len, 0x3000, 4).unwrap()
        }
        for i in 0..5000 {
            let p = alloc(&mut sys, &mut img, GRANULARITY);
            assert_eq!(p, BASE + i * GRANULARITY);
        }
        let hole = BASE + 700 * GRANULARITY;
        assert_eq!(sys.virtual_free(&mut img, hole, 0, 0x8000), Ok(1));
        // A block that does not fit in the hole leaves it for a smaller one.
        let end = BASE + 5000 * GRANULARITY;
        assert_eq!(alloc(&mut sys, &mut img, 2 * GRANULARITY), end);
        assert_eq!(alloc(&mut sys, &mut img, PAGE), hole);
        let next = alloc(&mut sys, &mut img, GRANULARITY);
        assert_eq!(next, end + 2 * GRANULARITY);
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
            sys.virtual_alloc(&mut img, p, COMMIT_LIMIT + PAGE, COMMIT, 4),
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
}

#[cfg(test)]
mod page_tests {
    use super::*;
    use crate::pe::arena::page_size;

    #[test]
    fn addresses_below_pe_and_above_four_gib_are_not_folded() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let limit = img.jit_len() as u64;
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
