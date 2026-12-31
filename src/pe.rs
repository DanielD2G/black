mod aliases;
pub mod arena;
#[cfg(feature = "import-audit")]
mod audit;
pub(crate) mod dll;
use std::cell::{Cell, OnceCell};
use std::collections::BTreeMap;
use std::ops::Range;
use std::rc::Rc;

pub type Result<T> = std::result::Result<T, String>;
pub const RETURN: u64 = 0xffff_ffff_ffff_ff00;
pub const IMPORTS: u64 = 0xffff_0000_0000_0000;
/// The byte used by native code. Keep the full Windows flags in the region.
pub(crate) fn page_rights(protection: u64) -> u8 {
    if protection & 0x100 != 0 {
        return 1;
    }
    match protection as u8 {
        8 => 4,
        0x10 => 0x20,
        0x80 => 0x40,
        other => other,
    }
}

// Engines map their memory in small blocks, and each one is a window. A block takes
// up to two mappings of the host, and Linux allows 65530 of those in a process.
pub(crate) const MAX_WINDOWS: usize = 16384;
pub(crate) const MAX_IMAGE: usize = 384 << 20;
const RESERVE: usize = 16 << 20;
// The part of it that is the stack, unless the program asks for a larger one.
const MAIN_STACK: u64 = 4 << 20;
const MIN_STACK: u64 = 1 << 20;
pub(crate) const MAX_STACK: u64 = 256 << 20;
const TLS_DATA: u64 = 0x8000;
const MAX_TLS: u64 = 2 << 20;
pub(crate) const PARAMS_RESERVE: usize = 0x8000;

fn bytes(b: &[u8], p: usize, n: usize) -> Result<&[u8]> {
    b.get(p..p.saturating_add(n))
        .ok_or_else(|| format!("invalid range {p:#x}+{n:#x}"))
}
fn word(b: &[u8], p: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(bytes(b, p, 2)?.try_into().unwrap()))
}
fn dword(b: &[u8], p: usize) -> Result<usize> {
    Ok(u32::from_le_bytes(bytes(b, p, 4)?.try_into().unwrap()) as usize)
}
fn quad(b: &[u8], p: usize) -> Result<u64> {
    Ok(u64::from_le_bytes(bytes(b, p, 8)?.try_into().unwrap()))
}
fn name(b: &[u8], p: usize) -> Result<String> {
    let s = bytes(b, p, 1).and_then(|_| {
        b[p..]
            .split(|&v| v == 0)
            .next()
            .ok_or("missing string".into())
    })?;
    if s.len() > 512 || p + s.len() == b.len() || !s.is_ascii() {
        return Err("invalid PE name".into());
    }
    Ok(String::from_utf8(s.to_vec()).unwrap())
}

/// Where the two sizes of the optional header differ.
#[derive(Clone, Copy)]
pub(crate) struct Header {
    pub narrow: bool,
    pub optional: usize,
    /// The first directory, preceded by the number of them.
    pub directories: usize,
}

impl Header {
    pub(crate) fn read(file: &[u8]) -> Result<Self> {
        if bytes(file, 0, 2)? != b"MZ" {
            return Err("missing MZ header".into());
        }
        let pe = dword(file, 60)?;
        if bytes(file, pe, 4)? != b"PE\0\0" {
            return Err("missing PE header".into());
        }
        let narrow = match word(file, pe + 4)? {
            0x8664 => false,
            0x14c => true,
            _ => return Err("expected an AMD64 or i386 PE".into()),
        };
        let optional = pe + 24;
        if word(file, optional)? != if narrow { 0x10b } else { 0x20b } {
            return Err("invalid optional header".into());
        }
        Ok(Self {
            narrow,
            optional,
            directories: optional + if narrow { 96 } else { 112 },
        })
    }

    pub(crate) fn base(&self, file: &[u8]) -> Result<u64> {
        if self.narrow {
            Ok(dword(file, self.optional + 28)? as u64)
        } else {
            quad(file, self.optional + 24)
        }
    }

    /// The stack of a thread that asks for nothing else.
    fn stack(&self, file: &[u8]) -> Result<u64> {
        let size = if self.narrow {
            dword(file, self.optional + 72)? as u64
        } else {
            quad(file, self.optional + 72)?
        };
        Ok(size.clamp(MIN_STACK, MAX_STACK).next_multiple_of(65536))
    }
}

// An address as the program stores it.
fn pointer(b: &[u8], p: usize) -> Result<u64> {
    if crate::wow::enabled() {
        Ok(dword(b, p)? as u64)
    } else {
        quad(b, p)
    }
}

