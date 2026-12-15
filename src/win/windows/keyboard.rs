use super::layouts::{INTL as HKL_INTL, US as HKL_US};
use super::*;

fn supported(hkl: u64) -> bool {
    matches!(hkl, 0 | 0x409 | HKL_US | HKL_INTL)
}

// Set 1 codes in the US keyboard layout. Keypad navigation shares virtual keys
// with the E0 cursor block when translating a scan code without keyboard state.
const fn virtual_key(scan: u32) -> u8 {
    match scan {
        0x01 => 0x1b,
        0x02..=0x0b => b"1234567890"[(scan - 2) as usize],
        0x0c => 0xbd,
        0x0d => 0xbb,
        0x0e => 0x08,
        0x0f | 0x7c => 0x09,
        0x10..=0x19 => b"QWERTYUIOP"[(scan - 0x10) as usize],
        0x1a => 0xdb,
        0x1b => 0xdd,
        0x1c | 0xe01c => 0x0d,
        0x1d => 0xa2,
        0x1e..=0x26 => b"ASDFGHJKL"[(scan - 0x1e) as usize],
        0x27 => 0xba,
        0x28 => 0xde,
        0x29 => 0xc0,
        0x2a => 0xa0,
        0x2b => 0xdc,
        0x2c..=0x32 => b"ZXCVBNM"[(scan - 0x2c) as usize],
        0x33 => 0xbc,
        0x34 => 0xbe,
        0x35 => 0xbf,
        0x36 => 0xa1,
        0x37 => 0x6a,
        0x38 => 0xa4,
        0x39 => 0x20,
        0x3a => 0x14,
        0x3b..=0x44 => 0x70 + (scan - 0x3b) as u8,
        0x45 => 0x90,
        0x46 => 0x91,
        0x47 | 0xe047 => 0x24,
        0x48 | 0xe048 => 0x26,
        0x49 | 0xe049 => 0x21,
        0x4a => 0x6d,
        0x4b | 0xe04b => 0x25,
        0x4c | 0x59 => 0x0c,
        0x4d | 0xe04d => 0x27,
        0x4e => 0x6b,
        0x4f | 0xe04f => 0x23,
        0x50 | 0xe050 => 0x28,
        0x51 | 0xe051 => 0x22,
        0x52 | 0xe052 => 0x2d,
        0x53 | 0xe053 => 0x2e,
        0x54 | 0xe037 => 0x2c,
        0x56 => 0xe2,
        0x57 => 0x7a,
        0x58 => 0x7b,
        0x5a..=0x5f => [0xee, 0xf1, 0xea, 0xf9, 0xf5, 0xf3][(scan - 0x5a) as usize],
        0x62 => 0xfb,
        0x63 => 0x2f,
        0x64..=0x6e => 0x7c + (scan - 0x64) as u8,
        0x6f => 0xed,
        0x71 => 0xe9,
        0x73 => 0xc1,
        0x76 => 0x87,
        0x7b => 0xeb,
        0x7e => 0xc2,
        0xe010 => 0xb1,
        0xe019 => 0xb0,
        0xe01d => 0xa3,
        0xe020 => 0xad,
        0xe021 => 0xb7,
        0xe022 => 0xb3,
        0xe024 => 0xb2,
        0xe02e => 0xae,
        0xe030 => 0xaf,
        0xe032 => 0xac,
        0xe035 => 0x6f,
        0xe038 => 0xa5,
        0xe046 => 0x03,
        0xe05b..=0xe05d | 0xe05f => scan as u8,
        0xe065..=0xe06d => {
            [0xaa, 0xab, 0xa8, 0xa9, 0xa7, 0xa6, 0xb6, 0xb4, 0xb5][(scan - 0xe065) as usize]
        }
        0xe11d => 0x13,
        _ => 0,
    }
}

