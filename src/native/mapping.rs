use super::{NonNull, Result, c_void};
use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

// Translated code calls and jumps all over itself. Were every few pages of it
// a mapping of their own, they would end up gigabytes apart: direct branches
// could not reach, and the processor would forget where the code is mapped.
// One region holds it all, and direct branches reach any part of a region.
const REGION: usize = 128 << 20;

struct Region {
    code: Mapping,
    free: Mutex<BTreeMap<usize, usize>>, // Length by offset, never two in a row.
}

static REGIONS: Mutex<Vec<&'static Region>> = Mutex::new(Vec::new());

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Region {
    // The lowest free place, which keeps the code together.
    fn take(&'static self, len: usize) -> Option<Mapping> {
        let mut free = lock(&self.free);
        let (&at, &size) = free.iter().find(|&(_, &size)| size >= len)?;
        free.remove(&at);
        if size > len {
            free.insert(at + len, size - len);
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
        if let Some(next) = free.remove(&(at + len)) {
            len += next;
        }
        if let Some((&before, size)) = free.range_mut(..at).next_back()
            && before + *size == at
        {
            at = before;
            len += *size;
        }
        free.insert(at, len);
    }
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
            free: Mutex::new(BTreeMap::from([(0, REGION)])),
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

    pub(super) fn publish(&self, offset: usize, code: &[u32]) -> NonNull<c_void> {
        let n = size_of_val(code);
        assert!(offset.is_multiple_of(4) && n <= self.len && offset <= self.len - n);
        let rx = unsafe { self.rx.byte_add(offset) };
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
        rx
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
        free: Mutex::new(BTreeMap::from([(0, 1 << 20)])),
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
    assert_eq!(*lock(&region.free), BTreeMap::from(holes));
    assert_eq!(
        region.take(48 << 10).unwrap().rx.addr().get(),
        start + (20 << 14)
    );
    drop(taken);
    assert_eq!(*lock(&region.free), BTreeMap::from([(0, 1 << 20)]));
}
