//! The thread that puts saves on disk.
//!
//! Changes that arrive together, such as deleting a save and renaming its
//! replacement, form a group. The new files of a group are written whole under
//! `staged/`, what they replace is copied to `backups/`, and `journal` lists
//! what is left to do. Only then do the renames start. A process that dies
//! before the journal leaves the old files, and one that dies after it leaves
//! the rest for the next start. Every file changes by a rename.
use super::*;
use crate::win::content::{index_names, open_at};
use crate::win::waits;
use sha2::{Digest, Sha256};
use std::ffi::{CStr, CString};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant, SystemTime};

const FOLDER: i32 = libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
/// A group ends after this pause, or after the longer time in any case.
const PAUSE: Duration = Duration::from_millis(50);
const GROUP: Duration = Duration::from_millis(250);
/// Between two looks at the open files, and before trying a full disk again.
const TICK: Duration = Duration::from_secs(2);
/// Room that new saves leave free on the disk.
const RESERVE: u64 = 32 << 20;
/// Copies kept of each file besides the first one, for small and large files.
const COPIES: [usize; 2] = [5, 1];
const LARGE: u64 = 16 << 20;

/// Changes that are not on disk yet, for the handlers of fatal signals.
static PENDING: AtomicUsize = AtomicUsize::new(0);

/// Give the writer a moment before the process dies. Safe in a signal handler.
pub(crate) fn settle() {
    for _ in 0..400 {
        if PENDING.load(SeqCst) == 0 || waits::held() {
            return;
        }
        let wait = libc::timespec {
            tv_sec: 0,
            tv_nsec: 5_000_000,
        };
        unsafe { libc::nanosleep(&wait, std::ptr::null_mut()) };
    }
}

extern "C" fn terminated(signal: i32) {
    settle();
    unsafe {
        libc::signal(signal, libc::SIG_DFL);
        libc::raise(signal);
    }
}

pub(in crate::win::files) enum State {
    File {
        bytes: Arc<Vec<u8>>,
        modified: u64,
        readonly: bool,
        /// The guest still has it open, so it may be half written.
        open: bool,
    },
    Absent,
    Folder,
    NoFolder,
}

pub(in crate::win::files) struct Change {
    pub place: Place,
    /// Below the root of its place, with `/`.
    pub relative: String,
    pub state: State,
}

enum Message {
    Change(Change),
    Flush(mpsc::Sender<bool>),
}

#[derive(Default)]
struct Signals {
    sweep: AtomicBool,
    free: AtomicU64,
    total: AtomicU64,
}

type Roots = [Option<PathBuf>; 4];

pub(in crate::win) struct Link {
    tx: mpsc::Sender<Message>,
    signals: Arc<Signals>,
    dir: PathBuf,
    roots: Roots,
    shared: bool,
}

impl Link {
    pub(super) fn start(
        dir: &Path,
        roots: Roots,
        shared: bool,
        lock: File,
    ) -> io::Result<Arc<Self>> {
        let signals = Arc::new(Signals::default());
        let (tx, rx) = mpsc::channel();
        let mut writer = Writer::new(dir, roots.clone(), signals.clone())?;
        if dir.join("journal").exists() {
            waits::saves();
        }
        writer.recover()?;
        writer.measure();
        std::thread::Builder::new()
            .name("black-saves".into())
            .spawn(move || {
                #[cfg(target_os = "android")]
                unsafe {
                    libc::setpriority(libc::PRIO_PROCESS, 0, 10)
                };
                writer.run(&rx);
                drop(lock);
            })?;
        if !cfg!(test) {
            unsafe {
                libc::signal(
                    libc::SIGTERM,
                    terminated as extern "C" fn(i32) as libc::sighandler_t,
                )
            };
        }
        Ok(Arc::new(Self {
            tx,
            signals,
            dir: dir.to_owned(),
            roots,
            shared,
        }))
    }

    pub(super) fn send(&self, change: Change) {
        PENDING.fetch_add(1, SeqCst);
        if self.tx.send(Message::Change(change)).is_err() {
            PENDING.fetch_sub(1, SeqCst);
            eprintln!("compat saves writer stopped");
        }
    }

