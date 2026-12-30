use super::{NonNull, Result, c_void};
use crate::pe::arena::page_size;
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, PoisonError};

// Translated code calls and jumps all over itself. Were every few pages of it
// a mapping of their own, they would end up gigabytes apart: direct branches
// could not reach, and the processor would forget where the code is mapped.
// One region holds it all, and direct branches reach any part of a region.
const REGION: usize = 128 << 20;
/// What becomes free goes back to the system in ranges from this size on.
const RANGE: usize = 64 << 10;
/// As much at a time, while every guest thread may wait.
const PART: usize = 128 << 10;
/// The next blocks need some memory soon, so this much of it stays.
const SLACK: usize = 1 << 20;

struct Region {
    code: Mapping,
    free: Mutex<Free>,
}

struct Free {
    places: BTreeMap<usize, usize>, // Length by offset, never two in a row.
    // A bit for each page that may have memory, and how much of that is free.
    held: Box<[u64]>,
    spare: usize,
}

static REGIONS: Mutex<Vec<&'static Region>> = Mutex::new(Vec::new());
/// Whether some region has a range to return.
static RETURNS: AtomicBool = AtomicBool::new(false);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Free {
    fn new(len: usize) -> Self {
        Self {
            places: BTreeMap::from([(0, len)]),
            held: vec![0; len.div_ceil(64 * page_size())].into(),
            spare: 0,
        }
    }

    fn holds(&self, at: usize) -> bool {
        let page = at / page_size();
        self.held[page / 64] & 1 << (page % 64) != 0
    }

    fn mark(&mut self, range: Range<usize>, held: bool) {
        for page in range.start / page_size()..range.end / page_size() {
            let bit = 1 << (page % 64);
            if held {
                self.held[page / 64] |= bit;
            } else {
                self.held[page / 64] &= !bit;
            }
        }
    }

    // Skip whole words of pages that were never used or already returned.
    fn last_held(&self, pages: Range<usize>) -> Option<usize> {
        let mut end = pages.end;
        while end > pages.start {
            let word = (end - 1) / 64;
            // The upper limit can fall in the middle of the word.
            let mask = u64::MAX >> (63 - (end - 1) % 64);
            let bits = self.held[word] & mask;
            if bits != 0 {
                let last = word * 64 + 63 - bits.leading_zeros() as usize;
                return (last >= pages.start).then_some(last);
            }
            end = word * 64;
        }
        None
    }

    /// The last free pages with memory. The first ones are taken before them.
    fn returnable(&self) -> Option<Range<usize>> {
        let size = page_size();
        let ranges = self.places.iter().rev().filter(|&(_, &len)| len >= RANGE);
        for (&at, &len) in ranges {
            if let Some(last) = self.last_held(at / size..(at + len) / size) {
                let end = (last + 1) * size;
                let first = end.saturating_sub(PART).max(at);
                let start = (first..last * size)
                    .step_by(size)
                    .rev()
                    .find(|&p| !self.holds(p));
                return Some(start.map_or(first, |page| page + size)..end);
            }
        }
        None
    }
}

pub(super) fn pending_returns() -> bool {
    RETURNS.load(Relaxed)
}

/// Gives some memory of free code back to the system. Says whether it did.
pub(super) fn return_some() -> bool {
    if !pending_returns() {
        return false;
    }
    let regions = lock(&REGIONS);
    if regions.iter().any(|region| region.return_some()) {
        return true;
    }
    RETURNS.store(false, Relaxed);
    false
}

impl Region {
    fn return_some(&self) -> bool {
        // Nobody may take the place meanwhile.
        let mut free = lock(&self.free);
        if free.spare <= SLACK {
            return false;
        }
        let Some(range) = free.returnable() else {
            return false;
        };
        if !self.code.discard(range.clone()) {
            return false;
        }
        free.spare -= range.len();
        free.mark(range, false);
        true
    }

    // The lowest free place, which keeps the code together.
    fn take(&'static self, len: usize) -> Option<Mapping> {
        let mut free = lock(&self.free);
        let (&at, &size) = free.places.iter().find(|&(_, &size)| size >= len)?;
        free.places.remove(&at);
        if size > len {
            free.places.insert(at + len, size - len);
        }
        let pages = (at..at + len).step_by(page_size());
        let held = pages.filter(|&page| free.holds(page)).count() * page_size();
        free.spare -= held;
        if held != len {
            #[cfg(target_vendor = "apple")]
            self.code.reuse(at..at + len);
            free.mark(at..at + len, true);
        }
        Some(Mapping {
            rx: unsafe { self.code.rx.byte_add(at) },
            #[cfg(not(target_vendor = "apple"))]
            rw: unsafe { self.code.rw.byte_add(at) },
            len,
            region: Some((self, at)),
            #[cfg(all(target_os = "android", feature = "apk"))]
            backing: self.code.backing,
        })
    }

