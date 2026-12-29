use super::{ring::Ring, *};
use std::cell::RefCell;
use std::sync::{Arc, Mutex, OnceLock};

#[cfg(target_os = "android")]
use super::android::Output as Native;
#[cfg(target_os = "macos")]
use super::mac::Output as Native;
#[cfg(not(any(target_os = "android", target_os = "macos")))]
use super::stream::Native;

// Native owns the stream handle. Only an exclusive owner touches it, and the
// platform callback retains a separate Arc<Ring>, never a pointer to the VM.
unsafe impl Send for Native {}

pub(in crate::win) type Mix = Vec<[f32; 2]>;
type Command = Box<dyn FnOnce(&mut Mix) -> bool + Send>;
type Done = Box<dyn FnOnce(&mut System, &mut Image) -> Result<Option<u64>> + Send>;
type Job = Box<dyn FnOnce() -> Done + Send>;

thread_local! {
    // Local to preparation only. A batch cannot outlive its dispatch with a
    // borrowed input: all commands are Send + 'static.
    static RECORD: RefCell<Option<Vec<Command>>> = const { RefCell::new(None) };
}

fn record<T>(f: impl FnOnce() -> T) -> (T, Vec<Command>) {
    struct Clear;
    impl Drop for Clear {
        fn drop(&mut self) {
            RECORD.take();
        }
    }
    assert!(RECORD.replace(Some(Vec::new())).is_none());
    let _clear = Clear;
    (f(), RECORD.take().unwrap())
}

pub(in crate::win) fn recording() -> bool {
    RECORD.with_borrow(Option::is_some)
}

pub(in crate::win) fn push(f: impl FnOnce(&mut Mix) + Send + 'static) {
    enqueue(move |mix| {
        f(mix);
        true
    })
}

pub(in crate::win) fn span(mix: &mut Mix, start: usize, frames: usize) -> &mut [[f32; 2]] {
    if mix.len() < start + frames {
        mix.resize(start + frames, [0.; 2]);
    }
    &mut mix[start..start + frames]
}

fn enqueue(f: impl FnOnce(&mut Mix) -> bool + Send + 'static) {
    RECORD.with_borrow_mut(|q| q.as_mut().unwrap().push(Box::new(f)));
}

pub(super) struct Output {
    pub(super) ring: Arc<Ring>,
    native: Arc<Mutex<Option<Native>>>,
}

impl Output {
    pub(super) fn open(ep: Endpoint, ring: Arc<Ring>) -> Option<Self> {
        let native = if recording() {
            let slot = Arc::new(Mutex::new(None));
            let target = slot.clone();
            let input = ring.clone();
            enqueue(move |_| {
                let Some(opened) = Native::open(ep, input.clone()) else {
                    input.lose();
                    return false;
                };
                *target.lock().unwrap() = Some(opened);
                true
            });
            slot
        } else {
            Arc::new(Mutex::new(Some(Native::open(ep, ring.clone())?)))
        };
        Some(Self { ring, native })
    }

    fn control(&self, operation: fn(&Native) -> bool) -> bool {
        if !recording() {
            return self.native.lock().unwrap().as_ref().is_some_and(operation);
        }
        let slot = self.native.clone();
        let ring = self.ring.clone();
        enqueue(move |_| {
            let ok = slot.lock().unwrap().as_ref().is_some_and(operation);
            if !ok {
                ring.lose();
            }
            ok
        });
        true
    }
    pub(super) fn start(&self) -> bool {
        self.control(Native::start)
    }
    pub(super) fn stop(&self) -> bool {
        self.control(Native::stop)
    }
    pub(super) fn failed_open(&self) -> bool {
        self.ring.lost.load(std::sync::atomic::Ordering::Acquire)
            && self.native.try_lock().is_ok_and(|slot| slot.is_none())
    }
}
impl Drop for Output {
    fn drop(&mut self) {
        if recording() {
            let native = self.native.clone();
            push(move |_| drop(native));
        }
    }
}

// Publish before returning to the scheduler: the submitting guest may be
// suspended indefinitely. A peer may apply side effects exactly once, but
// only the submitting thread ever receives the import's return value.
type Apply = Box<dyn FnOnce(&mut System, &mut Image) -> Result<()> + Send>;

#[derive(Default)]
pub(super) struct Fence(OnceLock<Mutex<Option<Apply>>>);

impl Fence {
    fn publish(&self, apply: Apply) {
        let _ = self.0.set(Mutex::new(Some(apply)));
    }

    fn finish(&self, sys: &mut System, img: &mut Image) -> Result<()> {
        let apply = self
            .0
            .get()
            .expect("audio completion before publication")
            .lock()
            .unwrap()
            .take();
        if let Some(apply) = apply {
            sys.audio.flight = None;
            apply(sys, img)?;
        }
        Ok(())
    }

