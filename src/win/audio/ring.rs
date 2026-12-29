use crate::win::sync::Parker;
use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::*, fence};
use std::sync::{Arc, Mutex, OnceLock};

// The real-time audio callback never enters the VM or locks a guest event.
// A single consumer forwards coalesced requests to the pinned event object.
#[derive(Default)]
struct Relay {
    parker: Parker,
    signal: Mutex<Option<Box<dyn Fn() + Send>>>,
}

#[derive(Default)]
pub(super) struct Diagnostics {
    held: AtomicBool,
    last_read: AtomicUsize,
    run: AtomicU64,
    gaps: AtomicU64,
    longest: AtomicU64,
    by_state: [AtomicU64; 4],
}

impl Diagnostics {
    pub(super) fn set_held(&self, held: bool) {
        self.held.store(held, Release);
    }

    pub(super) fn end_gap(&self) {
        self.run.store(0, Relaxed);
    }

    // Only the callback updates totals. Any progress since the last miss separates gaps.
    fn record(&self, read: usize, missing: u64, prior_request: bool) {
        let mut run = self.run.load(Relaxed);
        if run == 0 || self.last_read.load(Relaxed) != read {
            self.last_read.store(read, Relaxed);
            self.gaps.store(self.gaps.load(Relaxed) + 1, Relaxed);
            run = 0;
        }
        run += missing;
        self.run.store(run, Relaxed);
        if run > self.longest.load(Relaxed) {
            self.longest.store(run, Relaxed);
        }
        let state = usize::from(prior_request) + 2 * usize::from(self.held.load(Acquire));
        let count = &self.by_state[state];
        count.store(count.load(Relaxed) + missing, Relaxed);
    }
}

impl std::fmt::Display for Diagnostics {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            " gaps={} longest_gap_frames={} missing_neither={} missing_request={} missing_held={} missing_both={}",
            self.gaps.load(Relaxed),
            self.longest.load(Relaxed),
            self.by_state[0].load(Relaxed),
            self.by_state[1].load(Relaxed),
            self.by_state[2].load(Relaxed),
            self.by_state[3].load(Relaxed),
        )
    }
}

struct Alarm {
    mixer: Arc<Parker>,
    // XAudio needs a pass of reserve. DirectSound and waveOut instead
    // name a specific position of the consumer, modulo the read counter.
    position: Option<AtomicUsize>,
}

pub(super) struct Ring {
    relay: OnceLock<Arc<Relay>>,
    // The thread that mixes for this output, once it sleeps until it is called.
    mixer: OnceLock<Alarm>,
    pub(super) diagnostics: Option<Box<Diagnostics>>,
    samples: Box<[AtomicU32]>,
    pub(super) channels: usize,
    pub(super) volume: AtomicU32,
    mask: usize,
    period: usize,
    phase: AtomicUsize,
    last_packet: AtomicUsize,
    read: AtomicUsize,
    write: AtomicUsize,
    pub(super) request: AtomicBool,
    pub(super) lost: AtomicBool,
    pub(super) underruns: AtomicU64,
    pub(super) missing: AtomicU64,
    pub(super) callbacks: AtomicU64,
}

