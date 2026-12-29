mod advice;
mod kept;
pub(super) mod search;
mod start;
use super::*;
use advice::Advice;
pub(super) use start::{Laid, Ready, Whole};
use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, RawFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};

const DIRECTORY: i32 = libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
const ANY: i32 = libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC | libc::O_NOCTTY;
// Keep room for a full directory and the names along the way to it.
const SMALL_INDEX: usize = 16_384;
const MAX_INDEX: usize = MAX_NAMES + SMALL_INDEX;
const MAX_NAMES: usize = 131_072;
const MAX_DEPTH: usize = 64;

#[derive(Clone)]
pub(super) struct Mount {
    root: Arc<File>,
    program_data: Option<Arc<File>>,
    exe: String,
    pub(super) display: String,
    names: Arc<Mutex<Names>>,
    start: Arc<start::Start>,
}

thread_local! {
    /// A file that native code opened and left to the dispatcher.
    #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
    static ASIDE: Cell<Option<(Mount, String, Entry)>> = const { Cell::new(None) };
}

#[derive(Default)]
struct Names {
    dirs: HashMap<String, Folder>,
    clock: u64,
    indexed: usize,
}

struct Folder {
    names: HashMap<String, CString>,
    used: u64,
    // Large folders used to be enumerated again on every miss. Notice
    // external changes there without walking their entries a second time.
    stamp: Option<(u64, u64, i64, i64)>,
}

fn directory_stamp(dir: &File) -> io::Result<(u64, u64, i64, i64)> {
    let m = dir.metadata()?;
    Ok((m.dev(), m.ino(), m.mtime(), m.mtime_nsec()))
}

#[derive(Clone)]
pub(super) struct Entry {
    file: Arc<File>,
    advice: Advice,
    mounted: bool,
    pub(super) directory: bool,
    pub(super) size: usize,
    pub(super) modified: u64,
    trace: Option<Arc<start::Trace>>,
    /// What of it lies ready, while the game starts.
    laid: Option<Arc<Laid>>,
}

/// What an `Entry` says of a file, for those who do not read it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Facts {
    pub(super) directory: bool,
    pub(super) size: usize,
    pub(super) modified: u64,
}

impl Facts {
    fn get(
        name: &CStr,
        call: impl FnOnce(*mut libc::stat) -> i32,
    ) -> io::Result<(Self, kept::Identity)> {
        let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
        if call(stat.as_mut_ptr()) != 0 {
            return Err(io::Error::last_os_error());
        }
        let stat = unsafe { stat.assume_init() };
        let directory = match stat.st_mode & libc::S_IFMT {
            libc::S_IFDIR => true,
            libc::S_IFREG if stat.st_nlink == 1 => false,
            // What opening it without following it says.
            libc::S_IFLNK => return Err(io::Error::from_raw_os_error(libc::ELOOP)),
            _ => return Err(io::ErrorKind::PermissionDenied.into()),
        };
        // The folder of the program data has no date.
        let modified = if name == c"." {
            0
        } else {
            (stat.st_mtime as i128 + 11_644_473_600) * 10_000_000 + stat.st_mtime_nsec as i128 / 100
        };
        let facts = Self {
            directory,
            size: if directory { 0 } else { stat.st_size as usize },
            modified: modified.clamp(0, u64::MAX as i128) as u64,
        };
        Ok((facts, kept::Identity::new(&stat)))
    }

    fn of(file: &File, name: &CStr) -> io::Result<Self> {
        Self::get(name, |stat| unsafe { libc::fstat(file.as_raw_fd(), stat) }).map(|f| f.0)
    }

    fn named(dir: RawFd, name: &CStr) -> io::Result<Self> {
        Self::identified(dir, name).map(|f| f.0)
    }

    fn identified(dir: RawFd, name: &CStr) -> io::Result<(Self, kept::Identity)> {
        Self::get(name, |stat| unsafe {
            libc::fstatat(dir, name.as_ptr(), stat, libc::AT_SYMLINK_NOFOLLOW)
        })
    }
}

