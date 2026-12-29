use super::{Devices, Endpoint, capture::Loopback, ring::Ring, stream::Output, work};
use crate::win::sync::Parker;
use std::sync::{
    Arc,
    atomic::Ordering::{Acquire, Relaxed},
};
use std::time::Duration;

#[derive(Clone, Copy)]
pub(in crate::win) enum Channel {
    DirectSound,
    XAudio,
}

#[inline]
pub(in crate::win) fn sample(b: &[u8], bytes: usize, float: bool) -> f32 {
    match bytes {
        1 => (f32::from(b[0]) - 128.) * (1. / 128.),
        2 => f32::from(i16::from_le_bytes([b[0], b[1]])) * (1. / 32768.),
        3 => i32::from_le_bytes([0, b[0], b[1], b[2]]) as f32 * (1. / 2147483648.),
        _ if float => f32::from_bits(u32::from_le_bytes(b[..4].try_into().unwrap())),
        _ => u32::from_le_bytes(b[..4].try_into().unwrap()) as i32 as f32 * (1. / 2147483648.),
    }
}

pub(super) struct Sink {
    ep: Endpoint,
    pub(super) ring: Arc<Ring>,
    output: Option<Output>,
    running: bool,
    #[cfg(test)]
    fail_open: bool,
    /// Callbacks at the next report.
    report: u64,
}

impl Sink {
    fn new(ep: Endpoint, native: bool) -> Option<Box<Self>> {
        let frames = (ep.rate as usize).div_ceil(25).next_power_of_two();
        let ring = Arc::new(Ring::new(frames, ep.channels as usize, ep.rate));
        let output = if native {
            Some(Output::open(ep, ring.clone())?)
        } else {
            None
        };
        Some(Box::new(Self {
            ep,
            ring,
            output,
            running: false,
            #[cfg(test)]
            fail_open: false,
            report: 0,
        }))
    }

    pub(super) fn attach(&self, cap: &mut Loopback) {
        if self.running {
            cap.attach(self.ep, &self.ring);
        }
    }
}

impl Devices {
    pub(super) fn xaudio_endpoint(&mut self) -> Option<Endpoint> {
        if let Some(sink) = &self.pcm[Channel::XAudio as usize] {
            return Some(sink.ep);
        }
        // Serial imports bypass prepare_audio. Share a successful discovery
        // with the following voice creation and open_pcm, just like that job.
        let ep = self.endpoint();
        // Consume a negative result only here, when the guest gets it.
        // A later enumeration may then discover a newly connected output.
        self.endpoint = ep.map(Some);
        ep
    }

    pub(in crate::win) fn forget_endpoint(&mut self) {
        self.endpoint = None;
    }

    pub(in crate::win) fn xaudio_format(&mut self) -> Option<(u32, usize)> {
        let ep = self.xaudio_endpoint()?;
        Some((ep.rate, ep.channels as usize))
    }

    pub(in crate::win) fn pcm_device(
        &self,
        channel: Channel,
    ) -> Option<(u32, usize, u32, &'static str)> {
        let ep = self.pcm[channel as usize]
            .as_ref()
            .map(|s| s.ep)
            .or_else(|| self.endpoint())?;
        Some((ep.rate, ep.channels as usize, ep.id, ep.name))
    }

    pub(in crate::win) fn open_pcm(
        &mut self,
        channel: Channel,
        rate: u32,
        channels: usize,
    ) -> bool {
        if let Some(sink) = &self.pcm[channel as usize] {
            #[cfg(test)]
            if sink.fail_open {
                work::test_failed_open(sink.ring.clone());
            }
            return sink.ep.rate == rate
                && sink.ring.channels == channels
                && !sink.ring.lost.load(Acquire);
        }
        let Some(ep) = self
            .endpoint()
            .filter(|e| e.rate == rate && e.channels as usize == channels)
        else {
            return false;
        };
        let slot = &mut self.pcm[channel as usize];
        *slot = Sink::new(ep, true);
        self.wave.changed |= slot.is_some();
        slot.is_some()
    }

