use super::*;

const INVALID_ARG: u64 = 0x80070057;
const CLASS_STRING: u64 = 0x800401f3;
const IID_STRING: u64 = 0x800401f4;
const CHARS: usize = 39;
const OPEN: u16 = b'{' as u16;
const CLOSE: u16 = b'}' as u16;
const HYPHEN: u16 = b'-' as u16;

fn digit(unit: u16) -> Option<u8> {
    match u8::try_from(unit).ok()? {
        n @ b'0'..=b'9' => Some(n - b'0'),
        n @ b'A'..=b'F' => Some(n - b'A' + 10),
        n @ b'a'..=b'f' => Some(n - b'a' + 10),
        _ => None,
    }
}

// On malformed input the first three fields keep the parsed numeric prefix.
// In the last two groups only complete bytes replace the caller's data.
fn parse(text: &[u16], id: &mut [u8; 16]) -> bool {
    if text.first() != Some(&OPEN) {
        return false;
    }
    let mut pos = 1;
    for (start, bytes) in [(0, 4), (4, 2), (6, 2)] {
        let mut value = 0u32;
        let mut n = 0;
        while n < bytes * 2 {
            let Some(d) = text.get(pos).and_then(|&c| digit(c)) else {
                break;
            };
            value = (value << 4) | u32::from(d);
            n += 1;
            pos += 1;
        }
        id[start..start + bytes].copy_from_slice(&value.to_le_bytes()[..bytes]);
        if n != bytes * 2 || text.get(pos) != Some(&HYPHEN) {
            return false;
        }
        pos += 1;
    }
    for (i, byte) in id[8..].iter_mut().enumerate() {
        if i == 2 {
            if text.get(pos) != Some(&HYPHEN) {
                return false;
            }
            pos += 1;
        }
        let nibble = |i| text.get(i).and_then(|&c| digit(c));
        let (Some(hi), Some(lo)) = (nibble(pos), nibble(pos + 1)) else {
            return false;
        };
        *byte = hi * 16 + lo;
        pos += 2;
    }
    text.get(pos..) == Some(&[CLOSE][..])
}

fn text<'a>(image: &Image, ptr: u64, units: &'a mut [u16; 256]) -> Result<&'a [u16]> {
    let mut start = 0;
    if let Ok(at) = image.offset(ptr, CHARS * 2) {
        let pairs = image.mem[at..at + CHARS * 2].as_chunks::<2>().0;
        for (i, &pair) in pairs.iter().enumerate() {
            let unit = u16::from_le_bytes(pair);
            if unit == 0 {
                return Ok(&units[..i]);
            }
            units[i] = unit;
        }
        start = CHARS;
    }
    for i in start..units.len() {
        let at = image.offset(
            ptr.checked_add(i as u64 * 2).ok_or("GUID text overflow")?,
            2,
        )?;
        let unit = u16::from_le_bytes(image.mem[at..at + 2].try_into().unwrap());
        if unit == 0 {
            return Ok(&units[..i]);
        }
        units[i] = unit;
    }
    Ok(units)
}

fn format(id: &[u8; 16]) -> [u8; CHARS * 2] {
    let mut utf16 = [0; CHARS * 2];
    let hex = b"0123456789ABCDEF";
    let mut chars = utf16.iter_mut().step_by(2);
    *chars.next().unwrap() = b'{';
    for i in [3, 2, 1, 0, 5, 4, 7, 6, 8, 9, 10, 11, 12, 13, 14, 15] {
        if matches!(i, 5 | 7 | 8 | 10) {
            *chars.next().unwrap() = b'-';
        }
        *chars.next().unwrap() = hex[(id[i] >> 4) as usize];
        *chars.next().unwrap() = hex[(id[i] & 15) as usize];
    }
    *chars.next().unwrap() = b'}';
    utf16
}

impl System {
    fn guid_from(&self, image: &mut Image, input: u64, out: u64, iid: bool) -> Result<u64> {
        let Ok(at) = image.writable(out, 16) else {
            return Ok(INVALID_ARG);
        };
        if input == 0 {
            image.mem[at..at + 16].fill(0);
            return Ok(0);
        }
        let mut scratch = [0; 256];
        let Ok(units) = text(image, input, &mut scratch) else {
            return Ok(INVALID_ARG);
        };
        if iid && units.len() != CHARS - 1 {
            return Ok(INVALID_ARG);
        }
        let id: &mut [u8; 16] = (&mut image.mem[at..at + 16]).try_into().unwrap();
        if units.first() != Some(&OPEN) {
            if iid {
                return Ok(IID_STRING);
            }
            id.fill(0);
            if units.len() < 256
                && let Ok(key) = String::from_utf16(units)
                && !key.is_empty()
                && !key.contains('\\')
                && let Some(value) = self.registry.class_id(&key)
            {
                let mut words = [0; CHARS - 1];
                for (dst, &pair) in words.iter_mut().zip(value.as_chunks::<2>().0) {
                    *dst = u16::from_le_bytes(pair);
                }
                let mut tmp = [0; 16];
                if value[76..].iter().all(|&x| x == 0) && parse(&words, &mut tmp) {
                    *id = tmp;
                    return Ok(0);
                }
            }
            return Ok(CLASS_STRING);
        }
        Ok(if parse(units, id) {
            0
        } else if iid {
            IID_STRING
        } else {
            CLASS_STRING
        })
    }

