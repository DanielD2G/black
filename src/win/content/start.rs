//! What a game reads while it starts hardly changes from one time to the next.
//! Black writes it down, and the next time a few threads open those files and
//! bring them to memory before the game gets there.
//!
//! The list is only a hint. A name that is gone is passed over, and what the game
//! reads never depends on it.
mod laid;
use super::kept::{Identity, Kept};
use super::*;
pub(in crate::win) use laid::{Laid, Ready};
use laid::{PART, Part, Pile, WORTH};
use sha2_aot::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// How long a start lasts, at most, with a save loaded from the first menu.
const WINDOW: Duration = Duration::from_secs(45);
const SAVES: Duration = Duration::from_secs(3);
const OPENERS: usize = 4;
/// As many as it takes to keep the storage busy.
const READERS: usize = 4;
const MAX_FILES: usize = 16_384;
const MAX_STRETCHES: usize = 65_536;
/// Starts in a row that a file can miss before it leaves the list.
const MISSES: u8 = 3;
/// Files that are opened before the game gets to them.
const FILES_AHEAD: usize = 1024;
/// A game that jumps over less than this goes on with the same stretch.
const GAP: u64 = 256 << 10;
const BLOCK: u64 = 64 << 10;
/// Libraries that may wait whole in memory. The largest one is always let in.
const LIBRARIES: u64 = 256 << 20;
const HEADER: &str = "black-start 2";

#[derive(Debug)]
struct Stretch {
    file: u32,
    from: u64,
    to: AtomicU64,
}

/// What the game does while it starts.
struct Notes {
    recording: AtomicBool,
    began: Instant,
    /// Bytes that the game read, and different files that it opened.
    read: AtomicU64,
    opened: AtomicUsize,
    stretches: Mutex<Vec<Arc<Stretch>>>,
}

/// Follows what the game reads of a file.
pub(super) struct Trace {
    file: u32,
    notes: Arc<Notes>,
    /// The game runs code of it.
    library: AtomicBool,
    /// Several threads can read the same file, each at its own place.
    active: Mutex<Vec<Arc<Stretch>>>,
}

