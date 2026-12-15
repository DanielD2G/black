use super::Result;
use std::ops::{Deref, DerefMut};
use std::ptr::NonNull;

#[derive(Debug)]
pub struct Arena {
    base: NonNull<u8>,
    capacity: usize,
    len: usize,
}
impl Arena {
    pub(crate) fn new(len: usize, grow: bool) -> Result<Self> {
        let capacity = if grow { 16usize << 30 } else { len };
        if len > capacity || len == 0 {
            return Err("invalid arena size".into());
        }
        // An anonymous mapping provides zero-filled pages on first use, with a stable base.
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                capacity,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_ANON | libc::MAP_PRIVATE,
                -1,
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err(format!("guest arena: {}", std::io::Error::last_os_error()));
        }
        Ok(Self {
            base: NonNull::new(ptr.cast()).ok_or("null arena")?,
            capacity,
            len,
        })
    }
    pub(crate) fn try_reserve(&self, n: usize) -> std::result::Result<(), ()> {
        if n <= self.capacity - self.len {
            Ok(())
        } else {
            Err(())
        }
    }
    pub(crate) fn resize(&mut self, len: usize, byte: u8) {
        let old = self.len;
        assert!(old <= len && len <= self.capacity);
        self.len = len;
        if byte != 0 {
            self[old..].fill(byte);
        }
    }

    pub(crate) fn discard(&mut self, offset: usize, size: usize) {
        let end = offset.checked_add(size).expect("arena discard overflow");
        assert!(end <= self.len);
        if size == 0 {
            return;
        }
        let page = page_size();
        let first = offset.next_multiple_of(page);
        let last = end / page * page;
        if first >= last {
            self[offset..end].fill(0);
            return;
        }
        // Only discard complete host pages. A 16 KiB page can contain four guest pages.
        self[offset..first].fill(0);
        self[last..end].fill(0);
        #[cfg(target_os = "macos")]
        let advice = libc::MADV_ZERO;
        #[cfg(not(target_os = "macos"))]
        let advice = libc::MADV_DONTNEED;
        let ptr = unsafe { self.base.as_ptr().add(first) };
        if unsafe { libc::madvise(ptr.cast(), last - first, advice) } != 0 {
            self[first..last].fill(0);
        }
    }
    pub(crate) fn extend_from_slice(&mut self, src: &[u8]) {
        let offset = self.len;
        self.resize(offset + src.len(), 0);
        self[offset..].copy_from_slice(src);
    }
}
impl PartialEq for Arena {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}
impl Deref for Arena {
    type Target = [u8];
    fn deref(&self) -> &Self::Target {
        unsafe { std::slice::from_raw_parts(self.base.as_ptr(), self.len) }
    }
}
impl DerefMut for Arena {
    fn deref_mut(&mut self) -> &mut Self::Target {
        unsafe { std::slice::from_raw_parts_mut(self.base.as_ptr(), self.len) }
    }
}
impl Drop for Arena {
    fn drop(&mut self) {
        unsafe {
            libc::munmap(self.base.as_ptr().cast(), self.capacity);
        }
    }
}

pub(crate) fn page_size() -> usize {
    static PAGE: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *PAGE.get_or_init(|| {
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        assert!(page >= 4096);
        page as usize
    })
}

#[test]
fn discarded_guest_pages_preserve_host_page_neighbors() {
    let page = page_size();
    let mut mem = Arena::new(page * 5, false).unwrap();
    let ptr = mem.as_ptr();
    for offset in (0..page * 2).step_by(4096) {
        for size in (4096..=page * 3).step_by(4096) {
            mem.fill(0xa5);
            mem.discard(offset, size);
            assert!(mem[..offset].iter().all(|&x| x == 0xa5));
            assert!(mem[offset..offset + size].iter().all(|&x| x == 0));
            assert!(mem[offset + size..].iter().all(|&x| x == 0xa5));
            assert_eq!(mem.as_ptr(), ptr);
        }
    }
}