    pub(in crate::win) fn pcm_padding(&self, channel: Channel) -> Option<usize> {
        let ring = &self.pcm[channel as usize].as_ref()?.ring;
        (!ring.lost.load(Acquire)).then(|| ring.padding())
    }

    /// How long an output goes on with a pass or more, if it has that much. The
    /// device takes what it wants at once and then nothing for a long time, so its
    /// callback wakes `mixer` instead. Then only a device that stopped needs a look.
    pub(super) fn pcm_spare(
        &self,
        channel: Channel,
        mixer: Option<&Arc<Parker>>,
    ) -> Option<Duration> {
        let sink = self.pcm[channel as usize].as_ref()?;
        let woken = mixer.is_some_and(|mixer| sink.ring.wakes(mixer));
        let rate = sink.ep.rate;
        let spare = self
            .pcm_padding(channel)?
            .checked_sub((rate as usize).div_ceil(100))?;
        Some(if woken {
            Duration::from_millis(100)
        } else {
            Duration::from_micros(spare as u64 * 1_000_000 / u64::from(rate))
        })
    }

    /// Reports from time to time what the device found missing.
    pub(in crate::win) fn report_pcm(&mut self, channel: Channel) {
        let Some(sink) = &mut self.pcm[channel as usize] else {
            return;
        };
        let ring = &sink.ring;
        let callbacks = ring.callbacks.load(Relaxed);
        if callbacks >= sink.report {
            sink.report = callbacks + 256;
            eprintln!(
                "compat mixer channel={} callbacks={callbacks} padding={} underruns={} missing_frames={}",
                channel as usize,
                ring.padding(),
                ring.underruns.load(Relaxed),
                ring.missing.load(Relaxed),
            );
        }
    }

    pub(in crate::win) fn write_pcm(&mut self, channel: Channel, samples: &[f32]) -> bool {
        let Some(sink) = &mut self.pcm[channel as usize] else {
            return false;
        };
        let ring = &sink.ring;
        let frames = samples.len() / ring.channels;
        if ring.lost.load(Acquire)
            || !samples.len().is_multiple_of(ring.channels)
            || frames > ring.capacity() - ring.padding()
        {
            return false;
        }
        if frames == 0 {
            return true;
        }
        self.captures.before_write();
        if work::recording() {
            let ring = ring.clone();
            work::push(move |mix| {
                let out = work::span(mix, 0, frames).as_flattened_mut();
                if matches!(channel, Channel::XAudio) && ring.channels == 1 {
                    for i in 0..frames {
                        out[i] = 0.5 * out[2 * i] + 0.5 * out[2 * i + 1];
                    }
                }
                let out = &mut out[..frames * ring.channels];
                for s in &mut *out {
                    *s = if s.is_finite() { s.clamp(-1., 1.) } else { 0. };
                }
                ring.push_pcm(out);
                mix.clear();
            });
        } else {
            ring.push_pcm(samples);
        }
        if !sink.running {
            if let Some(output) = &sink.output {
                if !self.captures.start_output(sink.ep, output) {
                    ring.lost.store(true, std::sync::atomic::Ordering::Release);
                    return false;
                }
            } else {
                for cap in self.captures.clients.values_mut().filter(|c| c.running) {
                    cap.attach(sink.ep, ring);
                }
            }
            sink.running = true;
        }
        true
    }

    pub(super) fn discard_failed_open(&mut self, channel: Channel) -> bool {
        let failed = self.pcm[channel as usize]
            .take_if(|s| !s.running && s.output.as_ref().is_some_and(Output::failed_open))
            .is_some();
        self.wave.changed |= failed;
        failed
    }

    pub(in crate::win) fn close_pcm(&mut self, channel: Channel) {
        if let Some(sink) = self.pcm[channel as usize].take() {
            if let Some(output) = &sink.output {
                output.stop();
            }
            self.captures.detach(&sink.ring);
            self.wave.changed = true;
        }
    }

    #[cfg(test)]
    pub(in crate::win) fn test_pcm(&mut self, channel: Channel, rate: u32, channels: usize) {
        let ep = Endpoint::new(1, rate, channels as u32, "Test").unwrap();
        self.pcm[channel as usize] = Sink::new(ep, false);
        self.wave.changed = true;
    }

