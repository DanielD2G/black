use super::*;

pub(super) const WM_INPUT: u32 = 0xff;
pub(super) const QS_RAWINPUT: u32 = 0x400;
const MOUSE: u32 = 0x0002_0001;
const INPUTSINK: u32 = 0x100;
const EXINPUTSINK: u32 = 0x1000;
const NOLEGACY: u32 = 0x30;
const HEADER: usize = 24;
const RECORD: usize = HEADER + 24;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Packet {
    pub(super) flags: u16,
    pub(super) buttons: u16,
    pub(super) data: u16,
    pub(super) delta: [i32; 2],
}

impl Packet {
    fn write(self, msg: &Message, dst: &mut [u8]) {
        dst.fill(0);
        dst[4..8].copy_from_slice(&(RECORD as u32).to_le_bytes());
        dst[8..16].copy_from_slice(&1u64.to_le_bytes());
        dst[16..24].copy_from_slice(&msg.wp.to_le_bytes());
        if dst.len() == HEADER {
            return;
        }
        dst[24..26].copy_from_slice(&self.flags.to_le_bytes());
        dst[28..30].copy_from_slice(&self.buttons.to_le_bytes());
        dst[30..32].copy_from_slice(&self.data.to_le_bytes());
        dst[36..44].copy_from_slice(&display::pack(self.delta).to_le_bytes());
        dst[44..48].copy_from_slice(&(msg.extra as u32).to_le_bytes());
    }
}

fn fail(img: &mut Image, code: u32) -> Result<u64> {
    set_error(img, code)?;
    Ok(u32::MAX as u64)
}

impl Windows {
    pub(super) fn raw_target(&self) -> Option<(u64, u32, u64)> {
        let &(flags, target) = self.raw_devices.get(&MOUSE)?;
        let foreground = [self.focus, self.active]
            .into_iter()
            .any(|h| self.items.get(&h).is_some_and(|item| !item.destroying));
        if !foreground && flags & (INPUTSINK | EXINPUTSINK) == 0 {
            return None;
        }
        let hwnd = if target != 0 { target } else { self.focus };
        let item = self.items.get(&hwnd).filter(|item| !item.destroying)?;
        Some((hwnd, item.tid, u64::from(!foreground)))
    }

    pub(super) fn no_legacy_mouse(&self) -> bool {
        self.raw_devices
            .get(&MOUSE)
            .is_some_and(|&(flags, _)| flags & NOLEGACY == NOLEGACY)
    }

    pub(super) fn registered_raw_devices(
        &self,
        img: &mut Image,
        out: u64,
        count: u64,
        stride: u32,
    ) -> Result<u64> {
        if stride != 16 || count == 0 {
            return fail(img, 87);
        }
        let Ok(cap) = read32(img, count) else {
            return fail(img, 998);
        };
        if out != 0 && cap == 0 {
            return fail(img, 87);
        }
        let n = self.raw_devices.len();
        if write32(img, count, n as u32).is_err() {
            return fail(img, 998);
        }
        if out == 0 {
            return Ok(0);
        }
        if (cap as usize) < n {
            return fail(img, 122);
        }
        let Ok(at) = img.writable(out, 16 * n) else {
            return fail(img, 998);
        };
        let mut rows: Vec<_> = self.raw_devices.iter().collect();
        rows.sort_unstable_by_key(|(usage, _)| usage.rotate_left(16));
        for ((&usage, &(flags, hwnd)), dst) in rows
            .into_iter()
            .zip(img.mem[at..at + 16 * n].as_chunks_mut::<16>().0)
        {
            dst[..4].copy_from_slice(&usage.to_le_bytes());
            dst[4..8].copy_from_slice(&flags.to_le_bytes());
            dst[8..].copy_from_slice(&hwnd.to_le_bytes());
        }
        Ok(n as u64)
    }

    pub(super) fn raw_data(
        &self,
        img: &mut Image,
        handle: u64,
        cmd: u32,
        out: u64,
        size: u64,
        header: u32,
    ) -> Result<u64> {
        let Some(msg) = self.raw_current.get(&img.tid).filter(|m| m.lp == handle) else {
            return fail(img, 6);
        };
        let Source::Raw(packet) = msg.source else {
            return fail(img, 6);
        };
        if header != HEADER as u32 || size == 0 {
            return fail(img, 87);
        }
        let len = match cmd {
            0x10000003 => RECORD,
            0x10000005 => HEADER,
            _ => return fail(img, 87),
        };
        if out == 0 {
            if write32(img, size, len as u32).is_err() {
                return fail(img, 998);
            }
            return Ok(0);
        }
        let Ok(cap) = read32(img, size) else {
            return fail(img, 998);
        };
        if (cap as usize) < len {
            return fail(img, 122);
        }
        let Ok(at) = img.writable(out, len) else {
            return fail(img, 998);
        };
        packet.write(msg, &mut img.mem[at..at + len]);
        Ok(len as u64)
    }

    pub(super) fn raw_buffer(
        &mut self,
        img: &mut Image,
        out: u64,
        size: u64,
        header: u32,
    ) -> Result<u64> {
        if header != HEADER as u32 || size == 0 {
            return fail(img, 87);
        }
        let Ok(cap) = read32(img, size) else {
            return fail(img, 998);
        };
        if img.writable(size, 4).is_err() {
            return fail(img, 998);
        }
        let tid = img.tid;
        let limit = if out == 0 { 0 } else { cap as usize / RECORD };
        let available = self
            .messages
            .iter()
            .filter(|m| m.tid == tid && matches!(m.source, Source::Raw(_)))
            .take(limit.max(1))
            .count();
        if out == 0 || available == 0 {
            write32(img, size, if available == 0 { 0 } else { RECORD as u32 })?;
            return Ok(0);
        }
        if limit > 0 {
            let len = RECORD * available;
            let Ok(at) = img.writable(out, len) else {
                return fail(img, 998);
            };
            let mut records = img.mem[at..at + len].as_chunks_mut::<RECORD>().0.iter_mut();
            let mut time = 0;
            self.messages.retain(|msg| {
                if msg.tid == tid
                    && let Source::Raw(packet) = msg.source
                    && let Some(dst) = records.next()
                {
                    packet.write(msg, dst);
                    time = msg.time;
                    return false;
                }
                true
            });
            self.last_message.entry(tid).or_default().time = time;
            if let Some(seen) = self.seen.get_mut(&tid) {
                *seen &= !QS_RAWINPUT;
            }
        }
        // Win64 consumes one exactly fitting RAWINPUT but still reports insufficient space.
        if cap as usize <= RECORD {
            write32(img, size, RECORD as u32)?;
            return fail(img, 122);
        }
        Ok(available as u64)
    }
}
