use super::*;

const INVALID: u64 = u64::MAX;
const MAX_SEARCHES: u64 = 128;

pub(in crate::win) struct Search {
    dir: Option<Directory>,
    virtuals: std::vec::IntoIter<(String, u32, u64, [u64; 3])>,
    root: bool,
    pattern: Vec<Place>,
    sensitive: bool,
    directories: bool,
    remaining: usize,
    /// Names of the folder that memory already listed or that were deleted.
    hidden: BTreeSet<String>,
}

#[derive(Default)]
pub(in crate::win) struct Searches(BTreeMap<u64, Search>);

/// One place of a pattern. Win32 turns what the program writes into the
/// wildcards of the file system, which treat the dot of the extension apart.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Place {
    Letter(char),
    /// Any run of letters.
    Star,
    /// Any run of letters that leaves the last dot of the name: `*.txt`, and
    /// `*.` for the names without an extension.
    Stem,
    /// One letter, or none in front of a dot or at the end: `?`.
    Letters,
    /// A dot, or nothing at the end of the name: `name.*`.
    Dot,
}

fn places(pattern: &str) -> Vec<Place> {
    if pattern == "*.*" {
        return vec![Place::Star];
    }
    let bare = pattern.trim_end_matches('.');
    let mut out: Vec<Place> = vec![];
    for ch in bare.chars() {
        let last = out.last_mut();
        match (ch, last) {
            ('.', Some(star @ Place::Star)) => *star = Place::Stem,
            ('*' | '?', Some(dot @ Place::Letter('.'))) => *dot = Place::Dot,
            _ => (),
        }
        out.push(match ch {
            '*' => Place::Star,
            '?' => Place::Letters,
            _ => Place::Letter(ch),
        });
    }
    if bare.len() < pattern.len()
        && let Some(star @ Place::Star) = out.last_mut()
    {
        *star = Place::Stem;
    }
    out
}

fn matches(places: &[Place], text: &str, sensitive: bool) -> bool {
    if places == [Place::Star] {
        return true;
    }
    let same = |a: char, b: char| a == b || !sensitive && a.eq_ignore_ascii_case(&b);
    // The places reached so far; the one past the last means a match.
    let mut now = vec![false; places.len() + 1];
    let mut next = now.clone();
    now[0] = true;
    let last_dot = text.rfind('.');
    let ends = text.char_indices().map(|(i, c)| Some((i, c)));
    for step in ends.chain([None]) {
        next.fill(false);
        for i in 0..places.len() {
            if !now[i] {
                continue;
            }
            let (stay, eat, skip) = match (places[i], step) {
                (Place::Letter(p), Some((_, c))) => (false, same(p, c), false),
                (Place::Letter(_), None) => (false, false, false),
                (Place::Star, _) => (true, false, true),
                (Place::Stem, Some((at, _))) => (Some(at) != last_dot, false, true),
                (Place::Stem, None) => (false, false, true),
                (Place::Letters, Some((_, c))) => (false, c != '.', c == '.'),
                (Place::Dot, Some((_, c))) => (false, c == '.', false),
                (Place::Letters | Place::Dot, None) => (false, false, true),
            };
            next[i] |= stay;
            next[i + 1] |= eat;
            now[i + 1] |= skip;
        }
        if step.is_none() {
            return now[places.len()];
        }
        std::mem::swap(&mut now, &mut next);
    }
    false
}

