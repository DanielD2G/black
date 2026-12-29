use super::*;

const EXTENDED: u32 = 1;
const KEYUP: u32 = 2;
const UNICODE: u32 = 4;
const SCANCODE: u32 = 8;
const VK_SHIFT: u8 = 0x10;
const VK_CONTROL: u8 = 0x11;
const VK_MENU: u8 = 0x12;
const VK_NUMLOCK: u8 = 0x90;
const VK_PACKET: u8 = 0xe7;
const DOWN: u8 = 0x80;
const PRESSED: u8 = 0x40;

type Table = [u8; 256];

pub(in crate::win::windows) struct Keys {
    desktop: Table,
    queues: BTreeMap<u32, Table>,
    alt_alone: bool,
}

impl Default for Keys {
    fn default() -> Self {
        Self {
            desktop: [0; 256],
            queues: BTreeMap::new(),
            alt_alone: false,
        }
    }
}

fn generic(key: u8) -> u8 {
    match key {
        0xa0..=0xa5 => VK_SHIFT + (key - 0xa0) / 2,
        _ => key,
    }
}

fn update(state: &mut Table, key: u8, down: bool, recent: u8) {
    let set = |value: &mut u8, down: bool| {
        if down != (*value & DOWN != 0) {
            if down {
                *value = (*value ^ 1) | DOWN | recent;
            } else {
                *value &= !DOWN;
            }
        }
    };
    set(&mut state[key as usize], down);
    let vk = generic(key);
    if key != vk {
        let both = state[key as usize] | state[(key ^ 1) as usize];
        set(&mut state[vk as usize], both & DOWN != 0);
    }
}

impl Keys {
    pub(in crate::win::windows) fn exit(&mut self, tid: u32) {
        self.queues.remove(&tid);
    }

    fn state(&self, tid: u32) -> &Table {
        self.queues.get(&tid).unwrap_or(&[0; 256])
    }

    pub(super) fn receive(&mut self, tid: u32, key: u8, down: bool) {
        let state = self.queues.entry(tid).or_insert_with(|| [0; 256]);
        update(state, key, down, 0);
    }

    pub(super) fn get(&self, tid: u32, key: u32) -> u64 {
        self.state(tid)
            .get(key as usize)
            .map_or(0, |&v| v as i8 as u16 as u64)
    }

    pub(super) fn poll(&mut self, key: u32) -> u64 {
        let Some(value) = self.desktop.get_mut(key as usize) else {
            return 0;
        };
        let result = u64::from(*value & DOWN) << 8 | u64::from(*value & PRESSED != 0);
        *value &= !PRESSED;
        result
    }

    pub(super) fn read(&self, img: &mut Image, p: u64) -> Result<u64> {
        let Ok(at) = img.writable(p, 256) else {
            return bad(img, 998);
        };
        img.mem[at..at + 256].copy_from_slice(self.state(img.tid));
        Ok(1)
    }

    pub(super) fn set(&mut self, img: &mut Image, p: u64) -> Result<u64> {
        let Ok(at) = img.offset(p, 256) else {
            return bad(img, 998);
        };
        let state = self.queues.entry(img.tid).or_insert_with(|| [0; 256]);
        for (dst, src) in state.iter_mut().zip(&img.mem[at..at + 256]) {
            *dst = src & 0x81;
        }
        Ok(1)
    }

    pub(super) fn down(&self, key: u8) -> bool {
        self.desktop[key as usize] & DOWN != 0
    }

    fn system_key(&mut self, vk: u8, up: bool) -> bool {
        let alt = self.down(VK_MENU);
        let ctrl = self.down(VK_CONTROL);
        let sys = match vk {
            VK_MENU if up => alt && self.alt_alone,
            VK_MENU => !ctrl,
            VK_CONTROL => up && alt,
            0x79 => true, // F10
            _ => alt && !ctrl,
        };
        if sys {
            self.alt_alone = vk == VK_MENU && !up;
        }
        sys
    }
}

struct KeyInput {
    vk: u8,
    scan: u16,
    flags: u32,
    time: u32,
    extra: u64,
}