    #[cfg(test)]
    pub(in crate::win) fn test_fail_open(&mut self, channel: Channel) {
        let sink = self.pcm[channel as usize].as_mut().unwrap();
        sink.fail_open = true;
        sink.output = Some(Output::test(sink.ring.clone()));
    }

    #[cfg(test)]
    pub(in crate::win) fn test_pcm_stop(&mut self, channel: Channel) -> impl Fn() -> bool + use<> {
        let sink = self.pcm[channel as usize].as_mut().unwrap();
        self.endpoint = Some(Some(sink.ep));
        let ring = sink.ring.clone();
        // No native handle. A detached stop marks the ring lost when it runs.
        sink.output = Some(Output::test(ring.clone()));
        move || ring.lost.load(Acquire)
    }

    #[cfg(test)]
    pub(in crate::win) fn take_pcm(&self, channel: Channel, frames: usize) -> Vec<f32> {
        let sink = self.pcm[channel as usize].as_ref().unwrap();
        assert!(sink.output.is_none());
        let ring = &sink.ring;
        let start = ring.consumed();
        assert!(frames <= ring.padding());
        ring.fill(&mut vec![
            std::mem::MaybeUninit::uninit();
            frames * ring.channels
        ]);
        let mut out = Vec::with_capacity(frames * ring.channels);
        for frame in ring.played(start, frames) {
            out.extend_from_slice(&frame[..ring.channels]);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering::Release};
    use std::time::Instant;

    fn output(devices: &mut Devices) -> Arc<Ring> {
        devices.test_pcm(Channel::XAudio, 48_000, 1);
        devices.pcm[Channel::XAudio as usize]
            .as_ref()
            .unwrap()
            .ring
            .clone()
    }

    #[test]
    fn only_a_mixer_that_the_device_wakes_sleeps_through_a_pass() {
        let mut devices = Devices::default();
        let ring = output(&mut devices);
        let [mixer, other] = [(); 2].map(|()| Arc::<Parker>::default());
        let spare = |mixer| {
            let spare = devices.pcm_spare(Channel::XAudio, mixer);
            spare.map(|time| time.as_millis())
        };
        assert_eq!(spare(Some(&mixer)), None);
        ring.push(None, 479);
        assert_eq!(spare(Some(&mixer)), None);
        ring.push(None, 481);
        assert_eq!(spare(Some(&mixer)), Some(100));
        assert_eq!(spare(Some(&other)), Some(10));
        assert_eq!(spare(None), Some(10));
        ring.lose();
        assert_eq!(spare(Some(&mixer)), None);
    }

    #[test]
    fn what_the_device_takes_while_the_mixer_falls_asleep_wakes_it() {
        // The device takes one block of each output, and only that one can wake the
        // mixer, which looks a little later every time.
        struct End<'a>(&'a AtomicUsize);
        impl Drop for End<'_> {
            fn drop(&mut self) {
                self.0.store(usize::MAX, Release);
            }
        }
        let mut devices = Devices::default();
        let outputs: Vec<_> = (0..2000).map(|_| output(&mut devices)).collect();
        for ring in &outputs {
            ring.push(None, 480);
        }
        let turn = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            let _end = End(&turn);
            scope.spawn(|| {
                for (i, ring) in outputs.iter().enumerate() {
                    while turn.load(Acquire) <= i {
                        std::hint::spin_loop();
                    }
                    ring.fill(&mut [std::mem::MaybeUninit::uninit(); 96]);
                }
            });
            let mixer = Arc::<Parker>::default();
            for (i, ring) in outputs.iter().enumerate() {
                devices.pcm[Channel::XAudio as usize].as_mut().unwrap().ring = ring.clone();
                turn.store(i + 1, Release);
                for _ in 0..i % 64 {
                    std::hint::spin_loop();
                }
                while let Some(net) = devices.pcm_spare(Channel::XAudio, Some(&mixer)) {
                    let deadline = Instant::now() + 20 * net;
                    mixer.park(Some(deadline));
                    assert!(Instant::now() < deadline, "output {i} did not call");
                }
                assert_eq!(ring.padding(), 384);
            }
        });
    }
}
