use super::{
    INVALID, Image, Result,
    callback::{Callbacks, Snapshot},
    dword,
    format::Sample,
    qword, read,
    voice::{Matrix, Voice},
};
use crate::win::audio::work;
use std::collections::VecDeque;

struct Buffer {
    address: u64,
    bytes: usize,
    frame: usize,
    end: usize,
    loop_start: usize,
    loop_end: usize,
    loops: u32,
    context: u64,
    eos: bool,
    started: bool,
}

impl Buffer {
    fn read(img: &Image, ptr: u64, stride: usize) -> Result<Self> {
        let b = read(img, ptr, 44)?;
        let flags = dword(b, 0);
        let bytes = dword(b, 4) as usize;
        let address = qword(b, 8);
        let frame = dword(b, 16) as usize;
        let len = dword(b, 20) as usize;
        let loop_start = dword(b, 24) as usize;
        let loop_len = dword(b, 28) as usize;
        let loops = dword(b, 32);
        let end = if len == 0 {
            bytes / stride
        } else {
            frame + len
        };
        let loop_end = if loop_len == 0 {
            end
        } else {
            loop_start + loop_len
        };
        if flags & !0x40 != 0
            || bytes > 0x80000000
            || !bytes.is_multiple_of(stride)
            || frame >= end
            || end > bytes / stride
            || loops > 255
            || loops == 0 && (loop_start != 0 || loop_len != 0)
            || loops != 0 && (loop_end <= frame || loop_end > end || loop_start >= loop_end)
        {
            return Err(INVALID);
        }
        read(img, address, bytes)?;
        Ok(Self {
            address,
            bytes,
            frame,
            end,
            loop_start,
            loop_end,
            loops,
            context: qword(b, 36),
            eos: flags != 0,
            started: false,
        })
    }

    fn limit(&self) -> usize {
        if self.loops == 0 {
            self.end
        } else {
            self.loop_end
        }
    }
}

pub(super) struct Source {
    pub started: bool,
    pub ratio: f32,
    pub max_ratio: f32,
    sample: Sample,
    stride: usize,
    callback: u64,
    /// The callback does something with each pass, so passes also run dry.
    hears: bool,
    queue: VecDeque<Buffer>,
    played: u64,
    phase: u64,
}

pub(super) struct Pass<'a> {
    pub img: &'a Image,
    pub last: Option<(u64, &'a [u8])>,
    pub callbacks: &'a mut Callbacks,
    pub rate: u32,
    pub out: &'a mut [[f32; 2]],
}

impl<'a> Pass<'a> {
    // A short loop can revisit a large submitted buffer hundreds of times.
    // The guest cannot change mappings during render. Only the bytes copied
    // by the mixer commands survive this pass.
    fn samples(&mut self, buffer: &Buffer) -> Result<&'a [u8]> {
        if let Some((address, data)) = self.last
            && buffer.address == address
            && buffer.bytes == data.len()
        {
            return Ok(data);
        }
        let data = read(self.img, buffer.address, buffer.bytes)?;
        self.last = Some((buffer.address, data));
        Ok(data)
    }
}

// Preserve exact sample counts for rational rates, including 44.1 kHz on a 48 kHz endpoint.
const SCALE: u64 = 1 << 24;

impl Source {
    pub fn new(
        sample: Sample,
        channels: usize,
        max_ratio: f32,
        callback: u64,
        hears: bool,
    ) -> Self {
        Self {
            started: false,
            ratio: 1.,
            max_ratio,
            sample,
            stride: channels * sample.bytes(),
            callback,
            hears,
            queue: VecDeque::new(),
            played: 0,
            phase: 0,
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            context: self.queue.front().map_or(0, |b| b.context),
            queued: self.queue.len() as u32,
            played: self.played,
        }
    }

    pub fn ready(&self) -> bool {
        self.started && !self.queue.is_empty()
    }

