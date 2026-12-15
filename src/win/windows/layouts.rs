use super::*;

pub(in crate::win) const KLIDS: [&str; 2] = ["00000409", "00020409"];
pub(super) const US: u64 = 0x04090409;
pub(super) const INTL: u64 = 0xf0010409;
const KLF_ACTIVATE: u32 = 1;
const KLF_REORDER: u32 = 8;

#[derive(Default)]
struct ThreadLayout {
    international: bool,
    dead: u16,
}

#[derive(Default)]
pub(super) struct Layouts {
    threads: BTreeMap<u32, ThreadLayout>,
    installed: bool,
    intl_first: bool,
}

impl Windows {
    pub(super) fn hkl(&self, tid: u32) -> u64 {
        if self.layouts.installed
            && self
                .layouts
                .threads
                .get(&tid)
                .is_some_and(|s| s.international)
        {
            INTL
        } else {
            US
        }
    }

    pub(super) fn key_data(&mut self, tid: u32) -> (&messages::Keys, &mut u16) {
        (
            &self.keys,
            &mut self.layouts.threads.entry(tid).or_default().dead,
        )
    }

    pub(super) fn dead_mut(&mut self, tid: u32) -> &mut u16 {
        self.key_data(tid).1
    }

    pub(crate) fn key_exit(&mut self, tid: u32) {
        self.layouts.threads.remove(&tid);
        self.keys.exit(tid);
        self.raw_current.remove(&tid);
    }

    fn activate_hkl(&mut self, tid: u32, layout: u64, flags: u32) -> u64 {
        let previous = self.hkl(tid);
        if flags & KLF_REORDER != 0 {
            self.layouts.intl_first = layout == INTL;
        }
        if previous != layout {
            self.layouts.threads.insert(
                tid,
                ThreadLayout {
                    international: layout == INTL,
                    dead: 0,
                },
            );
            if self
                .items
                .get(&self.focus)
                .is_some_and(|w| w.tid == tid && !w.destroying)
            {
                self.notify(vec![[self.focus, 0x51, 0, layout]]);
            }
        }
        previous
    }