impl Ring {
    pub(super) fn new(capacity: usize, channels: usize, rate: u32) -> Self {
        assert!(capacity.is_power_of_two() && matches!(channels, 1 | 2));
        Self {
            relay: OnceLock::new(),
            mixer: OnceLock::new(),
            diagnostics: None,
            samples: (0..capacity * channels)
                .map(|_| AtomicU32::default())
                .collect(),
            channels,
            volume: AtomicU32::new(u32::MAX),
            mask: capacity - 1,
            period: (rate as usize).div_ceil(100),
            phase: 0.into(),
            last_packet: 0.into(),
            read: 0.into(),
            write: 0.into(),
            request: false.into(),
            lost: false.into(),
            underruns: 0.into(),
            missing: 0.into(),
            callbacks: 0.into(),
        }
    }
    pub(super) fn listen(self: &Arc<Self>, signal: impl Fn() + Send + 'static) -> bool {
        // Setup and Stop are serialized by the owning audio client.
        if self.relay.get().is_none() {
            let relay = Arc::new(Relay::default());
            let worker = relay.clone();
            let output = Arc::downgrade(self);
            if std::thread::Builder::new()
                .name("black-audio-event".into())
                .spawn(move || {
                    loop {
                        worker.parker.park(None);
                        let Some(ring) = output.upgrade() else { break };
                        let guard = worker.signal.lock().unwrap();
                        if let Some(send) = guard.as_ref()
                            && ring.request.swap(false, AcqRel)
                        {
                            send();
                        }
                    }
                })
                .is_err()
            {
                return false;
            }
            assert!(self.relay.set(relay).is_ok());
        }
        let relay = self.relay.get().unwrap();
        *relay.signal.lock().unwrap() = Some(Box::new(signal));
        if self.request.load(Acquire) {
            relay.parker.notify();
        }
        true
    }

    pub(super) fn disconnect(&self) {
        if let Some(relay) = self.relay.get() {
            relay.signal.lock().unwrap().take();
        }
    }

    pub(super) fn request_buffer(&self) {
        self.request.store(true, Release);
        if let Some(relay) = self.relay.get() {
            relay.parker.notify();
        }
    }

    /// From now on the callback wakes this thread whenever it leaves less than a
    /// pass. The caller looks at the padding after this and not before, so that
    /// one of the two sees what the other did. False if another thread is called.
    pub(super) fn wakes(&self, mixer: &Arc<Parker>) -> bool {
        let called = self.mixer.get_or_init(|| Alarm {
            mixer: mixer.clone(),
            position: None,
        });
        fence(SeqCst);
        called.position.is_none() && Arc::ptr_eq(&called.mixer, mixer)
    }

    /// Wake when only `left` frames of the current submission remain. Further
    /// writes must not move the goal. The producer owns the write counter here.
    pub(super) fn wakes_at(&self, mixer: &Arc<Parker>, left: usize) -> bool {
        let alarm = self.mixer.get_or_init(|| Alarm {
            mixer: mixer.clone(),
            position: Some(AtomicUsize::new(0)),
        });
        let Some(position) = &alarm.position else {
            return false;
        };
        if !Arc::ptr_eq(&alarm.mixer, mixer) {
            return false;
        }
        position.store(self.write.load(Relaxed).wrapping_sub(left), Relaxed);
        // Pair with the fence after publishing read or lost. Either the
        // callback sees this position or we see that it has already passed.
        fence(SeqCst);
        !self.lost.load(Acquire) && self.padding() > left
    }

    /// The device is gone, and whoever writes here has to know.
    pub(super) fn lose(&self) {
        self.lost.store(true, Release);
        self.request_buffer();
        fence(SeqCst);
        if let Some(alarm) = self.mixer.get() {
            alarm.mixer.notify();
        }
    }

    pub(super) fn capacity(&self) -> usize {
        self.mask + 1
    }
    pub(super) fn padding(&self) -> usize {
        self.write
            .load(Relaxed)
            .wrapping_sub(self.read.load(Acquire))
    }

    fn spans(&self, position: usize, frames: usize) -> [&[AtomicU32]; 2] {
        let start = (position & self.mask) * self.channels;
        let len = frames * self.channels;
        let first = len.min(self.samples.len() - start);
        [
            &self.samples[start..start + first],
            &self.samples[..len - first],
        ]
    }

    pub(super) fn consumed(&self) -> usize {
        self.read.load(Acquire)
    }

    pub(super) fn has_queued_after(&self, position: usize) -> bool {
        self.write.load(Relaxed) != position
    }

