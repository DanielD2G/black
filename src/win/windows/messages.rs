use super::*;

mod keyevent;
mod mouse;
mod raw;
pub(super) use keyevent::Keys;
use mouse::MouseInput;

const MAX_MESSAGES: usize = 10000;
// A pump can alternate filters, e.g. for keyboard and mouse input.
const REMEMBERED_FILTERS: usize = 8;

const WM_QUIT: u32 = 0x12;
const WM_TIMER: u32 = 0x113;
const WM_PAINT: u32 = 0x0f;
const WM_MOUSELEAVE: u32 = 0x02a3;
const WM_MOUSEMOVE: u32 = 0x200;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Source {
    #[default]
    Posted,
    Interface {
        slot: usize,
        wide: bool,
    },
    Key(u8),
    Raw(raw::Packet),
    Mouse {
        merge: bool,
    },
}

impl Source {
    fn posted(self) -> bool {
        matches!(self, Self::Posted | Self::Interface { .. })
    }
}

pub(super) struct HidInterface {
    name: String,
    addresses: [u64; 2],
    pending: bool,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Message {
    pub(super) hwnd: u64,
    tid: u32,
    id: u32,
    wp: u64,
    lp: u64,
    time: u32,
    point: [i32; 2],
    source: Source,
    extra: u64,
}

impl Message {
    fn read(img: &Image, p: u64) -> Result<Self> {
        img.offset(p, 48)?;
        Ok(Self {
            hwnd: img.read64(p)?,
            tid: img.tid,
            id: read32(img, p + 8)?,
            wp: img.read64(p + 16)?,
            lp: img.read64(p + 24)?,
            time: read32(img, p + 32)?,
            point: [read32(img, p + 36)? as i32, read32(img, p + 40)? as i32],
            ..Message::default()
        })
    }