    pub(super) fn layout_api(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let a = cpu.gpr[1];
        let b = cpu.gpr[2];
        let flags = b as u32;
        let wide = op.ends_with('W');
        let tid = img.tid;
        match op {
            "GetKeyboardLayout" => {
                let requested = a as u32;
                let target = if requested == 0 {
                    tid
                } else if self.child_ids.is_some_and(|(_, id)| id == requested) {
                    1
                } else {
                    requested
                };
                Ok(self.hkl(target))
            }
            "GetKeyboardLayoutNameA" | "GetKeyboardLayoutNameW" => {
                let klid = KLIDS[usize::from(self.hkl(tid) == INTL)];
                if output(img, a, 9, klid, wide) != Ok(8) {
                    return bad(img, 998);
                }
                Ok(1)
            }
            "GetKeyboardLayoutList" => {
                let count = 1 + usize::from(self.layouts.installed);
                let capacity = a as i32;
                if capacity < 0 {
                    return bad(img, 87);
                }
                if capacity == 0 || b == 0 {
                    return Ok(count as u64);
                }
                let n = count.min(capacity as usize);
                let Ok(p) = img.writable(b, n * 8) else {
                    return bad(img, 998);
                };
                let order = if self.layouts.intl_first {
                    [INTL, US]
                } else {
                    [US, INTL]
                };
                for (field, hkl) in img.mem[p..p + n * 8]
                    .as_chunks_mut::<8>()
                    .0
                    .iter_mut()
                    .zip(order)
                {
                    *field = hkl.to_le_bytes();
                }
                Ok(n as u64)
            }
            "LoadKeyboardLayoutA" | "LoadKeyboardLayoutW" => {
                if flags & !(KLF_ACTIVATE | 2 | KLF_REORDER | 0x80) != 0 {
                    return bad(img, 50);
                }
                let Ok(name) = string(img, a, wide) else {
                    return bad(img, 998);
                };
                let layout = if name == KLIDS[0] {
                    US
                } else if name == KLIDS[1] {
                    self.layouts.installed = true;
                    INTL
                } else {
                    return bad(img, 1457);
                };
                if flags & KLF_ACTIVATE != 0 {
                    self.activate_hkl(tid, layout, flags);
                }
                Ok(layout)
            }
            "ActivateKeyboardLayout" => {
                if flags & !(KLF_REORDER | 0x80) != 0 {
                    return bad(img, 50);
                }
                let layout = match a {
                    0 | 1 if self.layouts.installed && self.hkl(tid) == US => INTL,
                    0 | 1 | US => US,
                    INTL if self.layouts.installed => INTL,
                    _ => return bad(img, 1457),
                };
                Ok(self.activate_hkl(tid, layout, flags))
            }
            "UnloadKeyboardLayout" => {
                if a == US {
                    return bad(img, 170);
                }
                if a != INTL || !self.layouts.installed {
                    return bad(img, 1457);
                }
                if self.layouts.threads.values().any(|s| s.international) {
                    return bad(img, 170);
                }
                self.layouts.installed = false;
                self.layouts.intl_first = false;
                Ok(1)
            }
            _ => unreachable!(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn thread_layout_lifetime_and_focus_changes_are_separate() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut win = Windows::default();
        let tid = img.tid;
        let other = tid + 1;
        win.layouts.installed = true;
        assert_eq!(win.activate_hkl(tid, US, 0), US);
        assert!(win.layouts.threads.is_empty());
        assert_eq!(win.activate_hkl(other, INTL, 0), US);
        *win.dead_mut(other) = 0x27;
        assert_eq!(win.hkl(tid), US);
        assert_eq!(win.hkl(other), INTL);
        assert_eq!(win.activate_hkl(other, INTL, 0), INTL);
        assert_eq!(*win.dead_mut(other), 0x27);
        assert!(win.pending.is_none());
        win.key_exit(other);
        assert_eq!(win.hkl(other), US);
        assert_eq!(*win.dead_mut(other), 0);
        let mut cpu = Cpu::default();
        win.child_ids = Some((1234, 777));
        img.tid = 1;
        win.activate_hkl(1, INTL, 0);
        cpu.gpr[1] = 777;
        assert_eq!(
            win.layout_api("GetKeyboardLayout", &cpu, &mut img),
            Ok(INTL)
        );
        cpu.gpr[1] = 888;
        assert_eq!(win.layout_api("GetKeyboardLayout", &cpu, &mut img), Ok(US));
    }
}

fn scan_key(unit: u16, hkl: u64) -> u64 {
    use std::sync::OnceLock;
    static REVERSE: [OnceLock<[u16; 256]>; 2] = [const { OnceLock::new() }; 2];
    let index = match hkl {
        US | 0x409 => 0,
        INTL => 1,
        _ => return 0xffff,
    };
    let Some(byte) = cp1252_encode(unit) else {
        return 0xffff;
    };
    let map = REVERSE[index].get_or_init(|| {
        let mut keys = [0xffff; 256];
        let mut state = [0u8; 256];
        for modifiers in [0u16, 1, 2, 3, 6, 7] {
            for bit in 0..3 {
                state[0x10 + bit] = if modifiers & (1 << bit) != 0 { 0x80 } else { 0 };
            }
            for vk in 8..=0xfe {
                if (0x60..=0x6f).contains(&vk) {
                    continue;
                }
                let (out, n) = keyboard::translate(vk, &state, hkl, &mut 0);
                if n == 1
                    && let Some(ch) = cp1252_encode(out[0])
                {
                    let value = &mut keys[ch as usize];
                    if *value == 0xffff {
                        *value = modifiers << 8 | u16::from(vk);
                    }
                }
            }
        }
        keys
    });
    u64::from(map[byte as usize])
}

impl Windows {
    pub(super) fn key_conversion(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [a, b, c] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
        let wide = op.ends_with('W');
        let explicit = match op {
            "MapVirtualKeyExA" | "MapVirtualKeyExW" => c,
            "VkKeyScanExA" | "VkKeyScanExW" => b,
            "ToUnicodeEx" => stack(img, cpu, 7)?,
            _ => 0,
        };
        let hkl = if explicit == 0 {
            self.hkl(img.tid)
        } else {
            explicit
        };
        match op {
            "MapVirtualKeyA" | "MapVirtualKeyW" | "MapVirtualKeyExA" | "MapVirtualKeyExW" => {
                Ok(keyboard::map_ex(a as u32, b as u32, hkl, wide))
            }
            "VkKeyScanA" | "VkKeyScanW" | "VkKeyScanExA" | "VkKeyScanExW" => Ok(scan_key(
                if wide {
                    a as u16
                } else {
                    cp1252_decode(a as u8)
                },
                hkl,
            )),
            "GetKeyNameTextA" | "GetKeyNameTextW" => {
                keyboard::name_ex(img, a as u32, b, c as i32, wide, hkl)
            }
            "ToUnicode" | "ToUnicodeEx" => {
                keyboard::to_unicode_ex(img, cpu, hkl, self.dead_mut(img.tid))
            }
            _ => unreachable!(),
        }
    }
}

#[test]
fn reverse_mapping_prefers_main_keys_and_preserves_character_state() {
    for hkl in [US, INTL] {
        for (c, expected) in [
            (b'a', 65),
            (b'A', 0x141),
            (b'+', 0x1bb),
            (b'0', 0x30),
            (b'!', 0x131),
            (1, 0x241),
            (27, 27),
            (b'\r', 13),
        ] {
            assert_eq!(scan_key(c.into(), hkl), expected);
        }
        assert_eq!(scan_key(0x4e2d, hkl), 0xffff);
        for byte in 0..=127 {
            let key = scan_key(byte, hkl);
            if key == 0xffff {
                continue;
            }
            let mut state = [0; 256];
            for bit in 0..3 {
                if key & (1 << (8 + bit)) != 0 {
                    state[0x10 + bit] = 0x80;
                }
            }
            assert_eq!(
                keyboard::translate(key as u8, &state, hkl, &mut 0),
                ([byte, 0], 1)
            );
        }
    }
}