impl Entry {
    #[cfg(black_steam)]
    pub(super) fn steam_client() -> io::Result<Self> {
        let name = if crate::wow::enabled() {
            c"steamclient.dll"
        } else {
            c"steamclient64.dll"
        };
        // The folder of the session may only have the other width.
        if std::env::var_os("BLACK_STEAM_CLIENT").is_some() {
            return Self::external("BLACK_STEAM_CLIENT", name);
        }
        Self::external("BLACK_STEAM_ROOT", name)
    }

    pub(super) fn runtime(name: &str) -> io::Result<Self> {
        if name == "frame12.dll" {
            return Self::external("BLACK_FRAME12", c"frame12.dll");
        }
        let name = match name {
            "msvcp140.dll" => c"msvcp140.dll",
            "msvcp140_1.dll" => c"msvcp140_1.dll",
            "msvcp140_2.dll" => c"msvcp140_2.dll",
            "msvcp140_atomic_wait.dll" => c"msvcp140_atomic_wait.dll",
            "msvcp140_codecvt_ids.dll" => c"msvcp140_codecvt_ids.dll",
            "vcruntime140.dll" => c"vcruntime140.dll",
            "vcruntime140_1.dll" => c"vcruntime140_1.dll",
            "concrt140.dll" => c"concrt140.dll",
            _ => return Err(io::ErrorKind::NotFound.into()),
        };
        Self::external("BLACK_CRT_DIR", name)
    }

    fn external(root: &str, name: &CStr) -> io::Result<Self> {
        let path = std::env::var_os(root).ok_or(io::ErrorKind::NotFound)?;
        let dir = OpenOptions::new()
            .read(true)
            .custom_flags(DIRECTORY)
            .open(path)?;
        let file = open_at(
            &dir,
            name,
            libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )?;
        Self::regular(file, false)
    }

    /// A file of the folder that holds the saves.
    pub(super) fn host(path: &Path) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
            .open(path)?;
        Self::regular(file, true)
    }

    fn regular(file: File, mounted: bool) -> io::Result<Self> {
        let info = file.metadata()?;
        if !info.is_file() || info.nlink() != 1 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(Self {
            file: Arc::new(file),
            advice: Advice::default(),
            directory: false,
            mounted,
            size: info.len() as usize,
            modified: ((info.mtime() as i128 + 11_644_473_600) * 10_000_000
                + info.mtime_nsec() as i128 / 100)
                .clamp(0, u64::MAX as i128) as u64,
            trace: None,
            laid: None,
        })
    }

    pub(super) fn map_file(&self) -> io::Result<Arc<File>> {
        if !self.mounted || self.directory {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        // Nobody sees which pages the program touches. Of a large file, only the
        // start is worth having in memory.
        self.note(0, self.size.min(32 << 20));
        Ok(self.file.clone())
    }

    /// The game reads this part of the file.
    pub(super) fn note(&self, offset: usize, count: usize) {
        if let Some(trace) = &self.trace {
            trace.note(offset, count);
        }
    }

    pub(super) fn reader(&self) -> Arc<File> {
        self.file.clone()
    }

    pub(super) fn laid(&self) -> Option<Arc<Laid>> {
        self.laid.clone()
    }

    pub(super) fn read(&self, offset: usize, bytes: &mut [u8]) -> io::Result<()> {
        unsafe { self.fill(offset, bytes.as_mut_ptr(), bytes.len(), false) }
    }

    pub(super) fn whole(&self) -> io::Result<Whole> {
        let mut bytes = Vec::with_capacity(self.size);
        unsafe {
            self.fill(0, bytes.as_mut_ptr(), self.size, false)?;
            bytes.set_len(self.size);
        }
        Ok(bytes.into())
    }

    fn identity(&self) -> io::Result<kept::Identity> {
        let get = |stat| unsafe { libc::fstat(self.file.as_raw_fd(), stat) };
        Facts::get(c"", get).map(|found| found.1)
    }

    /// Reads into memory that other threads of the program may be using, so it
    /// is no slice. Set `prefetched` if the caller already requested this range.
    ///
    /// # Safety
    /// `out` has to be writable for `count` bytes.
    pub(super) unsafe fn fill(
        &self,
        offset: usize,
        out: *mut u8,
        count: usize,
        prefetched: bool,
    ) -> io::Result<()> {
        if unsafe { self.read_at(offset, out, count, prefetched) }? != count {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(())
    }

    /// Like `fill`, but the file may end before. Says how much there was.
    ///
    /// # Safety
    /// `out` has to be writable for `count` bytes.
    pub(super) unsafe fn most(
        &self,
        offset: usize,
        out: *mut u8,
        count: usize,
    ) -> io::Result<usize> {
        unsafe { self.read_at(offset, out, count, false) }
    }

    unsafe fn read_at(
        &self,
        offset: usize,
        out: *mut u8,
        count: usize,
        prefetched: bool,
    ) -> io::Result<usize> {
        self.note(offset, count);
        let mut done = match &self.laid {
            Some(laid) => unsafe { laid.copy(offset, out, count) },
            None => 0,
        };
        if done < count
            && self
                .advice
                .reading(&self.file, offset + done, count - done, prefetched)
        {
            self.ahead(offset + done, count - done);
        }
        while done < count {
            let (to, at) = (unsafe { out.add(done) }, (offset + done) as libc::off_t);
            // macOS refuses a request of 2 GiB, and Linux gives less than was asked.
            let part = (count - done).min(1 << 30);
            let got = unsafe { libc::pread(self.file.as_raw_fd(), to.cast(), part, at) };
            match usize::try_from(got) {
                Ok(0) => break,
                Ok(got) => done += got,
                Err(_) => match io::Error::last_os_error() {
                    e if e.kind() == io::ErrorKind::Interrupted => {}
                    e => return Err(e),
                },
            }
        }
        Ok(done)
    }

    /// Tells the system about a large read, for which it would ask the disk in
    /// one small request after another.
    pub(super) fn ahead(&self, offset: usize, count: usize) {
        #[cfg(target_os = "android")]
        for (at, len) in advice::ranges(self.size, offset, count) {
            let fd = self.file.as_raw_fd();
            unsafe { libc::posix_fadvise(fd, at as _, len as _, libc::POSIX_FADV_WILLNEED) };
        }
        #[cfg(not(target_os = "android"))]
        let _ = (offset, count);
    }
}

pub(super) fn open_at(parent: &File, name: &CStr, flags: i32) -> io::Result<File> {
    let fd = unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), flags) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