fn import_symbol(img: &[u8], thunk: u64) -> Result<String> {
    if thunk >> (crate::wow::word() * 8 - 1) != 0 {
        Ok(format!("#{}", thunk & 65535))
    } else if thunk >= img.len() as u64 {
        Err("invalid import RVA".into())
    } else {
        name(img, thunk as usize + 2)
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
#[repr(C)]
pub struct Window {
    pub start: u64,
    pub size: u64,
    pub offset: usize,
    pub protection: u64,
}
#[derive(Debug)]
pub struct Regions<T> {
    entries: Vec<T>,
    order: OnceCell<ViewOrder>,
    queried: Cell<bool>,
}

impl<T> From<Vec<T>> for Regions<T> {
    fn from(entries: Vec<T>) -> Self {
        Self {
            entries,
            order: OnceCell::new(),
            queried: Cell::new(false),
        }
    }
}

impl<T> std::ops::Deref for Regions<T> {
    type Target = Vec<T>;

    fn deref(&self) -> &Self::Target {
        &self.entries
    }
}

impl<T> std::ops::DerefMut for Regions<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.order.take();
        self.queried.set(false);
        &mut self.entries
    }
}

impl<T> IntoIterator for Regions<T> {
    type Item = T;
    type IntoIter = std::vec::IntoIter<T>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.into_iter()
    }
}

#[derive(Debug)]
pub(crate) struct ViewOrder {
    keys: Vec<(u64, usize)>,
    pub(crate) distinct: Vec<bool>,
}

impl Regions<Window> {
    pub(crate) fn order(&self) -> &ViewOrder {
        self.order.get_or_init(|| {
            let mut keys: Vec<_> = self.iter().enumerate().map(|(i, w)| (w.start, i)).collect();
            keys.sort_unstable_by_key(|&(start, _)| start);
            let mut distinct = vec![false; keys.len()];
            let mut high = 0;
            for (pos, &(start, i)) in keys.iter().enumerate() {
                let end = start.saturating_add(self[i].size);
                distinct[i] =
                    start >= high && keys.get(pos + 1).is_none_or(|&(next, _)| end <= next);
                high = high.max(end);
            }
            ViewOrder { keys, distinct }
        })
    }

    #[inline]
    fn distinct_view(&self, va: u64, n: usize) -> Option<&Window> {
        // A zero-length query can also match the end of the preceding view.
        if self.len() < 16 || n == 0 {
            return None;
        }
        let order = self.order();
        let pos = order
            .keys
            .partition_point(|&(start, _)| start <= va)
            .checked_sub(1)?;
        let (_, i) = order.keys[pos];
        let w = &self[i];
        let at = va - w.start;
        (order.distinct[i] && at < w.size && n as u64 <= w.size - at).then_some(w)
    }

    /// The first view containing the page, or the next base limiting a gap.
    pub(crate) fn at_or_after(&self, page: u64) -> Option<&Window> {
        // A single query after each allocation does not pay for sorting.
        // Walks can share the same index as ordinary guest memory accesses.
        if self.len() >= 16 && (self.order.get().is_some() || self.queried.replace(true)) {
            let order = self.order();
            let pos = order.keys.partition_point(|&(start, _)| start <= page);
            if pos == 0 {
                return Some(&self[order.keys[0].1]);
            }
            let (_, i) = order.keys[pos - 1];
            if order.distinct[i] {
                let w = &self[i];
                if page - w.start < w.size {
                    return Some(w);
                }
                return order.keys.get(pos).map(|&(_, i)| &self[i]);
            }
        }
        // Overlapping views have precedence in their original order.
        let mut next: Option<&Window> = None;
        for w in self.iter() {
            if page < w.start {
                if next.is_none_or(|old| w.start < old.start) {
                    next = Some(w);
                }
            } else if page - w.start < w.size {
                return Some(w);
            }
        }
        next
    }
}

#[test]
fn view_queries_preserve_overlap_order_gaps_and_invalidation() {
    let mut views: Regions<Window> = (1..=24)
        .rev()
        .map(|i| Window {
            start: i * 8192,
            size: 4096,
            ..Window::default()
        })
        .collect::<Vec<_>>()
        .into();
    for size in [4096, 16384, 0, 8192] {
        views[4].size = size;
        assert!(views.order.get().is_none());
        for page in (0u64..=26 * 8192).step_by(4096) {
            let expected = views
                .iter()
                .find(|w| page.wrapping_sub(w.start) < w.size)
                .or_else(|| {
                    views
                        .iter()
                        .filter(|w| w.start > page)
                        .min_by_key(|w| w.start)
                });
            assert_eq!(views.at_or_after(page), expected);
            if page == 0 {
                assert!(views.order.get().is_none());
            }
        }
        assert!(views.order.get().is_some());
    }
}

pub(crate) enum Export {
    Address(u64),
    Forward(String),
}

