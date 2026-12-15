use super::*;

const CONTINUOUS: u32 = 0x8000_0000;
const SYSTEM: u32 = 1;
const DISPLAY: u32 = 2;
const AWAY: u32 = 0x40;

#[derive(Default)]
pub(super) struct Execution(u32);

#[derive(Default)]
pub(super) struct Activity {
    system: u64,
    display: u64,
}

impl Execution {
    pub(super) fn request(&mut self, flags: u32, now: u64, activity: &mut Activity) -> Option<u32> {
        if flags == 0
            || flags & !(SYSTEM | DISPLAY | AWAY | CONTINUOUS) != 0
            || flags & (AWAY | CONTINUOUS) == AWAY
        {
            return None;
        }
        let previous = CONTINUOUS | self.0;
        if flags & CONTINUOUS != 0 {
            self.0 = flags & !CONTINUOUS;
        }
        // Idle timer pulses are guest-wide. Only continuous requests belong to the TEB.
        if flags & SYSTEM != 0 {
            activity.system = now;
        }
        if flags & DISPLAY != 0 {
            activity.display = now;
        }
        Some(previous)
    }
}

pub(super) fn status(image: &mut Image, out: u64) -> Result<u64> {
    let Ok(p) = image.writable(out, 12) else {
        set_error(image, if out == 0 { 87 } else { 998 })?;
        return Ok(0);
    };
    // The guest has no battery telemetry provider or power-saving policy.
    let mut status = [0xff; 12];
    status[3] = 0;
    image.mem[p..p + 12].copy_from_slice(&status);
    Ok(1)
}

#[test]
fn execution_is_per_thread_and_idle_resets_are_independent() {
    let mut a = Execution::default();
    let mut b = Execution::default();
    let mut idle = Activity::default();
    let keep = CONTINUOUS | SYSTEM | AWAY;
    assert_eq!(a.request(keep, 10, &mut idle), Some(CONTINUOUS));
    assert_eq!(a.request(DISPLAY, 12, &mut idle), Some(keep));
    assert_eq!(b.request(SYSTEM, 13, &mut idle), Some(CONTINUOUS));
    for flags in [
        0,
        AWAY,
        AWAY | SYSTEM,
        CONTINUOUS | DISPLAY | 4,
        0xff00_0000,
    ] {
        assert_eq!(a.request(flags, 20, &mut idle), None);
    }
    assert_eq!((idle.system, idle.display), (13, 12));
    assert_eq!(a.request(CONTINUOUS, 21, &mut idle), Some(keep));
    assert_eq!(a.request(SYSTEM, 22, &mut idle), Some(CONTINUOUS));
}

#[test]
fn power_status_is_twelve_bytes_or_no_write() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let out = img.stack - 128;
    img.put64(out + 8, 0).unwrap();
    assert_eq!(status(&mut img, out), Ok(1));
    assert_eq!(img.read64(out), Ok(0xffff_ffff_00ff_ffff));
    assert_eq!(img.read64(out + 8), Ok(0xffff_ffff));
    let base = img.base;
    for (bad, error) in [(0, 87), (base, 998), (u64::MAX - 5, 998)] {
        assert_eq!(status(&mut img, bad), Ok(0));
        assert_eq!(img.read64(img.teb + 0x68).unwrap() as u32, error);
    }
}