    fn write(self, img: &mut Image, p: u64) -> Result<()> {
        let at = img.writable(p, 48)?;
        let data = &mut img.mem[at..at + 48];
        for (chunk, value) in data.as_chunks_mut::<8>().0.iter_mut().zip([
            self.hwnd,
            self.id as u64,
            self.wp,
            self.lp,
            self.time as u64 | ((self.point[0] as u64) << 32),
            self.point[1] as u32 as u64,
        ]) {
            *chunk = value.to_le_bytes();
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(in crate::win) struct Filter {
    hwnd: u64,
    low: u32,
    high: u32,
    /// The kinds that PeekMessage was limited to with PM_QS_*, as QS_* bits.
    kinds: u32,
    out: u64,
    remove: bool,
    blocking: bool,
}

/// The kinds of message that the options of PeekMessage let through.
fn kinds(options: u32) -> u32 {
    match options >> 16 {
        0 => u32::MAX,
        kinds => kinds,
    }
}

/// Whether PeekMessage only wants to serve the messages that other threads
/// sent. No thread sends one to another here, so there is never any.
pub(crate) fn only_sent(options: u32) -> bool {
    const QS_SENDMESSAGE: u32 = 0x40;
    kinds(options) == QS_SENDMESSAGE
}

impl Filter {
    fn selection(&self) -> (u64, u32, u32, u32) {
        (self.hwnd, self.low, self.high, self.kinds)
    }

    fn admits(&self, msg: &Message) -> bool {
        msg.mask() & self.kinds != 0 && self.matches(msg.hwnd, msg.id)
    }

    fn matches(&self, hwnd: u64, id: u32) -> bool {
        id == WM_QUIT
            || (self.hwnd == 0 || self.hwnd == hwnd || self.hwnd == u64::MAX && hwnd == 0)
                && (self.low == 0 && self.high == 0 || (self.low..=self.high).contains(&id))
    }
}

pub(super) struct Timer {
    due: Instant,
    interval: Duration,
    proc: u64,
}

impl Message {
    fn mask(&self) -> u32 {
        match self.id {
            WM_TIMER => 0x10,
            WM_PAINT => 0x20,
            0x100..=0x109 if matches!(self.source, Source::Key(_)) => 1,
            WM_MOUSEMOVE if matches!(self.source, Source::Mouse { .. }) => 2,
            0x201..=0x20e if matches!(self.source, Source::Mouse { .. }) => 4,
            raw::WM_INPUT if matches!(self.source, Source::Raw(_)) => raw::QS_RAWINPUT,
            _ => 0x108,
        }
    }
}

impl Windows {
    pub(crate) fn key_state(&mut self, tid: u32, vk: u32, asynchronous: bool) -> u64 {
        if asynchronous {
            self.keys.poll(vk)
        } else {
            self.keys.get(tid, vk)
        }
    }

    fn queue_bits(&self, tid: u32, mask: u32) -> (u32, Option<Instant>) {
        let mut bits = 0;
        for message in self.messages.iter().filter(|m| m.tid == tid) {
            bits |= message.mask();
            if bits & mask == mask {
                break;
            }
        }
        if mask & 0x20 != 0
            && self.items.values().any(|item| {
                item.tid == tid
                    && item.dirty
                    && item.style & WS_VISIBLE != 0
                    && item.parent != HWND_MESSAGE
            })
        {
            bits |= 0x20;
        }
        let mut next = None;
        if mask & 0x10 != 0 && !self.timers.is_empty() {
            let now = Instant::now();
            for (&(owner, _, _), timer) in &self.timers {
                if owner != tid {
                    continue;
                }
                if timer.due <= now {
                    bits |= 0x10;
                } else {
                    next = Some(next.map_or(timer.due, |v: Instant| v.min(timer.due)));
                }
            }
        }
        (bits & mask, next)
    }

    /// Whether there is no message for the thread, and when its next timer is due.
    pub(super) fn idle(&self, tid: u32) -> (bool, Option<Instant>) {
        // One message is enough, however many there are.
        if self.messages.iter().any(|m| m.tid == tid) {
            return (false, None);
        }
        let (bits, due) = self.queue_bits(tid, 0x30);
        (bits == 0, due)
    }

    pub(in crate::win) fn input(
        &self,
        tid: u32,
        mask: u32,
        available: bool,
    ) -> (bool, Option<Instant>) {
        let (bits, deadline) = self.queue_bits(tid, mask);
        let observed = if available {
            0
        } else {
            self.seen.get(&tid).copied().unwrap_or(0)
        };
        (bits & !observed != 0, deadline)
    }

    fn status(&mut self, tid: u32, mask: u32) -> u64 {
        let (bits, _) = self.queue_bits(tid, mask);
        let seen = self.seen.entry(tid).or_default();
        let fresh = bits & !*seen;
        *seen = (*seen & !mask) | bits;
        ((bits << 16) | fresh) as u64
    }
}

impl Windows {
    fn post_leave(&mut self, tid: u32, hwnd: u64, time: u32) -> bool {
        self.enqueue(Message {
            hwnd,
            tid,
            id: WM_MOUSELEAVE,
            time,
            point: self.point,
            ..Message::default()
        })
    }

    fn track_mouse_event(&mut self, img: &mut Image, ptr: u64, clock: &Instant) -> Result<u64> {
        const LEAVE: u32 = 2;
        const HOVER: u32 = 1;
        const NONCLIENT: u32 = 0x10;
        const QUERY: u32 = 0x40000000;
        const CANCEL: u32 = 0x80000000;
        if ptr == 0 {
            return bad(img, 87);
        }
        if img.offset(ptr, 24).is_err() {
            return bad(img, 998);
        }
        if read32(img, ptr)? != 24 {
            return bad(img, 87);
        }
        let flags = read32(img, ptr + 4)?;
        if flags == QUERY {
            if img.writable(ptr, 24).is_err() {
                return bad(img, 998);
            }
            let hwnd = self.mouse_leave.get(&img.tid).copied().unwrap_or(0);
            write32(img, ptr + 4, if hwnd != 0 { LEAVE } else { 0 })?;
            img.put64(ptr + 8, hwnd)?;
            write32(img, ptr + 16, 0)?;
            return Ok(1);
        }
        if flags & !(LEAVE | HOVER | NONCLIENT | CANCEL) != 0 || flags & (LEAVE | HOVER) == 0 {
            return bad(img, 87);
        }
        if flags & (HOVER | NONCLIENT) != 0 {
            return bad(img, 50);
        }
        let hwnd = img.read64(ptr + 8)?;
        let Some(item) = self
            .items
            .get(&hwnd)
            .filter(|w| !w.destroying && w.parent != HWND_MESSAGE)
        else {
            return bad(img, 1400);
        };
        if item.tid != img.tid {
            return bad(img, 5);
        }
        if flags & CANCEL != 0 {
            if self.mouse_leave.get(&img.tid) == Some(&hwnd) {
                self.mouse_leave.remove(&img.tid);
            }
        } else if self.window_at_cursor() == hwnd {
            self.mouse_leave.insert(img.tid, hwnd);
        } else {
            if !self.post_leave(img.tid, hwnd, clock.elapsed().as_millis() as u32) {
                return bad(img, 1816);
            }
            self.mouse_leave.remove(&img.tid);
        }
        Ok(1)
    }

    fn enqueue(&mut self, msg: Message) -> bool {
        self.stirred.stir();
        if msg.id == WM_MOUSEMOVE
            && matches!(msg.source, Source::Mouse { merge: true })
            && let Some((index, last)) = self
                .messages
                .iter()
                .enumerate()
                .rev()
                .take_while(|(_, m)| !m.source.posted())
                .find(|(_, m)| m.tid == msg.tid && !matches!(m.source, Source::Raw(_)))
            && last.hwnd == msg.hwnd
            && last.id == msg.id
            && last.source == msg.source
        {
            // The latest legacy move follows all intervening raw packets.
            self.messages.remove(index);
        }
        if self.messages.len() >= MAX_MESSAGES {
            return false;
        }
        if let Some(seen) = self.seen.get_mut(&msg.tid) {
            *seen &= !msg.mask();
        }
        self.missed
            .retain(|&(tid, filter)| tid != msg.tid || !filter.admits(&msg));
        // Posted messages (including WM_CHAR) take precedence over queued input.
        if msg.source.posted()
            && self
                .messages
                .back()
                .is_some_and(|last| !last.source.posted())
        {
            let i = self.messages.partition_point(|m| m.source.posted());
            self.messages.insert(i, msg);
        } else {
            self.messages.push_back(msg);
        }
        true
    }

    fn due(&self, tid: u32, filter: Filter) -> Option<Instant> {
        self.timers
            .iter()
            .filter_map(|(&(owner, hwnd, _), timer)| {
                (tid == owner && filter.matches(hwnd, WM_TIMER)).then_some(timer.due)
            })
            .min()
    }

    fn message(&mut self, tid: u32, filter: Filter, tick: u32) -> Option<Message> {
        // A filtered peek can otherwise walk a backlog of unrelated input
        // every time. Only enqueue can add a match. Paint and timers below
        // become ready independently and are always checked.
        if !self.messages.is_empty()
            && !self
                .missed
                .iter()
                .rev()
                .any(|&(owner, prior)| owner == tid && prior.selection() == filter.selection())
        {
            if let Some(i) = self
                .messages
                .iter()
                .position(|msg| msg.tid == tid && filter.admits(msg))
            {
                return if filter.remove {
                    self.messages.remove(i)
                } else {
                    Some(self.messages[i])
                };
            }
            if self.missed.len() == REMEMBERED_FILTERS {
                self.missed.pop_front();
            }
            self.missed.push_back((tid, filter));
        }
        if let Some((&hwnd, _)) = self.items.iter().find(|(hwnd, item)| {
            filter.kinds & 0x20 != 0
                && item.tid == tid
                && item.dirty
                && item.style & WS_VISIBLE != 0
                && item.parent != HWND_MESSAGE
                && filter.matches(**hwnd, WM_PAINT)
        }) {
            return Some(Message {
                hwnd,
                tid,
                id: WM_PAINT,
                wp: 0,
                lp: 0,
                time: tick,
                point: self.point,
                ..Message::default()
            });
        }
        if filter.kinds & 0x10 != 0 && !self.timers.is_empty() {
            let now = Instant::now();
            for (&(owner, hwnd, id), timer) in self.timers.iter_mut() {
                if tid == owner && timer.due <= now && filter.matches(hwnd, WM_TIMER) {
                    if filter.remove {
                        timer.due = now + timer.interval;
                    }
                    return Some(Message {
                        hwnd,
                        tid,
                        id: WM_TIMER,
                        wp: id,
                        lp: timer.proc,
                        time: tick,
                        point: self.point,
                        ..Message::default()
                    });
                }
            }
        }
        None
    }

    fn default_proc(
        &mut self,
        img: &mut Image,
        wide: bool,
        hwnd: u64,
        id: u32,
        wp: u64,
        lp: u64,
    ) -> Result<u64> {
        let Some(item) = self.items.get_mut(&hwnd) else {
            return Ok(0);
        };
        match id {
            0x81 | 0x84 | 0x86 => Ok(1),
            0x10 => {
                self.destroy(img, hwnd)?;
                Ok(0)
            }
            WM_PAINT => {
                item.dirty = false;
                Ok(0)
            }
            0x0c => {
                item.title = if lp == 0 {
                    String::new()
                } else {
                    string(img, lp, wide)?
                };
                Ok(1)
            }
            0x0d => output(img, lp, wp as u32, &item.title, wide),
            0x0e => Ok(paths::units(&item.title, wide) as u64),
            0x7f => {
                let class = &self.classes[&item.atom];
                Ok(if wp == 1 { class.icon } else { class.small })
            }
            0x80 => {
                let class = self.classes.get_mut(&item.atom).unwrap();
                Ok(std::mem::replace(
                    if wp == 1 {
                        &mut class.icon
                    } else {
                        &mut class.small
                    },
                    lp,
                ))
            }
            0x112 if wp & 0xfff0 == 0xf060 => {
                self.destroy(img, hwnd)?;
                Ok(0)
            }
            _ => Ok(0),
        }
    }
}

impl System {
    pub(in crate::win) fn message_ready(
        &mut self,
        img: &mut Image,
        tid: u32,
        filter: Filter,
    ) -> Result<Option<u64>> {
        if self.windows.messages.is_empty()
            && self.windows.timers.is_empty()
            && self.windows.items.is_empty()
        {
            return Ok(None);
        }
        let tick = self.clock.elapsed().as_millis() as u32;
        let Some(mut msg) = self.windows.message(tid, filter, tick) else {
            return Ok(None);
        };
        if filter.out != 0 {
            if let Source::Interface { slot, wide } = msg.source {
                msg.lp = self.interface_payload(img, slot, wide)?;
            }
            msg.write(img, filter.out)?;
            let seen = self.windows.seen.entry(tid).or_default();
            if filter.remove {
                *seen &= !msg.mask();
                if let Source::Key(vk) = msg.source {
                    self.windows.keys.receive(tid, vk, msg.id & 1 == 0);
                }
            } else {
                *seen |= msg.mask();
            }
            if matches!(msg.source, Source::Raw(_)) {
                self.windows.raw_current.insert(tid, msg);
            }
            self.windows.last_message.insert(tid, msg);
        }
        Ok(Some(
            (!filter.blocking || msg.id != WM_QUIT || filter.out == 0) as u64,
        ))
    }

    fn register_device_notification(
        &mut self,
        img: &mut Image,
        hwnd: u64,
        filter: u64,
        flags: u32,
        wide: bool,
    ) -> Result<u64> {
        if !self.windows.is_window(hwnd) || filter == 0 || flags & !4 != 0 {
            return bad(img, 87);
        }
        let header = img.read64(filter)?;
        let size = header as u32 as usize;
        let interface = header >> 32 == 5;
        if !(12..=4096).contains(&size)
            || interface && size < 28
            || self.windows.notifications.len() >= 256
        {
            return bad(img, 87);
        }
        let p = img.offset(filter, size)?;
        let hid = interface && (flags & 4 != 0 || img.mem[p + 12..p + 28] == xinput::hid::GUID);
        self.windows.next_notify += 1;
        let handle = 0x00ef_0000 + self.windows.next_notify;
        self.windows
            .notifications
            .insert(handle, (hwnd, hid.then_some(wide)));
        Ok(handle)
    }

    #[cold]
    fn interface_slot(&mut self, index: usize) -> usize {
        // Disconnect still exposes the old device. The slot may reconnect before PeekMessage.
        let name = self.hid_name(index);
        let win = &mut self.windows;
        let interfaces = &mut win.hid_interfaces;
        for (i, entry) in interfaces.iter_mut().enumerate() {
            if entry.name == name {
                return i;
            }
            entry.pending = false;
        }
        for m in win.messages.iter().chain(win.last_message.values()) {
            if let Source::Interface { slot, .. } = m.source {
                interfaces[slot].pending = true;
            }
        }
        // Generated HID paths are ASCII, so equal lengths fit both cached A and W buffers.
        if let Some(slot) = interfaces
            .iter()
            .position(|e| !e.pending && e.name.len() == name.len())
        {
            interfaces[slot].name = name;
            return slot;
        }
        interfaces.push(HidInterface {
            name,
            addresses: [0; 2],
            pending: false,
        });
        interfaces.len() - 1
    }

    #[cold]
    fn interface_payload(&mut self, img: &mut Image, slot: usize, wide: bool) -> Result<u64> {
        let entry = &self.windows.hid_interfaces[slot];
        let n = paths::units(&entry.name, wide);
        let size = (28 + ((n + 1) << usize::from(wide))).next_multiple_of(4);
        let mut ptr = entry.addresses[wide as usize];
        if ptr == 0 {
            ptr = self.alloc(img, size as u64)?;
            self.allocations.remove(&ptr);
            self.windows.hid_interfaces[slot].addresses[wide as usize] = ptr;
        }
        img.put64(ptr, (5 << 32) | size as u64)?;
        let start = img.writable(ptr + 12, 16)?;
        img.mem[start..start + 16].copy_from_slice(&xinput::hid::GUID);
        paths::write(
            img,
            ptr + 28,
            &self.windows.hid_interfaces[slot].name,
            wide,
            n,
        )?;
        Ok(ptr)
    }

    #[cold]
    pub(in crate::win) fn pad_changed(&mut self, index: usize, connected: bool) {
        if self.windows.items.is_empty() {
            return;
        }
        let slot = self
            .windows
            .notifications
            .values()
            .any(|(_, width)| width.is_some())
            .then(|| self.interface_slot(index));
        let win = &mut self.windows;
        let time = self.clock.elapsed().as_millis() as u32;
        let mut events = Vec::new();
        for &(hwnd, width) in win.notifications.values() {
            if let (Some(slot), Some(wide)) = (slot, width) {
                events.push((
                    hwnd,
                    if connected { 0x8000 } else { 0x8004 },
                    Source::Interface { slot, wide },
                ));
            }
        }
        for (&hwnd, item) in &win.items {
            if item.parent == 0 && item.style & 0x40000000 == 0 {
                events.push((hwnd, 7, Source::Posted));
            }
        }
        for (hwnd, wp, source) in events {
            if let Some(item) = win.items.get(&hwnd).filter(|item| !item.destroying) {
                self.sync.wake |= win.enqueue(Message {
                    hwnd,
                    tid: item.tid,
                    id: 0x219,
                    wp,
                    source,
                    time,
                    point: win.point,
                    ..Message::default()
                });
            }
        }
    }

    pub(super) fn messages(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<Option<u64>> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let wide = op.ends_with('W');
        let tick = || self.clock.elapsed().as_millis() as u32;
        let win = &mut self.windows;
        let result = match op {
            "RegisterDeviceNotificationA" | "RegisterDeviceNotificationW" => {
                self.register_device_notification(img, a, b, c as u32, wide)?
            }
            "GetRawInputData" => {
                let header = stack(img, cpu, 5)? as u32;
                win.raw_data(img, a, b as u32, c, d, header)?
            }
            "GetRawInputBuffer" => win.raw_buffer(img, a, b, c as u32)?,
            "GetRegisteredRawInputDevices" => win.registered_raw_devices(img, a, b, c as u32)?,
            "TrackMouseEvent" => win.track_mouse_event(img, a, &self.clock)?,
            "DefWindowProcA" | "DefWindowProcW" => {
                win.default_proc(img, wide, a, b as u32, c, d)?
            }
            "CallWindowProcW" | "CallWindowProcA" => {
                if !proc_valid(img, a) {
                    return bad(img, 87).map(Some);
                }
                win.pending = Some(Callback::Dispatch {
                    call: Call {
                        proc: a,
                        args: [b, c as u32 as u64, d, stack(img, cpu, 5)?],
                    },
                    out: None,
                });
                0
            }
            "SendMessageA" | "SendMessageW" | "SendMessageTimeoutA" | "SendMessageTimeoutW" => {
                let Some(call) = win.call_for([a, b as u32 as u64, c, d]) else {
                    return bad(img, 1400).map(Some);
                };
                if win.items[&a].tid != img.tid {
                    return bad(img, 50).map(Some);
                }
                let out = if op.contains("Timeout") {
                    Some(stack(img, cpu, 7)?)
                } else {
                    None
                };
                win.pending = Some(Callback::Dispatch { call, out });
                0
            }
            "PostMessageA" | "PostMessageW" | "PostQuitMessage" | "PostThreadMessageA"
            | "PostThreadMessageW" => {
                let (tid, hwnd, id, wp, lp) = if op == "PostQuitMessage" {
                    (img.tid, 0, WM_QUIT, a as u32 as u64, 0)
                } else if op.starts_with("PostThread") {
                    (a as u32, 0, b as u32, c, d)
                } else {
                    let owner = if a == 0 {
                        img.tid
                    } else if let Some(item) = win.items.get(&a) {
                        item.tid
                    } else {
                        return bad(img, 1400).map(Some);
                    };
                    (owner, a, b as u32, c, d)
                };
                if tid == 0 || tid > 65535 {
                    return bad(img, 1444).map(Some);
                }
                if !win.enqueue(Message {
                    tid,
                    hwnd,
                    id,
                    wp,
                    lp,
                    time: tick(),
                    point: win.point,
                    ..Message::default()
                }) {
                    return bad(img, 1816).map(Some);
                }
                self.sync.wake |= tid != img.tid;
                1
            }
            "GetMessageA" | "GetMessageW" | "PeekMessageW" | "PeekMessageA" | "WaitMessage" => {
                let wait = op == "WaitMessage";
                let blocking = !op.starts_with("Peek");
                if !wait && b != 0 && b != u64::MAX && !win.is_window(b) {
                    set_error(img, 1400)?;
                    return Ok(Some(if blocking { u32::MAX as u64 } else { 0 }));
                }
                if !wait {
                    img.writable(a, 48)?;
                }
                let filter = if wait {
                    Filter {
                        hwnd: 0,
                        low: 0,
                        high: 0,
                        kinds: u32::MAX,
                        out: 0,
                        remove: false,
                        blocking: true,
                    }
                } else {
                    let options = if blocking {
                        1
                    } else {
                        stack(img, cpu, 5)? as u32
                    };
                    Filter {
                        hwnd: b,
                        low: c as u32,
                        high: d as u32,
                        kinds: kinds(options),
                        out: a,
                        remove: options & 1 != 0,
                        blocking,
                    }
                };
                if let Some(value) = self.message_ready(img, img.tid, filter)? {
                    if !wait && let Some(&(_, proc)) = self.windows.get_message_hooks.get(&img.teb)
                    {
                        // WH_GETMESSAGE may edit MSG, but its result never replaces the API return.
                        self.windows.pending = Some(Callback::Locales(vec![Call {
                            proc,
                            args: [0, filter.remove as u64, a, 0],
                        }]));
                    }
                    return Ok(Some(value));
                }
                if blocking {
                    self.sync
                        .park_messages(filter, self.windows.due(img.tid, filter));
                }
                0
            }
            "GetMessageTime" => win.last_message.get(&img.tid).map_or(0, |m| m.time as u64),
            "GetMessagePos" => win
                .last_message
                .get(&img.tid)
                .map_or(0, |m| pair(m.point[0], m.point[1])),
            "GetMessageExtraInfo" => win.last_message.get(&img.tid).map_or(0, |m| m.extra),
            "GetKeyState" | "GetAsyncKeyState" => {
                win.key_state(img.tid, a as u32, op == "GetAsyncKeyState")
            }
            "GetKeyboardState" => win.keys.read(img, a)?,
            "SetKeyboardState" => win.keys.set(img, a)?,
            "SendInput" => self.send_input(img, a as u32, b, c as u32)?,
            "mouse_event" => {
                let input = MouseInput {
                    flags: a as u32,
                    delta: [b as i32, c as i32],
                    data: d as u32,
                    time: tick(),
                    extra: stack(img, cpu, 5)?,
                };
                match win.inject_mouse(img.tid, input) {
                    Ok(wake) => self.sync.wake |= wake,
                    Err(code) => set_error(img, code)?,
                }
                0
            }
            "keybd_event" => {
                self.keybd_event(img, a as u8, b as u8, c as u32, d)?;
                0
            }
            "GetQueueStatus" => win.status(img.tid, a as u32 & 0xffff),
            "GetInputState" => win.input(img.tid, 5, true).0 as u64,
            "TranslateMessage" => win.translate(Message::read(img, a)?, tick()),
            "DispatchMessageW" | "DispatchMessageA" => {
                let m = Message::read(img, a)?;
                let call = if m.id == WM_TIMER && m.lp != 0 {
                    if !proc_valid(img, m.lp) {
                        return bad(img, 87).map(Some);
                    }
                    Some(Call {
                        proc: m.lp,
                        args: [m.hwnd, WM_TIMER as u64, m.wp, m.time as u64],
                    })
                } else {
                    win.call_for([m.hwnd, m.id as u64, m.wp, m.lp])
                };
                if let Some(call) = call {
                    win.pending = Some(Callback::Dispatch { call, out: None });
                }
                0
            }
            "SetTimer" => {
                if a != 0 && !win.is_window(a) {
                    return bad(img, 1400).map(Some);
                }
                if d != 0 && !proc_valid(img, d) {
                    return bad(img, 87).map(Some);
                }
                let id = if a == 0 && !win.timers.contains_key(&(img.tid, a, b)) {
                    win.timer_id += 1;
                    win.timer_id
                } else {
                    b
                };
                let key = (img.tid, a, id);
                if win.timers.len() >= 256 && !win.timers.contains_key(&key) {
                    return bad(img, 8).map(Some);
                }
                let interval = Duration::from_millis((c as u32).clamp(10, i32::MAX as u32) as u64);
                if let Some(seen) = win.seen.get_mut(&img.tid) {
                    *seen &= !0x10;
                }
                win.stirred.stir();
                win.timers.insert(
                    key,
                    Timer {
                        due: Instant::now() + interval,
                        interval,
                        proc: d,
                    },
                );
                id.max(1)
            }
            "KillTimer" => win.timers.remove(&(img.tid, a, b)).is_some() as u64,
            _ => return Ok(None),
        };
        Ok(Some(result))
    }
}

#[test]
fn alternating_peeks_forget_every_filter_that_can_see_an_arrival() {
    let mut w = Windows::default();
    let filter = |id| Filter {
        hwnd: 0,
        low: id,
        high: id + 1,
        kinds: u32::MAX,
        remove: false,
        out: 0,
        blocking: false,
    };
    let post = |id| Message {
        tid: 1,
        id,
        ..Message::default()
    };
    assert!(w.enqueue(post(WM_MOUSEMOVE)));
    for id in 0x100..=0x100 + REMEMBERED_FILTERS as u32 {
        assert!(w.message(1, filter(id), 0).is_none());
    }
    assert_eq!(w.missed.len(), REMEMBERED_FILTERS);
    assert!(w.enqueue(post(0x102)));
    assert_eq!(w.message(1, filter(0x101), 0).unwrap().id, 0x102);
    assert_eq!(w.message(1, filter(0x102), 0).unwrap().id, 0x102);
    assert!(w.message(1, filter(0x104), 0).is_none());
    assert!(w.enqueue(post(WM_QUIT)));
    assert_eq!(w.message(1, filter(0x104), 0).unwrap().id, WM_QUIT);
}

#[test]
fn a_filtered_miss_only_skips_unchanged_queued_input() {
    let mut w = Windows::default();
    let filter = Filter {
        hwnd: 7,
        low: 0x100,
        high: 0x109,
        kinds: u32::MAX,
        remove: true,
        out: 0,
        blocking: false,
    };
    let post = |tid, hwnd, id| Message {
        tid,
        hwnd,
        id,
        ..Message::default()
    };
    assert!(w.enqueue(post(1, 7, WM_MOUSEMOVE)));
    assert!(w.message(1, filter, 0).is_none());
    let peek = Filter {
        remove: false,
        out: 10,
        blocking: true,
        ..filter
    };
    assert!(w.message(1, peek, 0).is_none());
    assert_eq!(w.missed.front().unwrap().1.out, filter.out);
    assert!(w.enqueue(post(2, 7, 0x100)));
    assert!(w.enqueue(post(1, 8, 0x100)));
    assert!(w.message(1, filter, 0).is_none());
    assert!(w.enqueue(post(1, 7, 0x101)));
    assert_eq!(w.message(1, filter, 0).unwrap().id, 0x101);
    assert!(w.message(1, filter, 0).is_none());
    assert_eq!(w.message(2, filter, 0).unwrap().id, 0x100);
    assert!(w.message(1, filter, 0).is_none());
    assert!(w.enqueue(post(1, 0, WM_QUIT)));
    assert_eq!(w.message(1, filter, 0).unwrap().id, WM_QUIT);
    assert_eq!(
        w.message(1, Filter { hwnd: 8, ..filter }, 0).unwrap().id,
        0x100
    );

    let timer = Filter {
        low: WM_TIMER,
        high: WM_TIMER,
        ..filter
    };
    assert!(w.message(1, timer, 0).is_none());
    w.timers.insert(
        (1, 7, 9),
        Timer {
            due: Instant::now(),
            interval: Duration::from_secs(60),
            proc: 0,
        },
    );
    assert_eq!(w.message(1, timer, 0).unwrap().wp, 9);
    assert_eq!(w.messages.len(), 1);
}
