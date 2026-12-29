use super::*;
use std::collections::VecDeque;
use std::time::Duration;

mod adapter;
mod desktop;
pub(super) use desktop::task_dialog;
mod display;
pub(super) use display::metric;
mod gdi;
mod icons;
mod ime;
mod keyboard;
pub(super) mod layouts;
mod messages;
mod quiet;
pub(crate) use messages::only_sent;
pub(crate) use quiet::Quiet;
mod station;
mod topology;
pub(super) use messages::Filter;
use messages::{Message, Timer};

const WM_ACTIVATE: u64 = 6;
const WM_ACTIVATEAPP: u64 = 0x1c;
const WM_NCACTIVATE: u64 = 0x86;
const WS_CHILD: u32 = 0x40000000;
const WS_EX_NOACTIVATE: u32 = 0x08000000;
const WS_VISIBLE: u32 = 0x10000000;
const WS_DISABLED: u32 = 0x08000000;
const WS_MINIMIZE: u32 = 0x20000000;
const WS_MAXIMIZE: u32 = 0x01000000;
const HWND_MESSAGE: u64 = (-3i64) as u64;
const MAX_WINDOWS: usize = 512;
const MAX_CLASSES: usize = 256;

#[derive(Clone, Copy)]
pub(crate) struct Call {
    pub proc: u64,
    pub args: [u64; 4],
}

pub(crate) enum Callback {
    Create { hwnd: u64, info: u64 },
    Destroy(u64),
    Dispatch { call: Call, out: Option<u64> },
    Reference(Call),
    Notify(Vec<[u64; 4]>),
    Enumerate(Vec<Call>),
    Locales(Vec<Call>),
}

#[derive(Default)]
pub(crate) struct Windows {
    pub(super) child_ids: Option<(u32, u32)>,
    pub(super) clipboard: global::clipboard::Clipboard,
    keyboard_access: display::KeyboardAccess,
    layouts: layouts::Layouts,
    keys: messages::Keys,
    ime: ime::Contexts,
    classes: BTreeMap<u16, Class>,
    items: BTreeMap<u64, Window>,
    stirred: quiet::Stirred,
    z_order: Vec<u64>,
    next_window: u32,
    pub(crate) pending: Option<Callback>,
    attached: BTreeSet<(u32, u32)>,
    get_message_hooks: BTreeMap<u64, (u64, u64)>,
    hook_serial: u32,
    active: u64,
    focus: u64,
    capture: u64,
    icons: icons::Icons,
    pub(crate) cursor: std::sync::Arc<std::sync::atomic::AtomicU64>,
    cursor_count: i32,
    point: [i32; 2],
    clip: Option<[i32; 4]>,
    mouse_leave: BTreeMap<u32, u64>,
    mouse_target: Option<u64>,
    pub(super) registered: global::clipboard::UserAtoms,
    messages: VecDeque<Message>,
    missed: VecDeque<(u32, messages::Filter)>,
    seen: BTreeMap<u32, u32>,
    timers: BTreeMap<(u32, u64, u64), Timer>,
    timer_id: u64,
    last_message: BTreeMap<u32, Message>,
    dpi: Option<u64>,
    thread_dpi: BTreeMap<u64, u64>,
    adapters: adapter::Adapters,
    gdi: gdi::Gdi,
    next_notify: u64,
    notifications: BTreeMap<u64, (u64, Option<bool>)>,
    hid_interfaces: Vec<messages::HidInterface>,
    raw_devices: BTreeMap<u32, (u32, u64)>,
    raw_current: BTreeMap<u32, Message>,
    raw_serial: u64,
}

struct Class {
    name: String,
    instance: u64,
    proc: u64,
    wide: bool,
    style: u32,
    cursor: u64,
    icon: u64,
    small: u64,
    brush: u64,
    extra: Vec<u8>,
    window_bytes: usize,
}

struct Window {
    imc: u64,
    tid: u32,
    atom: u16,
    proc: u64,
    instance: u64,
    title: String,
    style: u32,
    ex: u32,
    rect: [i32; 4],
    parent: u64,
    last_popup: u64,
    menu: u64,
    system_menu: Option<Vec<(u32, u32, String)>>,
    userdata: u64,
    extra: Vec<u8>,
    props: BTreeMap<String, u64>,
    touch: Option<u8>,
    checked: u32,
    theme: u32,
    flashing: bool,
    layered: Option<(u32, u8, u32)>,
    dirty: bool,
    destroying: bool,
}

impl Window {
    fn can_autoactivate(&self) -> bool {
        self.parent != HWND_MESSAGE && self.style & WS_CHILD == 0 && self.ex & WS_EX_NOACTIVATE == 0
    }
}

fn bad(img: &mut Image, code: u32) -> Result<u64> {
    set_error(img, code)?;
    Ok(0)
}

fn read32(img: &Image, ptr: u64) -> Result<u32> {
    let i = img.offset(ptr, 4)?;
    Ok(u32::from_le_bytes(img.mem[i..i + 4].try_into().unwrap()))
}

fn write32(img: &mut Image, ptr: u64, n: u32) -> Result<()> {
    let i = img.writable(ptr, 4)?;
    img.mem[i..i + 4].copy_from_slice(&n.to_le_bytes());
    Ok(())
}

fn pair(x: i32, y: i32) -> u64 {
    u64::from(x as u16) | (u64::from(y as u16) << 16)
}

fn desktop() -> [i32; 4] {
    [0, 0, DESKTOP_MODE.width as i32, DESKTOP_MODE.height as i32]
}

fn dims(rect: [i32; 4]) -> [i32; 2] {
    [
        rect[2].saturating_sub(rect[0]),
        rect[3].saturating_sub(rect[1]),
    ]
}

fn area(x: i32, y: i32, w: i32, h: i32) -> [i32; 4] {
    [x, y, x.saturating_add(w.max(0)), y.saturating_add(h.max(0))]
}

fn key(img: &Image, ptr: u64, wide: bool) -> Result<String> {
    if ptr <= 65535 {
        Ok(format!("#{ptr}"))
    } else {
        string(img, ptr, wide)
    }
}

fn output(img: &mut Image, ptr: u64, cap: u32, s: &str, wide: bool) -> Result<u64> {
    if cap == 0 || ptr == 0 {
        return Ok(0);
    }
    let n = paths::units(s, wide).min(cap as usize - 1);
    paths::write(img, ptr, s, wide, n)?;
    Ok(n as u64)
}

fn stack(img: &Image, cpu: &Cpu, index: u64) -> Result<u64> {
    img.read64(
        cpu.gpr[4]
            .checked_add(index * 8)
            .ok_or("window argument overflow")?,
    )
}

pub(super) fn temp(sp: u64) -> Result<u64> {
    sp.checked_sub(128)
        .map(|x| x & !15)
        .ok_or_else(|| "window callback stack".into())
}

pub(super) fn proc_valid(img: &Image, ptr: u64) -> bool {
    img.imports.contains_key(&ptr)
        || (SYMBOLS..SYMBOLS + 65536).contains(&ptr) && ptr.is_multiple_of(16)
        || img.callable(ptr).is_ok()
}

impl Windows {
    pub(crate) fn peek_idle(&self, tid: u32, hwnd: u64) -> bool {
        self.messages.is_empty()
            && self.timers.is_empty()
            && (matches!(hwnd, 0 | u64::MAX) || self.is_window(hwnd))
            && !self.items.values().any(|item| {
                item.tid == tid
                    && item.dirty
                    && item.style & WS_VISIBLE != 0
                    && item.parent != HWND_MESSAGE
            })
    }

    /// Coordinates for position(), relative to the parent for child windows.
    pub(in crate::win) fn window_rect(&self, hwnd: u64) -> Option<[i32; 4]> {
        let item = self.items.get(&hwnd)?;
        (!item.destroying && item.parent != HWND_MESSAGE).then_some(item.rect)
    }

    pub(in crate::win) fn surface_rect(&self, hwnd: u64) -> Option<[i32; 4]> {
        if hwnd == DESKTOP_HWND {
            return Some(desktop());
        }
        let item = self.items.get(&hwnd)?;
        if item.parent == HWND_MESSAGE || item.destroying {
            return None;
        }
        self.screen_rect(item)
    }