    /// A started voice keeps asking for data when its queue is empty.
    pub fn live(&self) -> bool {
        self.started && (self.hears || !self.queue.is_empty())
    }

    pub fn submit(&mut self, img: &Image, ptr: u64) -> Result<()> {
        if self.queue.len() >= 64 {
            return Err(INVALID);
        }
        self.queue.push_back(Buffer::read(img, ptr, self.stride)?);
        Ok(())
    }

    pub fn discontinuity(&mut self) {
        if let Some(b) = self.queue.back_mut() {
            b.eos = true;
        }
    }

    pub fn exit_loop(&mut self) {
        if let Some(b) = self.queue.front_mut() {
            b.loops = 0;
        }
    }

    pub fn flush(&mut self, id: u64, cb: &mut Callbacks) {
        let keep = usize::from(self.started && self.queue.front().is_some_and(|b| b.started));
        if keep == 0 {
            self.phase = 0;
        }
        let state = Snapshot {
            context: if keep == 0 { 0 } else { self.queue[0].context },
            queued: keep as u32,
            played: self.played,
        };
        for b in self.queue.drain(keep..) {
            cb.voice(id, self.callback, 4, b.context, state);
        }
    }

    fn bytes_required(&self, needed: u64) -> u64 {
        let mut missing = needed;
        for b in &self.queue {
            if b.eos || b.loops == 255 {
                return 0;
            }
            let extra = (b.loop_end - b.loop_start) as u64 * u64::from(b.loops);
            missing = missing.saturating_sub((b.end - b.frame) as u64 + extra);
            if missing == 0 {
                break;
            }
        }
        missing * self.stride as u64
    }

    fn begin(&mut self, id: u64, cb: &mut Callbacks) {
        let Some(b) = self.queue.front_mut() else {
            return;
        };
        if !b.started {
            b.started = true;
            let context = b.context;
            cb.voice(id, self.callback, 3, context, self.snapshot());
        }
    }

    fn advance(&mut self, id: u64, mut frames: usize, cb: &mut Callbacks) {
        while let Some(b) = self.queue.front_mut() {
            let count = frames.min(b.limit() - b.frame);
            self.played = self.played.wrapping_add(count as u64);
            b.frame += count;
            frames -= count;
            if b.frame < b.limit() {
                break;
            }
            if b.loops != 0 {
                b.frame = b.loop_start;
                if b.loops != 255 {
                    b.loops -= 1;
                }
                let context = b.context;
                if self.callback == 0 {
                    let len = b.loop_end - b.loop_start;
                    let skip = if b.loops == 255 {
                        frames / len
                    } else {
                        (frames / len).min(b.loops as usize)
                    };
                    frames -= skip * len;
                    self.played = self.played.wrapping_add((skip * len) as u64);
                    if b.loops != 255 {
                        b.loops -= skip as u32;
                    }
                } else {
                    if cb.full() {
                        self.started = false;
                        cb.voice(id, self.callback, 6, context, self.snapshot());
                        return;
                    }
                    cb.voice(id, self.callback, 5, context, self.snapshot());
                }
            } else {
                let done = self.queue.pop_front().unwrap();
                cb.voice(id, self.callback, 4, done.context, self.snapshot());
                if done.eos {
                    self.played = 0;
                    self.phase = 0;
                    cb.voice(id, self.callback, 2, 0, self.snapshot());
                    break;
                }
                if self.queue.is_empty() {
                    self.phase = 0;
                    break;
                }
                if frames != 0 {
                    self.begin(id, cb);
                }
            }
            if frames == 0 {
                break;
            }
        }
    }

