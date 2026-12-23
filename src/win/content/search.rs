use super::*;

const INVALID: u64 = u64::MAX;
const MAX_SEARCHES: u64 = 128;

struct Search {
    dir: Option<Directory>,
    virtuals: std::vec::IntoIter<(String, u32, u64, [u64; 3])>,
    root: bool,
    pattern: String,
    sensitive: bool,
    directories: bool,
    remaining: usize,
    /// Names of the folder that memory already listed or that were deleted.
    hidden: BTreeSet<String>,
}

#[derive(Default)]
pub(in crate::win) struct Searches(BTreeMap<u64, Search>);

fn wildcard(mut pat: &str, mut text: &str, sensitive: bool) -> bool {
    let mut retry = None;
    while !text.is_empty() {
        if let Some(rest) = pat.strip_prefix('*') {
            if rest.is_empty() {
                return true;
            }
            pat = rest;
            retry = Some((pat, text));
            continue;
        }
        let ch = text.chars().next().unwrap();
        if let Some(p) = pat.chars().next()
            && (p == '?' || ch == p || !sensitive && ch.eq_ignore_ascii_case(&p))
        {
            pat = &pat[p.len_utf8()..];
            text = &text[ch.len_utf8()..];
        } else if let Some((saved, start)) = retry
            && !start.is_empty()
        {
            pat = saved;
            text = &start[start.chars().next().unwrap().len_utf8()..];
            retry = Some((pat, text));
        } else {
            return false;
        }
    }
    let rest = pat.trim_start_matches('*');
    rest.is_empty() || rest == ".*"
}

impl Search {
    fn open(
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
        let root = dir.eq_ignore_ascii_case("c:");
        let key = dir.to_ascii_lowercase();
        let mut virtuals = vec![];
        let mut hidden = BTreeSet::new();
        let mut add = |path: &str, directory: bool, size: u64| {
            if let Some((parent, name)) = path.rsplit_once('\\')
                && key == parent
                && component(name)
                && wildcard(pattern, name, sensitive)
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
            pattern: pattern.to_owned(),
            sensitive,
            directories,
            remaining: MAX_NAMES,
            hidden,
            virtuals: virtuals.into_iter(),
        };
        if !root && sys.directories.contains(&key) {
            return Ok(search);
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

    fn next(&mut self, img: &mut Image, addr: u64, wide: bool) -> Result<bool> {
        if let Some((name, attrs, size, times)) = self.virtuals.next() {
            Self::write(img, addr, wide, &name, attrs, size, times)?;
            return Ok(true);
        }
        let Some(dir) = &self.dir else {
            return Ok(false);
        };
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
                || !wildcard(&self.pattern, text, self.sensitive)
                || self.hidden.contains(&text.to_ascii_lowercase())
                || self.root && reserved(text)
            {
                continue;
            }
            let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
            if unsafe {
                libc::fstatat(
                    libc::dirfd(dir.0),
                    name.as_ptr(),
                    stat.as_mut_ptr(),
                    libc::AT_SYMLINK_NOFOLLOW,
                )
            } != 0
            {
                continue;
            }
            let stat = unsafe { stat.assume_init() };
            let (attr, size) = match stat.st_mode & libc::S_IFMT {
                libc::S_IFDIR => (0x10u32, 0),
                libc::S_IFREG if !self.directories && stat.st_nlink == 1 => {
                    (0x80u32, stat.st_size as u64)
                }
                _ => continue,
            };
            let modified = ((stat.st_mtime as i128 + 11_644_473_600) * 10_000_000
                + stat.st_mtime_nsec as i128 / 100)
                .clamp(0, u64::MAX as i128) as u64;
            Self::write(img, addr, wide, text, attr, size, [0, 0, modified])?;
            return Ok(true);
        }
        Ok(false)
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
                if search.next(img, b, wide)? {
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
                if !search.next(img, out, wide)? {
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
        ] {
            assert!(wildcard(pattern, text, false), "{pattern} {text}");
        }
        assert!(!wildcard("*.dll", "Render.DLL", true));
        assert!(!wildcard("*.dll", "Render.dll.bak", false));
        assert!(!wildcard("*.exe", "thing", false));
    }
}