    fn give(&self, mut at: usize, mut len: usize) {
        let mut free = lock(&self.free);
        free.spare += len;
        if let Some(next) = free.places.remove(&(at + len)) {
            len += next;
        }
        if let Some((&before, size)) = free.places.range_mut(..at).next_back()
            && before + *size == at
        {
            at = before;
            len += *size;
        }
        free.places.insert(at, len);
        if len >= RANGE && free.spare > SLACK {
            RETURNS.store(true, Relaxed);
        }
    }
}

/// The bytes of all regions, how many of them hold no code, and how many of
/// these still have memory.
pub(super) fn regions() -> [usize; 3] {
    let regions = lock(&REGIONS);
    let mut sum = [regions.len() * REGION, 0, 0];
    for region in regions.iter() {
        let free = lock(&region.free);
        sum[1] += free.places.values().sum::<usize>();
        sum[2] += free.spare;
    }
    sum
}

// It stays mapped until the process ends, and only `free` changes.
unsafe impl Send for Region {}
unsafe impl Sync for Region {}

pub(super) struct Mapping {
    rx: NonNull<c_void>,
    #[cfg(not(target_vendor = "apple"))]
    rw: NonNull<c_void>,
    len: usize,
    region: Option<(&'static Region, usize)>, // Where it goes back to.
    #[cfg(all(target_os = "android", feature = "apk"))]
    pub(super) backing: &'static str,
}

#[cfg(target_vendor = "apple")]
unsafe extern "C" {
    fn sys_icache_invalidate(p: *mut c_void, len: usize);
    fn pthread_jit_write_protect_np(enabled: libc::c_int);
}
#[cfg(not(target_vendor = "apple"))]
unsafe extern "C" {
    fn __clear_cache(start: *mut c_void, end: *mut c_void);
}

fn map(len: usize, prot: i32, flags: i32, fd: i32) -> Result<NonNull<c_void>> {
    let p = unsafe { libc::mmap(std::ptr::null_mut(), len, prot, flags, fd, 0) };
    if p == libc::MAP_FAILED {
        return Err(format!("JIT mmap: {}", std::io::Error::last_os_error()));
    }
    NonNull::new(p).ok_or("null JIT page".into())
}

impl Mapping {
    pub(super) fn len(&self) -> usize {
        self.len
    }

