use super::*;

// MSVC x64 stores the catchable type array and descriptors as image-relative offsets.
pub(super) struct Thrown<'a> {
    pub(super) name: &'a str,
    pub(super) descriptor: u64,
    pub(super) object: u64,
    pub(super) destructor: u64,
    pub(super) qualifiers: u32,
}

fn il2cpp_class(img: &Image, wrapper: u64) -> Option<(&str, &str)> {
    let object = |addr: u64, size| {
        if addr == 0 || !addr.is_multiple_of(8) {
            return None;
        }
        let p = img.offset(addr, size).ok()?;
        img.mem.get(p..p + size)
    };
    let pointer =
        |data: &[u8], off: usize| u64::from_le_bytes(data[off..off + 8].try_into().unwrap());
    let ex = pointer(object(wrapper, 8)?, 0);
    let class = pointer(object(ex, 16)?, 0);
    let fields = object(class, 128)?;
    // IL2CPP x64 reference classes point element_class, castClass and klass back to themselves.
    if [64, 72, 120]
        .iter()
        .any(|&off| pointer(fields, off) != class)
    {
        return None;
    }
    let text = |off| {
        let ptr = pointer(fields, off);
        if ptr == 0 {
            return None;
        }
        std::str::from_utf8(byte_string(img, ptr, 97, None).ok()?).ok()
    };
    let name = text(16)?;
    let namespace = text(24)?;
    let identifier = |s: &str| {
        matches!(s.as_bytes().first(), Some(b'a'..=b'z' | b'A'..=b'Z' | b'_'))
            && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
    };
    if !identifier(name) || (!namespace.is_empty() && !namespace.split('.').all(identifier)) {
        return None;
    }
    Some((namespace, name))
}

/// The tables of a throw hold 32-bit offsets from its image, or the addresses
/// themselves in a 32-bit program.
fn thrown(img: &Image, args: u64, wide: bool) -> Option<(String, Option<String>)> {
    let word = if wide { 8 } else { 4 };
    let pointer = |at: u64| {
        if wide {
            img.read64(at).ok()
        } else {
            img.read32(at).ok().map(u64::from)
        }
    };
    let argument = |i: u64| pointer(args.checked_add(i * word)?);
    let field = |at: u64, i: u64| img.read32(at.checked_add(4 * i)?).ok();
    let base = if wide { argument(3)? } else { 0 };
    let table = |at: u64, i: u64| base.checked_add(field(at, i)?.into());
    let text = |at: u64| {
        let bytes = byte_string(img, at, 256, Some(256)).ok()?;
        Some(String::from_utf8_lossy(bytes).escape_debug().to_string())
    };
    let (object, info) = (argument(1)?, argument(2)?);
    let list = table(info, 3)?;
    // The type itself comes first and then its bases, with their place in the object.
    let kind = |i: u64| {
        let entry = table(list, 1 + i)?;
        let name = text(table(entry, 1)?.checked_add(2 * word)?)?;
        let place = object.wrapping_add(field(entry, 2)? as i32 as u64);
        let direct = field(entry, 3)? == u32::MAX;
        name.starts_with('.').then_some((name, place, direct))
    };
    let count = u64::from(field(list, 0)?.min(64));
    let (name, ..) = kind(0).filter(|_| count != 0)?;
    // Its pointer to the text follows the one to its virtual functions.
    let says = (0..count)
        .map_while(kind)
        .find(|(name, _, direct)| *direct && name == ".?AVexception@std@@")
        .and_then(|(_, place, _)| text(pointer(place.checked_add(word)?)?));
    Some((name, says))
}

impl System {
    // Standalone programs may have an FH4 thunk but no runtime to bind it to.
    pub(crate) fn missing_frame_handler(&mut self, image: &Image) -> bool {
        const DLL: &str = "vcruntime140_1.dll";
        if let Some(missing) = self.libraries.missing_frame_handler {
            return missing;
        }
        let missing = self.libraries.named(DLL).is_none()
            && image.imports.values().enumerate().any(|(i, name)| {
                name.as_ref() == "vcruntime140_1.dll!__CxxFrameHandler4"
                    && image.iat.get(i) != Some(&usize::MAX)
            })
            && matches!(self.files.library_entry(DLL), Ok(None));
        self.libraries.missing_frame_handler = Some(missing);
        missing
    }

