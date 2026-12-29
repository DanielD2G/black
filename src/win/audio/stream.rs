pub(super) use super::work::Output;
use super::{ring::Ring, *};
use std::sync::{
    Arc,
    atomic::Ordering::{AcqRel, Acquire, Relaxed},
};

#[cfg(not(any(target_os = "android", target_os = "macos")))]
pub(super) struct Native {
    pub(super) ring: Arc<Ring>,
}
#[cfg(not(any(target_os = "android", target_os = "macos")))]
impl Native {
    pub(super) fn open(_: Endpoint, _: Arc<Ring>) -> Option<Self> {
        None
    }
    pub(super) fn start(&self) -> bool {
        false
    }
    pub(super) fn stop(&self) -> bool {
        false
    }
}

const LOOPBACK: u32 = 0x20000;
const EVENT: u32 = 0x40000;
pub(super) const LOST: u64 = 0x88890004;
pub(super) const NOT_STOPPED: u64 = 0x88890005;
pub(super) const OUT_OF_ORDER: u64 = 0x88890007;
const UNSUPPORTED: u64 = 0x88890008;

pub(super) struct Stream {
    pub(super) output: Output,
    forwarded: bool,
    event_mode: bool,
    event: u64,
    pub(super) running: bool,
    pub(super) scratch: u64,
    pub(super) pending: usize,
    pub(super) submitted: u64,
    next_report: u64,
}

impl Stream {
    fn forward(&mut self, sync: &crate::win::sync::Sync) {
        self.forwarded = *crate::vm::fast::options::AUDIO
            && self.running
            && self.event_mode
            && sync
                .output_signal(self.event)
                .is_some_and(|deliver| self.output.ring.listen(deliver));
    }

    fn set_pending(&mut self, frames: usize) {
        self.pending = frames;
        if let Some(d) = &self.output.ring.diagnostics {
            d.set_held(frames != 0);
        }
    }

    fn stats(&self) {
        let ring = &self.output.ring;
        eprintln!(
            "compat audio capacity={} submitted={} callbacks={} padding={} underruns={} missing_frames={}{}",
            ring.capacity(),
            self.submitted,
            ring.callbacks.load(Relaxed),
            ring.padding(),
            ring.underruns.load(Relaxed),
            ring.missing.load(Relaxed),
            ring.diagnostics
                .as_deref()
                .map_or_else(String::new, ToString::to_string),
        );
    }
}

impl Endpoint {
    fn matches(self, img: &Image, fmt: u64) -> bool {
        let Ok(at) = img.offset(fmt, 18) else {
            return false;
        };
        let f = &img.mem[at..at + 18];
        let expected = self.format();
        match u16::from_le_bytes(f[..2].try_into().unwrap()) {
            3 => f[2..16] == expected[2..16] && f[16..] == [0, 0],
            0xfffe => img.offset(fmt, 40).is_ok() && img.mem[at..at + 40] == expected,
            _ => false,
        }
    }
}

impl System {
    #[inline]
    pub(crate) fn poll_audio(&mut self) {
        if self.audio.active == 0 {
            return;
        }
        if self.audio.captures.active != 0 {
            self.poll_capture();
        }
        for s in self.audio.streams.values_mut() {
            if s.running && s.event != 0 && !s.forwarded {
                let ring = &s.output.ring;
                if ring.request.load(Relaxed) && ring.request.swap(false, AcqRel) {
                    self.sync.signal(s.event, true);
                    if self.guest_debug {
                        let callbacks = ring.callbacks.load(Relaxed);
                        if callbacks >= s.next_report {
                            s.stats();
                            s.next_report = callbacks.saturating_add(256);
                        }
                    }
                }
            }
        }
    }
    pub(crate) fn forward_audio(&mut self) {
        for stream in self.audio.streams.values_mut() {
            stream.forward(&self.sync);
        }
    }

    pub(crate) fn audio_active(&self) -> bool {
        if !*crate::vm::fast::options::AUDIO {
            return self.audio.active != 0;
        }
        self.audio.captures.active != 0
            || self
                .audio
                .streams
                .values()
                .any(|s| s.running && s.event_mode && !s.forwarded)
    }

    pub(crate) fn audio_timer(&self) -> bool {
        if !*crate::vm::fast::options::AUDIO {
            return self.audio.active != 0;
        }
        self.audio.captures.active != 0
            || self.audio.streams.values().any(|s| {
                s.running && s.event_mode && (!s.forwarded || self.sync.needs_scan(s.event))
            })
    }

