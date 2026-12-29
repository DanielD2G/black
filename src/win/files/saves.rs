//! Keeps on disk the files that a guest writes. They still live in memory
//! while the program runs: closing, moving or deleting one queues its final
//! state, and `writer` puts it on disk from a thread of its own.
//!
//! BLACK_SAVE_DIR is a folder of Black for one game, laid out like this:
//!
//! - `backups/`: every file as it was before Black changed it.
//! - `staged/`, `journal`: a group of changes on its way to disk.
//! - `user.reg`: the registry of the user, which no prefix gets back.
//! - `files/`: with BLACK_SAVE_SHARED=0 or without BLACK_USER_FILES, the user
//!   folder, ProgramData and what the game writes next to itself. Its first
//!   copy comes from BLACK_USER_FILES.
//!
//! Otherwise the files are those of the prefix that holds BLACK_USER_FILES and
//! of the installed game, which Proton uses as well.
mod writer;
use super::blob::now;
use super::*;
use std::cell::RefCell;
#[cfg(any(black_steam, test))]
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
pub(in crate::win) use writer::Link;
pub(crate) use writer::settle;
use writer::{Change, State};

const MAX_DEPTH: usize = 32;
const MAX_FILES: usize = 65536;
const MAX_FOLDERS: usize = 8192;
/// How long the bytes of a file that stays open must rest before they are
/// saved, in 100 ns units: after a flush, without one, and at most.
pub(in crate::win) const REST: [u64; 3] = [10_000_000, 50_000_000, 600_000_000];
const USER: &str = r"c:\users\player";

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(super) enum Place {
    Home,
    Public,
    Data,
    Game,
    /// The notes of Black itself.
    Own,
}

impl Place {
    const ALL: [Self; 5] = [Self::Home, Self::Public, Self::Data, Self::Game, Self::Own];

    fn name(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Public => "public",
            Self::Data => "programdata",
            Self::Game => "game",
            Self::Own => "own",
        }
    }

    fn guest(self) -> &'static str {
        match self {
            Self::Home => USER,
            Self::Public => r"c:\users\public",
            Self::Data => r"c:\programdata",
            Self::Game | Self::Own => "c:",
        }
    }
}

/// Where a guest path is kept, if it is. Temporary files and logs are not.
fn place(path: &str) -> Option<(Place, &str)> {
    let below = |dir: &str| path.strip_prefix(dir)?.strip_prefix('\\');
    let (place, rest) = [Place::Home, Place::Public, Place::Data]
        .into_iter()
        .find_map(|p| Some((p, below(p.guest())?)))
        .or_else(|| {
            let rest = below("c:")?;
            let first = rest.split('\\').next()?;
            (!content::reserved(first)).then_some((Place::Game, rest))
        })?;
    let temp = rest
        .strip_prefix(r"appdata\local\temp")
        .is_some_and(|r| r.is_empty() || r.starts_with('\\'));
    let valid = |part: &str| content::component(part) && !part.contains(char::is_control);
    (!(place == Place::Home && temp) && !rest.ends_with(".log") && rest.split('\\').all(valid))
        .then_some((place, rest))
}

/// A file on disk that nobody has opened yet.
#[derive(Clone)]
struct Stored {
    path: PathBuf,
    size: u64,
    modified: u64,
}

#[derive(Default, Clone)]
pub(super) struct Index {
    stored: BTreeMap<String, Stored>,
    /// What the game deleted and the mount shows, or may still show.
    gone: BTreeSet<String>,
}

impl Index {
    pub(super) fn covers(&self, path: &str) -> bool {
        self.stored.contains_key(path) || self.hides(path)
    }

    /// Whether the game deleted that, or a file or folder above it. What it put
    /// there since then is known, so the mount has nothing to say about it.
    fn hides(&self, path: &str) -> bool {
        let above = path.match_indices('\\').map(|(end, _)| &path[..end]);
        !self.gone.is_empty() && above.chain([path]).any(|p| self.gone.contains(p))
    }
}

