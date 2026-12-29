//! Snapshot of the display's XInput slot. Only the dispatcher delivers
//! device notifications and advances the permanent packet number.
use super::{BUTTONS, BlackPad, GUIDE, System};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering::Acquire},
};

#[derive(Default)]
pub(crate) struct Snapshot {
    revision: Option<Arc<AtomicU64>>,
    seen: u64,
    /// The slots without a controller.
    empty: [bool; 4],
    raw: Option<BlackPad>,
    packet: [u8; 16],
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
        if *crate::vm::fast::options::POLL {
            self.empty = std::array::from_fn(|i| sys.input.slots[i].raw.is_none());
        }
        self.raw = slot.raw;
        self.packet = slot.state;
    }

    pub(crate) fn read(
        &self,
        index: u32,
        extended: bool,
        frames: impl FnOnce(&mut dyn FnMut(Option<BlackPad>)),
    ) -> Option<Option<[u8; 16]>> {
        if !self.enabled || self.revision.as_ref()?.load(Acquire) != self.seen {
            return None;
        }
        // Only the first controller follows the display. Nothing happens to
        // the others without a new revision.
        if index != 0 {
            return (self.empty.get(index as usize) == Some(&true)).then_some(None);
        }
        // The D3D12 queue can replace one Present with another. Predicting
        // packet + 1 for both makes games skip the second change.
        if !self.unchanged(frames) {
            return None;
        }
        let mut packet = self.packet;
        if !extended {
            packet[5] &= !(GUIDE >> 8) as u8;
        }
        Some(self.raw.map(|_| packet))
    }

    fn unchanged(&self, frames: impl FnOnce(&mut dyn FnMut(Option<BlackPad>))) -> bool {
        // Match the dispatcher's poll, even if the last frame is still in flight.
        #[cfg(target_os = "android")]
        if let Some(pad) = System::local_sample() {
            return pad == self.raw;
        }
        let mut unchanged = true;
        frames(&mut |mut pad| {
            if let Some(p) = &mut pad {
                p.buttons &= BUTTONS | GUIDE;
            }
            unchanged &= pad == self.raw;
        });
        unchanged
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replacing_the_latest_present_cannot_hide_a_stick_release() {
        let image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        sys.guest_debug = false;
        let stick = |lx| {
            Some(BlackPad {
                lx,
                ..Default::default()
            })
        };
        sys.update_pad(0, stick(12000));
        let mut view = Snapshot::default();
        view.prepare(&sys);

        // The D3D12 worker keeps only the latest Present between polls.
        let mut poll = |lx| {
            let pad = stick(lx);
            let bytes = view
                .read(0, false, |emit| emit(pad))
                .unwrap_or_else(|| {
                    sys.update_pad(0, pad);
                    view.prepare(&sys);
                    Some(sys.input.slots[0].state)
                })
                .unwrap();
            assert_eq!(i16::from_le_bytes(bytes[8..10].try_into().unwrap()), lx);
            u32::from_le_bytes(bytes[..4].try_into().unwrap())
        };
        let moving = poll(30000);
        let released = poll(0);
        assert_ne!(moving, released);
        assert_eq!(poll(0), released);
    }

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
        assert_eq!(view.read(0, false, frames), None);
        frames(&mut |pad| {
            sys.update_pad(0, pad);
        });
        view.prepare(&sys);
        for extended in [false, true] {
            let bytes = view.read(0, extended, |_| {}).unwrap().unwrap();
            assert_eq!(&bytes[..4], &3u32.to_le_bytes());
            assert_eq!(&bytes[4..6], &[2, if extended { 4 } else { 0 }]);
        }
        assert_eq!(view.read(0, false, |emit| emit(None)), None);
        sys.update_pad(0, None);
        assert_eq!(view.read(0, true, frames), None);
    }

    #[test]
    fn a_gamepad_that_is_not_there_is_known_until_one_is_connected() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        sys.guest_debug = false;
        let mut threads = crate::vm::fast::Threads::default();
        let out = image.stack - 128;
        let mut both = |sys: &mut System, name: &str, args: [u64; 3]| {
            let name = format!("xinput1_4.dll!{name}");
            let op = super::super::Operation::parse(&name).unwrap();
            let mut cpu = crate::native::Cpu::default();
            cpu.gpr[4] = image.stack;
            for (reg, v) in [1, 2, 8].into_iter().zip(args) {
                cpu.gpr[reg] = v;
            }
            threads.prepare(&mut cpu, sys, &mut image);
            // The snapshot is older than what happens next.
            let mut look = |sys: &mut System| {
                let before = cpu.clone();
                let own = crate::vm::fast::resolve(&name).unwrap()(&mut cpu) == 0;
                let own = own.then_some(cpu.gpr[0]);
                cpu.gpr[0] = before.gpr[0];
                assert_eq!(cpu, before, "{name} {args:?}");
                let mut slow = before;
                sys.xinput_call(&mut image, &mut slow, op).unwrap();
                assert_eq!(own.unwrap_or(slow.gpr[0]), slow.gpr[0], "{name} {args:?}");
                (own, slow.gpr[0])
            };
            let first = look(sys);
            let slot = args[0] as u32;
            let there = (sys.input.slots.get(slot as usize)).is_some_and(|s| s.raw.is_some());
            sys.update_pad(slot, (!there).then(Default::default));
            let second = look(sys);
            sys.update_pad(slot, there.then(Default::default));
            assert!(second.0.is_none() || slot > 3, "{name} {args:?}");
            first
        };
        let state = |index, out| ("XInputGetState", [index, out, 0]);
        let battery = |index, kind, out| ("XInputGetBatteryInformation", [index, kind, out]);
        for index in 1..4 {
            for (name, args) in [
                state(index, out),
                battery(index, 0, out),
                battery(index, 1, 1),
            ] {
                assert_eq!(both(&mut sys, name, args), (Some(1167), 1167));
            }
            for (name, args) in [
                state(index, 0),
                battery(index, 0, 0),
                battery(index, 2, out),
            ] {
                assert_eq!(both(&mut sys, name, args), (None, 160));
            }
        }
        sys.update_pad(2, Some(Default::default()));
        for (name, args) in [state(2, out), battery(2, 0, out)] {
            let (own, slow) = both(&mut sys, name, args);
            assert_eq!((own, slow == 1167), (None, false));
        }
        for (name, args) in [state(4, out), battery(4, 0, out), battery(u64::MAX, 0, out)] {
            assert_eq!(both(&mut sys, name, args), (None, 160));
        }
    }
}
