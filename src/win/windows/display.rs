use super::*;
use crate::win::glance::{Desk, Pane};
use std::sync::atomic::Ordering::SeqCst;

pub(super) const DEVICE: &str = r"\\.\DISPLAY1";

pub(super) fn read_rect(img: &Image, p: u64) -> Result<[i32; 4]> {
    let start = img.offset(p, 16)?;
    Ok(std::array::from_fn(|i| {
        i32::from_le_bytes(
            img.mem[start + i * 4..start + i * 4 + 4]
                .try_into()
                .unwrap(),
        )
    }))
}

pub(super) fn write_rect(img: &mut Image, p: u64, rect: [i32; 4]) -> Result<()> {
    let start = img.writable(p, 16)?;
    for (chunk, n) in img.mem[start..start + 16]
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(rect)
    {
        *chunk = n.to_le_bytes();
    }
    Ok(())
}

fn point(v: u64) -> [i32; 2] {
    [v as i32, (v >> 32) as i32]
}
pub(super) fn pack(v: [i32; 2]) -> u64 {
    v[0] as u32 as u64 | ((v[1] as u64) << 32)
}
fn overlap(a: [i32; 4], b: [i32; 4]) -> [i32; 4] {
    [
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ]
}
pub(super) fn intersection(a: [i32; 4], b: [i32; 4]) -> Option<[i32; 4]> {
    let rect = overlap(a, b);
    (rect[0] < rect[2] && rect[1] < rect[3]).then_some(rect)
}
pub(super) fn in_rect(rect: [i32; 4], p: [i32; 2]) -> bool {
    rect[0] <= p[0] && p[0] < rect[2] && rect[1] <= p[1] && p[1] < rect[3]
}
pub(in crate::win) fn metric(index: u32) -> u64 {
    match index {
        0 | 16 | 61 | 78 => DESKTOP_MODE.width as u64,
        1 | 17 | 62 | 79 => DESKTOP_MODE.height as u64,
        2 | 3 | 9 | 10 | 20 | 21 => 17,
        4 | 15 => 23,
        5 | 6 | 19 | 22 | 40 | 63 | 67 | 80 => 1,
        7 | 8 | 32 | 33 | 36 | 37 | 68 | 69 => 4,
        11..=14 => 32,
        23 => 0,
        28 => 112,
        29 => 27,
        30 | 31 => 18,
        43 => 3,
        49 | 50 => 16,
        _ => 0,
    }
}

#[test]
fn pointer_devices_excludes_emulated_mouse() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut windows = Windows::default();
    let mut cpu = Cpu::default();
    let op = "GetPointerDevices";
    assert_eq!(windows.display(op, &cpu, &mut img).unwrap(), 0);
    cpu.gpr[1] = img.stack - 16;
    img.put64(cpu.gpr[1], u64::MAX).unwrap();
    assert_eq!(windows.display(op, &cpu, &mut img).unwrap(), 1);
    assert_eq!(img.read64(cpu.gpr[1]).unwrap(), 0xffffffff00000000);
}

#[derive(Default)]
pub(super) struct KeyboardAccess {
    filter: [u8; 20],
    sticky: [u8; 4],
    toggle: [u8; 4],
}

impl KeyboardAccess {
    fn parameter(&mut self, img: &mut Image, action: u32, size: u32, ptr: u64) -> Result<u64> {
        let value: &mut [u8] = match action & !1 {
            0x32 => &mut self.filter,
            0x34 => &mut self.toggle,
            0x3a => &mut self.sticky,
            _ => return bad(img, 87),
        };
        let total = value.len() + 4;
        if ptr == 0 || size != 0 && size as usize != total {
            return bad(img, 87);
        }
        let Ok(cb_size) = read32(img, ptr) else {
            return bad(img, 998);
        };
        if cb_size as usize != total {
            return bad(img, 87);
        }
        if action & 1 == 0 {
            let Ok(pos) = img.writable(ptr, total) else {
                return bad(img, 998);
            };
            img.mem[pos + 4..pos + total].copy_from_slice(value);
        } else {
            let Ok(pos) = img.offset(ptr, total) else {
                return bad(img, 998);
            };
            value.copy_from_slice(&img.mem[pos + 4..pos + total]);
        }
        Ok(1)
    }
}