    pub fn mix(&mut self, id: u64, voice: &Voice, gains: &Matrix, pass: &mut Pass<'_>) -> usize {
        let unit = u64::from(pass.rate) * SCALE;
        let step = (voice.rate as f64 * self.ratio as f64 * SCALE as f64).round() as u64;
        let mut written = 0;
        let ends = self.queue.iter().any(|b| b.eos);
        // Guest callbacks run once the pass is mixed, so what they submit can
        // only reach the next one. Ask now for what that one will miss.
        let ask = pass.callbacks.len();
        pass.callbacks
            .voice(id, self.callback, 0, 0, self.snapshot());
        while written < pass.out.len() && self.ready() {
            self.begin(id, pass.callbacks);
            let b = &self.queue[0];
            let Ok(data) = pass.samples(b) else {
                self.started = false;
                pass.callbacks
                    .voice(id, self.callback, 6, b.context, self.snapshot());
                break;
            };
            let limit = b.limit();
            let frames;
            if step == unit && self.phase == 0 {
                let out = &mut pass.out[written..];
                frames = out.len().min(limit - b.frame);
                let src = &data[b.frame * self.stride..(b.frame + frames) * self.stride];
                if work::recording() {
                    let (sample, channels, gains, data) =
                        (self.sample, voice.channels, *gains, src.to_vec());
                    work::push(move |mix| {
                        let out = work::span(mix, written, frames);
                        mix_span(sample, channels, &gains, &data, out);
                    });
                } else {
                    mix_span(self.sample, voice.channels, gains, src, &mut out[..frames]);
                }
                written += frames;
            } else {
                let src = &data[b.frame * self.stride..limit * self.stride];
                let last = &src[src.len() - self.stride..];
                let output = pass.out.len() - written;
                let tail = if b.loops != 0 {
                    &data[b.loop_start * self.stride..]
                } else if !b.eos
                    && let Some(next) = self.queue.get(1)
                {
                    // Only the last input frame interpolates into the next buffer.
                    let end = u128::from(self.phase) + (output - 1) as u128 * u128::from(step);
                    let boundary = (limit - b.frame) as u128 * u128::from(unit);
                    if end + u128::from(unit) < boundary {
                        last
                    } else {
                        // Keep the current cache entry unless we also consume
                        // the next buffer in this pass.
                        // A large step can skip a short buffer altogether.
                        let span = (next.limit() - next.frame) as u128 * u128::from(unit);
                        let next_data = if end >= boundary && span >= u128::from(step) {
                            pass.samples(next)
                        } else {
                            read(pass.img, next.address, next.bytes)
                        };
                        next_data.map_or(last, |s| &s[next.frame * self.stride..])
                    }
                } else {
                    last
                };
                let out = &mut pass.out[written..];
                let linear = Linear {
                    unit,
                    step,
                    phase: &mut self.phase,
                };
                let (consumed, produced) = if work::recording() {
                    let (sample, channels, gains, stride) =
                        (self.sample, voice.channels, *gains, self.stride);
                    // Compute the same rational phase advance as Linear::run. Snapshot only
                    // the input covered by this pass, including interpolation lookahead.
                    let mut phase = *linear.phase;
                    let remaining = (limit - b.frame) as u128 * unit as u128 - phase as u128;
                    let produced = out.len().min(remaining.div_ceil(step as u128) as usize);
                    let end = phase + produced as u64 * step;
                    *linear.phase = end % unit;
                    let last = ((end - step) / unit) as usize;
                    let data = src[..((last + 2) * stride).min(src.len())].to_vec();
                    let mut lookahead = [0; 32];
                    lookahead[..stride].copy_from_slice(&tail[..stride]);
                    work::push(move |mix| {
                        let out = work::span(mix, written, produced);
                        Linear {
                            unit,
                            step,
                            phase: &mut phase,
                        }
                        .mix(sample, channels, &gains, &data, &lookahead, out);
                    });
                    ((end / unit) as usize, produced)
                } else {
                    linear.mix(self.sample, voice.channels, gains, src, tail, out)
                };
                frames = consumed;
                written += produced;
            }
            self.advance(id, frames, pass.callbacks);
        }
        if self.callback != 0 && !ends {
            let required = (pass.out.len() as u64 * step + self.phase).div_ceil(unit);
            pass.callbacks.ask(ask, self.bytes_required(required));
        }
        pass.callbacks
            .voice(id, self.callback, 1, 0, self.snapshot());
        if self.hears { pass.out.len() } else { written }
    }
}

