use super::{ring::Ring, stream::Output, *};
use std::{
    collections::VecDeque,
    sync::{Arc, atomic::Ordering::Acquire},
};

const EMPTY: u64 = 0x08890001;
const DISCONTINUITY: u32 = 1;
const SILENT: u32 = 2;

struct Source {
    ring: Arc<Ring>,
    read: usize,
    position: Option<u64>,
}

#[derive(Default)]
struct Packet {
    bytes: Vec<u8>,
    frames: usize,
    flags: u32,
    position: u64,
    qpc: u64,
    locked: bool,
}

pub(super) struct Loopback {
    endpoint: Endpoint,
    pub(super) scratch: u64,
    pub(super) event: Option<u64>,
    pub(super) running: bool,
    clock: Instant,
    sources: Vec<Source>,
    capacity: usize,
    queue: VecDeque<[f32; 2]>,
    packet: Packet,
    tail: u64,
    ready: u64,
    pub(super) lost: bool,
    observed: u64,
    expected: Option<u64>,
    notify: bool,
}

impl Loopback {
    pub(super) fn new(
        ep: Endpoint,
        capacity: usize,
        scratch: u64,
        event: bool,
        clock: Instant,
    ) -> Self {
        let period = (ep.rate as usize).div_ceil(100);
        Self {
            endpoint: ep,
            scratch,
            event: event.then_some(0),
            running: false,
            clock,
            sources: Vec::with_capacity(8),
            capacity,
            queue: VecDeque::with_capacity(capacity),
            packet: Packet {
                bytes: Vec::with_capacity(period * ep.channels as usize * 4),
                ..Default::default()
            },
            tail: 0,
            ready: 0,
            lost: false,
            observed: 0,
            expected: None,
            notify: false,
        }
    }

    pub(super) fn attach(&mut self, ep: Endpoint, ring: &Arc<Ring>) {
        if self.endpoint == ep {
            self.sources.push(Source {
                ring: ring.clone(),
                read: ring.consumed(),
                position: Some(self.tail),
            });
        }
    }

    fn padding(&self) -> usize {
        self.queue.len() - (self.tail - self.ready) as usize + self.packet.frames
    }

    pub(super) fn collect(&mut self) {
        if self.lost {
            return;
        }
        let previous = self.tail;
        let mut through = u64::MAX;
        let limit = self.capacity - self.packet.frames;
        for source in &mut self.sources {
            let ring = &source.ring;
            if ring.lost.load(Acquire) {
                self.lost = true;
                self.notify = true;
                return;
            }
            let end = ring.consumed();
            let frames = end.wrapping_sub(source.read);
            let position = source.position.unwrap_or(previous);
            if frames != 0 {
                // Native streams have separate callbacks. Sum their overlapping frames,
                // keeping the already advertised packet immutable until ReleaseBuffer.
                let first = self.tail - self.queue.len() as u64;
                let skip = (first.saturating_sub(position) as usize).min(frames);
                let offset = position.saturating_sub(first) as usize;
                let overlap = (frames - skip).min(self.queue.len() - offset);
                for (dst, src) in self
                    .queue
                    .iter_mut()
                    .skip(offset)
                    .zip(ring.played(source.read.wrapping_add(skip), overlap))
                {
                    dst[0] += src[0];
                    dst[1] += src[1];
                }
                let appended = frames - skip - overlap;
                if appended != 0 {
                    let drop = (self.queue.len() + appended).saturating_sub(limit);
                    self.queue.drain(..drop.min(self.queue.len()));
                    let count = appended.min(limit);
                    self.queue
                        .extend(ring.played(end.wrapping_sub(count), count));
                    self.tail += appended as u64;
                }
                source.read = end;
            }
            // A second callback may still owe samples for the same interval.
            source.position = ring
                .has_queued_after(end)
                .then_some(position + frames as u64);
            if let Some(next) = source.position {
                through = through.min(next);
            }
        }
        if previous != self.tail {
            self.observed = self.clock.elapsed().as_nanos() as u64 / 100;
        }
        let first = self.tail - self.queue.len() as u64;
        let ready = through.min(self.tail).max(first).max(self.ready);
        self.notify |= ready > self.ready && ready != first;
        self.ready = ready;
    }

