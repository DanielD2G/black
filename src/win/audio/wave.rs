use super::{ring::Ring, stream::Output, *};
use std::{
    collections::VecDeque,
    sync::{Arc, atomic::Ordering::Acquire},
};

const BAD_ID: u64 = 2;
const BAD_HANDLE: u64 = 5;
const NO_DRIVER: u64 = 6;
const NO_MEMORY: u64 = 7;
const UNSUPPORTED: u64 = 8;
const BAD_FLAGS: u64 = 10;
const BAD_PARAM: u64 = 11;
const BAD_FORMAT: u64 = 32;
const STILL_PLAYING: u64 = 33;
const UNPREPARED: u64 = 34;
const DONE: u32 = 1;
const PREPARED: u32 = 2;
const LOOPS: u32 = 12;
const IN_QUEUE: u32 = 16;
const WOM_OPEN: u64 = 0x3bb;
const WOM_CLOSE: u64 = 0x3bc;
const WOM_DONE: u64 = 0x3bd;
const MAX_HEADERS: usize = 256;
const MAX_STREAMS: usize = 4;
const MAX_FRAMES: usize = 65536;

#[derive(Default)]
pub(super) struct State {
    devices: BTreeMap<u64, Device>,
    next: u64,
    notices: VecDeque<Notice>,
    playing: bool,
    pub(super) changed: bool,
}
#[derive(Copy, Clone)]
struct Callback {
    kind: u32,
    target: u64,
    instance: u64,
}
struct Notice {
    cb: Callback,
    device: u64,
    message: u64,
    header: u64,
}
impl Callback {
    fn post(self, notices: &mut VecDeque<Notice>, device: u64, message: u64, header: u64) {
        if self.kind != 0 && self.target != 0 {
            notices.push_back(Notice {
                cb: self,
                device,
                message,
                header,
            });
        }
    }
}

