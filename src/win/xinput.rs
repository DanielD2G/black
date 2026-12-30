use super::{Cpu, Image, Result, System};
pub(super) mod hid;
mod snapshot;
mod sony;
pub(crate) use snapshot::Snapshot;

pub(in crate::win) use sony::Identity;
pub use sony::{HidBus, HidMode, HidPad};

const BAD_ARGUMENTS: u32 = 160;
const NOT_CONNECTED: u32 = 1167;
const NOT_SUPPORTED: u32 = 50;
const BUTTONS: u16 = 0xf3ff;
const GUIDE: u16 = 0x0400;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
#[repr(C)]
pub(crate) struct BlackPad {
    pub buttons: u16,
    pub lx: i16,
    pub ly: i16,
    pub rx: i16,
    pub ry: i16,
    pub lt: u8,
    pub rt: u8,
}

const _: () = assert!(
    size_of::<BlackPad>() == 12
        && align_of::<BlackPad>() == 2
        && std::mem::offset_of!(BlackPad, lx) == 2
        && std::mem::offset_of!(BlackPad, ry) == 8
        && std::mem::offset_of!(BlackPad, lt) == 10
        && std::mem::offset_of!(BlackPad, rt) == 11
);

impl BlackPad {
    fn wire(self) -> [u8; 12] {
        let [lo, hi] = self.buttons.to_le_bytes();
        let [a, b] = self.lx.to_le_bytes();
        let [c, d] = self.ly.to_le_bytes();
        let [e, f] = self.rx.to_le_bytes();
        let [g, h] = self.ry.to_le_bytes();
        [lo, hi, self.lt, self.rt, a, b, c, d, e, f, g, h]
    }
}

pub(super) const DLLS: [&str; 5] = [
    "xinput1_1.dll",
    "xinput1_2.dll",
    "xinput1_3.dll",
    "xinput1_4.dll",
    "xinput9_1_0.dll",
];