// Prefer the first, unprefixed scan code for keys with multiple encodings.
static SCANS: [u16; 256] = {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 {
        let scan = if i < 128 { i } else { i - 128 + 0xe000 };
        let key = virtual_key(scan) as usize;
        if key != 0 && table[key] == 0 {
            table[key] = scan as u16;
        }
        i += 1;
    }
    table[0x10] = table[0xa0];
    table[0x11] = table[0xa2];
    table[0x12] = table[0xa4];
    table[0x13] = 0xe11d;
    let keypad = [0x52, 0x4f, 0x50, 0x51, 0x4b, 0x4c, 0x4d, 0x47, 0x48, 0x49];
    let mut i = 0;
    while i < keypad.len() {
        table[0x60 + i] = keypad[i];
        i += 1;
    }
    table[0x6e] = 0x53;
    table
};

struct Symbol {
    unit: u16,
    dead: bool,
}

impl Symbol {
    fn plain(ch: u8) -> Self {
        Self {
            unit: u16::from(ch),
            dead: false,
        }
    }

    fn mapped(&self, wide: bool) -> u64 {
        let ch = if wide {
            self.unit
        } else {
            u16::from(cp1252_encode(self.unit).unwrap_or(b'?'))
        };
        u64::from(ch) | (u64::from(self.dead) << 31)
    }
}

fn is_dead(vk: u8, shift: bool, hkl: u64) -> bool {
    hkl == HKL_INTL && (matches!(vk, 0xc0 | 0xde) || vk == b'6' && shift)
}

const fn us_unit(vk: u8, shift: bool) -> u16 {
    let ch = match vk {
        3 | 8 | 9 | 13 | 27 | 32 | b'A'..=b'Z' => vk,
        b'0'..=b'9' if shift => b")!@#$%^&*("[(vk - b'0') as usize],
        b'0'..=b'9' => vk,
        0x60..=0x69 => b'0' + (vk - 0x60),
        0x6a => b'*',
        0x6b => b'+',
        0x6d => b'-',
        0x6e => b'.',
        0x6f => b'/',
        0xba..=0xc0 => [b";=,-./\x60", b":+<_>?~"][shift as usize][(vk - 0xba) as usize],
        0xdb..=0xde => [b"[\\]'", b"{|}\""][shift as usize][(vk - 0xdb) as usize],
        0xe2 => b"\\|"[shift as usize],
        _ => 0,
    };
    ch as u16
}

static US_UNITS: [[u16; 2]; 256] = {
    let mut table = [[0; 2]; 256];
    let mut vk = 0;
    while vk < table.len() {
        table[vk] = [us_unit(vk as u8, false), us_unit(vk as u8, true)];
        vk += 1;
    }
    table
};

fn character(vk: u8, shift: bool, hkl: u64) -> Option<Symbol> {
    let unit = US_UNITS[vk as usize][shift as usize];
    (unit != 0).then_some(Symbol {
        unit,
        dead: is_dead(vk, shift, hkl),
    })
}

#[cfg(test)]
fn map(code: u32, mode: u32, layout: u64) -> u64 {
    map_ex(code, mode, layout, true)
}

pub(super) fn map_ex(code: u32, mode: u32, hkl: u64, wide: bool) -> u64 {
    if !supported(hkl) {
        return 0;
    }
    match mode {
        0 | 4 if code < 256 => {
            let scan = SCANS[code as usize];
            u64::from(if mode == 0 { scan & 0xff } else { scan })
        }
        1 | 3 => {
            let vk = virtual_key(code);
            if mode == 1 && (0xa0..=0xa5).contains(&vk) {
                u64::from(0x10 + (vk - 0xa0) / 2)
            } else {
                u64::from(vk)
            }
        }
        2 if code < 256 => character(code as u8, false, hkl).map_or(0, |ch| ch.mapped(wide)),
        _ => 0,
    }
}

