use super::*;

const BAD_IMAGE: u32 = 193;
const ANY: u16 = 0xff;

fn word(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap())
}

fn dword(bytes: &[u8], at: usize) -> usize {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize
}

fn directory(file: &Data, source: &[u8], files: &Temporary) -> std::result::Result<Vec<u8>, u32> {
    let len = file.size(source, files);
    let read = |at: usize, buf: &mut [u8]| {
        if at > len || buf.len() > len - at {
            return Err(BAD_IMAGE);
        }
        file.read(at, buf, source, files).map_err(|e| io_error(&e))
    };
    let mut dos = [0; 64];
    read(0, &mut dos)?;
    if &dos[..2] != b"MZ" {
        return Err(BAD_IMAGE);
    }
    let pe = dword(&dos, 60);
    let mut header = [0; 24];
    read(pe, &mut header)?;
    if &header[..4] != b"PE\0\0" {
        return Err(BAD_IMAGE);
    }
    let mut opt = [0; 152];
    let size = usize::from(word(&header, 20)).min(opt.len());
    read(pe + 24, &mut opt[..size])?;
    let data = match word(&opt, 0) {
        0x10b => 96,
        0x20b => 112,
        _ => return Err(BAD_IMAGE),
    };
    if size < data {
        return Err(BAD_IMAGE);
    }
    if dword(&opt, data - 4) <= 4 {
        return Ok(Vec::new());
    }
    if size < data + 40 {
        return Err(BAD_IMAGE);
    }
    // Unlike the other PE directories, the certificate address is a file offset.
    let start = dword(&opt, data + 32);
    let bytes = dword(&opt, data + 36);
    if (start, bytes) == (0, 0) {
        return Ok(Vec::new());
    }
    if !start.is_multiple_of(8)
        || start < pe + 24 + usize::from(word(&header, 20))
        || !(8..=MAX_IO).contains(&bytes)
        || start + bytes > len
    {
        return Err(BAD_IMAGE);
    }
    let mut table = vec![0; bytes];
    read(start, &mut table)?;
    Ok(table)
}

fn visit<'a>(mut bytes: &'a [u8], mut f: impl FnMut(u32, &'a [u8])) -> bool {
    let mut index = 0;
    while !bytes.is_empty() {
        if bytes.len() < 8 {
            return false;
        }
        let len = dword(bytes, 0);
        let span = len.next_multiple_of(8);
        if len < 8 || span > bytes.len() {
            return false;
        }
        f(index, &bytes[..len]);
        index += 1;
        bytes = &bytes[span..];
    }
    true
}

impl System {
    pub(in crate::win) fn certificate(
        &self,
        op: &str,
        cpu: &Cpu,
        image: &mut Image,
        source: &[u8],
    ) -> Result<u64> {
        let [handle, arg, out, extra] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let Some(file) = self.files.handles.get(&handle) else {
            return failure(image, 6, 0);
        };
        if file.access & READ == 0 || file.data.directory() {
            return failure(image, 5, 0);
        }
        let table = match directory(&file.data, source, &self.files.files) {
            Ok(t) => t,
            Err(code) => return failure(image, code, 0),
        };
        if op == "ImageEnumerateCertificates" {
            let cap = if extra == 0 {
                0
            } else {
                get32(
                    image,
                    cpu.gpr[4].checked_add(40).ok_or("certificate arguments")?,
                )? as usize
            };
            let mut count = 0u32;
            let mut indices = Vec::new();
            if !visit(&table, |index, entry| {
                if arg as u16 == ANY || arg as u16 == word(entry, 6) {
                    count += 1;
                    if indices.len() < cap {
                        indices.push(index);
                    }
                }
            }) {
                return failure(image, BAD_IMAGE, 0);
            }
            if out == 0 || image.writable(out, 4).is_err() {
                return failure(image, 87, 0);
            }
            if !indices.is_empty() {
                let bytes = indices.len() * 4;
                let Ok(p) = image.writable(extra, bytes) else {
                    return failure(image, 998, 0);
                };
                for (slot, id) in image.mem[p..p + bytes]
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(indices)
                {
                    slot.copy_from_slice(&id.to_le_bytes());
                }
            }
            put32(image, out, count)?;
            return Ok(1);
        }
        let mut entry = None;
        if !visit(&table, |index, record| {
            if index == arg as u32 {
                entry = Some(record);
            }
        }) {
            return failure(image, BAD_IMAGE, 0);
        }
        let Some(record) = entry else {
            return failure(image, 1413, 0);
        };
        let bytes = if op == "ImageGetCertificateData" {
            let Ok(cap) = get32(image, extra) else {
                return failure(image, 87, 0);
            };
            if put32(image, extra, record.len() as u32).is_err() {
                return failure(image, 998, 0);
            }
            if out == 0 || (cap as usize) < record.len() {
                return failure(image, 122, 0);
            }
            record
        } else {
            &record[..8]
        };
        let Ok(p) = image.writable(out, bytes.len()) else {
            return failure(image, 998, 0);
        };
        image.mem[p..p + bytes.len()].copy_from_slice(bytes);
        Ok(1)
    }
}