    fn join(self: Arc<Self>) -> Job {
        Box::new(move || {
            self.0.wait();
            Box::new(move |sys, img| {
                self.finish(sys, img)?;
                Ok(None)
            })
        })
    }
}

struct Ticket(Arc<Fence>);
impl Drop for Ticket {
    fn drop(&mut self) {
        if self.0.0.get().is_none() {
            self.0
                .publish(Box::new(|_, _| Err("audio job cancelled".into())));
        }
    }
}

impl Devices {
    pub(super) fn endpoint(&self) -> Option<Endpoint> {
        self.endpoint.unwrap_or_else(host::output)
    }

    fn discover(&mut self, probe: fn() -> Option<Endpoint>) -> Job {
        // Let a peer finish discovery before the caller resumes. An older
        // caller must never restore the endpoint after a device loss.
        let ticket = self.reserve();
        Box::new(move || {
            let ep = probe();
            ticket.0.publish(Box::new(move |sys, _| {
                if sys.audio.endpoint.is_none() {
                    sys.audio.endpoint = Some(ep);
                }
                Ok(())
            }));
            Box::new(move |sys, img| {
                ticket.0.finish(sys, img)?;
                Ok(None)
            })
        })
    }

    fn reserve(&mut self) -> Ticket {
        let fence = Arc::new(Fence::default());
        self.flight = Some(fence.clone());
        Ticket(fence)
    }
}

impl System {
    fn audio_batch(
        &mut self,
        commands: Vec<Command>,
        value: Option<u64>,
        error: u64,
        rollback: impl FnOnce(&mut System, &mut Image) -> Result<()> + Send + 'static,
    ) -> Job {
        let ticket = self.audio.reserve();
        let mut mix = std::mem::take(&mut self.audio.mix);
        Box::new(move || {
            let mut ok = true;
            for command in commands {
                ok &= command(&mut mix);
            }
            ticket.0.publish(Box::new(move |sys, img| {
                sys.audio.mix = mix;
                if !ok {
                    rollback(sys, img)?;
                }
                Ok(())
            }));
            Box::new(move |sys, img| {
                ticket.0.finish(sys, img)?;
                Ok(if ok { value } else { value.map(|_| error) })
            })
        })
    }

    /// The imports that `prepare_audio` may take.
    pub(crate) fn audio_import(dll: &str, op: &str) -> bool {
        match dll {
            "ole32.dll" => op == "CoCreateInstance" || op.starts_with("Audio::"),
            "winmm.dll" => op.starts_with("waveOut"),
            xaudio::LEGACY => op.starts_with("XA::"),
            "xaudio2_8.dll" | "xaudio2_9.dll" | "dsound.dll" => true,
            _ => false,
        }
    }

