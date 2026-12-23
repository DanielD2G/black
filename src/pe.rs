mod aliases;
pub mod arena;
#[cfg(feature = "import-audit")]
mod audit;
pub(crate) mod dll;
use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::ops::Range;
use std::rc::Rc;

pub type Result<T> = std::result::Result<T, String>;
pub const RETURN: u64 = 0xffff_ffff_ffff_ff00;
pub const IMPORTS: u64 = 0xffff_0000_0000_0000;
pub(crate) const MAX_WINDOWS: usize = 16384;
const MAX_IMAGE: usize = 384 << 20;
const RESERVE: usize = 16 << 20;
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

fn import_symbol(img: &[u8], thunk: u64) -> Result<String> {
    if thunk >> 63 != 0 {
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
}

impl<T> From<Vec<T>> for Regions<T> {
    fn from(entries: Vec<T>) -> Self {
        Self {
            entries,
            order: OnceCell::new(),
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
    fn parse_mapped(file: &[u8], mapping: Option<dll::Mapping>) -> Result<Self> {
        Self::parse_image(file, mapping, false)
    }
    fn parse_image(file: &[u8], mapping: Option<dll::Mapping>, inspect: bool) -> Result<Self> {
        if bytes(file, 0, 2)? != b"MZ" {
            return Err("missing MZ header".into());
        }
        let pe = dword(file, 60)?;
        if bytes(file, pe, 4)? != b"PE\0\0" || word(file, pe + 4)? != 0x8664 {
            return Err("expected an AMD64 PE".into());
        }
        let n = word(file, pe + 6)? as usize;
        let opt = pe + 24;
        let size = word(file, pe + 20)? as usize;
        if !(1..=96).contains(&n) || size < 112 || word(file, opt)? != 0x20b {
            return Err("invalid PE32+ header".into());
        }
        let preferred = quad(file, opt + 24)?;
        let base = mapping.map_or(preferred, |m| m.base);
        let len = dword(file, opt + 56)?;
        let headers = dword(file, opt + 60)?;
        let dirs = dword(file, opt + 108)?;
        if !(4096..=MAX_IMAGE).contains(&len)
            || !(65536..=0x7fff_0000_0000).contains(&base)
            || !base.is_multiple_of(4096)
            || !len.is_multiple_of(4096)
            || headers > len
            || headers < opt + size + n * 40
            || 112 + dirs * 8 > size
        {
            return Err("invalid image layout or image exceeds 384 MiB".into());
        }
        let mut mem = arena::Arena::reserve(
            if mapping.is_some() {
                len
            } else {
                (len + RESERVE).next_multiple_of(arena::page_size())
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
                dword(file, opt + 112 + idx * 8)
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
            pe_hashes: vec![(
                base,
                len,
                <sha2::Sha256 as sha2::Digest>::digest(file).into(),
            )],
            main_len: mem.len(),
            permissions,
            readonly_end: gs,
            exports: if dir(0)? != 0 {
                let start = dir(0)?;
                let n = dword(file, opt + 116)?;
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
            exec: exec.into(),
            tls: vec![],
            imports: BTreeMap::new(),
            iat: vec![],
        };
        if mapping.is_some_and(|m| m.project) {
            return Ok(image);
        }
        if dir(2)? != 0 {
            let size = dword(file, opt + 112 + 2 * 8 + 4)?;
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
                    dword(file, opt + 116 + 5 * 8)?,
                    base.wrapping_sub(preferred),
                )?;
            }
        }
        image.load_imports(dir(1)?, len, mapping.map_or(0, |m| m.first_import))?;
        image.init_thread(dir(9)?, len, mapping.map_or(0, |m| m.tls_index))?;
        if mapping.is_none() {
            image.mem.sections(base as usize, &image.permissions);
        }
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
        for p in (dir..).step_by(20).take(1024) {
            let original = dword(img, p)?;
            let np = dword(img, p + 12)?;
            let iat = dword(img, p + 16)?;
            if np == 0 && iat == 0 && original == 0 {
                return Ok(());
            }
            let dll = name(img, np)?.to_ascii_lowercase();
            let start = if original == 0 { iat } else { original };
            for i in 0.. {
                let t = quad(img, start + i * 8)?;
                if t == 0 {
                    break;
                }
                if first + self.imports.len() >= 65536 {
                    return Err("too many imports".into());
                }
                let symbol = import_symbol(img, t)?;
                let addr = IMPORTS + (first + self.imports.len()) as u64 * 16;
                self.imports.insert(addr, format!("{dll}!{symbol}").into());
                let slot = iat + i * 8;
                self.iat.push(slot);
                img.get_mut(slot..slot + 8)
                    .ok_or("invalid IAT")?
                    .copy_from_slice(&addr.to_le_bytes());
            }
        }
        Err("unterminated imports".into())
    }

    fn init_thread(&mut self, t: usize, len: usize, index_id: u32) -> Result<()> {
        if index_id == 0 {
            let gs = self.gs;
            let peb = gs + 0x2000;
            let tls = gs + 0x4000;
            let data = gs + TLS_DATA;
            for (ptr, val) in [
                (gs + 8, self.stack + 0x108),
                (gs + 16, self.stack + 0x108 - (4 << 20)),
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
        }
        if t == 0 {
            return Ok(());
        }
        let img = &self.mem[..len];
        let start = quad(img, t)?;
        let finish = quad(img, t + 8)?;
        let index = quad(img, t + 16)?;
        let callbacks = quad(img, t + 24)?;
        let size = finish.checked_sub(start).ok_or("bad TLS template")?;
        if size > MAX_TLS || size + dword(img, t + 32)? as u64 > MAX_TLS {
            return Err("TLS exceeds reserve".into());
        }
        self.tls_size = size as usize + dword(img, t + 32)?;
        if callbacks != 0 {
            for n in 0..=128 {
                let ptr = callbacks
                    .checked_add(8 * n)
                    .ok_or("TLS callback overflow")?;
                let va = self.read64(ptr)?;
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
            && !matches!(w.protection, 1 | 0x104)
        {
            return Ok((w.offset + (va - w.start) as usize, Some(w.protection)));
        }
        for w in self.windows.iter() {
            let delta = va.wrapping_sub(w.start);
            if !matches!(w.protection, 1 | 0x104) && delta <= w.size && (n as u64) <= w.size - delta
            {
                return Ok((w.offset + delta as usize, None));
            }
        }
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
                Some(prot) => !matches!(prot, 4 | 0x40),
                None => self.windows.iter().any(|w| {
                    va.wrapping_sub(w.start) < w.size && !matches!(w.protection, 4 | 0x40)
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
    pub fn put64(&mut self, va: u64, v: u64) -> Result<()> {
        let p = self.writable(va, 8)?;
        self.mem[p..p + 8].copy_from_slice(&v.to_le_bytes());
        Ok(())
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
            return w.protection & 0x60 != 0;
        }
        self.windows
            .iter()
            .any(|w| w.protection & 0x60 != 0 && start < w.start + w.size && end > w.start)
    }
    pub fn code(&self, va: u64) -> Result<&[u8]> {
        let end = self
            .exec
            .iter()
            .find(|r| r.contains(&va))
            .map(|r| r.end)
            .or_else(|| {
                if let Some(w) = self.windows.distinct_view(va, 1) {
                    return (w.protection & 0x60 != 0).then(|| w.start + w.size);
                }
                self.windows
                    .iter()
                    .find(|w| w.protection & 0x60 != 0 && va.wrapping_sub(w.start) < w.size)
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
                        !matches!(w.protection, 1 | 0x104)
                            && va >= w.start
                            && va + n as u64 <= w.start + w.size
                    });
                    let expected = first.map(|w| w.offset + (va - w.start) as usize);
                    assert_eq!(img.offset(va, n).ok(), expected);
                    let readonly = img.windows.iter().any(|w| {
                        va >= w.start && va < w.start + w.size && !matches!(w.protection, 4 | 0x40)
                    });
                    assert_eq!(img.writable(va, n).ok(), expected.filter(|_| !readonly));
                    let executable = n != 0
                        && img.windows.iter().any(|w| {
                            va < w.start + w.size
                                && va + n as u64 > w.start
                                && w.protection & 0x60 != 0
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