impl System {
    pub(in crate::win) fn trust_file(
        &mut self,
        path: Option<&str>,
        handle: u64,
        source: &[u8],
    ) -> Option<Vec<u8>> {
        let opened;
        let path = path.map(|s| self.files.path(s)).transpose().ok()?;
        let file = if handle != 0 && handle != u64::MAX {
            let f = self.files.handles.get(&handle)?;
            if f.access & READ == 0 || path.as_ref().is_some_and(|name| name != &f.path) {
                return None;
            }
            &f.data
        } else {
            opened = self.input(path.as_deref()?).ok()?;
            &opened
        };
        let len = file.size(source, &self.files.files);
        if file.directory() || !(64..=MAX_IO).contains(&len) {
            return None;
        }
        let mut bytes = vec![0; len];
        file.read(0, &mut bytes, source, &self.files.files).ok()?;
        Some(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ENUM: &str = "ImageEnumerateCertificates";
    const HEADER: &str = "ImageGetCertificateHeader";
    const DATA: &str = "ImageGetCertificateData";

    fn signed_image() -> Vec<u8> {
        let mut bytes = crate::tests::pe(&[0xc3]);
        bytes[0x98 + 144..0x98 + 148].copy_from_slice(&1024u32.to_le_bytes());
        bytes[0x98 + 148..0x98 + 152].copy_from_slice(&24u32.to_le_bytes());
        bytes.extend([
            8, 0, 0, 0, 0, 1, 1, 0, 11, 0, 0, 0, 0, 2, 2, 0, 42, 43, 44, 0, 0, 0, 0, 0,
        ]);
        bytes
    }

    #[test]
    fn filter_and_lengths_preserve_file_position_and_guest_bounds() {
        let mut vm = crate::tests::vm(&[0xc3]);
        let mut sys = System::new(&vm.image);
        let (cpu, img) = (&mut vm.cpu, &mut vm.image);
        let source = signed_image();
        let p = img.stack - 192;
        let id = 0x71;
        sys.files.handles.insert(
            id,
            Handle {
                file: Rc::new(OpenFile {
                    path: "sample.exe".into(),
                    data: Data::Exe,
                    pos: Cell::new(19),
                    access: READ,
                    deny: 0,
                    append: false,
                    delete_on_close: false,
                }),
                stream: None,
                overlapped: false,
                completion: None,
                skip_completion: false,
                enumeration: None,
                handle_flags: 0,
            },
        );
        cpu.gpr[1] = id;
        cpu.gpr[2] = 0xff;
        cpu.gpr[4] = p - 64;
        put32(img, p - 24, 1).unwrap();
        cpu.gpr[8] = p;
        cpu.gpr[9] = p + 16;
        img.put64(p + 16, u64::MAX).unwrap();
        assert_eq!(sys.certificate(ENUM, cpu, img, &source), Ok(1));
        assert_eq!(get32(img, p), Ok(2));
        assert_eq!(img.read64(p + 16), Ok(0xffffffff00000000));
        cpu.gpr[2] = 2;
        assert_eq!(sys.certificate(ENUM, cpu, img, &source), Ok(1));
        assert_eq!(get32(img, p), Ok(1));
        assert_eq!(get32(img, p + 16), Ok(1));
        cpu.gpr[2] = 1;
        img.put64(p + 8, u64::MAX).unwrap();
        assert_eq!(sys.certificate(HEADER, cpu, img, &source), Ok(1));
        assert_eq!(get32(img, p), Ok(11));
        assert_eq!(img.read64(p + 8), Ok(u64::MAX));
        assert_eq!(sys.certificate(DATA, cpu, img, &source), Ok(0));
        assert_eq!(get32(img, p + 16), Ok(11));
        assert_eq!(get32(img, img.teb + 0x68), Ok(122));
        assert_eq!(sys.certificate(DATA, cpu, img, &source), Ok(1));
        assert_eq!(get32(img, p + 8), Ok(0xff2c2b2a));
        assert_eq!(sys.files.handles[&id].pos.get(), 19);
        cpu.gpr[2] = 2;
        assert_eq!(sys.certificate(DATA, cpu, img, &source), Ok(0));
        cpu.gpr[1] = 0;
        assert_eq!(sys.certificate(ENUM, cpu, img, &source), Ok(0));
        assert_eq!(get32(img, img.teb + 0x68), Ok(6));
    }

    #[test]
    fn reject_invalid_pe_lengths_and_nonprogressing_records() {
        let tmp = Temporary::default();
        let bytes = signed_image();
        assert!(
            directory(&Data::Exe, &crate::tests::pe(&[0xc3]), &tmp)
                .unwrap()
                .is_empty()
        );
        for n in [0, 60, 136, 288, 1024, 1047] {
            assert_eq!(directory(&Data::Exe, &bytes[..n], &tmp), Err(BAD_IMAGE));
        }
        for n in [0, 1, 7, 17, u32::MAX] {
            let mut bytes = signed_image();
            bytes[1032..1036].copy_from_slice(&n.to_le_bytes());
            assert!(!visit(&bytes[1024..], |_, _| {}));
        }
    }
}