    pub(crate) fn prepare_audio(
        &mut self,
        dll: &str,
        op: &str,
        cpu: &Cpu,
        img: &mut Image,
    ) -> Result<Option<Job>> {
        let id = cpu.gpr[1];
        let class = if dll == "ole32.dll" && op == "CoCreateInstance" && cpu.gpr[2] == 0 {
            let at = img.offset(id, 16)?;
            let guid = &img.mem[at..at + 16];
            guid == CLASS || super::super::dsound::class(guid)
        } else {
            false
        };
        let audio = class || op != "CoCreateInstance" && Self::audio_import(dll, op);
        if !audio {
            return Ok(None);
        }
        self.audio.parallel = true;
        if let Some(fence) = self.audio.flight.clone() {
            return Ok(Some(fence.join()));
        }
        if self.audio.endpoint.is_none()
            && (class
                || dll == "dsound.dll"
                // XAudio 2.7 can enumerate devices before Initialize. Creating
                // the COM engine itself does not need an output.
                || dll == xaudio::LEGACY && matches!(op, "XA::GetDeviceCount" | "XA::GetDeviceDetails")
                || matches!(
                    op,
                    "XA::CreateMasteringVoice"
                        | "XA::Start"
                        | "XA::SubmitSourceBuffer"
                        | "waveOutOpen"
                        | "waveOutGetNumDevs"
                        | "waveOutGetDevCapsA"
                        | "waveOutGetDevCapsW"
                ))
        {
            return Ok(Some(self.audio.discover(host::output)));
        }

        if dll == "dsound.dll"
            && self.audio.pcm[pcm::Channel::DirectSound as usize].is_some()
            && matches!(
                op,
                "DS::GetStatus" | "DS::GetCurrentPosition" | "DS::SetCurrentPosition" | "DS::Lock"
            )
        {
            // Advancing the cursor can retire the last voice. The buffer
            // operation runs once, including notifications and guest writes.
            let (value, commands) = record(|| self.dsound_call(op, cpu, img));
            if commands.is_empty() {
                // Nothing native to fence, and no reason to borrow the mix buffer.
                return Ok(Some(Box::new(move || {
                    Box::new(move |_, _| Ok(Some(value)))
                })));
            }
            // A failed pause never replaces the buffer operation's HRESULT.
            return Ok(Some(self.audio_batch(
                commands,
                Some(value),
                value,
                |_, _| Ok(()),
            )));
        }

        let (value, commands) = record(|| -> Result<Option<(u64, u64)>> {
            let result = match (dll, op) {
                (
                    "ole32.dll",
                    "Audio::Initialize"
                    | "Audio::Start"
                    | "Audio::Stop"
                    | "Audio::Release"
                    | "Audio::ReleaseBuffer",
                ) => (self.audio_call(op, cpu, img)?, stream::LOST),
                (
                    "winmm.dll",
                    "waveOutOpen" | "waveOutWrite" | "waveOutClose" | "waveOutPause"
                    | "waveOutRestart" | "waveOutReset",
                ) => (self.wave_out(op, cpu, img)?, 6),
                (
                    xaudio::LEGACY | "xaudio2_8.dll" | "xaudio2_9.dll",
                    "XA::CreateMasteringVoice"
                    | "XA::RegisterForCallbacks"
                    | "XA::Start"
                    | "XA::StartEngine"
                    | "XA::CommitChanges"
                    | "XA::SubmitSourceBuffer"
                    | "XA::Release"
                    | "XA::DestroyVoice",
                ) => (self.xaudio_call(dll, op, cpu, img), xaudio::DEVICE_LOST),
                ("dsound.dll", "DS::Play" | "DS::Stop" | "DS::Restore" | "DS::Release") => {
                    (self.dsound_call(op, cpu, img), 0x88780078)
                }
                _ => return Ok(None),
            };
            Ok(Some(result))
        });
        let Some((value, error)) = value? else {
            return Ok(None);
        };
        let init = op == "Audio::Initialize";
        let open = op == "waveOutOpen";
        let handle = if open && value == 0 && !commands.is_empty() {
            img.read64(id)?
        } else {
            0
        };
        Ok(Some(self.audio_batch(
            commands,
            Some(value),
            error,
            move |sys, img| {
                // Discard only the unopened sink. Never pause or close a
                // native stream while publishing a failed import.
                if error == xaudio::DEVICE_LOST
                    && sys.audio.discard_failed_open(pcm::Channel::XAudio)
                {
                    sys.xaudio_lost();
                }
                if init && let Some(stream) = sys.audio.streams.remove(&id) {
                    sys.free(stream.scratch);
                }
                if handle != 0 {
                    sys.audio.wave.failed_open(handle);
                    img.put64(id, 0)?;
                }
                Ok(())
            },
        )))
    }

    pub(crate) fn prepare_mixer(&mut self, img: &Image) -> Option<Job> {
        self.audio.parallel = true;
        if let Some(fence) = &self.audio.flight {
            return fence.0.get().map(|_| fence.clone().join());
        }
        if self.audio.pcm.iter().all(Option::is_none) {
            return None;
        }
        let (_, commands) = record(|| {
            if self.audio.pcm[pcm::Channel::DirectSound as usize].is_some() {
                self.dsound_poll(img);
            }
            if self.audio.pcm[pcm::Channel::XAudio as usize].is_some() {
                self.xaudio_poll(img);
            }
        });
        if commands.is_empty() {
            return None;
        }
        Some(self.audio_batch(commands, None, 0, |_, _| Ok(())))
    }
}

#[cfg(test)]
pub(super) fn test_failed_open(ring: Arc<Ring>) {
    enqueue(move |_| {
        ring.lose();
        false
    });
}

#[cfg(test)]
impl Output {
    pub(super) fn test(ring: Arc<Ring>) -> Self {
        Self {
            ring,
            native: Arc::new(Mutex::new(None)),
        }
    }
}

