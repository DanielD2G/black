use super::*;

const TEXT: u32 = 1;
const OEM: u32 = 7;
const UNICODE: u32 = 13;
const LOCALE: u32 = 16;
const REGISTERED: u32 = 0xc000;
const NOT_OPEN: u32 = 1418;
const MAX_TEXT: usize = 4 << 20;

#[derive(Default)]
pub(in crate::win) struct Clipboard {
    open: Option<(u64, u64)>,
    owner: u64,
    sequence: u32,
    changed: bool,
    formats: Vec<Format>,
}

#[derive(Default)]
pub(in crate::win) struct UserAtoms {
    by_name: BTreeMap<String, u32>,
    names: Vec<String>,
}

#[derive(Clone, Copy)]
struct Format {
    id: u32,
    from: u32,
    handle: u64,
}

impl Clipboard {
    pub(super) fn owns(&self, handle: u64) -> bool {
        handle >= HANDLE_BASE && self.formats.iter().any(|v| v.handle == handle)
    }

    fn find(&self, id: u32) -> Option<usize> {
        self.formats.iter().position(|v| v.id == id)
    }

    fn change(&mut self) {
        self.sequence = self.sequence.wrapping_add(1);
        self.changed = true;
    }

    fn close(&mut self) {
        self.open = None;
        if !std::mem::take(&mut self.changed) {
            return;
        }
        let available = |id| self.formats.iter().any(|v| v.id == id && v.from == 0);
        let [ansi, oem, wide] = [TEXT, OEM, UNICODE].map(available);
        if !ansi && !oem && !wide {
            return;
        }
        if self.find(LOCALE).is_none() {
            self.formats.push(Format {
                id: LOCALE,
                from: LOCALE,
                handle: 0,
            });
            self.sequence = self.sequence.wrapping_add(1);
        }
        let mut added = false;
        for (id, from) in [
            (TEXT, if oem { OEM } else { UNICODE }),
            (OEM, if wide { UNICODE } else { TEXT }),
            (UNICODE, if ansi { TEXT } else { OEM }),
        ] {
            if self.find(id).is_none() {
                self.formats.push(Format {
                    id,
                    from,
                    handle: 0,
                });
                added = true;
            }
        }
        if added {
            self.sequence = self.sequence.wrapping_add(1);
        }
    }

    pub(in crate::win) fn remove_window(&mut self, hwnd: u64) {
        if self.owner == hwnd {
            self.owner = 0;
        }
        if self.open.is_some_and(|(_, win)| win == hwnd) {
            self.close();
        }
    }

    pub(in crate::win) fn exit_thread(&mut self, teb: u64) {
        if self.open.is_some_and(|(thread, _)| thread == teb) {
            self.close();
        }
    }
}

impl UserAtoms {
    fn name(&self, id: u32) -> Option<&str> {
        self.names
            .get(id.checked_sub(REGISTERED)? as usize)
            .map(String::as_str)
    }

    pub(in crate::win) fn register(
        &mut self,
        image: &mut Image,
        ptr: u64,
        wide: bool,
    ) -> Result<u64> {
        let name = if wide {
            let Ok(start) = image.offset(ptr, 2) else {
                return fail(image, 87, 0);
            };
            let units = image.mem[start..].as_chunks::<2>().0;
            let Some(len) = units.iter().take(256).position(|v| *v == [0; 2]) else {
                return fail(image, 87, 0);
            };
            if image.offset(ptr, 2 * (len + 1)).is_err() {
                return fail(image, 87, 0);
            }
            String::from_utf16(
                &units[..len]
                    .iter()
                    .copied()
                    .map(u16::from_le_bytes)
                    .collect::<Vec<_>>(),
            )
            .map_err(|_| String::from("invalid UTF-16"))
        } else {
            byte_string(image, ptr, 256, None).map(|s| {
                String::from_utf16_lossy(&s.iter().copied().map(cp1252_decode).collect::<Vec<_>>())
            })
        };
        let Ok(name) = name else {
            return fail(image, 87, 0);
        };
        if name.is_empty() {
            return fail(image, 87, 0);
        }
        if let Some(digits) = name.strip_prefix('#')
            && !digits.is_empty()
            && digits.bytes().all(|b| b.is_ascii_digit())
        {
            return match digits.parse::<u32>() {
                Ok(id) if id > 0 && id < REGISTERED => Ok(id.into()),
                _ => fail(image, 87, 0),
            };
        }
        let key = name.to_lowercase();
        if let Some(&id) = self.by_name.get(&key) {
            return Ok(id.into());
        }
        if self.names.len() >= 4096 {
            return fail(image, 8, 0);
        }
        let id = REGISTERED + self.names.len() as u32;
        self.names.push(name);
        self.by_name.insert(key, id);
        Ok(id.into())
    }

