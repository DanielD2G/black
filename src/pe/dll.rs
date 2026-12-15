use super::*;

#[derive(Clone, Copy)]
pub(super) struct Mapping {
    pub base: u64,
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
    offset: usize,
    exports: Option<Range<usize>>,
}

pub(crate) fn layout(file: &[u8]) -> Result<(u64, usize)> {
    let pe = dword(file, 60)?;
    if word(file, pe + 22)? & 0x2000 == 0 {
        return Err("PE image is not a DLL".into());
    }
    let opt = pe + 24;
    let base = quad(file, opt + 24)?;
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

#[cfg(any(target_os = "android", test))]
impl Image {
    pub(crate) fn project_dll(&mut self, file: &[u8], handle: u64) -> Result<usize> {
        let (_, size) = layout(file)?;
        let end = handle
            .checked_add(size as u64)
            .ok_or("DLL projection overflow")?;
        if !handle.is_multiple_of(65536)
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
            project: true,
            first_import: 0,
            tls_index: 0,
        };
        let part = Self::parse_mapped(file, Some(mapping))?;
        let offset = self.mem.len();
        self.mem
            .try_reserve(size)
            .map_err(|_| "DLL projection backing store")?;
        self.mem.extend_from_slice(&part.mem);
        self.windows.push(Window {
            start: handle,
            size: size as u64,
            offset,
            protection: 2,
        });
        Ok(size)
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
        let part = Self::prepare(file, base, image.imports.len(), tls_index)?;
        Self::install_mapped(image, part, tls_index)
    }

    pub(crate) fn prepare(
        file: &[u8],
        base: u64,
        first_import: usize,
        tls_index: u32,
    ) -> Result<Image> {
        Image::parse_mapped(
            file,
            Some(Mapping {
                base,
                first_import,
                project: false,
                tls_index,
            }),
        )
    }

    pub(crate) fn install_mapped(image: &mut Image, part: Image, tls_index: u32) -> Result<Self> {
        let base = part.base;
        let size = part.mem.len();
        let offset = image.mem.len();
        image
            .mem
            .try_reserve(size)
            .map_err(|_| "DLL backing store")?;
        image.mem.extend_from_slice(&part.mem);
        image.exec.extend(part.exec);
        image.imports.extend(part.imports);
        image.iat.extend(part.iat.iter().map(|slot| offset + slot));
        image.windows.push(Window {
            start: base,
            size: size as u64,
            offset,
            protection: 4,
        });
        Ok(Self {
            base,
            size,
            offset,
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
            bytes(&image.mem, self.offset, self.size)?,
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
