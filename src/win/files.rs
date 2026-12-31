mod concurrent;
pub(crate) use completion::Idle;
pub(super) use concurrent::Files;
pub(crate) use concurrent::{FAST_STDIO, NativeFiles};
mod blob;
mod certificates;
pub(super) mod completion;
mod enumeration;
mod extended;
mod handles;
mod host_io;
use host_io::IoResult;
pub(crate) use host_io::{READERS, Reads};
mod ioctl;
mod locks;
pub(super) mod mapping;
pub(crate) mod saves;
mod stat;
mod stdio;
mod temporary;
use super::content::{Entry, Facts, Mount, Whole};
use super::*;
use blob::Blob;
use std::cell::Cell;
use std::io;
use std::rc::Rc;

type Temporary = BTreeMap<String, Blob>;
const READ: u8 = 1;
const WRITE: u8 = 2;
const DELETE: u8 = 4;
const WRITE_ATTRIBUTES: u8 = 8;
const MAX_TEMP_FILES: usize = 1024;
// What one read may leave with Black until the program gets it, and what native code
// moves with one call, since whoever stops the program waits for it.
const MAX_IO: usize = 64 << 20;
const MAX_TEMP: usize = 128 << 20;
const FILE_ATTRIBUTE_READONLY: u32 = 1;
const FILE_ATTRIBUTE_HIDDEN: u32 = 2;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;
const SETTABLE: u32 =
    FILE_ATTRIBUTE_READONLY | FILE_ATTRIBUTE_HIDDEN | 0x4 | 0x20 | 0x100 | 0x1000 | 0x2000;
const FILE_FLAG_OVERLAPPED: u32 = 0x40000000;
const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x04000000;
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x02000000;
const FILE_WRITE_ATTRIBUTES: u32 = 0x100;
const WRITE_ACCESS: u32 = 0x500d_0156;
const STATUS_PENDING: u64 = 0x103;
const STATUS_CANCELLED: u64 = 0xc0000120;
const STATUS_ACCESS_VIOLATION: u64 = 0xc0000005;
const STATUS_END_OF_FILE: u64 = 0xc0000011;

enum Data {
    Exe,
    Installed(Entry),
    /// A file of the game that was looked at and not opened.
    Seen(Facts),
    Temp(String),
    Stdio(Cell<usize>),
    Directory,
}

impl Data {
    fn size(&self, source: &[u8], temporary: &Temporary) -> usize {
        match self {
            Self::Exe => source.len(),
            Self::Installed(f) => f.size,
            Self::Seen(f) => f.size,
            Self::Temp(path) => temporary[path].len(),
            Self::Stdio(len) => len.get(),
            Self::Directory => 0,
        }
    }

    fn directory(&self) -> bool {
        matches!(
            self,
            Self::Directory
                | Self::Installed(Entry {
                    directory: true,
                    ..
                })
                | Self::Seen(Facts {
                    directory: true,
                    ..
                })
        )
    }

    fn modified(&self) -> u64 {
        match self {
            Self::Installed(file) => file.modified,
            Self::Seen(file) => file.modified,
            _ => 0,
        }
    }

    fn read(
        &self,
        offset: usize,
        buf: &mut [u8],
        source: &[u8],
        temporary: &Temporary,
    ) -> io::Result<()> {
        match self {
            Self::Exe => buf.copy_from_slice(&source[offset..offset + buf.len()]),
            Self::Installed(file) => return file.read(offset, buf),
            Self::Temp(path) => buf.copy_from_slice(&temporary[path][offset..offset + buf.len()]),
            Self::Seen(_) | Self::Stdio(_) | Self::Directory => {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
        }
        Ok(())
    }
}

struct Handle {
    file: Rc<OpenFile>,
    stream: Option<u64>,
    overlapped: bool,
    completion: Option<completion::Association>,
    skip_completion: bool,
    enumeration: Option<Box<enumeration::Cursor>>,
    handle_flags: u32,
}

impl std::ops::Deref for Handle {
    type Target = OpenFile;

    fn deref(&self) -> &OpenFile {
        &self.file
    }
}

struct OpenFile {
    data: Data,
    pos: Cell<usize>,
    path: String,
    access: u8,
    deny: u8,
    append: bool,
    delete_on_close: bool,
}

pub(super) fn write_times(out: &mut [u8], times: [u64; 3]) {
    for (field, time) in out.as_chunks_mut::<8>().0.iter_mut().zip(times) {
        field.copy_from_slice(&time.to_le_bytes());
    }
}

/// WIN32_FILE_ATTRIBUTE_DATA
fn attribute_data(attrs: u32, times: [u64; 3], size: u64) -> [u8; 36] {
    let mut out = [0; 36];
    out[..4].copy_from_slice(&attrs.to_le_bytes());
    write_times(&mut out[4..28], times);
    out[28..32].copy_from_slice(&((size >> 32) as u32).to_le_bytes());
    out[32..].copy_from_slice(&(size as u32).to_le_bytes());
    out
}

fn put32(image: &mut Image, addr: u64, value: u32) -> Result<()> {
    let i = image.writable(addr, 4)?;
    image.mem[i..i + 4].copy_from_slice(&value.to_le_bytes());
    Ok(())
}

fn get32(image: &Image, addr: u64) -> Result<u32> {
    let i = image.offset(addr, 4)?;
    Ok(u32::from_le_bytes(image.mem[i..i + 4].try_into().unwrap()))
}

fn failure(image: &mut Image, code: u32, result: u64) -> Result<u64> {
    set_error(image, code)?;
    Ok(result)
}

fn io_error(err: &io::Error) -> u32 {
    match err.kind() {
        io::ErrorKind::NotFound => 2,
        io::ErrorKind::NotADirectory => 3,
        io::ErrorKind::InvalidInput => 87,
        _ => 5,
    }
}

fn seek(base: usize, delta: i64) -> Option<usize> {
    base.checked_add_signed(delta as isize)
        .filter(|&n| n <= i64::MAX as usize)
}

fn seek_position(
    current: usize,
    len: usize,
    delta: i64,
    origin: u32,
    wide: bool,
) -> std::result::Result<usize, u32> {
    let base = match origin {
        0 => 0,
        1 => current,
        2 => len,
        _ => return Err(87),
    };
    let pos = seek(base, delta).ok_or(131u32)?;
    if !wide && pos > u32::MAX as usize {
        return Err(87);
    }
    Ok(pos)
}

impl Handle {
    fn set_position(
        &self,
        image: &mut Image,
        result: std::result::Result<usize, u32>,
        ex: bool,
        out: u64,
    ) -> Result<u64> {
        let pos = match result {
            Ok(pos) => pos,
            Err(e) => return failure(image, e, if ex { 0 } else { u32::MAX as u64 }),
        };
        if out != 0 {
            if ex {
                image.put64(out, pos as u64)?
            } else {
                put32(image, out, (pos >> 32) as u32)?
            }
        }
        self.pos.set(pos);
        if !ex && pos as u32 == u32::MAX {
            set_error(image, 0)?
        }
        Ok(if ex { 1 } else { pos as u32 as u64 })
    }
}

fn file_size(image: &mut Image, len: usize, ex: bool, out: u64) -> Result<u64> {
    if ex {
        image.put64(out, len as u64)?;
        return Ok(1);
    }
    if out != 0 {
        put32(image, out, (len >> 32) as u32)?
    }
    if len as u32 == u32::MAX {
        set_error(image, 0)?
    }
    Ok(len as u32 as u64)
}

#[derive(Default)]
pub(super) struct Local {
    pub(super) files: Temporary,
    pub(super) mount: Option<Mount>,
    cwd: Option<String>,
    pub(super) dll_dir: Option<String>,
    dll_dirs: BTreeMap<u64, String>,
    version_cache: Option<(String, Option<Vec<u8>>)>,
    handles: BTreeMap<u64, Handle>,
    ports: BTreeMap<u64, Rc<completion::Port>>,
    locks: locks::Locks,
    pending_delete: BTreeSet<String>,
    attributes: BTreeMap<String, u32>,
    times: BTreeMap<String, [u64; 3]>,
    last_temp: u16,
    indices: BTreeMap<String, u64>,
    next_index: u64,
    streams: BTreeMap<u64, Stream>,
    bytes: usize,
    fds: Vec<u64>,
    saves: Option<saves::Saves>,
    /// Folders found on disk, which do not count against the guest.
    pub(super) imported_folders: usize,
}

struct Stream<F = Rc<OpenFile>> {
    fd: u32,
    file: F,
    handle: u64,
    eof: bool,
    writing: bool,
    text_end: Option<usize>,
    pushback: Vec<(u8, u16)>,
    access: u8,
    append: bool,
    failed: bool,
    cache: stdio::Cache,
    binary: bool,
}

impl Local {
    pub(super) fn attrs(&self, path: &str, directory: bool) -> u32 {
        let bits = self.attributes.get(path).copied().unwrap_or(0);
        if directory {
            bits | FILE_ATTRIBUTE_DIRECTORY
        } else if bits == 0 {
            FILE_ATTRIBUTE_NORMAL
        } else {
            bits
        }
    }

    fn set_attrs(&mut self, path: &str, flags: u32) {
        let bits = flags & SETTABLE;
        if bits == 0 {
            self.attributes.remove(path);
        } else {
            self.attributes.insert(path.to_owned(), bits);
        }
    }

    fn read_only(&self, path: &str) -> bool {
        self.attrs(path, false) & FILE_ATTRIBUTE_READONLY != 0
    }

    fn in_use(&self, path: &str) -> bool {
        let same = |data: &Data| matches!(data,Data::Temp(p) if p==path);
        self.handles.values().any(|h| same(&h.data))
    }

    pub(super) fn executable(&self) -> &str {
        self.mount.as_ref().map_or(r"C:\game.exe", |m| &m.display)
    }

    pub(super) fn is_exe(&self, path: &str) -> bool {
        path == r"c:\game.exe" || self.mount.as_ref().is_some_and(|m| m.is_exe(path))
    }

    fn application_dir(&self) -> &str {
        let exe = self.executable();
        &exe[..exe.rfind('\\').unwrap().max(3)]
    }

    pub(super) fn directory(&self) -> &str {
        self.cwd
            .as_deref()
            .unwrap_or_else(|| self.application_dir())
    }

    pub(super) fn set_directory(&mut self, dir: String) {
        self.cwd = Some(dir)
    }

    pub(super) fn path(&self, name: &str) -> Result<String> {
        paths::full(self.directory(), name).map(paths::key)
    }

    pub(super) fn library(&mut self, path: &str) -> Result<Option<(String, Whole)>> {
        let Some((location, entry)) = self.library_entry(path)? else {
            return Ok(None);
        };
        if entry.directory || entry.size == 0 {
            return Ok(None);
        }
        if entry.size > crate::pe::MAX_IMAGE {
            return Err(format!("{} {location}", dll::NO_ROOM));
        }
        let bytes = match &self.mount {
            Some(mount) => mount.library(&paths::key(location.clone()), &entry),
            None => entry.whole(),
        }
        .map_err(|e| format!("DLL read: {e}"))?;
        Ok(Some((location, bytes)))
    }

    /// Where a library is, and its file.
    pub(super) fn library_entry(&mut self, path: &str) -> Result<Option<(String, Entry)>> {
        #[cfg(any(target_os = "android", black_mac_vulkan))]
        if path.eq_ignore_ascii_case(super::frame12::LIBRARY) && super::frame12::folder().is_some()
        {
            return Self::runtime_library(path);
        }
        if self.mount.is_none() {
            return Ok(None);
        }
        let bare = !path.contains(['\\', '/', ':']);
        let mut dirs = [None, None];
        if bare {
            let app = self.application_dir();
            dirs[0] = Some(paths::full(app, path)?);
            let extra = self.dll_dir.as_deref().unwrap_or_else(|| self.directory());
            if !extra.is_empty() && !app.eq_ignore_ascii_case(extra) {
                dirs[1] = Some(paths::full(extra, path)?);
            }
        } else {
            dirs[0] = Some(paths::full(self.directory(), path)?);
        }
        let mount = self.mount.as_mut().unwrap();
        let extra = self
            .dll_dirs
            .values()
            .rev()
            .filter(|_| bare)
            .filter_map(|d| paths::full(d, path).ok());
        for location in dirs.into_iter().flatten().chain(extra) {
            match mount.open(&paths::key(location.clone())) {
                Ok(entry) => return Ok(Some((location, entry))),
                Err(err) if err.kind() == io::ErrorKind::NotFound => (),
                Err(_) => return Ok(None),
            }
        }
        if bare {
            Self::runtime_library(path)
        } else {
            Ok(None)
        }
    }
    fn runtime_library(path: &str) -> Result<Option<(String, Entry)>> {
        let name = path.to_ascii_lowercase();
        match Entry::runtime(&name) {
            Ok(entry) => Ok(Some((format!(r"C:\Windows\System32\{name}"), entry))),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("runtime DLL: {e}")),
        }
    }
}

impl System {
    pub fn mount_game(&mut self) -> Result<()> {
        self.files.mount = Mount::from_environment()?;
        if self.files.mount.is_some() {
            self.launch
                .set_tail(std::env::var("BLACK_GAME_ARGS").unwrap_or_default());
        }
        let home = std::env::var_os("BLACK_USER_FILES").filter(|v| !v.is_empty());
        let home = home.as_deref().map(std::path::Path::new);
        let saved = self.open_saves(home)?;
        if let Some(home) = home.filter(|_| !saved) {
            self.import_user_files(home)
                .map_err(|e| format!("user files: {e}"))?;
        }
        self.import_settings(home);
        Ok(())
    }

    /// Brings in the registry of the user, from the folder of saves and from
    /// the prefix that holds `home`.
    fn import_settings(&mut self, home: Option<&std::path::Path>) {
        // The folder is drive_c/users/NAME of a prefix, next to its hives.
        let prefix = home.and_then(|home| Some(home.ancestors().nth(3)?.join("user.reg")));
        self.registry.restore(prefix, self.files.save_link());
    }