pub(in crate::win) struct Saves {
    link: Arc<Link>,
    index: Arc<Index>,
    /// The last part of each path as the disk spells it.
    names: BTreeMap<String, String>,
    /// Whole paths as the guest typed them, for the files it may create.
    typed: RefCell<BTreeMap<String, String>>,
}

impl Saves {
    fn spelling(&self, path: &str) -> Option<String> {
        self.names.get(path).cloned().or_else(|| {
            let typed = self.typed.borrow();
            Some(typed.get(path)?.rsplit('\\').next()?.to_owned())
        })
    }

    /// The path below its root, spelled as it is or will be on disk.
    fn relative(&mut self, path: &str, place: Place) -> String {
        let start = place.guest().len() + 1;
        let typed = self.typed.borrow().get(path).cloned();
        let typed = typed.as_deref().unwrap_or(path);
        let mut out = String::with_capacity(path.len() - start);
        let ends = path[start..]
            .match_indices('\\')
            .map(|(i, _)| start + i)
            .chain([path.len()]);
        let mut from = start;
        for end in ends {
            let name = self
                .names
                .entry(path[..end].to_owned())
                .or_insert_with(|| typed[from..end].to_owned());
            if !out.is_empty() {
                out.push('/');
            }
            out.push_str(name);
            from = end + 1;
        }
        out
    }

    /// Whether the mount shows the folder that the changes go to. It is some way
    /// behind the guest, so what goes away can still appear there for a while.
    fn late(&self, path: &str) -> bool {
        self.link.shared() && matches!(place(path), Some((Place::Game | Place::Data, _)))
    }

    fn send(&mut self, path: &str, state: State) {
        if let Some((place, _)) = place(path) {
            let relative = self.relative(path, place);
            self.link.send(Change {
                place,
                relative,
                state,
            });
        }
    }
}

pub(super) fn filetime(meta: &fs::Metadata) -> u64 {
    ((meta.mtime() as i128 + 11_644_473_600) * 10_000_000 + meta.mtime_nsec() as i128 / 100)
        .clamp(0, u64::MAX as i128) as u64
}

impl Local {
    /// Remember how the guest spelled a path that it may be about to create.
    pub(in crate::win) fn note(&self, name: &str) {
        let Some(saves) = &self.saves else { return };
        let Ok(full) = paths::full(self.directory(), name) else {
            return;
        };
        let key = paths::key(full.clone());
        if key != full && place(&key).is_some() {
            let mut typed = saves.typed.borrow_mut();
            if typed.len() >= 4096 {
                typed.clear();
            }
            typed.insert(key, full);
        }
    }

    pub(in crate::win) fn spelling(&self, path: &str) -> Option<String> {
        self.saves.as_ref()?.spelling(path)
    }

    pub(super) fn index(&self) -> Option<Arc<Index>> {
        Some(self.saves.as_ref()?.index.clone())
    }

    pub(super) fn stored(&self, path: &str) -> bool {
        self.saves.as_ref().is_some_and(|s| s.index.covers(path))
    }

    pub(in crate::win) fn gone(&self, path: &str) -> bool {
        self.saves.as_ref().is_some_and(|s| s.index.hides(path))
    }

    pub(in crate::win) fn deleted_in(&self, folder: &str) -> impl Iterator<Item = &str> {
        self.saves
            .iter()
            .flat_map(|s| &s.index.gone)
            .filter_map(move |path| {
                let (parent, name) = path.rsplit_once('\\')?;
                (parent == folder).then_some(name)
            })
    }

    /// Files on disk that are not in memory: path, size and time.
    pub(in crate::win) fn unopened(&self) -> impl Iterator<Item = (&str, u64, u64)> {
        self.saves
            .iter()
            .flat_map(|s| &s.index.stored)
            .map(|(path, file)| (path.as_str(), file.size, file.modified))
    }

    pub(super) fn stored_time(&self, path: &str) -> Option<u64> {
        Some(self.saves.as_ref()?.index.stored.get(path)?.modified)
    }

    pub(super) fn storage(&self) -> Option<(u64, u64)> {
        Some(self.saves.as_ref()?.link.space())
    }