impl Search {
    pub(in crate::win) fn open(
        sys: &mut System,
        path: &str,
        sensitive: bool,
        directories: bool,
        source: &[u8],
    ) -> io::Result<Self> {
        let (dir, pattern) = path.rsplit_once('\\').ok_or(io::ErrorKind::InvalidInput)?;
        if !component(pattern) || dir.contains(['?', '*']) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let places = places(pattern);
        let root = dir.eq_ignore_ascii_case("c:");
        let key = dir.to_ascii_lowercase();
        let mut virtuals = vec![];
        let mut hidden = BTreeSet::new();
        let mut add = |path: &str, directory: bool, size: u64| {
            if let Some((parent, name)) = path.rsplit_once('\\')
                && key == parent
                && component(name)
                && matches(&places, name, sensitive)
            {
                hidden.insert(name.to_ascii_lowercase());
                let kept = sys.files.spelling(path);
                let name = if let Some(name) = &kept {
                    name
                } else if name.eq_ignore_ascii_case(pattern) {
                    pattern
                } else {
                    sys.spelling.get(path).map_or(name, String::as_str)
                };
                virtuals.push((
                    name.to_owned(),
                    sys.files.attrs(path, directory),
                    size,
                    sys.files.times(path, 0),
                ));
            }
        };
        for path in sys.directories.iter() {
            add(path, true, 0);
        }
        if root
            && sys
                .files
                .mount
                .as_ref()
                .is_some_and(|m| m.program_data.is_some())
        {
            add(r"c:\ProgramData", true, 0);
        }
        if !directories {
            for (path, bytes) in &sys.files.files {
                add(path, false, bytes.len() as u64);
            }
            for (path, size, _) in sys.files.unopened() {
                add(path, false, size);
            }
            if sys.files.mount.is_none() {
                add(r"c:\game.exe", false, source.len() as u64);
            }
        }
        let mut search = Self {
            dir: None,
            root,
            pattern: places,
            sensitive,
            directories,
            remaining: MAX_NAMES,
            hidden,
            virtuals: virtuals.into_iter(),
        };
        if !root && sys.directories.contains(&key) {
            return Ok(search);
        }
        if sys.files.gone(&key) {
            return Err(io::ErrorKind::NotFound.into());
        }
        let deleted = sys.files.deleted_in(&key);
        search.hidden.extend(deleted.map(str::to_owned));
        let Some(mount) = sys.files.mount.as_mut() else {
            return if root {
                Ok(search)
            } else {
                Err(io::ErrorKind::NotFound.into())
            };
        };
        let fd = if root {
            open_at(&mount.root, c".", DIRECTORY)?
        } else {
            let entry = mount.open(&key)?;
            if !entry.directory {
                return Err(io::ErrorKind::NotADirectory.into());
            }
            Arc::into_inner(entry.file).expect("fresh directory descriptor")
        };
        let ptr = unsafe { libc::fdopendir(fd.as_raw_fd()) };
        if ptr.is_null() {
            return Err(io::Error::last_os_error());
        }
        let _fd = fd.into_raw_fd();
        search.dir = Some(Directory(ptr));
        Ok(search)
    }

    fn write(
        img: &mut Image,
        addr: u64,
        wide: bool,
        text: &str,
        attr: u32,
        size: u64,
        times: [u64; 3],
    ) -> Result<()> {
        let n = if wide { 592 } else { 320 };
        let p = img.writable(addr, n)?;
        let out = &mut img.mem[p..p + n];
        out.fill(0);
        out[..4].copy_from_slice(&attr.to_le_bytes());
        files::write_times(&mut out[4..28], times);
        out[28..32].copy_from_slice(&((size >> 32) as u32).to_le_bytes());
        out[32..36].copy_from_slice(&(size as u32).to_le_bytes());
        paths::write(img, addr + 44, text, wide, paths::units(text, wide))?;
        Ok(())
    }

    fn write_next(&mut self, img: &mut Image, addr: u64, wide: bool) -> Result<bool> {
        let Some((name, attrs, size, times)) = self.next() else {
            return Ok(false);
        };
        Self::write(img, addr, wide, &name, attrs, size, times)?;
        Ok(true)
    }
}

impl Iterator for Search {
    type Item = (String, u32, u64, [u64; 3]);

    fn next(&mut self) -> Option<Self::Item> {
        if let Some(entry) = self.virtuals.next() {
            return Some(entry);
        }
        let dir = self.dir.as_ref()?;
        while self.remaining != 0 {
            self.remaining -= 1;
            let entry = unsafe { libc::readdir(dir.0) };
            if entry.is_null() {
                self.remaining = 0;
                break;
            }
            let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
            let Ok(text) = name.to_str() else { continue };
            if !component(text)
                || !matches(&self.pattern, text, self.sensitive)
                || self.hidden.contains(&text.to_ascii_lowercase())
                || self.root && reserved(text)
            {
                continue;
            }
            let Ok(facts) = Facts::named(unsafe { libc::dirfd(dir.0) }, name) else {
                continue;
            };
            if self.directories && !facts.directory {
                continue;
            }
            let attr = if facts.directory { 0x10 } else { 0x80 };
            let (size, times) = (facts.size as u64, [0, 0, facts.modified]);
            return Some((text.to_owned(), attr, size, times));
        }
        None
    }
}