#[test]
fn keyboard_settings_are_local_and_rejected_updates_do_not_change_them() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut first = Windows::default();
    let mut second = Windows::default();
    let p = img.stack - 16;
    img.put64(p, (4 << 32) | 8).unwrap();
    let mut call = |w: &mut Windows, action, ptr| {
        w.keyboard_access
            .parameter(&mut img, action, 8, ptr)
            .unwrap()
    };
    assert_eq!(call(&mut first, 0x3b, p), 1);
    assert_eq!(call(&mut first, 0x3b, 1), 0);
    assert_eq!(call(&mut first, 0x3a, 1), 0);
    assert_eq!(call(&mut second, 0x3a, p), 1);
    assert_eq!(img.read64(p).unwrap(), 8);
    assert_eq!(first.keyboard_access.parameter(&mut img, 0x3a, 8, p), Ok(1));
    assert_eq!(img.read64(p).unwrap(), (4 << 32) | 8);
}

impl Windows {
    pub(in crate::win) fn move_cursor(&mut self, [x, y]: [i32; 2]) {
        let [left, top, right, bottom] = self.clip.unwrap_or_else(desktop);
        // ClipCursor permits a zero-length axis, fixing the cursor at its origin.
        self.point = [x.min(right - 1).max(left), y.min(bottom - 1).max(top)];
    }

    pub(in crate::win) fn set_dwm_attribute(&self, cpu: &Cpu, img: &Image) -> u64 {
        const NC_RENDERING_POLICY: u32 = 2;
        if self.surface_rect(cpu.gpr[1]).is_none() {
            return 0x80070578;
        }
        if cpu.gpr[2] as u32 != NC_RENDERING_POLICY || cpu.gpr[9] as u32 != 4 {
            return 0x80070057;
        }
        // Black surfaces are borderless. Forced non-client composition is unavailable.
        match read32(img, cpu.gpr[8]) {
            Ok(0 | 1) => 0,
            Ok(2) => 0x80263001,
            Ok(_) => 0x80070057,
            Err(_) => 0x80004003,
        }
    }

    pub(in crate::win) fn dwm_attribute(&self, cpu: &Cpu, img: &mut Image) -> u64 {
        const NC_RENDERING_ENABLED: u32 = 1;
        const CAPTION_BUTTON_BOUNDS: u32 = 5;
        const EXTENDED_FRAME_BOUNDS: u32 = 9;
        const CLOAKED: u32 = 14;
        let Some(rect) = self.surface_rect(cpu.gpr[1]) else {
            return 0x80070578; // HRESULT_FROM_WIN32(ERROR_INVALID_WINDOW_HANDLE)
        };
        let out = cpu.gpr[8];
        // Black surfaces have no non-client decoration or compositor cloaking.
        let result = match (cpu.gpr[2] as u32, cpu.gpr[9] as u32) {
            (EXTENDED_FRAME_BOUNDS, 16) => write_rect(img, out, rect),
            (CAPTION_BUTTON_BOUNDS, 16) => write_rect(img, out, [0; 4]),
            (NC_RENDERING_ENABLED | CLOAKED, 4) => write32(img, out, 0),
            _ => return 0x80070057,
        };
        if result.is_err() { 0x80004003 } else { 0 }
    }

    fn rect(&self, hwnd: u64) -> Option<[i32; 4]> {
        if hwnd == DESKTOP_HWND {
            return Some(desktop());
        }
        self.screen_rect(self.items.get(&hwnd)?)
    }

    fn panes(&self) -> impl Iterator<Item = Pane> {
        (self.items.iter()).filter_map(|(&hwnd, item)| {
            Some(Pane {
                hwnd,
                outline: self.screen_rect(item)?,
                size: self.surface_rect(hwnd).map(dims),
                style: item.style,
                extended: item.ex,
                data: item.userdata,
            })
        })
    }

    /// Whether this is still how everything looks.
    pub(in crate::win) fn shown_in(&self, desk: Option<&Desk>) -> bool {
        desk.is_some_and(|d| d.point == self.point && self.panes().eq(d.windows.iter().copied()))
    }

    pub(in crate::win) fn desk(&self, most: usize) -> Option<Desk> {
        (self.items.len() <= most).then(|| Desk {
            windows: self.panes().collect(),
            point: self.point,
        })
    }

