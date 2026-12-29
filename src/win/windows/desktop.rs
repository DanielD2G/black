use super::*;

fn awareness(ctx: u64) -> Option<u32> {
    match ctx as i64 {
        -1 | -5 => Some(0),
        -2 => Some(1),
        -3 | -4 => Some(2),
        _ => None,
    }
}

impl Windows {
    fn related(&self, img: &mut Image, hwnd: u64, cmd: u32) -> Result<u64> {
        let group = |w: &Window| {
            if w.style & WS_CHILD != 0 || w.parent == HWND_MESSAGE {
                w.parent
            } else {
                0
            }
        };
        let parent = if hwnd == DESKTOP_HWND && cmd == 5 {
            0
        } else {
            let Some(w) = self.items.get(&hwnd) else {
                return bad(img, 1400);
            };
            match cmd {
                4 => return Ok(if w.style & WS_CHILD == 0 { w.parent } else { 0 }),
                5 => hwnd,
                6 => {
                    return Ok(self
                        .z_order
                        .iter()
                        .rev()
                        .find(|h| {
                            let v = &self.items[h];
                            v.parent == hwnd && v.style & (WS_CHILD | WS_DISABLED) == 0
                        })
                        .copied()
                        .unwrap_or(hwnd));
                }
                0..=3 => group(w),
                _ => return bad(img, 1429),
            }
        };
        let mut siblings = self
            .z_order
            .iter()
            .rev()
            .copied()
            .filter(|h| group(&self.items[h]) == parent);
        Ok(match cmd {
            0 | 5 => siblings.next(),
            1 => siblings.next_back(),
            2 => siblings.skip_while(|h| *h != hwnd).nth(1),
            _ => siblings.rev().skip_while(|h| *h != hwnd).nth(1),
        }
        .unwrap_or(0))
    }

