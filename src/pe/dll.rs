use super::*;

#[derive(Clone, Copy)]
pub(super) struct Mapping {
    pub base: u64,
    /// The SHA-256 of the file, if someone has it.
    pub digest: Option<[u8; 32]>,
    pub first_import: usize,
    pub project: bool,
    pub tls_index: u32,
}

pub(crate) struct Module {
    pub base: u64,
    pub size: usize,
    pub entry: Option<u64>,
    pub tls: Vec<u64>,
    pub tls_template: Vec<u8>,
    pub tls_size: usize,
    pub tls_index: u32,
    pub imports: Range<usize>,
    offset: usize,
    exports: Option<Range<usize>>,
}

/// Whether the file is a DLL for the machine of the program.
pub(crate) fn is_dll(file: &[u8]) -> bool {
    Header::read(file).is_ok_and(|header| {
        header.narrow == crate::wow::enabled()
            && word(file, header.optional - 2).is_ok_and(|flags| flags & 0x2000 != 0)
    })
}

/// Whether Windows chooses an address for it, and not the file.
pub(crate) fn moves(file: &[u8]) -> bool {
    Header::read(file).is_ok_and(|header| {
        word(file, header.optional - 2).is_ok_and(|flags| flags & 1 == 0)
            && word(file, header.optional + 70).is_ok_and(|flags| flags & 0x40 != 0)
    })
}

pub(crate) fn layout(file: &[u8]) -> Result<(u64, usize)> {
    let header = Header::read(file)?;
    let opt = header.optional;
    if word(file, opt - 2)? & 0x2000 == 0 {
        return Err("PE image is not a DLL".into());
    }
    let base = header.base(file)?;
    let len = dword(file, opt + 56)?;
    if !(4096..=MAX_IMAGE).contains(&len)
        || !(65536..=0x7fff00000000).contains(&base)
        || !len.is_multiple_of(4096)
        || !base.is_multiple_of(65536)
    {
        return Err("invalid DLL layout".into());
    }
    Ok((base, len))
}

pub(super) fn relocate(data: &mut [u8], start: usize, size: usize, delta: u64) -> Result<()> {
    bytes(data, start, size)?;
    if !(8..=16 << 20).contains(&size) {
        return Err("invalid DLL relocation directory".into());
    }
    let end = start + size;
    let mut block = start;
    while block < end {
        let page = dword(data, block)?;
        let len = dword(data, block + 4)?;
        if !page.is_multiple_of(4096) || len < 8 || !len.is_multiple_of(2) || block + len > end {
            return Err("invalid DLL relocation block".into());
        }
        for slot in (block + 8..block + len).step_by(2) {
            let descriptor = word(data, slot)?;
            let p = page + (descriptor & 0xfff) as usize;
            match descriptor >> 12 {
                0 => (),
                10 => {
                    let value = quad(data, p)?.wrapping_add(delta);
                    data[p..p + 8].copy_from_slice(&value.to_le_bytes());
                }
                3 => {
                    let value = (dword(data, p)? as u32).wrapping_add(delta as u32);
                    data[p..p + 4].copy_from_slice(&value.to_le_bytes());
                }
                kind => return Err(format!("unsupported DLL relocation {kind}")),
            }
        }
        block += len;
    }
    Ok(())
}

#[cfg(any(black_steam, test))]
impl Image {
    pub(crate) fn project_dll(&mut self, file: &[u8], handle: u64) -> Result<usize> {
        let (_, size) = layout(file)?;
        let end = handle
            .checked_add(size as u64)
            .ok_or("DLL projection overflow")?;
        if end > self.jit_len() as u64
            || !handle.is_multiple_of(65536)
            || self.windows.len() >= crate::pe::MAX_WINDOWS
            || (handle < self.base + self.main_len as u64 && end > self.base)
            || self
                .windows
                .iter()
                .any(|w| handle < w.start + w.size && end > w.start)
        {
            return Err("DLL projection collision".into());
        }
        let mapping = Mapping {
            base: handle,
            digest: None,
            project: true,
            first_import: 0,
            tls_index: 0,
        };
        let part = Self::parse_mapped(file, Some(mapping))?;
        let offset = self.mem.offset(handle);
        self.protect_pages(handle, end, 4);
        self.mem[offset..offset + size].copy_from_slice(&part.mem[..size]);
        self.protect_pages(handle, end, 2);
        self.windows.push(Window {
            start: handle,
            size: size as u64,
            offset,
            protection: 2,
        });
        Ok(size)
    }
}

impl Image {
    /// Puts an image that is ready where nothing is, with one protection for each
    /// page. The slots of its imports are at `slots`.
    pub(crate) fn place_image(
        &mut self,
        base: u64,
        data: &[u8],
        pages: &[u8],
        slots: impl Iterator<Item = (usize, Rc<str>)>,
    ) -> Result<()> {
        let end = base + data.len() as u64;
        if end > self.jit_len() as u64
            || self
                .windows
                .iter()
                .any(|w| base < w.start + w.size && end > w.start)
        {
            return Err("library image collision".into());
        }
        if self.windows.len() + pages.len() > MAX_WINDOWS {
            return Err("library image windows".into());
        }
        // Another thread may be looking, and finds nothing or all of it.
        self.mem.stop_jit();
        let offset = self.mem.offset(base);
        self.protect_pages(base, end, 4);
        self.mem[offset..offset + data.len()].copy_from_slice(data);
        self.mem.sections(base as usize, pages);
        let mut first = 0;
        for run in pages.chunk_by(|a, b| a == b) {
            self.windows.push(Window {
                start: base + first as u64 * 4096,
                size: run.len() as u64 * 4096,
                offset: offset + first * 4096,
                protection: run[0].into(),
            });
            first += run.len();
        }
        self.mem.add_module(base..end);
        // Images of tests can have imports without a slot.
        self.iat.resize(self.imports.len(), 0);
        for (slot, name) in slots {
            self.imports
                .insert(IMPORTS + self.imports.len() as u64 * 16, name);
            self.iat.push(offset + slot);
        }
        Ok(())
    }
}