struct Linear<'a> {
    unit: u64,
    step: u64,
    phase: &'a mut u64,
}

impl Linear<'_> {
    fn mix(
        self,
        sample: Sample,
        channels: usize,
        gains: &Matrix,
        src: &[u8],
        tail: &[u8],
        out: &mut [[f32; 2]],
    ) -> (usize, usize) {
        let stride = channels * sample.bytes();
        match (sample, channels) {
            (Sample::I16, 1) => self.mono(src, tail, out, gains, |s: &[u8; 2]| {
                f32::from(i16::from_le_bytes(*s)) * (1. / 32768.)
            }),
            (Sample::Float, 1) => {
                self.mono(src, tail, out, gains, |s: &[u8; 4]| Sample::Float.decode(s))
            }
            (Sample::I16, 2) => self.stereo(src, tail, out, gains, |s: &[u8; 4]| {
                [
                    i16::from_le_bytes([s[0], s[1]]) as f32 * (1. / 32768.),
                    i16::from_le_bytes([s[2], s[3]]) as f32 * (1. / 32768.),
                ]
            }),
            (Sample::Float, 2) => self.stereo(src, tail, out, gains, |s: &[u8; 8]| {
                [Sample::Float.decode(s), Sample::Float.decode(&s[4..])]
            }),
            _ => self.run(src.len() / stride, out, |index, t, dst| {
                let now = &src[index * stride..];
                let next = if now.len() == stride {
                    tail
                } else {
                    &now[stride..]
                };
                for (c, gain) in gains[..channels].iter().enumerate() {
                    let at = c * sample.bytes();
                    let a = sample.decode(&now[at..]);
                    let b = sample.decode(&next[at..]);
                    let value = a + (b - a) * t;
                    dst[0] += value * gain[0];
                    dst[1] += value * gain[1];
                }
            }),
        }
    }

    fn run(
        self,
        frames: usize,
        out: &mut [[f32; 2]],
        mut mix: impl FnMut(usize, f32, &mut [f32; 2]),
    ) -> (usize, usize) {
        let whole = (self.step / self.unit) as usize;
        let remainder = self.step % self.unit;
        let scale = 1. / self.unit as f32;
        let mut index = 0;
        let mut produced = 0;
        for dst in out {
            mix(index, *self.phase as f32 * scale, dst);
            produced += 1;
            *self.phase += remainder;
            let carry = *self.phase >= self.unit;
            if carry {
                *self.phase -= self.unit;
            }
            index += whole + usize::from(carry);
            if index >= frames {
                break;
            }
        }
        (index, produced)
    }

    fn mono<const N: usize>(
        self,
        src: &[u8],
        tail: &[u8],
        out: &mut [[f32; 2]],
        gains: &Matrix,
        decode: impl Fn(&[u8; N]) -> f32,
    ) -> (usize, usize) {
        let frames = src.as_chunks::<N>().0;
        let tail = tail.first_chunk::<N>().unwrap();
        self.run(frames.len(), out, |index, t, dst| {
            let a = decode(&frames[index]);
            let b = decode(frames.get(index + 1).unwrap_or(tail));
            let value = a + (b - a) * t;
            dst[0] += value * gains[0][0];
            dst[1] += value * gains[0][1];
        })
    }

    fn stereo<const N: usize>(
        self,
        src: &[u8],
        tail: &[u8],
        out: &mut [[f32; 2]],
        gains: &Matrix,
        decode: impl Fn(&[u8; N]) -> [f32; 2],
    ) -> (usize, usize) {
        let frames = src.as_chunks::<N>().0;
        let tail = tail.first_chunk::<N>().unwrap();
        self.run(frames.len(), out, |index, t, dst| {
            let a = decode(&frames[index]);
            let b = decode(frames.get(index + 1).unwrap_or(tail));
            let x = a[0] + (b[0] - a[0]) * t;
            let y = a[1] + (b[1] - a[1]) * t;
            dst[0] += x * gains[0][0] + y * gains[1][0];
            dst[1] += x * gains[0][1] + y * gains[1][1];
        })
    }
}

