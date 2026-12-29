// Mac lab only. Measure the interval between the first and last successful Present.
// Receiver timings overlap the guest and must not be added to the guest wall time.
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Profile {
    first: Option<(Instant, u64)>,
    end: Option<(Instant, u64)>,
    pub encode: Duration,
    pub send: Duration,
    pub bytes: usize,
    pub wait: Duration,
    pub execute: Duration,
    pub present: Duration,
    pub draws: usize,
}

fn cpu_us() -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    assert_eq!(
        unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut ts) },
        0
    );
    ts.tv_sec as u64 * 1_000_000 + ts.tv_nsec as u64 / 1000
}

impl Profile {
    pub fn open() -> Option<Box<Self>> {
        (std::env::var("BLACK_LAB_PROFILE11").as_deref() == Ok("1")).then(Box::default)
    }

    pub fn frame(&mut self) {
        let now = (Instant::now(), cpu_us());
        if self.first.is_none() {
            *self = Self {
                first: Some(now),
                ..Self::default()
            };
        } else {
            self.end = Some(now);
        }
    }

    pub fn report(&self, role: &str, count: u32) {
        if let (Some((start, cpu)), Some((end, total))) = (self.first, self.end) {
            eprintln!(
                "profile11 {role} n={} wall_us={} cpu_us={} encode_us={} send_us={} bytes={} wait_us={} execute_us={} present_us={} draws={}",
                count - 1,
                (end - start).as_micros(),
                total - cpu,
                self.encode.as_micros(),
                self.send.as_micros(),
                self.bytes,
                self.wait.as_micros(),
                self.execute.as_micros(),
                self.present.as_micros(),
                self.draws
            );
        }
    }
}