pub(super) fn name_ex(
    img: &mut Image,
    param: u32,
    out: u64,
    cap: i32,
    wide: bool,
    hkl: u64,
) -> Result<u64> {
    if cap <= 0 || out == 0 || !supported(hkl) {
        return bad(img, 87);
    }
    let scan = (param >> 16) & 0xff;
    let scan = if param & (1 << 24) != 0 {
        0xe000 | scan
    } else {
        scan
    };
    let generic = param & (1 << 25) != 0;
    let key = virtual_key(scan);
    let mut single = [0; 4];
    let text = match scan {
        0x01 => "Esc",
        0x0e => "Backspace",
        0x0f => "Tab",
        0x1c => "Enter",
        0x1d => "Ctrl",
        0x28 if hkl == HKL_INTL => "ACUTE ACCENT",
        0x29 if hkl == HKL_INTL => "GRAVE ACCENT",
        0x2a => "Shift",
        0x36 if !generic => "Right Shift",
        0x36 => "Shift",
        0x37 => "Num *",
        0x38 => "Alt",
        0x39 => "Space",
        0x3a => "Caps Lock",
        0x45 => "Pause",
        0x46 => "Scroll Lock",
        0x47..=0x53 => [
            "Num 7", "Num 8", "Num 9", "Num -", "Num 4", "Num 5", "Num 6", "Num +", "Num 1",
            "Num 2", "Num 3", "Num 0", "Num Del",
        ][(scan - 0x47) as usize],
        0x54 => "Sys Req",
        0xe01c => "Num Enter",
        0xe01d if !generic => "Right Ctrl",
        0xe01d => "Ctrl",
        0xe035 => "Num /",
        0xe037 => "Print Screen",
        0xe038 if !generic => "Right Alt",
        0xe038 => "Alt",
        0xe045 => "Num Lock",
        0xe046 => "Break",
        0xe047 => "Home",
        0xe048 => "Up",
        0xe049 => "Page Up",
        0xe04b => "Left",
        0xe04d => "Right",
        0xe04f => "End",
        0xe050 => "Down",
        0xe051 => "Page Down",
        0xe052 => "Insert",
        0xe053 => "Delete",
        0xe05b => "Left Windows",
        0xe05c => "Right Windows",
        0xe05d => "Application",
        _ if (0x70..=0x87).contains(&key) => [
            "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12", "F13",
            "F14", "F15", "F16", "F17", "F18", "F19", "F20", "F21", "F22", "F23", "F24",
        ][(key - 0x70) as usize],
        _ => {
            let Some(ch) = character(key, false, hkl) else {
                return Ok(0);
            };
            char::from_u32(u32::from(ch.unit))
                .unwrap()
                .encode_utf8(&mut single)
        }
    };
    output(img, out, cap as u32, text, wide).or_else(|_| bad(img, 998))
}

fn translated(vk: u8, state: &[u8; 256], hkl: u64) -> Option<Symbol> {
    let down =
        |generic: usize, left: usize| (state[generic] | state[left] | state[left + 1]) & 0x80 != 0;
    let shift = down(0x10, 0xa0);
    if down(0x12, 0xa4) {
        return None;
    }
    if down(0x11, 0xa2) {
        if is_dead(vk, shift, hkl) {
            return None;
        }
        return Some(Symbol::plain(match vk {
            b'A'..=b'Z' => vk & 31,
            b'2' if shift => 0,
            b'6' if shift => 30,
            0xbd if shift => 31,
            3 | 27 | 32 => vk,
            8 => 127,
            13 => 10,
            0xdb => 27,
            0xdc | 0xe2 => 28,
            0xdd => 29,
            _ => return None,
        }));
    }
    if vk.is_ascii_uppercase() && shift == (state[0x14] & 1 != 0) {
        return Some(Symbol::plain(vk.to_ascii_lowercase()));
    }
    character(vk, shift, hkl)
}

fn combine(accent: u16, unit: u16) -> Option<u16> {
    if unit == u16::from(b' ') {
        return Some(accent);
    }
    // US-International uses spacing ASCII punctuation and acute + C produces cedilla.
    let (bases, pairs) = match u8::try_from(accent).ok()? {
        b'\'' => ("aAcCeEiIoOuUyY", "áÁçÇéÉíÍóÓúÚýÝ"),
        b'"' => ("aAeEiIoOuUy", "äÄëËïÏöÖüÜÿ"),
        b'\x60' => ("aAeEiIoOuU", "àÀèÈìÌòÒùÙ"),
        b'~' => ("aAnNoO", "ãÃñÑõÕ"),
        b'^' => ("aAeEiIoOuU", "âÂêÊîÎôÔûÛ"),
        _ => return None,
    };
    let index = bases.find(char::from(u8::try_from(unit).ok()?))?;
    pairs.encode_utf16().nth(index)
}

