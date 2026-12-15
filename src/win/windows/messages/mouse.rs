use super::*;

const MOVE: u32 = 1;
const WHEEL: u32 = 0x800;
const HWHEEL: u32 = 0x1000;
const NOCOALESCE: u32 = 0x2000;
const VIRTUALDESK: u32 = 0x4000;
const ABSOLUTE: u32 = 0x8000;

#[derive(Default)]
pub(super) struct MouseInput {
    pub(super) delta: [i32; 2],
    pub(super) data: u32,
    pub(super) flags: u32,
    pub(super) time: u32,
    pub(super) extra: u64,
}

impl MouseInput {
    pub(super) fn read(row: &[u8; 40], now: u32) -> Self {
        let word = |i: usize| u32::from_le_bytes(row[i..i + 4].try_into().unwrap());
        let time = word(24);
        Self {
            delta: [word(8) as i32, word(12) as i32],
            data: word(16),
            flags: word(20),
            time: if time == 0 { now } else { time },
            extra: u64::from_le_bytes(row[32..].try_into().unwrap()),
        }
    }
}

impl Windows {
    pub(in crate::win::windows) fn restack(&mut self, hwnd: u64, after: u64) {
        if hwnd == 0 || hwnd == after || self.z_order.last() == Some(&hwnd) && after == 0 {
            return;
        }
        let Some(index) = self.z_order.iter().position(|&h| h == hwnd) else {
            return;
        };
        let slot = match after {
            0 => self.z_order.len(),
            1 => 0,
            h if matches!(h as i64, -1 | -2) => self.z_order.len(),
            _ => {
                let Some(i) = self.z_order.iter().position(|&h| h == after) else {
                    return;
                };
                i
            }
        };
        self.z_order.remove(index);
        self.z_order.insert(slot - usize::from(index < slot), hwnd);
    }

    pub(super) fn window_at_cursor(&self) -> u64 {
        const TRANSPARENT_LAYER: u32 = 0x80000 | 0x20;
        let mut parent = 0;
        let mut pt = self.point;
        loop {
            let Some((&hwnd, w)) = self.z_order.iter().rev().find_map(|h| {
                let w = &self.items[h];
                let child = w.style & WS_CHILD != 0 && !matches!(w.parent, 0 | DESKTOP_HWND);
                let root = if child { w.parent } else { 0 };
                (root == parent
                    && w.parent != HWND_MESSAGE
                    && !w.destroying
                    && w.style & (WS_VISIBLE | WS_MINIMIZE) == WS_VISIBLE
                    && w.ex & TRANSPARENT_LAYER != TRANSPARENT_LAYER
                    && display::in_rect(w.rect, pt)
                    && self.gdi.in_shape(
                        *h,
                        pt[0].wrapping_sub(w.rect[0]),
                        pt[1].wrapping_sub(w.rect[1]),
                    ))
                .then_some((h, w))
            }) else {
                return parent;
            };
            if w.style & WS_DISABLED != 0 {
                return 0;
            }
            if self.z_order.len() == 1 {
                return hwnd;
            }
            parent = hwnd;
            pt = [pt[0].wrapping_sub(w.rect[0]), pt[1].wrapping_sub(w.rect[1])];
        }
    }

    pub(in crate::win::windows) fn mouse_changed(
        &mut self,
        current: u32,
        old: [i32; 2],
        clock: &Instant,
    ) -> bool {
        self.route_mouse(
            current,
            old,
            &MouseInput {
                flags: MOVE,
                time: clock.elapsed().as_millis() as u32,
                ..MouseInput::default()
            },
        )
    }

