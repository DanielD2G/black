//! Files that stay open after the game closes them. Opening one can mean asking
//! another process for it, which takes far longer than the system itself.
use super::*;

/// Code that waits with `select` cannot use a descriptor over 1023, so the kept
/// files leave the low numbers to the others.
const HIGH: i32 = 4096;
const MOST: usize = 2048;

/// Tells a file from another that takes its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Identity {
    device: libc::dev_t,
    inode: u64,
    changed: (i64, i64),
}

impl Identity {
    pub(super) fn new(stat: &libc::stat) -> Self {
        Self {
            device: stat.st_dev,
            inode: stat.st_ino,
            changed: (stat.st_ctime, stat.st_ctime_nsec),
        }
    }
}

struct Held {
    identity: Identity,
    file: File,
    facts: Facts,
    advice: Advice,
    used: u64,
}

#[derive(Default)]
struct Shelf {
    files: HashMap<String, Held>,
    clock: u64,
}

pub(super) struct Kept {
    shelf: Mutex<Shelf>,
    room: usize,
}

impl Default for Kept {
    fn default() -> Self {
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) };
        Self::with_room((limit.rlim_cur as usize / 8).min(MOST))
    }
}

/// The same open file with a descriptor of its own. Every read says its position.
fn again(file: &File) -> io::Result<File> {
    let fd = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_DUPFD_CLOEXEC, HIGH) };
    if fd < 0 {
        return file.try_clone();
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

impl Kept {
    pub(super) fn with_room(room: usize) -> Self {
        Self {
            shelf: Mutex::default(),
            room,
        }
    }

    pub(super) fn find(&self, path: &str, identity: Identity) -> Option<(File, Facts, Advice)> {
        let mut shelf = self.shelf.lock().unwrap();
        let held = shelf.files.get(path)?;
        if held.identity != identity {
            let old = shelf.files.remove(path);
            drop(shelf);
            drop(old);
            return None;
        }
        let found = (again(&held.file).ok()?, held.facts, held.advice.clone());
        shelf.clock += 1;
        let now = shelf.clock;
        shelf.files.get_mut(path)?.used = now;
        Some(found)
    }

    pub(super) fn keep(
        &self,
        path: &str,
        identity: Identity,
        file: &File,
        facts: Facts,
        advice: &Advice,
    ) {
        if self.room == 0 {
            return;
        }
        let Ok(file) = again(file) else { return };
        let mut shelf = self.shelf.lock().unwrap();
        let mut old = Vec::new();
        if shelf.files.len() >= self.room {
            // The quarter that nobody asked for in the longest time.
            let mut ages: Vec<_> = shelf.files.values().map(|h| h.used).collect();
            let last = *ages.select_nth_unstable(self.room / 4).1;
            old.extend(shelf.files.extract_if(|_, h| h.used <= last));
        }
        shelf.clock += 1;
        let used = shelf.clock;
        let held = Held {
            identity,
            file,
            facts,
            advice: advice.clone(),
            used,
        };
        let replaced = shelf.files.insert(path.to_owned(), held);
        // Closing takes a while too.
        drop(shelf);
        drop((old, replaced));
    }

    #[cfg(test)]
    pub(super) fn count(&self) -> usize {
        self.shelf.lock().unwrap().files.len()
    }
}