    pub(crate) fn waiting_audio(&self) -> bool {
        self.audio.active != 0
            && (self.audio.streams.values().any(|s| {
                s.running
                    && s.event != 0
                    && self.sync.waiting_event(s.event)
                    && !s.output.ring.lost.load(Acquire)
            }) || self.audio.captures.active != 0
                && self.audio.captures.clients.values().any(|s| {
                    s.running && !s.lost && s.event.is_some_and(|h| self.sync.waiting_event(h))
                }))
    }

    pub(super) fn release_audio(&mut self, base: u64) -> u64 {
        let object = self.audio.objects.get_mut(&base).unwrap();
        object.refs -= 1;
        if object.refs != 0 {
            return object.refs.into();
        }
        let object = self.audio.objects.remove(&base).unwrap();
        match object.kind {
            Kind::Enumerator => self.audio.subscriptions.retain(|(owner, _)| *owner != base),
            Kind::Client => {
                if let Some(s) = self.audio.streams.remove(&base) {
                    s.output.ring.disconnect();
                    if s.running {
                        if self.audio.captures.active != 0 {
                            s.output.stop();
                            self.audio.captures.detach(&s.output.ring);
                        }
                        self.audio.active -= 1;
                        if self.guest_debug {
                            s.stats();
                        }
                    }
                    self.free(s.scratch);
                } else if let Some(cap) = self.audio.captures.clients.remove(&base) {
                    if cap.running {
                        self.audio.active -= 1;
                        self.audio.captures.active -= 1;
                    }
                    self.free(cap.scratch);
                }
            }
            Kind::Render | Kind::Capture | Kind::Clock => {
                if object.kind == Kind::Render {
                    self.audio
                        .streams
                        .get_mut(&object.owner)
                        .unwrap()
                        .set_pending(0);
                } else if object.kind == Kind::Capture {
                    self.audio
                        .captures
                        .clients
                        .get_mut(&object.owner)
                        .unwrap()
                        .release(0);
                }
                self.release_audio(object.owner);
            }
            _ => (),
        }
        self.free(base);
        0
    }

    fn initialize_audio(&mut self, img: &mut Image, cpu: &Cpu, ep: Endpoint) -> Result<u64> {
        let (client, mode, flags, duration) =
            (cpu.gpr[1], cpu.gpr[2] as u32, cpu.gpr[8] as u32, cpu.gpr[9]);
        if self.audio.streams.contains_key(&client)
            || self.audio.captures.clients.contains_key(&client)
        {
            return Ok(0x88890002);
        }
        if mode != 0 {
            return Ok(0x8889000e);
        }
        if flags & !(EVENT | LOOPBACK) != 0 {
            return Ok(0x88890021);
        }
        let period = img.read64(cpu.gpr[4] + 40)?;
        let fmt = img.read64(cpu.gpr[4] + 48)?;
        if fmt == 0 {
            return Ok(POINTER);
        }
        if period != 0 || duration > 10_000_000 {
            return Ok(INVALID_ARG);
        }
        if !ep.matches(img, fmt) {
            return Ok(UNSUPPORTED);
        }
        if flags & LOOPBACK != 0 {
            if self.audio.captures.clients.len() >= 4 {
                return Ok(0x8007000e);
            }
            let period = u64::from(ep.rate).div_ceil(100);
            let capacity = (duration * u64::from(ep.rate))
                .div_ceil(10_000_000)
                .max(3 * period);
            let scratch = self.alloc(img, period * 4 * u64::from(ep.channels))?;
            self.audio.captures.clients.insert(
                client,
                capture::Loopback::new(
                    ep,
                    capacity as usize,
                    scratch,
                    flags & EVENT != 0,
                    self.counter_origin,
                ),
            );
            return Ok(0);
        }
        if self.audio.streams.len() >= 4 {
            return Ok(0x8007000e);
        }
        let frames = (duration * u64::from(ep.rate))
            .div_ceil(10_000_000)
            .max(1024)
            .next_power_of_two();
        let mut ring = Ring::new(frames as usize, ep.channels as usize, ep.rate);
        if self.guest_debug && flags & EVENT != 0 {
            ring.diagnostics = Some(Box::default());
        }
        let ring = Arc::new(ring);
        let Some(output) = Output::open(ep, ring) else {
            return Ok(LOST);
        };
        let scratch = self.alloc(img, frames * 4 * u64::from(ep.channels))?;
        self.audio.streams.insert(
            client,
            Stream {
                output,
                forwarded: false,
                event_mode: flags & EVENT != 0,
                event: 0,
                running: false,
                scratch,
                pending: 0,
                submitted: 0,
                next_report: 256,
            },
        );
        if self.guest_debug {
            eprintln!(
                "compat audio initialized rate={} channels={} frames={frames} flags={flags:#x}",
                ep.rate, ep.channels
            );
        }
        Ok(0)
    }

