use super::{ring::Ring, *};
use std::cell::RefCell;
use std::sync::{Arc, Mutex, OnceLock, atomic::Ordering::Release};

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
                    input.lost.store(true, Release);
                    input.request_buffer();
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
                ring.lost.store(true, Release);
                ring.request_buffer();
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
        let audio = class
            || match dll {
                "ole32.dll" => op.starts_with("Audio::"),
                "winmm.dll" => op.starts_with("waveOut"),
                "xaudio2_8.dll" | "xaudio2_9.dll" | "dsound.dll" => true,
                _ => false,
            };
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
            return Ok(Some(Box::new(|| {
                let ep = host::output();
                Box::new(move |sys, _| {
                    sys.audio.endpoint = Some(ep);
                    Ok(None)
                })
            })));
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
                    "xaudio2_8.dll" | "xaudio2_9.dll",
                    "XA::CreateMasteringVoice"
                    | "XA::RegisterForCallbacks"
                    | "XA::Start"
                    | "XA::StartEngine"
                    | "XA::CommitChanges"
                    | "XA::SubmitSourceBuffer"
                    | "XA::Release"
                    | "XA::DestroyVoice",
                ) => (self.xaudio_call(dll, op, cpu, img), 0x88960004),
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
impl Output {
    pub(super) fn test(ring: Arc<Ring>) -> Self {
        Self {
            ring,
            native: Arc::new(Mutex::new(None)),
        }
    }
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
