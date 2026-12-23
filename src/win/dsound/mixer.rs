use super::*;
use crate::win::audio::{Devices, work};

pub(super) fn gain(millibels: i32) -> f32 {
    if millibels <= -10000 {
        0.
    } else {
        10_f32.powf(millibels as f32 / 2000.)
    }
}

// The callback only consumes PCM. Keep the source rate of each queued block
// so a later SetFrequency cannot move the reported play cursor retroactively.
pub(super) struct Block {
    frames: usize,
    step: u32,
    looping: bool,
}

fn mix_pcm16(src: &[u8], channels: usize, mut at: usize, dst: &mut [f32], gain: [f32; 2]) {
    let [left, right] = gain.map(|v| v / 32768.);
    let mut out = dst.as_chunks_mut::<2>().0;
    let frames = src.len() / (2 * channels);
    while !out.is_empty() {
        let (chunk, tail) = out.split_at_mut(out.len().min(frames - at));
        if channels == 1 {
            for (frame, bytes) in chunk.iter_mut().zip(&src.as_chunks::<2>().0[at..]) {
                let x = f32::from(i16::from_le_bytes(*bytes));
                frame[0] += x * left;
                frame[1] += x * right;
            }
        } else {
            for (frame, &[a, b, c, d]) in chunk.iter_mut().zip(&src.as_chunks::<4>().0[at..]) {
                frame[0] += f32::from(i16::from_le_bytes([a, b])) * left;
                frame[1] += f32::from(i16::from_le_bytes([c, d])) * right;
            }
        }
        out = tail;
        at = 0;
    }
}

type FilterState = (
    std::sync::Arc<std::sync::Mutex<effects::Processor>>,
    [u32; 5],
);
struct Mix {
    format: Format,
    ep: Endpoint,
    gains: [f32; 2],
    step: u32,
    looping: bool,
    filters: Vec<FilterState>,
}

impl Mix {
    fn render<const EFFECTS: bool>(self, src: &[u8], mut phase: u64, dst: &mut [f32]) {
        let Self {
            format,
            ep,
            gains,
            step,
            looping,
            filters,
        } = self;
        let frames = src.len() / format.stride as usize;
        let limit = frames as u64 * ep.rate as u64;
        let n = dst.len() / ep.channels;
        if !EFFECTS
            && ep.channels == 2
            && format.channels <= 2
            && format.bytes == 2
            && step == ep.rate
            && phase.is_multiple_of(u64::from(step))
        {
            mix_pcm16(
                src,
                format.channels,
                (phase / u64::from(step)) as usize,
                &mut dst[..2 * n],
                gains,
            );
        } else {
            let rate = u64::from(ep.rate);
            let inv = 1. / ep.rate as f32;
            let mut effects: Vec<_> = filters
                .iter()
                .map(|(processor, params)| {
                    let mut effect = processor.lock().unwrap();
                    effect.prepare(ep.rate, *params);
                    effect
                })
                .collect();
            for frame in dst.chunks_exact_mut(ep.channels).take(n) {
                let index = (phase / rate) as usize;
                let remainder = phase % rate;
                let mut sample = format.frame(src, index);
                if remainder != 0 {
                    let next = if index + 1 < frames {
                        format.frame(src, index + 1)
                    } else if looping {
                        format.frame(src, 0)
                    } else {
                        [0.; 2]
                    };
                    let t = remainder as f32 * inv;
                    for i in 0..2 {
                        sample[i] += (next[i] - sample[i]) * t
                    }
                }
                if EFFECTS {
                    for effect in &mut effects {
                        effect.process(&mut sample, ep.rate)
                    }
                }
                let l = sample[0] * gains[0];
                let r = sample[1] * gains[1];
                if ep.channels == 1 {
                    frame[0] += (l + r) * 0.5
                } else {
                    frame[0] += l;
                    frame[1] += r
                }
                phase += u64::from(step);
                if looping && phase >= limit {
                    phase %= limit
                }
            }
        }
    }
}

impl Buffer {
    pub(super) fn seek(&mut self, phase: u64, delay: usize) {
        self.phase = phase;
        self.next = phase;
        self.delay = delay;
        self.pending.clear();
        for effect in &mut self.effects {
            effect.reset()
        }
    }

    pub(super) fn play(&mut self, looping: bool, delay: usize, rate: u32) {
        if !self.playing {
            self.seek(self.phase, delay);
            self.playing = true;
        } else if looping && !self.looping {
            // A second Play can enable looping after the final one-shot block was queued.
            let limit = u64::from(self.len / self.format.stride) * u64::from(rate);
            if self.next >= limit
                && let Some(last) = self.pending.back_mut()
            {
                self.next %= limit;
                last.looping = true;
            }
        }
        self.looping = looping;
    }

    pub(super) fn stop(&mut self, sync: &mut Sync) {
        if self.playing {
            self.playing = false;
            self.seek(self.phase, 0);
            for &(offset, h) in &self.notifications {
                if offset == u32::MAX {
                    sync.signal(h, true);
                }
            }
        }
    }

    fn advance(&mut self, mut frames: usize, rate: u32, sync: &mut Sync) {
        let delayed = frames.min(self.delay);
        self.delay -= delayed;
        frames -= delayed;
        let limit = u64::from(self.len / self.format.stride) * u64::from(rate);
        while frames != 0 {
            let Some(block) = self.pending.front_mut() else {
                break;
            };
            let n = frames.min(block.frames);
            let next = self.phase + n as u64 * u64::from(block.step);
            let end = next >= limit && !block.looping;
            if !self.notifications.is_empty() {
                let previous = (self.phase / u64::from(rate)) * u64::from(self.format.stride);
                let after = (next / u64::from(rate)) * u64::from(self.format.stride);
                for &(offset, h) in &self.notifications {
                    if offset == u32::MAX {
                        continue;
                    }
                    let offset = u64::from(offset);
                    if (offset >= previous && offset < after)
                        || (block.looping && offset + u64::from(self.len) < after)
                    {
                        sync.signal(h, true);
                    }
                }
            }
            if end {
                self.phase = 0;
                self.stop(sync);
                return;
            }
            self.phase = next % limit;
            block.frames -= n;
            if block.frames == 0 {
                self.pending.pop_front();
            }
            frames -= n;
        }
    }

