//! A library that Black imitates has no file, only a handle. Programs also read
//! what a handle points to, so an image goes there: headers and a table of
//! exports, where each function has code that leads to the same place as
//! `GetProcAddress`. Few programs look, so it is made the first time that one
//! does, even if all it does is read the memory.
use super::*;
use std::cell::RefCell;

/// From one handle to the next. No image is larger.
pub(in crate::win) const SPACING: u64 = 128 << 10;

const PAGE: usize = 4096;
/// Between two functions. A program can put a jump over the first bytes of one.
const CODE: usize = 16;
const HEADER: usize = 0x80;
const READ: u8 = 2;
const EXECUTE: u8 = 0x20;

#[derive(Default)]
pub(in crate::win) struct Images {
    /// A module query can need the layout long before the first read.
    plans: RefCell<BTreeMap<u64, Rc<Plan>>>,
    /// The size of each image, by its handle.
    sizes: BTreeMap<u64, u64>,
    /// Import slots used only by the jump tables of these images.
    slots: Vec<Range<u64>>,
    /// What the program loaded by name.
    asked: BTreeSet<u64>,
}

impl Images {
    fn plan(&self, handle: u64, name: &str) -> Rc<Plan> {
        self.plans
            .borrow_mut()
            .entry(handle)
            .or_insert_with(|| Rc::new(Plan::new(name)))
            .clone()
    }

    /// The image that has this address.
    pub(in crate::win) fn at(&self, address: u64) -> Option<(u64, u64)> {
        let (&base, &size) = self.sizes.range(..=address).next_back()?;
        (address - base < size).then_some((base, size))
    }
}

/// Whether an image lists the function. The library of Steam that a session
/// brings has some that only `GetProcAddress` can reach.
fn offers(dll: &str, name: &str) -> bool {
    imports::public(dll, name) && System::builtin_import(&format!("{dll}!{name}"))
}