    pub(in crate::win) fn position(
        &mut self,
        img: &mut Image,
        hwnd: u64,
        rect: [i32; 4],
        flags: u32,
    ) -> Result<u64> {
        let Some(item) = self.items.get_mut(&hwnd) else {
            return bad(img, 1400);
        };
        self.stirred.stir();
        let before = item.rect;
        let [x, y] = if flags & 2 != 0 {
            [before[0], before[1]]
        } else {
            [rect[0], rect[1]]
        };
        let [w, h] = if flags & 1 != 0 {
            dims(before)
        } else {
            dims(rect)
        };
        item.rect = area(x, y, w, h);
        let mut out = vec![];
        if [x, y] != [before[0], before[1]] {
            out.push([hwnd, 3, 0, pair(x, y)]);
        }
        if [w, h] != dims(before) {
            item.dirty = flags & 8 == 0;
            out.push([hwnd, 5, 0, pair(w, h)]);
        }
        let visible = item.style & WS_VISIBLE != 0;
        if flags & 0x40 != 0 && !visible {
            item.style |= WS_VISIBLE;
            item.dirty = true;
            out.push([hwnd, 0x18, 1, 0]);
        } else if flags & 0x80 != 0 && visible {
            item.style &= !WS_VISIBLE;
            out.push([hwnd, 0x18, 0, 0]);
        }
        if flags & 0x10 == 0 && item.style & WS_VISIBLE != 0 && item.can_autoactivate() {
            self.activate(hwnd, &mut out);
        }
        self.notify(out);
        Ok(1)
    }

    fn dc(&mut self, hwnd: u64) -> Option<u64> {
        if hwnd != 0 && !self.is_window(hwnd) {
            return None;
        }
        self.gdi.window_dc(hwnd)
    }

    fn mode(&self, img: &mut Image, ptr: u64, wide: bool, mode: DesktopMode) -> Result<u64> {
        let size = if wide { 220 } else { 156 };
        let off = if wide { 64 } else { 32 };
        let p = img.writable(ptr, size)?;
        let buf = &mut img.mem[p..p + size];
        let cap = u16::from_le_bytes(buf[off + 4..off + 6].try_into().unwrap());
        if usize::from(cap) < size {
            return bad(img, 87);
        }
        buf.fill(0);
        buf[off..off + 2].copy_from_slice(&0x401u16.to_le_bytes());
        buf[off + 4..off + 6].copy_from_slice(&(size as u16).to_le_bytes());
        buf[off + 8..off + 12].copy_from_slice(&0x5c0020u32.to_le_bytes());
        let at = size - 52;
        for (i, v) in [32, mode.width, mode.height, 0, mode.hz]
            .into_iter()
            .enumerate()
        {
            buf[at + 4 * i..at + 4 * i + 4].copy_from_slice(&v.to_le_bytes());
        }
        output(img, ptr, 32, DEVICE, wide)?;
        Ok(1)
    }