struct Directory(*mut libc::DIR);
impl Drop for Directory {
    fn drop(&mut self) {
        unsafe {
            libc::closedir(self.0);
        }
    }
}

// A fresh open file description avoids sharing the directory enumeration offset.
pub(super) fn index_names(
    dir: &File,
    wanted: &str,
    build: bool,
) -> io::Result<(HashMap<String, CString>, Option<CString>)> {
    let listing = open_at(dir, c".", DIRECTORY)?;
    let ptr = unsafe { libc::fdopendir(listing.as_raw_fd()) };
    if ptr.is_null() {
        return Err(io::Error::last_os_error());
    }
    let _fd = listing.into_raw_fd();
    let listing = Directory(ptr);
    let mut names = HashMap::new();
    let mut found = None;
    for _ in 0..MAX_NAMES {
        let entry = unsafe { libc::readdir(listing.0) };
        if entry.is_null() {
            break;
        }
        let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
        let Ok(text) = name.to_str() else { continue };
        if matches!(text, "." | "..") {
            continue;
        }
        if !build {
            if text.eq_ignore_ascii_case(wanted) {
                found = Some(name.to_owned());
                break;
            }
        } else {
            names
                .entry(text.to_ascii_lowercase())
                .or_insert_with(|| name.to_owned());
        }
    }
    Ok((names, found))
}

