use super::c_void;
use crate::win::load::frame::{Frames, Stamp};

pub(in crate::win) const ALLOW_TEARING: u32 = 0x800;
const PRESENT_ALLOW_TEARING: u32 = 0x200;

pub(in crate::win) fn local() -> bool {
    unsafe { black_gpu_local() != 0 }
}

pub(in crate::win) fn valid(interval: u32, flags: u32, chain_flags: u32) -> bool {
    match flags {
        0 | 1 => interval <= 4, // normal or DXGI_PRESENT_TEST
        PRESENT_ALLOW_TEARING => interval == 0 && chain_flags & ALLOW_TEARING != 0,
        _ => false,
    }
}

unsafe extern "C" {
    fn black_gpu_local() -> i32;
    fn black_gpu_take_wait_ns(raw: *mut c_void) -> u64;
    #[cfg(target_os = "android")]
    fn black_gpu_present_policy(raw: *mut c_void, interval: u32, flags: u32);
    #[cfg(target_os = "android")]
    fn black_gpu_present_stats(
        raw: *mut c_void,
        ns: *mut u64,
        capacity: u32,
        dropped: *mut u64,
    ) -> i32;
}

const SPAN: u64 = 16;

#[derive(Default)]
pub(in crate::win) struct Meter {
    enabled: bool,
    draws: u64,
    cpu_ns: Option<u64>,
}

pub(in crate::win) struct Sample {
    cpu: Option<u64>,
    wait: u64,
    dropped: Option<u64>,
    display: Vec<u64>,
}

impl Sample {
    pub(in crate::win) fn report<const API: u8>(self, frames: &mut Frames<API>) {
        frames.display(self.cpu, Some(self.wait), self.dropped, &self.display);
    }
}

impl Meter {
    pub(in crate::win) fn enable(&mut self, enabled: bool) {
        self.enabled = enabled;
        self.cpu_ns = Some(0);
    }

    #[inline]
    pub(in crate::win) fn start(&self) -> Option<Stamp> {
        self.enabled.then(Stamp::now)
    }

    #[inline]
    pub(in crate::win) fn charge(&mut self, start: Option<Stamp>) {
        self.add(start, 1);
    }

    // A thread's CPU clock is a system call, which costs more than recording
    // a typical draw. Of the calls that come by the thousand, time one in
    // SPAN, spread evenly without following the game's own call pattern.
    #[inline]
    pub(in crate::win) fn start_draw(&mut self) -> Option<Stamp> {
        if !self.enabled {
            return None;
        }
        self.draws = self.draws.wrapping_add(0x9e37_79b9_7f4a_7c15);
        (self.draws < u64::MAX / SPAN).then(Stamp::now)
    }

    #[inline]
    pub(in crate::win) fn charge_draw(&mut self, start: Option<Stamp>) {
        self.add(start, SPAN);
    }

    #[inline]
    fn add(&mut self, start: Option<Stamp>, calls: u64) {
        if let Some(start) = start {
            let elapsed = start.cpu_elapsed_ns();
            self.cpu_ns = self.cpu_ns.zip(elapsed).map(|(a, b)| a + b * calls);
        }
    }

    pub(in crate::win) fn publish<const API: u8>(
        &mut self,
        frames: &mut Frames<API>,
        start: Stamp,
        raw: *mut c_void,
    ) {
        if let Some(sample) = self.sample(start, raw) {
            sample.report(frames);
        }
    }

    pub(in crate::win) fn sample(&mut self, start: Stamp, raw: *mut c_void) -> Option<Sample> {
        if !self.enabled {
            return None;
        }
        self.charge(Some(start));
        let cpu = self.cpu_ns.replace(0);
        let gpu_wait = unsafe { black_gpu_take_wait_ns(raw) };
        #[cfg(target_os = "android")]
        {
            let mut times = [0; 16];
            let mut dropped = u64::MAX;
            let count = unsafe {
                black_gpu_present_stats(raw, times.as_mut_ptr(), times.len() as u32, &mut dropped)
            };
            if let Some(ns) = times.get(..count as usize) {
                return Some(Sample {
                    cpu,
                    wait: gpu_wait,
                    dropped: (dropped != u64::MAX).then_some(dropped),
                    display: ns.to_vec(),
                });
            }
        }
        Some(Sample {
            cpu,
            wait: gpu_wait,
            dropped: None,
            display: Vec::new(),
        })
    }
}

pub(in crate::win) fn policy(_raw: *mut c_void, _interval: u32, _flags: u32) {
    #[cfg(target_os = "android")]
    unsafe {
        black_gpu_present_policy(_raw, _interval, _flags)
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_meter_times_an_even_share_of_the_draws() {
        let mut meter = Meter::default();
        assert!(meter.start_draw().is_none());
        meter.enable(true);
        // Any stretch of a frame gets its share, whatever its own period is.
        for step in 1..9 {
            let timed = (0..1600 * step)
                .filter(|_| meter.start_draw().is_some())
                .collect::<Vec<_>>();
            let one = timed.iter().filter(|n| *n % step == 0).count();
            assert!((95..=105).contains(&one), "{step} {one}");
        }
    }

    #[test]
    fn tearing_requires_an_unsynchronized_flip_and_opted_in_chain() {
        assert!(valid(0, PRESENT_ALLOW_TEARING, 0x842));
        assert!(!valid(0, PRESENT_ALLOW_TEARING, 0x42));
        assert!(!valid(1, PRESENT_ALLOW_TEARING, ALLOW_TEARING));
        assert!(valid(4, 1, 0));
        assert!(!valid(5, 0, 0));
        assert!(!valid(0, 0x201, ALLOW_TEARING));
    }
}