    fn mix<const EFFECTS: bool>(
        &mut self,
        img: &Image,
        device: &Device,
        ep: Endpoint,
        dst: &mut [f32],
    ) -> DsResult<usize> {
        let frames = self.len / self.format.stride;
        let limit = u64::from(frames) * u64::from(ep.rate);
        let mut phase = self.next;
        if phase >= limit {
            return Ok(0);
        }
        let src = read(img, self.data, self.len as usize)?;
        let (mut gains, step) = if let Some(spatial) = &self.spatial {
            spatial.parameters(&device.listener, self.frequency, self.flags)
        } else {
            ([1.; 2], self.frequency)
        };
        for (i, gain) in gains.iter_mut().enumerate() {
            *gain *= device.gain[i];
            if !self.primary() {
                *gain *= self.gain[i]
            }
        }
        let max = dst.len() / ep.channels;
        let n = if self.looping {
            max
        } else {
            max.min((limit - phase).div_ceil(u64::from(step)) as usize)
        };
        if (!self.primary() || device.level == 4) && gains != [0.; 2] {
            let job = Mix {
                format: self.format,
                ep,
                gains,
                step,
                looping: self.looping,
                filters: self
                    .effects
                    .iter()
                    .map(effects::Filter::processor)
                    .collect(),
            };
            if work::recording() {
                let stride = self.format.stride as usize;
                let rate = u64::from(ep.rate);
                let start = (phase / rate) as usize;
                let required = ((phase % rate + (n - 1) as u64 * step as u64) / rate) as usize + 2;
                // Rotate the short source window so interpolation can cross a
                // loop boundary without retaining the entire guest buffer.
                let count = required.min(if self.looping {
                    frames as usize
                } else {
                    frames as usize - start
                });
                let first = count.min(frames as usize - start);
                let mut data = Vec::with_capacity(count * stride);
                data.extend_from_slice(&src[start * stride..(start + first) * stride]);
                data.extend_from_slice(&src[..(count - first) * stride]);
                let offset = phase % rate;
                work::push(move |mix| {
                    let dst = work::span(mix, 0, n).as_flattened_mut();
                    job.render::<EFFECTS>(&data, offset, &mut dst[..n * ep.channels])
                });
            } else {
                job.render::<EFFECTS>(src, phase, &mut dst[..n * ep.channels]);
            }
        }
        phase += n as u64 * u64::from(step);
        self.next = if self.looping { phase % limit } else { phase };
        if let Some(tail) = self.pending.back_mut()
            && tail.step == step
            && tail.looping == self.looping
        {
            tail.frames += n;
        } else {
            self.pending.push_back(Block {
                frames: n,
                step,
                looping: self.looping,
            });
        }
        Ok(n)
    }
}

impl Engine {
    pub(super) fn stop_idle(&mut self, audio: &mut Devices) {
        if self.active && !self.buffers.values().any(|b| b.playing) {
            self.active = false;
            self.queued = 0;
            audio.close_pcm(DirectSound);
        }
    }

    fn lost(&mut self, audio: &mut Devices, sync: &mut Sync) {
        for buf in self.buffers.values_mut().filter(|b| b.playing) {
            buf.lost = true;
            buf.stop(sync);
        }
        self.stop_idle(audio)
    }

    pub(super) fn advance(&mut self, audio: &mut Devices, sync: &mut Sync, rate: u32) {
        let Some(padding) = audio.pcm_padding(DirectSound) else {
            return self.lost(audio, sync);
        };
        let frames = self.queued.saturating_sub(padding);
        if frames != 0 {
            for buf in self.buffers.values_mut().filter(|b| b.playing) {
                buf.advance(frames, rate, sync);
            }
            self.queued = padding;
            self.stop_idle(audio);
        }
    }

    pub(super) fn poll(&mut self, audio: &mut Devices, sync: &mut Sync, img: &Image) {
        let ep = self.endpoint.unwrap();
        self.advance(audio, sync, ep.rate);
        let period = (ep.rate as usize).div_ceil(100);
        if !self.active || self.queued >= 2 * period {
            return;
        }
        let target = (3 * period - self.queued) * ep.channels;
        self.mix.resize(target, 0.);
        self.mix.fill(0.);
        let mut n = 0;
        for buf in self.buffers.values_mut().filter(|b| b.playing) {
            let dev = &self.devices[&buf.owner];
            let result = if buf.effects.is_empty() {
                buf.mix::<false>(img, dev, ep, &mut self.mix)
            } else {
                buf.mix::<true>(img, dev, ep, &mut self.mix)
            };
            match result {
                Ok(count) => n = n.max(count),
                Err(_) => {
                    buf.lost = true;
                    buf.stop(sync);
                }
            }
        }
        if n == 0 {
            return self.stop_idle(audio);
        }
        let samples = &mut self.mix[..n * ep.channels];
        for v in samples.iter_mut() {
            *v = v.clamp(-1., 1.)
        }
        if !audio.write_pcm(DirectSound, samples) {
            return self.lost(audio, sync);
        }
        self.queued += n;
    }
}