pub(super) fn is_dll(dll: &str) -> bool {
    DLLS.contains(&dll)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Operation {
    State,
    StateEx,
    Set,
    Caps,
    CapsEx,
    Battery,
    Enable,
}

impl Operation {
    #[inline]
    pub(crate) fn parse(import: &str) -> Option<Self> {
        if !import.starts_with("xinput") && !import.starts_with("ext-ms-") {
            return None;
        }
        let (dll, symbol) = import.split_once('!')?;
        Self::lookup(super::api_set_host(dll), symbol)
    }

    pub(super) fn lookup(dll: &str, symbol: &str) -> Option<Self> {
        if !is_dll(dll) {
            return None;
        }
        let modern = matches!(dll, "xinput1_3.dll" | "xinput1_4.dll");
        match symbol {
            "XInputGetState" => Some(Self::State),
            "XInputSetState" => Some(Self::Set),
            "XInputGetCapabilities" => Some(Self::Caps),
            "XInputEnable" if dll != "xinput9_1_0.dll" => Some(Self::Enable),
            "#2" if modern => Some(Self::State),
            "#3" if modern => Some(Self::Set),
            "#4" if modern => Some(Self::Caps),
            "#5" if modern => Some(Self::Enable),
            "#7" | "XInputGetBatteryInformation" if modern => Some(Self::Battery),
            "#108" | "XInputGetCapabilitiesEx" if dll == "xinput1_4.dll" => Some(Self::CapsEx),
            "#100" | "XInputGetStateEx" if modern => Some(Self::StateEx),
            _ => None,
        }
    }
}

pub(crate) type Vibration = fn(index: u32, left: u16, right: u16) -> u32;

/// The motors behind the display, which owns the controller of the player.
#[cfg(all(target_os = "android", not(test)))]
fn display_motor() -> Option<Vibration> {
    unsafe extern "C" {
        fn black_local_vibrates() -> i32;
        fn black_local_vibrate(low: u32, high: u32) -> i32;
    }
    fn vibrate(_: u32, left: u16, right: u16) -> u32 {
        match unsafe { black_local_vibrate(left.into(), right.into()) } {
            0 => 0,
            _ => NOT_CONNECTED,
        }
    }
    (unsafe { black_local_vibrates() } != 0).then_some(vibrate as Vibration)
}

#[cfg(test)]
thread_local! {
    #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
    static DISPLAY_MOTOR: std::cell::Cell<Option<Vibration>> = const { std::cell::Cell::new(None) };
}

#[cfg(any(test, not(target_os = "android")))]
fn display_motor() -> Option<Vibration> {
    #[cfg(test)]
    return DISPLAY_MOTOR.get();
    #[cfg(not(test))]
    None
}

#[derive(Default)]
struct Slot {
    raw: Option<BlackPad>,
    hidden: bool,
    generation: u32,
    source: Option<Box<sony::Source>>,
    state: [u8; 16],
    motor: Option<Vibration>,
    speeds: [u16; 2],
    observed: Option<(u32, u32, u16)>,
    reports: u8,
}

impl Slot {
    fn connection(&self) -> u32 {
        if self.source.is_some() {
            self.generation
        } else {
            0
        }
    }

    fn publish(&mut self, disabled: bool, new_connection: bool) {
        let Some(raw) = self.raw else { return };
        let wire = if disabled { [0; 12] } else { raw.wire() };
        if !new_connection && self.state[4..] == wire {
            return;
        }
        let packet = u32::from_le_bytes(self.state[..4].try_into().unwrap());
        self.state[..4].copy_from_slice(&packet.wrapping_add(1).to_le_bytes());
        self.state[4..].copy_from_slice(&wire);
    }

    #[cold]
    fn report_read(&mut self, index: u32, op: Operation, result: u32) {
        if self.reports >= 8 || !matches!(result, 0 | NOT_CONNECTED) {
            return;
        }
        let (packet, buttons) = if result == 0 {
            let packet = u32::from_le_bytes(self.state[..4].try_into().unwrap());
            let mask = if op == Operation::State {
                BUTTONS
            } else {
                BUTTONS | GUIDE
            };
            (
                packet,
                u16::from_le_bytes([self.state[4], self.state[5]]) & mask,
            )
        } else {
            (0, 0)
        };
        let read = (result, packet, buttons);
        if self.observed != Some(read) {
            self.observed = Some(read);
            self.reports += 1;
            eprintln!(
                "compat XInput read index={index} result={result} packet={packet} buttons={buttons:#x}"
            );
        }
    }

    fn stop(&self, index: u32) {
        if self.speeds != [0; 2]
            && let Some(motor) = self.motor
        {
            motor(index, 0, 0);
        }
    }

    fn capabilities(&self) -> [u8; 20] {
        let rumble = self.motor.is_some();
        let mut caps = [0xff; 20];
        let wireless = self
            .source
            .as_ref()
            .is_some_and(|s| s.device.bus == HidBus::Bluetooth);
        caps[..4].copy_from_slice(&[1, 1, u8::from(rumble) | u8::from(wireless) << 1, 0]);
        caps[4..6].copy_from_slice(&BUTTONS.to_le_bytes());
        if !rumble {
            caps[16..].fill(0);
        }
        caps
    }
}

#[derive(Default)]
pub(super) struct Input {
    revision: std::sync::Arc<std::sync::atomic::AtomicU64>,
    #[cfg(test)]
    pub(super) display_sample: Option<Option<BlackPad>>,
    disabled: bool,
    slots: [Slot; 4],
    hid: hid::Devices,
    pub(super) direct: super::dinput::Devices,
}

impl Drop for Input {
    fn drop(&mut self) {
        if !self.disabled {
            for (index, slot) in self.slots.iter().enumerate() {
                slot.stop(index as u32);
            }
        }
    }
}

impl System {
    // The display owns the shared input page. It can change while the game
    // is paused between Present calls, or disappear before the GPU is freed.
    #[cfg(target_os = "android")]
    pub(super) fn poll_local_pad(&mut self) {
        if let Some(sample) = Self::local_sample() {
            self.update_pad(0, sample);
        }
    }

    #[cfg(target_os = "android")]
    fn local_sample() -> Option<Option<BlackPad>> {
        unsafe extern "C" {
            fn black_local_input(pad: *mut BlackPad) -> i32;
        }
        let mut sample = BlackPad::default();
        let connected = unsafe { black_local_input(&mut sample) };
        (connected >= 0).then_some((connected != 0).then_some(sample))
    }

    /// A worker may have sampled the controller before a newer guest poll.
    /// Check changes against the display before publishing a packet or a
    /// connection event. Without shared input the frame is authoritative.
    #[cfg(any(target_os = "android", black_mac_vulkan, test))]
    pub(super) fn present_pad(&mut self, pad: Option<BlackPad>) {
        #[cfg(any(target_os = "android", test))]
        let pad = if self.input.slots[0].raw != pad {
            #[cfg(test)]
            let live = self.input.display_sample;
            #[cfg(not(test))]
            let live = Self::local_sample();
            live.unwrap_or(pad)
        } else {
            pad
        };
        self.update_pad(0, pad);
    }

    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "entry point for presenter frames")
    )]
    pub(crate) fn update_pad(&mut self, index: u32, pad: Option<BlackPad>) -> bool {
        #[cfg(any(target_os = "android", black_mac_vulkan, test))]
        if index == 0
            && let Some(replay) = self.load.as_ref().and_then(|s| s.replay.as_ref())
        {
            return self.apply_pad(index, Some(replay.pad));
        }
        self.apply_pad(index, pad)
    }

    fn apply_pad(&mut self, index: u32, mut pad: Option<BlackPad>) -> bool {
        if pad.is_some()
            && self
                .input
                .slots
                .get(index as usize)
                .is_some_and(|slot| slot.source.is_some())
        {
            self.apply_pad(index, None);
        }
        let Some(slot) = self.input.slots.get_mut(index as usize) else {
            return false;
        };
        if let Some(pad) = &mut pad {
            pad.buttons &= BUTTONS | GUIDE;
        }
        if slot.raw == pad {
            return false;
        }
        if self.guest_debug
            && (slot.raw.is_some() != pad.is_some()
                || slot.raw.map(|p| p.buttons) != pad.map(|p| p.buttons))
        {
            eprintln!(
                "compat controller slot={index} attached={} buttons={:#x}",
                pad.is_some(),
                pad.map_or(0, |p| p.buttons)
            );
        }
        if pad.is_none() {
            self.device_sets.disconnect_pad(index as usize);
            self.input.hid.disconnect(index as usize);
            self.input.direct.disconnect(index as usize);
            if !self.input.disabled {
                slot.stop(index);
            }
            slot.motor = None;
            slot.speeds = [0; 2];
        }
        let new_connection = slot.raw.is_none();
        if new_connection && index == 0 && slot.motor.is_none() {
            slot.motor = display_motor();
        }
        self.input
            .revision
            .fetch_add(1, std::sync::atomic::Ordering::Release);
        slot.raw = pad;
        slot.publish(self.input.disabled, new_connection);
        if new_connection || pad.is_none() {
            self.notify_interface(index as usize, new_connection);
            self.pad_changed(index as usize, new_connection);
            if pad.is_none() {
                let slot = &mut self.input.slots[index as usize];
                slot.source = None;
                slot.hidden = false;
            }
        }
        true
    }

    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "backends other than the display")
    )]
    pub(crate) fn set_pad_vibration(&mut self, index: u32, motor: Option<Vibration>) -> bool {
        let Some(slot) = self.input.slots.get_mut(index as usize) else {
            return false;
        };
        if !self.input.disabled {
            slot.stop(index);
        }
        slot.speeds = [0; 2];
        slot.motor = motor;
        true
    }

    pub(crate) fn xinput_call(
        &mut self,
        image: &mut Image,
        cpu: &mut Cpu,
        op: Operation,
    ) -> Result<()> {
        let (index, b, c) = if op == Operation::CapsEx {
            (cpu.gpr[2] as u32, cpu.gpr[8], cpu.gpr[9])
        } else {
            (cpu.gpr[1] as u32, cpu.gpr[2], cpu.gpr[8])
        };
        #[cfg(target_os = "android")]
        if index == 0 && !matches!(op, Operation::Enable | Operation::Set) {
            self.poll_local_pad();
        }
        let result = self.input.execute(image, op, index, b, c)?;
        if self.guest_debug
            && matches!(op, Operation::State | Operation::StateEx)
            && let Some(slot) = self.input.slots.get_mut(index as usize)
        {
            slot.report_read(index, op, result);
        }
        cpu.gpr[0] = u64::from(result);
        cpu.gpr[4] += 8;
        Ok(())
    }
}