    // The VM is the only writer. Inspect consumed slots before the producer reuses them.
    pub(super) fn played(&self, start: usize, frames: usize) -> impl Iterator<Item = [f32; 2]> {
        self.spans(start, frames).into_iter().flat_map(|span| {
            span.chunks_exact(self.channels).map(|frame| {
                [
                    f32::from_bits(frame[0].load(Relaxed)),
                    if self.channels == 2 {
                        f32::from_bits(frame[1].load(Relaxed))
                    } else {
                        0.0
                    },
                ]
            })
        })
    }

    // Single producer on the VM thread. A callback can only make more room.
    pub(super) fn push(&self, bytes: Option<&[u8]>, frames: usize) {
        if let Some(data) = bytes {
            assert_eq!(data.len(), frames * self.channels * 4);
        }
        unsafe { self.push_guest(bytes.map(<[u8]>::as_ptr), frames) };
    }

    // Safety: bytes, if present, is readable for frames * channels float
    // samples. The guest may return an unaligned buffer.
    pub(super) unsafe fn push_guest(&self, bytes: Option<*const u8>, frames: usize) {
        let write = self.write.load(Relaxed);
        debug_assert!(frames + self.padding() <= self.capacity());
        let [head, tail] = self.spans(write, frames);
        if let Some(data) = bytes {
            let mut src = data.cast::<u32>();
            for span in [head, tail] {
                for cell in span {
                    cell.store(u32::from_le(unsafe { src.read_unaligned() }), Relaxed);
                    src = unsafe { src.add(1) };
                }
            }
        } else {
            for cell in head.iter().chain(tail) {
                cell.store(0, Relaxed);
            }
        }
        self.last_packet.store(frames, Relaxed);
        self.write.store(write.wrapping_add(frames), Release);
    }

    pub(super) fn push_pcm(&self, samples: &[f32]) {
        let write = self.write.load(Relaxed);
        let frames = samples.len() / self.channels;
        debug_assert!(frames + self.padding() <= self.capacity());
        let [head, tail] = self.spans(write, frames);
        let (first, rest) = samples.split_at(head.len());
        for (dst, src) in [(head, first), (tail, rest)] {
            for (cell, sample) in dst.iter().zip(src) {
                cell.store(sample.to_bits(), Relaxed);
            }
        }
        self.last_packet.store(frames, Relaxed);
        self.write.store(write.wrapping_add(frames), Release);
    }

    // Only the native callback reads samples. Publish its progress once per block.
    pub(super) fn fill(&self, out: &mut [MaybeUninit<f32>]) {
        let read = self.read.load(Relaxed);
        let available = self.write.load(Acquire).wrapping_sub(read);
        let frames = out.len() / self.channels;
        let taken = frames.min(available);
        let len = taken * self.channels;
        let [head, tail] = self.spans(read, taken);
        let volume = self.volume.load(Relaxed);
        let (first, rest) = out.split_at_mut(head.len());
        for (dst, src) in [(first, head), (rest, tail)] {
            if volume == u32::MAX {
                for (sample, cell) in dst.iter_mut().zip(src) {
                    sample.write(f32::from_bits(cell.load(Relaxed)));
                }
            } else {
                let gain = [volume as u16, (volume >> 16) as u16].map(|n| f32::from(n) / 65535.);
                for (i, (sample, cell)) in dst.iter_mut().zip(src).enumerate() {
                    sample
                        .write(f32::from_bits(cell.load(Relaxed)) * gain[i & (self.channels - 1)]);
                }
            }
        }
        if taken != frames {
            out[len..].fill(MaybeUninit::new(0.0));
            if let Some(d) = &self.diagnostics {
                d.record(
                    read.wrapping_add(taken),
                    (frames - taken) as u64,
                    self.request.load(Relaxed),
                );
            }
            self.underruns.fetch_add(1, Relaxed);
            self.missing.fetch_add((frames - taken) as u64, Relaxed);
        }
        self.read.store(read.wrapping_add(taken), Release);
        self.callbacks.fetch_add(1, Relaxed);
        fence(SeqCst);
        if let Some(alarm) = self.mixer.get() {
            let due = match &alarm.position {
                Some(position) => (1..=taken).contains(&position.load(Relaxed).wrapping_sub(read)),
                // What this thread sees of the last pass may be old.
                None => available - taken < self.period,
            };
            if due {
                alarm.mixer.notify();
            }
        }
        // WASAPI shared mode runs on a 10 ms engine period. AAudio may request much smaller bursts.
        let phase = self.phase.load(Relaxed) + frames;
        let due = phase >= self.period;
        self.phase
            .store(if due { phase % self.period } else { phase }, Relaxed);
        // A client writing large fixed packets can refill as soon as one full packet fits.
        let free = self.capacity() - available;
        let packet = self.last_packet.load(Relaxed);
        let fits = packet > self.period && free < packet && free + taken >= packet;
        if due || fits || available - taken < 2 * self.period {
            self.request_buffer();
        }
    }
    pub(super) fn reset(&self) {
        if let Some(d) = &self.diagnostics {
            d.end_gap();
        }
        self.read.store(self.write.load(Relaxed), Release);
        self.phase.store(0, Relaxed);
        self.request.store(false, Release);
    }
}

