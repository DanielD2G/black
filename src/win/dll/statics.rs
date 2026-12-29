//! The libraries that the program and its libraries import by name. Windows maps and starts all of them before the
//! program. Here one comes up with the first call that it has to answer, and a variable is never called: whoever
//! gives one to another library is brought before that library runs, and the rest stay for later.
use super::*;
use crate::win::content::Entry;

const CHUNK: usize = 65536;
/// The libraries of the start go below this, and VirtualAlloc above. Programs that unpack themselves ask for the
/// address that most libraries carry, and on Windows it is free.
const LIMIT: u64 = 0x2_0000_0000;

type Imports = Vec<(String, Vec<String>)>;

/// What a library asks of others, by library and in its order.
fn grouped<'a>(imports: impl Iterator<Item = &'a str>) -> Imports {
    let mut groups = Imports::new();
    for (dll, symbol) in imports.filter_map(|import| import.split_once('!')) {
        match groups.last_mut().filter(|(last, _)| last == dll) {
            Some((_, symbols)) => symbols.push(symbol.into()),
            None => groups.push((dll.into(), vec![symbol.into()])),
        }
    }
    groups
}

struct Section {
    start: usize,
    size: usize,
    offset: usize,
    code: bool,
}

/// The tables of a library, read from its file and only where they are.
struct Tables {
    entry: Entry,
    chunks: BTreeMap<usize, Vec<u8>>,
    sections: Vec<Section>,
    exports: Range<usize>,
    imports: usize,
    size: usize,
}

impl Tables {
    /// None if it is no library that this program could load.
    fn open(entry: Entry) -> Option<Self> {
        if entry.directory {
            return None;
        }
        let mut head = vec![0; entry.size.min(4096)];
        entry.read(0, &mut head).ok()?;
        let word = |at: usize| Some(u16::from_le_bytes(*head.get(at..)?.first_chunk()?) as usize);
        let long = |at: usize| Some(u32::from_le_bytes(*head.get(at..)?.first_chunk()?) as usize);
        if !is_dll(&head) {
            return None;
        }
        let header = crate::pe::Header::read(&head).ok()?;
        let optional = header.optional;
        let pe = optional - 24;
        let table = optional + word(pe + 20)?;
        let sections = (0..word(pe + 6)?).map(|i| {
            let at = table + 40 * i;
            Some(Section {
                start: long(at + 12)?,
                size: long(at + 16)?,
                offset: long(at + 20)?,
                code: long(at + 36)? & 0x2000_0000 != 0,
            })
        });
        let dirs = header.directories;
        let directory = |i| (long(dirs - 4)? > i).then(|| long(dirs + 8 * i))?;
        let exports = directory(0).unwrap_or(0);
        let size = long(dirs + 4).unwrap_or(0);
        Some(Self {
            sections: sections.collect::<Option<_>>()?,
            exports: exports..exports + size,
            imports: directory(1).unwrap_or(0),
            size: long(optional + 56)?,
            entry,
            chunks: BTreeMap::new(),
        })
    }

    /// The bytes from an address on, as many as there are at hand.
    fn at(&mut self, address: usize) -> Option<&[u8]> {
        let section = self
            .sections
            .iter()
            .find(|s| address.wrapping_sub(s.start) < s.size)?;
        let offset = section.offset + address - section.start;
        let end = section.offset + section.size;
        let first = offset / CHUNK * CHUNK;
        let chunk = match self.chunks.entry(first) {
            std::collections::btree_map::Entry::Occupied(chunk) => chunk.into_mut(),
            std::collections::btree_map::Entry::Vacant(place) => {
                let mut bytes = vec![0; CHUNK.min(self.entry.size.checked_sub(first)?)];
                self.entry.read(first, &mut bytes).ok()?;
                place.insert(bytes)
            }
        };
        chunk.get(offset - first..(end - first).min(chunk.len()))
    }

    fn bytes<const N: usize>(&mut self, address: usize) -> Option<[u8; N]> {
        let mut out = [0; N];
        let mut done = 0;
        while done < N {
            let found = self.at(address + done)?;
            let n = found.len().min(N - done);
            if n == 0 {
                return None;
            }
            out[done..done + n].copy_from_slice(&found[..n]);
            done += n;
        }
        Some(out)
    }