    pub(in crate::win) fn desktop_api(
        &mut self,
        op: &str,
        cpu: &Cpu,
        img: &mut Image,
    ) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        match op {
            "GetWindow" => self.related(img, a, b as u32),
            "GetTopWindow" => self.related(img, if a == 0 { DESKTOP_HWND } else { a }, 5),
            "SetParent" => {
                if !self.items.contains_key(&a)
                    || !matches!(b, 0 | HWND_MESSAGE) && !self.is_window(b)
                {
                    return bad(img, 1400);
                }
                if a == b || self.child_of(b, a) {
                    return bad(img, 87);
                }
                let screen = self.surface_rect(a);
                let origin = self.surface_rect(b).unwrap_or_default();
                let w = self.items.get_mut(&a).unwrap();
                if w.style & WS_CHILD != 0
                    && let Some(mut rect) = screen
                {
                    for (i, x) in rect.iter_mut().enumerate() {
                        *x = x.saturating_sub(origin[i % 2]);
                    }
                    w.rect = rect;
                }
                self.stirred.stir();
                let old = std::mem::replace(&mut w.parent, b);
                self.restack(a, 0);
                Ok(if old == 0 { DESKTOP_HWND } else { old })
            }
            "GetMenu" => match self.items.get(&a) {
                Some(w) => Ok(if w.style & WS_CHILD == 0 { w.menu } else { 0 }),
                None => bad(img, 1400),
            },
            "GetClassInfoExW" => {
                let Some(id) = self.atom(img, b, true, a)? else {
                    return bad(img, 1411);
                };
                let cl = &self.classes[&id];
                let Ok(p) = img.writable(c, 80) else {
                    return bad(img, 998);
                };
                img.mem[p..p + 80].fill(0);
                for (off, val) in [
                    (0, 80),
                    (4, cl.style),
                    (16, cl.extra.len() as u32),
                    (20, cl.window_bytes as u32),
                ] {
                    write32(img, c + off, val)?
                }
                for (off, val) in [
                    (8, cl.proc),
                    (24, cl.instance),
                    (32, cl.icon),
                    (40, cl.cursor),
                    (48, cl.brush),
                    (64, b),
                    (72, cl.small),
                ] {
                    img.put64(c + off, val)?
                }
                Ok(1)
            }
            "AllowSetForegroundWindow" => {
                if matches!(a as u32, u32::MAX)
                    || a as u32 == self.child_ids.map_or_else(std::process::id, |ids| ids.0)
                {
                    Ok(1)
                } else {
                    bad(img, 87)
                }
            }
            "SetLayeredWindowAttributes" => {
                let Some(w) = self.items.get_mut(&a) else {
                    return bad(img, 1400);
                };
                if w.ex & 0x80000 == 0 || !matches!(d as u32, 1..=3) {
                    return bad(img, 87);
                }
                w.layered = Some((b as u32, c as u8, d as u32));
                self.stirred.stir();
                w.dirty = true;
                Ok(1)
            }
            "GetLayeredWindowAttributes" => {
                let Some(w) = self.items.get(&a) else {
                    return bad(img, 1400);
                };
                let Some((key, alpha, flags)) = w.layered else {
                    return bad(img, 87);
                };
                if b != 0 {
                    write32(img, b, key)?
                }
                if c != 0 {
                    let p = img.writable(c, 1)?;
                    img.mem[p] = alpha;
                }
                if d != 0 {
                    write32(img, d, flags)?
                }
                Ok(1)
            }
            "FlashWindowEx" => {
                if read32(img, a) != Ok(32) {
                    return bad(img, 87);
                }
                let hwnd = img.read64(a + 8)?;
                let Some(w) = self.items.get_mut(&hwnd) else {
                    return bad(img, 1400);
                };
                let flags = read32(img, a + 16)?;
                if flags & !15 != 0 {
                    return bad(img, 87);
                }
                w.flashing = flags != 0;
                Ok((self.active == hwnd) as u64)
            }
            "DragDetect" => {
                if !self.is_window(a) {
                    return bad(img, 1400);
                }
                let x = self.point[0].abs_diff(b as i32);
                let y = self.point[1].abs_diff((b >> 32) as i32);
                Ok((self.key_state(img.tid, 1, false) & 0x8000 != 0 && (x >= 4 || y >= 4)) as u64)
            }
            "DragAcceptFiles" => {
                let Some(w) = self.items.get_mut(&a) else {
                    return bad(img, 1400);
                };
                if b as u32 != 0 {
                    w.ex |= 16
                } else {
                    w.ex &= !16
                }
                Ok(0)
            }
            "EnableThemeDialogTexture" => {
                let Some(w) = self.items.get_mut(&a) else {
                    return Ok(0x80070578);
                };
                if b as u32 & !15 != 0 {
                    return Ok(0x80070057);
                }
                w.theme = b as u32;
                Ok(0)
            }
            "IsThemeDialogTextureEnabled" => {
                Ok(self.items.get(&a).is_some_and(|w| w.theme & 3 == 2) as u64)
            }
            "GetDlgItem"
            | "CheckDlgButton"
            | "IsDlgButtonChecked"
            | "SetDlgItemTextA"
            | "SetDlgItemTextW"
            | "SendDlgItemMessageW" => {
                if !self.is_window(a) {
                    return bad(img, 1400);
                }
                let Some(id) = self.z_order.iter().rev().copied().find(|id| {
                    let w = &self.items[id];
                    w.style & WS_CHILD != 0 && w.parent == a && w.menu as u32 == b as u32
                }) else {
                    return bad(img, 1421);
                };
                let w = self.items.get_mut(&id).unwrap();
                match op {
                    "GetDlgItem" => Ok(id),
                    "CheckDlgButton" => {
                        w.checked = (c as u32).min(2);
                        Ok(1)
                    }
                    "IsDlgButtonChecked" => Ok(w.checked as u64),
                    "SendDlgItemMessageW" => {
                        if w.tid != img.tid {
                            return bad(img, 50);
                        }
                        let args = [id, c as u32 as u64, d, stack(img, cpu, 5)?];
                        self.pending = Some(Callback::Dispatch {
                            call: Call { proc: w.proc, args },
                            out: None,
                        });
                        Ok(0)
                    }
                    _ => {
                        w.title = if c == 0 {
                            String::new()
                        } else {
                            string(img, c, op.ends_with('W'))?
                        };
                        self.stirred.stir();
                        w.dirty = true;
                        Ok(1)
                    }
                }
            }
            "DialogBoxParamW" | "DialogBoxIndirectParamW" => {
                let err = if c != 0 && !self.is_window(c) {
                    1400
                } else if !proc_valid(img, d) {
                    87
                } else if op == "DialogBoxParamW" && !resources::dialog(img, a, b) {
                    1814
                } else if op == "DialogBoxIndirectParamW" && img.offset(b, 18).is_err() {
                    998
                } else {
                    50
                };
                set_error(img, err)?;
                Ok(u64::MAX)
            }
            "EndDialog" => bad(img, if self.is_window(a) { 1413 } else { 1400 }),
            // Only install callbacks that can run on the calling queue.
            "SetWindowsHookExW" => {
                if !(-1..=14).contains(&(a as i32)) {
                    return bad(img, 1426);
                }
                if !proc_valid(img, b) {
                    return bad(img, 1427);
                }
                if a as i32 != 3
                    || d as u32 != img.tid
                    || self.get_message_hooks.contains_key(&img.teb)
                {
                    return bad(img, 50);
                }
                let Some(next) = self.hook_serial.checked_add(1) else {
                    return bad(img, 8);
                };
                self.hook_serial = next;
                let hook = 0x4700_0000 + next as u64;
                self.get_message_hooks.insert(img.teb, (hook, b));
                Ok(hook)
            }
            "UnhookWindowsHookEx" => {
                if !self
                    .get_message_hooks
                    .get(&img.teb)
                    .is_some_and(|&(hook, _)| hook == a)
                {
                    return bad(img, 1404);
                }
                self.get_message_hooks.remove(&img.teb);
                Ok(1)
            }
            "CallNextHookEx" => Ok(0),
            "GetPointerType" if a as u32 == 1 && b != 0 => {
                write32(img, b, 4)?;
                Ok(1)
            }
            "GetPointerType"
            | "GetPointerPenInfo"
            | "GetPointerPenInfoHistory"
            | "GetPointerTouchInfo"
            | "GetPointerTouchInfoHistory" => bad(img, 87),
            "GetTouchInputInfo" | "CloseTouchInputHandle" | "EnableNonClientDpiScaling" => {
                bad(img, 120)
            }
            "SetProcessDpiAwareness" => {
                if a as u32 > 2 {
                    return Ok(0x80070057);
                }
                if self.dpi.is_some() {
                    return Ok(0x80070005);
                }
                self.dpi = Some(!(a as u32 as u64));
                Ok(0)
            }
            "GetProcessDpiAwareness" => {
                if !matches!(a, 0 | u64::MAX) || b == 0 {
                    return Ok(0x80070057);
                }
                write32(img, b, awareness(self.dpi.unwrap_or(u64::MAX)).unwrap_or(0))?;
                Ok(0)
            }
            "GetDpiForMonitor" => {
                if b as u32 > 2 {
                    return Ok(0x800700a0);
                }
                if a != DISPLAY_MONITOR {
                    return Ok(0x800705b5);
                }
                if c == 0 || d == 0 || img.writable(c, 4).is_err() || img.writable(d, 4).is_err() {
                    return Ok(0x800701e7);
                }
                write32(img, c, 96)?;
                write32(img, d, 96)?;
                Ok(0)
            }
            "GetThreadDpiAwarenessContext" | "SetThreadDpiAwarenessContext" => {
                let old = self
                    .thread_dpi
                    .get(&img.teb)
                    .copied()
                    .or(self.dpi)
                    .unwrap_or(u64::MAX);
                if op.starts_with("Set") {
                    if awareness(a).is_none() {
                        return bad(img, 87);
                    }
                    self.thread_dpi.insert(img.teb, a);
                }
                Ok(old)
            }
            "IsValidDpiAwarenessContext" => Ok(awareness(a).is_some() as u64),
            "GetAwarenessFromDpiAwarenessContext" => Ok(awareness(a).unwrap_or(u32::MAX) as u64),
            "AreDpiAwarenessContextsEqual" => Ok((a == b && awareness(a).is_some()) as u64),
            "ChangeDisplaySettingsExW" => {
                if a != 0 && !string(img, a, true)?.eq_ignore_ascii_case(display::DEVICE) {
                    return Ok(0xfffffffe);
                }
                // CDS_TEST and CDS_FULLSCREEN
                if c as u32 & !6 != 0 || stack(img, cpu, 5)? != 0 {
                    return Ok(0xfffffffb);
                }
                if b == 0 {
                    return Ok(0);
                }
                if img.offset(b, 188).is_err() || read32(img, b + 68)? & 0xffff < 188 {
                    return Ok(0xfffffffb);
                }
                let fields = read32(img, b + 72)?;
                for (flag, off, expected) in [
                    (0x40000, 168, 32),
                    (0x80000, 172, DESKTOP_MODE.width),
                    (0x100000, 176, DESKTOP_MODE.height),
                    (0x400000, 184, DESKTOP_MODE.hz),
                ] {
                    if fields & flag != 0 && read32(img, b + off)? != expected {
                        return Ok(0xfffffffe);
                    }
                }
                Ok(0)
            }
            _ => bad(img, 87),
        }
    }
}