    fn route_mouse(&mut self, current: u32, old: [i32; 2], input: &MouseInput) -> bool {
        let hit = self.window_at_cursor();
        let mut wake = false;
        if !self.mouse_leave.is_empty() {
            let mut tracking = std::mem::take(&mut self.mouse_leave);
            tracking.retain(|&tid, &mut hwnd| {
                if hit == hwnd || !self.post_leave(tid, hwnd, input.time) {
                    return true;
                }
                wake |= tid != current;
                false
            });
            self.mouse_leave = tracking;
        }
        let hwnd = if self.capture != 0 && self.surface_rect(self.capture).is_some() {
            self.capture
        } else {
            hit
        };
        let changed = input.flags & MOVE != 0
            && (self.mouse_target.replace(hwnd) != Some(hwnd) || self.point != old);
        let wheel = input.flags & (WHEEL | HWHEEL) != 0 && input.data as u16 != 0;
        if hwnd == 0 || !changed && !wheel || self.no_legacy_mouse() {
            return wake;
        }
        let Some(item) = self.items.get(&hwnd) else {
            return wake;
        };
        let Some([x, y, _, _]) = self.screen_rect(item) else {
            return wake;
        };
        let msg = Message {
            tid: item.tid,
            hwnd,
            wp: (u64::from(self.keys.down(0x10)) << 2) | (u64::from(self.keys.down(0x11)) << 3),
            point: self.point,
            source: Source::Mouse {
                merge: input.flags & NOCOALESCE == 0,
            },
            time: input.time,
            extra: input.extra,
            ..Message::default()
        };
        if changed {
            let lp = pair(self.point[0].wrapping_sub(x), self.point[1].wrapping_sub(y));
            wake |= self.enqueue(Message {
                id: WM_MOUSEMOVE,
                lp,
                ..msg
            }) && msg.tid != current;
        }
        if wheel {
            let id = if input.flags & WHEEL != 0 {
                0x20a
            } else {
                0x20e
            };
            wake |= self.enqueue(Message {
                id,
                lp: pair(self.point[0], self.point[1]),
                wp: msg.wp | (u64::from(input.data as u16) << 16),
                ..msg
            }) && msg.tid != current;
        }
        wake
    }

    pub(super) fn inject_mouse(
        &mut self,
        current: u32,
        input: MouseInput,
    ) -> std::result::Result<bool, u32> {
        if input.flags & !(MOVE | WHEEL | HWHEEL | NOCOALESCE | VIRTUALDESK | ABSOLUTE) != 0 {
            return Err(50);
        }
        if input.flags & (WHEEL | HWHEEL) == WHEEL | HWHEEL {
            return Err(87);
        }
        let wheel = input.flags & (WHEEL | HWHEEL) != 0 && input.data as u16 != 0;
        let moved = input.flags & MOVE != 0;
        if !moved && !wheel {
            return Ok(false);
        }
        let old = self.point;
        let point = if !moved {
            old
        } else if input.flags & ABSOLUTE != 0 {
            let rect = desktop();
            std::array::from_fn(|i| {
                rect[i]
                    + ((i64::from(input.delta[i]) * i64::from(rect[i + 2] - rect[i])) >> 16) as i32
            })
        } else {
            std::array::from_fn(|i| old[i].saturating_add(input.delta[i]))
        };
        let raw = self.raw_target();
        let legacy = if self.no_legacy_mouse() {
            0
        } else {
            usize::from(moved) + usize::from(wheel)
        };
        if self.messages.len() + legacy + usize::from(raw.is_some()) > MAX_MESSAGES {
            return Err(1816);
        }
        if moved {
            self.move_cursor(point);
        }
        let mut wake = false;
        if let Some((hwnd, tid, wp)) = raw {
            let delta = if input.flags & ABSOLUTE != 0 && moved {
                point
            } else {
                input.delta
            };
            let flags = u16::from(input.flags & ABSOLUTE != 0)
                | (u16::from(input.flags & VIRTUALDESK != 0) << 1);
            let buttons = if wheel {
                ((input.flags & (WHEEL | HWHEEL)) >> 1) as u16
            } else {
                0
            };
            let data = if wheel { input.data as u16 } else { 0 };
            self.raw_serial = self.raw_serial.wrapping_add(1).max(1);
            wake = self.enqueue(Message {
                hwnd,
                tid,
                id: raw::WM_INPUT,
                wp,
                lp: self.raw_serial,
                point: self.point,
                time: input.time,
                extra: input.extra as u32 as u64,
                source: Source::Raw(raw::Packet {
                    flags,
                    buttons,
                    data,
                    delta,
                }),
            }) && tid != current;
        }
        Ok(self.route_mouse(current, old, &input) || wake)
    }
}