impl Trace {
    pub(super) fn note(&self, at: usize, count: usize) {
        if count == 0 || !self.notes.recording.load(Relaxed) {
            return;
        }
        self.notes.read.fetch_add(count as u64, Relaxed);
        let from = at as u64 / BLOCK * BLOCK;
        let to = (at as u64 + count as u64).next_multiple_of(BLOCK);
        let mut active = self.active.lock().unwrap();
        let near = |s: &&Arc<Stretch>| s.from <= from && from <= s.to.load(Relaxed) + GAP;
        if let Some(stretch) = active.iter().find(near) {
            stretch.to.fetch_max(to, Relaxed);
            return;
        }
        let stretch = Arc::new(Stretch {
            file: self.file,
            from,
            to: to.into(),
        });
        if active.len() == 8 {
            active.remove(0);
        }
        active.push(stretch.clone());
        let mut all = self.notes.stretches.lock().unwrap();
        if all.len() < MAX_STRETCHES {
            all.push(stretch);
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Known {
    name: String,
    library: bool,
    misses: u8,
}

/// The files of a start in the order in which the game opened them, and what it
/// read of them, also in order.
#[derive(Debug, Default, PartialEq)]
struct Plan {
    files: Vec<Known>,
    stretches: Vec<(u32, u64, u64)>,
}

impl Plan {
    fn parse(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        let counts = lines.next()?.strip_prefix(HEADER)?.trim_start();
        let (files, stretches) = counts.split_once(' ')?;
        let (files, stretches) = (files.parse().ok()?, stretches.parse().ok()?);
        if files > MAX_FILES || stretches > MAX_STRETCHES {
            return None;
        }
        let mut plan = Self::default();
        for line in lines.by_ref().take(files) {
            let (facts, name) = line.split_once(' ')?;
            let misses = facts.trim_end_matches('L');
            plan.files.push(Known {
                name: name.to_owned(),
                library: misses != facts,
                misses: misses.parse().ok()?,
            });
        }
        for line in lines.by_ref().take(stretches) {
            let mut fields = line.split(' ').map(|f| f.parse::<u64>().ok());
            let (file, from, to) = (fields.next()??, fields.next()??, fields.next()??);
            if file >= files as u64 || from >= to || fields.next().is_some() {
                return None;
            }
            plan.stretches.push((file as u32, from, to));
        }
        let whole = plan.files.len() == files && plan.stretches.len() == stretches;
        (whole && lines.next().is_none()).then_some(plan)
    }

    fn text(&self) -> String {
        let mut out = format!("{HEADER} {} {}\n", self.files.len(), self.stretches.len());
        for file in &self.files {
            let library = if file.library { "L" } else { "" };
            let _ = writeln!(out, "{}{library} {}", file.misses, file.name);
        }
        for (file, from, to) in &self.stretches {
            let _ = writeln!(out, "{file} {from} {to}");
        }
        out
    }

    fn bytes(&self) -> u64 {
        self.stretches.iter().map(|(_, from, to)| to - from).sum()
    }
}

/// Adds a stretch to the parts of a file that are known already. False if all of
/// it was there.
fn cover(parts: &mut BTreeMap<u64, u64>, mut from: u64, mut to: u64) -> bool {
    let known = parts.range(..=from).next_back();
    if known.is_some_and(|(_, &end)| end >= to) {
        return false;
    }
    while let Some((&a, &b)) = parts.range(..=to).next_back()
        && b >= from
    {
        parts.remove(&a);
        (from, to) = (from.min(a), to.max(b));
    }
    parts.insert(from, to);
    true
}

/// A whole file, with its digest if there was time for it.
pub(in crate::win) struct Whole {
    bytes: Vec<u8>,
    pub(in crate::win) digest: Option<[u8; 32]>,
}

impl std::ops::Deref for Whole {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.bytes
    }
}

impl From<Vec<u8>> for Whole {
    fn from(bytes: Vec<u8>) -> Self {
        let digest = None;
        Self { bytes, digest }
    }
}

/// A library that is loaded once more or once less than the last time.
enum Fetch {
    UnderWay,
    Ready(Identity, Whole),
    /// The game has it, or there is none.
    Over,
}

#[derive(Default)]
struct Libraries {
    fetched: Mutex<HashMap<String, Fetch>>,
    done: Condvar,
    /// Bytes that wait for the game.
    waiting: AtomicU64,
}

/// How far those that read ahead are in the list.
#[derive(Default)]
struct Reach {
    stretch: usize,
    /// What is done of that stretch.
    done: u64,
    /// Everything before.
    bytes: u64,
}

pub(super) struct Start {
    pub(super) kept: Kept,
    plan: Plan,
    notes: Arc<Notes>,
    files: Mutex<HashMap<String, Arc<Trace>>>,
    libraries: Libraries,
    laid: Mutex<HashMap<String, Arc<Laid>>>,
    pile: Pile,
    /// The next file to open.
    open: AtomicUsize,
    read: Mutex<Reach>,
    budget: u64,
}

impl Default for Start {
    fn default() -> Self {
        Self::new(Plan::default(), 0, false)
    }
}

impl Start {
    fn new(plan: Plan, budget: u64, recording: bool) -> Self {
        Self {
            kept: Kept::default(),
            plan,
            notes: Arc::new(Notes {
                recording: recording.into(),
                began: Instant::now(),
                read: 0.into(),
                opened: 0.into(),
                stretches: Mutex::default(),
            }),
            files: Mutex::default(),
            libraries: Libraries::default(),
            laid: Mutex::default(),
            pile: Pile::default(),
            open: 0.into(),
            read: Mutex::default(),
            budget,
        }
    }

    /// Goes ahead of the game that is about to run from `mount`, and writes down
    /// what it does for the next time.
    pub(super) fn begin(mount: &mut Mount, root: &Path) {
        if std::env::var_os("BLACK_START_LIST").is_some_and(|v| v == "0") {
            return;
        }
        let Some(list) = location(root, &mount.exe) else {
            return;
        };
        let plan = read_list(&list).unwrap_or_default();
        let known = !plan.files.is_empty();
        let start = Arc::new(Self::new(plan, budget(), true));
        mount.start = start.clone();
        let spawn = |name: String, work: Box<dyn FnOnce() + Send>| {
            let thread = std::thread::Builder::new().name(name);
            let _ = thread.spawn(move || {
                // The thread that starts them has a core of its own.
                #[cfg(target_os = "android")]
                crate::native::affinity::aside();
                work();
            });
        };
        for n in 0..if known { OPENERS + READERS + 1 } else { 0 } {
            let mount = mount.clone();
            spawn(
                format!("black-ahead-{n}"),
                Box::new(move || match n {
                    0 => mount.start.load_ahead(&mount),
                    1..=OPENERS => mount.start.open_ahead(&mount),
                    _ => mount.start.read_ahead(&mount),
                }),
            );
        }
        spawn("black-start".into(), Box::new(move || start.write(&list)));
    }

    /// Brings to memory what the list of a game has, without the game. The system
    /// keeps it while nobody else needs the room.
    pub(super) fn only_read(mount: &mut Mount, root: &Path) {
        // Whoever looks at the screen meanwhile comes first, also at the storage.
        unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 10) };
        let plan = location(root, &mount.exe).and_then(|list| read_list(&list));
        let room = free().map_or(1 << 30, |bytes| bytes / 2);
        mount.start = Arc::new(Self::new(plan.unwrap_or_default(), room, false));
        let mount = &*mount;
        std::thread::scope(|threads| {
            threads.spawn(|| {
                for file in mount.start.plan.files.iter().filter(|f| f.library) {
                    let entry = mount.bring(&file.name);
                    let _ = entry.map(|entry| entry.ahead(0, entry.size));
                }
            });
            for _ in 0..READERS {
                threads.spawn(|| mount.start.read_ahead(mount));
            }
        });
    }