    pub(super) fn mix_format(&mut self, img: &mut Image, ep: Endpoint, out: u64) -> Result<u64> {
        if img.put64(out, 0).is_err() {
            return Ok(POINTER);
        }
        let format = ep.format();
        let p = self.task_alloc_bytes(img, format.len() as u64)?;
        let at = img.writable(p, format.len())?;
        img.mem[at..at + format.len()].copy_from_slice(&format);
        img.put64(out, p)?;
        Ok(0)
    }

    pub(super) fn client_call(
        &mut self,
        img: &mut Image,
        op: &str,
        cpu: &Cpu,
        ep: Endpoint,
    ) -> Result<u64> {
        let [base, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        match op {
            "Audio::GetMixFormat" => return self.mix_format(img, ep, b),
            "Audio::IsFormatSupported" => {
                if b as u32 != 0 {
                    return Ok(UNSUPPORTED);
                }
                if c == 0 || img.put64(d, 0).is_err() {
                    return Ok(POINTER);
                }
                if ep.matches(img, c) {
                    return Ok(0);
                }
                self.mix_format(img, ep, d)?;
                return Ok(1);
            }
            "Audio::GetDevicePeriod" => {
                if b == 0 && c == 0 {
                    return Ok(POINTER);
                }
                for out in [b, c] {
                    if out != 0 && img.put64(out, 100_000).is_err() {
                        return Ok(POINTER);
                    }
                }
                return Ok(0);
            }
            "Audio::Initialize" => return self.initialize_audio(img, cpu, ep),
            "Audio::GetService" => return self.audio_service(img, base, ep, b, c),
            _ => (),
        }
        let Some(stream) = self.audio.streams.get_mut(&base) else {
            if self.audio.captures.clients.contains_key(&base) {
                return self.loopback_client(img, op, cpu);
            }
            return Ok(NOT_INITIALIZED);
        };
        let ring = &stream.output.ring;
        if ring.lost.load(Acquire) {
            return Ok(LOST);
        }
        match op {
            "Audio::GetBufferSize" => put32(img, b, ring.capacity() as u32),
            "Audio::GetCurrentPadding" => put32(img, b, ring.padding() as u32),
            "Audio::GetStreamLatency" => Ok(NOT_IMPL),
            "Audio::SetEventHandle" => {
                if !stream.event_mode {
                    return Ok(0x88890011);
                }
                if !self.sync.is_event(b) {
                    return Ok(0x80070006);
                }
                if stream.running {
                    return Ok(NOT_STOPPED);
                }
                stream.event = b;
                Ok(0)
            }
            "Audio::Start" => {
                if stream.running {
                    return Ok(NOT_STOPPED);
                }
                if stream.event_mode && !self.sync.is_event(stream.event) {
                    return Ok(0x88890014);
                }
                if !self.audio.captures.start_output(ep, &stream.output) {
                    return Ok(LOST);
                }
                stream.running = true;
                if img.mem.on_code_write.is_some() {
                    stream.forward(&self.sync);
                }
                self.audio.active += 1;
                Ok(0)
            }
            "Audio::Stop" => {
                if !stream.running {
                    return Ok(1);
                }
                if !stream.output.stop() {
                    return Ok(LOST);
                }
                self.audio.captures.detach(ring);
                if let Some(d) = &ring.diagnostics {
                    d.end_gap();
                }
                ring.disconnect();
                stream.forwarded = false;
                stream.running = false;
                self.audio.active -= 1;
                if self.guest_debug {
                    stream.stats();
                }
                Ok(0)
            }
            "Audio::Reset" => {
                if stream.running {
                    return Ok(NOT_STOPPED);
                }
                if stream.pending != 0 {
                    return Ok(0x8889000b);
                }
                ring.reset();
                stream.submitted = 0;
                Ok(0)
            }
            _ => Err(format!("unsupported audio client method {op}")),
        }
    }

    fn audio_service(
        &mut self,
        img: &mut Image,
        base: u64,
        ep: Endpoint,
        iid: u64,
        out: u64,
    ) -> Result<u64> {
        if img.put64(out, 0).is_err() || iid == 0 {
            return Ok(POINTER);
        }
        let capture = if let Some(cap) = self.audio.captures.clients.get_mut(&base) {
            cap.collect();
            if cap.lost {
                return Ok(LOST);
            }
            true
        } else {
            let Some(stream) = self.audio.streams.get(&base) else {
                return Ok(NOT_INITIALIZED);
            };
            if stream.output.ring.lost.load(Acquire) {
                return Ok(LOST);
            }
            false
        };
        let kind = match read_guid(img, iid) {
            Ok(CAPTURE) if capture => Kind::Capture,
            Ok(RENDER) if !capture => Kind::Render,
            Ok(CAPTURE | RENDER) => return Ok(0x88890003),
            Ok(CLOCK) => Kind::Clock,
            Ok(_) => return Ok(NO_INTERFACE),
            Err(_) => return Ok(POINTER),
        };
        if let Some((&addr, obj)) = self
            .audio
            .objects
            .iter_mut()
            .find(|(_, obj)| obj.owner == base && obj.kind == kind)
        {
            obj.refs = obj.refs.saturating_add(1);
            img.put64(out, addr)?;
            return Ok(0);
        }
        let result = self.audio_object(img, kind, Some(ep), out)?;
        if result == 0 {
            let addr = img.read64(out)?;
            self.audio.objects.get_mut(&addr).unwrap().owner = base;
            let parent = self.audio.objects.get_mut(&base).unwrap();
            parent.refs = parent.refs.saturating_add(1);
        }
        Ok(result)
    }

    pub(super) fn render_call(&mut self, img: &mut Image, op: &str, cpu: &Cpu) -> Result<u64> {
        let [base, frames, arg] = [cpu.gpr[1], u64::from(cpu.gpr[2] as u32), cpu.gpr[8]];
        let frames = frames as usize;
        let parent = self.audio.objects[&base].owner;
        let stream = self
            .audio
            .streams
            .get_mut(&parent)
            .ok_or("missing audio client")?;
        let ring = &stream.output.ring;
        if ring.lost.load(Acquire) {
            return Ok(LOST);
        }
        match op {
            "Audio::GetBuffer" => {
                if img.put64(arg, 0).is_err() {
                    return Ok(POINTER);
                }
                if stream.pending != 0 {
                    return Ok(OUT_OF_ORDER);
                }
                if frames > ring.capacity() - ring.padding() {
                    return Ok(0x88890006);
                }
                if frames != 0 {
                    img.put64(arg, stream.scratch)?;
                    stream.set_pending(frames);
                }
                Ok(0)
            }
            "Audio::ReleaseBuffer" => {
                if frames == 0 {
                    stream.set_pending(0);
                    return Ok(0);
                }
                if stream.pending == 0 {
                    return Ok(OUT_OF_ORDER);
                }
                if frames != stream.pending {
                    return Ok(0x88890009);
                }
                let bytes = frames * ring.channels * 4;
                let data = match arg as u32 {
                    0 => {
                        let i = img.offset(stream.scratch, bytes)?;
                        Some(&img.mem[i..i + bytes])
                    }
                    2 => None,
                    _ => return Ok(INVALID_ARG),
                };
                self.audio.captures.before_write();
                if work::recording() {
                    let samples = data.map(<[u8]>::to_vec);
                    let ring = ring.clone();
                    work::push(move |_| ring.push(samples.as_deref(), frames));
                } else {
                    ring.push(data, frames);
                }
                stream.submitted += frames as u64;
                stream.set_pending(0);
                Ok(0)
            }
            _ => Err(format!("unsupported render client method {op}")),
        }
    }
}

#[test]
fn detached_release_buffer_copies_before_publication() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    let scratch = img.stack - 256;
    let ep = Endpoint::new(1, 48000, 2, "Test").unwrap();
    let ring = Arc::new(Ring::new(8, 2, 48000));
    sys.audio.objects.insert(
        80,
        Object {
            kind: Kind::Render,
            endpoint: Some(ep),
            refs: 1,
            owner: 11,
        },
    );
    sys.audio.streams.insert(
        11,
        Stream {
            output: Output::test(ring.clone()),
            forwarded: false,
            event_mode: false,
            event: 0,
            running: false,
            scratch,
            pending: 1,
            submitted: 0,
            next_report: 256,
        },
    );
    let mut cpu = Cpu::default();
    cpu.gpr[1] = 80;
    cpu.gpr[2] = 1;
    img.put64(scratch, 0x3f800000bf000000).unwrap();
    let job = sys
        .prepare_audio("ole32.dll", "Audio::ReleaseBuffer", &cpu, &mut img)
        .unwrap()
        .unwrap();
    assert_eq!(ring.padding(), 0);
    img.put64(scratch, 0).unwrap();
    let done = std::thread::spawn(job).join().unwrap();
    assert_eq!(done(&mut sys, &mut img), Ok(Some(0)));
    assert_eq!(ring.padding(), 1);
    assert_eq!(ring.played(0, 1).next(), Some([-0.5, 1.]));
    assert_eq!(sys.audio.streams[&11].submitted, 1);
}

