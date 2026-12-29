use super::*;

type Lookup<T> = std::result::Result<T, u32>;
const BAD_DATA: u32 = 1812;
const DIRECTORY: usize = 1 << 31;

fn word(data: &[u8], p: usize) -> Lookup<usize> {
    Ok(u16::from_le_bytes(data.get(p..p + 2).ok_or(BAD_DATA)?.try_into().unwrap()) as usize)
}

fn dword(data: &[u8], p: usize) -> Lookup<usize> {
    Ok(u32::from_le_bytes(data.get(p..p + 4).ok_or(BAD_DATA)?.try_into().unwrap()) as usize)
}

enum Key {
    Id(u16),
    Name(String),
}

impl Key {
    fn read(image: &Image, p: u64, wide: bool) -> Lookup<Self> {
        if let Ok(id) = u16::try_from(p) {
            return Ok(Self::Id(id));
        }
        let name = string(image, p, wide).map_err(|_| 87u32)?;
        if let Some(id) = name.strip_prefix('#') {
            return id.parse().map(Self::Id).map_err(|_| 87);
        }
        Ok(Self::Name(name.to_uppercase()))
    }
}

struct Table<'a> {
    tree: &'a [u8],
    names: &'a [[u8; 8]],
    ids: &'a [[u8; 8]],
}

impl<'a> Table<'a> {
    fn open(tree: &'a [u8], offset: usize) -> Lookup<Self> {
        let n = word(tree, offset + 12)?;
        let count = n + word(tree, offset + 14)?;
        let start = offset + 16;
        let entries = tree.get(start..start + count * 8).ok_or(BAD_DATA)?;
        let (names, ids) = entries.as_chunks::<8>().0.split_at(n);
        Ok(Self { tree, names, ids })
    }

    fn id(&self, key: u16) -> Option<&[u8; 8]> {
        let index = self
            .ids
            .binary_search_by_key(&(key as u32), |row| {
                u32::from_le_bytes(row[..4].try_into().unwrap())
            })
            .ok()?;
        self.ids.get(index)
    }

    fn child(&self, key: &Key, missing: u32) -> Lookup<Self> {
        let entry = match key {
            Key::Id(id) => self.id(*id).ok_or(missing)?,
            Key::Name(name) => {
                let mut found = None;
                for row in self.names {
                    let at = dword(row, 0)?.checked_sub(DIRECTORY).ok_or(BAD_DATA)?;
                    let length = word(self.tree, at)?;
                    if length > 4096 {
                        continue;
                    }
                    let start = at + 2;
                    let text = self.tree.get(start..start + length * 2).ok_or(BAD_DATA)?;
                    let units = text
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .copied()
                        .map(u16::from_le_bytes);
                    if char::decode_utf16(units)
                        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
                        .flat_map(char::to_uppercase)
                        .eq(name.chars())
                    {
                        found = Some(row);
                        break;
                    }
                }
                found.ok_or(missing)?
            }
        };
        let offset = dword(entry, 4)?.checked_sub(DIRECTORY).ok_or(BAD_DATA)?;
        Self::open(self.tree, offset)
    }

    fn language(&self, lang: u16) -> Lookup<usize> {
        let primary = lang & 0x3ff;
        let mut entry = self.id(lang);
        if entry.is_none() && lang != primary {
            entry = self.id(primary);
        }
        if primary == 0 {
            let user = nls::languages::user();
            entry = entry
                .or_else(|| self.id(user.id as u16))
                .or_else(|| self.id(user.parent as u16))
                .or_else(|| self.id(0x409))
                .or_else(|| self.ids.first());
        } else if entry.is_none() {
            entry = self.id(0);
        }
        let leaf = dword(entry.ok_or(1815u32)?, 4)?;
        if leaf >= DIRECTORY || leaf + 16 > self.tree.len() {
            return Err(BAD_DATA);
        }
        Ok(leaf)
    }
}

pub(super) struct Resource {
    base: u64,
    address: u64,
    size: usize,
}