    pub(super) fn display(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let wide = op.ends_with('W');
        match op {
            "GetSystemMetrics" => Ok(metric(a as u32)),
            "GetSystemMetricsForDpi" => {
                let n = metric(a as u32);
                Ok(match a as u32 {
                    2..=15 | 18..=21 | 28..=33 | 36 | 37 | 49 | 50 | 68 | 69 => {
                        (n * u64::from(b as u32) + 48) / 96
                    }
                    _ => n,
                })
            }
            "GetDpiForWindow" => Ok(if self.is_window(a) { 96 } else { 0 }),
            "SetProcessDPIAware" | "SetProcessDpiAwarenessContext" => {
                if op == "SetProcessDpiAwarenessContext" && !(-5..=-1).contains(&(a as i64)) {
                    return bad(img, 87);
                }
                if self.dpi.is_some() {
                    return bad(img, 5);
                }
                self.dpi = Some(if op == "SetProcessDPIAware" {
                    u64::MAX - 1
                } else {
                    a
                });
                Ok(1)
            }
            "IsProcessDPIAware" => Ok(matches!(self.dpi.map(|x| x as i64), Some(-4..=-2)) as u64),
            // No window of Black ever turns into a ghost of itself.
            "DisableProcessWindowsGhosting" => Ok(0),
            "GetDoubleClickTime" => Ok(500),
            "GetCaretBlinkTime" => Ok(530),
            "EnumDisplayMonitors" => {
                if !proc_valid(img, c) {
                    return bad(img, 87);
                }
                let screen = desktop();
                let rect = if b == 0 {
                    Some(screen)
                } else {
                    intersection(screen, read_rect(img, b)?)
                };
                if let Some(rect) = rect {
                    let p = temp(cpu.gpr[4])?;
                    write_rect(img, p, rect)?;
                    self.pending = Some(Callback::Enumerate(vec![Call {
                        proc: c,
                        args: [DISPLAY_MONITOR, a, p, d],
                    }]));
                }
                Ok(1)
            }
            "MonitorFromWindow" | "MonitorFromPoint" | "MonitorFromRect" => {
                let hit = match op {
                    "MonitorFromWindow" => self
                        .rect(a)
                        .is_some_and(|r| intersection(r, desktop()).is_some()),
                    "MonitorFromPoint" => in_rect(desktop(), point(a)),
                    _ => intersection(desktop(), read_rect(img, a)?).is_some(),
                };
                Ok(if hit || b as u32 != 0 {
                    DISPLAY_MONITOR
                } else {
                    0
                })
            }
            "GetMonitorInfoA" | "GetMonitorInfoW" => {
                if a != DISPLAY_MONITOR {
                    return bad(img, 1461);
                }
                let n = read32(img, b)?;
                if n != 40 && n != if wide { 104 } else { 72 } {
                    return bad(img, 87);
                }
                img.writable(b, n as usize)?;
                write_rect(img, b + 4, desktop())?;
                write_rect(img, b + 20, desktop())?;
                write32(img, b + 36, 1)?;
                if n > 40 {
                    output(img, b + 40, 32, DEVICE, wide)?;
                }
                Ok(1)
            }
            "EnumDisplayDevicesA" | "EnumDisplayDevicesW" => {
                if b as u32 != 0 {
                    return Ok(0);
                }
                if a != 0 && !string(img, a, wide)?.eq_ignore_ascii_case(DEVICE) {
                    return Ok(0);
                }
                let n = if wide { 840 } else { 424 };
                if read32(img, c)? < n {
                    return bad(img, 87);
                }
                let p = img.writable(c, n as usize)?;
                img.mem[p + 4..p + n as usize].fill(0);
                let step = if wide { 2 } else { 1 };
                output(
                    img,
                    c + 4,
                    32,
                    if a == 0 {
                        DEVICE
                    } else {
                        r"\\.\DISPLAY1\Monitor0"
                    },
                    wide,
                )?;
                output(
                    img,
                    c + 4 + 32 * step,
                    128,
                    if a == 0 {
                        "Black Display Adapter"
                    } else {
                        "Black Display"
                    },
                    wide,
                )?;
                write32(img, c + 4 + 160 * step, if a == 0 { 5 } else { 3 })?;
                Ok(1)
            }
            "EnumDisplaySettingsA"
            | "EnumDisplaySettingsW"
            | "EnumDisplaySettingsExA"
            | "EnumDisplaySettingsExW" => {
                let mode = match b as u32 {
                    0xffffffff | 0xfffffffe => Some(&*DESKTOP_MODE),
                    index => DISPLAY_MODES.get(index as usize),
                };
                let Some(&mode) = mode else { return Ok(0) };
                if a != 0 && !string(img, a, wide)?.eq_ignore_ascii_case(DEVICE) {
                    return Ok(0);
                }
                self.mode(img, c, wide, mode)
            }
            "GetClientRect" | "GetWindowRect" => {
                let Some(rect) = self.rect(a) else {
                    return bad(img, 1400);
                };
                let out = if op == "GetClientRect" {
                    let Some((w, h)) = self.surface(a) else {
                        return bad(img, 1400);
                    };
                    area(0, 0, w as i32, h as i32)
                } else {
                    rect
                };
                write_rect(img, b, out)?;
                Ok(1)
            }
            "GetWindowPlacement" => {
                let Some(item) = self.items.get(&a) else {
                    return bad(img, 1400);
                };
                if read32(img, b)? != 44 {
                    return bad(img, 87);
                }
                let p = img.writable(b, 44)?;
                img.mem[p + 4..p + 44].fill(0);
                let cmd = if item.style & WS_MINIMIZE != 0 {
                    2
                } else if item.style & WS_MAXIMIZE != 0 {
                    3
                } else {
                    1
                };
                write32(img, b + 8, cmd)?;
                write_rect(img, b + 28, item.rect)?;
                Ok(1)
            }
            "SetWindowPlacement" => {
                img.offset(b, 44)?;
                if read32(img, b)? != 44 {
                    return bad(img, 87);
                }
                let rect = read_rect(img, b + 28)?;
                let cmd = read32(img, b + 8)?;
                self.position(img, a, rect, if cmd == 0 { 0x80 } else { 0x40 })
            }
            "SetWindowPos" | "MoveWindow" => {
                let (rect, flags) = if op == "SetWindowPos" {
                    (
                        area(
                            c as i32,
                            d as i32,
                            stack(img, cpu, 5)? as i32,
                            stack(img, cpu, 6)? as i32,
                        ),
                        stack(img, cpu, 7)? as u32,
                    )
                } else {
                    (
                        area(b as i32, c as i32, d as i32, stack(img, cpu, 5)? as i32),
                        if stack(img, cpu, 6)? as u32 == 0 {
                            0x18
                        } else {
                            0x10
                        },
                    )
                };
                let result = self.position(img, a, rect, flags)?;
                if result != 0 && op == "SetWindowPos" && flags & 4 == 0 {
                    self.restack(a, b);
                }
                Ok(result)
            }
            "AdjustWindowRect" | "AdjustWindowRectEx" | "AdjustWindowRectExForDpi" => {
                // The Android surface has no non-client borders.
                img.writable(a, 16)?;
                Ok(1)
            }
            "ScreenToClient"
            | "ClientToScreen"
            | "LogicalToPhysicalPoint"
            | "PhysicalToLogicalPoint" => {
                let Some(rect) = self.rect(a) else {
                    return bad(img, 1400);
                };
                let mut v = point(img.read64(b)?);
                for i in 0..2 {
                    v[i] = match op {
                        "ScreenToClient" => v[i].wrapping_sub(rect[i]),
                        "ClientToScreen" => v[i].wrapping_add(rect[i]),
                        _ => v[i],
                    };
                }
                img.put64(b, pack(v))?;
                Ok(1)
            }
            "CopyRect" | "IntersectRect" | "OffsetRect" | "PtInRect" => {
                let rect = read_rect(
                    img,
                    if matches!(op, "CopyRect" | "IntersectRect") {
                        b
                    } else {
                        a
                    },
                )?;
                if op == "PtInRect" {
                    return Ok(in_rect(rect, point(b)) as u64);
                }
                let value = match op {
                    "IntersectRect" => intersection(rect, read_rect(img, c)?),
                    "OffsetRect" => Some(std::array::from_fn(|i| {
                        rect[i].wrapping_add(if i % 2 == 0 { b as i32 } else { c as i32 })
                    })),
                    _ => Some(rect),
                };
                write_rect(img, a, value.unwrap_or([0; 4]))?;
                Ok(value.is_some() as u64)
            }
            "InvalidateRect" | "ValidateRect" | "GetUpdateRect" | "UpdateWindow" => {
                let Some(item) = self.items.get_mut(&a) else {
                    return bad(img, 1400);
                };
                match op {
                    "InvalidateRect" => {
                        self.stirred.stir();
                        item.dirty = true;
                    }
                    "ValidateRect" => item.dirty = false,
                    "GetUpdateRect" => {
                        let [w, h] = dims(item.rect);
                        if b != 0 {
                            write_rect(img, b, if item.dirty { area(0, 0, w, h) } else { [0; 4] })?;
                        }
                        return Ok(item.dirty as u64);
                    }
                    _ if item.dirty => self.notify(vec![[a, 0xf, 0, 0]]),
                    _ => (),
                }
                Ok(1)
            }
            "BeginPaint" => {
                let Some(dc) = self.dc(a) else {
                    return bad(img, 1400);
                };
                let Some(item) = self.items.get_mut(&a) else {
                    self.gdi.release(a, dc);
                    return bad(img, 1400);
                };
                let [w, h] = dims(item.rect);
                let p = img.writable(b, 72)?;
                img.mem[p..p + 72].fill(0);
                img.put64(b, dc)?;
                if item.dirty {
                    write_rect(img, b + 12, area(0, 0, w, h))?;
                }
                item.dirty = false;
                Ok(dc)
            }
            "CreateDCW" | "CreateDCA" => {
                for ptr in [a, b].into_iter().filter(|p| *p != 0) {
                    let s = string(img, ptr, wide)?;
                    if !(s.is_empty()
                        || s.eq_ignore_ascii_case("DISPLAY")
                        || s.eq_ignore_ascii_case(DEVICE))
                    {
                        return bad(img, 1801);
                    }
                }
                if a == 0 && b == 0 || d != 0 {
                    return bad(img, 87);
                }
                Ok(self.gdi.display_dc().unwrap_or(0))
            }
            "GetDeviceCaps" => {
                if !self.gdi.has_dc(a) {
                    return bad(img, 6);
                }
                Ok(match b as u32 {
                    0 => 0x400,
                    2 => 1,
                    4 => 508,
                    6 => 286,
                    8 | 118 => DESKTOP_MODE.width as u64,
                    10 | 117 => DESKTOP_MODE.height as u64,
                    12 => 32,
                    14 => 1,
                    16 | 18 | 24 => u32::MAX as u64,
                    88 | 90 => 96,
                    108 => 24,
                    116 => DESKTOP_MODE.hz as u64,
                    _ => 0,
                })
            }
            "WindowFromDC" => Ok(self.gdi.window_from_dc(a).unwrap_or(0)),
            "GetDC" | "GetWindowDC" => Ok(self.dc(a).unwrap_or(0)),
            "ReleaseDC" | "EndPaint" => {
                let dc = if op == "EndPaint" { img.read64(b)? } else { b };
                Ok(self.gdi.release(a, dc) as u64)
            }
            "LoadCursorA" | "LoadCursorW" | "LoadIconA" | "LoadIconW" => {
                if a != 0 || !(32512..=32651).contains(&b) {
                    return bad(img, 1814);
                }
                Ok(if op.starts_with("LoadIcon") {
                    0x00dd0000 + b
                } else {
                    0x00de0000 + b
                })
            }
            "LoadCursorFromFileW" => bad(img, 1814),
            "DestroyIcon" | "DestroyCursor" | "CreateIconFromResource" => {
                self.icons.call(op, cpu, img)
            }
            "CopyImage" if b as u32 != 0 => self.icons.call(op, cpu, img),
            "SetCursor" => Ok(self.cursor.swap(a, SeqCst)),
            "GetCursor" => Ok(self.cursor.load(SeqCst)),
            "ShowCursor" => {
                self.cursor_count =
                    self.cursor_count
                        .saturating_add(if a as u32 != 0 { 1 } else { -1 });
                Ok(self.cursor_count as u32 as u64)
            }
            "GetCursorPos" | "GetPhysicalCursorPos" => {
                img.put64(a, pack(self.point))?;
                Ok(1)
            }
            "GetCursorInfo" => {
                if read32(img, a)? != 24 {
                    return bad(img, 87);
                }
                img.writable(a, 24)?;
                let cursor = self.cursor.load(SeqCst);
                write32(img, a + 4, (self.cursor_count >= 0 && cursor != 0) as u32)?;
                img.put64(a + 8, cursor)?;
                img.put64(a + 16, pack(self.point))?;
                Ok(1)
            }
            "GetClipCursor" => {
                if a == 0 {
                    return Ok(0);
                }
                if write_rect(img, a, self.clip.unwrap_or_else(desktop)).is_err() {
                    return bad(img, 998);
                }
                Ok(1)
            }
            "ClipCursor" => {
                self.clip = if a == 0 {
                    None
                } else {
                    let Ok(rect) = read_rect(img, a) else {
                        return bad(img, 998);
                    };
                    if rect[0] > rect[2] || rect[1] > rect[3] {
                        return bad(img, 5);
                    }
                    let clip = overlap(desktop(), rect);
                    (clip[0] <= clip[2] && clip[1] <= clip[3]).then_some(clip)
                };
                self.move_cursor(self.point);
                Ok(1)
            }
            "SetCursorPos" | "SetPhysicalCursorPos" => {
                self.move_cursor([a as i32, b as i32]);
                Ok(1)
            }
            "UnregisterDeviceNotification" => {
                if self.notifications.remove(&a).is_none() {
                    return bad(img, 6);
                }
                Ok(1)
            }
            "RegisterRawInputDevices" => {
                let n = b as u32 as usize;
                if c as u32 != 16 || !(1..=128).contains(&n) {
                    return bad(img, 87);
                }
                if img.offset(a, n * 16).is_err() {
                    return bad(img, 998);
                }
                let mut devices = self.raw_devices.clone();
                for i in 0..n {
                    let p = a + i as u64 * 16;
                    let key = img.read64(p)?;
                    let flags = (key >> 32) as u32;
                    let handle = img.read64(p + 8)?;
                    if flags & 1 != 0 {
                        if handle != 0 {
                            return bad(img, 87);
                        }
                        devices.remove(&(key as u32));
                    } else {
                        if handle != 0 && !self.is_window(handle)
                            || flags & 0x1100 != 0 && handle == 0
                            || devices.len() >= 256 && !devices.contains_key(&(key as u32))
                        {
                            return bad(img, 87);
                        }
                        devices.insert(key as u32, (flags, handle));
                    }
                }
                self.raw_devices = devices;
                Ok(1)
            }
            "GetPointerDevices" => {
                if a == 0 {
                    return bad(img, 87);
                }
                write32(img, a, 0)?;
                Ok(1)
            }
            "SystemParametersInfoW" | "SystemParametersInfoA" if a as u32 == 0x30 => {
                write_rect(img, c, desktop())?;
                Ok(1)
            }
            "SystemParametersInfoW" | "SystemParametersInfoA" => {
                self.keyboard_access.parameter(img, a as u32, b as u32, c)
            }
            "SystemParametersInfoForDpi" => {
                let dpi = stack(img, cpu, 5)? as u32;
                dpi_parameters(img, a as u32, c, dpi)
            }
            _ => self.gdi_dispatch(op, cpu, img),
        }
    }
}