#[test]
fn pinned_packets_preserve_pending_samples_and_reject_stale_render_handles() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    let ring = Arc::new(Ring::new(8, 2, 48000));
    let ep = Endpoint::new(1, 48000, 2, "Test").unwrap();
    let scratch = img.stack - 256;
    for (handle, kind, owner) in [(32, Kind::Client, 0), (80, Kind::Render, 32)] {
        sys.audio.objects.insert(
            handle,
            Object {
                kind,
                endpoint: Some(ep),
                refs: 2,
                owner,
            },
        );
    }
    sys.audio.streams.insert(
        32,
        Stream {
            output: Output::test(ring.clone()),
            forwarded: false,
            event_mode: false,
            event: 0,
            running: false,
            scratch,
            pending: 0,
            submitted: 0,
            next_report: 256,
        },
    );
    let mut cpu = Cpu::default();
    let mut snapshot = None;
    sys.prepare_render(&mut snapshot);
    cpu.fast.audio = std::ptr::from_ref(&snapshot) as usize;
    cpu.fast.mem = img.jit_base() as usize;
    cpu.fast.len = img.jit_len();
    let out = img.stack - 128;
    let get = packets::resolve("ole32.dll!Audio::GetBuffer").unwrap();
    let release = packets::resolve("ole32.dll!Audio::ReleaseBuffer").unwrap();
    let padding = packets::resolve("ole32.dll!Audio::GetCurrentPadding").unwrap();
    cpu.gpr[1] = 80;
    cpu.gpr[2] = 1;
    cpu.gpr[8] = u64::MAX;
    assert_eq!(get(&mut cpu), 1);
    cpu.gpr[8] = out;
    assert_eq!(get(&mut cpu), 0);
    assert_eq!(img.read64(out).unwrap(), scratch);
    img.put64(scratch, 0x3f800000bf000000).unwrap();
    cpu.gpr[8] = 0;
    cpu.gpr[2] = 2;
    assert_eq!(release(&mut cpu), 1);
    cpu.gpr[2] = 1;
    assert_eq!(release(&mut cpu), 0);
    assert_eq!(ring.played(0, 1).next(), Some([-0.5, 1.]));
    cpu.gpr[1] = 32;
    cpu.gpr[2] = out;
    assert_eq!(padding(&mut cpu), 0);
    assert_eq!(img.read64(out).unwrap() as u32, 1);
    cpu.gpr[1] = 80;
    cpu.gpr[2] = 1;
    cpu.gpr[8] = out;
    assert_eq!(get(&mut cpu), 0);
    cpu.gpr[8] = 2;
    assert_eq!(
        sys.audio_call("Audio::ReleaseBuffer", &cpu, &mut img),
        Ok(0)
    );
    assert_eq!(release(&mut cpu), 1);
    assert_eq!(sys.audio.streams[&32].submitted, 2);
    assert_eq!(ring.played(1, 1).next(), Some([0., 0.]));
    sys.prepare_render(&mut snapshot);
    cpu.fast.audio = std::ptr::from_ref(&snapshot) as usize;
    cpu.gpr[1] = 32;
    assert_eq!(
        packets::resolve("ole32.dll!Audio::Reset").unwrap()(&mut cpu),
        0
    );
    assert_eq!(ring.padding(), 0);
    sys.audio.retire_ports();
    assert_eq!(sys.audio.streams[&32].submitted, 0);
}