    /// BLACK_CODE_REGION=0 gives each mapping its own place.
    pub(super) fn new(len: usize) -> Result<Self> {
        static ON: std::sync::LazyLock<bool> =
            std::sync::LazyLock::new(|| std::env::var("BLACK_CODE_REGION").as_deref() != Ok("0"));
        if !*ON || len > REGION {
            return Self::alone(len);
        }
        let mut regions = lock(&REGIONS);
        if let Some(found) = regions.iter().find_map(|r| r.take(len)) {
            return Ok(found);
        }
        #[cfg(target_os = "android")]
        let code = Self::huge(REGION).or_else(|_| Self::alone(REGION));
        #[cfg(not(target_os = "android"))]
        let code = Self::alone(REGION);
        let Ok(code) = code else {
            return Self::alone(len);
        };
        let region: &'static Region = Box::leak(Box::new(Region {
            code,
            free: Mutex::new(Free::new(REGION)),
        }));
        regions.push(region);
        region.take(len).ok_or("full JIT region".into())
    }

    #[cfg(target_vendor = "apple")]
    fn alone(len: usize) -> Result<Self> {
        let rx = map(
            len,
            libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC,
            libc::MAP_PRIVATE | libc::MAP_ANON | libc::MAP_JIT,
            -1,
        )?;
        Ok(Self {
            rx,
            len,
            region: None,
        })
    }

    /// BLACK_CODE_HUGE=1 asks for 2 MB pages, which only private memory gets
    /// here. It is then writable where it runs.
    #[cfg(target_os = "android")]
    fn huge(len: usize) -> Result<Self> {
        const PAGE: usize = 2 << 20;
        if std::env::var("BLACK_CODE_HUGE").as_deref() != Ok("1") {
            return Err("small JIT pages".into());
        }
        let private = libc::MAP_PRIVATE | libc::MAP_ANON | libc::MAP_NORESERVE;
        let place = map(len + PAGE, libc::PROT_NONE, private, -1)?;
        let rx = unsafe { place.byte_add(place.addr().get().wrapping_neg() % PAGE) };
        let all = libc::PROT_READ | libc::PROT_WRITE | libc::PROT_EXEC;
        if unsafe { libc::mprotect(rx.as_ptr(), len, all) } != 0
            || unsafe { libc::madvise(rx.as_ptr(), len, libc::MADV_HUGEPAGE) } != 0
        {
            let error = std::io::Error::last_os_error();
            unsafe { libc::munmap(place.as_ptr(), len + PAGE) };
            return Err(format!("large JIT pages: {error}"));
        }
        Ok(Self {
            rx,
            rw: rx,
            len,
            region: None,
            #[cfg(feature = "apk")]
            backing: "private",
        })
    }

    #[cfg(not(target_vendor = "apple"))]
    fn alone(len: usize) -> Result<Self> {
        #[cfg(target_os = "android")]
        {
            // Let Bionic select the platform shared memory implementation.
            // No executable files under the application data directory.
            #[link(name = "android")]
            unsafe extern "C" {
                fn ASharedMemory_create(name: *const libc::c_char, size: usize) -> i32;
            }
            let fd = unsafe { ASharedMemory_create(c"black-jit".as_ptr(), len) };
            let shared = Self::aliases(fd, len, true);
            if shared.is_ok() {
                return shared;
            }
            Self::memfd(len).map_err(|e| format!("ASharedMemory: {}; {e}", shared.err().unwrap()))
        }
        #[cfg(not(target_os = "android"))]
        Self::memfd(len)
    }

    #[cfg(not(target_vendor = "apple"))]
    fn memfd(len: usize) -> Result<Self> {
        // Use the syscall directly so this does not require a new Bionic symbol.
        let fd = unsafe {
            libc::syscall(
                libc::SYS_memfd_create,
                c"black-jit".as_ptr(),
                libc::MFD_CLOEXEC,
            )
        };
        Self::aliases(fd as i32, len, false)
    }

    #[cfg(not(target_vendor = "apple"))]
    fn aliases(fd: i32, len: usize, sized: bool) -> Result<Self> {
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        if fd < 0 {
            return Err(format!("JIT backing: {}", std::io::Error::last_os_error()));
        }
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        if !sized && unsafe { libc::ftruncate(fd.as_raw_fd(), len as libc::off_t) } != 0 {
            return Err(format!(
                "JIT ftruncate: {}",
                std::io::Error::last_os_error()
            ));
        }
        let alias = |mode| {
            map(
                len,
                libc::PROT_READ | mode,
                libc::MAP_SHARED,
                fd.as_raw_fd(),
            )
        };
        let rx = alias(libc::PROT_EXEC)?;
        let rw = alias(libc::PROT_WRITE).inspect_err(|_| unsafe {
            libc::munmap(rx.as_ptr(), len);
        })?;
        Ok(Self {
            rx,
            rw,
            len,
            region: None,
            #[cfg(all(target_os = "android", feature = "apk"))]
            backing: if sized { "ashmem" } else { "memfd" },
        })
    }

    /// Whether the system took the memory of these pages back. They read as
    /// zeros then, or as before until it needs them.
    fn discard(&self, range: Range<usize>) -> bool {
        #[cfg(target_vendor = "apple")]
        let (alias, advice) = (self.rx, libc::MADV_FREE_REUSABLE);
        // Shared memory stays in its file unless a hole takes its place there.
        // Only the alias that can write may ask for one, and both lose it.
        #[cfg(not(target_vendor = "apple"))]
        let (alias, advice) = if self.rw == self.rx {
            (self.rw, libc::MADV_DONTNEED)
        } else {
            (self.rw, libc::MADV_REMOVE)
        };
        let start = unsafe { alias.byte_add(range.start) }.as_ptr();
        if unsafe { libc::madvise(start, range.len(), advice) } == 0 {
            return true;
        }
        static TOLD: std::sync::Once = std::sync::Once::new();
        let error = std::io::Error::last_os_error();
        TOLD.call_once(|| eprintln!("compat code memory stays: {error}"));
        false
    }

    #[cfg(target_vendor = "apple")]
    fn reuse(&self, range: Range<usize>) {
        let start = unsafe { self.rx.byte_add(range.start) }.as_ptr();
        unsafe { libc::madvise(start, range.len(), libc::MADV_FREE_REUSE) };
    }

    #[cfg(all(target_os = "android", feature = "apk"))]
    pub(super) fn verify_aliases(&self) -> Result<()> {
        // Verify actual kernel permissions, including the absence of a
        // private executable alias (execmod) or a writable executable VMA.
        let maps = std::fs::read_to_string("/proc/self/maps").map_err(|e| e.to_string())?;
        for (ptr, mode) in [(self.rx, "r-xs"), (self.rw, "rw-s")] {
            let present = maps.lines().any(|line| {
                let mut fields = line.split_ascii_whitespace();
                let Some((lo, hi)) = fields.next().and_then(|s| s.split_once('-')) else {
                    return false;
                };
                fields.next() == Some(mode)
                    && usize::from_str_radix(lo, 16).is_ok_and(|a| a <= ptr.addr().get())
                    && usize::from_str_radix(hi, 16).is_ok_and(|a| a >= ptr.addr().get() + self.len)
            });
            if !present {
                return Err(format!("missing {mode} JIT alias"));
            }
        }
        Ok(())
    }

    /// Where the code at this offset runs.
    pub(super) fn entry(&self, offset: usize) -> NonNull<c_void> {
        unsafe { self.rx.byte_add(offset) }
    }

    pub(super) fn publish(&self, offset: usize, code: &[u32]) {
        let n = size_of_val(code);
        assert!(offset.is_multiple_of(4) && n <= self.len && offset <= self.len - n);
        let rx = self.entry(offset);
        #[cfg(target_vendor = "apple")]
        unsafe {
            // Only the publishing thread changes mode. No callbacks or
            // fallible work are allowed inside this window.
            pthread_jit_write_protect_np(0);
            std::ptr::copy_nonoverlapping(code.as_ptr(), rx.as_ptr().cast(), code.len());
            pthread_jit_write_protect_np(1);
            sys_icache_invalidate(rx.as_ptr(), n);
        }
        #[cfg(not(target_vendor = "apple"))]
        unsafe {
            let rw = self.rw.as_ptr().byte_add(offset);
            std::ptr::copy_nonoverlapping(code.as_ptr(), rw.cast(), code.len());
            // Clean through the writing alias and invalidate the execution VA.
            __clear_cache(rw, rw.byte_add(n));
            __clear_cache(rx.as_ptr(), rx.as_ptr().byte_add(n));
        }
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        if let Some((region, at)) = self.region {
            return region.give(at, self.len);
        }
        unsafe {
            libc::munmap(self.rx.as_ptr(), self.len);
            #[cfg(not(target_vendor = "apple"))]
            libc::munmap(self.rw.as_ptr(), self.len);
        }
    }
}