impl Names {
    /// Does `act` with the name that the folder has for `part`, whatever its case.
    fn find<T>(
        cache: &Mutex<Self>,
        parent: &File,
        key: &str,
        part: &str,
        act: impl Fn(&CStr) -> io::Result<T>,
    ) -> io::Result<T> {
        // Never hold the index lock over readdir or openat: non-detached CRT
        // lookups can use this cache while a mounted read is being prepared.
        let cached = {
            let mut cache = cache.lock().unwrap();
            cache.clock += 1;
            let now = cache.clock;
            cache.dirs.get_mut(key).map(|folder| {
                folder.used = now;
                (folder.names.get(part).cloned(), folder.stamp)
            })
        };
        let observed = cached.as_ref().map(|(_, stamp)| *stamp);
        let mut stamp = None;
        if let Some((found, previous)) = cached {
            if previous.is_some() {
                stamp = directory_stamp(parent).ok();
            }
            if stamp == previous {
                return match found {
                    Some(name) => act(&name),
                    None => act(&CString::new(part).map_err(|_| io::ErrorKind::InvalidInput)?),
                };
            }
        }
        let name = CString::new(part).map_err(|_| io::ErrorKind::InvalidInput)?;
        let err = match act(&name) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => err,
            result => return result,
        };
        let before = stamp.or_else(|| directory_stamp(parent).ok());
        let (index, _) = index_names(parent, part, true)?;
        let result = index.get(part).ok_or(err).and_then(|n| act(n));
        if before.is_none() || before != directory_stamp(parent).ok() {
            return result;
        }
        // Destroy displaced tables only after dropping the lock.
        let mut retired = Vec::new();
        let mut cache = cache.lock().unwrap();
        // A later listing may have been published while this one was
        // checking the directory. Preserve it, including negative entries.
        if cache.dirs.get(key).map(|folder| folder.stamp) != observed {
            return result;
        }
        if let Some(old) = cache.dirs.remove(key) {
            cache.indexed -= old.names.len();
            retired.push(old);
        }
        while cache.indexed + index.len() > MAX_INDEX || cache.dirs.len() >= 128 {
            let victim = cache
                .dirs
                .iter()
                .min_by_key(|(_, f)| f.used)
                .unwrap()
                .0
                .clone();
            let old = cache.dirs.remove(&victim).unwrap();
            cache.indexed -= old.names.len();
            retired.push(old);
        }
        cache.indexed += index.len();
        let used = cache.clock;
        let stamp = if index.len() >= SMALL_INDEX {
            before
        } else {
            None
        };
        cache.dirs.insert(
            key.to_owned(),
            Folder {
                names: index,
                used,
                stamp,
            },
        );
        drop(cache);
        result
    }
}

pub(super) fn reserved(name: &str) -> bool {
    [
        "users",
        "windows",
        "program files",
        "program files (x86)",
        "programdata",
    ]
    .iter()
    .any(|p| name.eq_ignore_ascii_case(p))
}

pub(super) fn component(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !matches!(name, "." | "..")
        && !name.contains(['/', '\\', ':', '\0'])
}

impl Mount {
    pub(super) fn child(&self, display: String) -> io::Result<Self> {
        Ok(Self {
            root: self.root.clone(),
            program_data: self.program_data.clone(),
            exe: paths::key(display.clone()),
            display,
            names: Default::default(),
            start: self.start.clone(),
        })
    }

    pub(super) fn from_environment() -> Result<Option<Self>> {
        let Some((root, mut mount)) = Self::named()? else {
            return Ok(None);
        };
        start::Start::begin(&mut mount, &root);
        Ok(Some(mount))
    }

    /// Brings to memory what the game read the last time it started.
    pub(super) fn read_ahead() -> Result<()> {
        let (root, mut mount) = Self::named()?.ok_or("no game to read")?;
        start::Start::only_read(&mut mount, &root);
        Ok(())
    }

    /// The folder and the program that the environment names.
    fn named() -> Result<Option<(PathBuf, Self)>> {
        let (root, exe) = match (
            std::env::var_os("BLACK_GAME_ROOT"),
            std::env::var_os("BLACK_GAME_EXE"),
        ) {
            (None, None) => return Ok(None),
            (Some(root), Some(exe)) => (PathBuf::from(root), exe),
            _ => return Err("both game root and relative game executable are required".into()),
        };
        let exe = exe.to_str().ok_or("game executable must be UTF-8")?;
        if let Some(steam) = std::env::var_os("BLACK_STEAM_ROOT")
            && root.parent() != Some(Path::new(&steam).join("steamapps/common").as_path())
        {
            return Err("game root is not an installed Steam directory".into());
        }
        let mut mount = Self::new(&root, exe)?;
        if let Some(data) = std::env::var_os("BLACK_PROGRAM_DATA") {
            mount.set_program_data(Path::new(&data))?;
        }
        Ok(Some((root, mount)))
    }