impl KeyInput {
    fn resolve(&self, hkl: u64, keys: &Keys) -> u8 {
        let extended = self.flags & EXTENDED != 0;
        if self.flags & UNICODE != 0 {
            return VK_PACKET;
        }
        if self.flags & SCANCODE != 0 {
            let scan = u32::from(self.scan & 0xff);
            if extended {
                return match scan {
                    0x36 => 0xa1,
                    0x45 => VK_NUMLOCK,
                    _ => keyboard::map_ex(0xe000 | scan, 3, hkl, true) as u8,
                };
            }
            if keys.desktop[VK_NUMLOCK as usize] & 1 != 0 && !keys.down(VK_SHIFT) {
                match scan {
                    0x47..=0x49 => return 0x67 + (scan - 0x47) as u8,
                    0x4b..=0x4d => return 0x64 + (scan - 0x4b) as u8,
                    0x4f..=0x51 => return 0x61 + (scan - 0x4f) as u8,
                    0x52 => return 0x60,
                    0x53 => return 0x6e,
                    _ => {}
                }
            }
            return keyboard::map_ex(scan, 3, hkl, true) as u8;
        }
        match self.vk {
            VK_SHIFT..=VK_MENU => 0xa0 + 2 * (self.vk - VK_SHIFT) + u8::from(extended),
            0xa0..=0xa5 if extended => self.vk | 1,
            _ => self.vk,
        }
    }
}

impl Windows {
    fn key_target(&self, current: u32) -> (u64, u32) {
        let hwnd = if self.focus == 0 {
            self.active
        } else {
            self.focus
        };
        self.items
            .get(&hwnd)
            .filter(|w| !w.destroying && w.parent != HWND_MESSAGE && w.style & WS_DISABLED == 0)
            .map_or((0, current), |w| (hwnd, w.tid))
    }

    fn inject(&mut self, (hwnd, tid): (u64, u32), hkl: u64, input: KeyInput) -> bool {
        let key = input.resolve(hkl, &self.keys);
        if key == 0 {
            return true;
        }
        if hwnd != 0 && self.messages.len() >= MAX_MESSAGES {
            return false;
        }
        let vk = generic(key);
        let up = input.flags & KEYUP != 0;
        let sys = self.keys.system_key(vk, up) || self.focus == 0;
        let previous = self.keys.down(vk);
        update(&mut self.keys.desktop, key, !up, PRESSED);
        if hwnd == 0 {
            return true;
        }
        let lp = if input.flags & UNICODE != 0 {
            u64::from(input.scan) << 16
        } else {
            (u64::from(input.scan & 0xff) << 16)
                | (u64::from(input.flags & EXTENDED != 0 && vk != VK_SHIFT) << 24)
                | (u64::from(self.keys.down(VK_MENU)) << 29)
                | (u64::from(previous || up) << 30)
                | (u64::from(up) << 31)
        };
        self.enqueue(Message {
            hwnd,
            tid,
            id: 0x100 + u32::from(up) + 4 * u32::from(sys),
            wp: u64::from(vk),
            lp: lp | 1,
            time: input.time,
            point: self.point,
            source: Source::Key(key),
            extra: input.extra,
        })
    }

    pub(super) fn translate(&mut self, msg: Message, tick: u32) -> u64 {
        if !matches!(msg.id, 0x100 | 0x104) || msg.wp > 255 {
            return u64::from((0x100..=0x109).contains(&msg.id));
        }
        let (units, count, lp) = if msg.wp == u64::from(VK_PACKET) {
            ([(msg.lp >> 16) as u16, 0], 1, msg.lp & 0xffff)
        } else {
            let hkl = self.hkl(msg.tid);
            let (keys, dead) = self.key_data(msg.tid);
            let (units, n) = keyboard::translate(msg.wp as u8, keys.state(msg.tid), hkl, dead);
            (units, n, msg.lp)
        };
        for unit in units.into_iter().take(count.unsigned_abs() as usize) {
            self.enqueue(Message {
                id: msg.id + if count < 0 { 3 } else { 2 },
                wp: u64::from(unit),
                lp,
                time: tick,
                ..msg
            });
        }
        1
    }
}