    /// Keep a file of Black itself, next to the saves.
    pub(in crate::win) fn note(&self, name: &str, text: String) {
        self.send(Change {
            place: Place::Own,
            relative: name.into(),
            state: State::File {
                bytes: Arc::new(text.into_bytes()),
                modified: now(),
                readonly: false,
                open: false,
            },
        });
    }

    pub(in crate::win) fn noted(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    /// Wait until everything sent so far is on disk.
    pub(in crate::win) fn flush(&self) -> bool {
        let (tx, rx) = mpsc::channel();
        self.tx.send(Message::Flush(tx)).is_ok()
            && rx.recv_timeout(Duration::from_secs(20)) == Ok(true)
    }

    pub(super) fn path(&self, place: Place, relative: &str) -> Option<PathBuf> {
        let root = root(&self.dir, &self.roots, place)?;
        Some(if relative.is_empty() {
            root
        } else {
            root.join(relative)
        })
    }

    pub(super) fn shared(&self) -> bool {
        self.shared
    }

    pub(super) fn overdue(&self) -> bool {
        self.signals.sweep.load(SeqCst)
    }

    pub(super) fn swept(&self) {
        self.signals.sweep.store(false, SeqCst);
    }

    /// Bytes of the disk: total and free for the guest.
    pub(super) fn space(&self) -> (u64, u64) {
        let free = self.signals.free.load(SeqCst);
        (
            self.signals.total.load(SeqCst),
            free.saturating_sub(RESERVE),
        )
    }

    pub(super) fn full(&self) -> bool {
        let (total, free) = self.space();
        total != 0 && free == 0
    }
}

fn root(dir: &Path, roots: &Roots, place: Place) -> Option<PathBuf> {
    match place {
        Place::Own => Some(dir.to_owned()),
        _ => roots[place as usize].clone(),
    }
}

/// Only one Black may use the folder. The last one may still be closing.
pub(super) fn lock(dir: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("lock"))?;
    let start = Instant::now();
    loop {
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return Ok(file);
        }
        let err = io::Error::last_os_error();
        if err.kind() != io::ErrorKind::WouldBlock {
            return Err(err);
        }
        if start.elapsed() > Duration::from_secs(5) {
            return Err(io::Error::other("another Black is using this folder"));
        }
        std::thread::sleep(PAUSE);
    }
}

/// What tells one version of a file from another.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Version {
    size: u64,
    seconds: i64,
    nanos: i64,
}

enum Found {
    Nothing,
    Folder,
    File(Version),
}

impl Found {
    fn version(&self) -> Option<Version> {
        match self {
            Self::File(version) => Some(*version),
            _ => None,
        }
    }
}

enum Act {
    /// The number of the staged file.
    Put(usize),
    Remove,
    Folder,
    NoFolder,
}

struct Step {
    act: Act,
    place: Place,
    root: PathBuf,
    relative: String,
    before: Option<Version>,
}

/// A name in a folder that was reached without following links.
struct Target {
    parent: File,
    name: CString,
}

