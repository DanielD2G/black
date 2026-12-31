use super::*;

const ANY: u32 = 0x00ffff00;
const OPTIONAL: u32 = 0x80000000;
const POV: u32 = 0x10;

#[derive(Clone, Copy)]
pub(super) struct Axis {
    pub min: i32,
    pub max: i32,
    pub dead: u32,
    pub saturation: u32,
}

impl Default for Axis {
    fn default() -> Self {
        Self {
            min: 0,
            max: 65535,
            dead: 0,
            saturation: 10000,
        }
    }
}

impl Axis {
    fn scale(self, sample: u16) -> i32 {
        let mut value = i64::from(sample);
        if self.dead != 0 || self.saturation != 10000 {
            let delta = value - 32768;
            let end = if delta < 0 { 32768 } else { 32767 };
            let start = end * i64::from(self.dead) / 10000;
            let stop = end * i64::from(self.saturation) / 10000;
            value = if delta.abs() <= start {
                32768
            } else if delta.abs() >= stop {
                32768 + end * delta.signum()
            } else {
                32768 + delta.signum() * (delta.abs() - start) * end / (stop - start)
            };
        }
        let span = i64::from(self.max) - i64::from(self.min);
        (i64::from(self.min) + (value * span + 32767) / 65535) as i32
    }
}

pub(super) struct Format {
    offsets: [Option<usize>; OBJECTS],
    state: Vec<u8>,
    previous: Option<BlackPad>,
}

impl Format {
    pub(super) fn parse(img: &Image, ptr: u64) -> DiResult<Self> {
        let header = read(img, ptr, 32)?;
        if word(header, 0) != 32 || word(header, 4) != 24 {
            return Err(INVALID);
        }
        match word(header, 8) {
            0 | 1 => (),
            2 => return Err(UNSUPPORTED),
            _ => return Err(INVALID),
        }
        let size = word(header, 12) as usize;
        let count = word(header, 16) as usize;
        if !(1..=65536).contains(&size) || !(1..=1024).contains(&count) {
            return Err(INVALID);
        }
        let array = u64::from_le_bytes(header[24..32].try_into().unwrap());
        let mut offsets = [None; OBJECTS];
        let mut state = vec![0; size];
        for obj in read(img, array, count * 24)?.as_chunks::<24>().0 {
            let guid = u64::from_le_bytes(obj[..8].try_into().unwrap());
            let guid = if guid == 0 {
                None
            } else {
                Some(guid_at(img, guid)?)
            };
            let offset = word(obj, 8) as usize;
            let kind = word(obj, 12);
            let aspect = word(obj, 16) & 0xf00;
            let width = match kind & 0xff {
                1..=3 | POV => 4,
                4 | 8 | 12 => 1,
                _ => return Err(INVALID),
            };
            if offset + width > size {
                return Err(INVALID);
            }
            let found = (0..OBJECTS).find(|&i| {
                offsets[i].is_none()
                    && kind & object_id(i) & 0xff != 0
                    && (kind & ANY == ANY || kind & ANY == object_id(i) & ANY)
                    && kind & !(OPTIONAL | 0xffffff) == 0
                    && matches!(aspect, 0 | 0x100)
                    && guid.is_none_or(|id| id == object_guid(i))
            });
            if found.is_none() {
                if kind & OPTIONAL == 0 {
                    return Err(INVALID);
                }
                if kind & 0xff != POV {
                    continue;
                }
            }
            // Optional non-position fields in DIJOYSTATE2 can reuse the slider offsets.
            let dst = &mut state[offset..offset + width];
            if dst.iter().any(|&v| v != 0) {
                return Err(INVALID);
            }
            if let Some(i) = found {
                offsets[i] = Some(offset);
                dst.fill(1);
            } else {
                dst.fill(0xff);
            }
        }
        Ok(Self {
            offsets,
            state,
            previous: None,
        })
    }

    pub(super) fn at_offset(&self, offset: u32) -> Option<usize> {
        self.offsets
            .iter()
            .position(|&p| p == Some(offset as usize))
    }

    pub(super) fn invalidate(&mut self) {
        self.previous = None;
    }

    pub(super) fn poll(&mut self, pad: BlackPad, axes: &[Axis; AXES], virtual_pad: bool) -> &[u8] {
        if self.previous != Some(pad) {
            let report = hid::report(pad);
            let pair = |i| u16::from_le_bytes([report[i], report[i + 1]]);
            let buttons = pair(1);
            // HID lists Rx/Ry before Z, with 8-bit triggers on Z and Rz.
            let mut samples = [
                pair(3),
                pair(5),
                u16::from(report[11]) * 257,
                pair(7),
                pair(9),
                u16::from(report[12]) * 257,
            ];
            if virtual_pad {
                // The legacy XUSB axes are centred with both triggers released.
                let delta = i32::from(pad.lt) - i32::from(pad.rt);
                samples[2] = ((delta + 255) * 257 + 1).div_euclid(2) as u16;
                samples[5] = 32768;
            }
            for (i, axis) in axes.iter().enumerate() {
                if let Some(p) = self.offsets[i] {
                    self.state[p..p + 4].copy_from_slice(&axis.scale(samples[i]).to_le_bytes());
                }
            }
            for (i, &offset) in self.offsets[AXES..].iter().enumerate() {
                if let Some(p) = offset {
                    self.state[p] = ((buttons >> i) as u8 & 1) << 7;
                }
            }
            self.previous = Some(pad);
        }
        &self.state
    }
}

#[test]
fn virtual_xusb_triggers_center_and_cancel_while_hid_keeps_both() {
    let axes = [Axis::default(); AXES];
    let triggers = |virtual_pad, lt, rt| {
        let mut offsets = [None; OBJECTS];
        offsets[2] = Some(0);
        offsets[5] = Some(4);
        let mut fmt = Format {
            offsets,
            state: vec![0; 8],
            previous: None,
        };
        let state = fmt.poll(
            BlackPad {
                lt,
                rt,
                ..BlackPad::default()
            },
            &axes,
            virtual_pad,
        );
        [word(state, 0), word(state, 4)]
    };
    assert_eq!(triggers(true, 0, 0), [32768, 32768]);
    assert_eq!(triggers(true, 255, 255), [32768, 32768]);
    assert_eq!(triggers(true, 255, 0), [65535, 32768]);
    assert_eq!(triggers(true, 0, 255), [0, 32768]);
    assert_eq!(triggers(false, 32, 255), [32 * 257, 65535]);
}