impl System {
    pub(in crate::win) fn search(
        &mut self,
        op: &str,
        cpu: &Cpu,
        img: &mut Image,
        source: &[u8],
    ) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let wide = op.ends_with('W');
        match op {
            "FindClose" => {
                if self.searches.0.remove(&a).is_some() {
                    return Ok(1);
                }
                set_error(img, 6)?;
                Ok(0)
            }
            "FindNextFileW" | "FindNextFileA" => {
                let Some(search) = self.searches.0.get_mut(&a) else {
                    set_error(img, 6)?;
                    return Ok(0);
                };
                if search.write_next(img, b, wide)? {
                    return Ok(1);
                }
                set_error(img, 18)?;
                Ok(0)
            }
            _ => {
                let (out, dirs, sensitive) = if op.starts_with("FindFirstFileEx") {
                    let sp = cpu.gpr[4];
                    let flags = img.read64(sp + 48)? as u32;
                    if b as u32 > 1 || d as u32 > 1 || img.read64(sp + 40)? != 0 || flags & !3 != 0
                    {
                        set_error(img, 87)?;
                        return Ok(INVALID);
                    }
                    (c, d as u32 == 1, flags & 1 != 0)
                } else {
                    (b, false, false)
                };
                let raw = string(img, a, wide)?;
                let Ok(path) = paths::full(self.files.directory(), &raw) else {
                    set_error(img, 123)?;
                    return Ok(INVALID);
                };
                if raw.is_empty() || raw.ends_with(['\\', '/']) {
                    set_error(img, 2)?;
                    return Ok(INVALID);
                }
                let Some(id) =
                    (0x6800..0x6800 + MAX_SEARCHES).find(|h| !self.searches.0.contains_key(h))
                else {
                    set_error(img, 4)?;
                    return Ok(INVALID);
                };
                let Ok(mut search) = Search::open(self, &path, sensitive, dirs, source) else {
                    set_error(img, 3)?;
                    return Ok(INVALID);
                };
                if !search.write_next(img, out, wide)? {
                    set_error(img, 2)?;
                    return Ok(INVALID);
                }
                self.searches.0.insert(id, search);
                Ok(id)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wildcard(pattern: &str, text: &str, sensitive: bool) -> bool {
        matches(&places(pattern), text, sensitive)
    }

    #[test]
    fn win32_patterns() {
        for (pattern, text) in [
            ("*.*", "boot"),
            ("*.dll", "Render.DLL"),
            ("render.*", "Render"),
            ("*n?e*.dll", "Render.dll"),
            ("?ata", "Δata"),
            ("**.txt", "a.txt"),
            ("*thing*", "something"),
            ("*", "a.b"),
            // Names without an extension: how games ask for the folders.
            ("*.", "QuickSave-0"),
            ("Quick*.", "quicksave-0"),
            ("*.", ""),
            ("*.dll", "a.b.dll"),
            ("a??.txt", "a.txt"),
            ("a??.txt", "abc.txt"),
            ("name??", "name"),
            ("*.t?t", "a.b.txt"),
            ("a.b", "A.B"),
        ] {
            assert!(wildcard(pattern, text, false), "{pattern} {text}");
        }
        assert!(!wildcard("*.dll", "Render.DLL", true));
        assert!(!wildcard("*.dll", "Render.dll.bak", false));
        assert!(!wildcard("*.exe", "thing", false));
        assert!(!wildcard("*.", "sav.dat", false));
        assert!(!wildcard("Quick*.", "QuickSave.dat", false));
        assert!(!wildcard("a??.txt", "abcd.txt", false));
        assert!(!wildcard("a.b", "a.bc", false));
        assert!(!wildcard("name.*", "names", false));
    }
}