#[cfg(test)]
#[test]
fn a_region_joins_what_returns_to_it() {
    let region: &'static Region = Box::leak(Box::new(Region {
        code: Mapping::alone(1 << 20).unwrap(),
        free: Mutex::new(Free::new(1 << 20)),
    }));
    let start = region.code.rx.addr().get();
    let mut taken: Vec<_> = (0..64).map(|_| region.take(16 << 10)).collect();
    for (i, part) in taken.iter().enumerate() {
        let part = part.as_ref().unwrap();
        assert_eq!(part.rx.addr().get(), start + (i << 14));
    }
    assert!(region.take(16 << 10).is_none());
    // Behind a hole, in front of one, between two, and alone.
    for i in [3, 4, 9, 8, 20, 22, 21, 63] {
        taken[i] = None;
    }
    let holes = [
        (3 << 14, 2 << 14),
        (8 << 14, 2 << 14),
        (20 << 14, 3 << 14),
        (63 << 14, 1 << 14),
    ];
    assert_eq!(lock(&region.free).places, BTreeMap::from(holes));
    assert_eq!(
        region.take(48 << 10).unwrap().rx.addr().get(),
        start + (20 << 14)
    );
    drop(taken);
    assert_eq!(lock(&region.free).places, BTreeMap::from([(0, 1 << 20)]));
}

#[cfg(test)]
impl Mapping {
    /// The bytes with memory, as the system counts them.
    fn resident(&self) -> usize {
        #[cfg(target_vendor = "apple")]
        {
            // vm_region_extended_info of <mach/vm_region.h>.
            #[repr(C)]
            #[derive(Default)]
            struct Extended {
                protection: [u32; 2],
                resident: u32,
                others: [u32; 3],
                references: u32,
                shape: u32,
                reusable: u32,
            }
            unsafe extern "C" {
                fn mach_task_self() -> u32;
                fn mach_vm_region(
                    task: u32,
                    address: *mut u64,
                    size: *mut u64,
                    flavor: i32,
                    info: *mut Extended,
                    count: *mut u32,
                    object: *mut u32,
                ) -> i32;
            }
            let mut info = Extended::default();
            let (mut at, mut size) = (self.rx.addr().get() as u64, 0);
            let (mut count, mut object) = ((size_of::<Extended>() / 4) as u32, 0);
            let result = unsafe {
                let task = mach_task_self();
                mach_vm_region(
                    task,
                    &mut at,
                    &mut size,
                    13,
                    &mut info,
                    &mut count,
                    &mut object,
                )
            };
            assert_eq!((result, at), (0, self.rx.addr().get() as u64));
            (info.resident - info.reusable) as usize * page_size()
        }
        #[cfg(not(target_vendor = "apple"))]
        {
            let mut pages = vec![0u8; self.len / page_size()];
            let start = self.rw.as_ptr();
            assert_eq!(0, unsafe {
                libc::mincore(start, self.len, pages.as_mut_ptr().cast())
            });
            pages.iter().filter(|&&page| page & 1 != 0).count() * page_size()
        }
    }
}