    fn copy_name(&self, image: &mut Image, id: u32, out: u64, n: i32, wide: bool) -> Result<u64> {
        let integral;
        let name = if wide && id > 0 && id < REGISTERED {
            integral = format!("#{id}");
            &integral
        } else if let Some(name) = self.name(id) {
            name
        } else {
            return fail(image, 87, 0);
        };
        if n < 1 {
            return fail(image, if wide { 122 } else { 234 }, 0);
        }
        let chars = name.encode_utf16().take(n as usize - 1);
        let bytes: Vec<u8> = if wide {
            chars.chain([0]).flat_map(u16::to_le_bytes).collect()
        } else {
            chars
                .map(|c| cp1252_encode(c).unwrap_or(b'?'))
                .chain([0])
                .collect()
        };
        let Ok(at) = image.writable(out, bytes.len()) else {
            return fail(image, 87, 0);
        };
        image.mem[at..at + bytes.len()].copy_from_slice(&bytes);
        if !wide && name.encode_utf16().count() >= n as usize {
            return fail(image, 234, 0);
        }
        Ok((bytes.len() / if wide { 2 } else { 1 } - 1) as u64)
    }
}

const CP437: [u16; 128] = [
    0xc7, 0xfc, 0xe9, 0xe2, 0xe4, 0xe0, 0xe5, 0xe7, 0xea, 0xeb, 0xe8, 0xef, 0xee, 0xec, 0xc4, 0xc5,
    0xc9, 0xe6, 0xc6, 0xf4, 0xf6, 0xf2, 0xfb, 0xf9, 0xff, 0xd6, 0xdc, 0xa2, 0xa3, 0xa5, 0x20a7,
    0x192, 0xe1, 0xed, 0xf3, 0xfa, 0xf1, 0xd1, 0xaa, 0xba, 0xbf, 0x2310, 0xac, 0xbd, 0xbc, 0xa1,
    0xab, 0xbb, 0x2591, 0x2592, 0x2593, 0x2502, 0x2524, 0x2561, 0x2562, 0x2556, 0x2555, 0x2563,
    0x2551, 0x2557, 0x255d, 0x255c, 0x255b, 0x2510, 0x2514, 0x2534, 0x252c, 0x251c, 0x2500, 0x253c,
    0x255e, 0x255f, 0x255a, 0x2554, 0x2569, 0x2566, 0x2560, 0x2550, 0x256c, 0x2567, 0x2568, 0x2564,
    0x2565, 0x2559, 0x2558, 0x2552, 0x2553, 0x256b, 0x256a, 0x2518, 0x250c, 0x2588, 0x2584, 0x258c,
    0x2590, 0x2580, 0x3b1, 0xdf, 0x393, 0x3c0, 0x3a3, 0x3c3, 0xb5, 0x3c4, 0x3a6, 0x398, 0x3a9,
    0x3b4, 0x221e, 0x3c6, 0x3b5, 0x2229, 0x2261, 0xb1, 0x2265, 0x2264, 0x2320, 0x2321, 0xf7,
    0x2248, 0xb0, 0x2219, 0xb7, 0x221a, 0x207f, 0xb2, 0x25a0, 0xa0,
];
pub(in crate::win) fn cp437_decode(b: u8) -> u16 {
    if b < 128 {
        b.into()
    } else {
        CP437[b as usize - 128]
    }
}

pub(in crate::win) fn cp437_encode(c: u16) -> Option<u8> {
    if c < 128 {
        return Some(c as u8);
    }
    let at = CP437.iter().position(|&v| v == c)?;
    Some(at as u8 + 128)
}

fn convert_text(input: &[u8], from: u32, to: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encode = |c: u16| match to {
        UNICODE => bytes.extend_from_slice(&c.to_le_bytes()),
        TEXT => bytes.push(cp1252_encode(c).unwrap_or(b'?')),
        _ => bytes.push(cp437_encode(c).unwrap_or(b'?')),
    };
    if from == UNICODE {
        for c in input
            .as_chunks::<2>()
            .0
            .iter()
            .map(|v| u16::from_le_bytes(*v))
            .take_while(|&c| c != 0)
        {
            encode(c);
        }
    } else {
        for &b in input.iter().take_while(|&&b| b != 0) {
            encode(if from == OEM {
                cp437_decode(b)
            } else {
                cp1252_decode(b)
            });
        }
    }
    encode(0);
    bytes
}