    pub(super) fn set_program_data(&mut self, path: &Path) -> Result<()> {
        if !path.is_absolute()
            || path.file_name().is_none()
            || path
                .components()
                .any(|x| x == std::path::Component::ParentDir)
        {
            return Err("invalid program data mount".into());
        }
        let dir = path.parent().unwrap().join(path.file_name().unwrap());
        self.program_data = Some(
            OpenOptions::new()
                .read(true)
                .custom_flags(DIRECTORY)
                .open(dir)
                .map_err(|e| format!("program data directory: {e}"))?
                .into(),
        );
        Ok(())
    }

    pub(super) fn new(root: &Path, exe: &str) -> Result<Self> {
        if !root.is_absolute()
            || root.file_name().is_none()
            || root
                .components()
                .any(|x| x == std::path::Component::ParentDir)
            || exe.contains(['"', '\t', '\n', '\r'])
            || !exe.split(['/', '\\']).all(component)
            || !exe.to_ascii_lowercase().ends_with(".exe")
        {
            return Err("invalid game mount".into());
        }
        let root = root.parent().unwrap().join(root.file_name().unwrap());
        let root = OpenOptions::new()
            .read(true)
            .custom_flags(DIRECTORY)
            .open(root)
            .map_err(|e| format!("game directory: {e}"))?;
        let display = paths::full(r"C:\", exe)?;
        let exe = paths::key(display.clone());
        let mut mount = Self {
            root: Arc::new(root),
            program_data: None,
            exe: exe.clone(),
            display,
            names: Default::default(),
            start: Default::default(),
        };
        if mount
            .open(&exe)
            .map_err(|e| format!("game executable: {e}"))?
            .directory
        {
            return Err("game executable is a directory".into());
        }
        Ok(mount)
    }

    pub(super) fn is_exe(&self, path: &str) -> bool {
        self.exe == path
    }

    /// All of a library that the game loads, which may have been read ahead.
    pub(super) fn library(&self, path: &str, entry: &Entry) -> io::Result<Whole> {
        if !entry.mounted {
            return entry.whole();
        }
        match self.start.library(path, entry) {
            Some(ready) => Ok(ready),
            None => entry.whole(),
        }
    }

    /// Stops in the middle those who look for a file, while it is held.
    #[cfg(test)]
    pub(super) fn hold(&self) -> impl Sized + '_ {
        self.names.lock().unwrap()
    }

    #[cfg(test)]
    pub(super) fn users(&self) -> usize {
        Arc::strong_count(&self.names)
    }

    /// Keeps a file for the call that this thread is about to repeat, which
    /// starts by opening it.
    pub(super) fn set_aside(self, path: String, entry: Entry) {
        ASIDE.set(Some((self, path, entry)));
    }

    pub(super) fn open(&mut self, path: &str) -> io::Result<Entry> {
        if let Some((mount, kept, entry)) = ASIDE.take()
            && Arc::ptr_eq(&mount.names, &self.names)
            && kept == path
        {
            return Ok(entry);
        }
        let mut entry = self.bring(path)?;
        if !entry.directory {
            entry.trace = self.start.trace(path);
        }
        Ok(entry)
    }

    /// Opens a file, unless it still is.
    fn bring(&self, path: &str) -> io::Result<Entry> {
        let kept = &self.start.kept;
        self.find(path, |dir, name| {
            let (seen, identity) = Facts::identified(dir.as_raw_fd(), name)?;
            let found = (!seen.directory)
                .then(|| kept.find(path, identity))
                .flatten();
            let (file, facts, advice) = if let Some(found) = found {
                found
            } else {
                let file = open_at(dir, name, ANY)?;
                let facts = Facts::of(&file, name)?;
                let advice = if !facts.directory && !seen.directory {
                    let advice = Advice::new(&file, facts.size);
                    kept.keep(path, identity, &file, facts, &advice);
                    advice
                } else {
                    Advice::default()
                };
                (file, facts, advice)
            };
            Ok(Entry {
                file: Arc::new(file),
                advice,
                mounted: true,
                directory: facts.directory,
                size: facts.size,
                modified: facts.modified,
                trace: None,
                laid: self.start.laid(path, identity, facts.size),
            })
        })
    }

