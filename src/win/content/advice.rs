//! An installed file may alternate between streaming and scattered reads.
//! Duplicated descriptors refer to one open file description on Android,
//! so they share both the kernel hint and the recent access pattern.

use std::fs::File;
#[cfg(any(target_os = "android", test))]
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
pub(super) struct Advice {
    #[cfg(any(target_os = "android", test))]
    pattern: Option<Arc<Mutex<Pattern>>>,
}

#[cfg(any(target_os = "android", test))]
#[derive(Default)]
struct Pattern {
    end: usize,
    reads: u8,
    far: u8,
    scattered: bool,
    random: bool,
}

#[cfg(any(target_os = "android", test))]
impl Pattern {
    fn observe(&mut self, offset: usize, count: usize) -> Option<bool> {
        self.reads += 1;
        self.far += u8::from(offset.abs_diff(self.end) > 512 << 10);
        self.end = offset.saturating_add(count);
        if self.reads == 16 {
            // Require a clear majority to leave streaming, and a return
            // to nearby reads before treating the file as a stream again.
            if self.far >= 12 {
                self.scattered = true;
            } else if self.far <= 8 {
                self.scattered = false;
            }
            self.reads = 0;
            self.far = 0;
        }
        // For bounded jumps we can ask for the exact range ahead. Keep
        // kernel streaming for longer reads instead of queuing them all.
        let random = self.scattered && count <= 8 << 20;
        if random == self.random {
            return None;
        }
        self.random = random;
        Some(random)
    }
}

impl Advice {
    pub(super) fn new(file: &File, size: usize) -> Self {
        if size > 256 << 10 {
            hint(file, false);
        }
        Self {
            #[cfg(any(target_os = "android", test))]
            pattern: (size >= 64 << 20).then(Default::default),
        }
    }

    #[cfg(test)]
    pub(super) fn random(&self) -> bool {
        self.pattern.as_ref().unwrap().lock().unwrap().random
    }

    /// Whether to prefetch the requested range before the positional read.
    pub(super) fn reading(
        &self,
        file: &File,
        offset: usize,
        count: usize,
        prefetched: bool,
    ) -> bool {
        #[cfg(any(target_os = "android", test))]
        if let Some(pattern) = &self.pattern
            && let Ok(mut state) = pattern.try_lock()
        {
            if let Some(random) = state.observe(offset, count) {
                hint(file, random);
            }
            return !prefetched && state.random && count > 256 << 10;
        }
        #[cfg(not(any(target_os = "android", test)))]
        let _ = (file, offset, count, prefetched);
        false
    }
}

fn hint(file: &File, random: bool) {
    #[cfg(target_os = "android")]
    {
        use std::os::fd::AsRawFd;
        let how = if random {
            libc::POSIX_FADV_RANDOM
        } else {
            libc::POSIX_FADV_SEQUENTIAL
        };
        // Advisory only. The same positional read runs on every path.
        unsafe { libc::posix_fadvise(file.as_raw_fd(), 0, 0, how) };
    }
    #[cfg(not(target_os = "android"))]
    let _ = (file, random);
}

// Limit each hint to one disk request. A zero length would mean to EOF.
#[cfg(any(target_os = "android", test))]
pub(super) fn ranges(
    size: usize,
    offset: usize,
    count: usize,
) -> impl Iterator<Item = (usize, usize)> {
    const CHUNK: usize = 512 << 10;
    let end = size.min(offset.saturating_add(count));
    (offset..end)
        .step_by(CHUNK)
        .map(move |at| (at, CHUNK.min(end - at)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_seeks_leave_streaming_and_sequential_reads_restore_it() {
        let mut p = Pattern::default();
        for i in 0..15 {
            assert_eq!(p.observe(i << 20, 4096), None);
        }
        assert_eq!(p.observe(15 << 20, 4096), Some(true));
        assert_eq!(p.observe(17 << 20, 4096), None);
        assert_eq!(p.observe(21 << 20, 512 << 10), None);
        assert_eq!(p.observe(40 << 20, 9 << 20), Some(false));
        assert_eq!(p.observe(9 << 20, 4096), Some(true));
        for _ in 0..11 {
            assert_eq!(p.observe(p.end, 4096), None);
        }
        assert_eq!(p.observe(p.end, 4096), Some(false));
        assert_eq!(p.observe(40 << 20, 4096), None);
    }

    #[test]
    fn prefetch_stops_at_requested_end_and_eof() {
        let n = 512 << 10;
        assert_eq!(
            ranges(3 * n, 7, n + 3).collect::<Vec<_>>(),
            [(7, n), (7 + n, 3)]
        );
        assert_eq!(
            ranges(n + 2, 1, usize::MAX).collect::<Vec<_>>(),
            [(1, n), (n + 1, 1)]
        );
        assert_eq!(ranges(n, 0, n).collect::<Vec<_>>(), [(0, n)]);
        assert_eq!(ranges(n, 2, 0).next(), None);
        assert_eq!(ranges(n, n + 1, n).next(), None);
    }

    #[test]
    fn mixed_access_keeps_the_previous_decision() {
        let mut p = Pattern::default();
        for group in 0..4 {
            let jumps = [10, 12, 10, 8][group];
            for i in 0..16 {
                p.observe(p.end + if i < jumps { 1 << 20 } else { 0 }, 1);
            }
            assert_eq!(p.random, matches!(group, 1 | 2));
        }
    }
}