    /// Copies the documents and settings under a host user folder into the
    /// files that live in memory. Nothing is written back without BLACK_SAVE_DIR.
    fn import_user_files(&mut self, home: &std::path::Path) -> io::Result<()> {
        const FOLDERS: [&str; 4] = [
            "Saved Games",
            "Documents",
            "AppData/LocalLow",
            "AppData/Roaming",
        ];
        let mut pending: Vec<(std::path::PathBuf, String, u8)> = FOLDERS
            .iter()
            .map(|f| {
                let key = format!(r"c:\users\player\{}", f.replace('/', r"\"));
                (home.join(f), key.to_ascii_lowercase(), 0)
            })
            .collect();
        let mut count = 0;
        while let Some((host, folder, depth)) = pending.pop() {
            let items = match std::fs::read_dir(&host) {
                Ok(items) => items,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            };
            std::sync::Arc::make_mut(&mut self.directories).insert(folder.clone());
            for item in items {
                let item = item?;
                // Links lead out of the user folder, or back into it.
                let kind = item.file_type()?;
                let Ok(name) = item.file_name().into_string() else {
                    continue;
                };
                let key = format!(r"{folder}\{}", name.to_ascii_lowercase());
                if kind.is_dir() && depth < 8 && self.directories.len() < 512 {
                    pending.push((item.path(), key.clone(), depth + 1));
                } else if kind.is_file() && !key.ends_with(".log") {
                    let meta = item.metadata()?;
                    let size = meta.len();
                    if count == MAX_TEMP_FILES / 2
                        || size > (MAX_TEMP / 2 - self.files.bytes.min(MAX_TEMP / 2)) as u64
                    {
                        eprintln!("compat user_files skipped {name} bytes={size}");
                        continue;
                    }
                    let data = std::fs::read(item.path())?;
                    self.files.bytes += data.len();
                    // Games look for the newest save by its time.
                    let file = Blob::saved(data, saves::filetime(&meta));
                    self.files.files.insert(key.clone(), file);
                    count += 1;
                } else {
                    continue;
                }
                self.spelling.insert(key, name);
            }
        }
        eprintln!("compat user_files count={count} bytes={}", self.files.bytes);
        Ok(())
    }

    pub(super) fn has_directory(&mut self, path: &str) -> bool {
        self.look(path).is_ok_and(|d| d.directory())
    }

    pub(super) fn has_path(&mut self, path: &str) -> bool {
        self.look(path).is_ok()
    }

    fn local_input(&self, path: &str) -> Option<Data> {
        if self.files.is_exe(path) {
            return Some(Data::Exe);
        }
        if self.directories.contains(path) {
            return Some(Data::Directory);
        }
        if self.files.files.contains_key(path) {
            return Some(Data::Temp(path.to_string()));
        }
        None
    }

    fn input(&mut self, path: &str) -> io::Result<Data> {
        match self.kept(path) {
            Some(data) => data,
            None => self.installed(path, |mount| mount.open(path).map(Data::Installed)),
        }
    }

    /// Like `input`, without opening a file of the game.
    fn examine(&mut self, path: &str) -> io::Result<Data> {
        match self.kept(path) {
            Some(data) => data,
            None => self.installed(path, |mount| mount.stat(path).map(Data::Seen)),
        }
    }

    /// What does not belong to the game. A file on disk comes into memory.
    fn kept(&mut self, path: &str) -> Option<io::Result<Data>> {
        match self.local_input(path) {
            Some(local) => Some(Ok(local)),
            None => self.files.load(path),
        }
    }

    /// Like `examine`, without bringing a file on disk into memory.
    fn look(&mut self, path: &str) -> io::Result<Data> {
        if let Some(local) = self
            .local_input(path)
            .map(Ok)
            .or_else(|| self.files.peek(path))
        {
            return local;
        }
        self.installed(path, |mount| mount.stat(path).map(Data::Seen))
    }

    fn installed(
        &mut self,
        path: &str,
        find: impl FnOnce(&mut Mount) -> io::Result<Data>,
    ) -> io::Result<Data> {
        if self.files.gone(path) {
            return Err(io::ErrorKind::NotFound.into());
        }
        #[cfg(target_os = "android")]
        if self.steam.is_some() && super::discovery::is_client(path) {
            return Entry::steam_client().map(Data::Installed);
        }
        let mount = self.files.mount.as_mut().ok_or(io::ErrorKind::NotFound)?;
        find(mount)
    }

    pub(super) fn file_version(&mut self, op: &str, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let size_only = op.starts_with("GetFileVersionInfoSize");
        if size_only && b != 0 {
            put32(image, b, 0)?;
        }
        let name = string(image, a, op.ends_with('W'))?;
        let Ok(path) = self.files.path(&name) else {
            return failure(image, 123, 0);
        };
        let main = self.files.is_exe(&path);
        if !main
            && !self
                .files
                .version_cache
                .as_ref()
                .is_some_and(|(key, _)| key == &path)
        {
            let entry = match self.input(&path) {
                Ok(Data::Installed(entry)) if !entry.directory => entry,
                Ok(_) => return failure(image, 1813, 0),
                Err(err) => return failure(image, io_error(&err), 0),
            };
            let Ok(data) = entry.version() else {
                return failure(image, 193, 0);
            };
            self.files.version_cache = Some((path, data));
        }
        let external = if main {
            None
        } else {
            self.files
                .version_cache
                .as_ref()
                .and_then(|(_, data)| data.as_ref())
        };
        let length = if main {
            image.version.as_ref().map(|r| r.len())
        } else {
            external.map(Vec::len)
        };
        let Some(length) = length else {
            return failure(image, 1813, 0);
        };
        // Both VerQueryValue variants must return stable pointers within this buffer.
        let required = length + length / 2;
        if size_only {
            return Ok(required as u64);
        }
        if (c as u32 as usize) < required {
            return failure(image, 122, 0);
        }
        let dest = image.writable(d, required)?;
        if let Some(data) = external {
            image.mem[dest..dest + length].copy_from_slice(data);
        } else if let Some(range) = image.version.clone() {
            image.mem.copy_within(range, dest);
        }
        let block = &mut image.mem[dest..dest + required];
        if length < 2 {
            return failure(image, 1813, 0);
        }
        let size = u16::from_le_bytes([block[0], block[1]]) as usize;
        if !(6..=length).contains(&size) {
            return failure(image, 1813, 0);
        }
        let (record, narrow) = block.split_at_mut(size);
        for (out, unit) in narrow.iter_mut().zip(record.as_chunks::<2>().0) {
            *out = cp1252_encode(u16::from_le_bytes(*unit)).unwrap_or(b'?');
        }
        Ok(1)
    }

    pub(super) fn crt_file(
        &mut self,
        op: &str,
        cpu: &Cpu,
        image: &mut Image,
        trace: bool,
        source: &[u8],
    ) -> Result<u64> {
        let win32 = match op {
            "_mkdir" => "CreateDirectoryA",
            "_wmkdir" => "CreateDirectoryW",
            "_rmdir" => "RemoveDirectoryA",
            "_wrmdir" => "RemoveDirectoryW",
            "_unlink" | "remove" => "DeleteFileA",
            "_wunlink" | "_wremove" => "DeleteFileW",
            "rename" => "MoveFileA",
            "_wrename" => "MoveFileW",
            _ => unreachable!(),
        };
        if self.disk(win32, cpu, image, trace, source)? != 0 {
            return Ok(0);
        }
        let code = match get32(image, image.teb + 0x68)? {
            2 | 3 | 15 | 206 => 2,
            5 | 16 | 32 | 33 => 13,
            80 | 183 => 17,
            112 => 28,
            145 => 41,
            _ => 22,
        };
        convert::errno(image, code)?;
        Ok(u32::MAX.into())
    }

    pub(super) fn disk(
        &mut self,
        op: &str,
        cpu: &Cpu,
        image: &mut Image,
        trace: bool,
        source: &[u8],
    ) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let arg5 = || image.read64(cpu.gpr[4] + 40);
        let wide = op.ends_with('W');
        match op {
            "GetFinalPathNameByHandleA" | "GetFinalPathNameByHandleW" => {
                self.final_file_path(image, a, b, c as u32, d as u32, wide)
            }
            "GetTempFileNameA" | "GetTempFileNameW" => self.temp_file_name(image, cpu, wide),
            "GetDiskFreeSpaceExA" | "GetDiskFreeSpaceExW" => self.disk_space(image, cpu, wide),
            "CreateDirectoryA" | "CreateDirectoryW" => {
                let path = match self.files.checked_path(image, a, wide) {
                    Ok(path) => path,
                    Err(e) => return failure(image, e, 0),
                };
                if trace {
                    eprintln!("guest mkdir {path:?}")
                }
                match self.input(&path) {
                    Ok(_) => return failure(image, 183, 0),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                    Err(e) => return failure(image, io_error(&e), 0),
                }
                if !path
                    .rsplit_once('\\')
                    .is_some_and(|(dir, _)| self.has_directory(dir))
                {
                    return failure(image, 3, 0);
                }
                if self.directories.len() >= 1024 + self.files.imported_folders {
                    return failure(image, 112, 0);
                }
                self.files.keep_folder(&path, true);
                std::sync::Arc::make_mut(&mut self.directories).insert(path);
                Ok(1)
            }
            "RemoveDirectoryA" | "RemoveDirectoryW" => self.remove_directory(image, a, wide),
            "ReplaceFileA" | "ReplaceFileW" => self.replace_file(image, cpu, wide),
            "GetFileTime" | "SetFileTime" => self.files.file_time(image, cpu, op == "SetFileTime"),
            "CopyFileA" | "CopyFileW" | "MoveFileA" | "MoveFileW" | "MoveFileExA"
            | "MoveFileExW" => {
                let copy = op.starts_with("Copy");
                let extended = op.starts_with("MoveFileEx");
                if b == 0 || extended && c as u32 & !0xb != 0 {
                    return failure(image, 87, 0);
                }
                let replace = if copy {
                    c as u32 == 0
                } else {
                    extended && c & 1 != 0
                };
                let from = match self.files.checked_path(image, a, wide) {
                    Ok(path) => path,
                    Err(e) => return failure(image, e, 0),
                };
                let to = match self.files.checked_path(image, b, wide) {
                    Ok(path) => path,
                    Err(e) => return failure(image, e, 0),
                };
                let data = if copy {
                    self.input(&from)
                } else {
                    self.claim(&from)
                };
                let data = match data {
                    Ok(data) => data,
                    Err(e) => return failure(image, io_error(&e), 0),
                };
                if data.directory() || from == to || !copy && !matches!(&data, Data::Temp(_)) {
                    return failure(image, 5, 0);
                }
                if !copy && self.files.in_use(&from) || self.files.in_use(&to) {
                    return failure(image, 32, 0);
                }
                if !to
                    .rsplit_once('\\')
                    .is_some_and(|(dir, _)| self.has_directory(dir))
                {
                    return failure(image, 3, 0);
                }
                let old = match self.claim(&to) {
                    Ok(_) if !replace => return failure(image, if copy { 80 } else { 183 }, 0),
                    Ok(Data::Temp(path)) => {
                        let protected =
                            FILE_ATTRIBUTE_READONLY | if copy { FILE_ATTRIBUTE_HIDDEN } else { 0 };
                        if self.files.attrs(&path, false) & protected != 0 {
                            return failure(image, 5, 0);
                        }
                        self.files.files[&path].len()
                    }
                    Ok(_) => return failure(image, 5, 0),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {
                        if copy && !self.files.room(0) {
                            return failure(image, 4, 0);
                        }
                        0
                    }
                    Err(e) => return failure(image, io_error(&e), 0),
                };
                if !copy {
                    self.files.move_temp(&from, to);
                    return Ok(1);
                }
                let n = data.size(source, &self.files.files);
                if self.files.locks.blocked(data.key(&from), 0, 0, n, false) {
                    return failure(image, 33, 0);
                }
                if n > MAX_TEMP - (self.files.bytes - old) {
                    return failure(image, 112, 0);
                }
                let mut bytes = vec![0; n];
                if let Err(e) = data.read(0, &mut bytes, source, &self.files.files) {
                    return failure(image, io_error(&e), 0);
                }
                self.files.bytes = self.files.bytes - old + n;
                let times = self.files.times(&from, data.modified());
                if times == [0; 3] {
                    self.files.times.remove(&to);
                } else {
                    self.files.times.insert(to.clone(), times);
                }
                let attrs = self.files.attrs(&from, false);
                self.files.set_attrs(&to, attrs);
                let mut bytes = Blob::from(bytes);
                if times[2] != 0 {
                    bytes.modified = times[2];
                }
                self.files.files.insert(to.clone(), bytes);
                self.files.keep(&to, false);
                Ok(1)
            }
            "DeleteFileA" | "DeleteFileW" => {
                let path = match self.files.checked_path(image, a, wide) {
                    Ok(path) => path,
                    Err(e) => return failure(image, e, 0),
                };
                if !matches!(self.claim(&path), Ok(Data::Temp(_))) {
                    return failure(image, if self.has_path(&path) { 5 } else { 2 }, 0);
                }
                if self.files.read_only(&path) {
                    return failure(image, 5, 0);
                }
                if self.files.conflicts(&path, DELETE, 0) {
                    return failure(image, 32, 0);
                }
                self.files.delete_temp(path);
                Ok(1)
            }
            "SetFileAttributesA" | "SetFileAttributesW" => {
                let flags = b as u32;
                if a == 0
                    || flags & !(SETTABLE | FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_NORMAL) != 0
                {
                    return failure(image, 87, 0);
                }
                let path = match self.files.checked_path(image, a, wide) {
                    Ok(path) => path,
                    Err(e) => return failure(image, e, 0),
                };
                if self.files.pending_delete.contains(&path) {
                    return failure(image, 5, 0);
                }
                match self.claim(&path) {
                    Ok(Data::Temp(_) | Data::Directory) => {
                        let old = self.files.read_only(&path);
                        self.files.set_attrs(&path, flags);
                        if self.files.read_only(&path) != old {
                            self.files.keep_again(&path);
                        }
                        Ok(1)
                    }
                    Ok(_) => failure(image, 5, 0),
                    Err(e)
                        if e.kind() == io::ErrorKind::NotFound
                            && path
                                .rsplit_once('\\')
                                .is_some_and(|(dir, _)| !self.has_directory(dir)) =>
                    {
                        failure(image, 3, 0)
                    }
                    Err(e) => failure(image, io_error(&e), 0),
                }
            }
            "CreateFileA"
            | "CreateFileW"
            | "PathFileExistsA"
            | "PathFileExistsW"
            | "GetFileAttributesA"
            | "GetFileAttributesW"
            | "GetFileAttributesExA"
            | "GetFileAttributesExW" => {
                let create = op.starts_with("Create");
                let exists = op.starts_with("PathFileExists");
                let extended = op.starts_with("GetFileAttributesEx");
                let bad = if create {
                    u64::MAX
                } else if extended || exists {
                    0
                } else {
                    u32::MAX as u64
                };
                if a == 0 {
                    return failure(image, 87, bad);
                }
                let name = string(image, a, wide)?;
                if create
                    && name
                        .get(..8)
                        .is_some_and(|s| s.eq_ignore_ascii_case(r"\\?\HID#"))
                {
                    return self.open_hid(&name, cpu, image);
                }
                if exists && (name.is_empty() || paths::units(&name, wide) >= 260) {
                    return failure(image, 123, 0);
                }
                let Ok(path) = self.files.path(&name) else {
                    return failure(image, 123, bad);
                };
                if trace {
                    eprintln!("file {op} {path:?}")
                }
                if extended && b as u32 != 0 {
                    return failure(image, 87, bad);
                }
                if create {
                    if name.is_empty() || path.contains(['*', '?', '"', '<', '>', '|']) {
                        return failure(image, 123, bad);
                    }
                    let disposition = arg5()? as u32;
                    let flags = image.read64(cpu.gpr[4] + 48)? as u32;
                    if disposition != handles::OPEN_EXISTING {
                        self.files.note(&name);
                    }
                    let inherit = match process::inherit_flag(image, d) {
                        Ok(value) => value,
                        Err(code) => return failure(image, code, bad),
                    };
                    let id = self.open_file(image, path, b as u32, c as u32, disposition, flags)?;
                    if inherit && id != bad {
                        self.files.handles.get_mut(&id).unwrap().handle_flags = 1;
                    }
                    return Ok(id);
                }
                let data = match self.look(&path) {
                    Ok(data) => data,
                    Err(err) => return failure(image, io_error(&err), bad),
                };
                if exists {
                    return Ok(1);
                }
                let attrs = self.files.attrs(&path, data.directory());
                if !extended {
                    return Ok(attrs as u64);
                }
                let p = image.writable(c, 36)?;
                let times = self.files.times(&path, data.modified());
                let size = data.size(source, &self.files.files) as u64;
                image.mem[p..p + 36].copy_from_slice(&attribute_data(attrs, times, size));
                Ok(1)
            }
            "ReadFile" | "WriteFile" => {
                self.transfer_file(op == "WriteFile", cpu, image, trace, source, None)
            }
            "DeviceIoControl" => self.device_io_control(cpu, image),
            "FlushFileBuffers" | "SetEndOfFile" => {
                self.files.finish_file(image, a, op == "SetEndOfFile")
            }
            "LockFile" | "UnlockFile" | "LockFileEx" | "UnlockFileEx" => {
                self.lock_file(op, cpu, image)
            }
            "CancelIo" | "CancelIoEx" => self.cancel_file(image, a, b, op == "CancelIo"),
            "GetOverlappedResult" | "GetOverlappedResultEx" => {
                if !self.files.handles.contains_key(&a) {
                    return failure(image, 6, 0);
                }
                let layout = completion::layout();
                image.offset(b, layout.size)?;
                let status = image.read_word(b)?;
                if status == STATUS_PENDING {
                    let ex = op.ends_with("Ex");
                    if d as u32 == 0 {
                        return failure(image, if ex { 258 } else { 996 }, 0);
                    }
                    return self.pending_file(image, a, b, c, if ex { d as u32 } else { u32::MAX });
                }
                put32(image, c, image.read_word(b + layout.count)? as u32)?;
                handles::complete(image, status)
            }
            "SetFilePointer" | "SetFilePointerEx" => {
                let ex = op.ends_with("Ex");
                let bad = if ex { 0 } else { u32::MAX as u64 };
                let Some(h) = self.files.handles.get(&a) else {
                    return failure(image, 6, bad);
                };
                let delta = if ex {
                    b as i64
                } else if c == 0 {
                    b as i32 as i64
                } else {
                    (get32(image, c)? as i64) << 32 | (b as u32 as i64)
                };
                let result = seek_position(
                    h.pos.get(),
                    h.data.size(source, &self.files.files),
                    delta,
                    d as u32,
                    ex || c != 0,
                );
                h.set_position(image, result, ex, c)
            }
            "GetFileInformationByHandle" => self.files.information(image, a, b, source),
            "GetFileSizeEx" | "GetFileSize" | "GetFileType" | "GetFileInformationByHandleEx" => {
                let Some(h) = self.files.handles.get(&a) else {
                    return failure(
                        image,
                        6,
                        if op == "GetFileSize" {
                            u32::MAX as u64
                        } else {
                            0
                        },
                    );
                };
                let len = h.data.size(source, &self.files.files);
                match op {
                    "GetFileType" => Ok(if matches!(h.data, Data::Stdio(_)) {
                        2
                    } else {
                        1
                    }),
                    "GetFileInformationByHandleEx" => {
                        let class = b as u32;
                        let n = match class {
                            0 => 40,
                            1 => 24,
                            9 => 8,
                            _ => return failure(image, 87, 0),
                        };
                        if c == 0 || (d as u32) < n {
                            return failure(image, if c == 0 { 87 } else { 122 }, 0);
                        }
                        let q = image.writable(c, n as usize)?;
                        let data = &mut image.mem[q..q + n as usize];
                        data.fill(0);
                        match class {
                            0 => {
                                let times = self.files.times(&h.path, h.data.modified());
                                write_times(&mut data[..24], times);
                                data[24..32].copy_from_slice(&times[2].to_le_bytes());
                                data[32..36].copy_from_slice(
                                    &self.files.attrs(&h.path, h.data.directory()).to_le_bytes(),
                                );
                            }
                            1 => {
                                data[..8].copy_from_slice(
                                    &(len as u64).next_multiple_of(4096).to_le_bytes(),
                                );
                                data[8..16].copy_from_slice(&(len as u64).to_le_bytes());
                                data[16] = 1;
                                data[21] = u8::from(h.data.directory());
                            }
                            _ => data[..4].copy_from_slice(
                                &self.files.attrs(&h.path, h.data.directory()).to_le_bytes(),
                            ),
                        }
                        Ok(1)
                    }
                    _ => file_size(image, len, op.ends_with("Ex"), b),
                }
            }
            "CloseHandle" if self.files.ports.contains_key(&a) => {
                self.files.close_port(a, image, &mut self.sync);
                Ok(1)
            }
            "GetHandleInformation" | "SetHandleInformation" => {
                let Some(h) = self.files.handles.get_mut(&a) else {
                    return failure(image, 6, 0);
                };
                if op == "GetHandleInformation" {
                    if image.put32(b, h.handle_flags).is_err() {
                        return failure(image, 998, 0);
                    }
                } else {
                    let mask = b as u32 & 3;
                    h.handle_flags = (h.handle_flags & !mask) | (c as u32 & mask);
                }
                Ok(1)
            }
            "CloseHandle"
                if self
                    .files
                    .handles
                    .get(&a)
                    .is_some_and(|h| h.handle_flags & 2 != 0) =>
            {
                failure(image, 5, 0)
            }
            "CloseHandle" => self.close_disk_handle(image, a),
            _ => Err(format!("unsupported file operation {op}")),
        }
    }
}

#[test]
fn guest_writes_respect_offsets_and_text_mode() {
    let mut f = Files::default();
    let path = "test.log".to_owned();
    f.files.insert(path.clone(), vec![].into());
    f.streams.insert(
        10,
        Stream {
            fd: 3,
            handle: 0x1000,
            file: Rc::new(OpenFile {
                data: Data::Temp(path.clone()),
                path: path.clone(),
                access: 3,
                deny: 0,
                pos: Cell::new(0),
                append: false,
                delete_on_close: false,
            }),
            eof: false,
            writing: false,
            text_end: None,
            pushback: Vec::new(),
            access: 3,
            append: false,
            failed: false,
            cache: Default::default(),
            binary: false,
        },
    );
    f.write(10, b"line\n", false, false).unwrap();
    assert_eq!(f.files[&path], b"line\r\n");
    let target = f.streams.get_mut(&10).unwrap();
    target.file.pos.set(1);
    target.binary = true;
    f.write(10, b"\n", false, false).unwrap();
    assert_eq!(f.files[&path], b"l\nne\r\n");
    assert_eq!(f.bytes, 6);
    f.streams.get_mut(&10).unwrap().file.pos.set(MAX_TEMP);
    assert!(f.write(10, b"x", false, false).is_err());
    assert_eq!(f.bytes, 6);
}

#[cfg(test)]
mod tests {
    mod attributes;
    mod concurrent;
    mod crt;
    mod iocp;
    mod large;
    mod position;
    mod saves;
    mod streams;
    mod temporary;
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const EXE: &str = "Ship/Title.EXE";
    const READ: u64 = 0x80000000;
    const WRITE: u64 = 0x40000000;

    struct Guest {
        dir: PathBuf,
        sys: System,
        image: Image,
    }