    /// Whether the disk has no room left for what the guest wants to save.
    pub(super) fn full(&self, path: &str) -> bool {
        self.saves
            .as_ref()
            .is_some_and(|s| place(path).is_some() && s.link.full())
    }

    /// See a file on disk without bringing it into memory.
    pub(super) fn peek(&self, path: &str) -> Option<io::Result<Data>> {
        let file = self.saves.as_ref()?.index.stored.get(path)?;
        Some(Entry::host(&file.path).map(Data::Installed))
    }

    /// Bring a file into memory. One that does not fit can only be read.
    pub(super) fn load(&mut self, path: &str) -> Option<io::Result<Data>> {
        let file = self.saves.as_ref()?.index.stored.get(path)?.clone();
        if !self.room(file.size) {
            return self.peek(path);
        }
        let bytes = match Entry::host(&file.path).and_then(|e| {
            let mut bytes = vec![0; e.size];
            e.read(0, &mut bytes)?;
            Ok(bytes)
        }) {
            Ok(bytes) if bytes.len() <= MAX_TEMP - self.bytes => bytes,
            Ok(_) => return self.peek(path),
            Err(e) => return Some(Err(e)),
        };
        self.bytes += bytes.len();
        self.files
            .insert(path.to_owned(), Blob::saved(bytes, file.modified));
        let saves = self.saves.as_mut()?;
        Arc::make_mut(&mut saves.index).stored.remove(path);
        Some(Ok(Data::Temp(path.to_owned())))
    }

    /// Make room for another file, returning to disk those that nobody uses.
    pub(super) fn room(&mut self, size: u64) -> bool {
        let fits = |local: &Self| {
            local.files.len() < MAX_TEMP_FILES && size <= (MAX_TEMP - local.bytes) as u64
        };
        if fits(self) {
            return true;
        }
        let Some(link) = self.saves.as_ref().map(|s| s.link.clone()) else {
            return false;
        };
        if size > MAX_TEMP as u64 || !link.flush() {
            return false;
        }
        let idle: Vec<_> = self
            .files
            .iter()
            .filter(|(path, blob)| blob.changed.is_none() && !self.in_use(path))
            .filter_map(|(path, _)| Some((path.clone(), place(path)?.0)))
            .collect();
        for (key, place) in idle {
            let saves = self.saves.as_mut().unwrap();
            let path = link.path(place, &saves.relative(&key, place));
            let Some((path, meta)) = path.and_then(|p| Some((p.clone(), fs::metadata(p).ok()?)))
            else {
                continue;
            };
            let blob = &self.files[&key];
            // Installed files that were opened to write but never changed stay here.
            if meta.len() != blob.len() as u64 || filetime(&meta) != blob.modified {
                continue;
            }
            self.bytes -= blob.len();
            let file = Stored {
                path,
                size: meta.len(),
                modified: blob.modified,
            };
            self.files.remove(&key);
            Arc::make_mut(&mut saves.index).stored.insert(key, file);
        }
        fits(self)
    }

    /// The guest wants to change a file of the game: give it a private copy.
    pub(super) fn adopt(&mut self, path: &str, entry: Entry) -> io::Result<Data> {
        let ours = self.saves.is_some()
            && !entry.directory
            && matches!(place(path), Some((Place::Game | Place::Data, _)))
            && ![".exe", ".dll", ".sys"].iter().any(|e| path.ends_with(e))
            && entry.size <= MAX_TEMP / 4
            && self.room(entry.size as u64);
        if !ours {
            return Ok(Data::Installed(entry));
        }
        let mut bytes = vec![0; entry.size];
        entry.read(0, &mut bytes)?;
        self.bytes += bytes.len();
        self.files
            .insert(path.to_owned(), Blob::saved(bytes, entry.modified));
        Ok(Data::Temp(path.to_owned()))
    }