    pub(super) fn guid_call(&mut self, op: &str, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        let (a, b) = (cpu.gpr[1], cpu.gpr[2]);
        if matches!(op, "CLSIDFromString" | "IIDFromString") {
            return self.guid_from(image, a, b, op == "IIDFromString");
        }
        let direct = op == "StringFromGUID2";
        if direct && (cpu.gpr[8] as i32) < CHARS as i32 {
            return Ok(0);
        }
        let Ok(at) = image.offset(a, 16) else {
            return Ok(if direct || op == "IsEqualGUID" {
                0
            } else {
                INVALID_ARG
            });
        };
        let id: [u8; 16] = image.mem[at..at + 16].try_into().unwrap();
        if op == "IsEqualGUID" {
            let Ok(other) = image.offset(b, 16) else {
                return Ok(0);
            };
            return Ok(u64::from(id == image.mem[other..other + 16]));
        }
        let dest = if direct {
            let Ok(at) = image.writable(b, CHARS * 2) else {
                return Ok(0);
            };
            at
        } else {
            if image.put64(b, 0).is_err() {
                return Ok(INVALID_ARG);
            }
            let ptr = match self.task_alloc_bytes(image, (CHARS * 2) as u64) {
                Ok(ptr) => ptr,
                Err(e)
                    if matches!(e.as_str(), "heap extension failed" | "guest heap exhausted") =>
                {
                    return Ok(0x8007000e);
                }
                Err(e) => return Err(e),
            };
            image.put64(b, ptr)?;
            image.writable(ptr, CHARS * 2)?
        };
        image.mem[dest..dest + CHARS * 2].copy_from_slice(&format(&id));
        Ok(if direct { CHARS as u64 } else { 0 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_punctuation() {
        for seed in 0..=255u8 {
            let id = std::array::from_fn(|i| seed.wrapping_add(i as u8 * 13));
            let bytes = format(&id);
            assert_eq!(&bytes[76..], &[0, 0]);
            let units: Vec<_> = bytes[..76]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|u| u16::from_le_bytes(*u))
                .collect();
            let mut out = [0x27; 16];
            assert!(parse(&units, &mut out));
            assert_eq!(out, id);
            for i in 0..units.len() {
                let mut broken = units.clone();
                broken[i] = 0xff10;
                assert!(!parse(&broken, &mut out));
                assert!(!parse(&units[..i], &mut out));
            }
        }
    }

    #[test]
    fn bad_digit_keeps_prior_fields_and_the_numeric_prefix() {
        let mut id = [0xee; 16];
        assert!(!parse(
            &"{12Ab4590-Fz".encode_utf16().collect::<Vec<_>>(),
            &mut id
        ));
        assert_eq!(id[..6], [0x90, 0x45, 0xab, 0x12, 0x0f, 0]);
        assert_eq!(id[6..], [0xee; 10]);
    }

    #[test]
    fn short_output_aliases_and_invalid_pointers() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let p = img.stack + 16;
        let mut cpu = Cpu::default();
        cpu.gpr[4] = img.stack;
        cpu.gpr[1] = p;
        cpu.gpr[2] = p + 16;
        img.put64(p + 16, u64::MAX).unwrap();
        for n in [0, 38, u64::MAX] {
            cpu.gpr[8] = n;
            sys.call("ole32.dll!StringFromGUID2", &mut cpu, &mut img, false, &[])
                .unwrap();
            assert_eq!(cpu.gpr[0], 0);
            assert_eq!(img.read64(p + 16).unwrap(), u64::MAX);
        }
        cpu.gpr[8] = 39;
        for dll in ["ole32.dll", "combase.dll", "api-ms-win-core-com-l1-1-0.dll"] {
            sys.call(
                &format!("{dll}!StringFromGUID2"),
                &mut cpu,
                &mut img,
                false,
                &[],
            )
            .unwrap();
            assert_eq!(cpu.gpr[0], 39);
        }
        cpu.gpr[2] = p;
        sys.call("ole32.dll!IsEqualGUID", &mut cpu, &mut img, false, &[])
            .unwrap();
        assert_eq!(cpu.gpr[0], 1);
        cpu.gpr[2] = p + 16;
        sys.call("ole32.dll!IsEqualGUID", &mut cpu, &mut img, false, &[])
            .unwrap();
        assert_eq!(cpu.gpr[0], 0);
        assert!(
            sys.call(
                "unrelated.dll!StringFromGUID2",
                &mut cpu,
                &mut img,
                false,
                &[]
            )
            .is_err()
        );
        cpu.gpr[2] = u64::MAX;
        for op in [
            "CLSIDFromString",
            "IIDFromString",
            "StringFromCLSID",
            "StringFromIID",
        ] {
            sys.call(&format!("ole32.dll!{op}"), &mut cpu, &mut img, false, &[])
                .unwrap();
            assert_eq!(cpu.gpr[0], INVALID_ARG);
        }
    }
}