#[test]
fn xaudio7_discovers_output_on_first_query_and_joins_pending_audio() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    let mut cpu = Cpu::default();
    let cls = img.stack - 64;
    let at = img.writable(cls, 16).unwrap();
    img.mem[at..at + 16].copy_from_slice(&xaudio::CLASS);
    cpu.gpr[1] = cls;
    assert!(
        sys.prepare_audio("ole32.dll", "CoCreateInstance", &cpu, &mut img)
            .unwrap()
            .is_none()
    );
    assert!(!System::audio_import(xaudio::LEGACY, "DllGetClassObject"));
    assert!(!System::audio_import(xaudio::LEGACY, "DllCanUnloadNow"));
    let iid = cls + 16;
    let out = cls + 32;
    let at = img.writable(iid, 16).unwrap();
    img.mem[at..at + 16].copy_from_slice(&UNKNOWN);
    assert_eq!(sys.xaudio_legacy_instance(&mut img, 1, iid, out), 0);
    cpu.gpr[1] = img.read64(out).unwrap();
    let queries = ["XA::GetDeviceCount", "XA::GetDeviceDetails"];
    let details = img.stack - 2048;
    cpu.gpr[8] = details;
    for op in queries {
        // Either query can initiate discovery. Cancelling the job must
        // release the ticket once its error is delivered.
        cpu.gpr[2] = if op == queries[0] { out } else { 0 };
        let probe = sys
            .prepare_audio(xaudio::LEGACY, op, &cpu, &mut img)
            .unwrap()
            .unwrap();
        let peer = sys
            .prepare_audio(xaudio::LEGACY, op, &cpu, &mut img)
            .unwrap()
            .unwrap();
        drop(probe);
        assert!(peer()(&mut sys, &mut img).is_err());
        assert!(sys.audio.flight.is_none());
    }
    assert!(sys.audio.endpoint.is_none());

    for ep in [Endpoint::new(1, 48000, 2, "Test"), None] {
        for op in queries {
            sys.audio.endpoint = Some(ep);
            cpu.gpr[2] = if op == queries[0] { out } else { 0 };
            assert!(
                sys.prepare_audio(xaudio::LEGACY, op, &cpu, &mut img)
                    .unwrap()
                    .is_none()
            );
            let hr = sys.xaudio_call(xaudio::LEGACY, op, &cpu, &mut img);
            if op == queries[0] {
                assert_eq!(hr, 0);
                assert_eq!(img.read32(out).unwrap(), u32::from(ep.is_some()));
            } else if let Some(ep) = ep {
                assert_eq!(hr, 0);
                assert_eq!(img.read32(details + 1032).unwrap(), ep.rate);
            } else {
                assert_eq!(hr, 0x88960001);
            }
            assert_eq!(sys.audio.endpoint, ep.map(Some));
        }
    }

    // Release must go through the batch path. A concurrent import can
    // publish its completion before the releasing thread gets scheduled.
    assert_eq!(
        sys.xaudio_call(xaudio::LEGACY, "XA::AddRef", &cpu, &mut img),
        2
    );
    let release = sys
        .prepare_audio(xaudio::LEGACY, "XA::Release", &cpu, &mut img)
        .unwrap()
        .unwrap();
    let peer = sys
        .prepare_audio(xaudio::LEGACY, queries[1], &cpu, &mut img)
        .unwrap()
        .unwrap();
    let done = release();
    assert_eq!(peer()(&mut sys, &mut img), Ok(None));
    assert!(sys.audio.flight.is_none());
    assert_eq!(done(&mut sys, &mut img), Ok(Some(1)));
    assert_eq!(
        sys.xaudio_call(xaudio::LEGACY, "XA::Release", &cpu, &mut img),
        0
    );
}

#[test]
fn late_discovery_cannot_restore_a_lost_endpoint() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    let first = sys.audio.discover(|| Endpoint::new(1, 48000, 2, "First"));
    let peer = sys.audio.flight.clone().unwrap().join();
    let delayed = first();
    assert_eq!(peer()(&mut sys, &mut img), Ok(None));
    assert_eq!(sys.audio.xaudio_format(), Some((48000, 2)));
    sys.xaudio_lost();
    assert_eq!(sys.audio.endpoint, None);
    let next = sys.audio.discover(|| Endpoint::new(2, 44100, 1, "Next"));
    assert_eq!(next()(&mut sys, &mut img), Ok(None));
    assert_eq!(delayed(&mut sys, &mut img), Ok(None));
    assert_eq!(sys.audio.xaudio_format(), Some((44100, 1)));
}

#[test]
fn peer_can_publish_while_the_submitter_is_suspended() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    let original = sys.audio_batch(vec![Box::new(|_| false)], Some(1), 6, |sys, _| {
        sys.audio.active += 1;
        Ok(())
    });
    let peer = sys
        .prepare_audio("ole32.dll", "Audio::Start", &Cpu::default(), &mut img)
        .unwrap()
        .unwrap();
    let waiting = std::thread::spawn(peer);
    let suspended = original();
    let done = waiting.join().unwrap();
    assert_eq!(done(&mut sys, &mut img), Ok(None));
    assert_eq!(sys.audio.active, 1);
    assert!(sys.audio.flight.is_none());
    let newer = sys.audio_batch(Vec::new(), Some(8), 6, |_, _| Ok(()));
    assert_eq!(suspended(&mut sys, &mut img), Ok(Some(6)));
    assert_eq!(sys.audio.active, 1);
    assert!(sys.audio.flight.is_some());
    assert_eq!(newer()(&mut sys, &mut img), Ok(Some(8)));
    assert!(sys.audio.flight.is_none());
}