    /// Queue the bytes of a file if they differ from those on disk.
    pub(super) fn keep(&mut self, path: &str, open: bool) {
        let Some(saves) = &mut self.saves else { return };
        let readonly = self
            .attributes
            .get(path)
            .is_some_and(|bits| bits & FILE_ATTRIBUTE_READONLY != 0);
        let Some(blob) = self.files.get_mut(path) else {
            return;
        };
        if blob.changed.take().is_none() {
            return;
        }
        blob.flushed = false;
        let state = State::File {
            bytes: blob.share(),
            modified: blob.modified,
            readonly,
            open,
        };
        saves.send(path, state);
    }

    /// Queue a file again although its bytes are the same.
    pub(super) fn keep_again(&mut self, path: &str) {
        if self.saves.is_some()
            && let Some(blob) = self.files.get_mut(path)
        {
            let now = now();
            blob.changed.get_or_insert((now, now));
            if !self.writing(path) {
                self.keep(path, false);
            }
        }
    }

    /// Whether some handle can still change the file.
    pub(super) fn writing(&self, path: &str) -> bool {
        self.handles
            .values()
            .any(|h| h.access & WRITE != 0 && h.path == path)
    }

    /// Whether the file goes away with its handles.
    fn doomed(&self, path: &str) -> bool {
        self.pending_delete.contains(path)
            || self
                .handles
                .values()
                .any(|h| h.delete_on_close && h.path == path)
    }

    pub(super) fn forget(&mut self, path: &str) {
        let Some(saves) = &mut self.saves else { return };
        saves.send(path, State::Absent);
        saves.names.remove(path);
        let late = saves.late(path);
        if self.gone(path) || !late && self.mount.as_mut().is_none_or(|m| m.open(path).is_err()) {
            return;
        }
        let Some(saves) = &mut self.saves else { return };
        let index = Arc::make_mut(&mut saves.index);
        index.gone.insert(path.to_owned());
        if !saves.link.shared() {
            let mut list = String::new();
            for path in &index.gone {
                list.push_str(path);
                list.push('\n');
            }
            saves.link.note("gone", list);
        }
    }

    pub(in crate::win) fn keep_folder(&mut self, path: &str, present: bool) {
        let Some(saves) = &mut self.saves else { return };
        let state = if present {
            State::Folder
        } else {
            State::NoFolder
        };
        saves.send(path, state);
        if !present {
            saves.names.remove(path);
            if saves.late(path) {
                Arc::make_mut(&mut saves.index).gone.insert(path.to_owned());
            }
        }
    }

    pub(super) fn overdue(&self) -> bool {
        self.saves.as_ref().is_some_and(|s| s.link.overdue())
    }

    /// Save the files that the guest keeps open once they stop changing.
    pub(super) fn sweep(&mut self) {
        let Some(saves) = &self.saves else { return };
        saves.link.swept();
        let now = now();
        let ready: Vec<_> = self
            .files
            .iter()
            .filter(|(path, blob)| {
                let rest = REST[usize::from(!blob.flushed)];
                blob.changed.is_some_and(|(first, last)| {
                    now.saturating_sub(last) >= rest || now.saturating_sub(first) >= REST[2]
                }) && place(path).is_some()
                    && !self.doomed(path)
            })
            .map(|(path, _)| path.clone())
            .collect();
        for path in ready {
            let open = self.writing(&path);
            self.keep(&path, open);
        }
    }

    /// Queue everything that changed and wait for the disk.
    pub(super) fn finish(&mut self) {
        if self.saves.is_none() {
            return;
        }
        for path in self.files.keys().cloned().collect::<Vec<_>>() {
            if !self.doomed(&path) {
                let open = self.writing(&path);
                self.keep(&path, open);
            }
        }
        if let Some(saves) = &self.saves
            && !saves.link.flush()
        {
            eprintln!("compat saves incomplete at exit");
        }
    }

    pub(in crate::win) fn save_link(&self) -> Option<Arc<Link>> {
        Some(self.saves.as_ref()?.link.clone())
    }
}