    /// What follows a file that the game opened, while it starts.
    pub(super) fn trace(&self, path: &str) -> Option<Arc<Trace>> {
        if !self.notes.recording.load(Relaxed) {
            return None;
        }
        let mut files = self.files.lock().unwrap();
        if let Some(trace) = files.get(path) {
            return Some(trace.clone());
        }
        if files.len() >= MAX_FILES || path.contains(char::is_control) {
            return None;
        }
        let trace = Arc::new(Trace {
            file: files.len() as u32,
            notes: self.notes.clone(),
            library: false.into(),
            active: Mutex::default(),
        });
        files.insert(path.to_owned(), trace.clone());
        self.notes.opened.store(files.len(), Relaxed);
        Some(trace)
    }

    /// Waits until the game is near enough. False once it has started.
    fn near(&self, reached: impl Fn() -> bool) -> bool {
        let mut pause = Duration::from_millis(2);
        while !reached() {
            if !self.notes.recording.load(Relaxed) {
                return false;
            }
            std::thread::sleep(pause);
            pause = (pause * 2).min(Duration::from_millis(32));
        }
        true
    }

    fn open_ahead(&self, mount: &Mount) {
        loop {
            let n = self.open.fetch_add(1, Relaxed);
            let Some(file) = self.plan.files.get(n) else {
                return;
            };
            if !self.near(|| n < self.notes.opened.load(Relaxed) + FILES_AHEAD) {
                return;
            }
            let _ = mount.bring(&file.name);
        }
    }

    /// The next part of the list to read: its place there and in the file, and the
    /// bytes of those before it.
    fn next(&self) -> Option<(usize, u64, u64, u64)> {
        let mut reach = self.read.lock().unwrap();
        let stretch = reach.stretch;
        let &(_, from, to) = self.plan.stretches.get(stretch)?;
        let from = from + reach.done;
        let part = ((from / PART as u64 + 1) * PART as u64).min(to);
        let before = reach.bytes;
        reach.bytes += part - from;
        reach.done += part - from;
        if part == to {
            (reach.stretch, reach.done) = (stretch + 1, 0);
        }
        Some((stretch, from, part, before))
    }

    /// Leaves the rest of a stretch that is not in the file any more.
    fn skip(&self, stretch: usize) {
        let mut reach = self.read.lock().unwrap();
        if reach.stretch == stretch {
            (reach.stretch, reach.done) = (stretch + 1, 0);
        }
    }

