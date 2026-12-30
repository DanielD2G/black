use super::{Image, Result};
use crate::native::CodeWatch;
use libc::{PROT_NONE, PROT_READ, PROT_WRITE};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ops::{Index, IndexMut, Range, RangeFrom, RangeTo};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

const RW: i32 = PROT_READ | PROT_WRITE;
const PAGE: usize = 4096;

// Guest addresses are host addresses when the main arena starts at zero. Only
// one arena can. Compiled code depends on it, so a process keeps its first mode.
static FLAT: AtomicBool = AtomicBool::new(false);
// Android never maps the first pages, and neither does Windows.
const LOWEST: usize = 0x10000;
const GIB: usize = 1 << 30;
const SPACES: [usize; 7] = [192, 128, 64, 32, 16, 8, 4];

fn spaces() -> impl Iterator<Item = usize> {
    static MAX: std::sync::LazyLock<usize> =
        std::sync::LazyLock::new(|| match std::env::var("BLACK_SPACE").as_deref() {
            Ok("64") => 64,
            Ok("128") => 128,
            _ => 192,
        });
    let max = if crate::wow::enabled() { 64 } else { *MAX };
    SPACES
        .into_iter()
        .filter(move |&size| size <= max)
        .map(|size| size * GIB)
}

/// Whether translated code can use a guest address as it is.
pub(crate) fn flat() -> bool {
    FLAT.load(Relaxed)
}

pub struct Arena {
    // Zero in the flat mode, which NonNull cannot hold.
    base: usize,
    // The tables wrap at a power of two. Only addresses below limit are mapped.
    capacity: usize,
    limit: usize,
    origin: usize,
    len: usize,
    // Zero means uncommitted. PAGE_NOACCESS (1) still owns its contents.
    pages: Vec<u8>,
    // Contiguous Rust slices stop at the first hole. Never materialize a slice
    // of the entire address space, even temporarily for indexing.
    readable: BTreeMap<usize, usize>,
    watch: CodeWatch,
    pub(crate) on_code_write: Option<std::rc::Rc<dyn Fn()>>,
    restore: RefCell<Vec<Range<usize>>>,
    shared: Vec<Alias>,
    // Where DLLs were installed, and how often their pages or those of the
    // main image changed.
    modules: Vec<Range<u64>>,
    layout: u64,
}

#[derive(Debug)]
struct Alias {
    range: Range<usize>,
    section: usize,
    offset: usize,
}

#[cfg(test)]
thread_local! {
    // Android's emulated TLS expands the const initializer into a lazy shim.
    #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
    static LOGICAL_PAGE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(crate) fn page_size() -> usize {
    #[cfg(test)]
    if let page @ 1.. = LOGICAL_PAGE.get() {
        return page;
    }
    static PAGE_SIZE: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *PAGE_SIZE.get_or_init(|| {
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as usize;
        assert!(page.is_power_of_two() && (4096..=65536).contains(&page));
        page
    })
}

// The Windows page table stays at 4 KiB even when mprotect covers four entries.
fn host_span(start: usize, end: usize, page: usize) -> Range<usize> {
    start & !(page - 1)..end.next_multiple_of(page)
}

fn full_pages(start: usize, end: usize, page: usize) -> Range<usize> {
    let first = start.next_multiple_of(page).min(end);
    first..(end & !(page - 1)).max(first)
}

fn permissions(pages: &[u8], start: usize, page: usize) -> i32 {
    let i = start / PAGE;
    pages[i..i + page / PAGE]
        .iter()
        .fold(PROT_NONE, |bits, &p| bits | host(p))
}

fn host(prot: u8) -> i32 {
    match prot {
        4 | 0x40 => RW,
        2 | 0x20 => PROT_READ,
        _ => PROT_NONE,
    }
}

impl std::fmt::Debug for Arena {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Arena")
            .field("capacity", &self.capacity)
            .field("limit", &self.limit)
            .field("len", &self.len)
            .finish_non_exhaustive()
    }
}
impl Arena {
    #[cfg(any(test, all(target_os = "android", feature = "apk")))]
    pub(crate) fn probe() -> Result<(Self, *mut u8, u32)> {
        let arena = Self::reserve(PAGE, 0x1000_0000, true)?;
        let base = arena.host(0);
        let bits = arena.capacity.ilog2();
        Ok((arena, base, bits))
    }

    pub(crate) fn stop_jit(&self) {
        if let Some(stop) = &self.on_code_write {
            stop();
        }
    }