/// The folders of the prefix around a user folder: Public and ProgramData.
fn siblings(home: &Path) -> [Option<PathBuf>; 2] {
    let users = home
        .parent()
        .filter(|p| p.file_name().is_some_and(|n| n == "users"));
    [
        users.map(|p| p.join("Public")),
        users.and_then(|p| Some(p.parent()?.join("ProgramData"))),
    ]
}

/// Copy the regular files of a folder, without following links.
fn copy_tree(from: &Path, to: &Path, skip: &dyn Fn(&str) -> bool, key: &str) -> io::Result<usize> {
    fs::create_dir_all(to)?;
    let mut count = 0;
    for item in fs::read_dir(from)? {
        let item = item?;
        let kind = item.file_type()?;
        let Ok(name) = item.file_name().into_string() else {
            continue;
        };
        let key = format!(r"{key}\{}", name.to_ascii_lowercase());
        if skip(&key) {
            continue;
        }
        let target = to.join(&name);
        if kind.is_dir() {
            count += copy_tree(&item.path(), &target, skip, &key)?;
        } else if kind.is_file() {
            fs::copy(item.path(), &target)?;
            fs::File::options()
                .read(true)
                .open(&target)?
                .set_modified(item.metadata()?.modified()?)?;
            count += 1;
        }
    }
    Ok(count)
}

/// The first copy of a folder of the prefix. It appears whole or not at all.
fn seed(dir: &Path, from: &Path, to: &Path, place: Place) -> io::Result<()> {
    if to.exists() || !from.is_dir() {
        return Ok(());
    }
    let staging = dir.join("seed");
    if staging.exists() {
        fs::remove_dir_all(&staging)?;
    }
    let count = copy_tree(
        from,
        &staging,
        &|key| self::place(key).is_none(),
        place.guest(),
    )
    .inspect_err(|_| {
        // Without room for it, leave none of it behind.
        let _ = fs::remove_dir_all(&staging);
    })?;
    unsafe { libc::sync() };
    fs::create_dir_all(to.parent().unwrap())?;
    fs::rename(&staging, to)?;
    eprintln!("compat saves seeded {} files={count}", place.name());
    Ok(())
}

/// Whether the game keeps its progress in the saves of the player: neither in a private copy
/// nor only in memory.
#[cfg(any(black_steam, test))]
pub(in crate::win) fn of_the_player(variable: impl Fn(&str) -> Option<OsString>) -> bool {
    let set = |name| variable(name).is_some_and(|v| !v.is_empty());
    set("BLACK_SAVE_DIR")
        && set("BLACK_USER_FILES")
        && variable("BLACK_SAVE_SHARED").is_none_or(|v| v != "0")
}

impl System {
    /// Set up the folder of BLACK_SAVE_DIR. False without one.
    pub(super) fn open_saves(&mut self, home: Option<&Path>) -> Result<bool> {
        let Some(dir) = std::env::var_os("BLACK_SAVE_DIR").filter(|v| !v.is_empty()) else {
            return Ok(false);
        };
        let shared =
            home.is_some() && std::env::var_os("BLACK_SAVE_SHARED").is_none_or(|v| v != "0");
        let game = std::env::var_os("BLACK_GAME_ROOT").map(PathBuf::from);
        self.open_saves_at(Path::new(&dir), home, shared.then_some(game))
            .map_err(|e| format!("saves: {e}"))?;
        Ok(true)
    }

    pub(super) fn open_saves_at(
        &mut self,
        dir: &Path,
        home: Option<&Path>,
        shared: Option<Option<PathBuf>>,
    ) -> io::Result<()> {
        if !dir.is_absolute() {
            return Err(io::Error::other("BLACK_SAVE_DIR must be absolute"));
        }
        fs::create_dir_all(dir)?;
        let lock = writer::lock(dir)?;
        let shares = shared.is_some();
        let roots = if let Some(game) = shared {
            let home = home
                .filter(|p| p.is_absolute())
                .ok_or_else(|| io::Error::other("no user files to share"))?;
            // Proton keeps what it finds here when it makes the prefix later.
            fs::create_dir_all(home)?;
            let [public, data] = siblings(home);
            [Some(home.to_owned()), public, data, game]
        } else {
            let files = dir.join("files");
            let roots = [
                files.join("users/steamuser"),
                files.join("users/Public"),
                files.join("ProgramData"),
                files.join("game"),
            ];
            if let Some(home) = home {
                seed(dir, home, &roots[0], Place::Home)?;
                let [public, data] = siblings(home);
                for (from, to, place) in [
                    (public, &roots[1], Place::Public),
                    (data, &roots[2], Place::Data),
                ] {
                    if let Some(from) = from {
                        seed(dir, &from, to, place)?;
                    }
                }
            }
            roots.map(Some)
        };
        let link = Link::start(dir, roots, shares, lock)?;
        self.index_saves(link)
    }