impl System {
    fn set_clipboard_data(&mut self, image: &mut Image, id: u32, h: u64) -> Result<u64> {
        let clip = &self.windows.clipboard;
        if h == 0
            || !matches!(id, TEXT | OEM | UNICODE) && self.windows.registered.name(id).is_none()
        {
            return fail(image, 50, 0);
        }
        let Some(block) = self.global.handles.get(&h) else {
            return fail(image, 6, 0);
        };
        if block.ptr == 0 || clip.formats.iter().any(|v| v.handle == h && v.id != id) {
            return fail(image, 6, 0);
        }
        if matches!(id, TEXT | OEM | UNICODE) {
            let end = if id == UNICODE { 2 } else { 1 };
            if block.size < end || block.size > MAX_TEXT {
                return fail(image, 87, 0);
            }
            let Ok(at) = image.writable(block.ptr, block.size) else {
                return fail(image, 6, 0);
            };
            image.mem[at + block.size - end..at + block.size].fill(0);
        }
        let clip = &mut self.windows.clipboard;
        let mut retired = Vec::new();
        if matches!(id, TEXT | OEM | UNICODE) {
            clip.formats.retain(|f| {
                if f.from != 0 && f.id != LOCALE {
                    if f.handle != h {
                        retired.push(f.handle);
                    }
                    false
                } else {
                    true
                }
            });
        }
        let entry = Format {
            id,
            from: 0,
            handle: h,
        };
        if let Some(i) = clip.find(id) {
            let old = std::mem::replace(&mut clip.formats[i], entry);
            if old.handle != h {
                retired.push(old.handle);
            }
        } else {
            clip.formats.push(entry);
        }
        clip.change();
        for old in retired {
            self.free_movable(image, old)?;
        }
        Ok(h)
    }

    fn get_clipboard_data(&mut self, image: &mut Image, id: u32) -> Result<u64> {
        let clip = &self.windows.clipboard;
        let Some(index) = clip.find(id) else {
            return fail(image, 2, 0);
        };
        let entry = clip.formats[index];
        if entry.handle != 0 {
            return Ok(entry.handle);
        }
        if self.global.handles.len() >= MAX_HANDLES {
            return fail(image, 8, 0);
        }
        let bytes = if id == LOCALE {
            0x409u32.to_le_bytes().to_vec()
        } else {
            let source = clip.find(entry.from).ok_or("missing clipboard source")?;
            let block = self
                .global
                .handles
                .get(&clip.formats[source].handle)
                .ok_or("missing clipboard block")?;
            let Ok(at) = image.offset(block.ptr, block.size) else {
                return fail(image, 6, 0);
            };
            convert_text(&image.mem[at..at + block.size], entry.from, id)
        };
        let ptr = match self.alloc(image, bytes.len() as u64) {
            Ok(ptr) => ptr,
            Err(e) if matches!(e.as_str(), "heap extension failed" | "guest heap exhausted") => {
                return fail(image, 8, 0);
            }
            Err(e) => return Err(e),
        };
        let at = image.writable(ptr, bytes.len())?;
        image.mem[at..at + bytes.len()].copy_from_slice(&bytes);
        let h = self.new_movable(ptr, 0)?;
        self.windows.clipboard.formats[index].handle = h;
        Ok(h)
    }