impl System {
    pub(super) fn keybd_event(
        &mut self,
        img: &mut Image,
        vk: u8,
        scan: u8,
        flags: u32,
        extra: u64,
    ) -> Result<()> {
        let target = self.windows.key_target(img.tid);
        let input = KeyInput {
            vk,
            scan: scan.into(),
            flags,
            time: self.clock.elapsed().as_millis() as u32,
            extra,
        };
        if self
            .windows
            .inject(target, self.windows.hkl(target.1), input)
        {
            self.sync.wake |= target.1 != img.tid;
        } else {
            set_error(img, 1816)?;
        }
        Ok(())
    }

    pub(super) fn send_input(
        &mut self,
        img: &mut Image,
        count: u32,
        ptr: u64,
        size: u32,
    ) -> Result<u64> {
        const SIZE: usize = 40;
        if count == 0 || size != SIZE as u32 {
            return bad(img, 87);
        }
        let len = count as usize * SIZE;
        let Ok(start) = img.offset(ptr, len) else {
            return bad(img, 998);
        };
        let target = self.windows.key_target(img.tid);
        let hkl = self.windows.hkl(target.1);
        let now = self.clock.elapsed().as_millis() as u32;
        let mut sent = 0;
        for row in img.mem[start..start + len].as_chunks::<SIZE>().0 {
            let kind = u32::from_le_bytes(row[..4].try_into().unwrap());
            if kind == 0 {
                match self
                    .windows
                    .inject_mouse(img.tid, MouseInput::read(row, now))
                {
                    Ok(wake) => self.sync.wake |= wake,
                    Err(code) => {
                        set_error(img, code)?;
                        break;
                    }
                }
                sent += 1;
                continue;
            }
            if kind != 1 {
                set_error(img, if kind == 2 { 120 } else { 87 })?;
                break;
            }
            let flags = u32::from_le_bytes(row[12..16].try_into().unwrap());
            let time = u32::from_le_bytes(row[16..20].try_into().unwrap());
            let input = KeyInput {
                vk: row[8],
                scan: u16::from_le_bytes(row[10..12].try_into().unwrap()),
                flags,
                time: if time == 0 { now } else { time },
                extra: u64::from_le_bytes(row[24..32].try_into().unwrap()),
            };
            if !self.windows.inject(target, hkl, input) {
                set_error(img, 1816)?;
                break;
            }
            self.sync.wake |= target.1 != img.tid;
            sent += 1;
        }
        Ok(sent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(vk: u8, scan: u16, flags: u32) -> KeyInput {
        KeyInput {
            vk,
            scan,
            flags,
            time: 99,
            extra: 0xfedc_ba98_7654_3210,
        }
    }

    #[test]
    fn numpad_follows_numlock_and_shift_without_remapping_extended_navigation() {
        let mut keys = Keys::default();
        let us = 0x04090409;
        for num in [false, true] {
            for shift in [false, true] {
                keys.desktop[VK_NUMLOCK as usize] = u8::from(num);
                update(&mut keys.desktop, 0xa1, shift, PRESSED);
                for (scan, navigation, number) in [
                    (0x52, 0x2d, 0x60),
                    (0x4f, 0x23, 0x61),
                    (0x50, 0x28, 0x62),
                    (0x51, 0x22, 0x63),
                    (0x4b, 0x25, 0x64),
                    (0x4c, 0x0c, 0x65),
                    (0x4d, 0x27, 0x66),
                    (0x47, 0x24, 0x67),
                    (0x48, 0x26, 0x68),
                    (0x49, 0x21, 0x69),
                    (0x53, 0x2e, 0x6e),
                ] {
                    let vk = if num && !shift { number } else { navigation };
                    assert_eq!(input(b'X', 0xe000 | scan, SCANCODE).resolve(us, &keys), vk);
                    if scan != 0x4c {
                        assert_eq!(
                            input(0, scan, SCANCODE | EXTENDED).resolve(us, &keys),
                            navigation
                        );
                    }
                }
                assert_eq!(input(0x26, 0x48, 0).resolve(us, &keys), 0x26);
            }
        }
    }

    #[test]
    fn lock_and_modifier_transitions_do_not_repeat_or_leak_between_queues() {
        let mut keys = Keys::default();
        for vk in [VK_NUMLOCK, 0x14, 0x91] {
            for (down, expected) in [
                (true, 0x81),
                (true, 0x81),
                (false, 1),
                (false, 1),
                (true, 0x80),
                (false, 0),
            ] {
                keys.receive(7, vk, down);
                assert_eq!(keys.state(7)[vk as usize], expected);
            }
        }
        for left in [0xa0, 0xa2, 0xa4] {
            let vk = generic(left) as usize;
            keys.receive(7, left, true);
            keys.receive(7, left + 1, true);
            keys.receive(7, left, false);
            assert_eq!(keys.state(7)[vk], 0x81);
            assert_eq!(keys.state(7)[left as usize], 1);
            assert_eq!(keys.state(7)[left as usize + 1], 0x81);
            assert_eq!(keys.state(8)[vk], 0);
            assert_eq!(keys.poll(vk as u32), 0);
            keys.receive(7, left + 1, false);
            assert_eq!(keys.state(7)[vk], 1);
        }
        keys.exit(7);
        assert_eq!(keys.state(7), &[0; 256]);
    }

    #[test]
    fn peek_and_posted_keys_do_not_advance_keyboard_state() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let tid = img.tid;
        let out = img.stack - 512;
        let mut filter = Filter {
            hwnd: 0,
            low: 0x100,
            high: 0x109,
            kinds: u32::MAX,
            out,
            remove: false,
            blocking: false,
        };
        sys.windows.focus = 12;
        let key = input(b'X', 0xe01d, SCANCODE | EXTENDED);
        assert!(sys.windows.inject((12, tid), sys.windows.hkl(tid), key));
        assert_eq!(sys.windows.keys.poll(0xa3), 0x8001);
        assert_eq!(sys.windows.keys.poll(0xa3), 0x8000);
        assert_eq!(sys.windows.keys.poll(0x11), 0x8001);
        assert_eq!(sys.windows.keys.poll(0xa2), 0);
        assert_eq!(sys.windows.status(tid, 0x109), 0x10001);
        assert_eq!(sys.message_ready(&mut img, tid, filter), Ok(Some(1)));
        assert_eq!(img.read64(out + 16), Ok(0x11));
        assert_eq!(img.read64(out + 24), Ok(0x011d0001));
        assert_eq!(sys.windows.keys.get(tid, 0xa3), 0);
        assert!(sys.windows.enqueue(Message {
            tid,
            hwnd: 12,
            id: 0x100,
            wp: 0x41,
            ..Message::default()
        }));
        filter.remove = true;
        assert_eq!(sys.message_ready(&mut img, tid, filter), Ok(Some(1)));
        assert_eq!(img.read64(out + 16), Ok(0x41));
        assert_eq!(sys.windows.keys.get(tid, 0x41), 0);
        assert_eq!(sys.windows.keys.get(tid, 0x11), 0);
        assert_eq!(sys.message_ready(&mut img, tid, filter), Ok(Some(1)));
        assert_eq!(sys.windows.keys.get(tid, 0x11) & 0x8000, 0x8000);
        assert_eq!(sys.windows.keys.get(tid, 0xa3) & 0x8000, 0x8000);
        assert_eq!(sys.windows.keys.get(tid, 0xa2), 0);
        assert_eq!(sys.windows.last_message[&tid].extra, 0xfedc_ba98_7654_3210);
    }

    #[test]
    fn alt_chords_and_f10_produce_system_messages_and_context_bits() {
        let mut win = Windows {
            focus: 42,
            ..Default::default()
        };
        for (key, flags, message, bits) in [
            (VK_MENU, 0, 0x104, 0x20),
            (VK_MENU, KEYUP, 0x105, 0xc0),
            (VK_MENU, 0, 0x104, 0x20),
            (b'G', 0, 0x104, 0x20),
            (b'G', 0, 0x104, 0x60),
            (b'G', KEYUP, 0x105, 0xe0),
            (VK_MENU, KEYUP, 0x101, 0xc0),
            (0x79, 0, 0x104, 0),
            (0x79, KEYUP, 0x105, 0xc0),
            (VK_CONTROL, 0, 0x100, 0),
            (VK_MENU, 0, 0x100, 0x20),
            (VK_MENU, KEYUP, 0x101, 0xc0),
            (VK_CONTROL, KEYUP, 0x101, 0xc0),
        ] {
            assert!(win.inject((42, 7), win.hkl(7), input(key, 0, flags)));
            let msg = win.messages.pop_front().unwrap();
            assert_eq!(
                (msg.id, msg.wp, msg.lp >> 24),
                (message, u64::from(key), bits)
            );
        }
    }

    #[test]
    fn cursor_moves_and_repeated_keys_preserve_the_desktop_and_queue_bits() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let tid = img.tid;
        let mut cpu = Cpu::default();
        sys.keybd_event(&mut img, VK_CONTROL, 0x1d, EXTENDED, 0)
            .unwrap();
        sys.windows.keys.receive(tid, 0xa3, true);
        assert_eq!(sys.windows.keys.poll(0xa3), 0x8001);
        let desktop = sys.windows.keys.desktop;
        let queue = *sys.windows.keys.state(tid);
        sys.keybd_event(&mut img, VK_CONTROL, 0x1d, EXTENDED, 0)
            .unwrap();
        sys.windows.keys.receive(tid, 0xa3, true);
        cpu.gpr[1] = 111;
        cpu.gpr[2] = 222;
        assert_eq!(sys.window("SetCursorPos", &cpu, &mut img), Ok(1));
        assert_eq!(sys.windows.point, [111, 222]);
        assert_eq!(sys.windows.keys.desktop, desktop);
        assert_eq!(sys.windows.keys.state(tid), &queue);
        assert_eq!(sys.windows.keys.poll(0xa3), 0x8000);
    }

