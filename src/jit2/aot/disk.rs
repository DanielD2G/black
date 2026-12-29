//! Only the small index is read at open. Its HMAC binds RVAs, offsets and
//! SHA-256 digests to one compiler/PE. Never parse machine code directly from
//! mmap: copy each record first, then verify the exact copy we will publish.
use super::{Digest, Hash, MAX_BYTES, MAX_REGIONS, PathBuf, Regions, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufWriter, Read, Seek, Write},
    ops::Range,
    os::{
        fd::AsRawFd,
        unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    },
    path::Path,
    sync::{Arc, LazyLock, Mutex, OnceLock, Weak},
};

#[derive(Clone)]
pub(super) struct Store {
    dir: PathBuf,
    key: Hash,
}

fn random<const N: usize>() -> io::Result<[u8; N]> {
    let mut buf = [0; N];
    File::open("/dev/urandom")?.read_exact(&mut buf)?;
    Ok(buf)
}

fn private_dir(path: &Path) -> Option<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)
        .ok()?;
    let meta = path.symlink_metadata().ok()?;
    (meta.is_dir() && meta.uid() == unsafe { libc::geteuid() } && meta.mode() & 0o077 == 0)
        .then_some(())
}

fn temporary(path: &Path) -> io::Result<(PathBuf, File)> {
    let tmp = path.with_extension(format!("{:016x}.tmp", u64::from_le_bytes(random()?)));
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    Ok((tmp, file))
}

fn private_file(path: &Path) -> Option<File> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let meta = f.metadata().ok()?;
    (meta.is_file() && meta.uid() == unsafe { libc::geteuid() } && meta.mode() & 0o077 == 0)
        .then_some(f)
}