    pub(in crate::win) fn clipboard_call(
        &mut self,
        op: &str,
        cpu: &Cpu,
        image: &mut Image,
    ) -> Result<u64> {
        let a = cpu.gpr[1];
        let b = cpu.gpr[2];
        let id = a as u32;
        if op == "OpenClipboard" && a != 0 && !self.windows.is_window(a) {
            return fail(image, 1400, 0);
        }
        let clip = &mut self.windows.clipboard;
        match op {
            "OpenClipboard" => {
                if clip.open.is_some_and(|(_, hwnd)| hwnd != a) {
                    return fail(image, 5, 0);
                }
                clip.open = Some((image.teb, a));
                Ok(1)
            }
            "GetOpenClipboardWindow" => Ok(clip.open.map_or(0, |(_, hwnd)| hwnd)),
            "GetClipboardOwner" => Ok(clip.owner),
            "GetClipboardSequenceNumber" => Ok(clip.sequence.into()),
            "CountClipboardFormats" => Ok(clip.formats.len() as u64),
            "IsClipboardFormatAvailable" => Ok(u64::from(clip.find(id).is_some())),
            "RegisterClipboardFormatW" | "RegisterClipboardFormatA" => self
                .windows
                .registered
                .register(image, a, op.ends_with('W')),
            "GetClipboardFormatNameW" | "GetClipboardFormatNameA" => self
                .windows
                .registered
                .copy_name(image, id, b, cpu.gpr[8] as i32, op.ends_with('W')),
            "GetPriorityClipboardFormat" => {
                if clip.formats.is_empty() {
                    return Ok(0);
                }
                let n = b as i32;
                if n > 65536 {
                    return fail(image, 87, u32::MAX as u64);
                }
                for i in 0..n {
                    let Some(at) = a
                        .checked_add(i as u64 * 4)
                        .and_then(|ptr| image.offset(ptr, 4).ok())
                    else {
                        return fail(image, 87, u32::MAX as u64);
                    };
                    let candidate = u32::from_le_bytes(image.mem[at..at + 4].try_into().unwrap());
                    if clip.find(candidate).is_some() {
                        return Ok(candidate.into());
                    }
                }
                Ok(u32::MAX as u64)
            }
            _ if clip.open.is_none_or(|(teb, _)| teb != image.teb) => fail(image, NOT_OPEN, 0),
            "CloseClipboard" => {
                clip.close();
                Ok(1)
            }
            "EmptyClipboard" => {
                clip.owner = clip.open.unwrap().1;
                clip.change();
                for entry in std::mem::take(&mut clip.formats) {
                    self.free_movable(image, entry.handle)?;
                }
                Ok(1)
            }
            "EnumClipboardFormats" => {
                let next = if id == 0 {
                    0
                } else {
                    clip.find(id).map_or(clip.formats.len(), |i| i + 1)
                };
                set_error(image, 0)?;
                Ok(clip.formats.get(next).map_or(0, |f| u64::from(f.id)))
            }
            "SetClipboardData" if id == 0 => fail(image, NOT_OPEN, 0),
            "SetClipboardData" => self.set_clipboard_data(image, id, b),
            "GetClipboardData" => self.get_clipboard_data(image, id),
            _ => Err("unsupported clipboard operation".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(sys: &mut System, img: &mut Image, name: &str, a: u64, b: u64) -> u64 {
        let mut cpu = Cpu::default();
        cpu.gpr[4] = img.stack;
        cpu.gpr[1] = a;
        cpu.gpr[2] = b;
        sys.call(&format!("user32.dll!{name}"), &mut cpu, img, false, &[])
            .unwrap();
        cpu.gpr[0]
    }

    #[test]
    fn exact_single_byte_round_trips_stop_at_nul() {
        for from in [TEXT, OEM] {
            let original = (1..=255).chain([0]).collect::<Vec<_>>();
            let mut extended = original.clone();
            extended.push(4);
            let wide = convert_text(&extended, from, UNICODE);
            assert_eq!(wide.len(), 512);
            assert_eq!(convert_text(&wide, UNICODE, from), original);
        }
        assert_eq!(convert_text(&[0x80, 0], TEXT, UNICODE), [0xac, 0x20, 0, 0]);
        assert_eq!(convert_text(&[0x80, 0], TEXT, OEM), [b'?', 0]);
        assert_eq!(convert_text(&[0xe9, 0, 9], UNICODE, OEM), [0x82, 0]);
    }

    #[test]
    fn registration_bounds_and_dll_scope() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        for alias in ["kernel32.dll!OpenClipboard", "user32.dll!OpenClipboardA"] {
            assert!(!System::builtin_import(alias));
        }
        let p = sys.alloc(&mut img, 514).unwrap();
        let at = img.writable(p, 514).unwrap();
        img.mem[at..at + 512].fill(0x41);
        for op in ["RegisterClipboardFormatA", "RegisterClipboardFormatW"] {
            assert_eq!(call(&mut sys, &mut img, op, p, 0), 0);
            assert_eq!(call(&mut sys, &mut img, op, u64::MAX, 0), 0);
        }
        img.mem[at + 510..at + 512].fill(0);
        let wide = call(&mut sys, &mut img, "RegisterClipboardFormatW", p, 0);
        assert_eq!(wide, u64::from(REGISTERED));
        img.mem[at + 255] = 0;
        assert_eq!(
            call(&mut sys, &mut img, "RegisterClipboardFormatA", p, 0),
            wide + 1
        );
        img.mem[at..at + 4].copy_from_slice(&[0, 0xd8, 0, 0]);
        assert_eq!(
            call(&mut sys, &mut img, "RegisterClipboardFormatW", p, 0),
            0
        );
        assert_eq!(sys.windows.registered.names.len(), 2);
    }

    #[test]
    fn session_isolation_teb_ownership_and_exit() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let teb = img.teb;
        let window = DESKTOP_HWND;
        assert_eq!(call(&mut sys, &mut img, "OpenClipboard", window, 0), 1);
        assert_eq!(call(&mut sys, &mut img, "EmptyClipboard", 0, 0), 1);
        assert_eq!(call(&mut sys, &mut img, "OpenClipboard", window, 0), 1);
        let p = sys.alloc(&mut img, 4).unwrap();
        let h = sys.new_movable(p, 0).unwrap();
        assert_eq!(call(&mut sys, &mut img, "SetClipboardData", 1, h), h);
        assert_eq!(
            call(
                &mut System::new(&img),
                &mut img,
                "CountClipboardFormats",
                0,
                0
            ),
            0
        );
        img.teb = img.stack;
        assert_eq!(call(&mut sys, &mut img, "CloseClipboard", 0, 0), 0);
        assert_eq!(call(&mut sys, &mut img, "EmptyClipboard", 0, 0), 0);
        assert_eq!(call(&mut sys, &mut img, "GetClipboardData", 1, 0), 0);
        img.teb = teb;
        sys.exit_tls(teb);
        assert_eq!(call(&mut sys, &mut img, "GetOpenClipboardWindow", 0, 0), 0);
        assert_eq!(call(&mut sys, &mut img, "GetClipboardOwner", 0, 0), window);
        let seq = call(&mut sys, &mut img, "GetClipboardSequenceNumber", 0, 0);
        sys.windows.clipboard.remove_window(window);
        assert_eq!(call(&mut sys, &mut img, "GetClipboardOwner", 0, 0), 0);
        assert_eq!(
            call(&mut sys, &mut img, "GetClipboardSequenceNumber", 0, 0),
            seq
        );
        assert_eq!(call(&mut sys, &mut img, "CountClipboardFormats", 0, 0), 4);
    }

    #[test]
    fn replacement_reclaims_cached_formats_but_retains_explicit_data() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let make = |sys: &mut System, img: &mut Image, val: u8| {
            let ptr = sys.alloc(img, 2).unwrap();
            let at = img.writable(ptr, 2).unwrap();
            img.mem[at..at + 2].copy_from_slice(&[val, 7]);
            sys.new_movable(ptr, 0).unwrap()
        };
        let old = make(&mut sys, &mut img, b'A');
        let next = make(&mut sys, &mut img, b'B');
        let oem = make(&mut sys, &mut img, b'C');
        call(&mut sys, &mut img, "OpenClipboard", 0, 0);
        assert_eq!(call(&mut sys, &mut img, "SetClipboardData", 1, old), old);
        assert_eq!(call(&mut sys, &mut img, "SetClipboardData", 7, oem), oem);
        call(&mut sys, &mut img, "CloseClipboard", 0, 0);
        call(&mut sys, &mut img, "OpenClipboard", 0, 0);
        let synth = call(&mut sys, &mut img, "GetClipboardData", 13, 0);
        assert_ne!(synth, 0);
        assert_eq!(call(&mut sys, &mut img, "SetClipboardData", 1, next), next);
        assert!(!sys.global.handles.contains_key(&synth));
        assert!(!sys.global.handles.contains_key(&old));
        call(&mut sys, &mut img, "CloseClipboard", 0, 0);
        call(&mut sys, &mut img, "OpenClipboard", 0, 0);
        assert_eq!(call(&mut sys, &mut img, "GetClipboardData", 7, 0), oem);
        let replacement = call(&mut sys, &mut img, "GetClipboardData", 13, 0);
        let block = sys.global.handles[&replacement];
        let at = img.offset(block.ptr, block.size).unwrap();
        assert_eq!(&img.mem[at..at + block.size], &[b'B', 0, 0, 0]);
        assert_eq!(call(&mut sys, &mut img, "EmptyClipboard", 0, 0), 1);
        assert!(sys.global.handles.is_empty() && sys.global.pointers.is_empty());
    }
}