#[cfg(test)]
#[test]
fn free_ranges_return_their_memory_and_serve_again() {
    const LEN: usize = 16 << 20;
    const UNIT: usize = 16 << 10;
    let region: &'static Region = Box::leak(Box::new(Region {
        code: Mapping::alone(LEN).unwrap(),
        free: Mutex::new(Free::new(LEN)),
    }));
    let code = |i: usize| {
        let mut words = [0xd503_201f; UNIT / 4];
        words[..2].copy_from_slice(&[0xd280_0000 | (i as u32) << 5, 0xd65f_03c0]); // mov x0,#i; ret
        words
    };
    let run = |part: &Mapping| {
        let entry: extern "C" fn() -> usize = unsafe { std::mem::transmute(part.rx) };
        entry()
    };
    let take = |i: usize| {
        let part = region.take(UNIT).unwrap();
        part.publish(0, &code(i));
        part
    };
    let mut parts: Vec<_> = (0..LEN / UNIT).map(|i| Some(take(i))).collect();
    let full = region.code.resident();
    assert!(full >= LEN - (1 << 20), "{full}");
    // Every eighth stays, and so do the first two megabytes.
    let stays = |i: usize| i < 128 || i.is_multiple_of(8);
    for (i, part) in parts.iter_mut().enumerate() {
        if !stays(i) {
            *part = None;
        }
    }
    let freed = parts.iter().filter(|part| part.is_none()).count() * UNIT;
    assert_eq!(lock(&region.free).spare, freed);
    while region.return_some() {}
    let spare = lock(&region.free).spare;
    assert!(spare <= SLACK, "{spare}");
    let left = region.code.resident();
    assert!(left <= full - freed + spare, "{left} of {full}");
    for (i, part) in parts.iter().enumerate() {
        assert!(part.as_ref().is_none_or(|part| run(part) == i));
    }
    for (i, part) in parts.iter_mut().enumerate() {
        part.get_or_insert_with(|| take(i));
    }
    assert!(region.take(UNIT).is_none());
    assert_eq!(lock(&region.free).spare, 0);
    let mut answers: Vec<_> = parts
        .iter()
        .map(|part| run(part.as_ref().unwrap()))
        .collect();
    answers.sort_unstable();
    assert!(answers.into_iter().eq(0..LEN / UNIT));
    assert_eq!(region.code.resident(), full);
}

#[test]
fn only_held_pages_in_the_free_range_can_return() {
    let size = page_size();
    let mut free = Free::new(size * 256);
    // The two gaps have live neighbours, sometimes in the same bitmap word.
    // Compare every successive discard against a page-at-a-time search.
    for start in [0, 1, 31, 63, 64, 65] {
        for end in [191, 192, 193, 255, 256] {
            free.places = BTreeMap::from([
                (start * size, (100 - start) * size),
                (128 * size, (end - 128) * size),
            ]);
            for bits in [u64::MAX, 1, 1 << 63, 0x7fff_0000_8000_00ff, 0] {
                free.held.fill(bits);
                free.mark(100 * size..128 * size, true);
                if start > 0 {
                    free.mark(0..start * size, true);
                }
                free.mark(end * size..256 * size, true);
                loop {
                    let expected = free.places.iter().rev().find_map(|(&at, &len)| {
                        if len < RANGE {
                            return None;
                        }
                        let last = (at..at + len)
                            .step_by(size)
                            .rev()
                            .find(|&p| free.holds(p))?;
                        let mut first = last;
                        while first > at && last + size - first < PART && free.holds(first - size) {
                            first -= size;
                        }
                        Some(first..last + size)
                    });
                    assert_eq!(free.returnable(), expected);
                    let Some(range) = expected else { break };
                    free.mark(range, false);
                }
            }
        }
    }
}
