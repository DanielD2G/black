use std::ops::{Deref, DerefMut};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/// 100 ns units since 1601, as Windows counts them.
pub(in crate::win) fn now() -> u64 {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    116_444_736_000_000_000 + (since.as_nanos() / 100) as u64
}

/// The contents of a file that lives in memory. Borrowing them to write leaves
/// the time of the write and marks them as different from the copy on disk.
/// The bytes are shared, so handing them to the thread that saves them is free.
#[derive(Clone, Default, Debug)]
pub(in crate::win) struct Blob {
    bytes: Arc<Vec<u8>>,
    pub(super) created: u64,
    pub(super) modified: u64,
    /// When the bytes first and last changed since they were saved.
    pub(super) changed: Option<(u64, u64)>,
    pub(super) flushed: bool,
}

impl Blob {
    /// Bytes that match a file on disk.
    pub(super) fn saved(bytes: Vec<u8>, modified: u64) -> Self {
        Self {
            bytes: Arc::new(bytes),
            created: modified,
            modified,
            changed: None,
            flushed: false,
        }
    }

    pub(super) fn share(&self) -> Arc<Vec<u8>> {
        self.bytes.clone()
    }

    pub(super) fn touch(&mut self) {
        let now = now();
        self.modified = now;
        self.changed = Some((self.changed.map_or(now, |c| c.0), now));
        self.flushed = false;
    }

    pub(super) fn empty(&mut self) {
        self.touch();
        self.bytes = Arc::default();
    }
}

impl From<Vec<u8>> for Blob {
    fn from(bytes: Vec<u8>) -> Self {
        let now = now();
        Self {
            bytes: Arc::new(bytes),
            created: now,
            modified: now,
            changed: Some((now, now)),
            flushed: false,
        }
    }
}

impl Deref for Blob {
    type Target = Vec<u8>;

    fn deref(&self) -> &Vec<u8> {
        &self.bytes
    }
}

impl DerefMut for Blob {
    fn deref_mut(&mut self) -> &mut Vec<u8> {
        self.touch();
        Arc::make_mut(&mut self.bytes)
    }
}

impl<T: AsRef<[u8]> + ?Sized> PartialEq<T> for Blob {
    fn eq(&self, other: &T) -> bool {
        self.bytes.as_slice() == other.as_ref()
    }
}

impl AsRef<[u8]> for Blob {
    fn as_ref(&self) -> &[u8] {
        &self.bytes
    }
}