#[cfg(test)]
thread_local! {
    #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
    static EXPORT_LISTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The functions that `GetProcAddress` finds in a library, by name.
fn exports(dll: &str) -> impl Iterator<Item = String> {
    #[cfg(test)]
    EXPORT_LISTS.set(EXPORT_LISTS.get() + 1);
    static WORDS: &[&str] = include!(concat!(env!("OUT_DIR"), "/words.rs"));
    // Some libraries also answer for functions of these.
    let others = match dll {
        "kernel32.dll" => &["advapi32.dll"][..],
        "kernelbase.dll" => &["version.dll", "psapi.dll"],
        "api-ms-win-crt-math-l1-1-0.dll" | "api-ms-win-crt-private-l1-1-0.dll" => &["ucrtbase.dll"],
        _ => &[],
    };
    let mut found: BTreeSet<String> = std::iter::once(&api_set_host(dll))
        .chain(others)
        .flat_map(|dll| imports::names(dll))
        .chain(WORDS)
        .map(|&name| name.to_owned())
        .collect();
    if dll.starts_with("kernel") {
        found.extend(sync::interlocked::names());
    } else if dll == "opengl32.dll" {
        // It takes the names of its vertices and colors apart.
        found.extend(
            crate::wow::names()
                .filter(|n| n.starts_with("gl"))
                .map(str::to_owned),
        );
    }
    let dll = dll.to_owned();
    found.into_iter().filter(move |name| offers(&dll, name))
}

fn put(data: &mut [u8], at: usize, value: &[u8]) {
    data[at..at + value.len()].copy_from_slice(value);
}

fn put32(data: &mut [u8], at: usize, value: usize) {
    put(data, at, &(value as u32).to_le_bytes());
}

/// Where everything is in the image of a library.
struct Plan {
    /// The index in the table of functions and the name, or `#` and the number.
    names: Vec<(usize, String)>,
    functions: usize,
    cells: usize,
    directory: usize,
    size: usize,
}

impl Plan {
    fn new(dll: &str) -> Self {
        let (numbers, texts): (Vec<_>, Vec<_>) = exports(dll).partition(|n| n.starts_with('#'));
        let mut numbered: BTreeMap<_, _> = numbers
            .into_iter()
            .filter_map(|n| Some((n[1..].parse::<u16>().ok()?.checked_sub(1)? as usize, n)))
            .collect();
        let known: BTreeMap<_, _> = numbered
            .iter()
            .filter_map(|(&index, n)| Some((crate::wow::ordinal(dll, n)?, index)))
            .collect();
        let mut next = numbered.last_key_value().map_or(0, |(last, _)| last + 1);
        let mut names = Vec::with_capacity(numbered.len() + texts.len());
        let mut length = dll.len() + 1;
        for name in texts {
            length += name.len() + 1;
            let index = known.get(&*name).copied().unwrap_or_else(|| {
                next += 1;
                next - 1
            });
            numbered.remove(&index);
            names.push((index, name));
        }
        let count = names.len();
        names.extend(numbered);
        let word = crate::wow::word() as usize;
        let cells = (PAGE + names.len().max(1) * CODE).next_multiple_of(PAGE);
        let directory = cells + (names.len() * word).next_multiple_of(8);
        let end = directory + 40 + next * 4 + count * 6 + length;
        Self {
            names,
            functions: next,
            cells,
            directory,
            size: end.next_multiple_of(PAGE),
        }
    }

    fn write(&self, dll: &str, base: u64) -> Vec<u8> {
        let mut data = vec![0; self.size];
        self.headers(&mut data, base);
        let word = crate::wow::word() as usize;
        put(
            &mut data[..self.cells],
            PAGE,
            &vec![0xcc; self.cells - PAGE],
        );
        let functions = self.directory + 40;
        let named = self.names.iter().filter(|n| !n.1.starts_with('#')).count();
        let names = functions + self.functions * 4;
        let ordinals = names + named * 4;
        let mut text = ordinals + named * 2;
        for (i, (index, name)) in self.names.iter().enumerate() {
            // jmp [cell], by distance or, in 32 bits, by address.
            let (code, cell) = (PAGE + i * CODE, self.cells + i * word);
            let from = if word == 8 { code + 6 } else { 0 };
            let to = if word == 8 {
                cell
            } else {
                base as usize + cell
            };
            put(&mut data, code, &[0xff, 0x25]);
            put32(&mut data, code + 2, to - from);
            put32(&mut data, functions + index * 4, code);
            if i < named {
                put32(&mut data, names + i * 4, text);
                put(&mut data, ordinals + i * 2, &(*index as u16).to_le_bytes());
                put(&mut data, text, name.as_bytes());
                text += name.len() + 1;
            }
        }
        put(&mut data, text, dll.as_bytes());
        for (field, value) in [
            (12, text),
            (16, 1),
            (20, self.functions),
            (24, named),
            (28, functions),
            (32, names),
            (36, ordinals),
        ] {
            put32(&mut data, self.directory + field, value);
        }
        data
    }

    fn headers(&self, data: &mut [u8], base: u64) {
        let narrow = crate::wow::enabled();
        let optional = HEADER + 24;
        put(data, 0, b"MZ");
        put32(data, 60, HEADER);
        put(data, HEADER, b"PE\0\0");
        let (machine, magic, shift) = if narrow {
            (0x14c, 0x10b, 16)
        } else {
            (0x8664, 0x20b, 0)
        };
        let short = |data: &mut [u8], at, value: u16| put(data, at, &value.to_le_bytes());
        short(data, HEADER + 4, machine);
        short(data, HEADER + 6, 2);
        short(data, HEADER + 20, 240 - shift as u16);
        // A library that can run, and either wants 32 bits or knows large addresses.
        short(data, HEADER + 22, if narrow { 0x2102 } else { 0x2022 });
        short(data, optional, magic);
        data[optional + 2] = 14;
        put32(data, optional + 4, self.cells - PAGE);
        put32(data, optional + 8, self.size - self.cells);
        put32(data, optional + 20, PAGE);
        if narrow {
            put32(data, optional + 24, self.cells);
            put32(data, optional + 28, base as usize);
        } else {
            put(data, optional + 24, &base.to_le_bytes());
        }
        // The file, if there were one, has the same layout.
        put32(data, optional + 32, PAGE);
        put32(data, optional + 36, PAGE);
        for at in [40, 44, 48] {
            short(data, optional + at, if at == 48 { 6 } else { 10 });
        }
        put32(data, optional + 56, self.size);
        put32(data, optional + 60, PAGE);
        // For the console, and its data does not run.
        short(data, optional + 68, 3);
        short(data, optional + 70, 0x100);
        let directories = optional + 112 - shift;
        put32(data, directories - 4, 16);
        put32(data, directories, self.directory);
        put32(data, directories + 4, self.size - self.directory);
        for (i, (name, start, end, flags)) in [
            (".text", PAGE, self.cells, 0x6000_0020),
            (".rdata", self.cells, self.size, 0x4000_0040),
        ]
        .into_iter()
        .enumerate()
        {
            let at = directories + 128 + i * 40;
            put(data, at, name.as_bytes());
            for field in [8, 16] {
                put32(data, at + field, end - start);
                put32(data, at + field + 4, start);
            }
            put32(data, at + 36, flags);
        }
    }

    fn pages(&self) -> Vec<u8> {
        let mut pages = vec![READ; self.size / PAGE];
        pages[1..self.cells / PAGE].fill(EXECUTE);
        pages
    }
}

impl System {
    /// The handle for one more library that Black imitates.
    pub(super) fn next_handle(&self) -> u64 {
        self.module_base + self.modules.len() as u64 * SPACING
    }

    fn imitated(&self, handle: u64) -> Option<&str> {
        if !(self.module_base..self.client_base()).contains(&handle)
            || self.libraries.projected(handle, 1)
        {
            return None;
        }
        let (name, _) = self.modules.iter().find(|&(_, &h)| h == handle)?;
        // The file of the program goes first.
        self.libraries.named(name).is_none().then_some(name)
    }

    /// Makes the image that belongs at this address, if it is not there yet.
    /// Says whether there is something to read now.
    pub(crate) fn reveal(&mut self, image: &mut Image, address: u64) -> Result<bool> {
        let distance = address.wrapping_sub(self.module_base);
        if distance >= self.modules.len() as u64 * SPACING {
            return Ok(false);
        }
        let base = address - distance % SPACING;
        if !self.libraries.images.sizes.contains_key(&base) {
            let Some(name) = self.imitated(base).map(str::to_owned) else {
                return Ok(false);
            };
            let plan = self.libraries.images.plan(base, &name);
            let first = image.imports.len();
            if plan.size as u64 > SPACING || first + plan.names.len() > 65536 {
                return Err(format!("no room for the image of {name}"));
            }
            let word = crate::wow::word() as usize;
            let mut data = plan.write(&name, base);
            for i in 0..plan.names.len() {
                let import = crate::pe::IMPORTS + (first + i) as u64 * 16;
                let target = crate::wow::gate(import).to_le_bytes();
                put(&mut data, plan.cells + i * word, &target[..word]);
            }
            let slots = plan.names.iter().enumerate();
            let slots =
                slots.map(|(i, (_, f))| (plan.cells + i * word, format!("{name}!{f}").into()));
            image.place_image(base, &data, &plan.pages(), slots)?;
            let slot = |i: usize| crate::pe::IMPORTS + i as u64 * 16;
            self.libraries
                .images
                .slots
                .push(slot(first)..slot(image.imports.len()));
            self.bind_guest_code(image, first)?;
            self.libraries.images.sizes.insert(base, plan.size as u64);
        }
        Ok(self.libraries.images.at(address).is_some())
    }

    /// Whether a call that found nothing at this address would find something now.
    #[cold]
    pub(crate) fn reveal_for(&mut self, image: &mut Image, missed: u64) -> Result<bool> {
        Ok(self.libraries.images.at(missed).is_none() && self.reveal(image, missed)?)
    }

    /// A comparison may be the first to read two different images. Only
    /// repeat a read when it made a new image, never on a protection error.
    #[inline]
    pub(crate) fn read_with_images<T>(
        &mut self,
        image: &mut Image,
        mut read: impl FnMut(&Image) -> Result<T>,
    ) -> Result<T> {
        loop {
            image.missed.set(0);
            let result = read(image);
            if result.is_ok() {
                return result;
            }
            let missed = image.missed.get();
            if missed == 0 || !self.reveal_for(image, missed)? {
                return result;
            }
            image.sync_memory();
        }
    }

    /// The handle of the library that has this address.
    pub(in crate::win) fn library_at(
        &mut self,
        image: &mut Image,
        address: u64,
    ) -> Result<Option<u64>> {
        if let Some(library) = self.libraries.at(address) {
            return Ok(Some(library.module.base));
        }
        self.reveal(image, address)?;
        Ok(self.libraries.images.at(address).map(|(base, _)| base))
    }

    /// The table starts at ordinal one. Some names have no fixed ordinal
    /// until the layout assigns them one after the known numbers.
    pub(in crate::win) fn imitated_ordinal(&self, handle: u64, symbol: &str) -> Option<String> {
        let index = symbol
            .strip_prefix('#')?
            .parse::<u16>()
            .ok()?
            .checked_sub(1)?;
        let plan = self.libraries.images.plan(handle, self.imitated(handle)?);
        let (_, name) = plan.names.iter().find(|(i, _)| *i == usize::from(index))?;
        Some(name.clone())
    }

    /// The size of the image at a handle, without making it.
    pub(in crate::win) fn imitated_size(&self, handle: u64) -> Option<u64> {
        let made = self.libraries.images.sizes.get(&handle).copied();
        made.or_else(|| {
            let name = self.imitated(handle)?;
            Some(self.libraries.images.plan(handle, name).size as u64)
        })
    }

    /// Names and handles of the libraries that Black imitates and that the
    /// program would have in Windows: those that every program has, those that
    /// it imports and those that it loads.
    pub(in crate::win) fn imitated_modules(&self, image: &Image) -> Vec<(&str, u64)> {
        let mut found = vec![];
        let always = ["ntdll.dll", "kernel32.dll", "kernelbase.dll"];
        let mut last = "";
        let mut start = crate::pe::IMPORTS;
        let end = u64::MAX..u64::MAX;
        let imports = self
            .libraries
            .images
            .slots
            .iter()
            .chain([&end])
            .flat_map(|slots| {
                let range = start..slots.start;
                start = slots.end;
                image.imports.range(range)
            });
        let imported = imports.filter_map(|(_, import)| {
            let (dll, _) = import.split_once('!')?;
            (std::mem::replace(&mut last, dll) != dll).then_some(dll)
        });
        for dll in always.into_iter().chain(imported) {
            let dll = if dll.starts_with("api-ms-win-crt-") {
                "ucrtbase.dll"
            } else {
                dll
            };
            if let Some(handle) = self.module(dll) {
                found.push(handle);
            }
        }
        found.extend(&self.libraries.images.asked);
        let mut seen = BTreeSet::new();
        found
            .into_iter()
            .filter(|&handle| seen.insert(handle))
            .filter_map(|handle| Some((self.imitated(handle)?, handle)))
            .filter(|&(name, handle)| !self.libraries.images.plan(handle, name).names.is_empty())
            .collect()
    }

    pub(super) fn keep_loaded(&mut self, handle: u64) -> u64 {
        self.libraries.images.asked.insert(handle);
        handle
    }

    /// `LoadLibraryEx` for data and not for code. The low bits of the handle say so.
    pub(super) fn load_data(
        &mut self,
        image: &mut Image,
        request: &str,
        flags: u32,
    ) -> Result<u64> {
        if let Some((_, path)) = local_name(request)
            && self.files.library(&path)?.is_some()
        {
            set_error(image, 87)?;
            return Ok(0);
        }
        let Some(handle) = self.module(request).filter(|&h| self.imitated(h).is_some()) else {
            set_error(image, if flags & 0x62 == 0 { 126 } else { 2 })?;
            return Ok(0);
        };
        Ok(match flags & 0x62 {
            0 => self.keep_loaded(handle),
            data if data & 0x20 != 0 => handle | 2,
            _ => handle | 1,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(image: &Image, at: u64) -> String {
        let p = image.offset(at, 1).unwrap();
        let end = image.mem[p..].iter().position(|&b| b == 0).unwrap();
        String::from_utf8(image.mem[p..p + end].to_vec()).unwrap()
    }

    fn word(image: &Image, at: u64) -> u64 {
        let p = image.offset(at, 4).unwrap();
        u32::from_le_bytes(image.mem[p..p + 4].try_into().unwrap()).into()
    }

    /// The names and the addresses of the functions, as a program reads them.
    fn listed(image: &Image, base: u64) -> Vec<(String, u64)> {
        let nt = base + word(image, base + 0x3c);
        assert_eq!(word(image, nt), 0x4550);
        let directories = nt + if crate::wow::enabled() { 0x78 } else { 0x88 };
        let exports = base + word(image, directories);
        let field = |at| word(image, exports + at);
        let [functions, names, ordinals] = [0x1c, 0x20, 0x24].map(|at| base + field(at));
        (0..field(0x18))
            .map(|i| {
                let index = word(image, ordinals + i * 2) as u16;
                (
                    text(image, base + word(image, names + i * 4)),
                    base + word(image, functions + u64::from(index) * 4),
                )
            })
            .collect()
    }

    #[test]
    fn an_image_lists_what_a_program_finds_and_nothing_else() {
        let check = || {
            let image = crate::tests::vm(&[0xc3]).image;
            let mut sys = System::new(&image);
            sys.modules.insert("steam_api64.dll".into(), 0);
            // Every name that anything in Black or in the SDK of Windows has.
            let mut words: BTreeSet<_> = crate::wow::names().collect();
            words.extend(include!(concat!(env!("OUT_DIR"), "/words.rs")) as &[&str]);
            for dll in sys.modules.keys() {
                words.extend(imports::names(dll));
            }
            let mut most = 0;
            let mut missing = vec![];
            for dll in sys.modules.keys() {
                let plan = Plan::new(dll);
                most = most.max(plan.size);
                let mut names: Vec<_> = plan.names.iter().map(|(_, name)| &**name).collect();
                assert!(names.iter().all(|name| offers(dll, name)), "{dll}");
                names.retain(|name| !name.starts_with('#'));
                assert!(names.is_sorted_by(|a, b| a < b), "{dll}");
                let hidden = words.iter().filter(|n| {
                    !n.starts_with('#') && offers(dll, n) && names.binary_search(n).is_err()
                });
                missing.extend(hidden.map(|n| format!("{dll}!{n}")));
            }
            assert!(missing.is_empty(), "{missing:?}");
            assert!(most > 4 * PAGE && most as u64 <= SPACING * 3 / 4, "{most}");
        };
        check();
        crate::wow::narrow(check);
    }

    #[test]
    fn read_only_crt_calls_can_be_first_to_read_library_headers() {
        use crate::pe::IMPORTS;
        // mov rcx,rsi; mov rdx,rdi; mov rax,import; call rax; ret
        let mut code = vec![0x48, 0x89, 0xf1, 0x48, 0x89, 0xfa, 0x48, 0xb8];
        code.extend(IMPORTS.to_le_bytes());
        code.extend([0xff, 0xd0, 0xc3]);
        for (op, expected) in [("strlen", 2), ("strchr", 1), ("strncmp", 0)] {
            let mut v = crate::tests::vm(&code);
            v.image
                .imports
                .insert(IMPORTS, format!("ucrtbase.dll!{op}").into());
            let first = v.sys.modules["crypt32.dll"];
            v.cpu.gpr[6] = first;
            v.cpu.gpr[7] = if op == "strchr" {
                b'Z' as u64
            } else {
                v.sys.modules["winmm.dll"]
            };
            v.cpu.gpr[8] = 2;
            let result = if op == "strchr" {
                first + expected
            } else {
                expected
            };
            assert_eq!(v.run(), Ok(result), "{op}");
        }
    }

    #[test]
    fn the_first_read_of_a_handle_finds_an_image() {
        // mov rax,[handle+3ch]; ret
        let mut code = vec![0x48, 0xa1, 0, 0, 0, 0, 0, 0, 0, 0, 0xc3];
        let handle = crate::tests::vm(&code).sys.modules["dxgi.dll"];
        code[2..10].copy_from_slice(&(handle + 0x3c).to_le_bytes());
        let mut v = crate::tests::vm(&code);
        assert!(v.image.offset(handle, 2).is_err());
        assert_eq!(v.run(), Ok(HEADER as u64));
        let functions = listed(&v.image, handle);
        let names: Vec<_> = functions.iter().map(|(name, _)| &**name).collect();
        assert!(names.contains(&"CreateDXGIFactory2"), "{names:?}");
        for (name, address) in &functions {
            let p = v.image.offset(*address, 6).unwrap();
            assert_eq!(v.image.mem[p..p + 2], [0xff, 0x25], "{name}");
            let cell = address + 6 + word(&v.image, address + 2);
            let target = v.image.read64(cell).unwrap();
            assert_eq!(
                v.sys.resolve(&v.image, handle, name.clone()),
                Ok(target),
                "{name}"
            );
        }
        // Behind the image and behind the last handle there is nothing.
        let size = v.sys.imitated_size(handle).unwrap();
        assert_eq!(v.sys.reveal(&mut v.image, handle + size), Ok(false));
        let end = v.sys.next_handle();
        assert_eq!(v.sys.reveal(&mut v.image, end), Ok(false));
        assert_eq!(
            v.sys.reveal(&mut v.image, handle - SPACING * 200),
            Ok(false)
        );
    }

    #[test]
    fn listing_and_sizing_modules_share_one_export_list_per_library() {
        let v = crate::tests::vm(&[0xc3]);
        let before = EXPORT_LISTS.get();
        let modules = v.sys.imitated_modules(&v.image);
        for &(_, handle) in &modules {
            assert!(v.sys.imitated_size(handle).is_some());
            assert!(v.image.offset(handle, 1).is_err());
        }
        assert_eq!(v.sys.imitated_modules(&v.image), modules);
        assert_eq!(EXPORT_LISTS.get() - before, modules.len());
    }

    #[test]
    fn a_library_of_the_program_keeps_its_own_image() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let handle = sys.modules["dxgi.dll"];
        let mut file = crate::tests::pe(&[0xc3]);
        file[0x97] |= 0x20;
        file[0xb0..0xb8].copy_from_slice(&0x6_4000_0000_u64.to_le_bytes());
        sys.libraries.entries.push(Library {
            module: Module::install(&mut image, &file, 0x6_4000_0000, 1).unwrap(),
            path: r"C:\Game\dxgi.dll".into(),
            name: "dxgi.dll".into(),
            notify_threads: false,
            initialized: true,
            refs: 1,
            alive: true,
            dependencies: vec![],
        });
        assert_eq!(sys.reveal(&mut image, handle), Ok(false));
        assert_eq!(sys.imitated_size(handle), None);
    }
}