// TASKDIALOGCONFIG and TASKDIALOG_BUTTON are packed even on x64.
pub(in crate::win) fn task_dialog(img: &mut Image, cpu: &Cpu) -> Result<u64> {
    const INVALID: u64 = 0x80070057;
    let [p, button, radio, checked] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
    if read32(img, p) != Ok(160) || img.offset(p, 160).is_err() {
        return Ok(INVALID);
    }
    let flags = read32(img, p + 20)?;
    let buttons = read32(img, p + 24)?;
    let count = read32(img, p + 60)? as usize;
    let list = img.read64(p + 64)?;
    if count > 1024 || count != 0 && img.offset(list, count * 12).is_err() {
        return Ok(INVALID);
    }
    let mut cancel = buttons & 8 != 0 || flags & 8 != 0;
    for i in 0..count {
        cancel |= read32(img, list + 12 * i as u64)? == 2;
    }
    let choice = if cancel {
        2
    } else if buttons & 4 != 0 {
        7
    } else if buttons & 32 != 0 {
        8
    } else if count == 0 && buttons <= 1 {
        1
    } else {
        return Ok(0x80070032);
    };
    let values = [
        (button, choice),
        (radio, read32(img, p + 88)?),
        (checked, u32::from(flags & 0x100 != 0)),
    ];
    if values
        .iter()
        .any(|&(out, _)| out != 0 && img.writable(out, 4).is_err())
    {
        return Ok(0x80004003);
    }
    for (out, value) in values {
        if out != 0 {
            write32(img, out, value)?
        }
    }
    Ok(0)
}