pub(super) fn translate(vk: u8, state: &[u8; 256], hkl: u64, dead: &mut u16) -> ([u16; 2], i32) {
    if !supported(hkl) {
        return ([0; 2], 0);
    }
    let Some(ch) = translated(vk, state, hkl) else {
        return ([0; 2], 0);
    };
    if *dead != 0 {
        let pending = std::mem::take(dead);
        if let Some(unit) = combine(pending, ch.unit) {
            return ([unit, 0], 1);
        }
        return ([pending, ch.unit], 2);
    }
    if ch.dead {
        *dead = ch.unit;
        return ([ch.unit, 0], -1);
    }
    ([ch.unit, 0], 1)
}

pub(super) fn to_unicode_ex(img: &mut Image, cpu: &Cpu, hkl: u64, dead: &mut u16) -> Result<u64> {
    let vk = cpu.gpr[1] as u32;
    let keys = cpu.gpr[8];
    let cap = stack(img, cpu, 5)? as i32;
    let flags = stack(img, cpu, 6)? as u32;
    if cap <= 0 || keys == 0 || vk >= 256 || flags & !5 != 0 || cpu.gpr[2] & 0x8000 != 0 {
        return Ok(0);
    }
    let Ok(start) = img.offset(keys, 256) else {
        return bad(img, 998);
    };
    let state = img.mem[start..start + 256].try_into().unwrap();
    let mut next = *dead;
    let (units, len) = translate(vk as u8, state, hkl, &mut next);
    if len == 0 {
        return Ok(0);
    }
    let count = len.min(cap);
    let size = (count.unsigned_abs() as usize + 1).min(cap as usize) * 2;
    let Ok(start) = img.writable(cpu.gpr[9], size) else {
        return bad(img, 998);
    };
    for (out, unit) in img.mem[start..start + size]
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip(units.into_iter().chain([0]))
    {
        *out = unit.to_le_bytes();
    }
    if flags & 4 == 0 {
        *dead = next;
    }
    Ok(count as u32 as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn international_maps_preserve_dead_bit_and_character_width() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let p = img.stack - 128;
        for wide in [false, true] {
            for (scan, vk, ch, label) in [
                (0x28, 0xde, 0x27, "ACUTE ACCENT"),
                (0x29, 0xc0, 0x60, "GRAVE ACCENT"),
            ] {
                assert_eq!(map_ex(scan, 3, HKL_INTL, wide), vk as u64);
                assert_eq!(map_ex(vk, 2, HKL_INTL, wide), 0x80000000 | ch);
                assert_eq!(map_ex(vk, 2, HKL_US, wide), ch);
                assert_eq!(map_ex(0x70, 2, HKL_INTL, wide), 0);
                assert_eq!(map_ex(0x36, 2, HKL_INTL, wide), 0x36);
                assert_eq!(map_ex(0x41, 2, HKL_INTL, wide), 0x41);
                assert_eq!(name_ex(&mut img, scan << 16, p, 16, wide, HKL_INTL), Ok(12));
                assert_eq!(string(&img, p, wide).unwrap(), label);
                assert_eq!(name_ex(&mut img, scan << 16, p, 5, wide, HKL_INTL), Ok(4));
                assert_eq!(string(&img, p, wide).unwrap(), &label[..4]);
            }
        }
        let symbol = Symbol {
            unit: 0x0152,
            dead: true,
        };
        assert_eq!(symbol.mapped(true), 0x80000152);
        assert_eq!(symbol.mapped(false), 0x8000008c);
    }

    #[test]
    fn international_accents_combine_with_shift_and_caps_lock() {
        for (vk, shift, accent, base, lower, upper) in [
            (0xde, false, 0x27, b'E', 'é', 'É'),
            (0xde, false, 0x27, b'C', 'ç', 'Ç'),
            (0xde, true, 0x22, b'U', 'ü', 'Ü'),
            (0xc0, false, 0x60, b'I', 'ì', 'Ì'),
            (0xc0, true, 0x7e, b'N', 'ñ', 'Ñ'),
            (b'6', true, 0x5e, b'A', 'â', 'Â'),
        ] {
            let mut dead = 0;
            for modifiers in 0..4 {
                let mut state = [0; 256];
                state[0x14] = modifiers & 1;
                state[0xa1] = u8::from(shift) << 7;
                assert_eq!(
                    translate(vk, &state, HKL_INTL, &mut dead),
                    ([accent, 0], -1)
                );
                assert_eq!(translate(0x70, &state, HKL_INTL, &mut dead), ([0; 2], 0));
                assert_eq!(dead, accent);
                state[0xa1] = (modifiers & 2) << 6;
                let ch = if matches!(modifiers, 1 | 2) {
                    upper
                } else {
                    lower
                };
                assert_eq!(
                    translate(base, &state, HKL_INTL, &mut dead),
                    ([ch as u16, 0], 1)
                );
                assert_eq!(dead, 0);
            }
        }
    }

    #[test]
    fn dead_keys_are_independent_and_return_both_incompatible_units() {
        let mut a = 0;
        let mut b = 0;
        let mut state = [0; 256];
        let key = |vk, pending: &mut u16| translate(vk, &state, HKL_INTL, pending);
        assert_eq!(key(0xde, &mut a), ([0x27, 0], -1));
        assert_eq!(key(b'E', &mut b), ([0x65, 0], 1));
        assert_eq!(key(0xc0, &mut b), ([0x60, 0], -1));
        assert_eq!(key(b'E', &mut a), ([0xe9, 0], 1));
        assert_eq!(key(b' ', &mut b), ([0x60, 0], 1));
        assert_eq!(key(0xde, &mut b), ([0x27, 0], -1));
        assert_eq!(key(0xc0, &mut b), ([0x27, 0x60], 2));
        assert_eq!(key(0xde, &mut b), ([0x27, 0], -1));
        assert_eq!(key(b'X', &mut b), ([0x27, 0x78], 2));
        assert_eq!(b, 0);
        state[0x11] = 0x80;
        assert_eq!(translate(0xde, &state, HKL_INTL, &mut b), ([0; 2], 0));
        assert_eq!(b, 0);
    }

    #[test]
    fn to_unicode_ex_validates_writes_and_preserves_pending_on_preview() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut cpu = Cpu::default();
        let mut dead = 0;
        let out = img.stack - 512;
        let keys = out + 8;
        cpu.gpr[4] = img.stack;
        cpu.gpr[8] = keys;
        cpu.gpr[9] = out;
        cpu.gpr[1] = 0xde;
        img.put64(img.stack + 40, 3).unwrap();
        img.put64(img.stack + 48, 4).unwrap();
        img.put64(out, u64::MAX).unwrap();
        assert_eq!(
            to_unicode_ex(&mut img, &cpu, HKL_INTL, &mut dead),
            Ok(u32::MAX as u64)
        );
        assert_eq!(img.read64(out), Ok(0xffffffff00000027));
        assert_eq!(dead, 0);
        img.put64(img.stack + 48, 0).unwrap();
        assert_eq!(
            to_unicode_ex(&mut img, &cpu, HKL_INTL, &mut dead),
            Ok(u32::MAX as u64)
        );
        assert_eq!(dead, 0x27);
        cpu.gpr[1] = b'E' as u64;
        img.put64(img.stack + 48, 4).unwrap();
        assert_eq!(to_unicode_ex(&mut img, &cpu, HKL_INTL, &mut dead), Ok(1));
        assert_eq!(img.read64(out), Ok(0xffffffff000000e9));
        assert_eq!(dead, 0x27);
        img.put64(img.stack + 48, 0).unwrap();
        cpu.gpr[1] = b'X' as u64;
        let end = img.base + img.main_len as u64;
        cpu.gpr[9] = end - 4;
        write32(&mut img, end - 4, 0xdecafbad).unwrap();
        assert_eq!(to_unicode_ex(&mut img, &cpu, HKL_INTL, &mut dead), Ok(0));
        assert_eq!(read32(&img, end - 4), Ok(0xdecafbad));
        assert_eq!(dead, 0x27);
        img.put64(img.stack + 40, 1).unwrap();
        assert_eq!(to_unicode_ex(&mut img, &cpu, HKL_INTL, &mut dead), Ok(1));
        assert_eq!(read32(&img, end - 4), Ok(0xdeca0027));
        assert_eq!(dead, 0);
    }

    #[test]
    fn key_names_distinguish_physical_keys_and_honor_the_output_capacity() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let mut cpu = Cpu::default();
        let p = img.stack - 512;
        cpu.gpr[2] = p;
        for (op, wide) in [("GetKeyNameTextW", true), ("GetKeyNameTextA", false)] {
            for (bits, text) in [
                (0x1e, "A"),
                (0x0c, "-"),
                (0x36, "Right Shift"),
                (0x236, "Shift"),
                (0x11d, "Right Ctrl"),
                (0x31d, "Ctrl"),
                (0x4b, "Num 4"),
                (0x14b, "Left"),
                (0x58, "F12"),
                (0x145, "Num Lock"),
                (0x45, "Pause"),
            ] {
                cpu.gpr[1] = (bits << 16) | 1;
                cpu.gpr[8] = 16;
                assert_eq!(sys.window(op, &cpu, &mut img), Ok(text.len() as u64));
                assert_eq!(string(&img, p, wide).unwrap(), text);
            }
            cpu.gpr[1] = 0x14b << 16;
            cpu.gpr[8] = 3;
            img.put64(p, u64::MAX).unwrap();
            assert_eq!(sys.window(op, &cpu, &mut img), Ok(2));
            assert_eq!(string(&img, p, wide).unwrap(), "Le");
            assert_eq!(
                img.read64(p).unwrap() >> if wide { 48 } else { 24 },
                u64::MAX >> if wide { 48 } else { 24 }
            );
            cpu.gpr[8] = u64::MAX;
            assert_eq!(sys.window(op, &cpu, &mut img), Ok(0));
        }
    }

    #[test]
    fn to_unicode_uses_the_guest_state_and_writes_one_unit_only_on_success() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let mut cpu = Cpu::default();
        let p = img.stack - 512;
        let keys = p + 8;
        cpu.gpr[4] = img.stack;
        cpu.gpr[8] = keys;
        cpu.gpr[9] = p;
        img.put64(img.stack + 40, 1).unwrap();
        img.put64(img.stack + 48, 4).unwrap();
        let k = img.writable(keys, 256).unwrap();
        for (vk, shift, caps, ctrl, expected) in [
            (0x41, false, false, false, Some(b'a')),
            (0x41, true, false, false, Some(b'A')),
            (0x41, false, true, false, Some(b'A')),
            (0x41, true, true, false, Some(b'a')),
            (0x43, false, false, true, Some(3)),
            (0x32, true, false, true, Some(0)),
            (0x32, true, false, false, Some(b'@')),
            (0xbd, true, true, false, Some(b'_')),
            (0x70, false, false, false, None),
        ] {
            img.mem[k + 0x10] = (shift as u8) << 7;
            img.mem[k + 0x11] = (ctrl as u8) << 7;
            img.mem[k + 0x14] = caps as u8;
            cpu.gpr[1] = vk;
            img.put64(p, u64::MAX).unwrap();
            assert_eq!(
                sys.window("ToUnicode", &cpu, &mut img),
                Ok(expected.is_some() as u64)
            );
            let value = expected.map_or(u64::MAX, |ch| 0xffffffffffff0000 | ch as u64);
            assert_eq!(img.read64(p).unwrap(), value);
        }
        cpu.gpr[1] = 0x41;
        cpu.gpr[2] = 0x801e;
        assert_eq!(sys.window("ToUnicode", &cpu, &mut img), Ok(0));
        cpu.gpr[2] = 0x1e;
        cpu.gpr[8] = u64::MAX;
        assert_eq!(sys.window("ToUnicode", &cpu, &mut img), Ok(0));
        assert_eq!(img.read64(p).unwrap(), u64::MAX);
    }

    #[test]
    fn us_scan_codes_cover_the_keyboard_and_extended_modifiers() {
        for (scan, vk) in [
            (0x10, 0x51),
            (0x1e, 0x41),
            (0x2c, 0x5a),
            (0x28, 0xde),
            (0x0d, 0xbb),
            (0x56, 0xe2),
            (0x45, 0x90),
            (0x48, 0x26),
            (0x54, 0x2c),
            (0x3b, 0x70),
            (0x58, 0x7b),
            (0x64, 0x7c),
            (0x76, 0x87),
            (0xe035, 0x6f),
            (0xe05b, 0x5b),
            (0xe046, 3),
            (0xe11d, 0x13),
            (0xe020, 0xad),
        ] {
            assert_eq!(map(vk, 4, HKL_US), scan as u64);
            assert_eq!(map(vk, 0, 0), (scan & 0xff) as u64);
            assert_eq!(map(scan, 3, 0), vk as u64);
            assert_eq!(map(scan, 1, 0x409), vk as u64);
        }
        for (left, right, vk, generic) in [
            (0x2a, 0x36, 0xa0, 0x10),
            (0x1d, 0xe01d, 0xa2, 0x11),
            (0x38, 0xe038, 0xa4, 0x12),
        ] {
            assert_eq!(map(generic, 4, 0), left as u64);
            for (scan, side) in [(left, vk), (right, vk + 1)] {
                assert_eq!(map(side, 4, 0), scan as u64);
                assert_eq!(map(side, 0, 0), (scan & 0xff) as u64);
                assert_eq!(map(scan, 1, 0), generic as u64);
                assert_eq!(map(scan, 3, 0), side as u64);
            }
        }
        assert_eq!(map(0x67, 4, 0), 0x47);
        assert_eq!(map(0x47, 3, 0), 0x24);
        assert_eq!(map(0xe047, 3, 0), 0x24);
        assert_eq!(map(0xe01c, 1, 0), 0x0d);
        assert_eq!(map(0xe037, 3, 0), 0x2c);
        for (code, mode) in [(0, 0), (0x141, 4), (0x141, 2), (0xff1d, 3), (0x1e, 5)] {
            assert_eq!(map(code, mode, 0), 0);
        }
        assert_eq!(map(0x41, 0, 0x04070407), 0);
    }

    #[test]
    fn us_scan_table_includes_abnt_c2_and_stops_at_0x7e() {
        for wide in [false, true] {
            for mode in [1, 3] {
                assert_eq!(map_ex(0x7e, mode, HKL_US, wide), 0xc2);
                assert_eq!(map_ex(0x7f, mode, HKL_US, wide), 0);
            }
        }
    }

    #[test]
    fn ansi_and_wide_maps_use_the_same_us_layout_and_unshifted_characters() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let mut cpu = Cpu::default();
        let layout = sys.window("GetKeyboardLayout", &cpu, &mut img).unwrap();
        assert_eq!(layout, HKL_US);
        for op in [
            "MapVirtualKeyA",
            "MapVirtualKeyW",
            "MapVirtualKeyExA",
            "MapVirtualKeyExW",
        ] {
            cpu.gpr[8] = if op.contains("Ex") { layout } else { u64::MAX };
            cpu.gpr[2] = 2;
            for (vk, ch) in [
                (0x41, b'A'),
                (0x30, b'0'),
                (0x66, b'6'),
                (0xba, b';'),
                (0xc0, 96),
                (0xdb, b'['),
                (0xdc, b'\\'),
                (0xde, b'\''),
                (0x0d, 13),
                (0x70, 0),
            ] {
                cpu.gpr[1] = vk;
                assert_eq!(sys.window(op, &cpu, &mut img), Ok(ch as u64));
            }
        }
    }
}