    fn read_ahead(&self, mount: &Mount) {
        while let Some((stretch, from, to, before)) = self.next() {
            if !self.near(|| before <= self.notes.read.load(Relaxed) + self.budget) {
                return;
            }
            let file = self.plan.stretches[stretch].0;
            let Ok(entry) = mount.bring(&self.plan.files[file as usize].name) else {
                self.skip(stretch);
                continue;
            };
            let (from, to) = (from as usize, to as usize);
            let len = entry.size.min(to).saturating_sub(from);
            if entry.size < to {
                self.skip(stretch);
            }
            entry.ahead(from, len);
            // The game may be past it by now.
            if len >= WORTH
                && before + len as u64 > self.notes.read.load(Relaxed)
                && let Some(laid) = &entry.laid
                && let Some(part) = Part::lay(&entry.file, from, len)
            {
                self.pile.add(laid, part, self.budget as usize * 3 / 2);
            }
        }
    }

    /// Where the parts of a file go that lie ready before the game reads them.
    pub(super) fn laid(&self, path: &str, identity: Identity, size: usize) -> Option<Arc<Laid>> {
        if size < WORTH || self.plan.stretches.is_empty() || !self.notes.recording.load(Relaxed) {
            return None;
        }
        let mut laid = self.laid.lock().unwrap();
        if let Some(known) = laid.get(path).filter(|l| l.identity == identity) {
            return Some(known.clone());
        }
        let new = Arc::new(Laid::new(identity));
        laid.insert(path.to_owned(), new.clone());
        Some(new)
    }

    /// Reads whole the libraries that the game is going to load.
    fn load_ahead(&self, mount: &Mount) {
        for file in self.plan.files.iter().filter(|f| f.library) {
            if !self.near(|| self.libraries.waiting.load(Relaxed) < LIBRARIES) {
                break;
            }
            {
                let mut fetched = self.libraries.fetched.lock().unwrap();
                if fetched.contains_key(&file.name) {
                    continue;
                }
                fetched.insert(file.name.clone(), Fetch::UnderWay);
            }
            let result = mount.bring(&file.name).and_then(|entry| {
                let mut whole = entry.whole()?;
                whole.digest = Some(Sha256::digest(&whole.bytes).into());
                Ok(Fetch::Ready(entry.identity()?, whole))
            });
            let fetch = result.unwrap_or(Fetch::Over);
            if let Fetch::Ready(_, whole) = &fetch {
                let size = whole.bytes.len() as u64;
                self.libraries.waiting.fetch_add(size, Relaxed);
            }
            let mut fetched = self.libraries.fetched.lock().unwrap();
            fetched.insert(file.name.clone(), fetch);
            if !self.notes.recording.load(Relaxed) {
                fetched.clear();
            }
            drop(fetched);
            self.libraries.done.notify_all();
        }
    }

    /// A library that the game loads now, if it was read ahead and is still the same.
    pub(super) fn library(&self, path: &str, entry: &Entry) -> Option<Whole> {
        if let Some(trace) = &entry.trace {
            trace.library.store(true, Relaxed);
        }
        let mut fetched = self.libraries.fetched.lock().unwrap();
        while let Some(Fetch::UnderWay) = fetched.get(path) {
            fetched = self.libraries.done.wait(fetched).unwrap();
        }
        let Some(Fetch::Ready(identity, whole)) = fetched.insert(path.to_owned(), Fetch::Over)
        else {
            return None;
        };
        drop(fetched);
        let size = whole.bytes.len() as u64;
        self.libraries.waiting.fetch_sub(size, Relaxed);
        (entry.identity().is_ok_and(|now| now == identity) && whole.len() == entry.size)
            .then_some(whole)
    }