impl Input {
    pub(super) fn pad(&self, identity: Identity) -> Option<BlackPad> {
        let slot = self.slots.get(identity.index)?;
        slot.raw
            .filter(|_| slot.connection() == identity.generation)
    }

    pub(super) fn vibration(&self, index: usize) -> [u16; 2] {
        self.slots[index].speeds
    }

    pub(super) fn vibrate(&mut self, index: usize, speeds: [u16; 2]) -> u32 {
        let slot = &mut self.slots[index];
        let Some(motor) = slot.motor else {
            return NOT_SUPPORTED;
        };
        if !self.disabled {
            let status = motor(index as u32, speeds[0], speeds[1]);
            if status != 0 {
                return status;
            }
        }
        slot.speeds = speeds;
        0
    }

    fn enable(&mut self, enabled: bool) {
        let disabled = !enabled;
        if self.disabled == disabled {
            return;
        }
        self.revision
            .fetch_add(1, std::sync::atomic::Ordering::Release);
        self.disabled = disabled;
        for (index, slot) in self.slots.iter_mut().enumerate() {
            if slot.raw.is_none() {
                continue;
            }
            slot.publish(self.disabled, false);
            if !slot.hidden
                && let Some(motor) = slot.motor
            {
                let [left, right] = if enabled { slot.speeds } else { [0; 2] };
                motor(index as u32, left, right);
            }
        }
    }

