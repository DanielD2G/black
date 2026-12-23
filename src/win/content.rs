pub(super) mod search;
use super::*;
use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd};
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::sync::{Arc, Mutex};

const DIRECTORY: i32 = libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
const MAX_INDEX: usize = 16_384;
const MAX_NAMES: usize = 131_072;
const MAX_DEPTH: usize = 64;

#[derive(Clone)]
pub(super) struct Mount {
    root: Arc<File>,
    program_data: Option<Arc<File>>,
    exe: String,
    pub(super) display: String,
    names: Arc<Mutex<Names>>,
}

#[derive(Default)]
struct Names {
    dirs: HashMap<String, HashMap<String, CString>>,
    indexed: usize,
}

#[derive(Clone)]
pub(super) struct Entry {
    file: Arc<File>,
    mounted: bool,
    pub(super) directory: bool,
    pub(super) size: usize,
    pub(super) modified: u64,
}

impl Entry {
    #[cfg(target_os = "android")]
    pub(super) fn steam_client() -> io::Result<Self> {
        Self::external("BLACK_STEAM_ROOT", c"steamclient64.dll")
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
            directory: false,
            mounted,
            size: info.len() as usize,
            modified: ((info.mtime() as i128 + 11_644_473_600) * 10_000_000
                + info.mtime_nsec() as i128 / 100)
                .clamp(0, u64::MAX as i128) as u64,
        })
    }

    pub(super) fn map_file(&self) -> io::Result<Arc<File>> {
        if !self.mounted || self.directory {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        Ok(self.file.clone())
    }

    pub(super) fn reader(&self) -> Arc<File> {
        self.file.clone()
    }

    pub(super) fn read(&self, offset: usize, bytes: &mut [u8]) -> io::Result<()> {
        self.file.read_exact_at(bytes, offset as u64)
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
        if !build || names.len() >= MAX_INDEX {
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
    fn open(
        cache: &Mutex<Self>,
        parent: &File,
        key: &str,
        part: &str,
        flags: i32,
    ) -> io::Result<File> {
        // Never hold the index lock over readdir or openat: non-detached CRT
        // lookups can use this cache while a mounted read is being prepared.
        let cached = cache
            .lock()
            .unwrap()
            .dirs
            .get(key)
            .map(|index| (index.get(part).cloned(), index.len()));
        if let Some((Some(name), _)) = &cached {
            return open_at(parent, name, flags);
        }
        let name = CString::new(part).map_err(|_| io::ErrorKind::InvalidInput)?;
        let err = match open_at(parent, &name, flags) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => err,
            result => return result,
        };
        if let Some((_, len)) = cached {
            if len < MAX_INDEX {
                return Err(err);
            }
            let (_, extra) = index_names(parent, part, false)?;
            return open_at(parent, &extra.ok_or(err)?, flags);
        }
        let (index, extra) = index_names(parent, part, true)?;
        let name = index.get(part).or(extra.as_ref());
        let result = name.ok_or(err).and_then(|n| open_at(parent, n, flags));
        let mut cache = cache.lock().unwrap();
        if !cache.dirs.contains_key(key) {
            if cache.indexed + index.len() > MAX_INDEX || cache.dirs.len() >= 128 {
                cache.dirs.clear();
                cache.indexed = 0;
            }
            cache.indexed += index.len();
            cache.dirs.insert(key.to_owned(), index);
        }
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
        })
    }

    pub(super) fn from_environment() -> Result<Option<Self>> {
        let (root, exe) = match (
            std::env::var_os("BLACK_GAME_ROOT"),
            std::env::var_os("BLACK_GAME_EXE"),
        ) {
            (None, None) => return Ok(None),
            (Some(root), Some(exe)) => (root, exe),
            _ => return Err("both game root and relative game executable are required".into()),
        };
        let root = Path::new(&root);
        let exe = exe.to_str().ok_or("game executable must be UTF-8")?;
        if let Some(steam) = std::env::var_os("BLACK_STEAM_ROOT")
            && root.parent() != Some(Path::new(&steam).join("steamapps/common").as_path())
        {
            return Err("game root is not an installed Steam directory".into());
        }
        let mut mount = Self::new(root, exe)?;
        if let Some(data) = std::env::var_os("BLACK_PROGRAM_DATA") {
            mount.set_program_data(Path::new(&data))?;
        }
        Ok(Some(mount))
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

    pub(super) fn open(&mut self, path: &str) -> io::Result<Entry> {
        let invalid = || io::Error::from(io::ErrorKind::PermissionDenied);
        let Some(relative) = path.strip_prefix(r"c:\") else {
            return Err(invalid());
        };
        let first = relative.split('\\').next().unwrap_or_default();
        let (root, mut at) = if first.eq_ignore_ascii_case("programdata") {
            let dir = self.program_data.as_ref().ok_or(io::ErrorKind::NotFound)?;
            if first.len() == relative.len() {
                return Ok(Entry {
                    file: Arc::new(open_at(dir, c".", DIRECTORY)?),
                    mounted: true,
                    directory: true,
                    size: 0,
                    modified: 0,
                });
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
            let last = at == relative.len();
            at += 1;
            let flags = if last {
                libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC | libc::O_NOCTTY
            } else {
                DIRECTORY
            };
            // The cache stores names only. Revalidate every component with O_NOFOLLOW.
            let file = Names::open(&self.names, parent, key, part, flags)?;
            if last {
                let meta = file.metadata()?;
                let directory = meta.is_dir();
                if !directory && (!meta.is_file() || meta.nlink() != 1) {
                    return Err(invalid());
                }
                let modified = (meta.mtime() as i128 + 11_644_473_600) * 10_000_000
                    + meta.mtime_nsec() as i128 / 100;
                return Ok(Entry {
                    file: Arc::new(file),
                    mounted: true,
                    directory,
                    size: if directory { 0 } else { meta.len() as usize },
                    modified: modified.clamp(0, u64::MAX as i128) as u64,
                });
            }
            subdir = Some(file);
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