    impl Drop for Guest {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.dir).unwrap()
        }
    }

    impl Guest {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::current_dir()
                .unwrap()
                .join(format!(".black-fixture-{}-{id}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            let root = dir.join("Game");
            fs::create_dir_all(root.join("Ship")).unwrap();
            fs::create_dir(root.join("Content")).unwrap();
            fs::write(root.join(EXE), b"fixture").unwrap();
            fs::write(root.join("Content/Data.bin"), b"0123456789").unwrap();
            let mut image = crate::tests::vm(&[0xc3]).image;
            image.permissions[0] = 4;
            let mut sys = System::new(&image);
            sys.files.mount = Some(Mount::new(&root, EXE).unwrap());
            Self { dir, sys, image }
        }

        fn text(&mut self, offset: usize, text: &str, wide: bool) -> u64 {
            let buf: Vec<_> = if wide {
                text.encode_utf16()
                    .chain([0])
                    .flat_map(u16::to_le_bytes)
                    .collect()
            } else {
                text.bytes().chain([0]).collect()
            };
            self.image.mem[offset..offset + buf.len()].copy_from_slice(&buf);
            self.image.base + offset as u64
        }

        fn call(&mut self, name: &str, args: &[u64]) -> u64 {
            let mut cpu = Cpu::default();
            cpu.gpr[4] = self.image.stack;
            for (i, &arg) in args.iter().enumerate() {
                if i < 4 {
                    cpu.gpr[[1, 2, 8, 9][i]] = arg
                } else {
                    self.image
                        .put64(self.image.stack + (i as u64 + 1) * 8, arg)
                        .unwrap()
                }
            }
            let dll = if name.starts_with("Nt") {
                "ntdll.dll"
            } else if name.starts_with("Path") {
                "shlwapi.dll"
            } else if name.starts_with("__stdio_common_") {
                "api-ms-win-crt-stdio-l1-1-0.dll"
            } else if name.starts_with("GetFileTitle") {
                "comdlg32.dll"
            } else if name == "CommandLineToArgvW" {
                "shell32.dll"
            } else if name.starts_with("GetFileVersionInfo") {
                "version.dll"
            } else if name == "DeviceIoControl" {
                "api-ms-win-core-io-l1-1-0.dll"
            } else if name.starts_with("Reg") {
                "advapi32.dll"
            } else if name.as_bytes()[0].is_ascii_uppercase() {
                "kernel32.dll"
            } else {
                "msvcrt.dll"
            };
            self.sys
                .call(
                    &format!("{dll}!{name}"),
                    &mut cpu,
                    &mut self.image,
                    false,
                    b"MZ",
                )
                .unwrap();
            cpu.gpr[0]
        }
    }

    #[test]
    fn final_paths_use_guest_volumes_and_count_the_nul_only_for_short_buffers() {
        let mut g = Guest::new();
        let path = g.text(0, r".\é.tmp", true);
        let h = g.call("CreateFileW", &[path, READ | WRITE, 7, 0, 2, 0]);
        assert_ne!(h, u64::MAX);
        let out = g.image.stack - 1024;
        for wide in [true, false] {
            let op = if wide {
                "GetFinalPathNameByHandleW"
            } else {
                "GetFinalPathNameByHandleA"
            };
            for (flags, root) in [
                (0, r"\\?\C:\"),
                (1, paths::VOLUME),
                (2, r"\Device\HarddiskVolume1\"),
                (4, r"\"),
                (8, r"\\?\C:\"),
            ] {
                let expected = format!(r"{root}ship\é.tmp");
                let n = paths::units(&expected, wide) as u64;
                assert_eq!(g.call(op, &[h, 0, 0, flags]), n + 1);
                g.image.put32(out, u32::MAX).unwrap();
                assert_eq!(g.call(op, &[h, out, n, flags]), n + 1);
                assert_eq!(g.image.read32(out), Ok(u32::MAX));
                assert_eq!(g.call(op, &[h, out, n + 1, flags]), n);
                assert_eq!(string(&g.image, out, wide).unwrap(), expected);
            }
            assert_eq!(g.call(op, &[h, out, 256, 3]), 0);
            assert_eq!(g.call("GetLastError", &[]), 87);
        }
        assert_eq!(g.call("CloseHandle", &[h]), 1);
        assert_eq!(g.call("GetFinalPathNameByHandleW", &[h, out, 256, 0]), 0);
        assert_eq!(g.call("GetLastError", &[]), 6);
    }

    #[test]
    fn file_handle_flags_follow_the_handle_and_protect_it_until_cleared() {
        let mut g = Guest::new();
        let path = g.text(0, "flags.tmp", false);
        let sa = g.image.stack - 256;
        let out = sa - 32;
        g.image.put64(sa, 24).unwrap();
        g.image.put64(sa + 8, 0).unwrap();
        g.image.put64(sa + 16, 1).unwrap();
        let h = g.call("CreateFileA", &[path, READ | WRITE, 7, sa, 2, 0]);
        assert_ne!(h, u64::MAX);
        assert_eq!(g.call("GetHandleInformation", &[h, out]), 1);
        assert_eq!(get32(&g.image, out), Ok(1));
        assert_eq!(g.call("SetHandleInformation", &[h, 2, 2]), 1);
        assert_eq!(g.call("CloseHandle", &[h]), 0);
        assert_eq!(g.call("GetLastError", &[]), 5);
        assert_eq!(g.call("SetHandleInformation", &[h, 1, 0]), 1);
        assert_eq!(g.call("GetHandleInformation", &[h, out]), 1);
        assert_eq!(get32(&g.image, out), Ok(2));
        assert_eq!(g.call("SetHandleInformation", &[h, 2, 0]), 1);
        assert_eq!(g.call("CloseHandle", &[h]), 1);
        assert_eq!(g.call("SetHandleInformation", &[h, 1, 0]), 0);
        assert_eq!(g.call("GetLastError", &[]), 6);
        for (mode, flags) in [("rb", 1), ("rbN", 0)] {
            let text = g.text(128, mode, false);
            let stream = g.call("fopen", &[path, text]);
            assert_ne!(stream, 0);
            let fd = g.call("_fileno", &[stream]);
            let handle = g.call("_get_osfhandle", &[fd]);
            assert_eq!(g.call("GetHandleInformation", &[handle, out]), 1);
            assert_eq!(get32(&g.image, out), Ok(flags));
            assert_eq!(g.call("SetHandleInformation", &[handle, 1, 0]), 1);
            assert_eq!(g.call("fclose", &[stream]), 0);
        }
    }

    #[test]
    fn virtual_directory_attributes_are_visible_on_paths_handles_and_searches() {
        let mut g = Guest::new();
        let name = g.text(0, r"C:\Users\Player\Cache", true);
        let alias = g.text(64, "c:/users/player/CACHE", false);
        let child = g.text(128, r"C:\Users\Player\cache\item", true);
        let out = g.image.stack - 2048;
        assert_eq!(g.call("CreateDirectoryW", &[name, 0]), 1);
        let h = g.call(
            "CreateFileA",
            &[alias, READ, 7, 0, 3, FILE_FLAG_BACKUP_SEMANTICS as u64],
        );
        assert_ne!(h, u64::MAX);
        assert_eq!(g.call("SetFileAttributesW", &[name, 0x13]), 1);
        assert_eq!(g.call("GetFileAttributesA", &[alias]), 0x13);
        assert_eq!(g.call("GetFileAttributesExW", &[name, 0, out]), 1);
        assert_eq!(get32(&g.image, out), Ok(0x13));
        let search = g.call("FindFirstFileA", &[alias, out]);
        assert_ne!(search, u64::MAX);
        assert_eq!(get32(&g.image, out), Ok(0x13));
        assert_eq!(g.call("FindClose", &[search]), 1);
        assert_eq!(g.call("GetFileInformationByHandle", &[h, out]), 1);
        assert_eq!(get32(&g.image, out), Ok(0x13));
        for (class, offset) in [(0, 32), (9, 0)] {
            assert_eq!(
                g.call("GetFileInformationByHandleEx", &[h, class, out, 40]),
                1
            );
            assert_eq!(get32(&g.image, out + offset), Ok(0x13));
        }
        let writer = g.call("CreateFileW", &[child, WRITE, 3, 0, 1, 0]);
        assert_ne!(writer, u64::MAX);
        assert_eq!(g.call("CloseHandle", &[writer]), 1);
        assert_eq!(g.call("GetFileAttributesW", &[child]), 0x80);
        assert_eq!(g.call("SetFileAttributesA", &[alias, 0x80]), 1);
        assert_eq!(g.call("GetFileAttributesW", &[name]), 0x10);
        assert_eq!(g.call("CloseHandle", &[h]), 1);
        assert!(g.sys.files.attributes.is_empty());
    }

    #[test]
    fn read_only_files_reject_new_writers_deletion_and_replacement() {
        let mut g = Guest::new();
        let file = g.text(0, "save.bin", false);
        let alias = g.text(64, r".\SAVE.bin", true);
        let copy = g.text(128, "other.bin", false);
        let moved = g.text(160, "moved.bin", false);
        let mode = g.text(192, "wb", false);
        let out = g.image.stack - 2048;
        let h = g.call("CreateFileA", &[file, READ | WRITE, 7, 0, 1, 0]);
        assert_ne!(h, u64::MAX);
        assert_eq!(g.call("SetFileAttributesW", &[alias, 1]), 1);
        assert_eq!(g.call("WriteFile", &[h, file, 4, out, 0]), 1);
        assert_eq!(g.call("CloseHandle", &[h]), 1);
        for (access, creation, flags) in [
            (WRITE, 2, 0),
            (WRITE, 3, 0),
            (4, 4, 0),
            (WRITE, 5, 0),
            (READ, 3, FILE_FLAG_DELETE_ON_CLOSE as u64),
        ] {
            assert_eq!(
                g.call("CreateFileA", &[file, access, 7, 0, creation, flags]),
                u64::MAX
            );
            assert_eq!(g.call("GetLastError", &[]), 5);
        }
        assert_eq!(g.call("_waccess_s", &[alias, 2]), 13);
        assert_eq!(g.call("_access", &[file, 4]), 0);
        assert_eq!(g.call("_stat64", &[file, out]), 0);
        assert_eq!(get32(&g.image, out + 4).unwrap() >> 16 & 0o222, 0);
        assert_eq!(g.call("_open", &[file, 0x201]), u32::MAX as u64);
        assert_eq!(g.call("fopen", &[file, mode]), 0);
        let errno = g.call("_errno", &[]);
        assert_eq!(get32(&g.image, errno), Ok(13));
        let h = g.call("CreateFileW", &[alias, READ, 7, 0, 3, 0]);
        assert_ne!(h, u64::MAX);
        assert_eq!(g.call("GetFileSize", &[h, 0]), 4);
        assert_eq!(g.call("CloseHandle", &[h]), 1);
        assert_eq!(g.call("CopyFileA", &[file, copy, 0]), 1);
        assert_eq!(g.call("GetFileAttributesA", &[copy]), 1);
        assert_eq!(g.call("MoveFileA", &[copy, moved]), 1);
        assert_eq!(g.call("GetFileAttributesA", &[moved]), 1);
        assert_eq!(g.call("SetFileAttributesA", &[moved, 0x80]), 1);
        for op in ["CopyFileA", "MoveFileExA"] {
            assert_eq!(
                g.call(op, &[moved, file, u64::from(op == "MoveFileExA")]),
                0
            );
            assert_eq!(g.call("GetLastError", &[]), 5);
        }
        assert_eq!(g.call("DeleteFileA", &[file]), 0);
        assert_eq!(g.call("GetLastError", &[]), 5);
        assert_eq!(g.call("SetFileAttributesA", &[file, 0x80]), 1);
        assert_eq!(g.call("GetFileAttributesW", &[alias]), 0x80);
        assert_eq!(g.call("DeleteFileW", &[alias]), 1);
        let h = g.call("CreateFileA", &[file, WRITE, 7, 0, 1, 0x102]);
        assert_eq!(g.call("GetFileAttributesA", &[file]), 0x102);
        assert_eq!(g.call("DeleteFileA", &[file]), 1);
        assert_eq!(g.call("SetFileAttributesA", &[file, 0x80]), 0);
        assert_eq!(g.call("GetLastError", &[]), 5);
        assert_eq!(g.call("CloseHandle", &[h]), 1);
        assert!(g.sys.files.attributes.is_empty());
    }

    #[test]
    fn setting_attributes_rejects_mounted_and_invalid_paths_without_mutation() {
        let mut g = Guest::new();
        let file = g.dir.join("Game/Content/Data.bin");
        let permissions = fs::metadata(&file).unwrap().permissions();
        for (path, err) in [
            (r"..\Content\Data.bin", 5),
            (r"..\Content", 5),
            ("Title.EXE", 5),
            ("absent", 2),
            (r"absent\child", 3),
            ("", 123),
            ("*", 123),
            (r"Z:\abc", 123),
        ] {
            let name = g.text(0, path, true);
            assert_eq!(g.call("SetFileAttributesW", &[name, 1]), 0);
            assert_eq!(g.call("GetLastError", &[]), err, "{path}");
        }
        let dir = g.text(0, r"C:\Users", false);
        for (p, flags, err) in [
            (dir, 0x400, 87),
            (dir, 0xffff_ffff, 87),
            (0, 0, 87),
            (u64::MAX, 1, 998),
        ] {
            assert_eq!(g.call("SetFileAttributesA", &[p, flags]), 0);
            assert_eq!(g.call("GetLastError", &[]), err);
        }
        let data = g.image.stack - 8192;
        let off = g.image.offset(data, 4096).unwrap();
        g.image.mem[off..off + 4096].fill(b'a');
        assert_eq!(g.call("SetFileAttributesA", &[data, 1]), 0);
        assert_eq!(g.call("GetLastError", &[]), 998);
        assert!(g.sys.files.attributes.is_empty());
        assert_eq!(fs::metadata(file).unwrap().permissions(), permissions);
    }

    #[test]
    fn temporary_copies_preserve_original_and_release_storage() {
        let mut g = Guest::new();
        let original = g.text(0, r"..\Content\Data.bin", true);
        let copy = g.text(80, "copy.bin", true);
        let moved = g.text(160, "moved.bin", true);
        assert_eq!(g.call("CopyFileW", &[original, copy, 1]), 1);
        assert_eq!(g.call("CopyFileW", &[original, copy, 1]), 0);
        assert_eq!(g.call("GetLastError", &[]), 80);
        assert_eq!(g.call("CopyFileW", &[original, copy, 0]), 1);
        assert_eq!(g.call("MoveFileExW", &[copy, moved, 1]), 1);
        assert_eq!(g.call("DeleteFileW", &[original]), 0);
        assert_eq!(g.call("CopyFileW", &[moved, original, 0]), 0);
        assert_eq!(g.sys.files.bytes, 10);
        assert_eq!(g.call("DeleteFileW", &[moved]), 1);
        assert_eq!(g.sys.files.bytes, 0);
        assert_eq!(
            fs::read(g.dir.join("Game/Content/Data.bin")).unwrap(),
            b"0123456789"
        );
    }

    fn lock_handles(g: &mut Guest, overlapped: bool) -> (u64, u64) {
        let p = g.text(0, "Shared.bin", false);
        let q = g.text(64, r"C:\Ship\shared.BIN", true);
        let a = g.call("CreateFileA", &[p, READ | WRITE, 3, 0, 1, 0]);
        let b = g.call(
            "CreateFileW",
            &[
                q,
                READ | WRITE,
                3,
                0,
                3,
                if overlapped {
                    FILE_FLAG_OVERLAPPED as u64
                } else {
                    0
                },
            ],
        );
        assert_ne!(a, u64::MAX);
        assert_ne!(b, u64::MAX);
        let src = g.text(160, "0123456789", false);
        let n = g.image.base + 352;
        assert_eq!(g.call("WriteFile", &[a, src, 10, n, 0]), 1);
        assert_eq!(g.call("SetFilePointer", &[a, 0, 0, 0]), 0);
        g.image.mem[256..320].fill(0);
        (a, b)
    }

    const CREATE_PORT: &str = "CreateIoCompletionPort";
    const POST: &str = "PostQueuedCompletionStatus";
    const GET: &str = "GetQueuedCompletionStatus";
    const GET_EX: &str = "GetQueuedCompletionStatusEx";
    const KEY: u64 = 0x1234_5678_9abc_def0;

    #[test]
    fn device_io_control_rejects_bypass_without_disturbing_file_io() {
        let mut g = Guest::new();
        let path = g.text(0, "../content/data.bin", true);
        let file = g.call("CreateFileW", &[path, READ, 1, 0, 3, 0x60000080]);
        assert_ne!(file, u64::MAX);
        let input = g.image.base + 256;
        let count = input + 24;
        let out = input + 32;
        let ov = out + 352;
        g.image.mem[256..672].fill(0);
        g.image.mem[288..640].fill(0xaa);
        put32(&mut g.image, input, 1).unwrap();
        put32(&mut g.image, count, u32::MAX).unwrap();
        let enable = [file, 0x90448, input, 24, out, 352, count, 0];
        assert_eq!(g.call("DeviceIoControl", &enable), 0);
        assert_eq!(g.call("GetLastError", &[]), 1);
        assert_eq!(get32(&g.image, count), Ok(0));
        assert_eq!(&g.image.mem[288..640], &[0xaa; 352]);
        put32(&mut g.image, input, 0).unwrap();
        put32(&mut g.image, input + 16, 0x4000).unwrap();
        let mark = [file, 0x900fc, input, 24, 0, 0, 0, 0];
        assert_eq!(g.call("DeviceIoControl", &mark), 0);
        assert_eq!(g.call("GetLastError", &[]), 87);
        let port = g.call(CREATE_PORT, &[file, 0, KEY, 1]);
        assert_ne!(port, 0);
        g.image.put64(ov + 16, 3).unwrap();
        assert_eq!(g.call("ReadFile", &[file, out, 4, 0, ov]), 0);
        assert_eq!(g.call("GetLastError", &[]), 997);
        assert_eq!(g.image.read64(ov), Ok(0x103));
        assert_eq!(g.call(GET, &[port, count, input, input + 8, 0]), 1);
        assert_eq!(g.image.read64(ov), Ok(0));
        assert_eq!(&g.image.mem[288..292], b"3456");
        assert_eq!(get32(&g.image, count), Ok(4));
        assert_eq!(g.image.read64(input), Ok(KEY));
        assert_eq!(g.image.read64(input + 8), Ok(ov));
    }

    #[test]
    fn device_io_control_checks_buffer_sizes_handles_and_completion() {
        let mut g = Guest::new();
        let (sync, file) = lock_handles(&mut g, true);
        let ov = g.image.base + 256;
        let out = ov + 64;
        let count = out + 8;
        let op = "DeviceIoControl";
        let query = [sync, 0x9003c, 0, 0, out, 8, count, 0];
        for (i, arg, error) in [
            (0, u64::MAX, 6),
            (1, 0x900a8, 4390),
            (1, 0xffff_ffff, 1),
            (4, u64::MAX, 998),
            (5, 1, 122),
            (6, 0, 87),
            (6, u64::MAX, 998),
            (0, file, 87),
        ] {
            g.image.put64(out, u64::MAX).unwrap();
            let mut args = query;
            args[i] = arg;
            assert_eq!(g.call(op, &args), 0);
            assert_eq!(g.call("GetLastError", &[]), error);
            assert_eq!(g.image.read64(out), Ok(u64::MAX));
        }
        assert_eq!(g.call(op, &query), 1);
        assert_eq!(g.image.read64(out), Ok(u64::MAX << 16));
        assert_eq!(get32(&g.image, count), Ok(2));
        assert_eq!(g.call("SetFilePointer", &[sync, 0, 0, 1]), 0);

        let port = g.call(CREATE_PORT, &[file, 0, KEY, 1]);
        let event = g.call("CreateEventW", &[0, 0, 0, 0]);
        let asynchronous = [file, 0x9003c, 0, 0, out, 2, 0, ov];
        let get = [port, count, count + 8, count + 16, 0];
        for low in [0, 1] {
            g.image.put64(ov + 24, event | low).unwrap();
            assert_eq!(g.call(op, &asynchronous), 1);
            assert_eq!(g.call("WaitForSingleObject", &[event, 0]), 0);
            assert_eq!(g.call("GetOverlappedResult", &[file, ov, count, 0]), 1);
            assert_eq!(get32(&g.image, count), Ok(2));
            assert_eq!(g.call(GET, &get), 1 - low);
            if low == 0 {
                assert_eq!(get32(&g.image, count), Ok(2));
                assert_eq!(g.image.read64(count + 8), Ok(KEY));
                assert_eq!(g.image.read64(count + 16), Ok(ov));
            }
        }
    }

    #[test]
    fn completion_ports_preserve_fifo_bytes_keys_and_opaque_overlapped_values() {
        let mut g = Guest::new();
        let p = g.call(CREATE_PORT, &[u64::MAX, 0, 0, 0]);
        assert_ne!(p, 0);
        let out = g.image.base + 256;
        let n = out + 64;
        for i in 0..3 {
            assert_eq!(g.call(POST, &[p, 7 + i, KEY + i, i]), 1);
        }
        assert_eq!(g.call(GET_EX, &[p, out, 0, n, 0, 0]), 0);
        assert_eq!(g.call("GetLastError", &[]), 87);
        assert_eq!(g.call(GET_EX, &[p, out, 2, n, 0, 0]), 1);
        assert_eq!(get32(&g.image, n), Ok(2));
        for i in 0..2 {
            let entry = out + 32 * i;
            assert_eq!(g.image.read64(entry), Ok(KEY + i));
            assert_eq!(g.image.read64(entry + 8), Ok(i));
            assert_eq!(g.image.read64(entry + 16), Ok(0));
            assert_eq!(get32(&g.image, entry + 24), Ok(7 + i as u32));
        }
        assert_eq!(g.call(GET, &[p, n, 0, out + 8, 0]), 0);
        assert_eq!(g.call(GET, &[p, n, out, out + 8, 0]), 1);
        assert_eq!(get32(&g.image, n), Ok(9));
        assert_eq!(g.image.read64(out), Ok(KEY + 2));
        assert_eq!(g.image.read64(out + 8), Ok(2));
        assert_eq!(g.call(GET, &[p, n, out, out + 8, 0]), 0);
        assert_eq!(g.call("GetLastError", &[]), 258);
        assert_eq!(g.image.read64(out + 8), Ok(0));
        assert_eq!(g.call("CloseHandle", &[p]), 1);
        assert_eq!(g.call(POST, &[p, 1, 2, 3]), 0);
        assert_eq!(g.call("GetLastError", &[]), 6);
    }

    #[test]
    fn completion_waits_resume_on_packet_timeout_and_close_in_original_teb() {
        let mut g = Guest::new();
        let p = g.call(CREATE_PORT, &[u64::MAX, 0, 0, 1]);
        let out = g.image.base + 256;
        let n = out + 64;
        let get = [p, n, out, out + 8, u32::MAX as u64];
        assert_eq!(g.call(GET, &get), 0);
        let wait = g.sys.sync.pending.take().unwrap();
        assert_eq!(g.sys.poll_wait(&mut g.image, 1, &wait), Ok(None));
        assert_eq!(g.call(POST, &[p, 42, KEY, 123]), 1);
        assert!(std::mem::take(&mut g.sys.sync.wake));
        assert_eq!(g.sys.poll_wait(&mut g.image, 1, &wait), Ok(Some(1)));
        assert_eq!(g.image.read64(out), Ok(KEY));
        assert_eq!(g.image.read64(out + 8), Ok(123));
        drop(wait);
        assert_eq!(g.call(GET_EX, &[p, out, 2, n, 999, 0]), 0);
        let mut wait = g.sys.sync.pending.take().unwrap();
        wait.until = Some(Instant::now());
        assert_eq!(g.sys.poll_wait(&mut g.image, 1, &wait), Ok(Some(0)));
        assert_eq!(get32(&g.image, n), Ok(0));
        assert_eq!(g.call("GetLastError", &[]), 258);
        drop(wait);
        assert_eq!(g.call(GET, &get), 0);
        let wait = g.sys.sync.pending.take().unwrap();
        assert_eq!(g.call("CloseHandle", &[p]), 1);
        assert!(g.sys.sync.wake);
        let next = g.call(CREATE_PORT, &[u64::MAX, 0, 0, 1]);
        assert_eq!(g.call(POST, &[next, 2, 1, 3]), 1);
        let teb = g.image.teb;
        g.image.teb = g.image.stack - 512;
        assert_eq!(g.sys.poll_wait(&mut g.image, 1, &wait), Ok(Some(0)));
        assert_eq!(get32(&g.image, teb + 0x68), Ok(735));
        assert_eq!(g.image.read64(out + 8), Ok(0));
        g.image.teb = teb;
        assert_eq!(g.call(GET, &get), 1);
    }

    #[test]
    fn completion_files_route_successes_and_respect_event_suppression() {
        let mut g = Guest::new();
        let (sync, file) = lock_handles(&mut g, true);
        let p = g.call(CREATE_PORT, &[u64::MAX, 0, 0, 1]);
        assert_eq!(g.call(CREATE_PORT, &[sync, p, KEY, 0]), 0);
        assert_eq!(g.call(CREATE_PORT, &[file, p, KEY, 0]), p);
        assert_eq!(g.call(CREATE_PORT, &[file, p, KEY + 1, 0]), 0);
        let ov = g.image.base + 256;
        let buf = ov + 64;
        let out = ov + 96;
        let get = [p, out, out + 8, out + 16, 0];
        let evt = g.call("CreateEventW", &[0, 0, 0, 0]);
        g.image.put64(ov + 24, evt | 1).unwrap();
        assert_eq!(g.call("ReadFile", &[file, buf, 5, 0, ov]), 1);
        assert_eq!(g.call("WaitForSingleObject", &[evt, 0]), 0);
        assert_eq!(g.call(GET, &get), 0);
        g.image.put64(ov + 24, evt).unwrap();
        assert_eq!(g.call("WriteFile", &[file, buf, 3, 0, ov]), 1);
        assert_eq!(g.call("ReadFile", &[file, buf, 2, 0, ov + 32]), 1);
        assert_eq!(g.call("SetFileCompletionNotificationModes", &[file, 1]), 1);
        assert_eq!(g.call("ReadFile", &[file, buf, 4, 0, ov]), 1);
        assert_eq!(g.call("CloseHandle", &[file]), 1);
        for (bytes, ptr) in [(3, ov), (2, ov + 32)] {
            assert_eq!(g.call(GET, &get), 1);
            assert_eq!(get32(&g.image, out), Ok(bytes));
            assert_eq!(g.image.read64(out + 8), Ok(KEY));
            assert_eq!(g.image.read64(out + 16), Ok(ptr));
        }
        assert_eq!(g.call(GET, &get), 0);
        assert_eq!(g.call("CloseHandle", &[p]), 1);
    }

    fn mounted_port(g: &mut Guest) -> (u64, u64, u64) {
        let name = g.text(0, r"..\Content\Data.bin", false);
        let file = g.call(
            "CreateFileA",
            &[name, READ, 1, 0, 3, FILE_FLAG_OVERLAPPED as u64],
        );
        let port = g.call(CREATE_PORT, &[file, 0, KEY, 1]);
        assert_ne!(port, 0);
        g.image.mem[256..512].fill(0);
        (file, port, g.image.base + 256)
    }

    #[test]
    fn completion_mounted_read_has_one_notification_and_publishes_status_at_dequeue() {
        let mut g = Guest::new();
        let (file, port, ov) = mounted_port(&mut g);
        let buf = ov + 64;
        let n = ov + 96;
        let get = [port, n, n + 8, n + 16, 0];
        g.image.put64(ov + 16, 3).unwrap();
        put32(&mut g.image, n, 42).unwrap();
        let result = g.call("ReadFile", &[file, buf, 4, n, ov]);
        if result != 0 {
            let count = get32(&g.image, n).unwrap();
            assert_eq!(g.call(POST, &[port, count as u64, KEY, ov]), 1);
        } else {
            assert_eq!(g.call("GetLastError", &[]), 997);
            assert_eq!(get32(&g.image, n), Ok(0));
            assert_eq!(g.image.read64(ov), Ok(0x103));
            assert_eq!(g.call("GetOverlappedResult", &[file, ov, n, 0]), 0);
            assert_eq!(g.call("GetLastError", &[]), 996);
        }
        assert_eq!(g.call(GET, &get), 1);
        assert_eq!(get32(&g.image, n), Ok(4));
        assert_eq!(g.image.read64(n + 8), Ok(KEY));
        assert_eq!(g.image.read64(n + 16), Ok(ov));
        assert_eq!(g.image.read64(ov), Ok(0));
        assert_eq!(g.image.read64(ov + 8), Ok(4));
        assert_eq!(g.image.read64(ov + 16), Ok(3));
        assert_eq!(&g.image.mem[320..324], b"3456");
        assert_eq!(g.call("GetOverlappedResult", &[file, ov, n, 0]), 1);
        assert_eq!(g.call(GET, &get), 0);
        assert_eq!(g.call("GetLastError", &[]), 258);
    }

    #[test]
    fn completion_pending_batch_handles_partial_reads_and_opaque_posts() {
        let mut g = Guest::new();
        let (file, port, ov) = mounted_port(&mut g);
        let buf = ov + 64;
        let n = ov + 96;
        let out = ov + 112;
        let batch = [port, out, 2, n, 10000, 0];
        assert_eq!(g.call(GET_EX, &batch), 0);
        let wait = g.sys.sync.pending.take().unwrap();
        g.image.put64(ov + 16, 8).unwrap();
        assert_eq!(g.call("ReadFile", &[file, buf, 5, 0, ov]), 0);
        assert_eq!(g.call("GetLastError", &[]), 997);
        assert!(g.sys.sync.wake);
        assert_eq!(g.call(POST, &[port, 9, 23, u64::MAX]), 1);
        assert_eq!(g.call("ReadFile", &[file, buf + 8, 5, 0, ov + 32]), 0);
        assert_eq!(g.call("GetLastError", &[]), 997);
        assert_eq!(g.sys.poll_wait(&mut g.image, 1, &wait), Ok(Some(1)));
        assert_eq!(get32(&g.image, n), Ok(2));
        assert_eq!(g.image.read64(out + 8), Ok(ov));
        assert_eq!(g.image.read64(out + 16), Ok(0));
        assert_eq!(get32(&g.image, out + 24), Ok(2));
        assert_eq!(g.image.read64(out + 40), Ok(u64::MAX));
        assert_eq!(g.image.read64(ov), Ok(0));
        assert_eq!(g.image.read64(ov + 8), Ok(2));
        assert_eq!(g.image.read64(ov + 32), Ok(0x103));
        assert_eq!(g.call(GET_EX, &batch), 1);
        assert_eq!(get32(&g.image, n), Ok(1));
        assert_eq!(g.image.read64(ov + 32), Ok(0));
        assert_eq!(g.image.read64(ov + 40), Ok(5));
    }

    #[test]
    fn completion_mounted_inline_failures_and_opt_out_do_not_queue() {
        let mut g = Guest::new();
        let (file, port, ov) = mounted_port(&mut g);
        let buf = ov + 64;
        let n = ov + 96;
        g.image.put64(ov + 16, 10).unwrap();
        assert_eq!(g.call("ReadFile", &[file, buf, 1, n, ov]), 0);
        assert_eq!(g.call("GetLastError", &[]), 38);
        g.image.put64(ov + 16, 0).unwrap();
        assert_eq!(g.call("SetFileCompletionNotificationModes", &[file, 1]), 1);
        assert_eq!(g.call("ReadFile", &[file, buf, 1, n, ov]), 1);
        assert_eq!(get32(&g.image, n), Ok(1));
        assert_eq!(g.image.read64(ov), Ok(0));
        assert_eq!(g.call(GET, &[port, n, n + 8, n + 16, 0]), 0);
    }

    #[test]
    fn exclusive_file_locks_guard_io_and_require_exact_unlocks() {
        let mut g = Guest::new();
        let (a, b) = lock_handles(&mut g, false);
        let buf = g.image.base + 320;
        let n = buf + 32;
        assert_eq!(g.call("LockFile", &[a, 2, 0, 2, 0]), 1);
        assert_eq!(g.call("LockFile", &[a, 4, 0, 2, 0]), 1);
        assert_eq!(g.call("ReadFile", &[a, buf, 5, n, 0]), 1);
        assert_eq!(g.call("WriteFile", &[a, buf, 1, n, 0]), 1);
        assert_eq!(g.call("ReadFile", &[b, buf, 3, n, 0]), 0);
        assert_eq!(g.call("GetLastError", &[]), 33);
        assert_eq!(get32(&g.image, n), Ok(0));
        assert_eq!(g.call("ReadFile", &[b, buf, 2, n, 0]), 1);
        assert_eq!(&g.image.mem[320..322], b"01");
        assert_eq!(g.call("WriteFile", &[b, buf, 1, n, 0]), 0);
        assert_eq!(g.call("GetLastError", &[]), 33);
        assert_eq!(g.call("SetEndOfFile", &[b]), 0);
        assert_eq!(g.call("GetLastError", &[]), 33);
        assert_eq!(g.call("UnlockFile", &[a, 2, 0, 4, 0]), 0);
        assert_eq!(g.call("GetLastError", &[]), 158);
        assert_eq!(g.call("UnlockFile", &[b, 2, 0, 2, 0]), 0);
        assert_eq!(g.call("GetLastError", &[]), 158);
        assert_eq!(g.call("UnlockFile", &[a, 2, 0, 2, 0]), 1);
        assert_eq!(g.call("ReadFile", &[b, buf, 2, n, 0]), 1);
        assert_eq!(g.call("ReadFile", &[b, buf, 1, n, 0]), 0);
        assert_eq!(g.call("CloseHandle", &[a]), 1);
        assert_eq!(g.call("ReadFile", &[b, buf, 2, n, 0]), 1);
        assert_eq!(&g.image.mem[320..322], b"40");
    }

    #[test]
    fn shared_file_locks_block_even_owner_writes_and_apply_to_crt() {
        let mut g = Guest::new();
        let (a, b) = lock_handles(&mut g, false);
        let path = g.image.base;
        let ov = path + 256;
        let buf = path + 320;
        let n = buf + 32;
        let fd = g.call("_open", &[path, 0x8002]);
        assert_ne!(fd, u32::MAX as u64);
        assert_eq!(g.call("LockFileEx", &[a, 3, 0, 4, 0, ov]), 1);
        assert_eq!(g.call("LockFileEx", &[a, 1, 0, 4, 0, ov]), 1);
        assert_eq!(g.call("LockFileEx", &[b, 1, 0, 4, 0, ov]), 0);
        assert_eq!(g.call("GetLastError", &[]), 33);
        assert_eq!(g.call("_read", &[fd, buf, 2]), u32::MAX as u64);
        assert_eq!(g.call("WriteFile", &[a, buf, 1, n, 0]), 0);
        assert_eq!(g.call("UnlockFileEx", &[a, 0, 4, 0, ov]), 1);
        assert_eq!(g.call("LockFileEx", &[b, 1, 0, 4, 0, ov]), 1);
        assert_eq!(g.call("_read", &[fd, buf, 2]), 2);
        assert_eq!(g.call("_write", &[fd, buf, 2]), u32::MAX as u64);
        assert_eq!(get32(&g.image, g.image.teb + 0x6050), Ok(13));
        assert_eq!(g.call("UnlockFile", &[a, 0, 0, 4, 0]), 1);
        assert_eq!(g.call("LockFile", &[a, 1, 0, 1, 0]), 0);
        assert_eq!(g.call("CloseHandle", &[b]), 1);
        assert_eq!(g.call("_write", &[fd, buf, 2]), 2);
    }

    #[test]
    fn overlapped_locks_signal_after_release_or_close() {
        let mut g = Guest::new();
        let (a, b) = lock_handles(&mut g, true);
        let ov = g.image.base + 256;
        let n = ov + 80;
        let event = g.call("CreateEventW", &[0, 0, 1, 0]);
        g.image.put64(ov + 24, event).unwrap();
        assert_eq!(g.call("LockFile", &[a, 0, 0, 4, 0]), 1);
        assert_eq!(g.call("LockFileEx", &[b, 2, 0, 5, 0, ov]), 0);
        assert_eq!(g.call("GetLastError", &[]), 997);
        assert_eq!(g.call("WaitForSingleObject", &[event, 0]), 258);
        assert_eq!(g.call("GetOverlappedResult", &[b, ov, n, 0]), 0);
        assert_eq!(g.call("GetLastError", &[]), 996);
        assert_eq!(g.call("GetOverlappedResultEx", &[b, ov, n, 0, 0]), 0);
        assert_eq!(g.call("GetLastError", &[]), 258);
        g.call("GetOverlappedResult", &[b, ov, n, 1]);
        let wait = g.sys.sync.pending.take().unwrap();
        assert_eq!(g.sys.poll_wait(&mut g.image, 1, &wait).unwrap(), None);
        assert_eq!(g.call("UnlockFile", &[a, 0, 0, 4, 0]), 1);
        assert_eq!(g.sys.poll_wait(&mut g.image, 1, &wait).unwrap(), Some(1));
        assert_eq!(g.call("WaitForSingleObject", &[event, 0]), 0);
        assert_eq!(g.call("GetOverlappedResult", &[b, ov, n, 0]), 1);
        assert_eq!(get32(&g.image, n), Ok(0));
        assert_eq!(g.call("LockFile", &[a, 1, 0, 1, 0]), 0);
        assert_eq!(g.call("UnlockFileEx", &[b, 0, 5, 0, ov]), 1);
        assert_eq!(g.call("LockFile", &[a, 0, 0, 1, 0]), 1);
        assert_eq!(g.call("LockFileEx", &[b, 2, 0, 1, 0, ov]), 0);
        assert_eq!(g.call("CloseHandle", &[b]), 1);
        assert_eq!(g.call("WaitForSingleObject", &[event, 0]), 0);
        assert_eq!(g.image.read64(ov), Ok(0xc0000120));
        assert_eq!(g.call("UnlockFile", &[a, 0, 0, 1, 0]), 1);
        assert_eq!(g.call("LockFile", &[a, 0, 0, 1, 0]), 1);
    }

    #[test]
    fn synchronous_lock_waits_cooperatively_without_blocking_host() {
        let mut g = Guest::new();
        let (a, b) = lock_handles(&mut g, false);
        let ov = g.image.base + 256;
        assert_eq!(g.call("LockFile", &[a, 0, 0, 1, 0]), 1);
        g.call("LockFileEx", &[b, 2, 0, 1, 0, ov]);
        let wait = g.sys.sync.pending.take().unwrap();
        assert_eq!(g.sys.poll_wait(&mut g.image, 1, &wait).unwrap(), None);
        assert_eq!(g.call("CloseHandle", &[a]), 1);
        assert!(g.sys.sync.wake);
        assert_eq!(g.sys.poll_wait(&mut g.image, 1, &wait).unwrap(), Some(1));
        assert_eq!(g.call("UnlockFile", &[b, 0, 0, 1, 0]), 1);
    }

    #[test]
    fn lock_timeouts_leave_the_request_pending_until_cancellation() {
        let mut g = Guest::new();
        let (a, b) = lock_handles(&mut g, true);
        let ov = g.image.base + 256;
        let n = ov + 64;
        assert_eq!(g.call("LockFile", &[a, 0, 0, 4, 0]), 1);
        assert_eq!(g.call("LockFileEx", &[b, 2, 0, 4, 0, ov]), 0);
        g.call("GetOverlappedResultEx", &[b, ov, n, 100, 0]);
        let mut wait = g.sys.sync.pending.take().unwrap();
        wait.until = Some(Instant::now());
        assert_eq!(g.sys.poll_wait(&mut g.image, 1, &wait).unwrap(), Some(0));
        assert_eq!(g.call("GetLastError", &[]), 258);
        assert_eq!(g.image.read64(ov), Ok(0x103));
        g.call("GetOverlappedResult", &[b, ov, n, 1]);
        let wait = g.sys.sync.pending.take().unwrap();
        assert_eq!(g.call("CloseHandle", &[b]), 1);
        assert_eq!(g.sys.poll_wait(&mut g.image, 1, &wait).unwrap(), Some(0));
        assert_eq!(g.call("GetLastError", &[]), 995);
        assert_eq!(g.image.read64(ov), Ok(0xc0000120));
    }

    #[test]
    fn mounted_data_locks_are_confined_to_the_guest() {
        let mut g = Guest::new();
        let p = g.text(0, r"..\Content\Data.bin", false);
        let q = g.text(64, r"C:\content\DATA.bin", false);
        let dest = g.text(128, "copy.tmp", false);
        let a = g.call("CreateFileA", &[p, READ, 1, 0, 3, 0]);
        let b = g.call("CreateFileA", &[q, READ, 1, 0, 3, 0]);
        let buf = g.image.base + 256;
        let fd = g.call("_open", &[q, 0x4000]);
        assert_eq!(g.call("LockFile", &[a, 3, 0, 3, 0]), 1);
        assert_eq!(g.call("ReadFile", &[b, buf, 10, buf + 32, 0]), 0);
        assert_eq!(g.call("GetLastError", &[]), 33);
        assert_eq!(g.call("CopyFileA", &[q, dest, 1]), 0);
        assert_eq!(g.call("GetLastError", &[]), 33);
        assert_eq!(g.call("_read", &[fd, buf, 10]), 3);
        assert_eq!(&g.image.mem[256..259], b"012");
        assert_eq!(g.call("_read", &[fd, buf, 10]), u32::MAX as u64);
        assert_eq!(g.call("CloseHandle", &[a]), 1);
        assert_eq!(g.call("ReadFile", &[b, buf, 10, buf + 32, 0]), 1);
        assert_eq!(&g.image.mem[256..266], b"0123456789");
        assert_eq!(g.call("CopyFileA", &[q, dest, 1]), 1);
        assert!(!g.dir.join("Game/Ship/copy.tmp").exists());
        assert_eq!(
            fs::read(g.dir.join("Game/Content/Data.bin")).unwrap(),
            b"0123456789"
        );
    }

    #[test]
    fn executable_locks_cover_64_bit_offsets_and_aliases() {
        let mut g = Guest::new();
        let p = g.text(0, "Title.exe", false);
        let q = g.text(64, r"C:\game.exe", false);
        let a = g.call("CreateFileA", &[p, READ, 1, 0, 3, 0]);
        let b = g.call("CreateFileA", &[q, READ, 1, 0, 3, 0]);
        let ov = g.image.base + 256;
        g.image.mem[256..288].fill(0);
        assert_eq!(g.call("LockFile", &[a, 1, 1, 0, 1]), 1);
        assert_eq!(g.call("LockFile", &[b, 1, 0, 1, 0]), 1);
        assert_eq!(g.call("LockFile", &[b, 0, 2, 1, 0]), 0);
        assert_eq!(g.call("GetLastError", &[]), 33);
        g.image.put64(ov + 16, (1 << 32) + 1).unwrap();
        assert_eq!(g.call("UnlockFileEx", &[a, 0, 0, 1, ov]), 1);
        for args in [[a, 4, 0, 1, 0, ov], [a, 0, 1, 1, 0, ov], [a, 1, 0, 1, 0, 0]] {
            assert_eq!(g.call("LockFileEx", &args), 0);
            assert_eq!(g.call("GetLastError", &[]), 87);
        }
        assert_eq!(g.call("LockFile", &[0, 0, 0, 1, 0]), 0);
        assert_eq!(g.call("GetLastError", &[]), 6);
        g.image.put64(ov + 24, u64::MAX).unwrap();
        assert_eq!(g.call("LockFileEx", &[a, 3, 0, 1, 0, ov]), 0);
        assert_eq!(g.call("GetLastError", &[]), 6);
        assert_eq!(
            fs::read(g.dir.join("Game/Ship/Title.EXE")).unwrap(),
            b"fixture"
        );
    }
    #[test]
    fn win32_handle_info_tracks_file_identity_and_renames() {
        fn index(g: &mut Guest, name: &str, disposition: u64) -> u64 {
            let p = g.text(0, name, true);
            let out = g.image.base + 256;
            let h = g.call(
                "CreateFileW",
                &[
                    p,
                    if disposition == 3 { READ } else { WRITE },
                    3,
                    0,
                    disposition,
                    0,
                ],
            );
            assert_ne!(h, u64::MAX);
            g.image.mem[256..312].fill(0xcc);
            assert_eq!(g.call("GetFileInformationByHandle", &[h, out]), 1);
            assert_eq!(g.call("CloseHandle", &[h]), 1);
            assert_eq!(get32(&g.image, out), Ok(FILE_ATTRIBUTE_NORMAL));
            assert_eq!(get32(&g.image, out + 28), Ok(1));
            assert_eq!(get32(&g.image, out + 40), Ok(1));
            assert_eq!(get32(&g.image, out + 52), Ok(0xcccccccc));
            (u64::from(get32(&g.image, out + 44).unwrap()) << 32)
                | u64::from(get32(&g.image, out + 48).unwrap())
        }
        let mut g = Guest::new();
        let out = g.image.base + 256;
        let installed = index(&mut g, r"..\content\data.bin", 3);
        assert_ne!(installed, 0);
        assert_eq!(get32(&g.image, out + 32), Ok(0));
        assert_eq!(get32(&g.image, out + 36), Ok(10));
        assert_eq!(index(&mut g, r"C:\Content\Data.BIN", 3), installed);
        let exe = index(&mut g, "Title.exe", 3);
        assert_ne!(exe, installed);
        assert_eq!(exe, index(&mut g, r"C:\game.exe", 3));
        let temp = index(&mut g, "write.tmp", 1);
        assert_ne!(temp, exe);
        assert_ne!(temp, installed);
        assert_eq!(temp, index(&mut g, "WRITE.tmp", 2));
        let a = g.text(0, "write.tmp", false);
        let b = g.text(120, "moved.tmp", false);
        assert_eq!(g.call("MoveFileA", &[a, b]), 1);
        assert_eq!(temp, index(&mut g, "moved.tmp", 3));
        assert_eq!(g.call("DeleteFileA", &[b]), 1);
        assert_ne!(temp, index(&mut g, "moved.tmp", 1));
        assert_eq!(g.call("GetFileInformationByHandle", &[0, out]), 0);
        assert_eq!(g.call("GetLastError", &[]), 6);
    }

    #[test]
    fn win32_temporary_creation_offsets_and_truncation() {
        let mut g = Guest::new();
        let name = g.text(0, "Journal.bin", true);
        let alias = g.text(64, r"C:\Ship\journal.BIN", false);
        let payload = g.text(160, "a\nbc", false);
        let out = g.image.base + 256;
        let n = out + 64;
        for disposition in [3, 5] {
            assert_eq!(
                g.call("CreateFileW", &[name, WRITE, 3, 0, disposition, 0]),
                u64::MAX
            );
            assert_eq!(g.call("GetLastError", &[]), 2);
        }
        let h = g.call("CreateFileW", &[name, READ | WRITE, 3, 0, 1, 0]);
        assert_ne!(h, u64::MAX);
        assert_eq!(g.call("CreateFileA", &[alias, WRITE, 3, 0, 1, 0]), u64::MAX);
        assert_eq!(g.call("GetLastError", &[]), 80);
        assert_eq!(g.call("WriteFile", &[h, payload, 4, n, 0]), 1);
        assert_eq!(get32(&g.image, n), Ok(4));
        assert_eq!(g.call("SetFilePointer", &[h, 7, 0, 0]), 7);
        assert_eq!(g.call("WriteFile", &[h, 0, 0, n, 0]), 1);
        assert_eq!(get32(&g.image, n), Ok(0));
        assert_eq!(g.call("GetFileSize", &[h, 0]), 4);
        assert_eq!(g.call("WriteFile", &[h, payload, 2, n, 0]), 1);
        assert_eq!(g.call("SetFilePointer", &[h, 2, 0, 0]), 2);
        assert_eq!(g.call("WriteFile", &[h, payload, 1, n, 0]), 1);
        assert_eq!(g.call("FlushFileBuffers", &[h]), 1);
        assert_eq!(g.call("SetFilePointer", &[h, 0, 0, 0]), 0);
        assert_eq!(g.call("ReadFile", &[h, out, 20, n, 0]), 1);
        assert_eq!(get32(&g.image, n), Ok(9));
        assert_eq!(&g.image.mem[256..265], b"a\nac\0\0\0a\n");
        for len in [2, 6] {
            assert_eq!(g.call("SetFilePointerEx", &[h, len, 0, 0]), 1);
            assert_eq!(g.call("SetEndOfFile", &[h]), 1);
            assert_eq!(g.sys.files.bytes, len as usize);
        }
        assert_eq!(&g.sys.files.files[r"c:\ship\journal.bin"], b"a\n\0\0\0\0");
        assert_eq!(g.call("CloseHandle", &[h]), 1);
        for (disposition, error, size) in [(4, 183, 6), (2, 183, 0), (5, 0, 0)] {
            let file = g.call("CreateFileA", &[alias, WRITE, 0, 0, disposition, 0]);
            assert_ne!(file, u64::MAX);
            if error != 0 {
                assert_eq!(g.call("GetLastError", &[]), error);
            }
            assert_eq!(g.call("GetFileSize", &[file, 0]), size);
            assert_eq!(g.call("SetFilePointer", &[file, 0, 0, 0]), 0);
            assert_eq!(g.call("WriteFile", &[file, payload, 4, n, 0]), 1);
            assert_eq!(g.call("CloseHandle", &[file]), 1);
        }
        assert_eq!(g.call("DeleteFileA", &[alias]), 1);
        assert_eq!(g.sys.files.bytes, 0);
        assert!(!g.dir.join("Game/Ship/Journal.bin").exists());
    }

    #[test]
    fn write_failures_leave_installed_data_unchanged() {
        let mut g = Guest::new();
        let n = g.image.base + 256;
        for invalid in [0, u64::MAX, 0x1010] {
            put32(&mut g.image, n, 91).unwrap();
            assert_eq!(g.call("WriteFile", &[invalid, 0, 9, n, 0]), 0);
            assert_eq!(g.call("GetLastError", &[]), 6);
            assert_eq!(get32(&g.image, n), Ok(0));
            for op in ["SetEndOfFile", "FlushFileBuffers"] {
                assert_eq!(g.call(op, &[invalid]), 0);
                assert_eq!(g.call("GetLastError", &[]), 6);
            }
        }
        for (path, error) in [
            ("missing/sub.bin", 3),
            ("bad?.bin", 123),
            ("D:\\log.txt", 123),
        ] {
            let p = g.text(0, path, false);
            assert_eq!(g.call("CreateFileA", &[p, WRITE, 3, 0, 2, 0]), u64::MAX);
            assert_eq!(g.call("GetLastError", &[]), error);
        }
        for name in ["../Content/Data.bin", "Title.exe", r"C:\game.exe"] {
            let p = g.text(0, name, true);
            for (desired, mode, flags) in [
                (WRITE, 3, 0),
                (4, 4, 0),
                (READ, 2, 0),
                (WRITE, 5, 0),
                (READ, 3, FILE_FLAG_DELETE_ON_CLOSE as u64),
            ] {
                assert_eq!(
                    g.call("CreateFileW", &[p, desired, 7, 0, mode, flags]),
                    u64::MAX
                );
                assert_eq!(g.call("GetLastError", &[]), 5);
            }
            let h = g.call("CreateFileW", &[p, READ, 3, 0, 3, 0]);
            for op in ["WriteFile", "SetEndOfFile", "FlushFileBuffers"] {
                assert_eq!(g.call(op, &[h, p, 1, n, 0]), 0);
                assert_eq!(g.call("GetLastError", &[]), 5);
            }
            assert_eq!(g.call("CloseHandle", &[h]), 1);
        }
        assert_eq!(g.sys.files.bytes, 0);
        assert!(g.sys.files.files.is_empty());
        assert_eq!(
            fs::read(g.dir.join("Game/Content/Data.bin")).unwrap(),
            b"0123456789"
        );
    }

    #[test]
    fn overlapped_writes_complete_inline_and_append() {
        let mut g = Guest::new();
        let p = g.text(0, r"C:\Users\Player\AppData\Local\Temp\job.bin", true);
        let src = g.text(128, "ABCD", false);
        let ov = g.image.base + 256;
        let n = ov + 32;
        let h = g.call(
            "CreateFileW",
            &[p, WRITE, 0, 0, 4, FILE_FLAG_OVERLAPPED as u64],
        );
        assert_ne!(h, u64::MAX);
        assert_eq!(g.call("GetLastError", &[]), 0);
        assert_eq!(g.call("WriteFile", &[h, src, 1, n, 0]), 0);
        assert_eq!(g.call("GetLastError", &[]), 87);
        g.image.put64(ov + 24, u64::MAX).unwrap();
        assert_eq!(g.call("WriteFile", &[h, src, 1, n, ov]), 0);
        assert_eq!(g.call("GetLastError", &[]), 6);
        let event = g.call("CreateEventA", &[0, 0, 0, 0]);
        g.image.put64(ov + 24, event).unwrap();
        for offset in [2, u64::MAX, 1 << 32] {
            let ok = u64::from(offset != 1 << 32);
            g.image.put64(ov + 16, offset).unwrap();
            assert_eq!(g.call("WriteFile", &[h, src, 2, 0, ov]), ok);
            assert_eq!(g.image.read64(ov + 16), Ok(offset));
            assert_eq!(g.call("WaitForSingleObject", &[event, 0]), 0);
            assert_eq!(g.call("GetOverlappedResult", &[h, ov, n, 0]), ok);
            if ok == 0 {
                assert_eq!(g.call("GetLastError", &[]), 112);
            }
            assert_eq!(get32(&g.image, n), Ok(ok as u32 * 2));
            assert_eq!(g.call("SetFilePointer", &[h, 0, 0, 1]), 0);
        }
        assert_eq!(g.sys.files.files.values().next().unwrap(), b"\0\0ABAB");
        assert!(!g.dir.join("Game/Users").exists());
    }

    #[test]
    fn crt_and_win32_share_temporary_bytes_and_access_checks() {
        let mut g = Guest::new();
        let name = g.text(0, "mixed.log", false);
        let data = g.text(64, "line\n", false);
        let mode = g.text(96, "ab", false);
        let n = g.image.base + 256;
        let h = g.call("CreateFileA", &[name, 4, 3, 0, 2, 0]);
        assert_ne!(h, u64::MAX);
        assert_eq!(g.call("GetLastError", &[]), 0);
        assert_eq!(g.call("WriteFile", &[h, data, 1, n, 0]), 1);
        assert_eq!(g.call("SetFilePointer", &[h, 0, 0, 0]), 0);
        assert_eq!(g.call("SetEndOfFile", &[h]), 0);
        assert_eq!(g.call("GetLastError", &[]), 5);
        assert_eq!(g.call("_fsopen", &[name, mode, 0x20]), 0);
        let fd = g.call("_open", &[name, 0x4009]);
        assert_eq!(g.call("_write", &[fd, data, 5]), 5);
        assert_eq!(g.call("WriteFile", &[h, data + 1, 2, n, 0]), 1);
        assert_eq!(&g.sys.files.files[r"c:\ship\mixed.log"], b"lline\r\nin");
        assert_eq!(g.call("CloseHandle", &[h]), 1);
        assert_eq!(g.call("CreateFileA", &[name, WRITE, 1, 0, 2, 0]), u64::MAX);
        assert_eq!(g.call("GetLastError", &[]), 32);
        assert_eq!(g.sys.files.bytes, 9);
        assert_eq!(g.call("_close", &[fd]), 0);
        let h = g.call("CreateFileA", &[name, WRITE, 0, 0, 3, 0]);
        assert_ne!(h, u64::MAX);
        assert_eq!(g.call("fopen", &[name, mode]), 0);
        assert_eq!(g.call("DeleteFileA", &[name]), 0);
        assert_eq!(g.call("GetLastError", &[]), 32);
    }

    #[test]
    fn temporary_quota_and_deferred_delete_recover_on_last_handle() {
        let mut g = Guest::new();
        let name = g.text(0, "scratch.bin", false);
        let other = g.text(64, "next.bin", false);
        let n = g.image.base + 256;
        let h = g.call(
            "CreateFileA",
            &[name, WRITE, 7, 0, 1, FILE_FLAG_DELETE_ON_CLOSE as u64],
        );
        let reader = g.call("CreateFileA", &[name, READ, 7, 0, 3, 0]);
        assert_ne!(h, u64::MAX);
        assert_ne!(reader, u64::MAX);
        assert_eq!(g.call("WriteFile", &[h, name, 1, n, 0]), 1);
        let h2 = g.call("CreateFileA", &[other, WRITE, 0, 0, 1, 0]);
        assert_eq!(g.call("SetFilePointerEx", &[h2, MAX_TEMP as u64, 0, 0]), 1);
        assert_eq!(g.call("SetEndOfFile", &[h2]), 0);
        assert_eq!(g.call("GetLastError", &[]), 112);
        assert_eq!(
            g.call("SetFilePointerEx", &[h2, MAX_TEMP as u64 - 1, 0, 0]),
            1
        );
        assert_eq!(g.call("WriteFile", &[h2, other, 1, n, 0]), 0);
        assert_eq!(g.call("GetLastError", &[]), 112);
        assert_eq!(get32(&g.image, n), Ok(0));
        assert_eq!(g.call("CloseHandle", &[h]), 1);
        assert_eq!(g.call("CreateFileA", &[name, READ, 7, 0, 3, 0]), u64::MAX);
        assert_eq!(g.call("GetLastError", &[]), 5);
        assert_eq!(g.call("GetFileSize", &[reader, 0]), 1);
        assert_eq!(g.call("CloseHandle", &[reader]), 1);
        assert_eq!(g.call("GetFileAttributesA", &[name]), u32::MAX as u64);
        assert_eq!(g.call("WriteFile", &[h2, other, 1, n, 0]), 1);
        assert_eq!(g.sys.files.bytes, MAX_TEMP);
        assert_eq!(g.call("SetFilePointer", &[h2, 0, 0, 0]), 0);
        assert_eq!(g.call("SetEndOfFile", &[h2]), 1);
        assert_eq!(g.sys.files.bytes, 0);
    }

    #[test]
    fn printf_punctuation_after_percent_does_not_consume_an_argument() {
        for wide in [false, true] {
            let mut g = Guest::new();
            let fmt = g.text(48, "(85%) %u%%", wide);
            let args = g.image.base + g.image.main_len as u64 - 8;
            let out = g.image.base + 192;
            g.image.put64(args, 64).unwrap();
            let op = if wide {
                "__stdio_common_vswprintf"
            } else {
                "__stdio_common_vsprintf"
            };
            assert_eq!(g.call(op, &[0, out, 16, fmt, 0, args]), 8);
            assert_eq!(string(&g.image, out, wide).unwrap(), "(85) 64%");
        }
    }

    #[test]
    fn legacy_vsprintf_uses_win64_va_list_and_terminates_once() {
        assert!(System::builtin_import("msvcrt.dll!vsprintf"));
        let mut g = Guest::new();
        let fmt = g.text(48, "%s %d%%", false);
        let text = g.text(80, "ready", false);
        let args = g.image.base + 128;
        let out = g.image.base + 192;
        g.image.put64(args, text).unwrap();
        g.image.put64(args + 8, 75).unwrap();
        g.image.mem[192..208].fill(0xaa);
        assert_eq!(g.call("vsprintf", &[out, fmt, args]), 9);
        assert_eq!(&g.image.mem[192..203], b"ready 75%\0\xaa");
        let empty = g.text(48, "", false);
        assert_eq!(g.call("vsprintf", &[out, empty, 0]), 0);
        assert_eq!(&g.image.mem[192..194], b"\0e");
    }

    #[test]
    fn printf_preserves_narrow_bytes_and_stops_at_precision() {
        let mut g = Guest::new();
        let b = g.image.base;
        let fmt = b + 48;
        let args = b + 128;
        let out = b + 192;
        let end = b + g.image.main_len as u64;
        let p = g.image.offset(end - 3, 3).unwrap();
        g.image.mem[p..p + 3].copy_from_slice(b"AB\xff");
        g.image.put64(args, end - 3).unwrap();
        let op = "__stdio_common_vsprintf";
        for (format, expected) in [
            (b"\xc0%.3s\0\0\0", &b"\xc0AB\xff"[..]),
            (b"%.0s\0\0\0\0", &b""[..]),
        ] {
            g.image.put64(fmt, u64::from_le_bytes(*format)).unwrap();
            assert_eq!(
                g.call(op, &[0, out, 16, fmt, 0, args]),
                expected.len() as u64
            );
            let p = g.image.offset(out, expected.len() + 1).unwrap();
            assert_eq!(&g.image.mem[p..p + expected.len()], expected);
            assert_eq!(g.image.mem[p + expected.len()], 0);
        }
        assert!(byte_string(&g.image, end - 3, 4096, None).is_err());
        assert!(byte_string(&g.image, end - 3, 4096, Some(4)).is_err());
        assert_eq!(byte_string(&g.image, u64::MAX, 4096, Some(0)), Ok(&[][..]));
    }

    #[test]
    fn file_title_retains_extension_and_reports_required_units_before_writing() {
        for (op, leaf) in [
            ("GetFileTitleA", "level.dat"),
            ("GetFileTitleW", "vía🎮.dat"),
        ] {
            let wide = op.ends_with('W');
            let mut g = Guest::new();
            let path = g.text(0, &format!(r"C:\Game\{leaf}"), wide);
            let out = g.text(512, "initial", wide);
            let len = (paths::units(leaf, wide) + 1) as u64;
            assert_eq!(g.call(op, &[path, 0, 0]), len);
            assert_eq!(g.call(op, &[path, out, len - 1]), len);
            assert_eq!(string(&g.image, out, wide).unwrap(), "initial");
            assert_eq!(g.call(op, &[path, out, len]), 0);
            assert_eq!(string(&g.image, out, wide).unwrap(), leaf);
            assert_eq!(g.call(op, &[path, path, len]), 0);
            assert_eq!(string(&g.image, path, wide).unwrap(), leaf);
            let empty = g.text(0, r"C:\Game\", wide);
            assert_eq!(g.call(op, &[empty, out, 32]) as i16, -1);
        }
    }

    #[test]
    fn shell_paths_alias_inputs_and_fit_the_legacy_buffer() {
        for wide in [false, true] {
            let mut g = Guest::new();
            let combine = if wide { "PathCombineW" } else { "PathCombineA" };
            let append = if wide { "PathAppendW" } else { "PathAppendA" };
            for (dir, leaf, expected) in [
                (r"C:\one\two", r"..\file", r"C:\one\file"),
                (r"C:\one", r"\file", r"C:\file"),
                (r"C:\one", r"D:\file", r"D:\file"),
                ("one", r"two\.\file", r"one\two\file"),
                (r"\\host\share\one", r"..\..\file", r"\\host\share\file"),
                (r"C:\one\", "", r"C:\one\"),
            ] {
                let dst = g.text(0, dir, wide);
                let arg = g.text(768, leaf, wide);
                assert_eq!(g.call(combine, &[dst, dst, arg]), dst);
                assert_eq!(string(&g.image, dst, wide).unwrap(), expected);
            }
            let dst = g.text(0, r"C:\one", wide);
            let leaf = g.text(768, r"\two", wide);
            assert_eq!(g.call(append, &[dst, leaf]), 1);
            assert_eq!(string(&g.image, dst, wide).unwrap(), r"C:\one\two");
            assert_eq!(g.call(combine, &[dst, 0, dst]), dst);
            assert_eq!(g.call(combine, &[dst, dst, 0]), dst);
            assert_eq!(string(&g.image, dst, wide).unwrap(), r"C:\one\two");
            assert_eq!(g.call(combine, &[dst, 0, 0]), 0);
            let leaf = g.text(768, &"f".repeat(259), wide);
            assert_eq!(g.call(combine, &[dst, 0, leaf]), dst);
            assert_eq!(g.call(append, &[dst, leaf]), 0);
            assert!(string(&g.image, dst, wide).unwrap().is_empty());
        }
    }

    #[test]
    fn canonical_forms_and_bounded_strings() {
        let mut g = Guest::new();
        let path = g.text(0, r"C:\one\.\two\..\file.old", true);
        let out = g.image.base + 256;
        let suffix = g.text(128, ".new", true);
        assert_eq!(g.call("PathCanonicalizeW", &[out, path]), 1);
        assert_eq!(g.call("PathRenameExtensionW", &[out, suffix]), 1);
        assert_eq!(string(&g.image, out, true).unwrap(), r"C:\one\file.new");
        assert_eq!(g.call("PathRemoveFileSpecW", &[out]), 1);
        assert_eq!(string(&g.image, out, true).unwrap(), r"C:\one");
        let src = g.text(128, "ABC", true);
        assert_eq!(g.call("wcsncpy_s", &[out, 3, src, u64::MAX]), 80);
        assert_eq!(string(&g.image, out, true).unwrap(), "AB");
        assert_eq!(g.call("wcsncat_s", &[out, 4, src, 1]), 0);
        assert_eq!(string(&g.image, out, true).unwrap(), "ABA");
        assert_eq!(g.call("wcsncpy_s", &[out, 2, src, 2]), 34);
        assert_eq!(string(&g.image, out, true).unwrap(), "");
        assert_eq!(g.call("wcstombs", &[0, src, 0]), 3);
        assert_eq!(g.call("wcstombs", &[out, src, 10]), 3);
        assert_eq!(g.call("mbstowcs", &[out + 16, out, 10]), 3);
        assert_eq!(string(&g.image, out + 16, true).unwrap(), "ABC");
        assert_eq!(g.call("mbrtowc", &[out + 32, out, 3, 0]), 1);
        assert_eq!(g.call("mbrtowc", &[out + 34, out + 3, 1, 0]), 0);
        assert_eq!(string(&g.image, out + 32, true).unwrap(), "A");
        assert_eq!(g.call("mbrtowc", &[out + 32, out, 0, 0]), -2i64 as u64);
        assert_eq!(g.call("mbrtowc", &[out + 32, 0, 0, 0]), 0);
        let fmt = g.text(0, "%-6s|%*.*s|%04x", false);
        let args = out + 96;
        for (i, a) in [out, 5, 2, out, 42].iter().enumerate() {
            g.image.put64(args + i as u64 * 8, *a).unwrap()
        }
        assert_eq!(
            g.call("__stdio_common_vsprintf", &[0, out + 160, 64, fmt, 0, args]),
            17
        );
        assert_eq!(
            string(&g.image, out + 160, false).unwrap(),
            "ABC   |   AB|002a"
        );
    }

    #[test]
    fn nt_directory_cursor_is_per_open_and_keeps_its_filter() {
        let mut g = Guest::new();
        let iosb = g.image.stack - 4096;
        let out = iosb + 32;
        let dir = g.text(0, r"C:\Users\Player\Documents", true);
        let open = [dir, 1, 7, 0, 3, 0x02000000, 0];
        let h = g.call("CreateFileW", &open);
        assert_ne!(h, u64::MAX);
        let query = |h, len, single, pattern, restart| {
            [h, 0, 0, 0, iosb, out, len, 2, single, pattern, restart]
        };
        let scan = "NtQueryDirectoryFile";
        assert_eq!(g.call(scan, &query(h, 256, 0, 0, 0)), 0x80000006);
        for name in ["alpha", "beta", "gamma"] {
            let path = g.text(128, &format!(r"C:\Users\Player\Documents\{name}"), true);
            assert_eq!(g.call("CreateDirectoryW", &[path, 0]), 1);
        }
        let other = g.call("CreateFileW", &open);
        let filter = iosb + 512;
        let mask = g.text(512, "b*", true);
        g.image.put32(filter, 0x40004).unwrap();
        g.image.put64(filter + 8, mask).unwrap();
        assert_eq!(g.call(scan, &query(other, 256, 0, filter, 0)), 0);
        assert_eq!(g.image.read64(iosb + 8).unwrap(), 76);
        assert_eq!(g.image.read32(out + 68).unwrap(), 0x650062);
        assert_eq!(g.call(scan, &query(h, 80, 0, 0, 1)), 0);
        assert_eq!(g.image.read32(out + 56).unwrap(), 0x10);
        assert_eq!(g.image.read32(out + 60).unwrap(), 10);
        assert_eq!(g.image.read64(iosb + 8).unwrap(), 78);
        assert_eq!(g.call(scan, &query(h, 256, 0, 0, 0)), 0);
        assert_eq!(g.image.read32(out).unwrap(), 80);
        assert_eq!(g.image.read32(out + 80).unwrap(), 0);
        assert_eq!(g.image.read64(iosb + 8).unwrap(), 158);
        assert_eq!(g.call(scan, &query(h, 256, 0, 0, 0)), 0x80000006);
        assert_eq!(g.call(scan, &query(other, 256, 0, 0, 1)), 0);
        assert_eq!(g.image.read64(iosb + 8).unwrap(), 76);
        assert_eq!(g.call(scan, &query(h, 256, 1, 0, 1)), 0);
        assert_eq!(g.image.read32(out).unwrap(), 0);
        assert_eq!(g.call("CloseHandle", &[h]), 1);
        assert_eq!(g.call(scan, &query(h, 256, 1, 0, 0)), 0xc0000008);
    }

    #[test]
    fn find_directories_and_mounted_resources() {
        let mut g = Guest::new();
        let out = g.image.stack - 4096;
        let name = g.text(0, r"C:\Users\Player\Documents", true);
        let h = g.call("FindFirstFileW", &[name, out]);
        assert_ne!(h, u64::MAX);
        assert_eq!(get32(&g.image, out).unwrap(), 0x10);
        assert_eq!(string(&g.image, out + 44, true).unwrap(), "Documents");
        assert_eq!(g.call("FindNextFileW", &[h, out]), 0);
        assert_eq!(get32(&g.image, g.image.teb + 0x68).unwrap(), 18);
        assert_eq!(g.call("FindClose", &[h]), 1);
        assert_eq!(g.call("FindClose", &[h]), 0);
        let name = g.text(0, r"C:\Users\Player\Documents\Check", false);
        assert_eq!(g.call("CreateDirectoryA", &[name, 0]), 1);
        let name = g.text(0, r"C:\Users\Player\Documents\*", false);
        let h = g.call("FindFirstFileExA", &[name, 1, out, 1, 0, 2]);
        assert_ne!(h, u64::MAX);
        assert_eq!(string(&g.image, out + 44, false).unwrap(), "check");
        assert_eq!(g.call("FindClose", &[h]), 1);
        let root = g.dir.join("Game");
        fs::write(root.join("Content/other.BIN"), b"123").unwrap();
        std::os::unix::fs::symlink(root.join("Ship"), root.join("Content/escape.bin")).unwrap();
        let name = g.text(0, r"..\content\*.bin", true);
        let h = g.call("FindFirstFileExW", &[name, 1, out, 0, 0, 2]);
        assert_ne!(h, u64::MAX);
        let mut results = BTreeMap::new();
        loop {
            results.insert(
                string(&g.image, out + 44, true).unwrap(),
                get32(&g.image, out + 32).unwrap(),
            );
            if g.call("FindNextFileW", &[h, out]) == 0 {
                break;
            }
        }
        assert_eq!(g.call("FindClose", &[h]), 1);
        assert_eq!(
            results,
            BTreeMap::from([("Data.bin".into(), 10), ("other.BIN".into(), 3)])
        );
        let name = g.text(0, r"..\Content\escape.bin\*", false);
        assert_eq!(g.call("FindFirstFileA", &[name, out]), u64::MAX);
        let name = g.text(0, r"..\Content\*.BIN", false);
        let h = g.call("FindFirstFileExA", &[name, 1, out, 0, 0, 1]);
        assert_eq!(string(&g.image, out + 44, false).unwrap(), "other.BIN");
        assert_eq!(g.call("FindNextFileA", &[h, out]), 0);
        assert_eq!(g.call("FindClose", &[h]), 1);
    }

    #[test]
    fn stat_layouts_and_crt_descriptor_lifetime() {
        let mut g = Guest::new();
        let out = g.image.stack - 4096;
        let name = g.text(0, r"..\Content\Data.bin", false);
        let mode = g.text(256, "rb", false);
        assert_eq!(g.call("_access", &[name, 4]), 0);
        assert_eq!(g.call("_access_s", &[name, 2]), 13);
        assert_eq!(g.call("_stat64", &[name, out]), 0);
        assert_eq!(g.image.read64(out + 24).unwrap(), 10);
        let modified = g.image.read64(out + 40).unwrap();
        assert!(modified != 0);
        assert_eq!(g.call("_stat64i32", &[name, out]), 0);
        assert_eq!(get32(&g.image, out + 20).unwrap(), 10);
        assert_eq!(g.image.read64(out + 32).unwrap(), modified);
        let handle = g.call("fopen", &[name, mode]);
        let fd = g.call("_fileno", &[handle]);
        assert_eq!(g.call("_fstat64", &[fd, out]), 0);
        assert_eq!(g.image.read64(out + 24).unwrap(), 10);
        assert_eq!(g.call("fclose", &[handle]), 0);
        assert_eq!(g.call("_fstat64", &[fd, out]), u32::MAX as u64);
        assert_eq!(get32(&g.image, g.image.teb + 0x6050).unwrap(), 9);
        let name = g.text(0, r"C:\Users\Player\Documents", true);
        assert_eq!(g.call("_wstat64", &[name, out]), 0);
        assert_eq!(get32(&g.image, out + 4).unwrap() >> 16 & 0xf000, 0x4000);
        let name = g.text(0, r"..\..\missing", false);
        assert_eq!(g.call("_stat64", &[name, out]), u32::MAX as u64);
        assert_eq!(get32(&g.image, g.image.teb + 0x6050).unwrap(), 2);
    }

    #[test]
    fn mounted_maps_are_contiguous_and_read_only() {
        let mut g = Guest::new();
        let mut data = vec![0u8; (4 << 20) + 1];
        for (i, block) in data.chunks_mut(65536).enumerate() {
            block.fill((i + 1) as u8);
        }
        fs::write(g.dir.join("Game/Content/Data.bin"), &data).unwrap();
        let path = g.text(0, r"..\Content\Data.bin", true);
        let file = g.call("CreateFileW", &[path, 0x80000000, 1, 0, 3, 0, 0]);
        assert_ne!(file, u64::MAX);
        assert_eq!(g.call("CreateFileMappingW", &[file, 0, 4, 0, 0, 0]), 0);
        let section = g.call("CreateFileMappingW", &[file, 0, 2, 0, 0, 0]);
        assert_ne!(section, 0);
        assert_eq!(g.call("CloseHandle", &[file]), 1);
        assert_eq!(g.call("MapViewOfFile", &[section, 4, 0, 32, 0]), 0);
        assert_eq!(g.call("MapViewOfFile", &[section, 4, 1, 0, 0]), 0);
        assert_eq!(
            g.call("MapViewOfFile", &[section, 4, 0, 0, data.len() as u64 + 1]),
            0
        );
        let base = g.call("MapViewOfFile", &[section, 4, 0, 0, 0]);
        assert_ne!(base, 0);
        assert!(g.image.offset(base, data.len()).is_ok());
        assert_eq!(g.call("CloseHandle", &[section]), 1);
        let out = g.image.stack - 4096;
        assert_eq!(g.call("VirtualQuery", &[base, out, 48]), 48);
        assert_eq!(g.image.read64(out + 8).unwrap(), base);
        assert_eq!(g.image.read64(out + 24).unwrap(), (4 << 20) + 4096);
        assert_eq!(get32(&g.image, out + 40).unwrap(), 0x40000);
        assert_eq!(g.call("VirtualAlloc", &[base, 4096, 0x1000, 4]), 0);
        assert_eq!(g.call("VirtualProtect", &[base, 4096, 4, out]), 0);
        assert_eq!(g.call("VirtualFree", &[base, 0, 0x8000]), 0);
        assert_eq!(g.call("IsBadReadPtr", &[base, 4 << 20]), 0);
        for i in 0..=64 {
            let addr = base + i * 65536;
            let p = g.image.offset(addr, 2).unwrap();
            assert_eq!(g.image.mem[p], i as u8 + 1);
            if i == 64 {
                assert_eq!(g.image.mem[p + 1], 0);
            }
            assert!(g.image.writable(addr, 1).is_err());
        }
        assert!(g.image.offset(base, 1).is_ok());
        assert_eq!(g.image.read64(base + 65532).unwrap(), 0x0202020201010101);
        assert_eq!(g.call("UnmapViewOfFile", &[base]), 1);
        assert_eq!(g.call("IsBadReadPtr", &[base, 1]), 1);
        assert!(g.image.offset(base, 1).is_err());
        assert!(g.image.windows.is_empty());
        assert!(g.sys.reservations.is_empty());
        assert_eq!(fs::read(g.dir.join("Game/Content/Data.bin")).unwrap(), data);
    }

    #[test]
    fn process_environment_is_private_and_consistent() {
        let mut g = Guest::new();
        let name = g.text(0, "Path", false);
        let key = g.text(32, "PATH", true);
        let text = g.text(64, "C:\\test", true);
        let out = g.image.base + 256;
        assert_eq!(g.call("GetEnvironmentVariableA", &[name, 0, 0]), 0);
        assert_eq!(g.call("GetLastError", &[]), 203);
        assert_eq!(g.call("SetEnvironmentVariableW", &[key, text]), 1);
        assert_eq!(g.call("GetEnvironmentVariableA", &[name, out, 2]), 8);
        assert_eq!(g.call("GetEnvironmentVariableA", &[name, out, 8]), 7);
        assert_eq!(string(&g.image, out, false).unwrap(), r"C:\test");
        let block = g.call("GetEnvironmentStringsW", &[]);
        let first_key = format!(
            "NUMBER_OF_PROCESSORS={}",
            super::super::logical_processors()
        );
        assert_eq!(string(&g.image, block, true).unwrap(), first_key);
        assert_eq!(
            string(&g.image, block + 2 * (first_key.len() as u64 + 1), true).unwrap(),
            r"PATH=C:\test"
        );
        assert_eq!(g.call("FreeEnvironmentStringsW", &[block]), 1);
        let first = g.call("getenv", &[name]);
        assert_eq!(first, g.call("getenv", &[name]));
        assert_eq!(string(&g.image, first, false).unwrap(), r"C:\test");
        assert_eq!(g.call("SetEnvironmentVariableA", &[name, 0]), 1);
        assert_eq!(g.call("getenv", &[name]), 0);
        assert_eq!(
            g.call("WideCharToMultiByte", &[65001, 0, key, 0, 0, 0, 0, 0]),
            0
        );
        assert_eq!(g.call("GetLastError", &[]), 87);
    }

    #[test]
    fn crt_io_and_c_locale_use_guest_addresses() {
        let mut g = Guest::new();
        let out = g.image.base + 256;
        let f = g.call("__acrt_iob_func", &[1]);
        assert_eq!(
            g.call("_get_stream_buffer_pointers", &[f, out, out + 8, out + 16]),
            0
        );
        for i in 0..3 {
            let field = g.image.read64(out + i * 8).unwrap();
            assert!((f..f + 24).contains(&field));
            assert_eq!(g.image.read64(field), Ok(0));
        }
        let loc = g.call("localeconv", &[]);
        assert_eq!(
            string(&g.image, g.image.read64(loc).unwrap(), false).unwrap(),
            "."
        );
        let t = g.call("__pctype_func", &[]);
        assert_eq!(g.image.read64(t + 2 * 65).unwrap() & 0xffff, 0x181);
        assert_eq!(g.image.read64(t + 2 * 32).unwrap() & 0xffff, 0x48);
        assert!(Entry::runtime("../msvcp140.dll").is_err());
    }

    #[test]
    fn game_files_win32() {
        let mut g = Guest::new();
        let out = g.image.base + 256;
        let count = out + 64;
        let path = g.text(0, r"..\CONTENT", true);
        assert_eq!(g.call("GetFileAttributesW", &[path]), 16);
        let path = g.text(0, r"C:\content\.\DATA.Bin", true);
        assert_eq!(g.call("GetFileAttributesExW", &[path, 0, out]), 1);
        assert_eq!(get32(&g.image, out).unwrap(), 128);
        assert_eq!(get32(&g.image, out + 32).unwrap(), 10);
        assert_eq!(g.call("CreateFileW", &[path, WRITE, 1, 0, 3, 0]), u64::MAX);
        let h = g.call("CreateFileW", &[path, READ, 1, 0, 3, 0]);
        assert_ne!(h, u64::MAX);
        assert_eq!(g.call("GetFileInformationByHandleEx", &[h, 1, out, 23]), 0);
        assert_eq!(g.call("GetLastError", &[]), 122);
        assert_eq!(g.call("GetFileInformationByHandleEx", &[h, 1, out, 24]), 1);
        assert_eq!(g.image.read64(out + 8), Ok(10));
        assert_eq!(g.call("GetFileInformationByHandleEx", &[h, 0, out, 40]), 1);
        assert_eq!(get32(&g.image, out + 32).unwrap(), 128);
        assert_eq!(g.call("GetFileSize", &[h, count]), 10);
        assert_eq!(get32(&g.image, count).unwrap(), 0);
        assert_eq!(g.call("GetFileSizeEx", &[h, count]), 1);
        assert_eq!(g.image.read64(count).unwrap(), 10);
        assert_eq!(
            g.call("SetFilePointerEx", &[h, (-3i64) as u64, count, 2]),
            1
        );
        assert_eq!(g.image.read64(count).unwrap(), 7);
        assert_eq!(
            g.call("SetFilePointer", &[h, (-8i64) as u64, 0, 1]),
            u32::MAX as u64
        );
        assert_eq!(g.call("GetLastError", &[]), 131);
        assert_eq!(g.call("ReadFile", &[h, out, 10, count, 0]), 1);
        assert_eq!(get32(&g.image, count).unwrap(), 3);
        assert_eq!(&g.image.mem[256..259], b"789");
        assert_eq!(g.call("ReadFile", &[h, out, 10, count, 0]), 1);
        assert_eq!(get32(&g.image, count).unwrap(), 0);
        put32(&mut g.image, count, 1).unwrap();
        assert_eq!(g.call("SetFilePointer", &[h, 1, count, 0]), 1);
        assert_eq!(g.call("SetFilePointerEx", &[h, 0, count, 1]), 1);
        assert_eq!(g.image.read64(count).unwrap(), 0x100000001);
        assert_eq!(g.call("CloseHandle", &[h]), 1);
        assert_eq!(g.call("ReadFile", &[h, out, 1, count, 0]), 0);
        assert_eq!(g.call("GetLastError", &[]), 6);
        for name in [r"C:\Game.exe", r"C:\Ship\Title.EXE", "Title.exe"] {
            let path = g.text(0, name, false);
            let h = g.call("CreateFileA", &[path, READ, 1, 0, 3, 0]);
            assert_eq!(g.call("ReadFile", &[h, out, 10, count, 0]), 1);
            assert_eq!(get32(&g.image, count).unwrap(), 2);
            assert_eq!(&g.image.mem[256..258], b"MZ");
            assert_eq!(g.call("CloseHandle", &[h]), 1);
        }
    }

    #[test]
    fn detached_mapping_keeps_file_alive_and_checks_recycled_sections() {
        let mut g = Guest::new();
        let path = g.text(0, "../content/data.bin", false);
        let h = g.call("CreateFileA", &[path, READ, 1, 0, 3, 0]);
        let section = g.call("CreateFileMappingA", &[h, 0, 2, 0, 0, 0]);
        let mut cpu = Cpu::default();
        cpu.gpr[1] = section;
        cpu.gpr[2] = 4;
        cpu.gpr[4] = g.image.stack;
        g.image.put64(cpu.gpr[4] + 40, 0).unwrap();
        let valid = g
            .sys
            .file_job("MapViewOfFile", &g.image, &cpu)
            .unwrap()
            .unwrap();
        let stale = g
            .sys
            .file_job("MapViewOfFile", &g.image, &cpu)
            .unwrap()
            .unwrap();
        let done = std::thread::spawn(valid).join().unwrap();
        let base = done(&mut g.sys, &mut g.image, &cpu).unwrap().unwrap();
        assert_ne!(base, 0);
        assert_eq!(g.call("CloseHandle", &[section]), 1);
        assert_eq!(g.call("CreateFileMappingA", &[h, 0, 2, 0, 0, 0]), section);
        assert_eq!(g.call("CloseHandle", &[h]), 1);
        assert_eq!(stale()(&mut g.sys, &mut g.image, &cpu), Ok(Some(0)));
        assert_eq!(g.call("GetLastError", &[]), 6);
        assert_eq!(g.image.read64(base), Ok(u64::from_le_bytes(*b"01234567")));
        assert_eq!(g.image.read64(base + 8), Ok(0x3938));
        assert_eq!(g.call("UnmapViewOfFile", &[base]), 1);
        cpu.gpr[1] = u64::MAX;
        cpu.gpr[8] = 4;
        g.image.put64(cpu.gpr[4] + 40, 65536).unwrap();
        g.image.put64(cpu.gpr[4] + 48, 0).unwrap();
        let job = g
            .sys
            .file_job("CreateFileMappingA", &g.image, &cpu)
            .unwrap()
            .unwrap();
        let done = std::thread::spawn(job).join().unwrap();
        let shared = done(&mut g.sys, &mut g.image, &cpu).unwrap().unwrap();
        assert_ne!(shared, 0);
        let view = g.call("MapViewOfFile", &[shared, 2, 0, 0, 0]);
        assert_ne!(view, 0);
        assert_eq!(g.call("CloseHandle", &[shared]), 1);
        g.image.put64(view, 123).unwrap();
        assert_eq!(g.image.read64(view), Ok(123));
        assert_eq!(g.call("UnmapViewOfFile", &[view]), 1);
    }

    #[test]
    fn detached_open_seek_size_and_close_reuse() {
        let mut g = Guest::new();
        let path = g.text(0, "../content/data.bin", false);
        let mut cpu = Cpu::default();
        cpu.gpr[1] = path;
        cpu.gpr[2] = READ;
        cpu.gpr[8] = 1;
        cpu.gpr[4] = g.image.stack;
        g.image.put64(cpu.gpr[4] + 40, 3).unwrap();
        g.image.put64(cpu.gpr[4] + 48, 0).unwrap();
        let open = g
            .sys
            .file_job("CreateFileA", &g.image, &cpu)
            .unwrap()
            .unwrap();
        let install = std::thread::spawn(open).join().unwrap();
        let h = install(&mut g.sys, &mut g.image, &cpu).unwrap().unwrap();
        assert_ne!(h, u64::MAX);
        let out = g.image.base + 272;
        cpu.gpr[1] = h;
        cpu.gpr[2] = out;
        let job = g
            .sys
            .file_job("GetFileSizeEx", &g.image, &cpu)
            .unwrap()
            .unwrap();
        assert_eq!(job()(&mut g.sys, &mut g.image, &cpu), Ok(Some(1)));
        assert_eq!(g.image.read64(out), Ok(10));
        cpu.gpr[2] = (-3i64) as u64;
        cpu.gpr[8] = out;
        cpu.gpr[9] = 2;
        let job = g
            .sys
            .file_job("SetFilePointerEx", &g.image, &cpu)
            .unwrap()
            .unwrap();
        assert_eq!(job()(&mut g.sys, &mut g.image, &cpu), Ok(Some(1)));
        assert_eq!(g.image.read64(out), Ok(7));
        cpu.gpr[2] = out + 16;
        cpu.gpr[8] = 3;
        cpu.gpr[9] = out;
        g.image.put64(cpu.gpr[4] + 40, 0).unwrap();
        let job = g.sys.file_job("ReadFile", &g.image, &cpu).unwrap().unwrap();
        assert_eq!(g.call("CloseHandle", &[h]), 1);
        assert_eq!(g.call("CreateFileA", &[path, READ, 1, 0, 3, 0]), h);
        let done = std::thread::spawn(job).join().unwrap();
        assert_eq!(done(&mut g.sys, &mut g.image, &cpu), Ok(Some(0)));
        assert_eq!(g.call("GetLastError", &[]), 6);
        assert_eq!(g.call("SetFilePointer", &[h, 0, 0, 1]), 0);
        assert_eq!(g.image.read64(out + 16), Ok(0));
    }

    #[test]
    fn mounted_read_revalidates_position_after_releasing_the_world_lock() {
        let mut g = Guest::new();
        let path = g.text(0, "../content/data.bin", false);
        let handle = g.call("CreateFileA", &[path, READ, 1, 0, 3, 0]);
        let mut cpu = Cpu::default();
        cpu.gpr[1] = handle;
        cpu.gpr[2] = g.image.base + 256;
        cpu.gpr[4] = g.image.stack;
        cpu.gpr[8] = 3;
        cpu.gpr[9] = g.image.base + 272;
        for (seek, expected) in [(false, b"012"), (true, b"567")] {
            g.image.put64(cpu.gpr[4] + 40, 0).unwrap();
            let request = g.sys.host_io(&g.image, &cpu).unwrap();
            let read = std::thread::spawn(move || request.run());
            if seek {
                assert_eq!(g.call("SetFilePointer", &[handle, 5, 0, 0]), 5);
            }
            let done = read
                .join()
                .unwrap()
                .finish("ReadFile", &mut g.sys, &mut g.image, &cpu)
                .unwrap();
            if seek {
                assert_eq!(done, None);
                let job = g.sys.file_job("ReadFile", &g.image, &cpu).unwrap().unwrap();
                assert_eq!(job()(&mut g.sys, &mut g.image, &cpu), Ok(Some(1)));
            } else {
                assert_eq!(done, Some(1));
            }
            assert_eq!(&g.image.mem[256..259], expected);
            assert_eq!(get32(&g.image, cpu.gpr[9]).unwrap(), 3);
        }
    }

    #[test]
    fn game_reads_complete_with_offset_and_event() {
        let mut g = Guest::new();
        let path = g.text(0, "../content/data.bin", false);
        let h = g.call(
            "CreateFileA",
            &[path, READ, 1, 0, 3, FILE_FLAG_OVERLAPPED as u64],
        );
        let event = g.call("CreateEventW", &[0, 0, 0, 0]);
        let out = g.image.base + 256;
        let ov = out + 32;
        let size = ov + 32;
        g.image.put64(ov + 16, 4).unwrap();
        g.image.put64(ov + 24, event).unwrap();
        assert_eq!(g.call("ReadFile", &[h, out, 5, 0, ov]), 1);
        assert_eq!(&g.image.mem[256..261], b"45678");
        assert_eq!(g.image.read64(ov + 16).unwrap(), 4);
        assert_eq!(g.call("WaitForSingleObject", &[event, 0]), 0);
        assert_eq!(g.call("GetOverlappedResult", &[h, ov, size, 0]), 1);
        assert_eq!(get32(&g.image, size).unwrap(), 5);
        assert_eq!(g.call("SetFilePointer", &[h, 0, 0, 1]), 0);
        g.image.put64(ov + 16, 10).unwrap();
        assert_eq!(g.call("ReadFile", &[h, out, 1, 0, ov]), 0);
        assert_eq!(g.call("GetLastError", &[]), 38);
        assert_eq!(g.call("GetOverlappedResultEx", &[h, ov, size, 0, 0]), 0);
        assert_eq!(get32(&g.image, size).unwrap(), 0);
        assert_eq!(g.call("CloseHandle", &[h]), 1);
        assert_eq!(g.call("CloseHandle", &[event]), 1);
    }

    #[test]
    fn text_streams_normalize_crlf_at_cache_edges() {
        let mut g = Guest::new();
        let root = g.dir.join("Game/Content");
        let mut data = vec![b'A'; 8191];
        data.extend_from_slice(b"\r\nB\rC\nD\x1aE\n");
        fs::write(root.join("lines.txt"), data).unwrap();
        let name = g.text(0, r"..\Content\lines.txt", true);
        let mode = g.text(128, "rt", true);
        let out = g.image.stack - 16384;
        let f = g.call("_wfsopen", &[name, mode, 0x10]);
        assert_ne!(f, 0);
        assert_eq!(g.call("_wfopen_s", &[out, name, mode]), 13);
        assert_eq!(g.image.read64(out).unwrap(), 0);
        assert_eq!(g.call("fgets", &[out, 9000, f]), out);
        assert_eq!(g.call("_ftelli64", &[f]), 8193);
        assert_eq!(get32(&g.image, out + 8189).unwrap(), 0x000a4141);
        assert_eq!(g.call("fgets", &[out, 3, f]), out);
        assert_eq!(string(&g.image, out, false).unwrap(), "B\r");
        assert_eq!(g.call("fgetc", &[f]), b'C' as u64);
        assert_eq!(g.call("getc", &[f]), 10);
        assert_eq!(g.call("fgets", &[out, 3, f]), out);
        assert_eq!(string(&g.image, out, false).unwrap(), "D");
        assert_eq!(g.call("feof", &[f]), 1);
        assert_eq!(g.call("getc", &[f]), u32::MAX as u64);
        assert_eq!(g.call("rewind", &[f]), 0);
        assert_eq!(g.call("feof", &[f]), 0);
        assert_eq!(g.call("getc", &[f]), b'A' as u64);
        assert_eq!(g.call("fputc", &[1, f]), u32::MAX as u64);
        assert_eq!(g.call("ferror", &[f]), 1);
        assert_eq!(g.call("clearerr", &[f]), 0);
        assert_eq!(g.call("ferror", &[f]), 0);
        assert_eq!(g.call("fclose", &[f]), 0);
        assert_eq!(g.call("_wfopen_s", &[out, name, mode]), 0);
        let f = g.image.read64(out).unwrap();
        assert_eq!(g.call("fclose", &[f]), 0);
    }

    #[test]
    fn stdout_and_stderr_do_not_consume_temporary_storage() {
        let mut g = Guest::new();
        let fmt = g.text(0, "line\n", false);
        let chunk = 65536;
        let data = g.image.stack - chunk;
        let p = g.image.writable(data, chunk as usize).unwrap();
        g.image.mem[p..p + chunk as usize].fill(b'x');
        for fd in [1, 2] {
            let stream = g.call("__acrt_iob_func", &[fd]);
            assert_ne!(stream, 0);
            for _ in 0..=MAX_TEMP as u64 / chunk {
                assert_eq!(g.call("fwrite", &[data, 1, chunk, stream]), chunk);
            }
            assert_eq!(
                g.call("__stdio_common_vfprintf", &[0, stream, fmt, 0, 0]),
                5
            );
            assert_eq!(g.call("fflush", &[stream]), 0);
            assert_eq!(g.call("ferror", &[stream]), 0);
            assert_eq!(g.call("_ftelli64", &[stream]), MAX_TEMP as u64 + chunk + 6);
        }
        assert_eq!(g.call("_dup2", &[2, 7]), 0);
        assert_eq!(g.call("_close", &[2]), 0);
        assert_eq!(g.call("_write", &[7, fmt, 5]), 5);
        assert_eq!(g.sys.files.bytes, 0);
        assert!(g.sys.files.files.is_empty());
    }

    #[test]
    fn redirected_vfprintf_obeys_quota_and_reports_crt_errors() {
        let mut g = Guest::new();
        let name = g.text(0, "report.log", false);
        let fmt = g.text(128, "line\n", false);
        let fd = g.call("_open", &[name, 0x4102, 0x180]);
        assert_eq!(g.call("_dup2", &[fd, 1]), 0);
        assert_eq!(g.call("_close", &[fd]), 0);
        let out = g.call("__acrt_iob_func", &[1]);
        let err = g.call("__acrt_iob_func", &[2]);
        let print = "__stdio_common_vfprintf";
        assert_eq!(g.call("_fseeki64", &[out, MAX_TEMP as u64 - 6, 0]), 0);
        assert_eq!(g.call(print, &[0, out, fmt, 0, 0]), 5);
        assert_eq!(g.sys.files.bytes, MAX_TEMP);
        let file = g.sys.files.files.values().next().unwrap();
        assert_eq!(&file[MAX_TEMP - 6..], b"line\r\n");
        assert_eq!(g.call(print, &[0, out, fmt, 0, 0]), u32::MAX as u64);
        assert_eq!(get32(&g.image, g.image.teb + 0x6050).unwrap(), 28);
        assert_eq!(g.call("ferror", &[out]), 1);
        assert_eq!(g.call("_ftelli64", &[out]), MAX_TEMP as u64);
        assert_eq!(g.call(print, &[0, err, fmt, 0, 0]), 5);
        assert_eq!(g.call("ferror", &[err]), 0);
        assert_eq!(g.call("rewind", &[out]), 0);
        assert_eq!(g.call("ferror", &[out]), 0);
        assert_eq!(g.call(print, &[0, out, fmt, 0, 0]), 5);
        assert_eq!(g.sys.files.bytes, MAX_TEMP);
    }

    #[test]
    fn descriptors_share_offsets_and_never_write_to_disk() {
        let mut g = Guest::new();
        let name = g.text(0, r"..\Content\report.log", false);
        let data = g.text(128, "line\n", false);
        let dst = g.image.stack - 4096;
        let fd = g.call("_open", &[name, 0x4102, 0x180]);
        assert_eq!(fd, 3);
        assert_eq!(g.call("_dup2", &[fd, 1]), 0);
        assert_eq!(g.call("_write", &[1, data, 5]), 5);
        assert_eq!(g.call("_lseeki64", &[fd, 0, 1]), 6);
        assert_eq!(g.call("_close", &[fd]), 0);
        let stdout = g.call("__acrt_iob_func", &[1]);
        assert_eq!(g.call("_fileno", &[stdout]), 1);
        assert_eq!(g.call("fputc", &[b'X' as u64, stdout]), b'X' as u64);
        assert_eq!(g.call("fputs", &[data, stdout]), 0);
        assert_eq!(g.call("_close", &[1]), 0);
        assert_eq!(g.call("_open", &[name, 0x501, 0x180]), u32::MAX as u64);
        assert_eq!(get32(&g.image, g.image.teb + 0x6050).unwrap(), 17);
        let fd = g.call("_open", &[name, 0x800a]);
        assert_eq!(g.call("_lseeki64", &[fd, 0, 0]), 0);
        assert_eq!(g.call("_write", &[fd, data, 1]), 1);
        assert_eq!(g.call("_lseeki64", &[fd, 0, 0]), 0);
        assert_eq!(g.call("_read", &[fd, dst, 32]), 14);
        let p = g.image.offset(dst, 14).unwrap();
        assert_eq!(&g.image.mem[p..p + 14], b"line\r\nXline\r\nl");
        assert_eq!(g.call("_lseeki64", &[fd, u64::MAX, 0]), u64::MAX);
        assert_eq!(g.call("_close", &[fd]), 0);
        assert_eq!(g.call("_read", &[fd, dst, 1]), u32::MAX as u64);
        assert_eq!(get32(&g.image, g.image.teb + 0x6050).unwrap(), 9);
        assert!(!g.dir.join("Game/Content/report.log").exists());
    }

    #[test]
    fn crt_partial_reads_and_memory_only_writes() {
        let mut g = Guest::new();
        let path = g.text(0, "../content/data.bin", true);
        let mode = g.text(128, "rb", true);
        let out = g.image.base + 256;
        assert_eq!(g.call("_wfopen_s", &[out, path, mode]), 0);
        let f = g.image.read64(out).unwrap();
        assert_eq!(g.call("fread", &[out, 4, 3, f]), 2);
        assert_eq!(&g.image.mem[256..266], b"0123456789");
        assert_eq!(g.call("feof", &[f]), 1);
        assert_eq!(g.call("_ftelli64", &[f]), 10);
        assert_eq!(g.call("_fseeki64", &[f, (-4i64) as u64, 2]), 0);
        assert_eq!(g.call("feof", &[f]), 0);
        assert_eq!(g.call("fread_s", &[out, 2, 1, 2, f]), 2);
        let fd = g.call("_fileno", &[f]);
        assert_eq!(g.call("_read", &[fd, out + 2, 2]), 2);
        assert_eq!(&g.image.mem[256..260], b"6789");
        assert_eq!(g.call("fclose", &[f]), 0);
        let mode = g.text(128, "wb+", true);
        assert_eq!(g.call("_wfopen", &[path, mode]), 0);
        let path = g.text(0, r"C:\Users\Player\Documents\log", true);
        let f = g.call("_wfopen", &[path, mode]);
        assert_ne!(f, 0);
        assert_eq!(g.call("fwrite", &[out, 2, 2, f]), 2);
        assert_eq!(g.call("fclose", &[f]), 0);
        let h = g.call("CreateFileW", &[path, READ, 1, 0, 3, 0]);
        assert_eq!(g.call("ReadFile", &[h, out + 4, 4, out + 16, 0]), 1);
        assert_eq!(&g.image.mem[260..264], b"6789");
        assert_eq!(
            fs::read(g.dir.join("Game/Content/Data.bin")).unwrap(),
            b"0123456789"
        );
        assert!(!g.dir.join("Game/Users").exists());
    }

    #[test]
    fn program_data_is_a_separate_read_only_mount() {
        let mut g = Guest::new();
        let dir = g.dir.join("Shared");
        let sibling = g.dir.join("Game/ProgramData/Vendor/Runtime/1.2");
        fs::create_dir_all(&sibling).unwrap();
        fs::write(sibling.join("Core.dll"), b"wrong").unwrap();
        let path = r"C:\ProgramData\Vendor\Runtime\1.2\Core.dll";
        assert!(g.sys.files.library(path).unwrap().is_none());
        let folder = dir.join("Vendor/Runtime/1.2");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("Core.dll"), b"runtime").unwrap();
        let link = dir.join("Escape");
        std::os::unix::fs::symlink(&sibling, &link).unwrap();
        let mount = g.sys.files.mount.as_mut().unwrap();
        assert!(mount.set_program_data(&link).is_err());
        mount.set_program_data(&dir).unwrap();
        assert!(mount.open(r"c:\programdata\..\ship").is_err());
        assert!(mount.open(r"c:\programdata\escape\core.dll").is_err());
        let out = g.image.stack - 4096;
        for (pattern, expected) in [
            (r"C:\ProgramData", "ProgramData"),
            (r"C:\ProgramData\Vendor\Runtime\*", "1.2"),
        ] {
            let s = g.text(0, pattern, false);
            let h = g.call("FindFirstFileExA", &[s, 1, out, 1, 0, 0]);
            assert_ne!(h, u64::MAX);
            assert_eq!(string(&g.image, out + 44, false).unwrap(), expected);
            assert_eq!(g.call("FindClose", &[h]), 1);
        }
        assert_eq!(
            g.sys.files.library(path).unwrap().unwrap().1[..],
            b"runtime"[..]
        );
        let s = g.text(0, path, true);
        assert_eq!(g.call("CreateFileW", &[s, WRITE, 0, 0, 3, 0, 0]), u64::MAX);
        assert_eq!(fs::read(folder.join("Core.dll")).unwrap(), b"runtime");
    }

    #[test]
    fn dll_search_preserves_application_priority_and_working_directory() {
        let mut g = Guest::new();
        let root = g.dir.join("Game");
        fs::write(root.join("Content/Plugin.dll"), b"extra").unwrap();
        fs::write(root.join("Content/Other.dll"), b"second").unwrap();
        fs::write(root.join("Ship/Other.dll"), b"app").unwrap();
        g.sys.files.mount = Some(Mount::new(&root, EXE).unwrap());
        assert!(g.sys.files.library("Plugin.dll").unwrap().is_none());
        let dir = g.text(0, r"..\Content", true);
        let out = g.image.base + 256;
        assert_eq!(g.call("SetDllDirectoryW", &[dir]), 1);
        assert_eq!(g.call("GetDllDirectoryA", &[32, out]), 10);
        assert_eq!(string(&g.image, out, false).unwrap(), r"C:\Content");
        assert_eq!(
            g.sys.files.library("Plugin.dll").unwrap().unwrap().1[..],
            b"extra"[..]
        );
        assert_eq!(
            g.sys.files.library("Other.dll").unwrap().unwrap().1[..],
            b"app"[..]
        );
        assert_eq!(g.call("SetDllDirectoryW", &[0]), 1);
        assert_eq!(g.call("GetDllDirectoryW", &[32, out]), 0);
        assert_eq!(g.sys.files.directory(), r"C:\Ship");
    }

    #[test]
    fn reject_non_game_paths_and_links() {
        let mut g = Guest::new();
        let root = g.dir.join("Game");
        fs::write(g.dir.join("outside"), b"private").unwrap();
        symlink("../outside", root.join("secret")).unwrap();
        symlink("..", root.join("up")).unwrap();
        if let Err(e) = fs::hard_link(g.dir.join("outside"), root.join("also")) {
            assert!(
                cfg!(target_os = "android") && e.kind() == io::ErrorKind::PermissionDenied,
                "{e}"
            );
            assert!(!root.join("also").exists());
        }
        fs::create_dir(root.join("users")).unwrap();
        fs::write(root.join("users/hidden"), b"private").unwrap();
        for name in [
            "../outside",
            "../secret",
            "../up/outside",
            "../also",
            "../users/hidden",
            r"\\network\unc",
            r"D:\outside",
            r"content/data.bin:stream",
            r"C:\..\..\outside",
        ] {
            let path = g.text(0, name, false);
            assert_eq!(g.call("CreateFileA", &[path, READ, 1, 0, 3, 0]), u64::MAX);
        }
        for bad in [
            "/absolute.exe",
            "../outside.exe",
            "C:/bad.exe",
            "up/Title.exe",
            "",
        ] {
            assert!(Mount::new(&root, bad).is_err());
        }
        symlink("Game", g.dir.join("redirect")).unwrap();
        assert!(Mount::new(&g.dir.join("redirect"), EXE).is_err());
    }

    // Asking about a file does not open it, and says what opening it would.
    #[test]
    fn files_look_from_outside_as_they_do_open() {
        use std::os::unix::fs::PermissionsExt;
        use std::time::{Duration, UNIX_EPOCH};
        let mut g = Guest::new();
        let root = g.dir.join("Game");
        let shared = g.dir.join("Shared");
        fs::create_dir_all(shared.join("Vendor")).unwrap();
        fs::write(shared.join("Vendor/Notes.txt"), b"notes").unwrap();
        fs::create_dir(root.join("users")).unwrap();
        fs::write(root.join("users/hidden"), b"private").unwrap();
        let folder = root.join("Content");
        let data = fs::File::options()
            .write(true)
            .open(folder.join("Data.bin"))
            .unwrap();
        data.set_modified(UNIX_EPOCH + Duration::new(1_600_000_000, 123_456_789))
            .unwrap();
        symlink("Data.bin", folder.join("link")).unwrap();
        symlink("nowhere", folder.join("broken")).unwrap();
        symlink("Content", root.join("way")).unwrap();
        fs::write(folder.join("Twin"), b"two names").unwrap();
        // Android does not let an application make one.
        let _ = fs::hard_link(folder.join("Twin"), folder.join("also"));
        let pipe = std::ffi::CString::new(folder.join("pipe").to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
        fs::write(folder.join("Closed"), b"unreadable").unwrap();
        fs::set_permissions(folder.join("Closed"), PermissionsExt::from_mode(0o200)).unwrap();
        fs::create_dir(folder.join("Sealed")).unwrap();
        fs::write(folder.join("Sealed/inside"), b"unreachable").unwrap();
        fs::set_permissions(folder.join("Sealed"), PermissionsExt::from_mode(0o000)).unwrap();

        let mount = g.sys.files.mount.as_mut().unwrap();
        let compare = |mount: &Mount, path: &str| {
            // Neither profits from the names that the other found.
            let [mut a, b] = [(); 2].map(|_| mount.child(String::new()).unwrap());
            let mut last = None;
            for _ in 0..2 {
                let open = a.open(path).map(|e| Facts {
                    directory: e.directory,
                    size: e.size,
                    modified: e.modified,
                });
                let seen = b.stat(path);
                match (&open, &seen) {
                    (Ok(open), Ok(seen)) => assert_eq!(open, seen, "{path}"),
                    (Err(open), Err(seen)) => {
                        assert_eq!(open.kind(), seen.kind(), "{path}: {open} {seen}")
                    }
                    _ => panic!("{path}: {open:?} {seen:?}", open = open.is_ok()),
                }
                last = seen.ok();
            }
            last
        };
        let seen = |path: &str| compare(mount, path);
        assert_eq!(seen(r"c:\programdata"), None);
        assert_eq!(seen(r"c:\programdata\vendor"), None);
        let file = Facts {
            directory: false,
            size: 10,
            modified: 132_444_736_001_234_567,
        };
        for name in ["data.bin", "Data.bin", "DATA.BIN"] {
            assert_eq!(seen(&format!(r"c:\content\{name}")), Some(file), "{name}");
        }
        assert!(seen(r"c:\content").is_some_and(|f| f.directory && f.size == 0));
        for path in [
            r"c:\content\missing",
            r"c:\missing\data.bin",
            r"c:\content\data.bin\more",
            r"c:\content\link",
            r"c:\content\broken",
            r"c:\way",
            r"c:\way\data.bin",
            r"c:\content\pipe",
            r"c:\content\..\content",
            r"c:\users",
            r"c:\users\hidden",
            r"c:\windows",
            r"c:",
            r"d:\content",
        ] {
            assert_eq!(seen(path), None, "{path}");
        }
        // They depend on who runs the test and on the system.
        for path in [
            r"c:\content\closed",
            r"c:\content\sealed",
            r"c:\content\sealed\inside",
            r"c:\content\twin",
            r"c:\content\also",
        ] {
            seen(path);
        }
        mount.set_program_data(&shared).unwrap();
        let seen = |path: &str| compare(mount, path);
        assert!(seen(r"c:\programdata").is_some_and(|f| f.directory && f.modified == 0));
        assert!(seen(r"c:\programdata\vendor").is_some_and(|f| f.directory && f.modified != 0));
        assert!(seen(r"c:\programdata\vendor\notes.TXT").is_some_and(|f| f.size == 5));
        assert_eq!(seen(r"c:\programdata\other"), None);
        fs::set_permissions(folder.join("Sealed"), PermissionsExt::from_mode(0o700)).unwrap();

        let out = g.image.stack - 4096;
        let expected: Vec<u8> = [0x80u32, 0, 0, 0, 0]
            .into_iter()
            .chain([file.modified as u32, (file.modified >> 32) as u32, 0, 10])
            .flat_map(u32::to_le_bytes)
            .collect();
        let name = g.text(0, r"..\CONTENT\data.BIN", true);
        assert_eq!(g.call("GetFileAttributesExW", &[name, 0, out]), 1);
        let at = g.image.offset(out, 36).unwrap();
        assert_eq!(g.image.mem[at..at + 36], expected);
        assert_eq!(g.call("GetFileAttributesW", &[name]), 0x80);
        assert_eq!(g.call("PathFileExistsW", &[name]), 1);
        for (name, code) in [
            (r"..\Content\missing", 2),
            (r"..\Missing\data.bin", 2),
            (r"..\Content\data.bin\more", 3),
            (r"..\Content\link", 5),
            (r"..\Content\pipe", 5),
        ] {
            let name = g.text(0, name, true);
            assert_eq!(g.call("GetFileAttributesW", &[name]), u32::MAX.into());
            assert_eq!(g.call("GetLastError", &[]), code);
            assert_eq!(g.call("GetFileAttributesExW", &[name, 0, out]), 0);
            assert_eq!(g.call("GetLastError", &[]), code);
        }
    }

    #[test]
    fn mounted_process_paths_and_arguments() {
        let mut g = Guest::new();
        let exe = r"C:\Ship\Title.EXE";
        let mem = g.image.stack - 4096;
        let pos = (mem - g.image.base) as usize;
        assert_eq!(
            g.call("GetModuleFileNameW", &[0, mem, 128]),
            exe.len() as u64
        );
        assert_eq!(string(&g.image, mem, true).unwrap(), exe);
        assert_eq!(g.call("GetModuleHandleW", &[mem]), g.image.base);
        assert_eq!(g.call("GetModuleFileNameA", &[0, mem, 5]), 5);
        assert_eq!(string(&g.image, mem, false).unwrap(), r"C:\S");
        assert_eq!(g.call("GetLastError", &[]), 122);
        assert_eq!(g.call("GetCurrentDirectoryW", &[0, 0]), 8);
        assert_eq!(g.call("GetCurrentDirectoryA", &[128, mem]), 7);
        assert_eq!(string(&g.image, mem, false).unwrap(), r"C:\Ship");
        let path = g.text(pos, "../Content/data.bin", true);
        assert_eq!(
            g.call("GetFullPathNameW", &[path, 128, mem + 512, mem + 800]),
            19
        );
        assert_eq!(
            string(&g.image, mem + 512, true).unwrap(),
            r"C:\Content\data.bin"
        );
        assert_eq!(
            string(&g.image, g.image.read64(mem + 800).unwrap(), true).unwrap(),
            "data.bin"
        );
        let dir = g.text(pos, "../Content", true);
        assert_eq!(g.call("SetCurrentDirectoryW", &[dir]), 1);
        let path = g.text(pos, "data.bin", false);
        assert_eq!(g.call("GetFileAttributesA", &[path]), 128);
        let prev = g.text(pos, "..", false);
        assert_eq!(g.call("SetCurrentDirectoryA", &[prev]), 1);
        assert_eq!(g.call("GetCurrentDirectoryA", &[128, mem]), 3);
        assert_eq!(string(&g.image, mem, false).unwrap(), r"C:\");
        g.sys.launch.set_tail(r#"-mode "two words" """#.into());
        let cmd = g.call("GetCommandLineW", &[]);
        assert_eq!(cmd, g.call("GetCommandLineW", &[]));
        assert_eq!(
            string(&g.image, cmd, true).unwrap(),
            format!(r#"{exe} -mode "two words" """#)
        );
        let vector = g.call("CommandLineToArgvW", &[cmd, mem]);
        assert_eq!(get32(&g.image, mem).unwrap(), 4);
        let argv = g.call("__p___argv", &[]);
        let list = g.image.read64(argv).unwrap();
        for (i, arg) in [exe, "-mode", "two words", ""].iter().enumerate() {
            for (table, wide) in [(vector, true), (list, false)] {
                let ptr = g.image.read64(table + 8 * i as u64).unwrap();
                assert_eq!(string(&g.image, ptr, wide).unwrap(), *arg);
            }
        }
        assert_eq!(g.image.read64(list + 32).unwrap(), 0);
        assert_eq!(g.call("LocalFree", &[vector]), 0);
    }
}