    fn long(&mut self, address: usize) -> Option<usize> {
        self.bytes(address).map(|b| u32::from_le_bytes(b) as usize)
    }

    fn text(&mut self, address: usize) -> Option<String> {
        let mut out = Vec::new();
        while out.len() <= 512 {
            let found = self.at(address + out.len()).filter(|b| !b.is_empty())?;
            let end = found.iter().position(|&b| b == 0);
            out.extend_from_slice(&found[..end.unwrap_or(found.len())]);
            if end.is_some() {
                return String::from_utf8(out).ok();
            }
        }
        None
    }

    fn imports(&mut self) -> Option<Imports> {
        let mut groups = Imports::new();
        if self.imports == 0 {
            return Some(groups);
        }
        for at in (self.imports..).step_by(20).take(1024) {
            let (names, dll, slots) = (self.long(at)?, self.long(at + 12)?, self.long(at + 16)?);
            if (names, dll, slots) == (0, 0, 0) {
                break;
            }
            let mut symbols = Vec::new();
            let word = crate::wow::word() as usize;
            for at in (if names == 0 { slots } else { names }..).step_by(word) {
                let name = if word == 4 {
                    self.long(at)? as u64
                } else {
                    u64::from_le_bytes(self.bytes(at)?)
                };
                symbols.push(match name {
                    0 => break,
                    _ if name >> (word * 8 - 1) != 0 => format!("#{}", name as u16),
                    _ => self.text(name as usize + 2)?,
                });
            }
            groups.push((self.text(dll)?.to_ascii_lowercase(), symbols));
        }
        Some(groups)
    }

    fn variable(&self, address: usize) -> bool {
        self.sections
            .iter()
            .rfind(|s| address >= s.start)
            .is_some_and(|s| !s.code)
    }

    fn export(&mut self, symbol: &str) -> Option<usize> {
        let table = self.exports.start;
        if table == 0 {
            return None;
        }
        let index = if let Some(number) = symbol.strip_prefix('#') {
            number
                .parse::<usize>()
                .ok()?
                .checked_sub(self.long(table + 16)?)?
        } else {
            let (names, ordinals) = (self.long(table + 32)?, self.long(table + 36)?);
            let (mut low, mut high) = (0, self.long(table + 24)?);
            loop {
                if low >= high {
                    return None;
                }
                let middle = (low + high) / 2;
                let name = self.long(names + 4 * middle)?;
                match self.text(name)?.as_str().cmp(symbol) {
                    std::cmp::Ordering::Less => low = middle + 1,
                    std::cmp::Ordering::Greater => high = middle,
                    std::cmp::Ordering::Equal => {
                        break u16::from_le_bytes(self.bytes(ordinals + 2 * middle)?).into();
                    }
                }
            }
        };
        if index >= self.long(table + 20)? {
            return None;
        }
        let functions = self.long(table + 28)?;
        self.long(functions + 4 * index)
            .filter(|&address| address != 0)
    }
}

struct Found {
    path: String,
    tables: Tables,
    needed: bool,
}

/// The libraries below one, and the order in which Windows starts them.
#[derive(Default)]
struct Walk {
    found: BTreeMap<String, Found>,
    order: Vec<String>,
    missing: BTreeSet<String>,
}

impl System {
    /// A handle made just because the executable imports a name is no proof of a library.
    #[allow(unreachable_patterns, clippy::match_like_matches_macro)]
    pub(super) fn imitates(name: &str) -> bool {
        static MODULES: std::sync::LazyLock<BTreeSet<&str>> =
            std::sync::LazyLock::new(|| System::module_names(std::iter::empty()).collect());
        let dll = api_set_host(name);
        MODULES.contains(dll)
            // The unwinder handles __CxxFrameHandler4 outside the import dispatcher.
            || matches!(dll, "baselib.dll" | "steamclient64.dll" | "vcruntime140_1.dll")
            || include!(concat!(env!("OUT_DIR"), "/modules.rs"))
    }

    /// Follows the static imports down, through each library once.
    fn walk(&mut self, image: &Image, imports: Imports, walk: &mut Walk) -> Result<()> {
        for (dll, symbols) in imports {
            self.walk_import(image, &dll, &symbols, walk, 0)?;
        }
        Ok(())
    }