    // An app process keeps its Java heap in this range, and then the arena
    // goes wherever the kernel likes. BLACK_FLAT=0 always does that.
    #[cfg(all(target_os = "android", not(test)))]
    fn reserve_low() -> Option<usize> {
        if std::env::var("BLACK_FLAT").as_deref() == Ok("0") {
            return None;
        }
        // Missing from libc for Android. An older kernel takes the address as
        // a hint, so check where the mapping went.
        const NOREPLACE: i32 = 0x10_0000; // MAP_FIXED_NOREPLACE
        for limit in spaces().take_while(|&limit| limit >= 64 * GIB) {
            let size = limit + page_size() - LOWEST;
            let ptr = unsafe {
                libc::mmap(
                    std::ptr::without_provenance_mut(LOWEST),
                    size,
                    PROT_NONE,
                    libc::MAP_ANON | libc::MAP_PRIVATE | libc::MAP_NORESERVE | NOREPLACE,
                    -1,
                    0,
                )
            };
            if ptr == libc::MAP_FAILED {
                continue;
            }
            if ptr.addr() == LOWEST {
                return Some(limit);
            }
            unsafe { libc::munmap(ptr, size) };
        }
        None
    }

    #[cfg(not(all(target_os = "android", not(test))))]
    fn reserve_low() -> Option<usize> {
        None
    }