pub struct Image {
    pub(crate) pe_hashes: Vec<(u64, usize, [u8; 32])>,
    pub main_len: usize,
    pub(crate) permissions: Vec<u8>,
    pub(crate) readonly_end: u64,
    /// The last address that a call looked at and that has nothing.
    pub(crate) missed: Cell<u64>,
    pub exports: Option<Range<usize>>,
    pub windows: Regions<Window>,
    pub mem: arena::Arena,
    pub base: u64,
    pub entry: u64,
    pub tls: Vec<u64>,
    pub gs: u64,
    pub teb: u64,
    pub tid: u32,
    pub tls_template: Vec<u8>,
    pub tls_size: usize,
    pub version: Option<Range<usize>>,
    pub stack: u64,
    pub(crate) stack_reserve: u64,
    /// Whether the program can work with addresses over 2 GB.
    pub(crate) large_addresses: bool,
    pub imports: BTreeMap<u64, Rc<str>>,
    pub(crate) iat: Vec<usize>,
    pub exec: Regions<Range<u64>>,
}

impl Image {
    pub(crate) fn process_params(&self) -> u64 {
        self.gs + TLS_DATA + MAX_TLS
    }

    pub(crate) fn process_heap(&self) -> u64 {
        self.process_params() + PARAMS_RESERVE as u64
    }

    /// Where the stack of the first thread ends. The process heap goes on up to here.
    pub(crate) fn stack_limit(&self) -> u64 {
        self.stack + 0x108 - self.stack_reserve.max(MAIN_STACK)
    }

    pub(crate) fn crt_fmode(&self) -> u64 {
        // The process-wide int next to _commode, independent of the active TEB.
        self.gs + 0x6004
    }

    pub(crate) fn peb_lock(&self) -> u64 {
        self.gs + 0x3080
    }

    pub fn parse(file: &[u8]) -> Result<Self> {
        Self::parse_mapped(file, None)
    }
    // A standalone DLL can consist entirely of resources or forwarders.
    #[cfg(feature = "import-audit")]
    pub fn parse_for_imports(file: &[u8]) -> Result<Self> {
        Self::parse_image(file, None, true)
    }
    /// Replace the stack cookie that the linker left. A library may count on
    /// the loader for it: its entry point checks one before it sets its own.
    fn seed_cookie(&mut self, config: usize, len: usize, narrow: bool) {
        let (field, width, default) = if narrow {
            (0x3c, 4, 0xbb40_e64e)
        } else {
            (0x58, 8, 0x2b99_2ddf_a232)
        };
        let mem = &mut self.mem[..len];
        let read = |mem: &[u8], at: usize| {
            let bytes = mem.get(at..at.checked_add(width)?)?;
            let mut value = [0; 8];
            value[..width].copy_from_slice(bytes);
            Some(u64::from_le_bytes(value))
        };
        if config == 0 || dword(mem, config).is_ok_and(|size| size < field + width) {
            return;
        }
        let Some(at) = read(mem, config + field).and_then(|va| va.checked_sub(self.base)) else {
            return;
        };
        if read(mem, at as usize) != Some(default) {
            return;
        }
        use std::hash::{BuildHasher, RandomState};
        let random = RandomState::new().hash_one(self.base) & 0xffff_ffff_ffff;
        // Neither the default, nor one that a program takes for unset.
        let cookie = if random as u32 == default as u32 || random as u32 >> 16 == 0 {
            default + 1
        } else {
            random
        };
        mem[at as usize..][..width].copy_from_slice(&cookie.to_le_bytes()[..width]);
    }

    fn parse_mapped(file: &[u8], mapping: Option<dll::Mapping>) -> Result<Self> {
        Self::parse_image(file, mapping, false)
    }
    fn parse_image(file: &[u8], mapping: Option<dll::Mapping>, inspect: bool) -> Result<Self> {
        // This version uses the instructions of the processor.
        let digest = || <sha2_aot::Sha256 as sha2_aot::Digest>::digest(file).into();
        if let Some(known) = mapping.and_then(|m| m.digest) {
            return Self::parse_file(file, mapping, inspect, || known);
        }
        if file.len() < 512 << 10 {
            return Self::parse_file(file, mapping, inspect, digest);
        }
        // Whole files, up to 110 MB before the first frame. Another processor does it while this
        // one copies them.
        std::thread::scope(|scope| {
            let digest = scope.spawn(|| {
                #[cfg(target_os = "android")]
                let _anywhere = crate::native::affinity::Helper::new();
                digest()
            });
            Self::parse_file(file, mapping, inspect, || digest.join().unwrap())
        })
    }