    /// This start as far as it got. Until it is over, what the last one did and
    /// this one did not follows after it.
    fn list(&self, over: bool) -> Plan {
        // A reader holds its file lock while appending here. Allocate and merge
        // outside the lock. Take the ranges first so their files are all known.
        let count = self.notes.stretches.lock().unwrap().len();
        let mut stretches = Vec::with_capacity(count);
        {
            let all = self.notes.stretches.lock().unwrap();
            stretches.extend(
                all[..count]
                    .iter()
                    .map(|s| (s.file, s.from, s.to.load(Relaxed))),
            );
        }
        let mut files: Vec<_> = {
            let files = self.files.lock().unwrap();
            let known = |(name, trace): (&String, &Arc<Trace>)| {
                let known = Known {
                    name: name.clone(),
                    library: trace.library.load(Relaxed),
                    misses: 0,
                };
                (trace.file, known)
            };
            files.iter().map(known).collect()
        };
        files.sort_unstable_by_key(|(id, _)| *id);
        let mut plan = Plan {
            files: files.into_iter().map(|(_, known)| known).collect(),
            stretches,
        };
        let seen = plan.files.len();
        let ids: HashMap<&str, u32> = (0..)
            .zip(&plan.files)
            .map(|(id, known)| (known.name.as_str(), id))
            .collect();
        let mut moved = Vec::with_capacity(self.plan.files.len());
        let mut older = vec![];
        for file in &self.plan.files {
            let known = ids.get(file.name.as_str()).copied();
            let misses = file.misses + u8::from(over);
            moved.push(known.or_else(|| {
                let id = (seen + older.len()) as u32;
                (misses <= MISSES && (id as usize) < MAX_FILES).then(|| {
                    older.push(Known {
                        misses,
                        ..file.clone()
                    });
                    id
                })
            }));
        }
        plan.files.extend(older);
        let mut parts = vec![BTreeMap::new(); plan.files.len()];
        let mut fresh = |&(file, from, to): &(u32, u64, u64)| {
            parts
                .get_mut(file as usize)
                .is_some_and(|p| cover(p, from, to))
        };
        plan.stretches.retain(&mut fresh);
        for &(file, from, to) in &self.plan.stretches {
            if plan.stretches.len() == MAX_STRETCHES {
                break;
            }
            if let Some(id) = moved[file as usize]
                && (!over || id as usize >= seen)
                && fresh(&(id, from, to))
            {
                plan.stretches.push((id, from, to));
            }
        }
        plan
    }

    /// Writes the list down every few seconds, because a game can end at any time.
    fn write(&self, path: &Path) {
        let mut written = self.plan.text();
        loop {
            std::thread::sleep(SAVES);
            let over = self.notes.began.elapsed() >= WINDOW;
            self.notes.recording.fetch_and(!over, Relaxed);
            let plan = self.list(over);
            let text = plan.text();
            if text != written && write_list(path, &text).is_ok() {
                written = text;
            }
            if over {
                self.files.lock().unwrap().clear();
                // What the game did not ask for this time.
                self.libraries.fetched.lock().unwrap().clear();
                self.laid.lock().unwrap().clear();
                self.pile.clear();
                if std::env::var_os("BLACK_LOAD_STATS").is_some() {
                    eprintln!(
                        "compat start files={} bytes={} last_files={} last_bytes={}",
                        plan.files.len(),
                        plan.bytes(),
                        self.plan.files.len(),
                        self.plan.bytes()
                    );
                }
                return;
            }
        }
    }
}

/// The bytes that the system can still give.
fn free() -> Option<u64> {
    let info = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = info.lines().find_map(|l| l.strip_prefix("MemAvailable:"))?;
    let kb = line.trim().strip_suffix("kB")?.trim().parse::<u64>().ok()?;
    Some(kb << 10)
}

/// How much may wait in memory for the game.
fn budget() -> u64 {
    free().map_or(1 << 30, |bytes| (bytes / 4).clamp(64 << 20, 1 << 30))
}

/// Where the list of a game is.
fn location(root: &Path, exe: &str) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let key = Sha256::new()
        .chain_update(root.as_os_str().as_bytes())
        .chain_update([0])
        .chain_update(exe)
        .finalize();
    let mut name = String::from("start-");
    for byte in &key[..16] {
        let _ = write!(name, "{byte:02x}");
    }
    Some(crate::jit2::private_home()?.join(name + ".txt"))
}

fn read_list(path: &Path) -> Option<Plan> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
        .ok()?;
    let info = file.metadata().ok()?;
    if !info.is_file() || info.len() > 16 << 20 {
        return None;
    }
    Plan::parse(&io::read_to_string(file).ok()?)
}

fn write_list(path: &Path, text: &str) -> io::Result<()> {
    let new = path.with_extension(format!("{}.new", std::process::id()));
    std::fs::write(&new, text)
        .and_then(|()| std::fs::rename(&new, path))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&new);
        })
}

#[cfg(test)]
mod tests;