impl Drop for Ring {
    fn drop(&mut self) {
        if let Some(relay) = self.relay.get() {
            relay.parker.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn callback_delivers_before_and_after_rebinding_without_vm_polling() {
        let ring = Arc::new(Ring::new(1024, 2, 48000));
        let (tx, rx) = std::sync::mpsc::channel();
        ring.request_buffer();
        let old = tx.clone();
        assert!(ring.listen(move || old.send(1).unwrap()));
        let timeout = std::time::Duration::from_secs(2);
        assert_eq!(rx.recv_timeout(timeout), Ok(1));
        ring.disconnect();
        ring.fill(&mut [MaybeUninit::uninit(); 64]);
        assert!(ring.listen(move || tx.send(2).unwrap()));
        assert_eq!(rx.recv_timeout(timeout), Ok(2));
        ring.fill(&mut [MaybeUninit::uninit(); 64]);
        assert_eq!(rx.recv_timeout(timeout), Ok(2));
        drop(ring);
        assert_eq!(
            rx.recv_timeout(timeout),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        );
    }

    fn render<const N: usize>(ring: &Ring) -> [f32; N] {
        let mut data = [MaybeUninit::new(-1.0); N];
        ring.fill(&mut data);
        data.map(|x| unsafe { x.assume_init() })
    }

    #[test]
    fn event_period_follows_frames_and_wraps_without_drift() {
        for (rate, burst) in [(48_000, 96), (44_100, 128), (48_000, 512)] {
            let r = Ring::new(4096, 2, rate);
            r.push(None, 4096);
            let mut out = vec![MaybeUninit::new(-1.0); burst * 2];
            let mut events = 0;
            for i in 1..=500 {
                r.fill(&mut out);
                events += usize::from(r.request.swap(false, Acquire));
                assert_eq!(events, i.min(i * burst * 100 / rate as usize));
                assert_eq!(r.padding(), 4096 - burst);
                r.push(None, burst);
            }
            assert_eq!(r.missing.load(Relaxed), 0);
            assert_eq!(r.callbacks.load(Relaxed), 500);
        }
    }

    #[test]
    fn large_packet_requests_as_soon_as_space_is_available() {
        let r = Ring::new(4096, 2, 48_000);
        for _ in 0..4 {
            r.push(None, 1024);
        }
        for i in 1..=14 {
            render::<192>(&r);
            assert_eq!(r.request.swap(false, Acquire), matches!(i, 5 | 10 | 11));
        }
        r.push(None, 1024);
        for i in 15..=23 {
            render::<192>(&r);
            assert_eq!(r.request.swap(false, Acquire), matches!(i, 15 | 20 | 22));
        }
    }

    #[test]
    fn short_padding_requests_early_and_reset_restarts_period() {
        let r = Ring::new(4096, 1, 48_000);
        r.push(None, 1024);
        render::<96>(&r);
        assert!(r.request.swap(false, Acquire));
        r.reset();
        r.push(None, 4096);
        render::<384>(&r);
        assert!(!r.request.load(Acquire));
        render::<96>(&r);
        assert!(r.request.load(Acquire));
    }

    #[test]
    fn a_consumption_alarm_survives_more_writes_wrap_and_device_loss() {
        use std::time::Duration;
        let [mixer, other] = [(); 2].map(|()| Arc::<Parker>::default());
        let ring = Ring::new(1024, 1, 48000);
        ring.read.store(usize::MAX - 399, Relaxed);
        ring.write.store(usize::MAX - 399, Relaxed);
        ring.push(None, 480);
        assert!(ring.wakes_at(&mixer, 80));
        assert!(!ring.wakes_at(&other, 0));
        ring.push(None, 480);
        render::<399>(&ring);
        assert!(!mixer.poll(Duration::ZERO));
        render::<2>(&ring);
        assert!(mixer.poll(Duration::ZERO));
        render::<1>(&ring);
        assert!(!mixer.poll(Duration::ZERO));
        assert!(ring.wakes_at(&mixer, 0));
        ring.lose();
        assert!(mixer.poll(Duration::ZERO));
        assert!(!ring.wakes_at(&mixer, 0));
    }

    #[test]
    fn consumption_racing_registration_cannot_leave_the_server_asleep() {
        use std::time::Duration;
        let ring = Ring::new(8, 1, 48000);
        let mixer = Arc::<Parker>::default();
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for _ in 0..1000 {
                    barrier.wait();
                    render::<1>(&ring);
                    barrier.wait();
                }
            });
            let mut missed = 0;
            for _ in 0..1000 {
                ring.push(None, 1);
                barrier.wait();
                let armed = ring.wakes_at(&mixer, 0);
                barrier.wait();
                let woke = mixer.poll(Duration::ZERO);
                missed += usize::from(armed && !woke);
            }
            assert_eq!(missed, 0);
        });
    }

    #[test]
    fn callback_calls_the_mixer_while_less_than_a_pass_is_left() {
        let ring = Ring::new(2048, 1, 48_000);
        let [mixer, other] = [(); 2].map(|()| Arc::<Parker>::default());
        let called = |parker: &Parker| parker.poll(std::time::Duration::ZERO);
        ring.push(None, 480);
        render::<1>(&ring);
        ring.lose();
        assert!(ring.wakes(&mixer) && !ring.wakes(&other) && ring.wakes(&mixer));
        assert!(!called(&mixer));
        ring.push(None, 482);
        for (left, wake) in [(960, false), (480, false), (479, true), (478, true)] {
            ring.fill(&mut vec![MaybeUninit::uninit(); ring.padding() - left]);
            assert_eq!((ring.padding(), called(&mixer)), (left, wake));
        }
        ring.push(None, 480);
        render::<1>(&ring);
        assert!(!called(&mixer));
        ring.lose();
        assert!(called(&mixer) && !called(&other));
    }

    #[test]
    fn gaps_follow_missing_frames_and_partition_event_and_buffer_state() {
        let mut ring = Ring::new(8, 2, 48_000);
        ring.diagnostics = Some(Box::default());
        let d = ring.diagnostics.as_ref().unwrap();
        ring.push(None, 2);
        render::<6>(&ring);
        render::<4>(&ring);
        d.set_held(true);
        assert!(ring.request.swap(false, AcqRel));
        render::<6>(&ring);
        render::<8>(&ring);
        assert_eq!(ring.underruns.load(Relaxed), 4);
        assert_eq!(ring.missing.load(Relaxed), 10);
        assert_eq!(
            d.to_string(),
            " gaps=1 longest_gap_frames=10 missing_neither=1 missing_request=2 missing_held=3 missing_both=4"
        );
        d.set_held(false);
        ring.push(None, 1);
        render::<4>(&ring);
        assert_eq!(d.gaps.load(Relaxed), 2);
        ring.push(None, 2);
        render::<4>(&ring);
        render::<2>(&ring);
        assert_eq!(d.gaps.load(Relaxed), 3);
        ring.reset();
        render::<2>(&ring);
        d.end_gap();
        render::<2>(&ring);
        assert_eq!(d.gaps.load(Relaxed), 5);
        assert_eq!(d.longest.load(Relaxed), 10);
        assert_eq!(d.by_state.iter().map(|n| n.load(Relaxed)).sum::<u64>(), 14);
    }

    #[test]
    fn diagnostics_leave_pcm_and_event_cadence_unchanged() {
        let plain = Ring::new(4096, 2, 48_000);
        assert!(plain.diagnostics.is_none());
        let mut traced = Ring::new(4096, 2, 48_000);
        traced.diagnostics = Some(Box::default());
        let mut data = [0u8; 8192];
        for i in 0..500 {
            if i % 13 == 0 {
                data.fill((i % 75) as u8);
                for ring in [&plain, &traced] {
                    ring.push(Some(&data), 1024);
                }
            }
            assert_eq!(render::<192>(&plain), render::<192>(&traced));
            if i % 3 == 0 {
                assert_eq!(
                    plain.request.swap(false, AcqRel),
                    traced.request.swap(false, AcqRel)
                );
            }
            assert_eq!(plain.padding(), traced.padding());
            assert_eq!(plain.missing.load(Relaxed), traced.missing.load(Relaxed));
        }
        assert!(plain.missing.load(Relaxed) > 0);
    }

    #[test]
    fn mono_and_stereo_preserve_bits_across_every_wrap_and_short_read() {
        let input = [
            0x8000_0000u32,
            1,
            0x7fc0_1234,
            0x7f80_0000,
            0xff80_0000,
            0x3f80_0000,
            0,
            0x8000_0001,
            0x4000_0000,
            0x7fa0_0012,
            2,
            3,
            4,
            5,
            6,
            7,
        ];
        let bytes = input.map(u32::to_le_bytes);
        for channels in [1, 2] {
            for offset in 0..8 {
                let ring = Ring::new(8, channels, 48_000);
                let start = usize::MAX - 7 + offset;
                ring.read.store(start, Relaxed);
                ring.write.store(start, Relaxed);
                let len = 8 * channels;
                ring.push(Some(&bytes.as_flattened()[..4 * len]), 8);
                assert_eq!(ring.padding(), 8);
                let out = if channels == 1 {
                    render::<9>(&ring).map(f32::to_bits).to_vec()
                } else {
                    render::<18>(&ring).map(f32::to_bits).to_vec()
                };
                assert_eq!(out[..len], input[..len]);
                assert!(out[len..].iter().all(|&bits| bits == 0));
                assert_eq!(ring.missing.load(Relaxed), 1);
                assert_eq!(ring.padding(), 0);
            }
        }
    }

    #[test]
    fn stereo_wrap_silence_and_underflow() {
        let r = Ring::new(4, 2, 48_000);
        let input: [u8; 24] = [1f32, 2., 3., 4., 5., 6.]
            .map(f32::to_le_bytes)
            .as_flattened()
            .try_into()
            .unwrap();
        r.push(Some(&input), 3);
        assert_eq!(render::<4>(&r), [1., 2., 3., 4.]);
        assert!(r.request.swap(false, Acquire));
        assert_eq!(r.padding(), 1);
        r.push(Some(&input), 3);
        assert_eq!(r.padding(), 4);
        assert_eq!(render::<6>(&r), [5., 6., 1., 2., 3., 4.]);
        r.push(None, 1);
        assert_eq!(render::<8>(&r), [5., 6., 0., 0., 0., 0., 0., 0.]);
        assert_eq!(r.underruns.load(Relaxed), 1);
        assert_eq!(r.missing.load(Relaxed), 2);
        r.push(Some(&input), 3);
        r.reset();
        assert_eq!(r.padding(), 0);
        assert!(!r.request.load(Relaxed));
    }
}