impl Module {
    #[cfg(test)]
    pub(crate) fn install(
        image: &mut Image,
        file: &[u8],
        base: u64,
        tls_index: u32,
    ) -> Result<Self> {
        let part = Self::prepare(file, None, base, image.imports.len(), tls_index)?;
        Self::install_mapped(image, part, tls_index)
    }

    pub(crate) fn prepare(
        file: &[u8],
        digest: Option<[u8; 32]>,
        base: u64,
        first_import: usize,
        tls_index: u32,
    ) -> Result<Image> {
        Image::parse_mapped(
            file,
            Some(Mapping {
                base,
                digest,
                first_import,
                project: false,
                tls_index,
            }),
        )
    }

    pub(crate) fn install_mapped(image: &mut Image, part: Image, tls_index: u32) -> Result<Self> {
        let base = part.base;
        let size = part.mem.len();
        let end = base + size as u64;
        if end > image.jit_len() as u64
            || (base < image.base + image.main_len as u64 && end > image.base)
            || image
                .windows
                .iter()
                .any(|w| base < w.start + w.size && end > w.start)
        {
            return Err("DLL address space collision".into());
        }
        let mut windows = Vec::new();
        let offset = image.mem.offset(base);
        let mut first = 0;
        while first < part.permissions.len() {
            let protection = part.permissions[first];
            let pages = part.permissions[first..]
                .iter()
                .take_while(|&&p| p == protection)
                .count();
            windows.push(Window {
                start: base + (first * 4096) as u64,
                size: (pages * 4096) as u64,
                offset: offset + first * 4096,
                protection: protection as u64,
            });
            first += pages;
        }
        if image.windows.len() + windows.len() > MAX_WINDOWS {
            return Err("DLL window budget".into());
        }
        image.protect_pages(base, end, 4);
        image.mem[offset..offset + size].copy_from_slice(&part.mem[..size]);
        image.mem.sections(base as usize, &part.permissions);
        image.windows.extend(windows);
        image.exec.extend(part.exec);
        image.mem.add_module(base..end);
        image.pe_hashes.extend(part.pe_hashes);
        let imports = image.iat.len()..image.iat.len() + part.iat.len();
        image.imports.extend(part.imports);
        image.iat.extend(part.iat.iter().map(|slot| offset + slot));
        Ok(Self {
            base,
            size,
            offset,
            imports,
            entry: (part.entry != base).then_some(part.entry),
            exports: part.exports,
            tls: part.tls,
            tls_index,
            tls_size: part.tls_size,
            tls_template: part.tls_template,
        })
    }

    pub(crate) fn contains(&self, address: u64) -> bool {
        address.wrapping_sub(self.base) < self.size as u64
    }

    pub(crate) fn export(&self, image: &Image, symbol: &str) -> Result<Option<Export>> {
        Image::export_at(
            image
                .mem
                .get(self.offset..self.offset + self.size)
                .ok_or("inaccessible DLL export directory")?,
            self.base,
            self.exports.as_ref(),
            symbol,
        )
    }
}

#[test]
fn bounded_dll_relocations() {
    let mut mapped = [0u8; 64];
    mapped[4] = 12;
    mapped[8..10].copy_from_slice(&0xa010u16.to_le_bytes());
    mapped[16..24].copy_from_slice(&0x180001234u64.to_le_bytes());
    relocate(&mut mapped, 0, 12, 0x20000000).unwrap();
    assert_eq!(quad(&mapped, 16).unwrap(), 0x1a0001234);
    assert!(relocate(&mut mapped, 0, 11, 1).is_err());
    mapped[8] = 60;
    assert!(relocate(&mut mapped, 0, 12, 1).is_err());
    mapped[4] = 0;
    assert!(relocate(&mut mapped, 0, 12, 1).is_err());
}

#[test]
fn dll_below_main_keeps_section_protections_and_revokes_execution() {
    let mut image = crate::tests::vm(&[0xc3]).image;
    let mut file = crate::tests::pe(&[0xc3]);
    file[0x97] |= 0x20;
    file[0x98 + 70] |= 0x40;
    file[0x98 + 240 + 39] = 0x60;
    let base = 0x2000_0000;
    let module = Module::install(&mut image, &file, base, 1).unwrap();
    let pc = module.entry.unwrap();
    assert_eq!(image.code(pc).unwrap()[0], 0xc3);
    assert!(image.writable(pc, 1).is_err());
    assert!(image.writable(base, 1).is_err());
    let p = image.offset(pc, 1).unwrap();
    assert_eq!(
        image.mem[p..p + 1].as_ptr(),
        image.jit_base().wrapping_add(pc as usize)
    );
    image
        .windows
        .iter_mut()
        .find(|w| w.start == pc)
        .unwrap()
        .protection = 4;
    image.protect_pages(pc, pc + 4096, 4);
    assert!(image.code(pc).is_err());
    assert!(image.writable(pc, 1).is_ok());
}