#[derive(Copy, Clone)]
struct Format {
    channels: usize,
    bytes: usize,
    float: bool,
}
fn word(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(b[at..at + 2].try_into().unwrap())
}
fn dword(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

impl Format {
    fn read(img: &Image, ptr: u64, ep: Endpoint) -> Option<Self> {
        let at = img.offset(ptr, 16).ok()?;
        let b = &img.mem[at..at + 16];
        let mut tag = word(b, 0);
        let channels = word(b, 2);
        let bits = word(b, 14);
        if !matches!(channels, 1 | 2) || !matches!(bits, 8 | 16 | 24 | 32) || dword(b, 4) != ep.rate
        {
            return None;
        }
        let block = channels * (bits / 8);
        if word(b, 12) != block || dword(b, 8) != ep.rate * u32::from(block) {
            return None;
        }
        if tag == 3 {
            let fmt = img.offset(ptr, 18).ok()?;
            if word(&img.mem[fmt..fmt + 18], 16) != 0 {
                return None;
            }
        }
        if tag == 0xfffe {
            let ext = img.offset(ptr, 40).ok()?;
            let f = &img.mem[ext..ext + 40];
            if word(f, 16) != 22
                || word(f, 18) != bits
                || ![0, if channels == 1 { 4 } else { 3 }].contains(&dword(f, 20))
            {
                return None;
            }
            tag = if f[24..] == guid(0x00000001_0000_0010_8000_00aa00389b71) {
                1
            } else if f[24..] == guid(0x00000003_0000_0010_8000_00aa00389b71) {
                3
            } else {
                return None;
            };
        }
        if tag != 1 && !(tag == 3 && bits == 32) {
            return None;
        }
        Some(Self {
            channels: channels as usize,
            bytes: (bits / 8) as usize,
            float: tag == 3,
        })
    }
    fn stride(self) -> usize {
        self.bytes * self.channels
    }
    fn sample(self, b: &[u8]) -> f32 {
        pcm::sample(b, self.bytes, self.float)
    }
    fn push(self, ring: &Ring, input: &[u8]) {
        let stride = self.stride();
        if self.float && self.channels == ring.channels {
            ring.push(Some(input), input.len() / stride);
            return;
        }
        let mut scratch = [0u8; 4096];
        for chunk in input.chunks(512 * stride) {
            let frames = chunk.len() / stride;
            let out = &mut scratch[..frames * ring.channels * 4];
            for (src, dst) in chunk
                .chunks_exact(stride)
                .zip(out.chunks_exact_mut(ring.channels * 4))
            {
                let l = self.sample(src);
                let r = if self.channels == 1 {
                    l
                } else {
                    self.sample(&src[self.bytes..])
                };
                if ring.channels == 1 {
                    dst.copy_from_slice(
                        &(if self.channels == 1 {
                            l
                        } else {
                            0.5 * l + 0.5 * r
                        })
                        .to_le_bytes(),
                    );
                } else {
                    dst[..4].copy_from_slice(&l.to_le_bytes());
                    dst[4..].copy_from_slice(&r.to_le_bytes());
                }
            }
            ring.push(Some(out), frames);
        }
    }
}

impl State {
    pub(super) fn failed_open(&mut self, handle: u64) {
        self.devices.remove(&handle);
        self.notices.retain(|notice| notice.device != handle);
    }
    pub(super) fn attach(&self, cap: &mut capture::Loopback) {
        for dev in self.devices.values().filter(|dev| dev.running) {
            cap.attach(dev.endpoint, &dev.output.ring);
        }
    }
}

struct Device {
    endpoint: Endpoint,
    format: Format,
    callback: Callback,
    output: Output,
    paused: bool,
    running: bool,
    submitted: u64,
    prepared: BTreeMap<u64, (u64, u32)>,
    queue: VecDeque<(u64, u64)>,
}

fn caps(ep: Endpoint, img: &mut Image, ptr: u64, size: u32, wide: bool) -> u64 {
    let mut data = [0u8; 84];
    let end = if wide { 72 } else { 40 };
    let n = (size as usize).min(end + 12);
    if ptr == 0 {
        return BAD_PARAM;
    }
    if n == 0 {
        return 0;
    }
    let Ok(at) = img.writable(ptr, n) else {
        return BAD_PARAM;
    };
    data[4..8].copy_from_slice(&0x10000u32.to_le_bytes());
    for (i, c) in ep.name.bytes().take(31).enumerate() {
        data[8 + i * if wide { 2 } else { 1 }] = c;
    }
    let formats: u32 = match ep.rate {
        11025 => 0xf,
        22050 => 0xf0,
        44100 => 0xf00,
        48000 => 0xf000,
        96000 => 0xf0000,
        _ => 0,
    };
    data[end..end + 4].copy_from_slice(&formats.to_le_bytes());
    data[end + 4..end + 6].copy_from_slice(&ep.channels.to_le_bytes());
    data[end + 8] = if ep.channels == 2 { 12 } else { 4 }; // WAVECAPS_VOLUME | WAVECAPS_LRVOLUME
    img.mem[at..at + n].copy_from_slice(&data[..n]);
    0
}

/// Where a WAVEHDR has its length and its flags, and its size. It is the one of
/// the program, which can look at the flags without any call.
pub(super) fn layout() -> [usize; 3] {
    if crate::wow::enabled() {
        [4, 16, 32]
    } else {
        [8, 24, 48]
    }
}

fn flags(img: &mut Image, ptr: u64, set: u32, clear: u32) -> Result<()> {
    let [_, flags, size] = layout();
    let at = img.writable(ptr, size)? + flags;
    let value = (dword(&img.mem[at..at + 4], 0) | set) & !clear;
    img.mem[at..at + 4].copy_from_slice(&value.to_le_bytes());
    Ok(())
}

impl Device {
    fn played(&self) -> u64 {
        self.submitted
            .saturating_sub(self.output.ring.padding() as u64)
    }
    fn collect(
        &mut self,
        handle: u64,
        img: &mut Image,
        notices: &mut VecDeque<Notice>,
        all: bool,
    ) -> Result<()> {
        let played = self.played();
        while let Some(&(ptr, end)) = self.queue.front() {
            if !all && end > played {
                break;
            }
            flags(img, ptr, DONE, IN_QUEUE)?;
            self.queue.pop_front();
            self.callback.post(notices, handle, WOM_DONE, ptr);
        }
        Ok(())
    }
    fn header(
        &mut self,
        op: &str,
        img: &mut Image,
        ptr: u64,
        size: u32,
        captures: &mut capture::Captures,
    ) -> Result<u64> {
        let [length, state, whole] = layout();
        if ptr == 0 || (size as usize) < whole {
            return Ok(BAD_PARAM);
        }
        let Ok(at) = img.writable(ptr, whole) else {
            return Ok(BAD_PARAM);
        };
        let data = img.read_word(ptr)?;
        let header = &img.mem[at..at + whole];
        let bytes = dword(header, length);
        let f = dword(header, state);
        if op == "waveOutPrepareHeader" {
            if self.prepared.contains_key(&ptr) {
                return Ok(0);
            }
            if self.prepared.len() >= MAX_HEADERS {
                return Ok(NO_MEMORY);
            }
            if data == 0 || img.offset(data, bytes as usize).is_err() {
                return Ok(BAD_PARAM);
            }
            self.prepared.insert(ptr, (data, bytes));
            flags(img, ptr, PREPARED, DONE | IN_QUEUE)?;
            return Ok(0);
        }
        if f & IN_QUEUE != 0 || self.queue.iter().any(|(h, _)| *h == ptr) {
            return Ok(STILL_PLAYING);
        }
        if op == "waveOutUnprepareHeader" {
            if self.prepared.remove(&ptr).is_some() {
                flags(img, ptr, 0, PREPARED)?;
            } else if f & PREPARED != 0 {
                return Ok(UNPREPARED);
            }
            return Ok(0);
        }
        let Some(&(base, limit)) = self.prepared.get(&ptr) else {
            return Ok(UNPREPARED);
        };
        if f & PREPARED == 0 || base != data {
            return Ok(UNPREPARED);
        }
        if f & LOOPS != 0 {
            return Ok(UNSUPPORTED);
        }
        if bytes > limit || !(bytes as usize).is_multiple_of(self.format.stride()) {
            return Ok(BAD_PARAM);
        }
        let Ok(src) = img.offset(data, bytes as usize) else {
            return Ok(BAD_PARAM);
        };
        let frames = bytes as usize / self.format.stride();
        let ring = &self.output.ring;
        if ring.lost.load(Acquire) {
            return Ok(NO_DRIVER);
        }
        if frames > ring.capacity() - ring.padding() {
            return Ok(NO_MEMORY);
        }
        if frames != 0 {
            captures.before_write();
            let input = &img.mem[src..src + bytes as usize];
            if work::recording() {
                let format = self.format;
                let ring = ring.clone();
                let data = input.to_vec();
                work::push(move |_| format.push(&ring, &data));
            } else {
                self.format.push(ring, input);
            }
            if !self.paused && !self.running {
                if !captures.start_output(self.endpoint, &self.output) {
                    ring.lost.store(true, std::sync::atomic::Ordering::Release);
                    return Ok(NO_DRIVER);
                }
                self.running = true;
            }
        }
        self.submitted += frames as u64;
        self.queue.push_back((ptr, self.submitted));
        flags(img, ptr, IN_QUEUE, DONE)?;
        Ok(0)
    }

    fn position(&self, img: &mut Image, out: u64, size: u32) -> u64 {
        if out == 0 || size == 0 {
            return BAD_PARAM;
        }
        if size < 12 {
            return 1;
        }
        let Ok(at) = img.writable(out, 12) else {
            return BAD_PARAM;
        };
        let frames = self.played() as u32;
        let (kind, value) = if dword(&img.mem[at..at + 4], 0) == 2 {
            (2u32, frames)
        } else {
            (4, frames.wrapping_mul(self.format.stride() as u32))
        };
        img.mem[at..at + 4].copy_from_slice(&kind.to_le_bytes());
        img.mem[at + 4..at + 8].copy_from_slice(&value.to_le_bytes());
        0
    }
}

impl System {
    fn open_wave(&mut self, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let out = cpu.gpr[1];
        let id = cpu.gpr[2] as u32;
        let p = cpu.gpr[8];
        let target = cpu.gpr[9];
        let instance = img.read64(cpu.gpr[4] + 40)?;
        let flags = img.read64(cpu.gpr[4] + 48)? as u32;
        let query = flags & 1 != 0;
        if p == 0 || !query && (out == 0 || img.writable(out, 8).is_err()) {
            return Ok(BAD_PARAM);
        }
        if flags & !0x7000b != 0 {
            return Ok(BAD_FLAGS);
        }
        let kind = flags >> 16;
        match kind {
            0 => (),
            1 if self.windows.call_for([target, 0, 0, 0]).is_some() => (),
            2 if self.sync.has_live_thread(target as u32) => (),
            3 if target == 0 || img.callable(target).is_ok() => (),
            5 if self.sync.is_event(target) => (),
            1 | 2 | 3 | 5 => return Ok(BAD_PARAM),
            _ => return Ok(BAD_FLAGS),
        }
        if id != 0 && id != u32::MAX {
            return Ok(BAD_ID);
        }
        let Some(ep) = self.audio.endpoint() else {
            return Ok(NO_DRIVER);
        };
        let Some(format) = Format::read(img, p, ep) else {
            return Ok(BAD_FORMAT);
        };
        if query {
            return Ok(0);
        }
        let state = &mut self.audio.wave;
        if state.devices.len() >= MAX_STREAMS {
            return Ok(NO_MEMORY);
        }
        let ring = Arc::new(Ring::new(MAX_FRAMES, ep.channels as usize, ep.rate));
        let Some(output) = Output::open(ep, ring) else {
            return Ok(NO_DRIVER);
        };
        let handle = 0x7700_0000 + state.next;
        state.next += 1;
        let callback = Callback {
            kind,
            target,
            instance,
        };
        img.put64(out, handle)?;
        state.devices.insert(
            handle,
            Device {
                endpoint: ep,
                format,
                callback,
                output,
                paused: false,
                running: false,
                submitted: 0,
                prepared: BTreeMap::new(),
                queue: VecDeque::new(),
            },
        );
        callback.post(&mut state.notices, handle, WOM_OPEN, 0);
        Ok(0)
    }

    pub(in crate::win) fn wave_out(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [h, b, c] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
        let state = &mut self.audio.wave;
        match op {
            "waveOutGetVolume" if b == 0 => return Ok(BAD_PARAM),
            "waveOutGetNumDevs" => return Ok(u64::from(self.audio.endpoint().is_some())),
            "waveOutGetDevCapsA" | "waveOutGetDevCapsW" => {
                if b == 0 {
                    return Ok(BAD_PARAM);
                }
                let ep = if h == 0 || h as u32 == u32::MAX {
                    let Some(ep) = self.audio.endpoint() else {
                        return Ok(if h == 0 { BAD_ID } else { NO_DRIVER });
                    };
                    ep
                } else if let Some(device) = state.devices.get(&h) {
                    device.endpoint
                } else {
                    return Ok(BAD_ID);
                };
                return Ok(caps(ep, img, b, c as u32, op.ends_with('W')));
            }
            _ => (),
        }
        state.changed = true;
        if op == "waveOutOpen" {
            return self.open_wave(cpu, img);
        }
        if op == "waveOutPrepareHeader"
            && state
                .devices
                .iter()
                .any(|(id, d)| *id != h && d.prepared.contains_key(&b))
        {
            return Ok(BAD_HANDLE);
        }
        let Some(dev) = state.devices.get_mut(&h) else {
            return Ok(BAD_HANDLE);
        };
        let lost = dev.output.ring.lost.load(Acquire);
        if !lost
            && !dev.queue.is_empty()
            && (op == "waveOutClose"
                || matches!(op, "waveOutWrite" | "waveOutUnprepareHeader")
                    && dev.queue.iter().any(|&(ptr, _)| ptr == b))
        {
            return Ok(STILL_PLAYING);
        }
        dev.collect(h, img, &mut state.notices, lost)?;
        if lost
            && !matches!(
                op,
                "waveOutClose" | "waveOutUnprepareHeader" | "waveOutReset"
            )
        {
            return Ok(NO_DRIVER);
        }
        Ok(match op {
            "waveOutPrepareHeader" | "waveOutUnprepareHeader" | "waveOutWrite" => {
                dev.header(op, img, b, c as u32, &mut self.audio.captures)?
            }
            "waveOutSetVolume" => {
                dev.output
                    .ring
                    .volume
                    .store(b as u32, std::sync::atomic::Ordering::Relaxed);
                0
            }
            "waveOutGetVolume" => {
                let volume = dev
                    .output
                    .ring
                    .volume
                    .load(std::sync::atomic::Ordering::Relaxed);
                if put32(img, b, volume)? == 0 {
                    0
                } else {
                    BAD_PARAM
                }
            }
            "waveOutGetID" => {
                if put32(img, b, 0)? == 0 {
                    0
                } else {
                    BAD_PARAM
                }
            }
            "waveOutGetPosition" => dev.position(img, b, c as u32),
            "waveOutPause" | "waveOutReset" => {
                if !lost && dev.running && !dev.output.stop() {
                    return Ok(NO_DRIVER);
                }
                self.audio.captures.detach(&dev.output.ring);
                dev.running = false;
                dev.paused = op == "waveOutPause";
                if !dev.paused {
                    dev.collect(h, img, &mut state.notices, true)?;
                    if !lost {
                        if work::recording() {
                            let ring = dev.output.ring.clone();
                            work::push(move |_| ring.reset());
                        } else {
                            dev.output.ring.reset();
                        }
                    }
                    dev.submitted = 0;
                }
                if lost { NO_DRIVER } else { 0 }
            }
            "waveOutRestart" => {
                if dev.paused && !dev.queue.is_empty() {
                    if !self.audio.captures.start_output(dev.endpoint, &dev.output) {
                        return Ok(NO_DRIVER);
                    }
                    dev.running = true;
                }
                dev.paused = false;
                0
            }
            "waveOutClose" => {
                if !dev.queue.is_empty() {
                    return Ok(STILL_PLAYING);
                }
                let dev = state.devices.remove(&h).unwrap();
                self.audio.captures.detach(&dev.output.ring);
                dev.callback.post(&mut state.notices, h, WOM_CLOSE, 0);
                0
            }
            _ => return Err("unknown waveform output".into()),
        })
    }

    #[inline]
    pub(crate) fn wave_playing(&self) -> bool {
        self.audio.wave.playing
    }
    /// How long the outputs go on before they need the next pass. `mixer` is the
    /// thread that asks, if a device may wake it before that.
    pub(crate) fn wave_due(
        &self,
        mixer: Option<&std::sync::Arc<crate::win::sync::Parker>>,
    ) -> std::time::Duration {
        let soon = std::time::Duration::from_millis(1);
        let watchdog = std::time::Duration::from_millis(100);
        let state = &self.audio;
        let mut due = if state.pcm[pcm::Channel::XAudio as usize].is_some() {
            state
                .pcm_spare(pcm::Channel::XAudio, mixer)
                .unwrap_or(soon)
                .max(soon)
        } else {
            watchdog
        };
        let mut arm = |ring: &Ring, left: usize| {
            // A detached write or reset has not published its final counters.
            if state.flight.is_some() || !mixer.is_some_and(|m| ring.wakes_at(m, left)) {
                due = soon;
            } else {
                due = due.min(watchdog);
            }
        };
        if let Some(sink) = &state.pcm[pcm::Channel::DirectSound as usize] {
            arm(&sink.ring, self.dsound_wake_padding());
        }
        for dev in state.wave.devices.values() {
            if dev.running
                && let Some(&(_, end)) = dev.queue.front()
            {
                arm(&dev.output.ring, (dev.submitted - end) as usize);
            }
        }
        due
    }

    #[inline]
    pub(crate) fn wave_changed(&self) -> bool {
        self.audio.wave.changed
            || self.xaudio_pending()
            || self.interface_pending()
            || self.gaming_pending()
            || self.mf_pending()
    }

    pub(crate) fn poll_wave(&mut self, img: &mut Image) -> Result<()> {
        if self.audio.flight.is_some() {
            return Ok(());
        }
        if !self.audio.parallel && self.audio.pcm[pcm::Channel::DirectSound as usize].is_some() {
            self.dsound_poll(img);
        }
        if !self.audio.parallel && self.audio.pcm[pcm::Channel::XAudio as usize].is_some() {
            self.xaudio_poll(img);
        }
        let state = &mut self.audio.wave;
        state.playing = self.audio.pcm.iter().any(Option::is_some);
        state.changed = false;
        for (&handle, dev) in &mut state.devices {
            if !dev.queue.is_empty() {
                let lost = dev.output.ring.lost.load(Acquire);
                dev.collect(handle, img, &mut state.notices, lost)?;
                state.playing |= dev.running && !dev.queue.is_empty();
            }
        }
        Ok(())
    }

    pub(crate) fn next_wave(&mut self, img: &mut Image) -> Result<Option<[u64; 6]>> {
        if self.audio.flight.is_some() {
            return Ok(None);
        }
        while let Some(n) = self.audio.wave.notices.pop_front() {
            let cb = n.cb;
            match cb.kind {
                1 | 2 => {
                    let op = if cb.kind == 1 {
                        "PostMessageW"
                    } else {
                        "PostThreadMessageW"
                    };
                    let mut cpu = Cpu::default();
                    cpu.gpr[1] = cb.target;
                    cpu.gpr[2] = n.message;
                    cpu.gpr[8] = n.device;
                    cpu.gpr[9] = n.header;
                    self.window(op, &cpu, img)?;
                }
                3 => {
                    return Ok(Some([
                        cb.target,
                        n.device,
                        n.message,
                        cb.instance,
                        n.header,
                        0,
                    ]));
                }
                5 => {
                    self.sync.signal(cb.target, true);
                }
                _ => unreachable!(),
            }
        }
        if self.interface_pending()
            && let Some(event) = self.next_interface(img)?
        {
            return Ok(Some(event));
        }
        let next = self.gaming_next(img).or_else(|| self.mf_next(img));
        Ok(next.map(|[proc, a, b, c, d]| [proc, a, b, c, d, 0]))
    }
}

#[cfg(test)]
mod tests;