    fn peek(&mut self) -> usize {
        let available = self.padding();
        let p = &mut self.packet;
        if p.frames != 0 || available == 0 {
            return p.frames;
        }
        let rate = u64::from(self.endpoint.rate);
        p.frames = available.min(rate.div_ceil(100) as usize);
        p.position = self.tail - self.queue.len() as u64;
        let delay = self.queue.len() as u64 * 10_000_000 / rate;
        p.qpc = p.qpc.max(self.observed.saturating_sub(delay));
        p.flags = if self.expected == Some(p.position) {
            0
        } else {
            DISCONTINUITY
        };
        p.bytes.clear();
        let mut silent = true;
        for frame in self.queue.drain(..p.frames) {
            for &value in &frame[..self.endpoint.channels as usize] {
                silent &= value == 0.0;
                p.bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        if silent {
            p.flags |= SILENT;
        }
        p.frames
    }

    pub(super) fn release(&mut self, frames: usize) -> u64 {
        let p = &mut self.packet;
        if frames != 0 {
            if !p.locked {
                return stream::OUT_OF_ORDER;
            }
            if frames != p.frames {
                return 0x88890009;
            }
            self.expected = Some(p.position + frames as u64);
            p.frames = 0;
            self.notify = self.queue.len() > (self.tail - self.ready) as usize;
        }
        p.locked = false;
        0
    }

    fn get_buffer(&mut self, img: &mut Image, cpu: &Cpu) -> Result<u64> {
        let [out, frames, flags] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        if img.put64(out, 0).is_err()
            || img.writable(frames, 4).is_err()
            || img.writable(flags, 4).is_err()
        {
            return Ok(POINTER);
        }
        self.collect();
        if self.lost {
            return Ok(stream::LOST);
        }
        if self.packet.locked {
            return Ok(stream::OUT_OF_ORDER);
        }
        let stack = cpu.gpr[4];
        let (Ok(position), Ok(qpc)) = (
            img.read64(stack.wrapping_add(40)),
            img.read64(stack.wrapping_add(48)),
        ) else {
            return Ok(POINTER);
        };
        if [position, qpc]
            .into_iter()
            .any(|p| p != 0 && img.writable(p, 8).is_err())
        {
            return Ok(POINTER);
        }
        if self.peek() == 0 {
            put32(img, frames, 0)?;
            return Ok(EMPTY);
        }
        let p = &mut self.packet;
        let Ok(at) = img.writable(self.scratch, p.bytes.len()) else {
            return Ok(POINTER);
        };
        img.mem[at..at + p.bytes.len()].copy_from_slice(&p.bytes);
        img.put64(out, self.scratch)?;
        put32(img, frames, p.frames as u32)?;
        put32(img, flags, p.flags)?;
        if position != 0 {
            img.put64(position, p.position)?;
        }
        if qpc != 0 {
            img.put64(qpc, p.qpc)?;
        }
        p.locked = true;
        Ok(0)
    }
}

#[derive(Default)]
pub(super) struct Captures {
    pub(super) clients: BTreeMap<u64, Loopback>,
    pub(super) active: usize,
}

impl Captures {
    #[inline]
    pub(super) fn before_write(&mut self) {
        if self.active != 0 {
            for cap in self.clients.values_mut().filter(|c| c.running) {
                cap.collect();
            }
        }
    }

    pub(super) fn start_output(&mut self, ep: Endpoint, output: &Output) -> bool {
        if self.active == 0 {
            return output.start();
        }
        for cap in self.clients.values_mut().filter(|c| c.running) {
            cap.collect();
            cap.attach(ep, &output.ring);
        }
        if output.start() {
            return true;
        }
        self.detach(&output.ring);
        false
    }

    pub(super) fn detach(&mut self, ring: &Arc<Ring>) {
        if self.active != 0 {
            for cap in self.clients.values_mut().filter(|c| c.running) {
                cap.collect();
                cap.sources.retain(|s| !Arc::ptr_eq(&s.ring, ring));
            }
        }
    }
}

impl System {
    pub(super) fn poll_capture(&mut self) {
        for cap in self
            .audio
            .captures
            .clients
            .values_mut()
            .filter(|c| c.running)
        {
            if let Some(event) = cap.event {
                cap.collect();
                if std::mem::take(&mut cap.notify) {
                    self.sync.signal(event, true);
                }
            }
        }
    }

    pub(super) fn loopback_client(&mut self, img: &mut Image, op: &str, cpu: &Cpu) -> Result<u64> {
        let [base, b] = [cpu.gpr[1], cpu.gpr[2]];
        let cap = self.audio.captures.clients.get_mut(&base).unwrap();
        cap.collect();
        if cap.lost {
            return Ok(stream::LOST);
        }
        match op {
            "Audio::GetBufferSize" => put32(img, b, cap.capacity as u32),
            "Audio::GetCurrentPadding" => put32(img, b, cap.padding() as u32),
            "Audio::GetStreamLatency" => Ok(NOT_IMPL),
            "Audio::SetEventHandle" => {
                if cap.event.is_none() {
                    return Ok(0x88890011);
                }
                if !self.sync.is_event(b) {
                    return Ok(0x80070006);
                }
                if cap.running {
                    return Ok(stream::NOT_STOPPED);
                }
                cap.event = Some(b);
                Ok(0)
            }
            "Audio::Start" => {
                if cap.running {
                    return Ok(stream::NOT_STOPPED);
                }
                if cap.event.is_some_and(|event| !self.sync.is_event(event)) {
                    return Ok(0x88890014);
                }
                for (client, s) in &self.audio.streams {
                    if s.running {
                        cap.attach(self.audio.objects[client].endpoint.unwrap(), &s.output.ring);
                    }
                }
                self.audio.wave.attach(cap);
                for sink in self.audio.pcm.iter().flatten() {
                    sink.attach(cap);
                }
                cap.collect();
                if cap.lost {
                    cap.sources.clear();
                    return Ok(stream::LOST);
                }
                if cap.padding() == 0 {
                    cap.packet.qpc = self.clock.elapsed().as_nanos() as u64 / 100;
                }
                cap.running = true;
                cap.notify = cap.padding() != 0;
                self.audio.captures.active += 1;
                self.audio.active += 1;
                Ok(0)
            }
            "Audio::Stop" => {
                if !cap.running {
                    return Ok(1);
                }
                cap.sources.clear();
                cap.ready = cap.tail;
                cap.running = false;
                self.audio.captures.active -= 1;
                self.audio.active -= 1;
                Ok(0)
            }
            "Audio::Reset" => {
                if cap.running {
                    return Ok(stream::NOT_STOPPED);
                }
                if cap.packet.locked {
                    return Ok(0x8889000b);
                }
                cap.queue.clear();
                cap.packet.frames = 0;
                cap.expected = Some(cap.tail);
                cap.notify = false;
                Ok(0)
            }
            _ => Err(format!("unsupported loopback client method {op}")),
        }
    }

    pub(super) fn capture_call(&mut self, img: &mut Image, op: &str, cpu: &Cpu) -> Result<u64> {
        let parent = self.audio.objects[&cpu.gpr[1]].owner;
        let cap = self.audio.captures.clients.get_mut(&parent).unwrap();
        match op {
            "Audio::GetNextPacketSize" => {
                if img.writable(cpu.gpr[2], 4).is_err() {
                    return Ok(POINTER);
                }
                cap.collect();
                if cap.lost {
                    return Ok(stream::LOST);
                }
                put32(img, cpu.gpr[2], cap.peek() as u32)
            }
            "Audio::CaptureGetBuffer" => cap.get_buffer(img, cpu),
            "Audio::ReleaseBuffer" => Ok(cap.release(cpu.gpr[2] as u32 as usize)),
            _ => Err(format!("unsupported capture method {op}")),
        }
    }

    pub(super) fn audio_clock(
        &mut self,
        img: &mut Image,
        op: &str,
        cpu: &Cpu,
        ep: Endpoint,
    ) -> Result<u64> {
        let [this, out, qpc] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
        let parent = self.audio.objects[&this].owner;
        let stride = u64::from(ep.channels) * 4;
        if op == "Audio::GetCharacteristics" {
            return put32(img, out, 1);
        }
        if img.writable(out, 8).is_err() {
            return Ok(POINTER);
        }
        let frames = if let Some(cap) = self.audio.captures.clients.get_mut(&parent) {
            cap.collect();
            if cap.lost {
                return Ok(stream::LOST);
            }
            cap.tail
        } else {
            let s = &self.audio.streams[&parent];
            if s.output.ring.lost.load(Acquire) {
                return Ok(stream::LOST);
            }
            s.submitted.saturating_sub(s.output.ring.padding() as u64)
        };
        match op {
            "Audio::GetFrequency" => img.put64(out, stride * u64::from(ep.rate))?,
            "Audio::GetPosition" => {
                if qpc != 0 && img.writable(qpc, 8).is_err() {
                    return Ok(POINTER);
                }
                img.put64(out, frames * stride)?;
                if qpc != 0 {
                    img.put64(qpc, self.counter() / 100)?;
                }
            }
            _ => return Err(format!("unsupported audio clock method {op}")),
        }
        Ok(0)
    }
}