    /// Answers and refuses as `open` does. The file stays closed: opening one
    /// can mean asking another process for it.
    pub(super) fn stat(&self, path: &str) -> io::Result<Facts> {
        self.find(path, |dir, name| {
            let dir = dir.as_raw_fd();
            let facts = Facts::named(dir, name)?;
            if unsafe { libc::faccessat(dir, name.as_ptr(), libc::R_OK, 0) } != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(facts)
        })
    }

    /// Does `act` with the last name of the path, in the folder that has it.
    fn find<T>(&self, path: &str, act: impl Fn(&File, &CStr) -> io::Result<T>) -> io::Result<T> {
        let invalid = || io::Error::from(io::ErrorKind::PermissionDenied);
        let Some(relative) = path.strip_prefix(r"c:\") else {
            return Err(invalid());
        };
        let first = relative.split('\\').next().unwrap_or_default();
        let (root, mut at) = if first.eq_ignore_ascii_case("programdata") {
            let dir = self.program_data.as_ref().ok_or(io::ErrorKind::NotFound)?;
            if first.len() == relative.len() {
                return act(dir, c".");
            }
            (dir, first.len() + 1)
        } else if reserved(first) {
            return Err(io::ErrorKind::NotFound.into());
        } else {
            (&self.root, 0)
        };
        let mut subdir: Option<File> = None;
        for (depth, part) in relative[at..].split('\\').enumerate() {
            if depth >= MAX_DEPTH || !component(part) {
                return Err(invalid());
            }
            let parent = subdir.as_ref().unwrap_or(root);
            let key = &relative[..at];
            at += part.len();
            if at == relative.len() {
                return Names::find(&self.names, parent, key, part, |name| act(parent, name));
            }
            at += 1;
            // The cache stores names only. Revalidate every component with O_NOFOLLOW.
            let next = Names::find(&self.names, parent, key, part, |name| {
                open_at(parent, name, DIRECTORY)
            })?;
            subdir = Some(next);
        }
        Err(invalid())
    }
}

impl Entry {
    pub(super) fn version(&self) -> io::Result<Option<Vec<u8>>> {
        let bad = || io::Error::from(io::ErrorKind::InvalidData);
        let u16_at = |buf: &[u8], off: usize| {
            u16::from_le_bytes(buf[off..off + 2].try_into().unwrap()) as usize
        };
        let u32_at = |buf: &[u8], off: usize| {
            u32::from_le_bytes(buf[off..off + 4].try_into().unwrap()) as usize
        };
        let mut dos = [0; 64];
        self.read(0, &mut dos)?;
        if !dos.starts_with(b"MZ") {
            return Err(bad());
        }
        let pe = u32_at(&dos, 60);
        let mut hdr = [0; 160];
        self.read(pe, &mut hdr)?;
        if !hdr.starts_with(b"PE\0\0\x64\x86") || u16_at(&hdr, 24) != 0x20b {
            return Err(bad());
        }
        let n = u16_at(&hdr, 6);
        let opt = u16_at(&hdr, 20);
        if !(1..=96).contains(&n) || opt < 112 {
            return Err(bad());
        }
        if opt < 136 || u32_at(&hdr, 132) < 3 || u32_at(&hdr, 152) == 0 {
            return Ok(None);
        }
        let mut sections = [0; 96 * 40];
        self.read(pe + 24 + opt, &mut sections[..n * 40])?;
        let raw = |rva: usize, size: usize| -> io::Result<usize> {
            for section in sections[..n * 40].as_chunks::<40>().0 {
                if let Some(delta) = rva.checked_sub(u32_at(section, 12))
                    && delta + size <= u32_at(section, 16)
                {
                    let start = u32_at(section, 20) + delta;
                    if start + size <= self.size {
                        return Ok(start);
                    }
                }
            }
            Err(bad())
        };
        // Version queries need only the resource directory and the selected data, not the whole DLL.
        let mut tree = vec![0; u32_at(&hdr, 156).min(1 << 20)];
        self.read(raw(u32_at(&hdr, 152), tree.len())?, &mut tree)?;
        let Some(span) = crate::pe::version_entry(&tree).map_err(|_| bad())? else {
            return Ok(None);
        };
        if span.is_empty() || span.len() > 1 << 20 {
            return Err(bad());
        }
        let mut data = vec![0; span.len()];
        self.read(raw(span.start, span.len())?, &mut data)?;
        Ok(Some(data))
    }
}