    fn screen_rect<'a>(&'a self, mut item: &'a Window) -> Option<[i32; 4]> {
        let mut rect = item.rect;
        for _ in 0..self.items.len() {
            if item.style & WS_CHILD == 0 || matches!(item.parent, 0 | DESKTOP_HWND) {
                return Some(rect);
            }
            item = self.items.get(&item.parent)?;
            for (i, coord) in rect.iter_mut().enumerate() {
                *coord = coord.saturating_add(item.rect[i & 1]);
            }
        }
        None
    }

    pub(crate) fn surface(&self, hwnd: u64) -> Option<(u32, u32)> {
        let [w, h] = dims(self.surface_rect(hwnd)?);
        Some((w as u32, h as u32))
    }

    pub(crate) fn is_window(&self, hwnd: u64) -> bool {
        hwnd == DESKTOP_HWND || self.items.contains_key(&hwnd)
    }

    pub(crate) fn call_for(&self, args: [u64; 4]) -> Option<Call> {
        self.items.get(&args[0]).map(|item| Call {
            proc: item.proc,
            args,
        })
    }

    pub(crate) fn remove(&mut self, hwnd: u64) {
        self.stirred.stir();
        if self.items.remove(&hwnd).is_none() {
            return;
        }
        self.z_order.retain(|&h| h != hwnd);
        self.clipboard.remove_window(hwnd);
        self.mouse_leave.retain(|_, h| *h != hwnd);
        for ptr in [&mut self.focus, &mut self.active, &mut self.capture] {
            if *ptr == hwnd {
                *ptr = 0;
            }
        }
        self.messages.retain(|m| m.hwnd != hwnd);
        self.timers.retain(|&(_, h, _), _| h != hwnd);
        self.gdi.remove_window(hwnd);
        self.notifications.retain(|_, (h, _)| *h != hwnd);
        self.raw_devices.retain(|_, (_, h)| *h != hwnd);
        self.raw_current.retain(|_, m| m.hwnd != hwnd);
    }

    fn atom(&self, img: &Image, ptr: u64, wide: bool, instance: u64) -> Result<Option<u16>> {
        if ptr <= 65535 {
            return Ok(self
                .classes
                .contains_key(&(ptr as u16))
                .then_some(ptr as u16));
        }
        let name = string(img, ptr, wide)?;
        Ok(self.classes.iter().find_map(|(&id, class)| {
            (class.name.eq_ignore_ascii_case(&name)
                && (instance == 0
                    || class.instance == 0
                    || instance == class.instance
                    || class.style & 0x4000 != 0))
                .then_some(id)
        }))
    }

    fn register(&mut self, img: &mut Image, p: u64, wide: bool, extended: bool) -> Result<u64> {
        img.offset(p, if extended { 80 } else { 72 })?;
        if extended && read32(img, p)? != 80 {
            return bad(img, 87);
        }
        let proc = img.read64(p + 8)?;
        let bytes = read32(img, p + 16)? as usize;
        let window_bytes = read32(img, p + 20)? as usize;
        let instance = img.read64(p + 24)?;
        let ptr = img.read64(p + 64)?;
        if ptr <= 65535 || bytes > 4096 || window_bytes > 4096 || !proc_valid(img, proc) {
            return bad(img, 87);
        }
        let name = string(img, ptr, wide)?;
        if name.is_empty() || name.encode_utf16().count() > 255 {
            return bad(img, 87);
        }
        if self
            .classes
            .values()
            .any(|c| c.name.eq_ignore_ascii_case(&name) && c.instance == instance)
        {
            return bad(img, 1410);
        }
        let Some(atom) =
            (0xc000..0xc000 + MAX_CLASSES as u16).find(|n| !self.classes.contains_key(n))
        else {
            return bad(img, 8);
        };
        self.classes.insert(
            atom,
            Class {
                name,
                instance,
                proc,
                wide,
                style: read32(img, p + if extended { 4 } else { 0 })?,
                icon: img.read64(p + 32)?,
                cursor: img.read64(p + 40)?,
                brush: img.read64(p + 48)?,
                small: if extended { img.read64(p + 72)? } else { 0 },
                extra: vec![0; bytes],
                window_bytes,
            },
        );
        Ok(atom as u64)
    }

    fn create(&mut self, img: &mut Image, cpu: &Cpu, wide: bool) -> Result<u64> {
        let [ex, ptr, title, style] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let [x, y, w, h, parent, menu, instance, param] = [
            stack(img, cpu, 5)?,
            stack(img, cpu, 6)?,
            stack(img, cpu, 7)?,
            stack(img, cpu, 8)?,
            stack(img, cpu, 9)?,
            stack(img, cpu, 10)?,
            stack(img, cpu, 11)?,
            stack(img, cpu, 12)?,
        ];
        let Some(atom) = self.atom(img, ptr, wide, instance)? else {
            return bad(img, 1407);
        };
        if self.items.len() >= MAX_WINDOWS {
            return bad(img, 8);
        }
        if parent != 0 && parent != HWND_MESSAGE && !self.is_window(parent) {
            return bad(img, 1400);
        }
        let class = &self.classes[&atom];
        let mut bounds = [x as i32, y as i32, w as i32, h as i32];
        for (p, v) in bounds.iter_mut().zip(desktop()) {
            if *p == i32::MIN {
                *p = v;
            }
        }
        let [x, y, w, h] = bounds;
        let rect = area(x, y, w, h);
        let info = temp(cpu.gpr[4])?;
        let p = img.writable(info, 80)?;
        img.mem[p..p + 80].fill(0);
        for (k, v) in [param, instance, menu, parent].into_iter().enumerate() {
            img.put64(info + k as u64 * 8, v)?;
        }
        for (k, v) in [h, w, y, x, style as i32].into_iter().enumerate() {
            write32(img, info + 32 + k as u64 * 4, v as u32)?;
        }
        img.put64(info + 56, title)?;
        img.put64(info + 64, ptr)?;
        write32(img, info + 72, ex as u32)?;
        let text = if title == 0 {
            String::new()
        } else {
            string(img, title, wide)?
        };
        self.next_window = self
            .next_window
            .checked_add(1)
            .ok_or("window handle exhaustion")?;
        let hwnd = DESKTOP_HWND + 0x100 + self.next_window as u64;
        self.stirred.stir();
        self.items.insert(
            hwnd,
            Window {
                imc: self.ime.default_for(img),
                tid: img.tid,
                atom,
                proc: class.proc,
                instance,
                title: text,
                style: style as u32,
                ex: ex as u32,
                rect,
                parent,
                last_popup: hwnd,
                menu,
                userdata: 0,
                system_menu: None,
                extra: vec![0; class.window_bytes],
                props: BTreeMap::new(),
                touch: None,
                checked: 0,
                theme: 0,
                flashing: false,
                layered: None,
                dirty: true,
                destroying: false,
            },
        );
        self.z_order.push(hwnd);
        self.pending = Some(Callback::Create { hwnd, info });
        Ok(hwnd)
    }

    pub(crate) fn created(&mut self, hwnd: u64) -> Vec<[u64; 4]> {
        let Some(item) = self.items.get(&hwnd) else {
            return vec![];
        };
        let [w, h] = dims(item.rect);
        let mut out = vec![
            [hwnd, 5, 0, pair(w, h)],
            [hwnd, 3, 0, pair(item.rect[0], item.rect[1])],
        ];
        if item.style & WS_VISIBLE != 0 && item.parent != HWND_MESSAGE {
            out.push([hwnd, 0x18, 1, 0]);
            if item.can_autoactivate() {
                self.activate(hwnd, &mut out);
            }
        }
        out
    }

    fn destroy(&mut self, img: &mut Image, hwnd: u64) -> Result<u64> {
        let Some(item) = self.items.get_mut(&hwnd) else {
            return bad(img, 1400);
        };
        if item.tid != img.tid {
            return bad(img, 5);
        }
        if item.destroying {
            return Ok(0);
        }
        item.destroying = true;
        self.mouse_leave.retain(|_, h| *h != hwnd);
        self.pending = Some(Callback::Destroy(hwnd));
        Ok(1)
    }

    fn root_owner(&self, mut hwnd: u64) -> Option<u64> {
        // GWLP_HWNDPARENT can be changed by the guest, including into a cycle.
        for _ in 0..self.items.len() {
            let item = self.items.get(&hwnd)?;
            if item.destroying || item.style & WS_CHILD != 0 || item.parent == HWND_MESSAGE {
                return None;
            }
            if matches!(item.parent, 0 | DESKTOP_HWND) {
                return Some(hwnd);
            }
            hwnd = item.parent;
        }
        None
    }

    fn last_active_popup(&self, img: &mut Image, hwnd: u64) -> Result<u64> {
        if hwnd == DESKTOP_HWND {
            return Ok(hwnd);
        }
        let Some(item) = self.items.get(&hwnd) else {
            return bad(img, 1400);
        };
        let popup = item.last_popup;
        if popup != hwnd && self.root_owner(popup) == Some(hwnd) {
            return Ok(popup);
        }
        Ok(hwnd)
    }

    fn activate(&mut self, hwnd: u64, out: &mut Vec<[u64; 4]>) {
        if self.active != hwnd {
            self.restack(hwnd, 0);
            if let Some(root) = self.root_owner(hwnd) {
                self.items.get_mut(&root).unwrap().last_popup = hwnd;
            }
            let old = std::mem::replace(&mut self.active, hwnd);
            // The other window belongs to another application when it is not
            // one of ours: the whole application gains or loses activation.
            if old != 0 {
                out.push([old, WM_NCACTIVATE, 0, 0]);
                out.push([old, WM_ACTIVATE, 0, hwnd]);
                if hwnd == 0 {
                    out.push([old, WM_ACTIVATEAPP, 0, 0]);
                }
            }
            if hwnd != 0 {
                if old == 0 {
                    out.push([hwnd, WM_ACTIVATEAPP, 1, 0]);
                }
                out.push([hwnd, WM_NCACTIVATE, 1, 0]);
                out.push([hwnd, WM_ACTIVATE, 1, old]);
            }
        }
        self.change_focus(hwnd, out);
    }

    fn change_focus(&mut self, hwnd: u64, out: &mut Vec<[u64; 4]>) {
        if self.focus != hwnd {
            let old = std::mem::replace(&mut self.focus, hwnd);
            if old != 0 {
                out.push([old, 8, hwnd, 0]);
            }
            if hwnd != 0 {
                out.push([hwnd, 7, old, 0]);
            }
        }
    }

    fn notify(&mut self, out: Vec<[u64; 4]>) {
        if !out.is_empty() {
            self.pending = Some(Callback::Notify(out));
        }
    }

    fn show(&mut self, img: &mut Image, hwnd: u64, cmd: u32) -> Result<u64> {
        let Some(item) = self.items.get_mut(&hwnd) else {
            return bad(img, 1400);
        };
        let previous = item.style & WS_VISIBLE != 0;
        let show = cmd != 0;
        let mut out = vec![];
        if previous != show {
            out.push([hwnd, 0x18, show as u64, 0]);
        }
        item.style &= !(WS_VISIBLE | WS_MINIMIZE | WS_MAXIMIZE);
        if show {
            self.stirred.stir();
            item.style |= WS_VISIBLE;
            item.dirty = true;
            if matches!(cmd, 2 | 6 | 7 | 11) {
                item.style |= WS_MINIMIZE;
                out.push([hwnd, 5, 1, 0]);
            }
            if cmd == 3 {
                item.style |= WS_MAXIMIZE;
                item.rect = desktop();
                out.push([
                    hwnd,
                    5,
                    2,
                    pair(DESKTOP_MODE.width as i32, DESKTOP_MODE.height as i32),
                ]);
            }
            if !matches!(cmd, 4 | 7 | 8 | 11) && item.can_autoactivate() {
                self.activate(hwnd, &mut out);
            }
        } else if self.active == hwnd {
            self.activate(0, &mut out);
        }
        self.notify(out);
        Ok(previous as u64)
    }

    fn long(&mut self, img: &mut Image, op: &str, hwnd: u64, idx: i32, val: u64) -> Result<u64> {
        let Some(item) = self.items.get_mut(&hwnd) else {
            return bad(img, 1400);
        };
        let set = op.starts_with("Set");
        // A procedure is an address, and those of Windows are long ones.
        let ptr = op.contains("Ptr") || crate::wow::enabled() && matches!(idx, -4 | -24);
        let v = if ptr { val } else { val as u32 as u64 };
        let swap = |n: &mut u64| if set { std::mem::replace(n, v) } else { *n };
        let swap32 = |n: &mut u32| {
            if set {
                std::mem::replace(n, v as u32) as u64
            } else {
                *n as u64
            }
        };
        let extra = |buf: &mut [u8]| -> Option<u64> {
            let n = if ptr { 8 } else { 4 };
            let range = buf.get_mut(idx as usize..idx as usize + n)?;
            let mut data = [0; 8];
            data[..n].copy_from_slice(range);
            if set {
                range.copy_from_slice(&v.to_le_bytes()[..n]);
            }
            Some(u64::from_le_bytes(data))
        };
        if set && idx == -4 && !proc_valid(img, v) {
            return bad(img, 87);
        }
        let old = if op.contains("Class") {
            let class = self.classes.get_mut(&item.atom).unwrap();
            match idx {
                -8 => 0,
                -10 => swap(&mut class.brush),
                -12 => swap(&mut class.cursor),
                -14 => swap(&mut class.icon),
                -16 => swap(&mut class.instance),
                -24 => swap(&mut class.proc),
                -26 => swap32(&mut class.style),
                -32 => item.atom as u64,
                -34 => swap(&mut class.small),
                n if n >= 0 => match extra(&mut class.extra) {
                    Some(x) => x,
                    None => return bad(img, 1413),
                },
                _ => return bad(img, 1413),
            }
        } else {
            if set {
                // The style and the parent decide whether it is painted.
                self.stirred.stir();
            }
            match idx {
                -4 => swap(&mut item.proc),
                -6 => swap(&mut item.instance),
                -8 => swap(&mut item.parent),
                -12 => swap(&mut item.menu),
                -16 => swap32(&mut item.style),
                -20 => swap32(&mut item.ex),
                -21 => swap(&mut item.userdata),
                n if n >= 0 => match extra(&mut item.extra) {
                    Some(x) => x,
                    None => return bad(img, 1413),
                },
                _ => return bad(img, 1413),
            }
        };
        Ok(if ptr { old } else { old as u32 as u64 })
    }

    fn api(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [a, b, c] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
        let wide = op.ends_with('W');
        match op {
            "GetProcessWindowStation" => Ok(station::INTERACTIVE),
            "GetUserObjectInformationA" | "GetUserObjectInformationW" => {
                station::information(img, cpu, wide)
            }
            "GetKeyboardLayout"
            | "GetKeyboardLayoutList"
            | "GetKeyboardLayoutNameA"
            | "GetKeyboardLayoutNameW"
            | "LoadKeyboardLayoutA"
            | "LoadKeyboardLayoutW"
            | "ActivateKeyboardLayout"
            | "UnloadKeyboardLayout" => self.layout_api(op, cpu, img),
            "MapVirtualKeyA" | "MapVirtualKeyW" | "MapVirtualKeyExA" | "MapVirtualKeyExW"
            | "VkKeyScanA" | "VkKeyScanW" | "VkKeyScanExA" | "VkKeyScanExW" | "GetKeyNameTextA"
            | "GetKeyNameTextW" | "ToUnicode" | "ToUnicodeEx" => self.key_conversion(op, cpu, img),
            "RegisterClassW" | "RegisterClassA" | "RegisterClassExA" | "RegisterClassExW" => {
                self.register(img, a, wide, op.contains("Ex"))
            }
            "UnregisterClassA" | "UnregisterClassW" => {
                let Some(atom) = self.atom(img, a, wide, b)? else {
                    return bad(img, 1411);
                };
                if self.items.values().any(|x| x.atom == atom) {
                    return bad(img, 1412);
                }
                self.classes.remove(&atom);
                Ok(1)
            }
            "CreateWindowExW" | "CreateWindowExA" => self.create(img, cpu, wide),
            "DestroyWindow" => self.destroy(img, a),
            "GetSystemMenu" => {
                let Some(w) = self.items.get_mut(&a) else {
                    return bad(img, 1400);
                };
                if b as u32 != 0 {
                    w.system_menu = None;
                    return Ok(0);
                }
                if w.style & 0x80000 == 0 {
                    return Ok(0);
                }
                w.system_menu.get_or_insert_with(|| {
                    [0xf120, 0xf010, 0xf000, 0xf020, 0xf030, 0, 0xf060]
                        .into_iter()
                        .map(|id| (id, 0, String::new()))
                        .collect()
                });
                Ok(a ^ 0x2000_0000)
            }
            "DrawMenuBar" => Ok(self.items.contains_key(&a) as u64),
            "InsertMenuItemW" | "InsertMenuItemA" | "CheckMenuItem" | "GetMenuItemCount" => {
                let fail = u32::MAX as u64;
                let Some(items) = self
                    .items
                    .get_mut(&(a ^ 0x2000_0000))
                    .and_then(|w| w.system_menu.as_mut())
                else {
                    set_error(img, 1401)?;
                    return Ok(if op.starts_with("Insert") { 0 } else { fail });
                };
                if op == "GetMenuItemCount" {
                    return Ok(items.len() as u64);
                }
                let check = op == "CheckMenuItem";
                let index = if (check && c & 0x400 != 0) || (!check && c as u32 != 0) {
                    b as u32 as usize
                } else {
                    items
                        .iter()
                        .position(|(id, _, _)| *id == b as u32)
                        .unwrap_or(items.len())
                };
                if check {
                    let Some(entry) = items.get_mut(index) else {
                        return Ok(fail);
                    };
                    let prev = entry.1 & 8;
                    entry.1 = entry.1 & !8 | (c as u32 & 8);
                    return Ok(prev.into());
                }
                let p = cpu.gpr[9];
                if !matches!(read32(img, p)?, 72 | 80) || items.len() >= 4096 {
                    return bad(img, 87);
                }
                let mask = read32(img, p + 4)?;
                let id = if mask & 2 != 0 {
                    read32(img, p + 16)?
                } else {
                    0
                };
                let state = if mask & 1 != 0 {
                    read32(img, p + 12)?
                } else {
                    0
                };
                let label = if mask & 0x50 != 0 && read32(img, p + 8)? & 0x904 == 0 {
                    img.read64(p + 56)?
                } else {
                    0
                };
                let name = if label != 0 {
                    string(img, label, wide)?
                } else {
                    String::new()
                };
                items.insert(index.min(items.len()), (id, state, name));
                Ok(1)
            }
            "GetWindowLongA" | "GetWindowLongW" | "SetWindowLongA" | "SetWindowLongW"
            | "GetWindowLongPtrA" | "GetWindowLongPtrW" | "SetWindowLongPtrA"
            | "SetWindowLongPtrW" | "GetClassLongA" | "GetClassLongW" | "SetClassLongA"
            | "SetClassLongW" | "GetClassLongPtrA" | "GetClassLongPtrW" | "SetClassLongPtrA"
            | "SetClassLongPtrW" => self.long(img, op, a, b as i32, c),
            "GetClassNameA"
            | "GetClassNameW"
            | "GetWindowTextW"
            | "GetWindowTextA"
            | "GetWindowTextLengthA"
            | "GetWindowTextLengthW" => {
                let Some(item) = self.items.get(&a) else {
                    return bad(img, 1400);
                };
                if op.starts_with("GetWindowTextLength") {
                    return Ok(paths::units(&item.title, wide) as u64);
                }
                let text = if op.starts_with("GetClassName") {
                    &self.classes[&item.atom].name
                } else {
                    &item.title
                };
                output(img, b, c as u32, text, wide)
            }
            "SetWindowTextA" | "SetWindowTextW" => {
                let Some(item) = self.items.get_mut(&a) else {
                    return bad(img, 1400);
                };
                item.title = if b == 0 {
                    String::new()
                } else {
                    string(img, b, wide)?
                };
                Ok(1)
            }
            "EnumWindows" => {
                if !proc_valid(img, a) {
                    return bad(img, 87);
                }
                self.pending = Some(Callback::Enumerate(
                    self.items
                        .iter()
                        .rev()
                        .filter(|(_, item)| matches!(item.parent, 0 | DESKTOP_HWND))
                        .map(|(&h, _)| Call {
                            proc: a,
                            args: [h, b, 0, 0],
                        })
                        .collect(),
                ));
                Ok(1)
            }
            "FindWindowA" | "FindWindowW" => {
                let atom = if a == 0 {
                    None
                } else {
                    let Some(id) = self.atom(img, a, wide, 0)? else {
                        return Ok(0);
                    };
                    Some(id)
                };
                let title = if b != 0 {
                    Some(string(img, b, wide)?)
                } else {
                    None
                };
                Ok(self
                    .items
                    .iter()
                    .rev()
                    .find(|(_, item)| {
                        matches!(item.parent, 0 | DESKTOP_HWND)
                            && atom.is_none_or(|id| item.atom == id)
                            && title
                                .as_ref()
                                .is_none_or(|text| item.title.eq_ignore_ascii_case(text))
                    })
                    .map_or(0, |(&h, _)| h))
            }
            "GetWindow"
            | "GetTopWindow"
            | "SetParent"
            | "GetMenu"
            | "GetClassInfoExW"
            | "AllowSetForegroundWindow"
            | "SetLayeredWindowAttributes"
            | "GetLayeredWindowAttributes"
            | "FlashWindowEx"
            | "DragDetect"
            | "GetDlgItem"
            | "CheckDlgButton"
            | "IsDlgButtonChecked"
            | "SetDlgItemTextA"
            | "SetDlgItemTextW"
            | "SendDlgItemMessageW"
            | "DialogBoxParamW"
            | "DialogBoxIndirectParamW"
            | "EndDialog"
            | "SetWindowsHookExW"
            | "UnhookWindowsHookEx"
            | "CallNextHookEx"
            | "GetPointerType"
            | "GetPointerPenInfo"
            | "GetPointerPenInfoHistory"
            | "GetPointerTouchInfo"
            | "GetPointerTouchInfoHistory"
            | "GetTouchInputInfo"
            | "CloseTouchInputHandle"
            | "EnableNonClientDpiScaling"
            | "GetThreadDpiAwarenessContext"
            | "SetThreadDpiAwarenessContext"
            | "IsValidDpiAwarenessContext"
            | "GetAwarenessFromDpiAwarenessContext"
            | "AreDpiAwarenessContextsEqual"
            | "ChangeDisplaySettingsExW" => self.desktop_api(op, cpu, img),
            "D3DKMTEnumAdapters2"
            | "D3DKMTOpenAdapterFromDeviceName"
            | "D3DKMTCloseAdapter"
            | "D3DKMTQueryAdapterInfo" => self.adapters.call(op, img, a),
            "GetParent" => Ok(self.items.get(&a).map_or(0, |item| item.parent)),
            "IsWindow" => Ok(self.is_window(a) as u64),
            "IsWindowUnicode" => Ok(self
                .items
                .get(&a)
                .is_some_and(|x| self.classes[&x.atom].wide)
                as u64),
            "GetWindowThreadProcessId" => {
                let Some(item) = self.items.get(&a) else {
                    return bad(img, 1400);
                };
                if b != 0 {
                    write32(
                        img,
                        b,
                        self.child_ids.map_or_else(std::process::id, |ids| ids.0),
                    )?;
                }
                let tid = if item.tid == 1 {
                    self.child_ids.map_or(1, |ids| ids.1)
                } else {
                    item.tid
                };
                Ok(u64::from(tid))
            }
            "SetPropW" | "SetPropA" | "GetPropA" | "GetPropW" | "RemovePropA" | "RemovePropW" => {
                let Some(item) = self.items.get_mut(&a) else {
                    return bad(img, 1400);
                };
                let k = key(img, b, wide)?;
                if op.starts_with("Set") {
                    if item.props.len() >= 256 && !item.props.contains_key(&k) {
                        return bad(img, 8);
                    }
                    item.props.insert(k, c);
                    Ok(1)
                } else if op.starts_with("Get") {
                    Ok(item.props.get(&k).copied().unwrap_or(0))
                } else {
                    Ok(item.props.remove(&k).unwrap_or(0))
                }
            }
            "ShowWindow" | "ShowWindowAsync" => self.show(img, a, b as u32),
            "IsIconic" | "IsWindowVisible" | "IsWindowEnabled" | "IsZoomed" => {
                if a == DESKTOP_HWND {
                    return Ok(matches!(op, "IsWindowVisible" | "IsWindowEnabled") as u64);
                }
                let Some(item) = self.items.get(&a) else {
                    return Ok(0);
                };
                let flags = item.style;
                Ok(match op {
                    "IsIconic" => flags & WS_MINIMIZE != 0,
                    "IsZoomed" => flags & WS_MAXIMIZE != 0,
                    "IsWindowEnabled" => flags & WS_DISABLED == 0,
                    _ => flags & WS_VISIBLE != 0,
                } as u64)
            }
            "EnableWindow" => {
                let Some(item) = self.items.get_mut(&a) else {
                    return bad(img, 1400);
                };
                let disabled = item.style & WS_DISABLED != 0;
                if b as u32 == 0 {
                    item.style |= WS_DISABLED;
                } else {
                    item.style &= !WS_DISABLED;
                }
                if disabled == (b as u32 != 0) {
                    self.notify(vec![[a, 0xa, b, 0]]);
                }
                Ok(disabled as u64)
            }
            "GetForegroundWindow" => Ok(self.active),
            "GetActiveWindow" => Ok(self
                .items
                .get(&self.active)
                .filter(|item| {
                    item.tid == img.tid
                        || self
                            .attached
                            .contains(&(item.tid.min(img.tid), item.tid.max(img.tid)))
                })
                .map_or(0, |_| self.active)),
            "GetLastActivePopup" => self.last_active_popup(img, a),
            "GetFocus" => Ok(self.focus),
            "SetActiveWindow" | "SetForegroundWindow" | "SetFocus" => {
                if a != 0 && !self.is_window(a) {
                    return bad(img, 1400);
                }
                let mut out = vec![];
                let old = if op == "SetFocus" {
                    let old = self.focus;
                    self.change_focus(a, &mut out);
                    old
                } else {
                    let old = self.active;
                    self.activate(a, &mut out);
                    if op == "SetForegroundWindow" { 1 } else { old }
                };
                self.notify(out);
                Ok(old)
            }
            "SetCapture" if self.is_window(a) => Ok(std::mem::replace(&mut self.capture, a)),
            "GetCapture" => Ok(self.capture),
            "ReleaseCapture" => Ok((std::mem::take(&mut self.capture) != 0) as u64),
            "RegisterTouchWindow" | "UnregisterTouchWindow" => {
                const TWF_FINETOUCH: u32 = 1;
                const TWF_WANTPALM: u32 = 2;
                let Some(window) = self.items.get_mut(&a) else {
                    return bad(img, if a == DESKTOP_HWND { 5 } else { 1400 });
                };
                if window.tid != img.tid {
                    return bad(img, 5);
                }
                window.touch = if op == "RegisterTouchWindow" {
                    let flags = b as u32;
                    if flags & !(TWF_FINETOUCH | TWF_WANTPALM) != 0 {
                        return bad(img, 87);
                    }
                    Some(flags as u8)
                } else {
                    None
                };
                Ok(1)
            }
            "IsTouchWindow" => {
                let touch = match self.items.get(&a) {
                    Some(window) => window.touch,
                    None if a == DESKTOP_HWND => None,
                    None => return bad(img, 1400),
                };
                if b != 0 && write32(img, b, u32::from(touch.unwrap_or(0))).is_err() {
                    return bad(img, 998);
                }
                Ok(touch.is_some() as u64)
            }
            "RegisterWindowMessageA" | "RegisterWindowMessageW" => {
                self.registered.register(img, a, wide)
            }
            "GetDisplayConfigBufferSizes" | "QueryDisplayConfig" | "DisplayConfigGetDeviceInfo" => {
                topology::query(op, cpu, img)
            }
            _ => self.display(op, cpu, img),
        }
    }
}