    pub(super) fn reserve(len: usize, preferred: usize, main: bool) -> Result<Self> {
        if main && let Some(limit) = Self::reserve_low() {
            if len == 0 || preferred > limit - len.min(limit) || preferred < LOWEST {
                // The general path picks another origin.
                unsafe {
                    libc::munmap(
                        std::ptr::without_provenance_mut(LOWEST),
                        limit + page_size() - LOWEST,
                    )
                };
            } else {
                FLAT.store(true, Relaxed);
                eprintln!(
                    "guest memory starts at host address zero, {} GiB",
                    limit / GIB
                );
                return Ok(Self::with(0, limit, preferred, len));
            }
        }
        if main && flat() {
            return Err("a second guest needs its own process".into());
        }
        Self::reserve_with(len, preferred, main, |size| unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                size,
                PROT_NONE,
                libc::MAP_ANON | libc::MAP_PRIVATE | libc::MAP_NORESERVE,
                -1,
                0,
            )
        })
    }

    fn reserve_with(
        len: usize,
        preferred: usize,
        main: bool,
        mut map: impl FnMut(usize) -> *mut libc::c_void,
    ) -> Result<Self> {
        let page = page_size();
        let temporary = len
            .checked_next_power_of_two()
            .ok_or("guest size")?
            .max(page);
        let mut error = None;
        // Keep temporary DLL arenas just large enough for the image.
        for size in spaces() {
            let limit = if main { size } else { temporary };
            if len == 0 || len > limit || limit > SPACES[0] * GIB {
                break;
            }
            let origin = if !main {
                0
            } else if preferred <= limit - len {
                preferred
            } else if 0x1000_0000 <= limit - len {
                0x1000_0000
            } else {
                break;
            };
            let size = limit + 2 * page;
            let ptr = map(size);
            if ptr == libc::MAP_FAILED {
                let err = std::io::Error::last_os_error();
                if !main {
                    return Err(format!("guest reservation: {err}"));
                }
                eprintln!("guest reservation {} GiB failed: {err}", limit / GIB);
                error = Some(err);
                continue;
            }
            // Only anonymous, untagged VAs enter x27. Never mask a tagged
            // heap pointer or change process-wide ART/MTE configuration.
            if ptr.is_null() || ptr.addr().saturating_add(size - 1) >> 56 != 0 {
                unsafe { libc::munmap(ptr, size) };
                return Err("invalid guest mapping address".into());
            }
            let base = ptr.addr() + page_size();
            if main {
                eprintln!(
                    "guest memory starts at host address {base:#x}, {} GiB",
                    limit / GIB
                );
            }
            ptr.expose_provenance();
            return Ok(Self::with(base, limit, origin, len));
        }
        Err(error.map_or_else(
            || "invalid guest size".into(),
            |e| format!("guest reservation: {e}"),
        ))
    }

    fn with(base: usize, limit: usize, origin: usize, len: usize) -> Self {
        let capacity = limit.next_power_of_two();
        let mut arena = Self {
            base,
            limit,
            capacity,
            origin,
            len: 0,
            pages: vec![0; capacity / PAGE],
            readable: BTreeMap::new(),
            watch: CodeWatch::new(capacity),
            on_code_write: None,
            restore: RefCell::default(),
            shared: vec![],
            modules: vec![],
            layout: 0,
        };
        arena.commit(origin, origin + len, 4);
        arena
    }

    fn host(&self, va: usize) -> *mut u8 {
        std::ptr::with_exposed_provenance_mut(self.base.wrapping_add(va))
    }

    #[cfg(test)]
    pub(crate) fn new(len: usize, grow: bool) -> Result<Self> {
        Self::reserve(len, 0, grow)
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub(super) fn origin(&self) -> usize {
        self.origin
    }

    // Preserve PE-relative indices, including for allocations below ImageBase.
    // Only Rust indices rotate. The actual host pointer is always BASE + VA.
    pub(crate) fn offset(&self, va: u64) -> usize {
        (va as usize).wrapping_sub(self.origin) & (self.capacity - 1)
    }

    fn va(&self, offset: usize) -> usize {
        (self.origin + offset) & (self.capacity - 1)
    }

    fn host_range(&self, start: usize, end: usize) -> Range<usize> {
        host_span(start, end, page_size())
    }

    // A mapping change stops native execution. Neither vector moves while
    // a flight borrows this permission map.
    pub(crate) fn import_permissions(&self) -> *const u8 {
        self.pages.as_ptr()
    }

    pub(crate) fn atomic_ptr(&self, index: usize, len: usize, write: bool) -> Result<*mut u8> {
        let va = self
            .checked(&(index..index.checked_add(len).ok_or("atomic span")?))
            .ok_or("unmapped atomic span")?;
        if write {
            self.prepare_write(va, len);
        }
        Ok(self.host(va))
    }

    pub(crate) fn page_span(&self, va: usize, len: usize) -> &[u8] {
        &self.pages[va / PAGE..(va + len).div_ceil(PAGE)]
    }

    fn union(&self, start: usize) -> i32 {
        permissions(&self.pages, start, page_size())
    }

    fn try_protect(&self, start: usize, end: usize, prot: i32) -> bool {
        if start == end {
            return true;
        }
        assert!(start < end && end <= self.limit);
        let ptr = self.host(start);
        unsafe { libc::mprotect(ptr.cast(), end - start, prot) == 0 }
    }

    fn protect(&self, start: usize, end: usize, prot: i32) {
        assert!(
            self.try_protect(start, end, prot),
            "mprotect {start:#x}..{end:#x}: {}",
            std::io::Error::last_os_error()
        );
    }

    // The two boundary pages may also cover unchanged Windows pages. Set their
    // union before publishing any new permissions to native threads.
    fn set_host_rights(&self, start: usize, end: usize, prot: u8) -> bool {
        let range = self.host_range(start, end);
        let rights = host(prot);
        if rights == RW || range == (start..end) {
            return self.try_protect(range.start, range.end, rights);
        }
        let page = page_size();
        let edge = |at| {
            let mut union = rights;
            for va in (at..at + page).step_by(PAGE) {
                if va < start || va >= end {
                    union |= host(self.pages[va / PAGE]);
                }
            }
            self.try_protect(at, at + page, union)
        };
        if range.end == range.start + page {
            return edge(range.start);
        }
        let middle = full_pages(start, end, page);
        if (start == middle.start || edge(range.start))
            && (end == middle.end || edge(middle.end))
            && self.try_protect(middle.start, middle.end, rights)
        {
            return true;
        }
        self.apply(range);
        false
    }

    fn apply(&self, range: Range<usize>) {
        let mut start = range.start;
        let mut previous = None;
        for page in range.clone().step_by(page_size()) {
            let mut prot = self.union(page);
            if prot & PROT_WRITE != 0 && self.watch.protected(page as u64) {
                prot &= !PROT_WRITE;
            }
            if let Some(old) = previous
                && old != prot
            {
                self.protect(start, page, old);
                start = page;
            }
            previous = Some(prot);
        }
        if let Some(prot) = previous {
            self.protect(start, range.end, prot);
        }
    }

    fn set_readable(&mut self, va: usize, end: usize, read: bool) {
        let mut lo = self.offset(va as u64);
        let mut hi = lo + end - va;
        assert!(hi <= self.capacity);
        self.len = self.len.max(hi);
        if let Some((&a, &b)) = self.readable.range(..=lo).next_back()
            && b >= lo
        {
            self.readable.remove(&a);
            if read {
                lo = a;
                hi = hi.max(b);
            } else {
                if a < lo {
                    self.readable.insert(a, lo);
                }
                if hi < b {
                    self.readable.insert(hi, b);
                }
            }
        }
        while let Some((&a, &b)) = self.readable.range(lo..).next() {
            if a > hi || (!read && a == hi) {
                break;
            }
            self.readable.remove(&a);
            if read {
                hi = hi.max(b);
            } else if hi < b {
                self.readable.insert(hi, b);
                break;
            }
        }
        if read {
            self.readable.insert(lo, hi);
        }
    }

    pub(super) fn add_module(&mut self, range: Range<u64>) {
        if !self.modules.contains(&range) {
            self.modules.push(range);
        }
    }

    pub(crate) fn commit(&mut self, start: usize, end: usize, prot: u8) {
        assert!(self.try_commit(start, end, prot));
    }

    fn try_commit(&mut self, start: usize, end: usize, prot: u8) -> bool {
        assert!(start < end && end <= self.limit);
        let range = self.host_range(start, end);
        // Nothing can run from or point into pages that were never committed.
        // Native threads may then continue while the range appears. Translated
        // code beside it in the same host page loses its write protection.
        if self.pages[start / PAGE..end.div_ceil(PAGE)]
            .iter()
            .any(|&p| p != 0)
            || range
                .clone()
                .step_by(page_size())
                .any(|page| self.watch.protected(page as u64))
        {
            let steps = &mut crate::timeline::Steps::new();
            steps.next("commit-stop", (end - start) as u64);
            self.stop_jit();
            self.watch
                .invalidate_code(range.start as u64..range.end as u64);
            steps.next("", 0);
        }
        // Native threads trust the table, so the memory has to be there first.
        if !self.set_host_rights(start, end, prot) {
            return false;
        }
        std::sync::atomic::fence(std::sync::atomic::Ordering::Release);
        self.pages[start / PAGE..end.div_ceil(PAGE)].fill(prot);
        self.set_readable(start, end, prot > 1);
        true
    }

    pub(super) fn sections(&mut self, start: usize, prot: &[u8]) {
        let first = start / PAGE;
        self.pages[first..first + prot.len()].copy_from_slice(prot);
        self.apply(self.host_range(start, start + prot.len() * PAGE));
    }

    pub(crate) fn unmap(&mut self, start: usize, end: usize) {
        assert!(self.try_unmap(start, end));
    }

    pub(crate) fn try_unmap(&mut self, start: usize, end: usize) -> bool {
        assert!(start < end && end <= self.limit);
        let range = self.host_range(start, end);
        let steps = &mut crate::timeline::Steps::new();
        steps.next("unmap-stop", (end - start) as u64);
        self.stop_jit();
        self.watch
            .invalidate_code(range.start as u64..range.end as u64);
        steps.next("unmap", (end - start) as u64);
        let shared = self.shared.iter().any(|a| a.range == (start..end));
        // MAP_SHARED views own the rounded host span (view bases are 64K aligned).
        // Replacing their tail instead of clearing it avoids changing other views.
        let end = if shared { range.end } else { end };
        let full = full_pages(start, end, page_size());
        let (first, last) = (full.start, full.end);
        // Do not replace a host page containing a live neighbouring guest page.
        for edge in [start..first, last..end] {
            if !edge.is_empty() {
                let r = self.host_range(edge.start, edge.end);
                if !self.try_protect(r.start, r.end, RW) {
                    if start < first && edge.start != start {
                        self.apply(range.start..range.start + page_size());
                    }
                    return false;
                }
            }
        }
        if first < last {
            let ptr = self.host(first);
            let new = unsafe {
                libc::mmap(
                    ptr.cast(),
                    last - first,
                    PROT_NONE,
                    libc::MAP_PRIVATE | libc::MAP_ANON | libc::MAP_FIXED | libc::MAP_NORESERVE,
                    -1,
                    0,
                )
            };
            if new != ptr.cast() {
                if start < first {
                    self.apply(range.start..range.start + page_size());
                }
                if last < end {
                    self.apply(last..range.end);
                }
                return false;
            }
        }
        self.shared.retain(|a| a.range.start != start);
        for edge in [start..first, last..end] {
            if !edge.is_empty() {
                unsafe { self.host(edge.start).write_bytes(0, edge.len()) };
            }
        }
        self.pages[start / PAGE..end.div_ceil(PAGE)].fill(0);
        self.set_readable(start, end, false);
        if start < first {
            self.apply(range.start..range.start + page_size());
        }
        if last < end {
            self.apply(last..range.end);
        }
        steps.next("", 0);
        true
    }

    pub(crate) fn map_file(
        &mut self,
        start: usize,
        len: usize,
        fd: i32,
        offset: usize,
        shared: Option<usize>,
        prot: u8,
    ) -> bool {
        let page = page_size();
        if !start.is_multiple_of(page)
            || !offset.is_multiple_of(page)
            || len == 0
            || start > self.limit
            || len > self.limit - start
        {
            return false;
        }
        let end = start + len;
        let span = len.next_multiple_of(page);
        if self.pages[start / PAGE..(start + span) / PAGE]
            .iter()
            .any(|&p| p != 0)
        {
            return false;
        }
        self.stop_jit();
        self.watch
            .invalidate_code(start as u64..(start + span) as u64);
        let flags = if shared.is_some() {
            libc::MAP_SHARED
        } else {
            libc::MAP_PRIVATE
        };
        let ptr = self.host(start);
        let new = unsafe {
            libc::mmap(
                ptr.cast(),
                span,
                host(prot),
                flags | libc::MAP_FIXED,
                fd,
                offset as _,
            )
        };
        if new == libc::MAP_FAILED {
            return false;
        }
        if let Some(section) = shared {
            self.shared.push(Alias {
                range: start..end,
                section,
                offset,
            });
        }
        self.set_readable(start, end, true);
        self.pages[start / PAGE..end.div_ceil(PAGE)].fill(prot);
        true
    }

    fn aliases(&self, range: Range<usize>, mut visit: impl FnMut(Range<usize>)) {
        for a in &self.shared {
            let lo = range.start.max(a.range.start);
            let hi = range.end.min(a.range.end);
            if lo >= hi {
                continue;
            }
            let from = a.offset + lo - a.range.start;
            let to = from + hi - lo;
            for other in &self.shared {
                if a.section != other.section || a.range.start == other.range.start {
                    continue;
                }
                let start = from.max(other.offset);
                let end = to.min(other.offset + other.range.len());
                if start < end {
                    let mapped = other.range.start + start - other.offset;
                    visit(mapped..mapped + end - start);
                }
            }
        }
    }

    #[inline]
    fn prepare_write(&self, va: usize, len: usize) {
        self.prepare_store(va, len, None);
    }

    // Return false only if the scalar was already written through the
    // private view. Ordinary stores need just the usual watch lookup.
    #[inline]
    fn prepare_store(&self, va: usize, len: usize, _scalar: Option<u64>) -> bool {
        if len == 0 {
            return true;
        }
        // All shared views are mixed and therefore never linked. We need
        // only check the host pages directly covered by this write.
        let range = va as u64..(va + len) as u64;
        if self.watch.overlaps(range.clone()) {
            #[cfg(target_os = "macos")]
            if let Some(value) = _scalar
                && self.on_code_write.is_none()
                && self.pages[va / PAGE] == 4
                && self.watch.store_data(va, len, value)
            {
                return false;
            }
            self.stop_jit();
            self.watch.invalidate_code(range);
        }
        // Loader patches can target RO pages. Restore their Windows protection
        // before native entry, without touching unrelated watched pages.
        let pages = &self.pages[va / PAGE..(va + len).div_ceil(PAGE)];
        if pages.iter().any(|&p| host(p) != RW) {
            let range = self.host_range(va, va + len);
            self.protect(range.start, range.end, RW);
            self.restore.borrow_mut().push(range);
        }
        true
    }

    #[inline]
    pub(super) fn put<const N: usize>(&mut self, p: usize, value: u64) {
        if let Some(dst) = self.write_range(p..p + N, Some(value)) {
            dst.copy_from_slice(&value.to_le_bytes()[..N]);
        }
    }

    #[inline]
    fn write_range(&mut self, r: Range<usize>, scalar: Option<u64>) -> Option<&mut [u8]> {
        let va = self
            .checked(&r)
            .unwrap_or_else(|| panic!("invalid guest range {r:x?}"));
        if !self.prepare_store(va, r.len(), scalar) {
            return None;
        }
        Some(unsafe { std::slice::from_raw_parts_mut(self.host(va), r.len()) })
    }

    pub(crate) fn end(&self, p: usize) -> usize {
        self.readable
            .range(..=p)
            .next_back()
            .map_or(p, |(_, &end)| end.max(p))
    }

    #[inline]
    fn checked(&self, range: &Range<usize>) -> Option<usize> {
        if range.start > range.end || range.end > self.len {
            return None;
        }
        let va = self.va(range.start);
        if range.is_empty() {
            return Some(va);
        }
        if range.len() > self.capacity - va {
            return None;
        }
        let last = (va + range.len() - 1) >> 12;
        let first = va >> 12;
        if first == last {
            return (self.pages[first] > 1).then_some(va);
        }
        self.pages[first..=last]
            .iter()
            .all(|&p| p > 1)
            .then_some(va)
    }

    #[inline]
    pub fn get(&self, range: impl std::ops::RangeBounds<usize>) -> Option<&[u8]> {
        use std::ops::Bound::*;
        let start = match range.start_bound() {
            Included(&p) => p,
            Unbounded => 0,
            _ => return None,
        };
        let end = match range.end_bound() {
            Excluded(&p) => p,
            Unbounded => self.end(start),
            _ => return None,
        };
        let va = self.checked(&(start..end))?;
        Some(unsafe { std::slice::from_raw_parts(self.host(va), end - start) })
    }

    pub fn copy_within(&mut self, from: Range<usize>, dest: usize) {
        let src = self.checked(&from).expect("invalid guest copy source");
        let dst = self
            .checked(&(dest..dest + from.len()))
            .expect("invalid guest copy destination");
        self.prepare_write(dst, from.len());
        let mut overlap = false;
        if !self.shared.is_empty() {
            self.aliases(src..src + from.len(), |r| {
                overlap |= r.start < dst + from.len() && dst < r.end;
            });
        }
        if overlap {
            let bytes = self[from].to_vec();
            self[dest..dest + bytes.len()].copy_from_slice(&bytes);
            return;
        }
        unsafe { std::ptr::copy(self.host(src), self.host(dst), from.len()) };
    }

    #[cfg(test)]
    pub(crate) fn resize(&mut self, len: usize, byte: u8) {
        let old = self.len;
        assert!(old <= len && len <= self.capacity);
        if old < len {
            let start = self.va(old);
            self.commit(start, start + len - old, 4);
            if byte != 0 {
                self[old..len].fill(byte);
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn extend_from_slice(&mut self, src: &[u8]) {
        let old = self.len;
        self.resize(old + src.len(), 0);
        self[old..].copy_from_slice(src);
    }

    #[cfg(test)]
    pub fn to_vec(&self) -> Vec<u8> {
        self.readable
            .iter()
            .flat_map(|(&s, &e)| self[s..e].iter().copied())
            .collect()
    }
}

impl Index<Range<usize>> for Arena {
    type Output = [u8];
    #[inline]
    fn index(&self, r: Range<usize>) -> &[u8] {
        self.get(r.clone())
            .unwrap_or_else(|| panic!("invalid guest range {r:x?}"))
    }
}
impl IndexMut<Range<usize>> for Arena {
    #[inline]
    fn index_mut(&mut self, r: Range<usize>) -> &mut [u8] {
        self.write_range(r, None).unwrap()
    }
}
impl Index<usize> for Arena {
    type Output = u8;
    fn index(&self, p: usize) -> &u8 {
        &self[p..p + 1][0]
    }
}
impl IndexMut<usize> for Arena {
    fn index_mut(&mut self, p: usize) -> &mut u8 {
        &mut self[p..p + 1][0]
    }
}
impl Index<RangeFrom<usize>> for Arena {
    type Output = [u8];
    fn index(&self, r: RangeFrom<usize>) -> &[u8] {
        &self[r.start..self.end(r.start)]
    }
}
impl IndexMut<RangeFrom<usize>> for Arena {
    fn index_mut(&mut self, r: RangeFrom<usize>) -> &mut [u8] {
        let end = self.end(r.start);
        &mut self[r.start..end]
    }
}
impl Index<RangeTo<usize>> for Arena {
    type Output = [u8];
    fn index(&self, r: RangeTo<usize>) -> &[u8] {
        &self[0..r.end]
    }
}
impl IndexMut<RangeTo<usize>> for Arena {
    fn index_mut(&mut self, r: RangeTo<usize>) -> &mut [u8] {
        &mut self[0..r.end]
    }
}

impl PartialEq for Arena {
    fn eq(&self, other: &Self) -> bool {
        self.readable == other.readable
            && self
                .readable
                .iter()
                .all(|(&s, &e)| self[s..e] == other[s..e])
    }
}

impl Drop for Arena {
    fn drop(&mut self) {
        let start = self.base.wrapping_sub(page_size());
        let (start, end) = if self.base == 0 {
            (LOWEST, self.limit + page_size())
        } else {
            (start, self.base + self.limit + page_size())
        };
        unsafe {
            libc::munmap(std::ptr::with_exposed_provenance_mut(start), end - start);
        }
    }
}

impl Image {
    pub(crate) fn jit_base(&self) -> *mut u8 {
        self.mem.host(0)
    }
    pub(crate) fn jit_len(&self) -> usize {
        self.mem.limit
    }
    pub(crate) fn code_watch(&self) -> &CodeWatch {
        &self.mem.watch
    }
    #[cfg(test)]
    pub(super) fn shared_code(&self, start: u64, end: u64) -> bool {
        let mut hit = false;
        self.mem.aliases(start as usize..end as usize, |range| {
            let (lo, hi) = (range.start as u64, range.end as u64);
            hit |= self.exec.iter().any(|r| lo < r.end && hi > r.start)
                || self.windows.iter().any(|w| {
                    super::page_rights(w.protection) & 0x60 != 0
                        && lo < w.start + w.size
                        && hi > w.start
                });
        });
        hit
    }
    pub(crate) fn has_shared_alias(&self, va: u64) -> bool {
        self.mem
            .shared
            .iter()
            .any(|a| a.range.contains(&(va as usize)))
    }
    pub(crate) fn host_protection(&self, va: u64) -> i32 {
        if va >= self.jit_len() as u64 {
            return PROT_NONE;
        }
        self.mem.union(va as usize & !(page_size() - 1))
    }
    // A writable host page can contain separate Windows RX and RW pages.
    // Never treat a write to a page with writable code as a data-only burst.
    pub(crate) fn separate_code_and_data(&self, host_page: u64) -> bool {
        let pages = self.mem.page_span(host_page as usize, page_size());
        pages.contains(&0x20) && pages.contains(&4) && !pages.contains(&0x40)
    }
    pub(crate) fn sync_memory(&self) {
        for range in self.mem.restore.borrow_mut().drain(..) {
            self.mem.apply(range);
        }
    }
    pub(crate) fn protect_pages(&mut self, start: u64, end: u64, prot: u64) {
        assert!(self.try_protect_pages(start, end, prot, None));
    }

    pub(crate) fn try_protect_pages(
        &mut self,
        start: u64,
        end: u64,
        prot: u64,
        output: Option<(usize, u32)>,
    ) -> bool {
        // The old protection can be written into the very page losing write access.
        let undo = output.map(|(p, old)| {
            let before: [u8; 4] = self.mem[p..p + 4].try_into().unwrap();
            self.mem[p..p + 4].copy_from_slice(&old.to_le_bytes());
            (p, before)
        });
        let byte = super::page_rights(prot);
        if !self.mem.try_commit(start as usize, end as usize, byte) {
            if let Some((p, before)) = undo {
                self.mem[p..p + 4].copy_from_slice(&before);
            }
            return false;
        }
        self.change_layout(start, end);
        // The loader records exact DLL code ranges. A later VirtualProtect
        // revoking execution must not leave one of those ranges executable.
        if start.wrapping_sub(self.base) >= self.main_len as u64
            && byte & 0x60 == 0
            && self.exec.iter().any(|r| start < r.end && r.start < end)
        {
            let mut keep = Vec::with_capacity(self.exec.len() + 1);
            for r in self.exec.drain(..) {
                if end <= r.start || r.end <= start {
                    keep.push(r);
                    continue;
                }
                if r.start < start {
                    keep.push(r.start..start);
                }
                if end < r.end {
                    keep.push(end..r.end);
                }
            }
            self.exec = keep.into();
        }
        true
    }
    // Native code that remembers what a module contained compares this
    // number. The mapping changes below stop every native flight first.
    pub(crate) fn layout(&self) -> u64 {
        self.mem.layout
    }
    fn change_layout(&mut self, start: u64, end: u64) {
        let main = self.base..self.gs;
        if std::iter::once(&main)
            .chain(&self.mem.modules)
            .any(|m| start < m.end && m.start < end)
        {
            self.mem.layout += 1;
        }
    }
    pub(crate) fn unmap_pages(&mut self, start: u64, len: u64) {
        self.change_layout(start, start + len);
        self.mem.unmap(start as usize, (start + len) as usize);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logical_4k_and_16k_protection_and_discard() {
        for page in [4096, 16384] {
            let pages = [2, 4, 0, 1, 0x20, 1, 0, 0];
            assert_eq!(
                permissions(&pages, 0, page),
                if page == PAGE { PROT_READ } else { RW }
            );
            assert_eq!(permissions(&pages, 4 * PAGE, page), PROT_READ);
            for i in 0..8 {
                for j in i + 1..=8 {
                    let (lo, hi) = (i * PAGE, j * PAGE);
                    let span = host_span(lo, hi, page);
                    let full = full_pages(lo, hi, page);
                    for base in (0..8 * PAGE).step_by(page) {
                        assert_eq!(span.contains(&base), base < hi && base + page > lo);
                        assert_eq!(full.contains(&base), base >= lo && base + page <= hi);
                    }
                }
            }
        }
    }

    #[test]
    fn fragmented_reservation_relocates_without_tags() {
        let mut attempts = vec![];
        let mut arena = Arena::reserve_with(PAGE, 0x1_4000_0000, true, |size| {
            let capacity = size - 2 * page_size();
            attempts.push(capacity / GIB);
            if capacity > 1 << 32 {
                return libc::MAP_FAILED;
            }
            unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    size,
                    PROT_NONE,
                    libc::MAP_ANON | libc::MAP_PRIVATE | libc::MAP_NORESERVE,
                    -1,
                    0,
                )
            }
        })
        .unwrap();
        let expected = match std::env::var("BLACK_SPACE").as_deref() {
            Ok("64") => vec![64, 32, 16, 8, 4],
            Ok("128") => vec![128, 64, 32, 16, 8, 4],
            _ => vec![192, 128, 64, 32, 16, 8, 4],
        };
        assert_eq!(attempts, expected);
        crate::wow::narrow(|| assert_eq!(spaces().next(), Some(64 * GIB)));
        assert_eq!(arena.origin(), 0x1000_0000);
        assert_eq!(arena.base >> 56, 0);
        arena[0] = 42;
        assert_eq!(unsafe { *arena.host(arena.origin()) }, 42);
        assert!(Arena::new(usize::MAX, true).is_err());
    }

    #[test]
    fn mapped_view_tracks_partial_final_guest_page() {
        use std::os::fd::AsRawFd;
        let page = page_size();
        let file = std::fs::File::open(std::env::current_exe().unwrap()).unwrap();
        let mut mem = Arena::new(page * 2, false).unwrap();
        mem.unmap(0, page * 2);
        assert!(mem.map_file(0, PAGE + 1, file.as_raw_fd(), 0, None, 2));
        assert_eq!(mem.page_span(0, PAGE + 1), &[2, 2]);
        assert_eq!(mem.get(PAGE..PAGE + 1).unwrap().len(), 1);
    }

    #[test]
    fn logical_16k_arena_on_4k_kernel() {
        if page_size() == PAGE {
            // The kernel accepts multiples of its physical page. Only this
            // pthread groups four pages for mprotect, file views and JIT.
            std::thread::spawn(|| {
                LOGICAL_PAGE.set(16384);
                discarded_guest_pages_preserve_host_page_neighbors();
                mapped_view_tracks_partial_final_guest_page();
                mixed_pe_recovers_links_after_writes_to_neighbouring_data();
                let mut pages = crate::native::Pages::new();
                pages.pack = false;
                let entry = pages.publish(&[0xd65f03c0]).unwrap();
                assert_eq!(pages.active_bytes(), 16384);
                drop(entry);
            })
            .join()
            .unwrap();
        }
    }

    #[test]
    fn mixed_pe_recovers_links_after_writes_to_neighbouring_data() {
        if page_size() == PAGE {
            return; // Exercised by logical_16k_arena_on_4k_kernel.
        }
        for writes in [8u32, 8192] {
            let mut file = crate::tests::pe(&[
                0xb9, 0, 0, 0, 0, // mov ecx, writes
                0xff, 0x03, 0xff, 0xc9, 0x75, 0xfa, // inc dword [rbx]; dec ecx; jnz
                0x8b, 0x03, // mov eax, [rbx]
                0xb9, 0, 0x20, 0, 0, // mov ecx, 8192
                0xff, 0xc0, 0xff, 0xc9, 0x75, 0xfa, // inc eax; dec ecx; jnz
                0xc3,
            ]);
            file[513..517].copy_from_slice(&writes.to_le_bytes());
            file[0x86] = 2;
            let opt = &mut file[0x98..];
            opt[56..60].copy_from_slice(&12288u32.to_le_bytes());
            opt[240 + 39] = 0x60; // RX
            let data = &mut opt[240 + 40..];
            data[8..12].copy_from_slice(&4096u32.to_le_bytes());
            data[12..16].copy_from_slice(&8192u32.to_le_bytes());
            data[39] = 0xc0; // RW

            let mut vm = crate::vm::Vm::new(Image::parse(&file).unwrap());
            vm.tier2 = None; // Count returns from the baseline dispatch table.
            // A shared arena cannot resume private stores through a writable
            // alias. Exercise its fault and rearm path even on macOS.
            vm.image.mem.on_code_write = Some(std::rc::Rc::new(|| {}));
            let ip = vm.image.entry;
            let data = ip + 4096;
            vm.cpu.gpr[3] = data;
            assert_eq!(vm.run(), Ok(u64::from(writes) + 8192));
            assert_eq!(vm.image.read64(data), Ok(u64::from(writes)));
            let (_, faults, mixed) = vm.image.code_watch().counts();
            assert!(
                (3..=16).contains(&faults),
                "{writes} writes, {faults} faults"
            );
            assert_eq!(mixed, 0);
            assert!(vm.image.code_watch().protected(ip));
            if writes == 8 {
                assert!(vm.returns < 100, "{} host returns", vm.returns);
            }
            // The same store must fault if redirected onto the RX subpage.
            vm.cpu.gpr[3] = ip;
            assert!(vm.run().is_err());
            assert_eq!(vm.cpu.fault_address, ip);
            assert_eq!(vm.image.code(ip).unwrap()[..25], file[512..537]);
        }
    }

    #[test]
    fn discarded_guest_pages_preserve_host_page_neighbors() {
        let page = page_size();
        let mut mem = Arena::new(page * 5, false).unwrap();
        for offset in (0..page * 2).step_by(PAGE) {
            for size in (PAGE..=page * 3).step_by(PAGE) {
                mem[..page * 5].fill(0xa5);
                mem.unmap(offset, offset + size);
                assert!(mem.get(offset..offset + 1).is_none());
                mem.commit(offset, offset + size, 4);
                assert!(mem[..offset].iter().all(|&x| x == 0xa5));
                assert!(mem[offset..offset + size].iter().all(|&x| x == 0));
                assert!(mem[offset + size..].iter().all(|&x| x == 0xa5));
            }
        }
    }

    #[test]
    fn main_and_relocated_pe_share_the_same_address_rule() {
        let mut file = crate::tests::pe(&[0xc3]);
        let preferred = 1u64 << 40;
        file[0xb0..0xb8].copy_from_slice(&preferred.to_le_bytes());
        assert!(Image::parse(&file).is_err());
        let reloc = 0x98 + 112 + 5 * 8;
        file[reloc..reloc + 4].copy_from_slice(&0x1040u32.to_le_bytes());
        file[reloc + 4..reloc + 8].copy_from_slice(&12u32.to_le_bytes());
        file[0x240..0x244].copy_from_slice(&0x1000u32.to_le_bytes());
        file[0x244..0x248].copy_from_slice(&12u32.to_le_bytes());
        file[0x248..0x24a].copy_from_slice(&0xa080u16.to_le_bytes());
        file[0x280..0x288].copy_from_slice(&(preferred + 0x1000).to_le_bytes());
        for img in [
            Image::parse(&file).unwrap(),
            Image::parse(&crate::tests::pe(&[0xc3])).unwrap(),
        ] {
            assert!(spaces().any(|size| img.jit_len() == size));
            assert_eq!(img.mem.capacity, img.jit_len().next_power_of_two());
            assert_ne!(img.base, preferred);
            if img.base == 0x1000_0000 {
                assert_eq!(img.read64(img.base + 0x1080), Ok(img.entry));
            }
            for va in [img.base, img.entry, img.gs, img.stack] {
                let p = img.offset(va, 1).unwrap();
                assert_eq!(
                    img.mem[p..p + 1].as_ptr(),
                    img.jit_base().wrapping_add(va as usize)
                );
            }
        }
    }
}