    pub(crate) fn diagnostic_exception_type(&self, img: &Image, args: u64) -> Option<String> {
        let Some(record) = self.throw_record(img, args, true) else {
            return self.exception_type(img, args).map(str::to_owned);
        };
        let native = record.name;
        if matches!(
            native,
            ".?AUIl2CppExceptionWrapper@@" | ".?AVIl2CppExceptionWrapper@@"
        ) && let Some((namespace, name)) = il2cpp_class(img, record.object)
        {
            let separator = if namespace.is_empty() { "" } else { "." };
            return Some(format!("{native}<{namespace}{separator}{name}>"));
        }
        Some(native.to_owned())
    }

    fn exception_type<'i>(&self, img: &'i Image, args: u64) -> Option<&'i str> {
        self.throw_record(img, args, false)
            .map(|record| record.name)
    }

    /// The type of a C++ throw that nobody took, and what its `std::exception` says.
    /// `args` are the words of its record.
    #[cold]
    pub(crate) fn thrown(&self, img: &Image, args: u64) -> Option<(String, Option<String>)> {
        let wide = !crate::wow::enabled();
        let (name, text) = thrown(img, args, wide)?;
        let managed = wide.then(|| self.diagnostic_exception_type(img, args));
        Some((managed.flatten().unwrap_or(name), text))
    }

    pub(super) fn throw_record<'i>(
        &self,
        img: &'i Image,
        args: u64,
        dispatch: bool,
    ) -> Option<Thrown<'i>> {
        let p = img.offset(args, 32).ok()?;
        let value =
            |off: usize| u64::from_le_bytes(img.mem[p + off..p + off + 8].try_into().unwrap());
        let info = value(16);
        let base = value(24);
        let size = if base == img.base {
            img.gs.checked_sub(base)?
        } else {
            let module = &self.libraries.at(base)?.module;
            if module.base != base {
                return None;
            }
            module.size as u64
        };
        let offset = |addr: u64, len: usize| {
            let end = addr.checked_sub(base)?.checked_add(len as u64)?;
            if end > size {
                return None;
            }
            img.offset(addr, len).ok()
        };
        let word = |addr| {
            let off = offset(addr, 4)?;
            Some(u32::from_le_bytes(img.mem[off..off + 4].try_into().ok()?))
        };
        let pointer = |addr| base.checked_add(u64::from(word(addr)?));
        let list = pointer(info.checked_add(12)?)?;
        if !(1..=256).contains(&word(list)?) {
            return None;
        }
        let first = pointer(list.checked_add(4)?)?;
        let desc = pointer(first.checked_add(4)?)?;
        let name = desc.checked_add(16)?;
        let start = offset(name, 1)?;
        if img.mem[start] != b'.' {
            return None;
        }
        for i in 1..128 {
            let at = offset(name.checked_add(i as u64)?, 1)?;
            let ch = img.mem[at];
            if ch == 0 {
                if i < 2 {
                    return None;
                }
                let start = offset(name, i)?;
                let name = std::str::from_utf8(&img.mem[start..start + i]).ok()?;
                let object = value(8);
                let mut destructor = 0;
                let mut qualifiers = 0;
                if dispatch {
                    offset(info, 16)?;
                    offset(first, 28)?;
                    qualifiers = word(info)?;
                    if !matches!(value(0), 0x19930520..=0x19930522)
                        || word(list)? != 1
                        || qualifiers & !3 != 0
                        || word(first)? != 0
                        || word(first + 8)? != 0
                        || word(first + 12)? != u32::MAX
                        || word(first + 16)? != 0
                        || word(first + 20)? == 0
                    {
                        return None;
                    }
                    img.offset(object, word(first + 20)? as usize).ok()?;
                    if word(info + 4)? != 0 {
                        destructor = pointer(info + 4)?;
                        offset(destructor, 1)?;
                        img.code(destructor).ok()?;
                    }
                }
                return Some(Thrown {
                    name,
                    descriptor: desc,
                    object,
                    destructor,
                    qualifiers,
                });
            }
            if !ch.is_ascii_alphanumeric() && !matches!(ch, b'.' | b'?' | b'@' | b'_' | b'$') {
                return None;
            }
        }
        None
    }
}