impl System {
    pub(super) fn window(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        if matches!(
            op,
            "MsgWaitForMultipleObjects" | "MsgWaitForMultipleObjectsEx"
        ) {
            return if op == "MsgWaitForMultipleObjectsEx" {
                self.wait_ex(op, cpu, img)
            } else {
                self.synchronize(op, cpu, img)
            };
        }
        if matches!(op, "AttachThreadInput") {
            let [a, b] = [cpu.gpr[1] as u32, cpu.gpr[2] as u32];
            if a == b || !self.sync.has_live_thread(a) || !self.sync.has_live_thread(b) {
                return bad(img, 87);
            }
            let pair = (a.min(b), a.max(b));
            if cpu.gpr[8] as u32 != 0 {
                self.windows.attached.insert(pair);
            } else if !self.windows.attached.remove(&pair) {
                return bad(img, 87);
            }
            return Ok(1);
        }
        if op == "GetThreadDesktop" {
            return if self.sync.has_live_thread(cpu.gpr[1] as u32) {
                Ok(station::DEFAULT_DESKTOP)
            } else {
                bad(img, 1444)
            };
        }
        if let Some(result) = self.messages(op, cpu, img)? {
            return Ok(result);
        }
        let previous = self.windows.point;
        let result = self.windows.api(op, cpu, img)?;
        let update = match op {
            "SetCursorPos" | "SetPhysicalCursorPos" => result != 0,
            "ClipCursor" => result != 0 && self.windows.point != previous,
            "SetWindowRgn" if result != 0 => {
                self.windows.mouse_target.is_some() || !self.windows.mouse_leave.is_empty()
            }
            "CreateWindowExA"
            | "CreateWindowExW"
            | "DestroyWindow"
            | "SetWindowPos"
            | "SetParent"
            | "MoveWindow"
            | "SetWindowPlacement"
            | "ShowWindow"
            | "ShowWindowAsync"
            | "EnableWindow"
            | "SetWindowLongA"
            | "SetWindowLongW"
            | "SetWindowLongPtrA"
            | "SetWindowLongPtrW"
            | "SetCapture"
            | "ReleaseCapture"
            | "SetActiveWindow"
            | "SetForegroundWindow" => {
                self.windows.mouse_target.is_some() || !self.windows.mouse_leave.is_empty()
            }
            _ => false,
        };
        if update {
            self.sync.wake |= self.windows.mouse_changed(img.tid, previous, &self.clock);
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    mod cursor;
    mod quiet;
    mod words;

    fn register_class(windows: &mut Windows, img: &mut Image) -> u64 {
        let base = img.stack - 4096;
        let name = base + 96;
        paths::write(img, name, "Test", true, 4).unwrap();
        write32(img, base, 80).unwrap();
        let proc = img.entry;
        img.put64(base + 8, proc).unwrap();
        img.put64(base + 64, name).unwrap();
        let atom = windows.register(img, base, true, true).unwrap();
        assert_ne!(atom, 0);
        atom
    }

    #[test]
    fn last_active_popup_follows_activation_not_creation_or_foreground_order() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut win = Windows::default();
        let mut cpu = Cpu::default();
        cpu.gpr[4] = img.stack;
        cpu.gpr[2] = register_class(&mut win, &mut img);
        let owner = win.create(&mut img, &cpu, true).unwrap();
        let other = win.create(&mut img, &cpu, true).unwrap();
        img.put64(img.stack + 72, owner).unwrap();
        cpu.gpr[9] = 0x80000000; // WS_POPUP
        let first = win.create(&mut img, &cpu, true).unwrap();
        let second = win.create(&mut img, &cpu, true).unwrap();
        let popup = |win: &mut Windows, hwnd, img: &mut Image| {
            let mut cpu = Cpu::default();
            cpu.gpr[1] = hwnd;
            win.api("GetLastActivePopup", &cpu, img).unwrap()
        };
        assert_eq!(popup(&mut win, owner, &mut img), owner);
        win.show(&mut img, first, 5).unwrap();
        win.show(&mut img, second, 8).unwrap();
        assert_eq!(popup(&mut win, owner, &mut img), first);
        win.show(&mut img, second, 5).unwrap();
        win.show(&mut img, other, 5).unwrap();
        assert_eq!(popup(&mut win, owner, &mut img), second);
        assert_eq!(popup(&mut win, other, &mut img), other);
        win.show(&mut img, owner, 5).unwrap();
        assert_eq!(popup(&mut win, owner, &mut img), owner);
        img.put64(img.stack + 72, first).unwrap();
        let nested = win.create(&mut img, &cpu, true).unwrap();
        win.show(&mut img, nested, 5).unwrap();
        assert_eq!(popup(&mut win, first, &mut img), first);
        assert_eq!(popup(&mut win, owner, &mut img), nested);
        win.remove(nested);
        assert_eq!(popup(&mut win, owner, &mut img), owner);
        assert_eq!(popup(&mut win, nested, &mut img), 0);
        assert_eq!(read32(&img, img.teb + 0x68).unwrap(), 1400);
    }

    #[test]
    fn activation_reaches_the_application_the_frame_and_the_window() {
        let mut win = Windows::default();
        let mut out = vec![];
        win.activate(1, &mut out);
        win.activate(2, &mut out);
        win.activate(0, &mut out);
        let sent: Vec<_> = out.iter().map(|m| (m[0], m[1], m[2])).collect();
        assert_eq!(
            sent,
            [
                (1, 0x1c, 1),
                (1, 0x86, 1),
                (1, 6, 1),
                (1, 7, 0),
                (1, 0x86, 0),
                (1, 6, 0),
                (2, 0x86, 1),
                (2, 6, 1),
                (1, 8, 2),
                (2, 7, 1),
                (2, 0x86, 0),
                (2, 6, 0),
                (2, 0x1c, 0),
                (2, 8, 0),
            ]
        );
    }

    #[test]
    fn active_window_is_local_to_the_input_queue() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut win = Windows::default();
        let mut cpu = Cpu::default();
        cpu.gpr[4] = img.stack;
        cpu.gpr[2] = register_class(&mut win, &mut img);
        let owner = win.create(&mut img, &cpu, true).unwrap();
        win.show(&mut img, owner, 5).unwrap();
        img.put64(img.stack + 72, owner).unwrap();
        cpu.gpr[9] = u64::from(WS_CHILD | WS_VISIBLE);
        let child = win.create(&mut img, &cpu, true).unwrap();
        win.created(child);
        assert_eq!(win.last_active_popup(&mut img, child), Ok(child));
        cpu.gpr[9] = 0x80000000 | u64::from(WS_VISIBLE);
        cpu.gpr[1] = u64::from(WS_EX_NOACTIVATE);
        let passive = win.create(&mut img, &cpu, true).unwrap();
        win.created(passive);
        win.show(&mut img, passive, 5).unwrap();
        assert_eq!(win.last_active_popup(&mut img, owner), Ok(owner));
        assert_eq!(win.api("GetActiveWindow", &cpu, &mut img), Ok(owner));
        img.tid += 1;
        assert_eq!(win.api("GetActiveWindow", &cpu, &mut img), Ok(0));
        assert_eq!(win.api("GetForegroundWindow", &cpu, &mut img), Ok(owner));
    }