    fn parse_file(
        file: &[u8],
        mapping: Option<dll::Mapping>,
        inspect: bool,
        digest: impl FnOnce() -> [u8; 32],
    ) -> Result<Self> {
        let header = Header::read(file)?;
        let opt = header.optional;
        let pe = opt - 24;
        // The first program decides the mode of the whole process. Whoever starts
        // another one checks that it is of the same kind.
        if mapping.is_none() {
            crate::wow::enable(header.narrow);
        } else if header.narrow != crate::wow::enabled() {
            return Err("DLL for another kind of program".into());
        }
        let n = word(file, pe + 6)? as usize;
        let size = word(file, pe + 20)? as usize;
        if !(1..=96).contains(&n) || size < header.directories - opt {
            return Err("invalid PE header".into());
        }
        let directories = header.directories;
        let preferred = header.base(file)?;
        let base = mapping.map_or(preferred, |m| m.base);
        let len = dword(file, opt + 56)?;
        let headers = dword(file, opt + 60)?;
        let dirs = dword(file, directories - 4)?;
        if !(4096..=MAX_IMAGE).contains(&len)
            || !(65536..=0x7fff_0000_0000).contains(&base)
            || !base.is_multiple_of(4096)
            || !len.is_multiple_of(4096)
            || headers > len
            || headers < opt + size + n * 40
            || directories - opt + dirs * 8 > size
        {
            return Err("invalid image layout or image exceeds 384 MiB".into());
        }
        let stack_reserve = header.stack(file)?;
        let mut mem = arena::Arena::reserve(
            if mapping.is_some() {
                len
            } else {
                let more = stack_reserve.saturating_sub(MAIN_STACK) as usize;
                (len + RESERVE + more).next_multiple_of(arena::page_size())
            },
            base as usize,
            mapping.is_none(),
        )?;
        let base = if mapping.is_none() {
            mem.origin() as u64
        } else {
            base
        };
        mem[..headers].copy_from_slice(bytes(file, 0, headers)?);
        let mut exec = vec![];
        let mut permissions = vec![4u8; mem.len().div_ceil(4096)];
        permissions[..len.div_ceil(4096)].fill(2);
        let mut end = headers;
        for i in 0..n {
            let h = opt + size + i * 40;
            let vs = dword(file, h + 8)?;
            let rva = dword(file, h + 12)?;
            let raw = dword(file, h + 16)?;
            let off = dword(file, h + 20)?;
            if rva < end || rva + vs.max(raw) > len {
                return Err(format!("invalid section {i}"));
            }
            end = rva + vs.max(raw);
            if raw > 0 {
                mem[rva..rva + raw].copy_from_slice(bytes(file, off, raw)?);
            }
            let flags = dword(file, h + 36)?;
            let executable = flags & 0x20000000 != 0;
            let writable = flags & 0x80000000 != 0;
            permissions[rva / 4096..end.div_ceil(4096)].fill(match (executable, writable) {
                (true, true) => 0x40,
                (true, false) => 0x20,
                (false, true) => 4,
                _ => 2,
            });
            if executable {
                exec.push(base + rva as u64..base + end as u64)
            }
        }
        let dir = |idx: usize| -> Result<usize> {
            if idx < dirs {
                dword(file, directories + idx * 8)
            } else {
                Ok(0)
            }
        };
        let entry = base + dword(file, opt + 16)? as u64;
        let dll = mapping.is_some() || inspect && word(file, pe + 22)? & 0x2000 != 0;
        if !(dll && entry == base || exec.iter().any(|r| r.contains(&entry))) {
            return Err("entry outside executable section".into());
        }
        let gs = base + len as u64;
        let stack = base + mem.len() as u64 - 0x108;
        let mut image = Self {
            pe_hashes: vec![(base, len, [0; 32])],
            main_len: mem.len(),
            permissions,
            readonly_end: gs,
            missed: Cell::new(0),
            exports: if dir(0)? != 0 {
                let start = dir(0)?;
                let n = dword(file, directories + 4)?;
                if n < 40 || start + n > len {
                    return Err("invalid export directory".into());
                }
                Some(start..start + n)
            } else {
                None
            },
            windows: vec![].into(),
            mem,
            base,
            entry,
            gs,
            teb: gs,
            tid: 1,
            tls_template: vec![],
            tls_size: 0,
            version: None,
            stack,
            stack_reserve,
            large_addresses: word(file, pe + 22)? & 0x20 != 0,
            exec: exec.into(),
            tls: vec![],
            imports: BTreeMap::new(),
            iat: vec![],
        };
        if mapping.is_some_and(|m| m.project) {
            return Ok(image);
        }
        if dir(2)? != 0 {
            let size = dword(file, directories + 2 * 8 + 4)?;
            image.version = find_version(&image.mem[..len], dir(2)?, size)?;
        }
        if base != preferred {
            if dir(5)? == 0 {
                if word(file, pe + 22)? & 1 != 0 || word(file, opt + 70)? & 0x40 == 0 {
                    return Err("PE requires relocation records".into());
                }
            } else {
                dll::relocate(
                    &mut image.mem[..len],
                    dir(5)?,
                    dword(file, directories + 4 + 5 * 8)?,
                    base.wrapping_sub(preferred),
                )?;
            }
        }
        image.load_imports(dir(1)?, len, mapping.map_or(0, |m| m.first_import))?;
        image.seed_cookie(dir(10)?, len, header.narrow);
        image.init_thread(dir(9)?, len, mapping.map_or(0, |m| m.tls_index))?;
        if mapping.is_none() {
            image.mem.sections(base as usize, &image.permissions);
        }
        image.pe_hashes[0].2 = digest();
        Ok(image)
    }

