use super::{Devices, Endpoint, capture::Loopback, ring::Ring, stream::Output, work};
use std::sync::{Arc, atomic::Ordering::Acquire};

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
    ring: Arc<Ring>,
    output: Option<Output>,
    running: bool,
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
        }))
    }

    pub(super) fn attach(&self, cap: &mut Loopback) {
        if self.running {
            cap.attach(self.ep, &self.ring);
        }
    }
}

impl Devices {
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

    /// What an output still has to play before less than a pass is left.
    pub(super) fn pcm_spare(&self, channel: Channel) -> Option<std::time::Duration> {
        let rate = self.pcm[channel as usize].as_ref()?.ep.rate;
        let spare = self
            .pcm_padding(channel)?
            .saturating_sub((rate as usize).div_ceil(100));
        Some(std::time::Duration::from_micros(
            spare as u64 * 1_000_000 / u64::from(rate),
        ))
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