/// Creates the key unless there is one. Never replaces it: a process that already
/// read it would sign files that no other could check. Android denies hard links
/// to applications, so a lock on the directory decides who creates it.
fn create_key(path: &Path) -> io::Result<()> {
    let dir = File::open(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    if unsafe { libc::flock(dir.as_raw_fd(), libc::LOCK_EX) } != 0 {
        return Err(io::Error::last_os_error());
    }
    if path.try_exists()? {
        return Ok(());
    }
    let (tmp, mut file) = temporary(path)?;
    let written = random::<32>()
        .and_then(|secret| file.write_all(&secret))
        .and_then(|()| fs::rename(&tmp, path));
    if written.is_err() {
        let _ = fs::remove_file(tmp);
    }
    written
}

fn key(path: &Path) -> Option<Hash> {
    if !path.try_exists().ok()? {
        create_key(path).ok()?;
    }
    let mut file = private_file(path)?;
    if file.metadata().ok()?.len() != 32 {
        return None;
    }
    let mut buf = [0; 32];
    file.read_exact(&mut buf).ok()?;
    Some(buf)
}

// RFC 2104 for a fixed 256-bit key (shorter than the SHA-256 block).
fn mac(key: &Hash, message: &[u8]) -> Hash {
    let mut inner = [0x36; 64];
    let mut outer = [0x5c; 64];
    for (i, x) in key.iter().enumerate() {
        inner[i] ^= x;
        outer[i] ^= x;
    }
    let digest = Sha256::new()
        .chain_update(inner)
        .chain_update(message)
        .finalize();
    Sha256::new()
        .chain_update(outer)
        .chain_update(digest)
        .finalize()
        .into()
}

/// The folder of what Black learns about programs. Nobody else can write there.
pub(crate) fn private_home() -> Option<PathBuf> {
    let home = || {
        #[cfg(all(target_os = "android", feature = "apk"))]
        if let Some((dir, _)) = super::APK.get() {
            return Some(dir.join("black"));
        }
        let home = PathBuf::from(std::env::var_os("HOME")?);
        home.is_absolute().then(|| home.join(".local/share/black"))
    };
    let home = home()?;
    private_dir(&home)?;
    Some(home)
}

impl Store {
    pub(super) fn open() -> Option<Self> {
        Self::open_at(private_home()?)
    }

    fn open_at(root: PathBuf) -> Option<Self> {
        private_dir(&root)?;
        let dir = std::env::var_os("BLACK_AOT_DIR").map_or_else(|| root.join("aot"), PathBuf::from);
        private_dir(&dir)?;
        Some(Self {
            dir,
            key: key(&root.join("n2.key"))?,
        })
    }

    #[cfg(test)]
    pub(super) fn isolated(dir: PathBuf) -> Self {
        private_dir(&dir).unwrap();
        Self {
            key: key(&dir.join("unit.key")).unwrap(),
            dir,
        }
    }

    // Only hold the registry lock while finding the slot. Opening the
    // authenticated index and taking a cold snapshot can both be expensive.
    pub(super) fn shared(&self, id: Hash) -> Arc<OnceLock<super::Shared>> {
        type Registry = std::collections::HashMap<(PathBuf, Hash), Weak<OnceLock<super::Shared>>>;
        static MODULES: LazyLock<Mutex<Registry>> = LazyLock::new(Mutex::default);
        let mut modules = MODULES.lock().unwrap();
        let key = (self.dir.clone(), mac(&self.key, &id));
        if let Some(slot) = modules.get(&key).and_then(Weak::upgrade) {
            return slot;
        }
        modules.retain(|_, module| module.strong_count() != 0);
        let slot = Arc::new(OnceLock::new());
        modules.insert(key, Arc::downgrade(&slot));
        slot
    }

    pub(super) fn baseline(&self, id: Hash) -> FileCache {
        self.open_module(id, "n1")
    }

    pub(super) fn module(&self, id: Hash) -> FileCache {
        self.open_module(id, "n2")
    }

    pub(super) fn hot(&self, id: Hash) -> FileCache {
        self.open_module(id, "hot")
    }

    fn open_module(&self, id: Hash, tier: &str) -> FileCache {
        let name: String = id.iter().map(|x| format!("{x:02x}")).collect();
        let path = self.dir.join(name).with_extension(tier);
        let module = mac(&self.key, &id);
        // Keep the overlay in the n2 key domain even without opening its index.
        let key = match tier {
            "hot" => mac(&mac(&module, b"n2"), b"hot"),
            _ => mac(&module, tier.as_bytes()),
        };
        let map = Mapping::open(&path, &key);
        FileCache { path, key, map }
    }
}

struct Mapping {
    ptr: *mut libc::c_void,
    len: usize,
    index: Vec<u8>,
}

// SAFETY: a mapping is read-only. Each reader copies into a private
// allocation, and munmap runs only after the last owner has gone away.
unsafe impl Send for Mapping {}
unsafe impl Sync for Mapping {}

impl Drop for Mapping {
    fn drop(&mut self) {
        unsafe {
            libc::munmap(self.ptr, self.len);
        }
    }
}

const HEADER: usize = 36; // number of entries + index MAC
const ENTRY: usize = 44; // RVA, record offset, size, digest
// Keep a compact sorted index. Even very large PEs need only the index in
// resident memory. The authenticated payload stays on disk until a hit.
fn number(bytes: &[u8]) -> usize {
    u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize
}

impl Mapping {
    fn copy(&self, range: Range<usize>) -> Option<Vec<u8>> {
        if range.start >= range.end || range.end > self.len {
            return None;
        }
        let mut data: Vec<u8> = Vec::with_capacity(range.len());
        // Writers install by rename. Never expose a Rust borrow of file-backed
        // memory to the parser, including during index authentication.
        unsafe {
            libc::memcpy(
                data.as_mut_ptr().cast(),
                self.ptr.byte_add(range.start),
                range.len(),
            );
            data.set_len(range.len());
        }
        Some(data)
    }

    fn open(path: &Path, key: &Hash) -> Option<Self> {
        let f = private_file(path)?;
        let len = usize::try_from(f.metadata().ok()?.len()).ok()?;
        if !(HEADER..=MAX_BYTES).contains(&len) {
            return None;
        }
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ,
                libc::MAP_PRIVATE,
                f.as_raw_fd(),
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return None;
        }
        let mut m = Self {
            ptr,
            len,
            index: Vec::new(),
        };
        let header = m.copy(0..HEADER)?;
        let count = u32::from_le_bytes(header[..4].try_into().ok()?) as usize;
        if !(1..=MAX_REGIONS).contains(&count) {
            return None;
        }
        let end = len.checked_sub(count * ENTRY)?;
        if end <= HEADER {
            return None;
        }
        let index = m.copy(end..len)?;
        let tag = mac(key, &index);
        if tag
            .iter()
            .zip(&header[4..])
            .fold(0u8, |v, (a, b)| v | (a ^ b))
            != 0
        {
            return None;
        }
        let mut previous = None;
        for entry in index.as_chunks::<ENTRY>().0 {
            let rva = number(entry);
            let offset = number(&entry[4..]);
            let size = number(&entry[8..]);
            if previous.is_some_and(|p| p >= rva)
                || offset < HEADER
                || size == 0
                || offset + size > end
            {
                return None;
            }
            previous = Some(rva);
        }
        m.index = index;
        Some(m)
    }

    fn read(&self, rva: u32) -> Option<Vec<u8>> {
        let index = self.index.as_chunks::<ENTRY>().0;
        let i = index
            .binary_search_by_key(&(rva as usize), |entry| number(entry))
            .ok()?;
        let entry = &index[i];
        let start = number(&entry[4..]);
        let bytes = self.copy(start..start + number(&entry[8..]))?;
        (Sha256::digest(&bytes).as_slice() == &entry[12..]).then_some(bytes)
    }
}