    pub fn export(&self, symbol: &str) -> Result<Option<u64>> {
        match self.export_target(symbol)? {
            Some(Export::Address(address)) => Ok(Some(address)),
            Some(Export::Forward(target)) => {
                Err(format!("forwarded export {target} requires a loader"))
            }
            None => Ok(None),
        }
    }

    pub(crate) fn export_target(&self, symbol: &str) -> Result<Option<Export>> {
        Self::export_at(
            &self.mem[..(self.gs - self.base) as usize],
            self.base,
            self.exports.as_ref(),
            symbol,
        )
    }
    fn export_at(
        data: &[u8],
        base: u64,
        range: Option<&Range<usize>>,
        symbol: &str,
    ) -> Result<Option<Export>> {
        let Some(range) = range else {
            return Ok(None);
        };
        let field = |offset| dword(data, range.start + offset);
        let entries = field(20)?;
        let slot = if let Some(ord) = symbol.strip_prefix('#').and_then(|s| s.parse::<u16>().ok()) {
            let Some(index) = (ord as usize).checked_sub(field(16)?) else {
                return Ok(None);
            };
            index
        } else {
            let (names, ordinals) = (field(32)?, field(36)?);
            let (mut lo, mut hi) = (0, field(24)?);
            let mut found = None;
            while lo < hi {
                let mid = (lo + hi) / 2;
                let p = dword(data, names + mid * 4)?;
                match name(data, p)?.as_str().cmp(symbol) {
                    std::cmp::Ordering::Less => lo = mid + 1,
                    std::cmp::Ordering::Greater => hi = mid,
                    std::cmp::Ordering::Equal => {
                        found = Some(word(data, ordinals + mid * 2)? as usize);
                        break;
                    }
                }
            }
            let Some(index) = found else {
                return Ok(None);
            };
            index
        };
        if slot >= entries {
            return Ok(None);
        }
        let offset = dword(data, field(28)? + slot * 4)?;
        if offset == 0 {
            return Ok(None);
        }
        if offset >= data.len() {
            return Err("invalid export address".into());
        }
        if range.contains(&offset) {
            let end = range.end.min(offset + 513);
            return Ok(name(&data[..end], offset).ok().map(Export::Forward));
        }
        Ok(Some(Export::Address(base + offset as u64)))
    }

    fn load_imports(&mut self, dir: usize, len: usize, first: usize) -> Result<()> {
        if dir == 0 {
            return Ok(());
        }
        let img = &mut self.mem[..len];
        let word = crate::wow::word() as usize;
        for p in (dir..).step_by(20).take(1024) {
            let original = dword(img, p)?;
            let np = dword(img, p + 12)?;
            let iat = dword(img, p + 16)?;
            if np == 0 && iat == 0 && original == 0 {
                return Ok(());
            }
            let mut dll = name(img, np)?.to_ascii_lowercase();
            // The own runtime of the program, see `bridge`.
            if crate::wow::enabled() && dll.starts_with("api-ms-win-crt-") {
                dll = "ucrtbase.dll".into();
            } else if crate::wow::enabled() && dll == "steam_api.dll" {
                dll = "steam_api64.dll".into();
            } else if let Some(contract) = dll.strip_prefix("black-crt-") {
                // From `wow::RUNTIME`, which means Black and not the program's.
                dll = format!("api-ms-win-crt-{contract}");
            }
            let start = if original == 0 { iat } else { original };
            for i in 0.. {
                let t = pointer(img, start + i * word)?;
                if t == 0 {
                    break;
                }
                if first + self.imports.len() >= 65536 {
                    return Err("too many imports".into());
                }
                let symbol = import_symbol(img, t)?;
                let addr = IMPORTS + (first + self.imports.len()) as u64 * 16;
                self.imports.insert(addr, format!("{dll}!{symbol}").into());
                let slot = iat + i * word;
                self.iat.push(slot);
                img.get_mut(slot..slot + word)
                    .ok_or("invalid IAT")?
                    .copy_from_slice(&crate::wow::gate(addr).to_le_bytes()[..word]);
            }
        }
        Err("unterminated imports".into())
    }