    /// A forwarding library is needed as early as the variable at the end of the chain.
    fn walk_import(
        &mut self,
        image: &Image,
        dll: &str,
        symbols: &[String],
        walk: &mut Walk,
        depth: usize,
    ) -> Result<bool> {
        let Some((name, path)) = local_name(dll) else {
            if api_set::is_contract(dll)
                && api_set::target(dll).is_none()
                && !symbols.iter().any(|s| imports::builtin(dll, s))
            {
                walk.missing.insert(dll.to_owned());
            }
            return Ok(false);
        };
        let new = !walk.found.contains_key(&name);
        if new {
            if let Some((_, lib)) = self.libraries.by_name(&name) {
                for symbol in symbols {
                    if let Some(Export::Address(target)) = lib.module.export(image, symbol)?
                        && !image.exec.iter().any(|r| r.contains(&target))
                    {
                        return Ok(true);
                    }
                }
                return Ok(false);
            }
            if self
                .files
                .executable()
                .rsplit('\\')
                .next()
                .is_some_and(|exe| name.eq_ignore_ascii_case(exe))
            {
                return Ok(false);
            }
            let file = self.files.library_entry(&path)?;
            let Some(mut tables) = file.and_then(|(_, entry)| Tables::open(entry)) else {
                if !Self::imitates(&name) {
                    walk.missing.insert(name);
                }
                return Ok(false);
            };
            let below = tables.imports().unwrap_or_default();
            // The STL passes objects between its exports. Even its first call must
            // agree with the rest about the layout and ownership of those objects.
            let needed = name.starts_with("msvcp");
            walk.found.insert(
                name.clone(),
                Found {
                    path,
                    tables,
                    needed,
                },
            );
            self.walk(image, below, walk)?;
        }
        let mut needed = false;
        for symbol in symbols {
            let tables = &mut walk.found.get_mut(&name).unwrap().tables;
            let Some(address) = tables.export(symbol) else {
                continue;
            };
            if !tables.exports.contains(&address) {
                needed |= tables.variable(address);
            } else if depth < forward::MAX_FORWARDS
                && let Some((next, symbol)) = tables
                    .text(address)
                    .and_then(|s| forward::split_forward(&s))
            {
                needed |= self.walk_import(image, &next, &[symbol], walk, depth + 1)?;
            }
        }
        walk.found.get_mut(&name).unwrap().needed |= needed;
        if new {
            walk.order.push(name);
        }
        Ok(needed)
    }

    /// Stages those that give a variable to somebody, in this order. The numbers of a library, those of its imports
    /// and of its TLS, come from its place.
    fn stage(
        &mut self,
        image: &Image,
        mut found: BTreeMap<String, Found>,
        order: impl Iterator<Item = String>,
        loads: &mut Vec<Load>,
        limit: Option<u64>,
    ) -> Result<()> {
        for name in order {
            let Some(Found {
                path, needed: true, ..
            }) = found.remove(&name)
            else {
                continue;
            };
            if !loads.iter().any(|load| load.name == name) {
                self.place_library(image, loads, name.clone(), path, limit)
                    .map_err(|e| format!("static library {name}: {e}"))?;
            }
        }
        Ok(())
    }

    /// Maps what has to be there before the program runs. Its callbacks run in this order.
    pub(crate) fn static_libraries(
        &mut self,
        image: &mut Image,
        trace: bool,
    ) -> Result<Range<usize>> {
        let start = self.libraries.entries.len();
        if !crate::wow::enabled() {
            let (mut walk, mut loads) = (Walk::default(), Vec::new());
            self.walk(
                image,
                grouped(image.imports.values().map(AsRef::as_ref)),
                &mut walk,
            )?;
            // Games can start without optional imports. Keep their gates until first use.
            for name in &walk.missing {
                eprintln!("compat missing static DLL {name}");
            }
            self.libraries.statics.extend(walk.found.keys().cloned());
            let order = walk.order.into_iter();
            self.stage(image, walk.found, order, &mut loads, Some(LIMIT))?;
            if !loads.is_empty() {
                self.install_libraries(image, loads, trace, AfterAttach::Return)?;
                self.libraries.pending = None;
            }
        }
        Ok(start..self.libraries.entries.len())
    }