    #[test]
    fn keyboard_state_buffers_touch_exactly_one_table_and_never_modify_async_keys() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let mut cpu = Cpu::default();
        let p = img.stack - 512;
        let at = img.writable(p, 258).unwrap();
        img.mem[at..at + 258].fill(0xff);
        cpu.gpr[1] = p + 1;
        assert_eq!(sys.window("SetKeyboardState", &cpu, &mut img), Ok(1));
        assert_eq!(sys.windows.keys.desktop, [0; 256]);
        img.mem[at + 1..at + 257].fill(0);
        assert_eq!(sys.window("GetKeyboardState", &cpu, &mut img), Ok(1));
        assert_eq!(&img.mem[at + 1..at + 257], &[0x81; 256]);
        assert_eq!((img.mem[at], img.mem[at + 257]), (0xff, 0xff));
        cpu.gpr[1] = u64::MAX;
        for op in ["GetKeyboardState", "SetKeyboardState"] {
            assert_eq!(sys.window(op, &cpu, &mut img), Ok(0));
            assert_eq!(read32(&img, img.teb + 0x68), Ok(998));
        }
        assert_eq!(sys.windows.keys.state(img.tid), &[0x81; 256]);
    }

    #[test]
    fn send_input_counts_only_accepted_records_and_preserves_state_on_overflow() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let ptr = img.stack - 512;
        for (count, p, size, error) in [(0, ptr, 40, 87), (1, ptr, 32, 87), (1, u64::MAX, 40, 998)]
        {
            assert_eq!(sys.send_input(&mut img, count, p, size), Ok(0));
            assert_eq!(read32(&img, img.teb + 0x68), Ok(error));
        }
        img.put64(ptr, 1).unwrap();
        img.put64(ptr + 8, 0x41).unwrap();
        write32(&mut img, ptr + 40, 2).unwrap();
        assert_eq!(sys.send_input(&mut img, 2, ptr, 40), Ok(1));
        assert_eq!(read32(&img, img.teb + 0x68), Ok(120));
        assert_eq!(sys.windows.keys.poll(0x41), 0x8001);
        assert!(sys.windows.messages.is_empty());
        sys.windows
            .messages
            .resize(MAX_MESSAGES, Message::default());
        assert!(
            !sys.windows
                .inject((34, 7), sys.windows.hkl(7), input(0x41, 0, KEYUP))
        );
        assert_eq!(sys.windows.keys.poll(0x41), 0x8000);
    }
}