    fn execute(
        &mut self,
        image: &mut Image,
        op: Operation,
        index: u32,
        b: u64,
        c: u64,
    ) -> Result<u32> {
        if op == Operation::Enable {
            self.enable(index != 0);
            return Ok(0);
        }
        let Some(slot) = self.slots.get_mut(index as usize) else {
            return Ok(BAD_ARGUMENTS);
        };
        let invalid = match op {
            Operation::Caps | Operation::CapsEx => c == 0 || b as u32 > 1,
            Operation::Battery => c == 0 || b as u8 > 1,
            _ => b == 0,
        };
        if invalid {
            return Ok(BAD_ARGUMENTS);
        }
        if slot.raw.is_none() || slot.hidden {
            return Ok(NOT_CONNECTED);
        }
        match op {
            Operation::State | Operation::StateEx => {
                let p = image.writable(b, 16)?;
                image.mem[p..p + 16].copy_from_slice(&slot.state);
                if op == Operation::State {
                    image.mem[p + 5] &= !(GUIDE >> 8) as u8;
                }
            }
            Operation::Caps | Operation::CapsEx => {
                let extended = op == Operation::CapsEx;
                let p = image.writable(c, if extended { 32 } else { 20 })?;
                image.mem[p..p + 20].copy_from_slice(&slot.capabilities());
                if extended {
                    let (vid, pid, version) = slot.xinput_id();
                    let ext = &mut image.mem[p + 20..p + 32];
                    ext[..2].copy_from_slice(&vid.to_le_bytes());
                    ext[2..4].copy_from_slice(&pid.to_le_bytes());
                    ext[4..6].copy_from_slice(&version.to_le_bytes());
                    ext[6..].fill(0);
                }
            }
            Operation::Battery => {
                let Some(info) = slot
                    .source
                    .as_ref()
                    .filter(|_| b as u8 == 0)
                    .and_then(|s| s.battery())
                else {
                    return Ok(NOT_SUPPORTED);
                };
                let p = image.writable(c, 2)?;
                image.mem[p..p + 2].copy_from_slice(&info);
            }
            Operation::Set => {
                if slot.motor.is_none() {
                    return Ok(NOT_SUPPORTED);
                }
                let p = image.offset(b, 4)?;
                let [a, b, c, d] = image.mem[p..p + 4].try_into().unwrap();
                let speeds = [u16::from_le_bytes([a, b]), u16::from_le_bytes([c, d])];
                return Ok(self.vibrate(index as usize, speeds));
            }
            Operation::Enable => unreachable!(),
        }
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Operation::*;
    use std::sync::Mutex;

    #[test]
    fn trace_distinguishes_a_guest_read_from_a_connected_pad() {
        let mut slot = Slot::default();
        slot.report_read(0, State, NOT_CONNECTED);
        slot.raw = Some(BlackPad {
            buttons: GUIDE | 0x1000,
            ..Default::default()
        });
        slot.publish(false, true);
        assert_eq!(slot.observed, Some((NOT_CONNECTED, 0, 0)));
        for _ in 0..32 {
            slot.report_read(0, State, 0);
        }
        assert_eq!(slot.observed, Some((0, 1, 0x1000)));
        assert_eq!(slot.reports, 2);
        slot.report_read(0, StateEx, 0);
        assert_eq!(slot.observed, Some((0, 1, 0x1400)));
        for _ in 0..32 {
            slot.report_read(0, State, NOT_CONNECTED);
            slot.report_read(0, State, 0);
        }
        assert_eq!(slot.reports, 8);
    }

    fn setup() -> (Image, System) {
        let image = crate::tests::vm(&[0xc3]).image;
        let system = System::new(&image);
        (image, system)
    }

    #[test]
    fn delayed_frames_respect_live_connections_and_frame_only_input() {
        let (_, mut sys) = setup();
        let pad = Some(BlackPad::default());
        sys.present_pad(pad);
        let packet = sys.input.slots[0].state;
        sys.input.display_sample = Some(pad);
        sys.present_pad(None);
        assert!(sys.input.slots[0].raw.is_some());
        assert_eq!(sys.input.slots[0].state, packet);
        sys.input.display_sample = Some(None);
        sys.present_pad(None);
        sys.present_pad(pad);
        assert!(sys.input.slots[0].raw.is_none());
        sys.input.display_sample = None;
        sys.present_pad(pad);
        assert!(sys.input.slots[0].raw.is_some());
        assert_ne!(sys.input.slots[0].state, packet);
        sys.present_pad(None);
        assert!(sys.input.slots[0].raw.is_none());
    }

    #[test]
    fn wire_layout_packets_and_disconnect() {
        let (mut image, mut sys) = setup();
        let out = image.stack - 257;
        let p = image.offset(out, 16).unwrap();
        image.mem[p - 1..p + 17].fill(0xaa);
        let mut pad = BlackPad {
            buttons: u16::MAX,
            lx: i16::MIN,
            ly: i16::MAX,
            rx: -1,
            ry: 1,
            lt: u8::MAX,
            rt: 0x80,
        };
        assert_eq!(
            sys.input.execute(&mut image, State, 3, out, 0),
            Ok(NOT_CONNECTED)
        );
        assert_eq!(&image.mem[p..p + 16], &[0xaa; 16]);
        assert!(sys.update_pad(3, Some(pad)));
        assert!(!sys.update_pad(3, Some(pad)));
        pad.buttons ^= 0x0800;
        assert!(!sys.update_pad(3, Some(pad)));
        assert_eq!(sys.input.execute(&mut image, State, 3, out, 0), Ok(0));
        assert_eq!(
            &image.mem[p - 1..p + 17],
            &[
                0xaa, 1, 0, 0, 0, 0xff, 0xf3, 0xff, 0x80, 0, 0x80, 0xff, 0x7f, 0xff, 0xff, 1, 0,
                0xaa
            ]
        );
        assert_eq!(sys.input.execute(&mut image, StateEx, 3, out, 0), Ok(0));
        assert_eq!(&image.mem[p..p + 6], &[1, 0, 0, 0, 0xff, 0xf7]);
        assert_eq!(sys.input.execute(&mut image, Enable, 0, 0, 0), Ok(0));
        pad.lx = 1;
        assert!(sys.update_pad(3, Some(pad)));
        assert_eq!(sys.input.execute(&mut image, StateEx, 3, out, 0), Ok(0));
        assert_eq!(image.mem[p], 2);
        assert_eq!(&image.mem[p + 1..p + 16], &[0; 15]);
        sys.input.enable(true);
        sys.input.enable(true);
        assert_eq!(sys.input.execute(&mut image, State, 3, out, 0), Ok(0));
        assert_eq!(image.mem[p], 3);
        assert_eq!(&image.mem[p + 8..p + 10], &[1, 0]);
        assert!(sys.update_pad(3, None));
        assert!(!sys.update_pad(3, None));
        assert_eq!(
            sys.input.execute(&mut image, State, 3, out, 0),
            Ok(NOT_CONNECTED)
        );
        assert_eq!(
            sys.input.execute(&mut image, Caps, 3, 1, out),
            Ok(NOT_CONNECTED)
        );
        assert_eq!(
            sys.input.execute(&mut image, Set, 3, out, 0),
            Ok(NOT_CONNECTED)
        );
        assert!(sys.update_pad(3, Some(pad)));
        assert_eq!(sys.input.execute(&mut image, State, 3, out, 0), Ok(0));
        assert_eq!(image.mem[p], 4);
        sys.input.slots[3].state[..4].fill(0xff);
        assert!(sys.update_pad(3, Some(BlackPad::default())));
        assert_eq!(sys.input.slots[3].state, [0; 16]);
    }

    #[test]
    fn capabilities_rumble_stop_resume_and_errors() {
        static COMMANDS: Mutex<Vec<[u16; 3]>> = Mutex::new(Vec::new());
        let (mut image, mut sys) = setup();
        let out = image.stack - 65;
        let p = image.offset(out, 20).unwrap();
        sys.update_pad(0, Some(BlackPad::default()));
        assert_eq!(sys.input.execute(&mut image, Caps, 0, 1, out), Ok(0));
        assert_eq!(&image.mem[p..p + 6], &[1, 1, 0, 0, 0xff, 0xf3]);
        assert_eq!(&image.mem[p + 6..p + 16], &[0xff; 10]);
        assert_eq!(&image.mem[p + 16..p + 20], &[0; 4]);
        assert_eq!(
            sys.input.execute(&mut image, Set, 0, out, 0),
            Ok(NOT_SUPPORTED)
        );
        assert!(sys.set_pad_vibration(
            0,
            Some(|i, l, r| {
                if l == 7 {
                    return 31;
                }
                COMMANDS.lock().unwrap().push([i as u16, l, r]);
                0
            })
        ));
        assert_eq!(sys.input.execute(&mut image, Caps, 0, 0, out), Ok(0));
        assert_eq!(&image.mem[p..p + 4], &[1, 1, 1, 0]);
        assert_eq!(&image.mem[p + 16..p + 20], &[0xff; 4]);
        image.mem[p..p + 4].copy_from_slice(&[1, 2, 0xff, 0xff]);
        assert_eq!(sys.input.execute(&mut image, Set, 0, out, 0), Ok(0));
        sys.input.enable(false);
        image.mem[p..p + 4].copy_from_slice(&[2, 1, 8, 0]);
        assert_eq!(sys.input.execute(&mut image, Set, 0, out, 0), Ok(0));
        assert_eq!(COMMANDS.lock().unwrap().len(), 2);
        sys.input.enable(true);
        image.mem[p..p + 4].copy_from_slice(&[7, 0, 1, 0]);
        assert_eq!(sys.input.execute(&mut image, Set, 0, out, 0), Ok(31));
        assert!(sys.update_pad(0, None));
        assert_eq!(
            *COMMANDS.lock().unwrap(),
            [[0, 513, 65535], [0, 0, 0], [0, 258, 8], [0, 0, 0]]
        );
    }

    #[test]
    fn the_first_controller_gets_the_motors_of_the_display() {
        static COMMANDS: Mutex<Vec<[u16; 2]>> = Mutex::new(Vec::new());
        fn motor(_: u32, left: u16, right: u16) -> u32 {
            COMMANDS.lock().unwrap().push([left, right]);
            0
        }
        let (mut image, mut sys) = setup();
        let out = image.stack - 64;
        let p = image.offset(out, 20).unwrap();
        DISPLAY_MOTOR.set(Some(motor));
        for index in [0, 1] {
            sys.update_pad(index, Some(BlackPad::default()));
        }
        DISPLAY_MOTOR.set(None);
        for (index, flags, result) in [(0, 1, 0), (1, 0, NOT_SUPPORTED)] {
            assert_eq!(sys.input.execute(&mut image, Caps, index, 1, out), Ok(0));
            assert_eq!(image.mem[p + 2], flags);
            image.mem[p..p + 4].copy_from_slice(&[0, 0x80, 0, 0x40]);
            assert_eq!(
                sys.input.execute(&mut image, Set, index, out, 0),
                Ok(result)
            );
        }
        // It stops when the controller goes, and the next display may have no motors.
        sys.update_pad(0, None);
        sys.update_pad(0, Some(BlackPad::default()));
        assert_eq!(
            sys.input.execute(&mut image, Set, 0, out, 0),
            Ok(NOT_SUPPORTED)
        );
        assert_eq!(*COMMANDS.lock().unwrap(), [[0x8000, 0x4000], [0, 0]]);
    }

    #[test]
    fn validates_indices_exports_bounds_and_code_writes() {
        let (mut image, mut sys) = setup();
        let valid = image.stack - 64;
        let end = image.base + image.main_len as u64;
        assert_eq!(Operation::parse("xinput1_3.dll!#100"), Some(StateEx));
        assert_eq!(
            Operation::parse("xinput1_4.dll!XInputGetStateEx"),
            Some(StateEx)
        );
        assert_eq!(Operation::parse("xinput9_1_0.dll!#100"), None);
        assert_eq!(Operation::parse("xinput1_4.dll!#101"), None);
        assert_eq!(Operation::parse("other.dll!XInputGetState"), None);
        assert!(!sys.update_pad(4, Some(BlackPad::default())));
        assert!(!sys.set_pad_vibration(u32::MAX, None));
        for (op, index, b, c) in [
            (State, 4, valid, 0),
            (StateEx, 0, 0, 0),
            (Caps, 0, 2, valid),
            (Caps, 0, 0, 0),
            (Set, u32::MAX, valid, 0),
        ] {
            assert_eq!(
                sys.input.execute(&mut image, op, index, b, c),
                Ok(BAD_ARGUMENTS)
            );
        }
        sys.update_pad(0, Some(BlackPad::default()));
        assert_eq!(sys.input.execute(&mut image, State, 0, end - 16, 0), Ok(0));
        assert!(
            sys.input
                .execute(&mut image, State, 0, end - 15, 0)
                .is_err()
        );
        assert!(sys.input.execute(&mut image, Caps, 0, 0, end - 19).is_err());
        let mut cpu = Cpu::default();
        cpu.gpr[4] = valid;
        cpu.gpr[2] = valid;
        assert_eq!(sys.xinput_call(&mut image, &mut cpu, State), Ok(()));
        assert_eq!(cpu.gpr[4], valid + 8);
        assert_eq!(cpu.gpr[0], 0);
        image.permissions[0] = 4;
        cpu.gpr[2] = image.entry - 16;
        assert_eq!(sys.xinput_call(&mut image, &mut cpu, State), Ok(()));
        cpu.gpr[2] += 1;
        assert_eq!(sys.xinput_call(&mut image, &mut cpu, State), Ok(()));
        cpu.gpr[2] = 0;
        cpu.gpr[8] = image.entry;
        assert_eq!(sys.xinput_call(&mut image, &mut cpu, Caps), Ok(()));
        let executable = sys
            .virtual_alloc(&mut image, 0, 4096, 0x3000, 0x40)
            .unwrap();
        cpu.gpr[2] = executable;
        assert_eq!(sys.xinput_call(&mut image, &mut cpu, State), Ok(()));
    }
}
