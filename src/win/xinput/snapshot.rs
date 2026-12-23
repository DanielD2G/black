//! Snapshot of the display's XInput slot. Only the dispatcher delivers
//! device notifications and advances the permanent packet number.
use super::{BUTTONS, BlackPad, GUIDE, Slot, System};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering::Acquire},
};

#[derive(Default)]
pub(crate) struct Snapshot {
    revision: Option<Arc<AtomicU64>>,
    seen: u64,
    raw: Option<BlackPad>,
    packet: [u8; 16],
    disabled: bool,
    enabled: bool,
}

impl Snapshot {
    pub(crate) fn prepare(&mut self, sys: &System) {
        let slot = &sys.input.slots[0];
        self.enabled = !sys.guest_debug && slot.source.is_none() && !slot.hidden;
        #[cfg(any(target_os = "android", black_mac_vulkan, test))]
        if sys.load.as_ref().is_some_and(|s| s.replay.is_some()) {
            self.enabled = false;
        }
        if !self.enabled {
            return;
        }
        let epoch = &sys.input.revision;
        if self
            .revision
            .as_ref()
            .is_none_or(|r| !Arc::ptr_eq(r, epoch))
        {
            self.revision = Some(epoch.clone());
        }
        self.seen = epoch.load(Acquire);
        self.raw = slot.raw;
        self.packet = slot.state;
        self.disabled = sys.input.disabled;
    }

    pub(crate) fn read(
        &self,
        index: u32,
        extended: bool,
        frames: impl FnOnce(&mut dyn FnMut(Option<BlackPad>)),
    ) -> Option<Option<[u8; 16]>> {
        if !self.enabled || index != 0 || self.revision.as_ref()?.load(Acquire) != self.seen {
            return None;
        }
        let mut slot = Slot {
            raw: self.raw,
            state: self.packet,
            ..Slot::default()
        };
        let mut hotplug = false;
        frames(&mut |mut pad| {
            if let Some(p) = &mut pad {
                p.buttons &= BUTTONS | GUIDE;
            }
            hotplug |= slot.raw.is_some() != pad.is_some();
            if slot.raw != pad {
                slot.raw = pad;
                slot.publish(self.disabled, false);
            }
        });
        // Flush prior Presents before a connection change, or if Android
        // has a newer input sample that the VM must publish to other APIs.
        if hotplug {
            return None;
        }
        #[cfg(target_os = "android")]
        if let Some(pad) = System::local_sample()
            && pad != slot.raw
        {
            return None;
        }
        if !extended {
            slot.state[5] &= !(GUIDE >> 8) as u8;
        }
        Some(slot.raw.map(|_| slot.state))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn packets_include_each_present_once_and_reject_stale_connections() {
        let image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        sys.guest_debug = false;
        sys.update_pad(0, Some(BlackPad::default()));
        let mut view = Snapshot::default();
        view.prepare(&sys);
        let frames = |emit: &mut dyn FnMut(Option<BlackPad>)| {
            for buttons in [1, 1, GUIDE | 2] {
                emit(Some(BlackPad {
                    buttons,
                    ..Default::default()
                }))
            }
        };
        for extended in [false, true] {
            let bytes = view.read(0, extended, frames).unwrap().unwrap();
            assert_eq!(&bytes[..4], &3u32.to_le_bytes());
            assert_eq!(&bytes[4..6], &[2, if extended { 4 } else { 0 }]);
        }
        assert_eq!(view.read(0, false, |emit| emit(None)), None);
        sys.update_pad(0, None);
        assert_eq!(view.read(0, true, frames), None);
    }
}