    #[test]
    fn handles_resolve_only_live_render_surfaces() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut windows = Windows::default();
        let mut cpu = Cpu::default();
        cpu.gpr[4] = img.stack;
        let atom = register_class(&mut windows, &mut img);
        assert_eq!(windows.surface(DESKTOP_HWND), Some((1920, 1080)));
        assert_eq!(windows.surface(0), None);
        cpu.gpr[2] = atom;
        img.put64(img.stack + 56, 640).unwrap();
        img.put64(img.stack + 64, 360).unwrap();
        let h = windows.create(&mut img, &cpu, true).unwrap();
        assert_ne!(h, 0);
        assert_eq!(windows.surface(h), Some((640, 360)));
        assert!(windows.peek_idle(1, h));
        windows.show(&mut img, h, 5).unwrap();
        assert!(!windows.peek_idle(1, h));
        windows.remove(h);
        assert!(!windows.is_window(h));
        assert_eq!(windows.surface(h), None);
        img.put64(img.stack + 72, HWND_MESSAGE).unwrap();
        let msg = windows.create(&mut img, &cpu, true).unwrap();
        assert_ne!(msg, h);
        assert!(windows.is_window(msg));
        assert_eq!(windows.surface(msg), None);
    }

    #[test]
    fn touch_registration_belongs_to_each_window_and_only_its_owner_can_change_it() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let mut cpu = Cpu::default();
        cpu.gpr[4] = img.stack;
        cpu.gpr[2] = register_class(&mut sys.windows, &mut img);
        let first = sys.windows.create(&mut img, &cpu, true).unwrap();
        let second = sys.windows.create(&mut img, &cpu, true).unwrap();
        let owner = img.tid;
        let out = img.stack - 512;
        let error = img.teb + 0x68;
        let mut call = |img: &mut Image, op: &str, hwnd, arg| {
            cpu.gpr[1] = hwnd;
            cpu.gpr[2] = arg;
            sys.window(op, &cpu, img).unwrap()
        };
        let register = "RegisterTouchWindow";
        let unregister = "UnregisterTouchWindow";
        let query = "IsTouchWindow";
        assert_eq!(call(&mut img, query, first, 0), 0);
        assert_eq!(call(&mut img, unregister, first, 0), 1);
        for flags in [0, 3, 1, 2] {
            assert_eq!(call(&mut img, register, first, flags | (1 << 32)), 1);
            assert_eq!(call(&mut img, query, first, 0), 1);
            img.put64(out, u64::MAX).unwrap();
            assert_eq!(call(&mut img, query, first, out), 1);
            assert_eq!(img.read64(out).unwrap(), 0xffffffff00000000 | flags);
            assert_eq!(call(&mut img, query, second, 0), 0);
        }
        assert_eq!(call(&mut img, register, first, 4), 0);
        assert_eq!(read32(&img, error).unwrap(), 87);
        assert_eq!(call(&mut img, query, first, u64::MAX), 0);
        assert_eq!(read32(&img, error).unwrap(), 998);
        img.tid = owner + 1;
        for op in [register, unregister] {
            assert_eq!(call(&mut img, op, first, 0), 0);
            assert_eq!(read32(&img, error).unwrap(), 5);
        }
        assert_eq!(call(&mut img, query, first, out), 1);
        assert_eq!(read32(&img, out).unwrap(), 2);
        img.tid = owner;
        assert_eq!(call(&mut img, unregister, first, 0), 1);
        assert_eq!(call(&mut img, query, first, out), 0);
        assert_eq!(read32(&img, out).unwrap(), 0);
        assert_eq!(call(&mut img, register, first, 1), 1);
        assert!(sys.windows.messages.is_empty());
        sys.windows.remove(first);
        cpu.gpr[1] = first;
        for op in [query, register, unregister] {
            assert_eq!(sys.window(op, &cpu, &mut img), Ok(0));
            assert_eq!(read32(&img, error).unwrap(), 1400);
        }
    }

    #[test]
    fn dwm_frame_bounds_follow_the_live_surface() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let dll = sys.module("DwmApi").unwrap();
        let addr = sys
            .resolve(&img, dll, "DwmGetWindowAttribute".into())
            .unwrap();
        let name = sys.functions[&addr].clone();
        assert_eq!(sys.resolve(&img, dll, "Unknown".into()), Ok(0));
        let mut cpu = Cpu::default();
        cpu.gpr[4] = img.stack;
        cpu.gpr[2] = register_class(&mut sys.windows, &mut img);
        img.put64(img.stack + 56, 640).unwrap();
        img.put64(img.stack + 64, 360).unwrap();
        let hwnd = sys.windows.create(&mut img, &cpu, true).unwrap();
        img.put64(img.stack + 72, HWND_MESSAGE).unwrap();
        let message = sys.windows.create(&mut img, &cpu, true).unwrap();
        let out = img.stack - 512;
        let query = |sys: &mut System, img: &mut Image, handle| {
            let mut cpu = Cpu::default();
            cpu.gpr[4] = img.stack;
            cpu.gpr[1] = handle;
            cpu.gpr[2] = 9;
            cpu.gpr[8] = out;
            cpu.gpr[9] = 16;
            sys.call(&name, &mut cpu, img, false, b"").unwrap();
            cpu.gpr[0]
        };
        assert_eq!(query(&mut sys, &mut img, hwnd), 0);
        assert_eq!(display::read_rect(&img, out).unwrap(), [0, 0, 640, 360]);
        cpu.gpr[1] = hwnd;
        cpu.gpr[2] = (-30i64) as u64;
        cpu.gpr[8] = 24;
        cpu.gpr[9] = 1024;
        img.put64(img.stack + 40, 720).unwrap();
        assert_eq!(sys.window("MoveWindow", &cpu, &mut img), Ok(1));
        assert_eq!(query(&mut sys, &mut img, hwnd), 0);
        assert_eq!(display::read_rect(&img, out).unwrap(), [-30, 24, 994, 744]);
        sys.windows.show(&mut img, hwnd, 3).unwrap();
        assert_eq!(query(&mut sys, &mut img, hwnd), 0);
        assert_eq!(display::read_rect(&img, out).unwrap(), desktop());
        sys.windows.remove(hwnd);
        for invalid in [0, hwnd, message] {
            assert_eq!(query(&mut sys, &mut img, invalid), 0x80070578);
            assert_eq!(display::read_rect(&img, out).unwrap(), desktop());
        }
    }

    #[test]
    fn nonclient_policy_validates_the_window_and_only_reads_a_dword() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let handle = sys.module("dwmapi").unwrap();
        assert_ne!(
            sys.resolve(&img, handle, "DwmSetWindowAttribute".into())
                .unwrap(),
            0
        );
        let mut cpu = Cpu::default();
        let p = img.stack - 512;
        cpu.gpr[1] = DESKTOP_HWND;
        cpu.gpr[2] = 2;
        cpu.gpr[8] = p;
        cpu.gpr[9] = 4;
        for (value, expected) in [(0, 0), (1, 0), (2, 0x80263001), (3, 0x80070057)] {
            img.put64(p, value).unwrap();
            assert_eq!(sys.windows.set_dwm_attribute(&cpu, &img), expected);
            assert_eq!(img.read64(p).unwrap(), value);
        }
        cpu.gpr[9] = 3;
        assert_eq!(sys.windows.set_dwm_attribute(&cpu, &img), 0x80070057);
        cpu.gpr[9] = 4;
        cpu.gpr[8] = 0;
        assert_eq!(sys.windows.set_dwm_attribute(&cpu, &img), 0x80004003);
        cpu.gpr[1] = 0;
        assert_eq!(sys.windows.set_dwm_attribute(&cpu, &img), 0x80070578);
    }

    #[test]
    fn dwm_attribute_validates_the_complete_output_before_writing() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let windows = Windows::default();
        let mut cpu = Cpu::default();
        cpu.gpr[1] = DESKTOP_HWND;
        let out = img.stack - 512;
        cpu.gpr[8] = out;
        set_error(&mut img, 42).unwrap();
        for (attr, size) in [(1, 4), (14, 4), (5, 16)] {
            display::write_rect(&mut img, out, [-1; 4]).unwrap();
            cpu.gpr[2] = attr;
            cpu.gpr[9] = size;
            assert_eq!(windows.dwm_attribute(&cpu, &mut img), 0);
            assert_eq!(read32(&img, out).unwrap(), 0);
            if size == 4 {
                assert_eq!(read32(&img, out + 4).unwrap(), u32::MAX);
            } else {
                assert_eq!(display::read_rect(&img, out).unwrap(), [0; 4]);
            }
        }
        display::write_rect(&mut img, out, [-1; 4]).unwrap();
        for (attr, size) in [(0, 4), (2, 4), (9, 15), (9, 17), (14, 0), (14, 16)] {
            cpu.gpr[2] = attr;
            cpu.gpr[9] = size;
            assert_eq!(windows.dwm_attribute(&cpu, &mut img), 0x80070057);
            assert_eq!(display::read_rect(&img, out).unwrap(), [-1; 4]);
        }
        cpu.gpr[2] = 9;
        cpu.gpr[9] = 16;
        let tail = img.base + img.main_len as u64 - 8;
        img.put64(tail, u64::MAX).unwrap();
        for ptr in [0, img.base, tail, u64::MAX] {
            cpu.gpr[8] = ptr;
            assert_eq!(windows.dwm_attribute(&cpu, &mut img), 0x80004003);
        }
        assert_eq!(img.read64(tail).unwrap(), u64::MAX);
        assert_eq!(read32(&img, img.teb + 0x68).unwrap(), 42);
    }

    fn mouse_window() -> (System, Image, u64) {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let mut cpu = Cpu::default();
        cpu.gpr[4] = img.stack;
        cpu.gpr[2] = register_class(&mut sys.windows, &mut img);
        cpu.gpr[9] = WS_VISIBLE as u64;
        for (i, n) in [10, 20, 100, 50].into_iter().enumerate() {
            img.put64(img.stack + 40 + i as u64 * 8, n).unwrap();
        }
        let hwnd = sys.windows.create(&mut img, &cpu, true).unwrap();
        sys.windows.pending = None;
        sys.windows.items.get_mut(&hwnd).unwrap().dirty = false;
        (sys, img, hwnd)
    }

    fn mouse_call(sys: &mut System, img: &mut Image, op: &str, a: u64, b: u64) -> u64 {
        let mut cpu = Cpu::default();
        cpu.gpr[4] = img.stack;
        cpu.gpr[1] = a;
        cpu.gpr[2] = b;
        if op.starts_with("PeekMessage") {
            cpu.gpr[8] = 0x2a3;
            cpu.gpr[9] = 0x2a3;
            img.put64(img.stack + 40, u64::from(op == "PeekMessageA"))
                .unwrap();
        }
        sys.window(op, &cpu, img).unwrap()
    }

    fn track(sys: &mut System, img: &mut Image, hwnd: u64, flags: u32) -> u64 {
        let p = img.stack - 512;
        img.put64(p, 24 | (u64::from(flags) << 32)).unwrap();
        img.put64(p + 8, hwnd).unwrap();
        img.put64(p + 16, u64::MAX).unwrap();
        mouse_call(sys, img, "TrackMouseEvent", p, 0)
    }

    #[test]
    fn pad_notifications_use_the_owner_thread_and_only_fire_on_connection_changes() {
        let (mut sys, mut img, hwnd) = mouse_window();
        let (filter, out) = (img.stack - 512, img.stack - 768);
        let owner = img.tid;
        img.put64(filter, (5 << 32) | 32).unwrap();
        let guid = img.writable(filter + 12, 16).unwrap();
        img.mem[guid..guid + 16].copy_from_slice(&xinput::hid::GUID);
        let handle = mouse_call(
            &mut sys,
            &mut img,
            "RegisterDeviceNotificationW",
            hwnd,
            filter,
        );
        assert_ne!(handle, 0);
        let mut cpu = Cpu::default();
        cpu.gpr[4] = img.stack;
        cpu.gpr[1] = out;
        cpu.gpr[2] = hwnd;
        cpu.gpr[8] = 0x219;
        cpu.gpr[9] = 0x219;
        img.put64(img.stack + 40, 1).unwrap();
        let peek =
            |sys: &mut System, img: &mut Image| sys.window("PeekMessageW", &cpu, img).unwrap();
        img.tid = owner + 1;
        sys.update_pad(1, Some(Default::default()));
        sys.update_pad(
            1,
            Some(xinput::BlackPad {
                buttons: 0x1000,
                ..Default::default()
            }),
        );
        assert!(sys.sync.wake);
        assert_eq!(peek(&mut sys, &mut img), 0);
        img.tid = owner;
        assert_eq!(peek(&mut sys, &mut img), 1);
        assert_eq!(img.read64(out + 16), Ok(0x8000));
        let ptr = img.read64(out + 24).unwrap();
        let name = xinput::hid::name(1);
        let size = (28 + 2 * (name.len() + 1)).next_multiple_of(4);
        assert_eq!(img.read64(ptr), Ok((5 << 32) | size as u64));
        let p = img.offset(ptr + 12, 16).unwrap();
        assert_eq!(&img.mem[p..p + 16], &xinput::hid::GUID);
        assert_eq!(string(&img, ptr + 28, true).unwrap(), name);
        assert_eq!(peek(&mut sys, &mut img), 1);
        assert_eq!(img.read64(out + 16), Ok(7));
        assert_eq!(peek(&mut sys, &mut img), 0);
        sys.update_pad(1, None);
        assert_eq!(
            mouse_call(
                &mut sys,
                &mut img,
                "UnregisterDeviceNotification",
                handle,
                0
            ),
            1
        );
        assert_eq!(peek(&mut sys, &mut img), 1);
        assert_eq!(img.read64(out + 16), Ok(0x8004));
        assert_eq!(img.read64(out + 24), Ok(ptr));
        assert_eq!(peek(&mut sys, &mut img), 1);
        assert_eq!(img.read64(out + 16), Ok(7));
        assert_eq!(peek(&mut sys, &mut img), 0);
    }

    #[test]
    fn queued_sony_notifications_keep_the_removed_identity_across_reconnection() {
        let (mut sys, mut img, hwnd) = mouse_window();
        sys.windows.items.get_mut(&hwnd).unwrap().parent = HWND_MESSAGE;
        let (filter, msg) = (img.stack - 512, img.stack - 768);
        img.put64(filter, (5 << 32) | 32).unwrap();
        let guid = img.writable(filter + 12, 16).unwrap();
        img.mem[guid..guid + 16].copy_from_slice(&xinput::hid::GUID);
        let handles = ["RegisterDeviceNotificationA", "RegisterDeviceNotificationW"]
            .map(|op| mouse_call(&mut sys, &mut img, op, hwnd, filter));
        assert!(handles.iter().all(|&h| h != 0));
        let device = |product| xinput::HidPad {
            vendor: 0x054c,
            product,
            version: 1,
            bus: xinput::HidBus::Usb,
            mode: xinput::HidMode::Native,
        };
        let mut report = [0; 64];
        report[0] = 1;
        assert_eq!(sys.update_hid_pad(1, device(0x05c4), &report), Ok(true));
        let first = sys.hid_name(1);
        assert!(first.contains("VID_054C&PID_05C4"));
        let heap = sys.heap;
        report[1] = 15;
        assert_eq!(sys.update_hid_pad(1, device(0x05c4), &report), Ok(true));
        assert_eq!(sys.heap, heap);
        assert_eq!(sys.windows.messages.len(), 2);
        assert_eq!(sys.windows.hid_interfaces.len(), 1);
        assert_eq!(sys.update_hid_pad(1, device(0x0ce6), &report), Ok(true));
        let second = sys.hid_name(1);
        assert!(second.contains("VID_054C&PID_0CE6"));
        assert_eq!(sys.windows.messages.len(), 6);
        for handle in handles {
            assert_eq!(
                mouse_call(
                    &mut sys,
                    &mut img,
                    "UnregisterDeviceNotification",
                    handle,
                    0
                ),
                1
            );
        }
        let mut cpu = Cpu::default();
        cpu.gpr[4] = img.stack;
        cpu.gpr[1] = msg;
        cpu.gpr[2] = hwnd;
        cpu.gpr[8] = 0x219;
        cpu.gpr[9] = 0x219;
        img.put64(img.stack + 40, 1).unwrap();
        let mut old = [0; 2];
        for (wp, expected) in [(0x8000, &first), (0x8004, &first), (0x8000, &second)] {
            for (index, wide) in [false, true].into_iter().enumerate() {
                assert_eq!(sys.window("PeekMessageW", &cpu, &mut img), Ok(1));
                assert_eq!(img.read64(msg + 16), Ok(wp));
                let ptr = img.read64(msg + 24).unwrap();
                assert_eq!(&string(&img, ptr + 28, wide).unwrap(), expected);
                if old[index] == 0 {
                    old[index] = ptr;
                } else {
                    assert_eq!(ptr == old[index], wp == 0x8004);
                    assert_eq!(string(&img, old[index] + 28, wide).unwrap(), first);
                }
            }
        }
        assert!(sys.windows.messages.is_empty());
    }

    #[test]
    fn message_only_window_receives_only_matching_interface_notifications() {
        let (mut sys, mut img, hwnd) = mouse_window();
        sys.windows.items.get_mut(&hwnd).unwrap().parent = HWND_MESSAGE;
        let (filter, out) = (img.stack - 512, img.stack - 768);
        img.put64(filter, (5 << 32) | 32).unwrap();
        let mut cpu = Cpu::default();
        cpu.gpr[1] = hwnd;
        cpu.gpr[2] = filter;
        let op = "RegisterDeviceNotificationA";
        assert_ne!(sys.window(op, &cpu, &mut img).unwrap(), 0);
        cpu.gpr[8] = 4;
        assert_ne!(sys.window(op, &cpu, &mut img).unwrap(), 0);
        sys.update_pad(2, Some(Default::default()));
        assert_eq!(sys.windows.messages.len(), 1);
        cpu.gpr[4] = img.stack;
        cpu.gpr[1] = out;
        cpu.gpr[2] = hwnd;
        cpu.gpr[8] = 0;
        img.put64(img.stack + 40, 1).unwrap();
        assert_eq!(sys.window("PeekMessageA", &cpu, &mut img), Ok(1));
        let ptr = img.read64(out + 24).unwrap();
        assert_eq!(string(&img, ptr + 28, false).unwrap(), xinput::hid::name(2));
        sys.windows.remove(hwnd);
        assert!(sys.windows.notifications.is_empty());
        sys.update_pad(2, None);
        assert!(sys.windows.messages.is_empty());
    }

    #[test]
    fn mouse_leave_posts_once_to_the_owner_and_preserves_the_exit_point() {
        let (mut sys, mut img, hwnd) = mouse_window();
        let tme = img.stack - 512;
        let msg = img.stack - 768;
        let owner = img.tid;
        assert_eq!(mouse_call(&mut sys, &mut img, "SetCursorPos", 10, 20), 1);
        assert_eq!(track(&mut sys, &mut img, hwnd, 2), 1);
        assert_eq!(track(&mut sys, &mut img, hwnd, 2), 1);
        assert_eq!(track(&mut sys, &mut img, 0, 0x40000000), 1);
        assert_eq!(read32(&img, tme + 4).unwrap(), 2);
        assert_eq!(img.read64(tme + 8).unwrap(), hwnd);
        assert_eq!(img.read64(tme + 16).unwrap(), 0xffffffff00000000);
        mouse_call(&mut sys, &mut img, "SetCursorPos", 109, 69);
        assert!(!sys.windows.peek_idle(owner, hwnd));
        let mut cpu = Cpu::default();
        cpu.gpr[1] = msg;
        cpu.gpr[2] = hwnd;
        cpu.gpr[4] = img.stack;
        img.put64(img.stack + 40, 1).unwrap();
        assert_eq!(sys.window("PeekMessageW", &cpu, &mut img), Ok(1));
        assert_eq!(read32(&img, msg + 8), Ok(0x200));
        assert_eq!(img.read64(msg + 24), Ok(pair(99, 49)));
        assert!(sys.windows.peek_idle(owner, hwnd));
        assert_eq!(mouse_call(&mut sys, &mut img, "PeekMessageA", msg, hwnd), 0);
        img.tid = owner + 1;
        mouse_call(&mut sys, &mut img, "SetCursorPos", 110, 69);
        assert!(sys.sync.wake);
        assert_eq!(mouse_call(&mut sys, &mut img, "PeekMessageA", msg, 0), 0);
        img.tid = owner;
        mouse_call(&mut sys, &mut img, "SetCursorPos", 30, 30);
        mouse_call(&mut sys, &mut img, "SetCursorPos", 30, 70);
        assert_eq!(track(&mut sys, &mut img, hwnd, 0x40000000), 1);
        assert_eq!(read32(&img, tme + 4).unwrap(), 0);
        assert_eq!(img.read64(tme + 8).unwrap(), 0);
        assert_eq!(mouse_call(&mut sys, &mut img, "PeekMessageW", msg, hwnd), 1);
        assert_eq!(mouse_call(&mut sys, &mut img, "PeekMessageA", msg, hwnd), 1);
        assert_eq!(img.read64(msg).unwrap(), hwnd);
        assert_eq!(read32(&img, msg + 8).unwrap(), 0x2a3);
        assert_eq!(img.read64(msg + 16).unwrap(), 0);
        assert_eq!(img.read64(msg + 24).unwrap(), 0);
        assert_eq!(read32(&img, msg + 36).unwrap(), 110);
        assert_eq!(read32(&img, msg + 40).unwrap(), 69);
        assert_eq!(mouse_call(&mut sys, &mut img, "PeekMessageA", msg, hwnd), 0);
        assert_eq!(track(&mut sys, &mut img, hwnd, 2), 1);
        assert_eq!(mouse_call(&mut sys, &mut img, "PeekMessageA", msg, hwnd), 1);
        assert_eq!(read32(&img, msg + 40).unwrap(), 70);
    }

    #[test]
    fn fullscreen_cursor_visibility_is_independent_of_clipping() {
        let (mut sys, mut img, hwnd) = mouse_window();
        let p = img.stack - 512;
        let [_, _, width, height] = desktop();
        mouse_call(&mut sys, &mut img, "ShowWindow", hwnd, 3);
        assert_eq!(sys.windows.surface_rect(hwnd), Some(desktop()));
        let arrow = mouse_call(&mut sys, &mut img, "LoadCursorW", 0, 32512);
        assert_ne!(arrow, 0);
        mouse_call(&mut sys, &mut img, "SetCursor", arrow, 0);
        assert_eq!(
            mouse_call(&mut sys, &mut img, "ShowCursor", 0, 0) as i32,
            -1
        );
        assert!(sys.windows.clip.is_none());
        assert_eq!(mouse_call(&mut sys, &mut img, "GetClipCursor", p, 0), 1);
        assert_eq!(display::read_rect(&img, p), Ok(desktop()));
        mouse_call(
            &mut sys,
            &mut img,
            "SetCursorPos",
            width as u64,
            height as u64,
        );
        assert_eq!(sys.windows.point, [width - 1, height - 1]);

        let clip = [10, 20, 30, 40];
        display::write_rect(&mut img, p, clip).unwrap();
        assert_eq!(mouse_call(&mut sys, &mut img, "ClipCursor", p, 0), 1);
        assert_eq!(sys.windows.point, [29, 39]);
        assert_eq!(mouse_call(&mut sys, &mut img, "ShowCursor", 1, 0), 0);
        mouse_call(&mut sys, &mut img, "SetCursorPos", 0, 0);
        assert_eq!(sys.windows.point, [10, 20]);
        assert_eq!(sys.windows.clip, Some(clip));
        mouse_call(&mut sys, &mut img, "ShowCursor", 0, 0);
        assert_eq!(mouse_call(&mut sys, &mut img, "ClipCursor", 0, 0), 1);
        assert!(sys.windows.clip.is_none());
        mouse_call(&mut sys, &mut img, "SetCursorPos", 0, 0);
        assert_eq!(sys.windows.point, [0, 0]);
    }

    #[test]
    fn clip_cursor_preserves_zero_axes_and_rejects_inverted_bounds() {
        let (mut sys, mut img, _) = mouse_window();
        let p = img.stack - 512;
        let out = p + 32;
        for (rect, expected, point) in [
            ([-5, 5, 8, 20], [0, 5, 8, 20], [7, 19]),
            ([8, 5, 8, 20], [8, 5, 8, 20], [8, 19]),
            ([1, 9, 20, 9], [1, 9, 20, 9], [19, 9]),
            ([0, 0, 0, 0], [0; 4], [0, 0]),
            ([8, 9, 8, 9], [8, 9, 8, 9], [8, 9]),
        ] {
            display::write_rect(&mut img, p, rect).unwrap();
            assert_eq!(mouse_call(&mut sys, &mut img, "ClipCursor", p, 0), 1);
            mouse_call(&mut sys, &mut img, "SetCursorPos", 50, 50);
            assert_eq!(sys.windows.point, point);
            assert_eq!(mouse_call(&mut sys, &mut img, "GetClipCursor", out, 0), 1);
            assert_eq!(display::read_rect(&img, out), Ok(expected));
        }
        for rect in [[7, 1, 6, 5], [1, 7, 5, 6]] {
            display::write_rect(&mut img, p, rect).unwrap();
            assert_eq!(mouse_call(&mut sys, &mut img, "ClipCursor", p, 0), 0);
            assert_eq!(read32(&img, img.teb + 0x68), Ok(5));
            assert_eq!(sys.windows.clip, Some([8, 9, 8, 9]));
        }
        assert_eq!(mouse_call(&mut sys, &mut img, "GetClipCursor", 0, 0), 0);
        let tail = img.base + img.main_len as u64 - 8;
        img.put64(tail, u64::MAX).unwrap();
        for op in ["GetClipCursor", "ClipCursor"] {
            assert_eq!(mouse_call(&mut sys, &mut img, op, tail, 0), 0);
            assert_eq!(read32(&img, img.teb + 0x68), Ok(998));
            assert_eq!(img.read64(tail), Ok(u64::MAX));
            assert_eq!(sys.windows.clip, Some([8, 9, 8, 9]));
        }
    }

    #[test]
    fn offscreen_edges_keep_the_full_client_and_surface_after_resize() {
        let (mut sys, mut img, hwnd) = mouse_window();
        let [_, _, width, height] = desktop();
        let p = img.stack - 512;
        for (x, y) in [(-40, 17), (31, -50), (width - 27, 41), (57, height - 37)] {
            for (w, h) in [(120u64, 96u64), (191, 127)] {
                let mut cpu = Cpu::default();
                cpu.gpr[1] = hwnd;
                cpu.gpr[4] = img.stack;
                cpu.gpr[8] = x as u64;
                cpu.gpr[9] = y as u64;
                img.put64(img.stack + 40, w).unwrap();
                img.put64(img.stack + 48, h).unwrap();
                img.put64(img.stack + 56, 4).unwrap();
                assert_eq!(sys.window("SetWindowPos", &cpu, &mut img), Ok(1));
                let rect = [x, y, x + w as i32, y + h as i32];
                assert_eq!(sys.windows.surface_rect(hwnd), Some(rect));
                assert_eq!(mouse_call(&mut sys, &mut img, "GetWindowRect", hwnd, p), 1);
                assert_eq!(display::read_rect(&img, p), Ok(rect));
                assert_eq!(mouse_call(&mut sys, &mut img, "GetClientRect", hwnd, p), 1);
                assert_eq!(display::read_rect(&img, p), Ok([0, 0, w as i32, h as i32]));
            }
        }
    }

    #[test]
    fn mouse_leave_cancel_invalid_requests_clip_and_destroy() {
        let (mut sys, mut img, hwnd) = mouse_window();
        let tme = img.stack - 512;
        let msg = img.stack - 768;
        let rect = img.stack - 1280;
        let error = img.teb + 0x68;
        mouse_call(&mut sys, &mut img, "SetCursorPos", 10, 20);
        img.put64(tme, 16).unwrap();
        for (p, code) in [(0, 87), (tme, 87), (u64::MAX, 998)] {
            assert_eq!(mouse_call(&mut sys, &mut img, "TrackMouseEvent", p, 0), 0);
            assert_eq!(read32(&img, error).unwrap(), code);
        }
        for (flags, code) in [(0, 87), (1, 50), (3, 50), (0x12, 50), (4, 87)] {
            assert_eq!(track(&mut sys, &mut img, hwnd, flags), 0);
            assert_eq!(read32(&img, error).unwrap(), code);
        }
        assert_eq!(track(&mut sys, &mut img, 0, 2), 0);
        assert_eq!(read32(&img, error).unwrap(), 1400);
        assert_eq!(track(&mut sys, &mut img, hwnd, 2), 1);
        img.tid += 1;
        assert_eq!(track(&mut sys, &mut img, hwnd, 0x80000002), 0);
        assert_eq!(read32(&img, error).unwrap(), 5);
        assert_eq!(sys.windows.mouse_leave.len(), 1);
        img.tid -= 1;
        assert_eq!(track(&mut sys, &mut img, hwnd, 0x80000002), 1);
        mouse_call(&mut sys, &mut img, "SetCursorPos", 10, 70);
        assert_eq!(mouse_call(&mut sys, &mut img, "PeekMessageA", msg, hwnd), 0);
        mouse_call(&mut sys, &mut img, "SetCursorPos", 10, 20);
        assert_eq!(track(&mut sys, &mut img, hwnd, 2), 1);
        display::write_rect(&mut img, rect, [110, 20, 120, 30]).unwrap();
        assert_eq!(mouse_call(&mut sys, &mut img, "ClipCursor", rect, 0), 1);
        assert_eq!(mouse_call(&mut sys, &mut img, "PeekMessageW", msg, hwnd), 1);
        mouse_call(&mut sys, &mut img, "ClipCursor", 0, 0);
        mouse_call(&mut sys, &mut img, "SetCursorPos", 10, 20);
        assert_eq!(track(&mut sys, &mut img, hwnd, 2), 1);
        assert_eq!(mouse_call(&mut sys, &mut img, "DestroyWindow", hwnd, 0), 1);
        assert!(sys.windows.mouse_leave.is_empty());
        assert_eq!(track(&mut sys, &mut img, hwnd, 2), 0);
        sys.windows.remove(hwnd);
        assert_eq!(mouse_call(&mut sys, &mut img, "PeekMessageA", msg, 0), 0);
    }

    #[test]
    fn thread_queue_preserves_64_bit_payload_and_quit_ignores_filters() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut system = System::new(&image);
        let mut cpu = Cpu::default();
        cpu.gpr[4] = image.stack;
        let p = image.stack - 4096;
        cpu.gpr[1] = 2;
        cpu.gpr[2] = 0x8055;
        cpu.gpr[8] = 0x1234567887654321;
        cpu.gpr[9] = 0x8899aabbccddeeee;
        assert_eq!(system.window("PostThreadMessageW", &cpu, &mut image), Ok(1));
        cpu.gpr[1] = p;
        cpu.gpr[2] = u64::MAX;
        cpu.gpr[8] = 0;
        cpu.gpr[9] = 0;
        image.put64(image.stack + 40, 1).unwrap();
        assert_eq!(system.window("PeekMessageA", &cpu, &mut image), Ok(0));
        image.tid = 2;
        assert_eq!(system.window("PeekMessageW", &cpu, &mut image), Ok(1));
        assert_eq!(image.read64(p + 16).unwrap(), 0x1234567887654321);
        assert_eq!(image.read64(p + 24).unwrap(), 0x8899aabbccddeeee);
        assert_eq!(system.window("PeekMessageA", &cpu, &mut image), Ok(0));
        cpu.gpr[1] = 42;
        system.window("PostQuitMessage", &cpu, &mut image).unwrap();
        cpu.gpr[1] = p;
        cpu.gpr[8] = 0x8100;
        cpu.gpr[9] = 0x8200;
        assert_eq!(system.window("GetMessageW", &cpu, &mut image), Ok(0));
        assert_eq!(read32(&image, p + 8).unwrap(), 0x12);
        assert_eq!(image.read64(p + 16).unwrap(), 42);
        assert!(system.sync.pending.is_none());
    }
}