    fn init_thread(&mut self, t: usize, len: usize, index_id: u32) -> Result<()> {
        if index_id == 0 {
            let gs = self.gs;
            self.put32(self.crt_fmode(), 0x4000)?; // _O_TEXT
            let peb = gs + 0x2000;
            let tls = gs + 0x4000;
            let data = gs + TLS_DATA;
            for (ptr, val) in [
                (gs + 8, self.stack + 0x108),
                (gs + 16, self.stack_limit()),
                (gs + 0x30, gs),
                (gs + 0x40, std::process::id() as u64),
                (gs + 0x48, 1),
                (gs + 0x58, tls),
                (gs + 0x60, peb),
                (peb + 16, self.base),
                (peb + 0x20, self.process_params()),
                (peb + 0x30, self.process_heap()),
                (peb + 0x38, self.peb_lock()),
                (peb + 0x110, gs + 0x3000),
                (gs + 0x3008, u32::MAX as u64),
                (self.peb_lock() + 8, u32::MAX as u64),
                (tls, data),
            ] {
                self.put64(ptr, val)?;
            }
            if crate::wow::enabled() {
                crate::wow::prepare_process(self)?;
            }
        }
        if t == 0 {
            return Ok(());
        }
        let img = &self.mem[..len];
        let word = crate::wow::word() as usize;
        let start = pointer(img, t)?;
        let finish = pointer(img, t + word)?;
        let index = pointer(img, t + 2 * word)?;
        let callbacks = pointer(img, t + 3 * word)?;
        let zeros = dword(img, t + 4 * word)?;
        let size = finish.checked_sub(start).ok_or("bad TLS template")?;
        if size > MAX_TLS || size + zeros as u64 > MAX_TLS {
            return Err("TLS exceeds reserve".into());
        }
        self.tls_size = size as usize + zeros;
        if callbacks != 0 {
            for n in 0..=128 {
                let ptr = callbacks
                    .checked_add(word as u64 * n)
                    .ok_or("TLS callback overflow")?;
                let va = self.read_word(ptr)?;
                if va == 0 {
                    break;
                }
                if n == 128 || !self.exec.iter().any(|r| r.contains(&va)) {
                    return Err("invalid TLS callback".into());
                }
                self.tls.push(va);
            }
        }
        if size != 0 {
            let src = self.offset(start, size as usize)?;
            if src + size as usize > len {
                return Err("invalid TLS source".into());
            }
            self.tls_template = self.mem[src..src + size as usize].to_vec();
            if index_id == 0 {
                self.mem
                    .copy_within(src..src + size as usize, len + TLS_DATA as usize)
            }
        }
        let dest = self.offset(index, 4)?;
        if dest + 4 > len {
            return Err("invalid TLS index".into());
        }
        self.mem[dest..dest + 4].copy_from_slice(&index_id.to_le_bytes());
        Ok(())
    }