// The metrics below are in logical pixels at 96 dpi. LOGFONTW is 92 bytes.
fn dpi_parameters(img: &mut Image, action: u32, out: u64, dpi: u32) -> Result<u64> {
    if out == 0 || dpi == 0 || dpi > 65535 {
        return bad(img, 87);
    }
    let size = match action {
        0x1f => 92,
        0x29 => match read32(img, out) {
            Ok(n @ (500 | 504)) => n as usize,
            _ => return bad(img, 87),
        },
        0x2d if read32(img, out) == Ok(108) => 108,
        _ => return bad(img, 87),
    };
    let Ok(i) = img.writable(out, size) else {
        return bad(img, 998);
    };
    let buf = &mut img.mem[i..i + size];
    buf.fill(0);
    let scale = |n: u32| ((n * dpi + 48) / 96) as i32;
    let fonts: &[usize] = match action {
        0x1f => &[0],
        0x29 => {
            buf[..4].copy_from_slice(&(size as u32).to_le_bytes());
            for (offset, n) in [
                (4, 1),
                (8, 17),
                (12, 17),
                (16, 18),
                (20, 23),
                (116, 16),
                (120, 18),
                (216, 18),
                (220, 23),
            ] {
                buf[offset..offset + 4].copy_from_slice(&scale(n).to_le_bytes());
            }
            &[24, 124, 224, 316, 408]
        }
        _ => {
            buf[..4].copy_from_slice(&108u32.to_le_bytes());
            buf[4..8].copy_from_slice(&scale(75).to_le_bytes());
            buf[8..12].copy_from_slice(&scale(75).to_le_bytes());
            buf[12] = 1;
            &[16]
        }
    };
    for &off in fonts {
        buf[off..off + 4].copy_from_slice(&(-scale(12)).to_le_bytes());
        buf[off + 16..off + 20].copy_from_slice(&400u32.to_le_bytes());
        for (dst, ch) in buf[off + 28..off + 92]
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip("System".encode_utf16())
        {
            *dst = ch.to_le_bytes()
        }
    }
    Ok(1)
}
