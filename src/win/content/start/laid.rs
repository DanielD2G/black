//! Parts of files that lie in the memory of Black before the game asks for them.
//! Copying from there takes the game's thread a quarter of the time that a call to
//! the system does, which has to find every page of the file first.
use super::*;
use std::collections::VecDeque;
use std::ptr::NonNull;

/// One part. Those that lay it work on several at once.
pub(super) const PART: usize = 16 << 20;
/// Mapping less than this takes as long as reading it.
pub(super) const WORTH: usize = 256 << 10;
/// What the threads that lay parts ask of the system at a time. It keeps others
/// from changing the memory of the process meanwhile.
const STEP: usize = 1 << 20;

pub(super) struct Part {
    at: NonNull<u8>,
    from: usize,
    len: usize,
    /// Bytes that the game took of it.
    taken: AtomicUsize,
}

// Only read, and mapped as long as it lives.
unsafe impl Send for Part {}
unsafe impl Sync for Part {}

impl Drop for Part {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.at.as_ptr().cast(), self.len) };
    }
}

/// Puts all the pages in place. False when the system cannot.
#[cfg(target_os = "android")]
fn settle(at: *mut u8, len: usize) -> bool {
    // Newer than the headers.
    const POPULATE_READ: libc::c_int = 22;
    unsafe { libc::madvise(at.cast(), len, POPULATE_READ) == 0 }
}

#[cfg(not(target_os = "android"))]
fn settle(at: *mut u8, len: usize) -> bool {
    for page in (0..len).step_by(4096) {
        unsafe { at.add(page).read_volatile() };
    }
    true
}

impl Part {
    /// The part of the file that starts at `from`, once the system has it in memory.
    pub(super) fn lay(file: &File, from: usize, len: usize) -> Option<Self> {
        /// A system that cannot do it once never can.
        static REFUSED: AtomicBool = AtomicBool::new(false);
        if len == 0 || REFUSED.load(Relaxed) {
            return None;
        }
        let (read, shared) = (libc::PROT_READ, libc::MAP_SHARED);
        let fd = file.as_raw_fd();
        let at = unsafe { libc::mmap(std::ptr::null_mut(), len, read, shared, fd, from as _) };
        if at == libc::MAP_FAILED {
            return None;
        }
        let part = Self {
            at: NonNull::new(at.cast())?,
            from,
            len,
            taken: 0.into(),
        };
        for step in (0..len).step_by(STEP) {
            if !settle(unsafe { at.cast::<u8>().add(step) }, STEP.min(len - step)) {
                let unknown = io::Error::last_os_error().raw_os_error() == Some(libc::EINVAL);
                REFUSED.fetch_or(unknown, Relaxed);
                return None;
            }
        }
        Some(part)
    }
}

/// Bytes of a file that lie ready. They stay as long as someone looks at them.
pub(in crate::win) struct Ready {
    part: Arc<Part>,
    start: usize,
    len: usize,
}

impl std::ops::Deref for Ready {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        unsafe { std::slice::from_raw_parts(self.part.at.as_ptr().add(self.start), self.len) }
    }
}

/// The parts of one file that lie ready.
pub(in crate::win) struct Laid {
    /// Another file can take the name of this one.
    pub(super) identity: Identity,
    parts: Mutex<Vec<Arc<Part>>>,
    count: AtomicUsize,
}

impl Laid {
    pub(super) fn new(identity: Identity) -> Self {
        Self {
            identity,
            parts: Mutex::default(),
            count: 0.into(),
        }
    }

    fn change<T>(&self, act: impl FnOnce(&mut Vec<Arc<Part>>) -> T) -> T {
        let mut parts = self.parts.lock().unwrap();
        let result = act(&mut parts);
        self.count.store(parts.len(), Relaxed);
        result
    }

    /// The bytes from `offset` on, `count` at most.
    fn find(&self, offset: usize, count: usize) -> Option<Ready> {
        if count == 0 || self.count.load(Relaxed) == 0 {
            return None;
        }
        let parts = self.parts.lock().unwrap();
        let inside = |part: &&Arc<Part>| offset.wrapping_sub(part.from) < part.len;
        let part = parts.iter().find(inside)?.clone();
        let start = offset - part.from;
        let len = count.min(part.len - start);
        Some(Ready { part, start, len })
    }

    /// A game that took as much as there is of a part is done with it.
    fn took(&self, ready: &Ready) {
        let before = ready.part.taken.fetch_add(ready.len, Relaxed);
        if before + ready.len >= ready.part.len {
            self.remove(&ready.part);
        }
    }

    fn remove(&self, part: &Arc<Part>) {
        self.change(|parts| parts.retain(|p| !Arc::ptr_eq(p, part)));
    }

    /// All of these bytes, or nothing.
    pub(in crate::win) fn whole(&self, offset: usize, count: usize) -> Option<Ready> {
        let ready = self.find(offset, count).filter(|r| r.len == count)?;
        self.took(&ready);
        Some(ready)
    }

    /// Copies the bytes from `offset` on as far as they lie ready, and says how many
    /// they were.
    ///
    /// # Safety
    /// `out` has to be writable for `count` bytes.
    pub(in crate::win) unsafe fn copy(&self, offset: usize, out: *mut u8, count: usize) -> usize {
        let mut done = 0;
        while let Some(ready) = self.find(offset + done, count - done) {
            unsafe {
                out.add(done)
                    .copy_from_nonoverlapping(ready.as_ptr(), ready.len)
            };
            done += ready.len;
            self.took(&ready);
        }
        done
    }
}

/// Every part that lies ready, in the order in which the game will want them. It
/// holds on to those that the game is done with, so that giving them back to the
/// system is not up to the game's thread.
#[derive(Default)]
pub(super) struct Pile(Mutex<Held>);

#[derive(Default)]
struct Held {
    parts: VecDeque<(Arc<Laid>, Arc<Part>)>,
    bytes: usize,
}

impl Pile {
    /// Lets the game have a part, and gives back old ones over `most` bytes.
    pub(super) fn add(&self, laid: &Arc<Laid>, part: Part, most: usize) {
        let part = Arc::new(part);
        laid.change(|parts| parts.push(part.clone()));
        let mut old = vec![];
        {
            let mut held = self.0.lock().unwrap();
            held.bytes += part.len;
            held.parts.push_back((laid.clone(), part));
            while let Some((_, first)) = held.parts.front()
                && (held.bytes > most || first.taken.load(Relaxed) >= first.len)
            {
                held.bytes -= first.len;
                old.extend(held.parts.pop_front());
            }
        }
        for (laid, part) in old {
            laid.remove(&part);
        }
    }

    pub(super) fn clear(&self) {
        let held = std::mem::take(&mut *self.0.lock().unwrap());
        for (laid, part) in held.parts {
            laid.remove(&part);
        }
    }

    #[cfg(test)]
    fn sizes(&self) -> Vec<usize> {
        let held = self.0.lock().unwrap();
        let sizes: Vec<_> = held.parts.iter().map(|(_, part)| part.len).collect();
        assert_eq!(sizes.iter().sum::<usize>(), held.bytes);
        sizes
    }
}

#[cfg(test)]
mod tests;