/// A failed or interrupted walk leaves any previous complete generation
/// untouched. An immutable module and its much smaller runtime overlay are
/// authenticated independently, so saving hot traces never rewrites the PE.
pub(super) struct Writer {
    tmp: PathBuf,
    output: BufWriter<File>,
    index: Vec<[u8; ENTRY]>,
    end: usize,
}

impl Writer {
    pub(super) fn append(&mut self, rva: u32, bytes: &[u8]) -> io::Result<()> {
        let size = self.end + bytes.len() + (self.index.len() + 1) * ENTRY;
        if size > MAX_BYTES || self.index.len() >= MAX_REGIONS || bytes.is_empty() {
            return Err(io::Error::other("AOT module exceeds cache capacity"));
        }
        let mut entry = [0; ENTRY];
        entry[..4].copy_from_slice(&rva.to_le_bytes());
        entry[4..8].copy_from_slice(&(self.end as u32).to_le_bytes());
        entry[8..12].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
        entry[12..].copy_from_slice(&Sha256::digest(bytes));
        self.output.write_all(bytes)?;
        self.end += bytes.len();
        self.index.push(entry);
        Ok(())
    }

    pub(super) fn len(&self) -> usize {
        self.index.len()
    }

    pub(super) fn finish(mut self, file: &FileCache) -> io::Result<()> {
        if self.index.is_empty() {
            return Err(io::Error::other("no translatable AOT regions"));
        }
        self.index.sort_unstable_by_key(|entry| number(entry));
        let index = self.index.as_flattened();
        self.output.write_all(index)?;
        self.output.rewind()?;
        self.output
            .write_all(&(self.index.len() as u32).to_le_bytes())?;
        self.output.write_all(&mac(&file.key, index))?;
        self.output.flush()?;
        fs::rename(&self.tmp, &file.path)
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.tmp);
    }
}

pub(super) struct FileCache {
    path: PathBuf,
    key: Hash,
    map: Option<Mapping>,
}

impl FileCache {
    pub(super) fn mapped(&self) -> bool {
        self.map.is_some()
    }

    pub(super) fn len(&self) -> usize {
        self.map.as_ref().map_or(0, |m| m.index.len() / ENTRY)
    }

    pub(super) fn read(&self, rva: u32) -> Option<Vec<u8>> {
        self.map.as_ref()?.read(rva)
    }

    pub(super) fn writer(&self) -> io::Result<Writer> {
        let (tmp, file) = temporary(&self.path)?;
        let mut w = Writer {
            tmp,
            output: BufWriter::with_capacity(256 << 10, file),
            index: Vec::new(),
            end: HEADER,
        };
        w.output.write_all(&[0; HEADER])?;
        Ok(w)
    }

    pub(super) fn save_hot(&self, regions: Regions) -> io::Result<()> {
        let mut w = self.writer()?;
        for (&rva, bytes) in &regions {
            w.append(rva, bytes)?;
        }
        if let Some(map) = Mapping::open(&self.path, &self.key) {
            for entry in map.index.as_chunks::<ENTRY>().0 {
                if w.end >= super::HOT_BYTES || w.len() >= super::HOT_REGIONS {
                    break;
                }
                let rva = number(entry) as u32;
                if !regions.contains_key(&rva)
                    && let Some(bytes) = map.read(rva)
                {
                    w.append(rva, &bytes)?;
                }
            }
        }
        w.finish(self)
    }
}

#[test]
fn rfc4231_hmac_sha256() {
    let mut key = [0; 32];
    key[..20].fill(0x0b);
    assert_eq!(
        mac(&key, b"Hi There"),
        [
            0xb0, 0x34, 0x4c, 0x61, 0xd8, 0xdb, 0x38, 0x53, 0x5c, 0xa8, 0xaf, 0xce, 0xaf, 0x0b,
            0xf1, 0x2b, 0x88, 0x1d, 0xc2, 0x00, 0xc9, 0x83, 0x3d, 0xa7, 0x26, 0xe9, 0x37, 0x6c,
            0x2e, 0x32, 0xcf, 0xf7
        ]
    );
}