    /// List the files on disk. Their bytes stay there until they are opened.
    pub(in crate::win) fn index_saves(&mut self, link: Arc<Link>) -> io::Result<()> {
        link.flush();
        let mut index = Index::default();
        let mut names = BTreeMap::new();
        let mut folders = 0;
        if let Some(list) = link
            .path(Place::Own, "gone")
            .filter(|_| !link.shared())
            .and_then(|p| fs::read_to_string(p).ok())
        {
            index.gone = list.lines().map(str::to_owned).collect();
        }
        for base in Place::ALL {
            // The mount already shows the files of a shared game folder.
            if base == Place::Own || base == Place::Game && link.shared() {
                continue;
            }
            let Some(root) = link.path(base, "") else {
                continue;
            };
            let mut pending = vec![(root, base.guest().to_owned(), 0)];
            while let Some((host, folder, depth)) = pending.pop() {
                let items = match fs::read_dir(&host) {
                    Ok(items) => items,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                    Err(e) => return Err(e),
                };
                // Folders of the mount list their own files as well.
                let mounted = matches!(base, Place::Game | Place::Data)
                    && self
                        .files
                        .mount
                        .as_mut()
                        .is_some_and(|m| folder == "c:" || m.open(&folder).is_ok());
                if !mounted {
                    Arc::make_mut(&mut self.directories).insert(folder.clone());
                }
                for item in items {
                    let item = item?;
                    // Links lead out of the folder, or back into it.
                    let kind = item.file_type()?;
                    let Ok(name) = item.file_name().into_string() else {
                        continue;
                    };
                    let key = format!(r"{folder}\{}", name.to_ascii_lowercase());
                    if place(&key).is_none_or(|(p, _)| p != base) {
                        continue;
                    }
                    if kind.is_dir() && depth < MAX_DEPTH && folders < MAX_FOLDERS {
                        folders += 1;
                        pending.push((item.path(), key.clone(), depth + 1));
                    } else if kind.is_file() && index.stored.len() < MAX_FILES {
                        let meta = item.metadata()?;
                        let modified = filetime(&meta);
                        // Two names that only differ in case: Windows sees one.
                        if index
                            .stored
                            .get(&key)
                            .is_some_and(|old| old.modified >= modified)
                        {
                            continue;
                        }
                        if meta.mode() & 0o200 == 0 {
                            self.files.set_attrs(&key, FILE_ATTRIBUTE_READONLY);
                        }
                        index.stored.insert(
                            key.clone(),
                            Stored {
                                path: item.path(),
                                size: meta.len(),
                                modified,
                            },
                        );
                    } else {
                        eprintln!("compat saves ignored {key:?}");
                        continue;
                    }
                    names.insert(key, name);
                }
            }
        }
        self.files.imported_folders = folders;
        eprintln!(
            "compat saves files={} folders={folders} shared={}",
            index.stored.len(),
            u8::from(link.shared())
        );
        self.files.saves = Some(Saves {
            link,
            index: Arc::new(index),
            names,
            typed: RefCell::default(),
        });
        Ok(())
    }

    /// Like `input`, for a file that the guest is about to change.
    pub(super) fn claim(&mut self, path: &str) -> io::Result<Data> {
        match self.input(path)? {
            Data::Installed(entry) => self.files.adopt(path, entry),
            data => Ok(data),
        }
    }
}