    fn mapped(&self, va: u64, n: usize) -> Result<(usize, Option<u64>)> {
        // A single access may cross adjacent committed Windows regions.
        if n > 0 && va < self.jit_len() as u64 && n <= self.jit_len() - va as usize {
            let p = self.mem.offset(va);
            if p >= self.main_len
                && p <= self.mem.len()
                && n <= self.mem.len() - p
                && let pages = self.mem.page_span(va as usize, n)
                && pages.iter().all(|&prot| prot > 1)
            {
                return Ok((
                    p,
                    Some(if pages.iter().all(|p| matches!(p, 4 | 0x40)) {
                        4
                    } else {
                        2
                    }),
                ));
            }
        }
        if let Some(w) = self.windows.distinct_view(va, n)
            && page_rights(w.protection) != 1
        {
            return Ok((w.offset + (va - w.start) as usize, Some(w.protection)));
        }
        for w in self.windows.iter() {
            let delta = va.wrapping_sub(w.start);
            if page_rights(w.protection) != 1 && delta <= w.size && (n as u64) <= w.size - delta {
                return Ok((w.offset + delta as usize, None));
            }
        }
        self.missed.set(va);
        Err(format!("guest memory {va:#x} ({n} bytes)"))
    }
    #[inline]
    pub fn offset(&self, va: u64, n: usize) -> Result<usize> {
        let p = va.wrapping_sub(self.base) as usize;
        if p <= self.main_len && n <= self.main_len - p {
            if n > 0
                && va < self.readonly_end
                && self.permissions[p >> 12..=(p + n - 1) >> 12].contains(&1)
            {
                return Err(format!("guest read protection {va:#x}"));
            }
            return Ok(p);
        }
        self.mapped(va, n).map(|(p, _)| p)
    }
    #[inline]
    pub fn writable(&self, va: u64, n: usize) -> Result<usize> {
        let p = va.wrapping_sub(self.base) as usize;
        let (p, unique_protection) = if p <= self.main_len && n <= self.main_len - p {
            (p, None)
        } else {
            self.mapped(va, n)?
        };
        if va < self.readonly_end
            && p < self.main_len
            && n > 0
            && self.permissions[p >> 12..=(p + n - 1) >> 12]
                .iter()
                .any(|&prot| !matches!(prot, 4 | 0x40))
        {
            return Err(format!("guest write protection {va:#x}"));
        }
        if p >= self.main_len
            && match unique_protection {
                Some(prot) => !matches!(page_rights(prot), 4 | 0x40),
                None => self.windows.iter().any(|w| {
                    va.wrapping_sub(w.start) < w.size
                        && !matches!(page_rights(w.protection), 4 | 0x40)
                }),
            }
        {
            return Err(format!("guest write protection {va:#x}"));
        }
        Ok(p)
    }
    pub fn read64(&self, va: u64) -> Result<u64> {
        let p = self.offset(va, 8)?;
        Ok(u64::from_le_bytes(self.mem[p..p + 8].try_into().unwrap()))
    }
    /// Read an address or handle as the program stores it.
    pub(crate) fn read_word(&self, va: u64) -> Result<u64> {
        let word = crate::wow::word() as usize;
        let p = self.offset(va, word)?;
        pointer(&self.mem[p..p + word], 0)
    }
    pub(crate) fn read32(&self, va: u64) -> Result<u32> {
        let p = self.offset(va, 4)?;
        Ok(u32::from_le_bytes(self.mem[p..p + 4].try_into().unwrap()))
    }
    pub(crate) fn put32(&mut self, va: u64, v: u32) -> Result<()> {
        let p = self.writable(va, 4)?;
        self.mem[p..p + 4].copy_from_slice(&v.to_le_bytes());
        Ok(())
    }
    pub fn put64(&mut self, va: u64, v: u64) -> Result<()> {
        let p = self.writable(va, 8)?;
        self.mem[p..p + 8].copy_from_slice(&v.to_le_bytes());
        Ok(())
    }
    /// Write an address or handle as the program stores it.
    pub(crate) fn put_word(&mut self, va: u64, v: u64) -> Result<()> {
        if crate::wow::enabled() {
            self.put32(va, v as u32)
        } else {
            self.put64(va, v)
        }
    }
    #[cfg(test)]
    pub(crate) fn touches_code(&self, start: u64, size: u64) -> bool {
        if size == 0 {
            return false;
        }
        let end = start.saturating_add(size);
        if self.exec.iter().any(|r| start < r.end && end > r.start) {
            return true;
        }
        if self.shared_code(start, end) {
            return true;
        }
        if let Some(w) = self.windows.distinct_view(start, size as usize) {
            return page_rights(w.protection) & 0x60 != 0;
        }
        self.windows.iter().any(|w| {
            page_rights(w.protection) & 0x60 != 0 && start < w.start + w.size && end > w.start
        })
    }
    /// Whether Windows can call this address: code, or a function of a 32-bit
    /// program behind its gate.
    pub(crate) fn callable(&self, va: u64) -> Result<()> {
        if crate::wow::is_gate(va) {
            return Ok(());
        }
        self.code(va).map(|_| ())
    }
    pub fn code(&self, va: u64) -> Result<&[u8]> {
        let end = self
            .exec
            .iter()
            .find(|r| r.contains(&va))
            .map(|r| r.end)
            .or_else(|| {
                if let Some(w) = self.windows.distinct_view(va, 1) {
                    return (page_rights(w.protection) & 0x60 != 0).then(|| w.start + w.size);
                }
                self.windows
                    .iter()
                    .find(|w| {
                        page_rights(w.protection) & 0x60 != 0 && va.wrapping_sub(w.start) < w.size
                    })
                    .map(|w| w.start + w.size)
            })
            .ok_or_else(|| format!("non-executable guest address {va:#x}"))?;
        let p = self.offset(va, 1)?;
        let n = ((end - va).min(1024) as usize).min(self.mem.end(p) - p);
        if n == 0 {
            return Err(format!("unmapped code at {va:#x}"));
        }
        Ok(&self.mem[p..p + n])
    }
}

fn find_version(img: &[u8], dir: usize, size: usize) -> Result<Option<Range<usize>>> {
    let range = version_entry(bytes(img, dir, size)?)?;
    if let Some(span) = range.as_ref() {
        bytes(img, span.start, span.len())?;
    }
    Ok(range)
}

pub(crate) fn version_entry(tree: &[u8]) -> Result<Option<Range<usize>>> {
    let mut offset = 0;
    for (level, key) in [Some(16), Some(1), None].into_iter().enumerate() {
        let n = word(tree, offset + 12)? as usize + word(tree, offset + 14)? as usize;
        let mut next = None;
        for i in 0..n {
            let p = offset + 16 + i * 8;
            let id = dword(tree, p)?;
            if key.is_none_or(|k| k == id) {
                next = Some(dword(tree, p + 4)?);
                break;
            }
        }
        let Some(child) = next else { return Ok(None) };
        if (child >> 31 != 0) != (level != 2) {
            return Err("invalid version tree".into());
        }
        offset = child & 0x7fff_ffff;
    }
    let data = dword(tree, offset)?;
    let length = dword(tree, offset + 4)?;
    Ok(Some(data..data + length))
}

