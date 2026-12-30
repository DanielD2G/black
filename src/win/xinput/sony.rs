use super::{BlackPad, GUIDE, Result, Slot, System};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HidBus {
    Usb,
    Bluetooth,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HidMode {
    Native,
    Automatic,
    XInput,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HidPad {
    pub vendor: u16,
    pub product: u16,
    pub version: u16,
    pub bus: HidBus,
    pub mode: HidMode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Layout {
    Black,
    Ds4Usb,
    Ds5Usb,
    Compact,
    Ds4Bt,
    Ds5Bt,
}

impl Layout {
    fn input(device: HidPad, report: &[u8]) -> Option<Self> {
        let dualsense = match (device.vendor, device.product) {
            (0x054c, 0x05c4 | 0x09cc) => false,
            (0x054c, 0x0ce6 | 0x0df2) => true,
            _ => return None,
        };
        let layout = match (device.bus, dualsense, *report.first()?) {
            (HidBus::Usb, false, 1) => Self::Ds4Usb,
            (HidBus::Usb, true, 1) => Self::Ds5Usb,
            (HidBus::Bluetooth, _, 1) => Self::Compact,
            (HidBus::Bluetooth, false, 0x11) => Self::Ds4Bt,
            (HidBus::Bluetooth, true, 0x31) => Self::Ds5Bt,
            _ => return None,
        };
        (report.len() == layout.len()).then_some(layout)
    }

    pub(super) fn len(self) -> usize {
        match self {
            Self::Black => 13,
            Self::Compact => 10,
            Self::Ds4Usb | Self::Ds5Usb => 64,
            Self::Ds4Bt | Self::Ds5Bt => 78,
        }
    }

    pub(super) fn id(self) -> u8 {
        match self {
            Self::Black => 0,
            Self::Ds4Bt => 0x11,
            Self::Ds5Bt => 0x31,
            _ => 1,
        }
    }

    pub(super) fn start(self) -> usize {
        match self {
            Self::Ds4Bt => 3,
            Self::Ds5Bt => 2,
            _ => 1,
        }
    }

    pub(super) fn dualsense(self) -> bool {
        matches!(self, Self::Ds5Usb | Self::Ds5Bt)
    }

    pub(super) fn hat(self) -> usize {
        self.start() + if self.dualsense() { 7 } else { 4 }
    }

    pub(super) fn trigger(self) -> usize {
        self.start() + if self.dualsense() { 4 } else { 7 }
    }

    fn normalize(self, data: &[u8]) -> BlackPad {
        let base = self.start();
        let hat = self.hat();
        let face = data[hat];
        let shoulder = data[hat + 1];
        let mut buttons = direction(face & 15, 0, 7);
        buttons |= u16::from(face & 0x10) << 10; // Square
        buttons |= u16::from(face & 0x60) << 7; // Cross and circle
        buttons |= u16::from(face & 0x80) << 8; // Triangle
        buttons |= u16::from(shoulder & 3) << 8;
        buttons |= u16::from(shoulder & 0x10) << 1;
        buttons |= u16::from(shoulder & 0x20) >> 1;
        buttons |= u16::from(shoulder & 0xc0);
        if data[hat + 2] & 1 != 0 {
            buttons |= GUIDE;
        }
        let axis = |i: usize| ((u16::from(data[base + i]) * 257) ^ 0x8000) as i16;
        BlackPad {
            buttons,
            lx: axis(0),
            ly: !axis(1),
            rx: axis(2),
            ry: !axis(3),
            lt: data[self.trigger()],
            rt: data[self.trigger() + 1],
        }
    }
}

fn direction(value: u8, min: u8, max: u8) -> u16 {
    if max.checked_sub(min) != Some(7) {
        return 0;
    }
    [1, 9, 8, 10, 2, 6, 4, 5]
        .get(usize::from(value.wrapping_sub(min)))
        .copied()
        .unwrap_or(0)
}

pub(super) struct Source {
    pub(super) device: HidPad,
    pub(super) layout: Layout,
    pub(super) bytes: [u8; 78],
    readers: u8,
}

impl Source {
    pub(super) fn report(&self) -> &[u8] {
        &self.bytes[..self.layout.len()]
    }

    pub(super) fn battery(&self) -> Option<[u8; 2]> {
        let at = match self.layout {
            Layout::Ds4Usb | Layout::Ds4Bt => self.layout.start() + 29,
            Layout::Ds5Usb | Layout::Ds5Bt => self.layout.start() + 52,
            _ => return None,
        };
        let level = match self.bytes[at] & 0x0f {
            0 => 0,
            1..=3 => 1,
            4..=7 => 2,
            8..=10 => 3,
            _ => return None,
        };
        let kind = if self.device.bus == HidBus::Usb {
            1
        } else {
            255
        };
        Some([kind, level])
    }
}

impl Slot {
    pub(super) fn layout(&self) -> Layout {
        self.source
            .as_ref()
            .map_or(Layout::Black, |source| source.layout)
    }

    pub(super) fn native_reader(&mut self, index: usize, active: bool, disabled: bool) {
        let Some(source) = self.source.as_mut() else {
            return;
        };
        if source.device.mode != HidMode::Automatic {
            return;
        }
        if active {
            source.readers += 1;
        } else {
            source.readers -= 1;
        }
        self.hidden = source.readers != 0;
        if active {
            if !disabled {
                self.stop(index as u32);
            }
            self.speeds = [0; 2];
        }
    }

    pub(super) fn xinput_id(&self) -> (u16, u16, u16) {
        xinput_profile(self.source.as_ref().map_or(1, |src| src.device.version))
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::win) struct Identity {
    pub(in crate::win) index: usize,
    pub(in crate::win) generation: u32,
    device: Option<HidPad>,
}

// The virtual display pad uses the same Xbox 360 profile as the XInput
// bridge. A zero vendor makes mixed HID/XInput clients treat the companion
// as a separate unknown controller. Keep physical HID identities intact.
fn xinput_profile(version: u16) -> (u16, u16, u16) {
    (0x045e, 0x028e, version)
}

impl Identity {
    pub(in crate::win) fn is_virtual(self) -> bool {
        self.device.is_none()
    }

    pub(in crate::win) fn wireless(self) -> bool {
        self.device.is_some_and(|d| d.bus == HidBus::Bluetooth)
    }

    pub(in crate::win) fn attributes(self) -> (u16, u16, u16) {
        self.device
            .map_or(xinput_profile(1), |d| (d.vendor, d.product, d.version))
    }

    pub(in crate::win) fn product(self) -> &'static str {
        if self.device.is_some() {
            "Wireless Controller"
        } else {
            "Controller (XBOX 360 For Windows)"
        }
    }

    pub(in crate::win) fn manufacturer(self) -> &'static str {
        if self.device.is_some() {
            "Sony"
        } else {
            "Black"
        }
    }

    pub(in crate::win) fn hardware(self) -> String {
        let (vid, pid, _) = self.attributes();
        let mut hw = format!("VID_{vid:04X}&PID_{pid:04X}");
        if self.device.is_none_or(|d| d.mode == HidMode::XInput) {
            use std::fmt::Write;
            write!(hw, "&IG_{:02}", self.index).unwrap();
        }
        hw
    }

    pub(in crate::win) fn instance(self) -> String {
        if self.device.is_some() {
            format!("Black{}-{:08X}", self.index, self.generation)
        } else {
            format!("Black{}", self.index)
        }
    }

    pub(in crate::win) fn path(self) -> String {
        format!(
            r"\\?\HID#{}#{}#{{4d1e55b2-f16f-11cf-88cb-001111000030}}",
            self.hardware(),
            self.instance()
        )
    }
}

impl System {
    pub(in crate::win) fn pad_identity(&self, index: usize) -> Identity {
        let slot = &self.input.slots[index];
        let device = slot.source.as_ref().map(|s| s.device);
        Identity {
            index,
            generation: slot.connection(),
            device,
        }
    }

    pub(crate) fn disconnect_hid_pad(&mut self, index: u32) -> bool {
        self.input
            .slots
            .get(index as usize)
            .is_some_and(|s| s.source.is_some())
            && self.update_pad(index, None)
    }

    pub(crate) fn update_hid_pad(
        &mut self,
        index: u32,
        device: HidPad,
        report: &[u8],
    ) -> Result<bool> {
        let i = index as usize;
        let slot = self.input.slots.get(i).ok_or("HID slot")?;
        let layout = Layout::input(device, report).ok_or("unsupported HID input report")?;
        let same = slot.source.as_ref().is_some_and(|src| src.device == device);
        if same
            && slot
                .source
                .as_ref()
                .is_some_and(|src| src.report() == report)
        {
            return Ok(false);
        }
        if !same && slot.raw.is_some() {
            self.update_pad(index, None);
        }
        self.input
            .revision
            .fetch_add(1, std::sync::atomic::Ordering::Release);
        let pad = layout.normalize(report);
        let slot = &mut self.input.slots[i];
        if !same {
            slot.generation = slot.generation.wrapping_add(1).max(1);
            slot.source = Some(Box::new(Source {
                device,
                layout,
                bytes: [0; 78],
                readers: 0,
            }));
            slot.hidden = device.mode == HidMode::Native;
        }
        let src = slot.source.as_mut().unwrap();
        src.layout = layout;
        src.bytes[..report.len()].copy_from_slice(report);
        if slot.raw != Some(pad) {
            slot.raw = Some(pad);
            slot.publish(self.input.disabled, !same);
        }
        if !same {
            self.notify_interface(i, true);
            self.pad_changed(i, true);
        }
        Ok(true)
    }

    pub(in crate::win) fn hid_identity(&self, index: usize) -> (u16, u16, u16) {
        self.pad_identity(index).attributes()
    }

    pub(in crate::win) fn xinput_identity(&self, index: usize) -> Option<(u16, u16, u16)> {
        let slot = self.input.slots.get(index)?;
        (slot.raw.is_some() && !slot.hidden).then(|| slot.xinput_id())
    }

    pub(in crate::win) fn hid_name(&self, index: usize) -> String {
        self.pad_identity(index).path()
    }
}

#[cfg(test)]
mod tests;
