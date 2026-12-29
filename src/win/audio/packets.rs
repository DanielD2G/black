// The render producer and the platform callback share only a pinned ring.
// A slow COM call retires the published ports before it changes a client,
// starts loopback capture or frees guest scratch space.
use super::{Devices, Kind, System, ring::Ring};
use crate::{native::Cpu, vm::fast::Handler};
use std::sync::{Arc, Mutex, atomic::Ordering::Acquire};

pub(crate) type Ports = Option<Arc<[Port]>>;

pub(crate) struct Port {
    client: u64,
    render: u64,
    scratch: u64,
    running: bool,
    output: Arc<Ring>,
    writer: Mutex<Option<Writer>>,
}

struct Writer {
    pending: usize,
    submitted: u64,
}

impl Devices {
    pub(super) fn retire_ports(&mut self) {
        let Some(ports) = self.ports.take() else {
            return;
        };
        for p in ports.iter() {
            let Some(w) = p.writer.lock().unwrap().take() else {
                continue;
            };
            let stream = self.streams.get_mut(&p.client).unwrap();
            stream.pending = w.pending;
            stream.submitted = w.submitted;
        }
    }
}

impl System {
    pub(crate) fn prepare_render(&mut self, snapshot: &mut Ports) {
        let a = &mut self.audio;
        // Loopback needs to drain consumed samples before the next write.
        if !*crate::vm::fast::options::AUDIO
            || a.streams.is_empty()
            || a.captures.active != 0
            || a.flight.is_some()
        {
            *snapshot = None;
            return;
        }
        let ports = a.ports.get_or_insert_with(|| {
            a.objects
                .iter()
                .filter_map(|(&render, o)| {
                    if o.kind != Kind::Render {
                        return None;
                    }
                    let s = a.streams.get(&o.owner)?;
                    Some(Port {
                        client: o.owner,
                        render,
                        scratch: s.scratch,
                        running: s.running,
                        output: s.output.ring.clone(),
                        writer: Mutex::new(Some(Writer {
                            pending: s.pending,
                            submitted: s.submitted,
                        })),
                    })
                })
                .collect()
        });
        if snapshot.as_ref().is_none_or(|old| !Arc::ptr_eq(old, ports)) {
            *snapshot = Some(ports.clone());
        }
    }
}

#[derive(Clone, Copy)]
enum Method {
    Padding,
    Reset,
    Get,
    Release,
}

impl Method {
    fn apply(self, cpu: &Cpu) -> Option<()> {
        // The flight owns this thread's snapshot until it returns to the VM.
        let ports = unsafe { (cpu.fast.audio as *const Ports).as_ref()? }.as_ref()?;
        let [handle, n, arg] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
        let p = ports.iter().find(|p| match self {
            Self::Padding | Self::Reset => p.client == handle,
            _ => p.render == handle,
        })?;
        let mut guard = p.writer.lock().unwrap();
        let w = guard.as_mut()?;
        let ring = &p.output;
        if ring.lost.load(Acquire) {
            return None;
        }
        let frames = n as u32 as usize;
        match self {
            Self::Padding => {
                let out = cpu.fast.write(n, 4)?.cast::<u32>();
                unsafe { out.write_unaligned(ring.padding() as u32) };
                return Some(());
            }
            Self::Reset => {
                // Start and Stop revoke this snapshot before changing running.
                if p.running || w.pending != 0 {
                    return None;
                }
                ring.reset();
                w.submitted = 0;
            }
            Self::Get => {
                if w.pending != 0 || frames > ring.capacity() - ring.padding() {
                    return None;
                }
                let out = cpu.fast.write(arg, 8)?.cast::<u64>();
                unsafe { out.write_unaligned(if frames == 0 { 0 } else { p.scratch }) };
                w.pending = frames;
            }
            Self::Release => {
                if frames != 0 {
                    if frames != w.pending {
                        return None;
                    }
                    let data = match arg as u32 {
                        0 => Some(cpu.fast.read(p.scratch, frames * ring.channels * 4)?),
                        2 => None,
                        _ => return None,
                    };
                    // Successful Get reserved these frames. The client owns
                    // the samples until Release; no guest slice escapes.
                    unsafe { ring.push_guest(data, frames) };
                    w.submitted += frames as u64;
                }
                w.pending = 0;
            }
        }
        if let Some(d) = &ring.diagnostics {
            d.set_held(w.pending != 0);
        }
        Some(())
    }

    fn call(self, cpu: &mut Cpu) -> u32 {
        if self.apply(cpu).is_none() {
            return 1;
        }
        cpu.gpr[0] = 0;
        0
    }
}

pub(crate) fn resolve(name: &str) -> Option<Handler> {
    extern "C" fn padding(cpu: &mut Cpu) -> u32 {
        Method::Padding.call(cpu)
    }
    extern "C" fn get(cpu: &mut Cpu) -> u32 {
        Method::Get.call(cpu)
    }
    extern "C" fn release(cpu: &mut Cpu) -> u32 {
        Method::Release.call(cpu)
    }
    extern "C" fn reset(cpu: &mut Cpu) -> u32 {
        Method::Reset.call(cpu)
    }
    if !*crate::vm::fast::options::AUDIO {
        return None;
    }
    match name {
        "ole32.dll!Audio::Reset" => Some(reset),
        "ole32.dll!Audio::GetCurrentPadding" => Some(padding),
        "ole32.dll!Audio::GetBuffer" => Some(get),
        "ole32.dll!Audio::ReleaseBuffer" => Some(release),
        _ => None,
    }
}