fn check(result: i32) -> io::Result<()> {
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn missing(err: &io::Error) -> bool {
    err.kind() == io::ErrorKind::NotFound
}

/// Errors that belong to one path and will not go away.
fn hopeless(err: &io::Error) -> bool {
    matches!(
        err.raw_os_error(),
        Some(
            libc::ELOOP
                | libc::ENOTDIR
                | libc::EISDIR
                | libc::ENAMETOOLONG
                | libc::EINVAL
                | libc::EILSEQ
                | libc::ENOTEMPTY
                | libc::EACCES
                | libc::EPERM
        )
    ) || err.kind() == io::ErrorKind::InvalidInput
}

/// The name in the folder that Windows would find: this one, or one that only
/// differs in case.
fn existing(parent: &File, name: &CStr) -> io::Result<Option<CString>> {
    let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
    match check(unsafe {
        libc::fstatat(
            parent.as_raw_fd(),
            name.as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    }) {
        Ok(()) => Ok(Some(name.to_owned())),
        Err(e) if missing(&e) => {
            let name = name.to_str().map_err(|_| io::ErrorKind::InvalidInput)?;
            Ok(index_names(parent, name, false)?.1)
        }
        Err(e) => Err(e),
    }
}

fn target(root: &Path, relative: &str, create: bool) -> io::Result<Target> {
    if create {
        fs::create_dir_all(root)?;
    }
    let mut parent = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC)
        .open(root)?;
    let mut parts = relative.split('/').peekable();
    while let Some(part) = parts.next() {
        if part.is_empty() || matches!(part, "." | "..") {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let typed = CString::new(part).map_err(|_| io::ErrorKind::InvalidInput)?;
        let found = existing(&parent, &typed)?;
        if parts.peek().is_none() {
            return Ok(Target {
                parent,
                name: found.unwrap_or(typed),
            });
        }
        let name = match found {
            Some(name) => name,
            None if create => {
                check(unsafe { libc::mkdirat(parent.as_raw_fd(), typed.as_ptr(), 0o755) })?;
                parent.sync_all()?;
                typed
            }
            None => return Err(io::ErrorKind::NotFound.into()),
        };
        parent = open_at(&parent, &name, FOLDER)?;
    }
    Err(io::ErrorKind::InvalidInput.into())
}

impl Target {
    fn found(&self) -> io::Result<Found> {
        let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
        let result = check(unsafe {
            libc::fstatat(
                self.parent.as_raw_fd(),
                self.name.as_ptr(),
                stat.as_mut_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        });
        match result {
            Err(e) if missing(&e) => return Ok(Found::Nothing),
            result => result?,
        }
        let stat = unsafe { stat.assume_init() };
        match stat.st_mode & libc::S_IFMT {
            libc::S_IFREG => Ok(Found::File(Version {
                size: stat.st_size as u64,
                seconds: stat.st_mtime,
                nanos: stat.st_mtime_nsec,
            })),
            libc::S_IFDIR => Ok(Found::Folder),
            _ => Err(io::Error::from_raw_os_error(libc::ELOOP)),
        }
    }

    fn open(&self) -> io::Result<File> {
        open_at(
            &self.parent,
            &self.name,
            libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )
    }

    fn unlink(&self, flags: i32) -> io::Result<()> {
        check(unsafe { libc::unlinkat(self.parent.as_raw_fd(), self.name.as_ptr(), flags) })
    }
}

fn sync_folder(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

struct Writer {
    dir: PathBuf,
    roots: Roots,
    signals: Arc<Signals>,
    /// The last state of each path, by its place and lowercase name.
    batch: BTreeMap<(Place, String), Change>,
    taken: usize,
    /// The versions that Black itself left on disk since it started, and
    /// whether the file was still open in the guest.
    own: BTreeMap<(Place, String), (Version, bool)>,
    /// Files replaced by the same bytes, which still have no backup.
    equal: Vec<(Place, String)>,
    /// A journal waits on disk because the last attempt could not finish it.
    unfinished: bool,
    #[cfg(test)]
    pub fuse: Option<usize>,
}

impl Writer {
    fn new(dir: &Path, roots: Roots, signals: Arc<Signals>) -> io::Result<Self> {
        for folder in ["staged", "backups"] {
            fs::create_dir_all(dir.join(folder))?;
        }
        Ok(Self {
            dir: dir.to_owned(),
            roots,
            signals,
            batch: BTreeMap::new(),
            taken: 0,
            own: BTreeMap::new(),
            equal: vec![],
            unfinished: false,
            #[cfg(test)]
            fuse: None,
        })
    }

    /// Stands for the death of the process in tests.
    #[cfg(test)]
    fn step(&mut self) -> io::Result<()> {
        if let Some(left) = &mut self.fuse {
            *left = left
                .checked_sub(1)
                .ok_or_else(|| io::Error::other("fuse"))?;
        }
        Ok(())
    }

    #[cfg(not(test))]
    fn step(&mut self) -> io::Result<()> {
        Ok(())
    }

    fn run(&mut self, rx: &mpsc::Receiver<Message>) {
        loop {
            let mut waiting = vec![];
            let mut open = true;
            match rx.recv_timeout(TICK) {
                Ok(message) => {
                    self.take(message, &mut waiting);
                    let end = Instant::now() + GROUP;
                    while waiting.is_empty() {
                        let left = end.saturating_duration_since(Instant::now());
                        match rx.recv_timeout(left.min(PAUSE)) {
                            Ok(message) => self.take(message, &mut waiting),
                            Err(e) => {
                                open = e != RecvTimeoutError::Disconnected;
                                break;
                            }
                        }
                    }
                }
                Err(e) => {
                    open = e != RecvTimeoutError::Disconnected;
                    self.signals.sweep.store(true, SeqCst);
                }
            }
            let done = match self.commit() {
                Ok(()) => true,
                Err(e) => {
                    eprintln!("compat saves waiting: {e}");
                    false
                }
            };
            self.measure();
            for tx in waiting {
                let _ = tx.send(done);
            }
            if !open {
                return;
            }
        }
    }

    fn take(&mut self, message: Message, waiting: &mut Vec<mpsc::Sender<bool>>) {
        match message {
            Message::Change(change) => self.add(change),
            Message::Flush(tx) => waiting.push(tx),
        }
    }

    fn add(&mut self, change: Change) {
        self.taken += 1;
        let key = (change.place, change.relative.to_ascii_lowercase());
        self.batch.insert(key, change);
    }

    // The counts of blocks have another width on Android.
    #[allow(clippy::unnecessary_cast)]
    fn measure(&self) {
        let Ok(dir) = CString::new(self.dir.as_os_str().as_encoded_bytes()) else {
            return;
        };
        let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
        if unsafe { libc::statvfs(dir.as_ptr(), stat.as_mut_ptr()) } == 0 {
            let stat = unsafe { stat.assume_init() };
            let size = stat.f_frsize as u64;
            self.signals.free.store(stat.f_bavail as u64 * size, SeqCst);
            self.signals
                .total
                .store(stat.f_blocks as u64 * size, SeqCst);
        }
    }

    fn staged(&self, number: usize) -> PathBuf {
        self.dir.join(format!("staged/{number}"))
    }

    fn commit(&mut self) -> io::Result<()> {
        if self.unfinished {
            self.recover()?;
        }
        if self.batch.is_empty() {
            return Ok(());
        }
        waits::saves();
        let batch = std::mem::take(&mut self.batch);
        let steps = match self.prepare(&batch) {
            Ok(steps) => steps,
            Err(e) => {
                // Nothing changed yet. Newer states of the same paths win.
                self.clear_staged();
                self.equal.clear();
                self.batch = batch;
                return Err(e);
            }
        };
        // From here on the journal finishes the group, now or later.
        self.unfinished = true;
        let result = self.apply(&steps);
        PENDING.fetch_sub(std::mem::take(&mut self.taken), SeqCst);
        result?;
        for key in std::mem::take(&mut self.equal) {
            self.own.remove(&key);
        }
        for (key, change) in &batch {
            if let State::File { open, .. } = change.state
                && let Some(own) = self.own.get_mut(key)
            {
                own.1 = open;
            }
        }
        self.close_journal()
    }

    /// Write the new files, copy the old ones and leave the journal.
    fn prepare(&mut self, batch: &BTreeMap<(Place, String), Change>) -> io::Result<Vec<Step>> {
        let mut steps = vec![];
        for (number, (key, change)) in batch.iter().enumerate() {
            let Some(root) = root(&self.dir, &self.roots, change.place) else {
                eprintln!("compat saves have no folder for {:?}", key.1);
                continue;
            };
            let step = |act, before| Step {
                act,
                place: change.place,
                root: root.clone(),
                relative: change.relative.clone(),
                before,
            };
            let place = match target(&root, &change.relative, false) {
                Ok(target) => target.found().map(|found| Some((target, found))),
                // An earlier step may turn a file on the way into a folder.
                Err(e) if missing(&e) || e.raw_os_error() == Some(libc::ENOTDIR) => Ok(None),
                Err(e) => Err(e),
            };
            let old = match place {
                Ok(old) => old,
                Err(e) if hopeless(&e) => {
                    eprintln!("compat saves cannot use {:?}: {e}", key.1);
                    if let State::File { bytes, .. } = &change.state {
                        let path = self.backup_path(change.place, &change.relative, "unsaved")?;
                        write_file(&path, bytes)?;
                    }
                    continue;
                }
                Err(e) => return Err(e),
            };
            let before = old.as_ref().and_then(|(_, found)| found.version());
            if let (Some((target, _)), Some(version)) = (&old, before) {
                let mine = self.own.get(key) == Some(&(version, false));
                let unfinished = matches!(change.state, State::File { open: true, .. });
                if change.place != Place::Own && (!mine || unfinished) {
                    let new = match &change.state {
                        State::File { bytes, .. } => Some(bytes.as_slice()),
                        _ => None,
                    };
                    if !self.back_up(target, change, version, new)? {
                        self.equal.push(key.clone());
                    }
                }
            }
            match &change.state {
                State::File {
                    bytes,
                    modified,
                    readonly,
                    ..
                } => {
                    let path = self.staged(number);
                    let mut file = File::create(&path)?;
                    file.write_all(bytes)?;
                    self.step()?;
                    let mode = if *readonly { 0o444 } else { 0o644 };
                    file.set_permissions(fs::Permissions::from_mode(mode))?;
                    file.set_modified(system_time(*modified))?;
                    file.sync_all()?;
                    steps.push(step(Act::Put(number), before));
                }
                State::Absent => steps.push(step(Act::Remove, before)),
                State::Folder => {
                    if before.is_some() {
                        steps.push(step(Act::Remove, before));
                    }
                    steps.push(step(Act::Folder, None));
                }
                State::NoFolder => steps.push(step(Act::NoFolder, None)),
            }
            self.step()?;
        }
        // Folders go away from the inside, once their files did.
        steps.sort_by_key(|step| match step.act {
            Act::NoFolder => (1, std::cmp::Reverse(step.relative.len())),
            _ => (0, std::cmp::Reverse(0)),
        });
        sync_folder(&self.dir.join("staged"))?;
        let journal = self.dir.join("journal.new");
        write_file(&journal, &encode(&steps))?;
        self.step()?;
        fs::rename(&journal, self.dir.join("journal"))?;
        sync_folder(&self.dir)?;
        Ok(steps)
    }

    fn apply(&mut self, steps: &[Step]) -> io::Result<()> {
        let mut touched = BTreeMap::new();
        for step in steps {
            self.step()?;
            match self.act(step) {
                Ok(Some((id, folder))) => {
                    touched.insert(id, folder);
                }
                Ok(None) => (),
                Err(e) if hopeless(&e) => {
                    eprintln!("compat saves cannot use {:?}: {e}", step.relative);
                    self.set_aside(step)?;
                }
                Err(e) => return Err(e),
            }
        }
        for folder in touched.values() {
            folder.sync_all()?;
        }
        self.step()
    }

    fn act(&mut self, step: &Step) -> io::Result<Option<((u64, u64), File)>> {
        let staged = match step.act {
            Act::Put(number) => {
                let path = self.staged(number);
                if !path.exists() {
                    // The process died after this rename.
                    return Ok(None);
                }
                Some(path)
            }
            _ => None,
        };
        let create = matches!(step.act, Act::Put(_) | Act::Folder);
        let target = match target(&step.root, &step.relative, create) {
            Err(e) if missing(&e) && !create => return Ok(None),
            target => target?,
        };
        let found = target.found()?;
        let id = (step.place, step.relative.to_ascii_lowercase());
        match step.act {
            Act::Put(_) => {
                let staged = staged.unwrap();
                if found.version() != step.before {
                    eprintln!("compat saves changed by others {:?}", step.relative);
                    self.set_aside(step)?;
                    return Ok(None);
                }
                if matches!(found, Found::Folder) {
                    target.unlink(libc::AT_REMOVEDIR)?;
                }
                rename(&staged, &target)?;
                if let Some(version) = target.found()?.version() {
                    self.own.insert(id, (version, false));
                }
            }
            Act::Remove => match found.version() {
                Some(version) if Some(version) == step.before => {
                    target.unlink(0)?;
                    self.own.remove(&id);
                }
                _ => return Ok(None),
            },
            Act::Folder => {
                if matches!(found, Found::Nothing) {
                    check(unsafe {
                        libc::mkdirat(target.parent.as_raw_fd(), target.name.as_ptr(), 0o755)
                    })?;
                }
            }
            Act::NoFolder => {
                if !matches!(found, Found::Folder) || target.unlink(libc::AT_REMOVEDIR).is_err() {
                    return Ok(None);
                }
            }
        }
        let meta = target.parent.metadata()?;
        Ok(Some(((meta.dev(), meta.ino()), target.parent)))
    }

    /// Keep the bytes that could not take their place.
    fn set_aside(&self, step: &Step) -> io::Result<()> {
        if let Act::Put(number) = step.act {
            let path = self.backup_path(step.place, &step.relative, "unsaved")?;
            fs::rename(self.staged(number), path)?;
        }
        Ok(())
    }

    fn close_journal(&mut self) -> io::Result<()> {
        fs::remove_file(self.dir.join("journal"))?;
        self.unfinished = false;
        self.step()?;
        self.clear_staged();
        Ok(())
    }

    fn clear_staged(&self) {
        for item in fs::read_dir(self.dir.join("staged")).into_iter().flatten() {
            let _ = item.and_then(|i| fs::remove_file(i.path()));
        }
    }

    /// Finish the group that the last process left halfway.
    fn recover(&mut self) -> io::Result<()> {
        match fs::read(self.dir.join("journal")) {
            Ok(journal) => {
                let Some(steps) = decode(&journal) else {
                    // Only a failing disk gets here. Keep what there is.
                    let time = jiff::Zoned::now().strftime("%Y%m%d-%H%M%S");
                    let folder = self.dir.join(format!("backups/damaged-{time}"));
                    eprintln!("compat saves damaged journal, kept in {}", folder.display());
                    fs::rename(self.dir.join("staged"), &folder)?;
                    fs::create_dir(self.dir.join("staged"))?;
                    fs::rename(self.dir.join("journal"), folder.join("journal"))?;
                    self.unfinished = false;
                    return Ok(());
                };
                eprintln!("compat saves recovered steps={}", steps.len());
                self.apply(&steps)?;
                // The next change of these files needs a backup like any other.
                self.own.clear();
                self.close_journal()
            }
            Err(e) if missing(&e) => {
                self.unfinished = false;
                self.clear_staged();
                Ok(())
            }
            Err(e) => Err(e),
        }
    }

    fn backup_folder(&self, place: Place, relative: &str) -> PathBuf {
        self.dir.join("backups").join(place.name()).join(relative)
    }

    /// A new name after all the others of the file, whatever the clock says.
    fn backup_path(&self, place: Place, relative: &str, kind: &str) -> io::Result<PathBuf> {
        let folder = self.backup_folder(place, relative);
        fs::create_dir_all(&folder)?;
        let last = fs::read_dir(&folder)?
            .filter_map(|i| {
                let name = i.ok()?.file_name().into_string().ok()?;
                name.split_once('-')?.0.parse::<u32>().ok()
            })
            .max();
        let next = last.map_or(0, |n| n + 1);
        let time = jiff::Zoned::now().strftime("%Y%m%d-%H%M%S");
        Ok(folder.join(format!("{next:06}-{time}.{kind}")))
    }

    /// Copy a file that is about to change. The first copy is kept for good.
    /// False if the new bytes are the same.
    fn back_up(
        &mut self,
        target: &Target,
        change: &Change,
        version: Version,
        new: Option<&[u8]>,
    ) -> io::Result<bool> {
        let mut file = target.open()?;
        let mut bytes = Vec::with_capacity(version.size as usize);
        file.read_to_end(&mut bytes)?;
        if new == Some(&bytes) {
            return Ok(false);
        }
        let folder = self.backup_folder(change.place, &change.relative);
        let mut copies: Vec<_> = match fs::read_dir(&folder) {
            Ok(items) => items
                .filter_map(|i| i.ok()?.file_name().into_string().ok())
                .collect(),
            Err(_) => vec![],
        };
        let first = !copies.iter().any(|name| name.ends_with(".first"));
        let kind = if first { "first" } else { "copy" };
        let path = self.backup_path(change.place, &change.relative, kind)?;
        // A half written copy must not count as the first one.
        let draft = path.with_extension("draft");
        write_file(&draft, &bytes)?;
        File::open(&draft)?.set_modified(file.metadata()?.modified()?)?;
        self.step()?;
        fs::rename(&draft, &path)?;
        let mut at = folder.as_path();
        while at != self.dir {
            sync_folder(at)?;
            at = at.parent().unwrap();
        }
        copies.retain(|name| name.ends_with(".copy"));
        copies.sort_unstable();
        let keep = COPIES[usize::from(version.size > LARGE)];
        let new = usize::from(!first);
        for name in &copies[..(copies.len() + new).saturating_sub(keep).min(copies.len())] {
            let _ = fs::remove_file(folder.join(name));
        }
        Ok(true)
    }
}

fn system_time(time: u64) -> SystemTime {
    let ticks = time as i64 - 116_444_736_000_000_000;
    let span = Duration::from_micros(ticks.unsigned_abs() / 10)
        + Duration::from_nanos(ticks.unsigned_abs() % 10 * 100);
    if ticks < 0 {
        SystemTime::UNIX_EPOCH - span
    } else {
        SystemTime::UNIX_EPOCH + span
    }
}

fn write_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn rename(from: &Path, to: &Target) -> io::Result<()> {
    let source = CString::new(from.as_os_str().as_encoded_bytes())
        .map_err(|_| io::ErrorKind::InvalidInput)?;
    let folder = to.parent.as_raw_fd();
    let place = |fd, name: &CStr| {
        check(unsafe { libc::renameat(fd, name.as_ptr(), folder, to.name.as_ptr()) })
    };
    match place(libc::AT_FDCWD, &source) {
        Err(e) if e.raw_os_error() == Some(libc::EXDEV) => (),
        result => return result,
    }
    // The saves are on another disk. Copy next to the target, then rename.
    let draft = c".black-save.tmp";
    let mut old = File::open(from)?;
    let mut new = open_new(&to.parent, draft)?;
    io::copy(&mut old, &mut new)?;
    let meta = old.metadata()?;
    new.set_permissions(meta.permissions())?;
    new.set_modified(meta.modified()?)?;
    new.sync_all()?;
    place(folder, draft)?;
    to.parent.sync_all()?;
    fs::remove_file(from)
}

fn open_new(parent: &File, name: &CStr) -> io::Result<File> {
    use std::os::fd::FromRawFd;
    let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    let fd = unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), flags, 0o600) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

/// One line for each step and a digest. Paths hold no control characters.
fn encode(steps: &[Step]) -> Vec<u8> {
    use std::fmt::Write;
    let mut out = String::new();
    for step in steps {
        let act = match step.act {
            Act::Put(number) => format!("put {number}"),
            Act::Remove => "remove 0".into(),
            Act::Folder => "folder 0".into(),
            Act::NoFolder => "nofolder 0".into(),
        };
        let before = step.before.map_or("-".into(), |v| {
            format!("{} {} {}", v.size, v.seconds, v.nanos)
        });
        writeln!(
            out,
            "{act}\t{}\t{}\t{}\t{before}",
            step.place.name(),
            step.root.display(),
            step.relative
        )
        .unwrap();
    }
    let digest = Sha256::digest(out.as_bytes());
    writeln!(out, "end {digest:x}").unwrap();
    out.into_bytes()
}

fn decode(bytes: &[u8]) -> Option<Vec<Step>> {
    let text = std::str::from_utf8(bytes).ok()?;
    let at = text.rfind("end ")?;
    if text[at + 4..].trim_end() != format!("{:x}", Sha256::digest(&bytes[..at])) {
        return None;
    }
    text[..at]
        .lines()
        .map(|line| {
            let mut fields = line.split('\t');
            let (act, number) = fields.next()?.split_once(' ')?;
            let act = match act {
                "put" => Act::Put(number.parse().ok()?),
                "remove" => Act::Remove,
                "folder" => Act::Folder,
                "nofolder" => Act::NoFolder,
                _ => return None,
            };
            let place = fields.next()?;
            let place = Place::ALL.into_iter().find(|p| p.name() == place)?;
            let root = PathBuf::from(fields.next()?);
            let relative = fields.next()?.to_owned();
            let before = match fields.next()? {
                "-" => None,
                version => {
                    let mut numbers = version.split(' ').map(|n| n.parse::<i64>().ok());
                    Some(Version {
                        size: numbers.next()?? as u64,
                        seconds: numbers.next()??,
                        nanos: numbers.next()??,
                    })
                }
            };
            Some(Step {
                act,
                place,
                root,
                relative,
                before,
            })
        })
        .collect()
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