#[cfg(test)]
pub(crate) fn test_throw(m: &mut Image, name: &[u8]) -> u64 {
    let args = m.stack - 64;
    let b = m.base;
    m.put64(args, 0x19930520).unwrap();
    m.put64(args + 8, args + 32).unwrap();
    m.put64(args + 16, b + 0x1100).unwrap();
    m.put64(args + 24, b).unwrap();
    let mut put = |rva: u64, v: &[u8]| {
        let p = m.offset(b + rva, v.len()).unwrap();
        m.mem[p..p + v.len()].copy_from_slice(v);
    };
    put(0x110c, &0x1120u32.to_le_bytes());
    put(0x1120, &1u32.to_le_bytes());
    put(0x1124, &0x1140u32.to_le_bytes());
    put(0x1144, &0x1160u32.to_le_bytes());
    put(0x1170, name);
    m.put64(b + 0x1148, 0xffff_ffff_0000_0000).unwrap();
    m.put64(b + 0x1150, 8 << 32).unwrap();
    args
}

#[cfg(test)]
#[test]
fn exception_diagnostic_checks_rvas_and_rejects_non_type_data() {
    let mut vm = crate::tests::vm(&[0xc3]);
    let m = &mut vm.image;
    let sys = System::new(m);
    let b = m.base;
    let args = test_throw(m, b".?AVError@@\0");
    assert_eq!(
        sys.diagnostic_exception_type(m, args).as_deref(),
        Some(".?AVError@@")
    );
    m.put64(args + 8, u64::MAX).unwrap();
    assert_eq!(sys.exception_type(m, args), Some(".?AVError@@"));
    assert!(sys.throw_record(m, args, true).is_none());
    m.put64(args + 8, args + 32).unwrap();
    let thrown = sys.throw_record(m, args, true).unwrap();
    assert_eq!(
        (thrown.descriptor, thrown.object, thrown.destructor),
        (b + 0x1160, args + 32, 0)
    );
    for (addr, value) in [
        (args, 0),
        (args + 8, u64::MAX),
        (b + 0x1120, 2),
        (b + 0x1148, 0),
        (b + 0x1150, 0),
        (b + 0x1100, 0xffff_ffff_0000_0000),
    ] {
        let old = m.read64(addr).unwrap();
        m.put64(addr, value).unwrap();
        assert!(sys.throw_record(m, args, true).is_none());
        m.put64(addr, old).unwrap();
    }
    let p = m.offset(b + 0x1172, 1).unwrap();
    m.mem[p] = b'\n';
    assert_eq!(sys.exception_type(m, args), None);
    m.put64(args + 16, u64::MAX).unwrap();
    assert_eq!(sys.exception_type(m, args), None);
    assert_eq!(sys.exception_type(m, u64::MAX), None);
    assert_eq!(sys.diagnostic_exception_type(m, u64::MAX), None);
}