    /// The same for the libraries that come later. These start in the opposite order.
    pub(super) fn stage_below(
        &mut self,
        image: &Image,
        loads: &mut Vec<Load>,
        checked: bool,
    ) -> Result<bool> {
        let narrow = crate::wow::enabled();
        if narrow && !checked {
            return Ok(true);
        }
        let mut below = BTreeMap::new();
        for index in 0..loads.len() {
            let load = &loads[index];
            if !checked && self.libraries.statics.contains(&load.name) {
                continue;
            }
            let mut walk = Walk::default();
            self.walk(
                image,
                grouped(load.image.imports.values().map(AsRef::as_ref)),
                &mut walk,
            )?;
            if checked {
                walk.missing.remove(&load.name);
                for name in &walk.missing {
                    eprintln!("compat missing DLL {name} required by {}", load.name);
                }
                // Windows would find its own, so their imports keep their gates until first use.
                if !walk.missing.iter().all(|name| windows_files::has(name)) {
                    return Ok(false);
                }
                let mut bytes = self.libraries.bytes + load.image.main_len;
                let mut count = self.libraries.entries.len() + 1;
                for (name, found) in &walk.found {
                    if name != &load.name {
                        bytes += found.tables.size;
                        count += 1;
                    }
                }
                if bytes > MAX_MAPPED || count > MAX_DLLS {
                    return Err("DLL mapping budget".into());
                }
            }
            if narrow {
                continue;
            }
            below.insert(load.name.clone(), walk.found.keys().cloned().collect());
            self.stage(image, walk.found, walk.order.into_iter().rev(), loads, None)?;
        }
        if checked {
            let windows: usize = loads
                .iter()
                .map(|load| load.image.permissions.chunk_by(|a, b| a == b).count())
                .sum();
            if image.windows.len() + windows > crate::pe::MAX_WINDOWS {
                return Err("DLL window budget".into());
            }
        }
        self.libraries.below.extend(below);
        Ok(true)
    }

    /// The handle of a module that is there. One of the static libraries has been there since the start.
    pub(in crate::win) fn present_module(
        &mut self,
        image: &mut Image,
        request: &str,
        trace: bool,
    ) -> Result<Option<u64>> {
        let handle = self.module_by_name(image, request);
        if handle.is_some_and(|h| h == image.base || self.libraries.by_base(h).is_some()) {
            return Ok(handle);
        }
        let Some((name, _)) = local_name(request).filter(|(name, _)| self.is_static(name)) else {
            return Ok(handle);
        };
        let mut loads = Vec::new();
        if !self.prepare_library(image, &mut loads, name.clone(), name)? {
            return Ok(handle);
        }
        let base = loads[0].image.base;
        self.install_static(image, loads, trace)?;
        Ok(Some(base))
    }

    /// What a static library gives under this name to who asks with a handle that Black made for it, or 0.
    pub(in crate::win) fn static_proc(
        &mut self,
        image: &mut Image,
        module: u64,
        symbol: &str,
        trace: bool,
    ) -> Result<u64> {
        let mut names = self.modules.iter().filter(|(_, h)| **h == module);
        let name = names.next().map(|(name, _)| name.clone());
        let Some(name) = name.filter(|name| self.is_static(name)) else {
            return Ok(0);
        };
        let mut loads = Vec::new();
        let Guest::Target { address, .. } = self.guest_target(image, &name, symbol, &mut loads)?
        else {
            return Ok(0);
        };
        if !loads.is_empty() {
            self.install_static(image, loads, trace)?;
        }
        Ok(address)
    }

    pub(super) fn is_static(&self, name: &str) -> bool {
        (self.libraries.statics.contains(name)
            || self
                .libraries
                .below
                .values()
                .any(|deps| deps.contains(name)))
            && !(self.libraries.vulkan_imports_builtin && name == VULKAN)
    }

    /// Nothing unloads these.
    fn install_static(&mut self, image: &mut Image, loads: Vec<Load>, trace: bool) -> Result<()> {
        let start = self.libraries.entries.len();
        self.install_libraries(image, loads, trace, AfterAttach::Return)?;
        for library in &mut self.libraries.entries[start..] {
            library.refs = usize::MAX;
        }
        Ok(())
    }
}