#[test]
fn view_index_preserves_aliases_and_protection_across_edits() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let begin = 0x6400_0000;
    let backing = img.mem.len();
    img.mem.resize(backing + 32 * 8192, 0);
    for i in (0..24).rev() {
        img.windows.push(Window {
            start: begin + i * 8192,
            size: 8192,
            offset: backing + (i as usize) * 8192,
            protection: [4, 1, 2, 0x40, 0x20][i as usize % 5],
        });
    }
    let check = |img: &Image| {
        for i in 0..=48 {
            for delta in [0, 1, 4092, 4095] {
                let va = begin + i * 4096 + delta;
                for n in [0usize, 1, 4, 8, 4096, 4097, 8193] {
                    let first = img.windows.iter().find(|w| {
                        page_rights(w.protection) != 1
                            && va >= w.start
                            && va + n as u64 <= w.start + w.size
                    });
                    let expected = first.map(|w| w.offset + (va - w.start) as usize);
                    assert_eq!(img.offset(va, n).ok(), expected);
                    let readonly = img.windows.iter().any(|w| {
                        va >= w.start
                            && va < w.start + w.size
                            && !matches!(page_rights(w.protection), 4 | 0x40)
                    });
                    assert_eq!(img.writable(va, n).ok(), expected.filter(|_| !readonly));
                    let executable = n != 0
                        && img.windows.iter().any(|w| {
                            va < w.start + w.size
                                && va + n as u64 > w.start
                                && page_rights(w.protection) & 0x60 != 0
                        });
                    assert_eq!(img.touches_code(va, n as u64), executable);
                }
            }
        }
    };
    check(&img);
    img.windows.insert(
        0,
        Window {
            start: begin + 4096,
            size: 8192,
            offset: backing + 25 * 8192,
            protection: 0x20,
        },
    );
    check(&img);
    img.windows[0].protection = 4;
    img.windows[0].size = 4096;
    img.windows.swap(0, 24);
    check(&img);
    img.windows.remove(24);
    check(&img);
}

// Translations saved before the change of version are found by these digests.
#[test]
fn both_versions_of_the_digest_agree() {
    let data: Vec<u8> = (0..1 << 20)
        .map(|i: u32| (i * 7 + (i >> 9)) as u8)
        .collect();
    for len in [0, 1, 55, 56, 63, 64, 65, 119, 128, 4097, data.len()] {
        let old: [u8; 32] = <sha2::Sha256 as sha2::Digest>::digest(&data[..len]).into();
        let new: [u8; 32] = <sha2_aot::Sha256 as sha2_aot::Digest>::digest(&data[..len]).into();
        assert_eq!(old, new, "{len}");
    }
}

#[test]
fn version_range_must_be_inside_image() {
    let mut buf = [0u8; 128];
    for (i, id) in [16u8, 1, 9].into_iter().enumerate() {
        let p = i * 24;
        buf[p + 14] = 1;
        buf[p + 16] = id;
        buf[p + 20] = (p + 24) as u8;
        if i < 2 {
            buf[p + 23] = 128;
        }
    }
    buf[72] = 90;
    buf[76] = 38;
    assert_eq!(find_version(&buf, 0, 128), Ok(Some(90..128)));
    assert!(find_version(&buf, 0, 78).is_err());
    buf[76] = 39;
    assert!(find_version(&buf, 0, 128).is_err());
}

pub fn version_value(data: &[u8], path: &str) -> Result<Option<(usize, u32, bool)>> {
    let mut names = std::iter::once("VS_VERSION_INFO")
        .chain(path.split('\\').filter(|s| !s.is_empty()))
        .peekable();
    let mut p = 0;
    let mut end = data.len();
    while let Some(name) = names.next() {
        loop {
            if p + 6 > end {
                return Ok(None);
            }
            let block_end = p + word(data, p)? as usize;
            if block_end < p + 8 || block_end > end {
                return Err("invalid version block".into());
            }
            let len = word(data, p + 2)? as usize;
            let wide = word(data, p + 4)? == 1;
            let mut key = Vec::new();
            let mut k = p + 6;
            loop {
                if k + 2 > block_end {
                    return Err("unterminated version key".into());
                }
                let c = word(data, k)?;
                k += 2;
                if c == 0 {
                    break;
                }
                key.push(c)
            }
            if String::from_utf16_lossy(&key).eq_ignore_ascii_case(name) {
                let value = k.next_multiple_of(4);
                let last = value + len * if wide { 2 } else { 1 };
                if last > block_end {
                    return Err("invalid version value".into());
                }
                if names.peek().is_none() {
                    return Ok(Some((value, len as u32, wide)));
                }
                p = last.next_multiple_of(4);
                end = block_end;
                break;
            }
            p = block_end.next_multiple_of(4);
        }
    }
    Ok(None)
}