fn mix_span(sample: Sample, channels: usize, gains: &Matrix, src: &[u8], out: &mut [[f32; 2]]) {
    let [l, r] = gains[0];
    match (sample, channels) {
        (Sample::I16, 1) => {
            for (dst, &s) in out.iter_mut().zip(src.as_chunks::<2>().0) {
                let v = i16::from_le_bytes(s) as f32 * (1. / 32768.);
                dst[0] += v * l;
                dst[1] += v * r;
            }
        }
        (Sample::I16, 2) => {
            let [ll, rr] = gains[1];
            for (dst, &[a, b]) in out
                .iter_mut()
                .zip(src.as_chunks::<2>().0.as_chunks::<2>().0)
            {
                let x = i16::from_le_bytes(a) as f32 * (1. / 32768.);
                let y = i16::from_le_bytes(b) as f32 * (1. / 32768.);
                dst[0] += x * l + y * ll;
                dst[1] += x * r + y * rr;
            }
        }
        (Sample::Float, 2) => {
            let [ll, rr] = gains[1];
            for (dst, &[a, b]) in out
                .iter_mut()
                .zip(src.as_chunks::<4>().0.as_chunks::<2>().0)
            {
                let x = Sample::Float.decode(&a);
                let y = Sample::Float.decode(&b);
                dst[0] += x * l + y * ll;
                dst[1] += x * r + y * rr;
            }
        }
        _ => {
            for (dst, frame) in out
                .iter_mut()
                .zip(src.chunks_exact(sample.bytes() * channels))
            {
                for (input, gain) in frame.chunks_exact(sample.bytes()).zip(gains) {
                    let v = sample.decode(input);
                    dst[0] += v * gain[0];
                    dst[1] += v * gain[1];
                }
            }
        }
    }
}

#[test]
fn mono_interpolation_preserves_phase_and_lookahead() {
    let gains = [[-0.375, 0.75]; 8];
    let unit = 48_000 * SCALE;
    let pcm = [i16::MIN, 7, -123, i16::MAX, 1234].map(i16::to_le_bytes);
    let float = [f32::NAN, 2.5, f32::INFINITY, -0.25, 0.75].map(f32::to_le_bytes);
    for (sample, data) in [
        (Sample::I16, pcm.as_flattened()),
        (Sample::Float, float.as_flattened()),
    ] {
        let stride = sample.bytes();
        let (src, tail) = data.split_at(4 * stride);
        for step in [22_050 * SCALE, 44_100 * SCALE, 96_000 * SCALE] {
            for start in [0, unit / 2, unit - 1] {
                let mut phase = start;
                let mut out = [[0.25, -0.5]; 12];
                let mut expected = out;
                let result = Linear {
                    unit,
                    step,
                    phase: &mut phase,
                }
                .mix(sample, 1, &gains, src, tail, &mut out);
                let mut pos = start;
                let mut produced = 0;
                for frame in &mut expected {
                    let index = (pos / unit) as usize;
                    if index >= 4 {
                        break;
                    }
                    let a = sample.decode(&data[index * stride..]);
                    let b = sample.decode(&data[(index + 1) * stride..]);
                    let t = (pos % unit) as f32 * (1. / unit as f32);
                    for (dst, gain) in frame.iter_mut().zip(gains[0]) {
                        *dst += (a + (b - a) * t) * gain;
                    }
                    pos += step;
                    produced += 1;
                }
                assert_eq!(result, ((pos / unit) as usize, produced));
                assert_eq!(phase, pos % unit);
                assert_eq!(
                    out.map(|s| s.map(f32::to_bits)),
                    expected.map(|s| s.map(f32::to_bits))
                );
            }
        }
    }
}