#[cfg(test)]
#[test]
fn an_uncaught_throw_says_its_type_and_the_text_of_its_base() {
    let mut vm = crate::tests::vm(&[0xc3]);
    let m = &mut vm.image;
    let sys = System::new(m);
    let b = m.base;
    let args = test_throw(m, b".?AVError@@\0");
    let error = Some(".?AVError@@".to_owned());
    let says = |m: &Image| sys.thrown(m, args).unzip();
    assert_eq!(says(m), (error.clone(), Some(None)));
    let put = |m: &mut Image, at: u64, v: &[u8]| {
        let p = m.offset(at, v.len()).unwrap();
        m.mem[p..p + v.len()].copy_from_slice(v);
    };
    // Error derives from Tag, of 8 bytes, and from std::exception.
    put(m, b + 0x1120, &2u32.to_le_bytes());
    put(m, b + 0x1128, &0x11a0u32.to_le_bytes());
    for (i, field) in [0, 0x11c0, 8, u32::MAX, 0, 24].into_iter().enumerate() {
        put(m, b + 0x11a0 + 4 * i as u64, &field.to_le_bytes());
    }
    put(m, b + 0x11d0, b".?AVexception@std@@\0");
    let (object, text) = (args + 32, args - 512);
    m.put64(object + 16, text).unwrap();
    put(m, text, b"bad \"path\"\n\0");
    let quoted = Some(Some("bad \\\"path\\\"\\n".to_owned()));
    assert_eq!(says(m), (error.clone(), quoted));
    put(m, text, &[b'x'; 300]);
    assert_eq!(says(m).1.flatten().unwrap(), "x".repeat(256));
    // A pointer to nothing, and a virtual base, whose place depends on the object.
    m.put64(object + 16, 8).unwrap();
    assert_eq!(says(m), (error.clone(), Some(None)));
    m.put64(object + 16, text).unwrap();
    put(m, b + 0x11ac, &0u32.to_le_bytes());
    assert_eq!(says(m), (error, Some(None)));
    put(m, b + 0x1120, &0u32.to_le_bytes());
    assert_eq!(says(m), (None, None));
    m.put64(args + 16, u64::MAX).unwrap();
    assert_eq!(says(m), (None, None));
}

#[cfg(test)]
#[test]
fn il2cpp_diagnostic_only_uses_valid_class_metadata() {
    let mut vm = crate::tests::vm(&[0xc3]);
    let m = &mut vm.image;
    let sys = System::new(m);
    let native = ".?AUIl2CppExceptionWrapper@@";
    let args = test_throw(m, b".?AUIl2CppExceptionWrapper@@\0");
    let (ex, class, name, ns) = (args - 192, args - 320, args - 448, args - 576);
    for (addr, value) in [
        (args + 32, ex),
        (ex, class),
        (ex + 24, u64::MAX),
        (class + 16, name),
        (class + 24, ns),
        (class + 64, class),
        (class + 72, class),
        (class + 120, class),
    ] {
        m.put64(addr, value).unwrap();
    }
    let write = |m: &mut Image, addr, value: &[u8]| {
        let p = m.offset(addr, value.len()).unwrap();
        m.mem[p..p + value.len()].copy_from_slice(value);
    };
    write(m, name, b"FileNotFoundException\0");
    write(m, ns, b"System.IO\0");
    assert_eq!(
        sys.diagnostic_exception_type(m, args).unwrap(),
        format!("{native}<System.IO.FileNotFoundException>")
    );
    for (addr, bad) in [
        (args, 0),
        (args + 8, 0),
        (args + 32, u64::MAX),
        (ex, class + 1),
        (class + 16, u64::MAX),
        (class + 24, 0),
        (class + 64, 0),
        (class + 72, class + 8),
        (class + 120, 0),
    ] {
        let old = m.read64(addr).unwrap();
        m.put64(addr, bad).unwrap();
        assert_eq!(
            sys.diagnostic_exception_type(m, args).as_deref(),
            Some(native)
        );
        m.put64(addr, old).unwrap();
    }
    for bad in [b"System..IO\0".as_slice(), b"System.\nIO\0", b"System/IO\0"] {
        write(m, ns, bad);
        assert_eq!(
            sys.diagnostic_exception_type(m, args).as_deref(),
            Some(native)
        );
    }
    write(m, ns, b"\0");
    assert_eq!(
        sys.diagnostic_exception_type(m, args).unwrap(),
        format!("{native}<FileNotFoundException>")
    );
    for bad in [
        b"\0".as_slice(),
        b"bad name\0",
        b"1Type\0",
        b"\xff\0",
        &[b'A'; 97],
    ] {
        write(m, name, bad);
        assert_eq!(
            sys.diagnostic_exception_type(m, args).as_deref(),
            Some(native)
        );
    }
}