fn locate(img: &Image, base: u64, ty: &Key, name: &Key, lang: u16) -> Lookup<(u64, Resource)> {
    let read = |rva: usize, n| {
        let addr = base.checked_add(rva as u64).ok_or(BAD_DATA)?;
        let p = img.offset(addr, n).map_err(|_| BAD_DATA)?;
        img.mem.get(p..p + n).ok_or(BAD_DATA)
    };
    let dos = read(0, 64)?;
    let header = dword(dos, 60)?;
    let pe = read(header, 160)?;
    let size = dword(pe, 80)?;
    // The directories come sooner in the header of a 32-bit file.
    let (magic, shift) = if crate::wow::enabled() {
        (0x10b, 16)
    } else {
        (0x20b, 0)
    };
    if !dos.starts_with(b"MZ")
        || !pe.starts_with(b"PE\0\0")
        || word(pe, 20)? < 136 - shift
        || word(pe, 24)? != magic
        || dword(pe, 132 - shift)? < 3
        || header + 160 > size
        || (base == img.base && base + size as u64 > img.readonly_end)
    {
        return Err(BAD_DATA);
    }
    let start = dword(pe, 152 - shift)?;
    let length = dword(pe, 156 - shift)?;
    if start == 0 || start + length > size {
        return Err(BAD_DATA);
    }
    let mapped = read(0, size)?;
    let tree = &mapped[start..start + length];
    let leaf = Table::open(tree, 0)?
        .child(ty, 1813)?
        .child(name, 1814)?
        .language(lang)?;
    let rva = dword(tree, leaf)?;
    let size = dword(tree, leaf + 4)?;
    if rva == 0 || rva + size > mapped.len() {
        return Err(BAD_DATA);
    }
    Ok((
        base + (start + leaf) as u64,
        Resource {
            base,
            address: base + rva as u64,
            size,
        },
    ))
}

pub(super) fn bitmap(img: &Image, base: u64, name: u64, wide: bool) -> Option<&[u8]> {
    let key = Key::read(img, name, wide).ok()?;
    let (_, data) = locate(img, base, &Key::Id(2), &key, 0).ok()?;
    let p = img.offset(data.address, data.size).ok()?;
    img.mem.get(p..p + data.size)
}

impl System {
    pub(super) fn resource_call(&mut self, img: &mut Image, cpu: &Cpu, op: &str) -> Result<u64> {
        let [module, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        // The low bits say that a library was loaded for its data.
        let base = if module == 0 { img.base } else { module & !3 };
        let imitated = self.reveal(img, base)?;
        let find = || -> Lookup<_> {
            if base != img.base && !imitated && !self.libraries.mapped_bases().any(|m| m == base) {
                return Err(126);
            }
            let wide = op.ends_with('W');
            let (ty, name, lang) = if op.starts_with("FindResourceEx") {
                (b, c, d as u16)
            } else {
                (c, b, 0)
            };
            locate(
                img,
                base,
                &Key::read(img, ty, wide)?,
                &Key::read(img, name, wide)?,
                lang,
            )
        };
        if op.starts_with("Find") {
            match find() {
                Ok((handle, data)) => {
                    self.resources.insert(handle, data);
                    return Ok(handle);
                }
                Err(code) => set_error(img, code)?,
            }
        } else if let Some(data) = self.resources.get(&b).filter(|data| data.base == base) {
            return Ok(if op == "LoadResource" {
                data.address
            } else {
                data.size as u64
            });
        } else {
            set_error(img, BAD_DATA)?;
        }
        Ok(0)
    }
}

pub(super) fn dialog(img: &Image, base: u64, name: u64) -> bool {
    let base = if base == 0 { img.base } else { base };
    Key::read(img, name, true).is_ok_and(|key| locate(img, base, &Key::Id(5), &key, 0).is_ok())
}

pub(super) fn load_string(img: &mut Image, cpu: &Cpu) -> Result<u64> {
    let (module, id, out, cap) = (cpu.gpr[1], cpu.gpr[2] as u16, cpu.gpr[8], cpu.gpr[9] as i32);
    let base = if module == 0 { img.base } else { module };
    let find = || -> Lookup<(u64, usize)> {
        let (_, data) = locate(img, base, &Key::Id(6), &Key::Id(1 + (id >> 4)), 0)?;
        let i = img.offset(data.address, data.size).map_err(|_| BAD_DATA)?;
        let buf = &img.mem[i..i + data.size];
        let mut p = 0;
        for _ in 0..id % 16 {
            p += 2 + 2 * word(buf, p)?
        }
        let n = word(buf, p)?;
        if p + 2 + n * 2 > buf.len() {
            return Err(BAD_DATA);
        }
        Ok((data.address + p as u64 + 2, n))
    };
    if out == 0 || cap < 0 {
        return Ok(0);
    }
    let (src, n) = match find() {
        Ok(v) => v,
        Err(code) => {
            set_error(img, code)?;
            return Ok(0);
        }
    };
    if cap == 0 {
        img.put64(out, src)?;
        return Ok(n as u64);
    }
    let n = n.min(cap as usize - 1);
    let dst = img.writable(out, (n + 1) * 2)?;
    if n != 0 {
        let i = img.offset(src, n * 2)?;
        img.mem.copy_within(i..i + n * 2, dst)
    }
    img.mem[dst + n * 2..dst + n * 2 + 2].fill(0);
    Ok(n as u64)
}
