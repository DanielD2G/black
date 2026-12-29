use super::*;
#[cfg(target_os = "android")]
mod android;
mod avrt;
mod capture;
mod host;
#[cfg(target_os = "macos")]
mod mac;
pub(crate) mod packets;
pub(super) mod pcm;
mod ring;
mod stream;
#[cfg(test)]
mod tests;
mod wave;
pub(super) mod winmm;
pub(super) mod work;
use host::Endpoint;

type Guid = [u8; 16];
const fn guid(n: u128) -> Guid {
    let [a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p] = n.to_be_bytes();
    [d, c, b, a, f, e, h, g, i, j, k, l, m, n, o, p]
}
pub(super) const CLASS: Guid = guid(0xbcde0395_e52f_467c_8e3d_c4579291692e);
const UNKNOWN: Guid = guid(0x00000000_0000_0000_c000_000000000046);
const FACTORY: Guid = guid(0x00000001_0000_0000_c000_000000000046);
const ENUMERATOR: Guid = guid(0xa95664d2_9614_4f35_a746_de8db63617e6);
const COLLECTION: Guid = guid(0x0bd7a1be_7a1a_44db_8397_cc5392387b5e);
const DEVICE: Guid = guid(0xd666063f_1587_4e43_81f1_b948e807363f);
const ENDPOINT: Guid = guid(0x1be09788_6894_4089_8586_9a2a6c265ac5);
const STORE: Guid = guid(0x886d8eeb_8cf2_4446_8d02_cdba1dbdcf99);
const CLIENT: Guid = guid(0x1cb9ad4c_dbfa_4c32_b178_c2f568a703b2);
const RENDER: Guid = guid(0xf294acfc_3146_4483_a7bf_addca7c260e2);
const CAPTURE: Guid = guid(0xc8adbd64_e71e_48a0_a4de_185c395cd317);
const CLOCK: Guid = guid(0xcd63314f_3fba_4a1b_812c_ef96358728e7);
const FRIENDLY: Guid = guid(0xa45c254e_df1c_4efd_8020_67d146a850e0);
const DEVICE_FORMAT: Guid = guid(0xf19f064d_082c_4e27_bc73_6882a1bb8e4c);
const OEM_FORMAT: Guid = guid(0xe4870e26_3cc5_4cd2_ba46_ca0a9a70ed04);
const FORMAT_BYTES: usize = 40;
const PROPERTIES: [(Guid, u32); 3] = [(FRIENDLY, 14), (DEVICE_FORMAT, 0), (OEM_FORMAT, 3)];
const POINTER: u64 = 0x80004003;
const NO_INTERFACE: u64 = 0x80004002;
const INVALID_ARG: u64 = 0x80070057;
const NO_DEVICE: u64 = 0x80070490;
const DENIED: u64 = 0x80070005;
const NOT_IMPL: u64 = 0x80004001;
const NOT_INITIALIZED: u64 = 0x88890001;

#[derive(Copy, Clone, PartialEq)]
enum Kind {
    Enumerator,
    Collection,
    Device,
    Endpoint,
    Store,
    Client,
    Render,
    Capture,
    Clock,
    Factory,
    XAudioFactory,
}

impl Kind {
    fn interface(self) -> (Guid, &'static [&'static str]) {
        match self {
            Self::Factory | Self::XAudioFactory => (FACTORY, &["CreateInstance", "LockServer"]),
            Self::Enumerator => (
                ENUMERATOR,
                &[
                    "EnumAudioEndpoints",
                    "GetDefaultAudioEndpoint",
                    "GetDevice",
                    "RegisterEndpointNotificationCallback",
                    "UnregisterEndpointNotificationCallback",
                ],
            ),
            Self::Collection => (COLLECTION, &["GetCount", "Item"]),
            Self::Device => (
                DEVICE,
                &["Activate", "OpenPropertyStore", "GetId", "GetState"],
            ),
            Self::Endpoint => (ENDPOINT, &["GetDataFlow"]),
            Self::Store => (
                STORE,
                &["GetCount", "GetAt", "GetValue", "SetValue", "Commit"],
            ),
            Self::Render => (RENDER, &["GetBuffer", "ReleaseBuffer"]),
            Self::Capture => (
                CAPTURE,
                &["CaptureGetBuffer", "ReleaseBuffer", "GetNextPacketSize"],
            ),
            Self::Clock => (
                CLOCK,
                &["GetFrequency", "GetPosition", "GetCharacteristics"],
            ),
            Self::Client => (
                CLIENT,
                &[
                    "Initialize",
                    "GetBufferSize",
                    "GetStreamLatency",
                    "GetCurrentPadding",
                    "IsFormatSupported",
                    "GetMixFormat",
                    "GetDevicePeriod",
                    "Start",
                    "Stop",
                    "Reset",
                    "SetEventHandle",
                    "GetService",
                ],
            ),
        }
    }
}
struct Object {
    kind: Kind,
    endpoint: Option<Endpoint>,
    refs: u32,
    owner: u64,
}

#[derive(Default)]
pub(super) struct Devices {
    endpoint: Option<Option<Endpoint>>,
    flight: Option<std::sync::Arc<work::Fence>>,
    parallel: bool,
    mix: work::Mix,
    tables: [u64; 11],
    locks: [u32; 2],
    wave: wave::State,
    tasks: avrt::Tasks,
    pcm: [Option<Box<pcm::Sink>>; 2],
    ports: packets::Ports,
    streams: BTreeMap<u64, stream::Stream>,
    captures: capture::Captures,
    active: usize,
    objects: BTreeMap<u64, Object>,
    subscriptions: BTreeSet<(u64, u64)>,
}

fn read_guid(image: &Image, p: u64) -> Result<Guid> {
    let at = image.offset(p, 16)?;
    Ok(image.mem[at..at + 16].try_into().unwrap())
}
fn put32(img: &mut Image, p: u64, v: u32) -> Result<u64> {
    let Ok(at) = img.writable(p, 4) else {
        return Ok(POINTER);
    };
    img.mem[at..at + 4].copy_from_slice(&v.to_le_bytes());
    Ok(0)
}

impl Devices {
    pub(super) fn device_details(&mut self, data: &mut [u8]) -> Option<()> {
        let ep = self.xaudio_endpoint()?;
        data.fill(0);
        for (at, text) in [(0, ep.key().as_str()), (512, ep.name)] {
            for (ch, dst) in text
                .encode_utf16()
                .take(255)
                .zip(data[at..at + 512].as_chunks_mut::<2>().0)
            {
                *dst = ch.to_le_bytes();
            }
        }
        data[1024] = 15;
        data[1028..].copy_from_slice(&ep.format());
        Some(())
    }
}

impl Endpoint {
    fn key(self) -> String {
        format!(
            "{{0.0.0.00000000}}.{{beae6a2e-36d6-4b66-bc50-9aba{:08x}}}",
            self.id
        )
    }
    fn format(self) -> [u8; FORMAT_BYTES] {
        let mut f = [0u8; FORMAT_BYTES];
        let block = self.channels * 4;
        f[..2].copy_from_slice(&0xfffeu16.to_le_bytes());
        f[2..4].copy_from_slice(&self.channels.to_le_bytes());
        f[4..8].copy_from_slice(&self.rate.to_le_bytes());
        f[8..12].copy_from_slice(&(self.rate * u32::from(block)).to_le_bytes());
        f[12..14].copy_from_slice(&block.to_le_bytes());
        f[14..16].copy_from_slice(&32u16.to_le_bytes());
        f[16..18].copy_from_slice(&22u16.to_le_bytes());
        f[18..20].copy_from_slice(&32u16.to_le_bytes());
        f[20] = if self.channels == 2 { 3 } else { 4 };
        f[24..].copy_from_slice(&guid(0x00000003_0000_0010_8000_00aa00389b71));
        f
    }
}
impl System {
    fn audio_table(&mut self, image: &mut Image, kind: Kind) -> Result<u64> {
        let table = self.audio.tables[kind as usize];
        if table != 0 {
            return Ok(table);
        }
        let methods = kind.interface().1;
        let table = self.alloc(image, (3 + methods.len() as u64) * 8)?;
        let ole = self.module("ole32.dll").ok_or("OLE module missing")?;
        for (i, name) in ["QueryInterface", "AddRef", "Release"]
            .iter()
            .chain(methods)
            .enumerate()
        {
            let method = self.resolve(image, ole, format!("Audio::{name}"))?;
            image.put64(table + i as u64 * 8, method)?;
        }
        self.audio.tables[kind as usize] = table;
        Ok(table)
    }

    fn audio_object(
        &mut self,
        img: &mut Image,
        kind: Kind,
        endpoint: Option<Endpoint>,
        out: u64,
    ) -> Result<u64> {
        if img.put64(out, 0).is_err() {
            return Ok(POINTER);
        }
        if self.audio.objects.len() >= 256 {
            return Ok(0x8007000e);
        }
        let table = self.audio_table(img, kind)?;
        let obj = self.alloc(img, 16)?;
        img.put64(obj, table)?;
        if kind == Kind::Device {
            let second = self.audio_table(img, Kind::Endpoint)?;
            img.put64(obj + 8, second)?;
        }
        self.audio.objects.insert(
            obj,
            Object {
                kind,
                endpoint,
                refs: 1,
                owner: 0,
            },
        );
        img.put64(out, obj)?;
        Ok(0)
    }
    pub(super) fn audio_server(
        &mut self,
        dll: &str,
        op: &str,
        cpu: &Cpu,
        img: &mut Image,
    ) -> Result<u64> {
        let legacy = dll == xaudio::LEGACY;
        if op == "DllCanUnloadNow" {
            return Ok(u64::from(
                self.audio.locks[usize::from(legacy)] != 0
                    || legacy && self.xaudio_legacy_live()
                    || self
                        .audio
                        .objects
                        .values()
                        .any(|obj| (obj.kind == Kind::XAudioFactory) == legacy),
            ));
        }
        let [class, iid, out] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
        if img.put64(out, 0).is_err() {
            return Ok(INVALID_ARG);
        }
        if !matches!(read_guid(img, iid), Ok(UNKNOWN | FACTORY)) {
            return Ok(NO_INTERFACE);
        }
        if read_guid(img, class) != Ok(if legacy { xaudio::CLASS } else { CLASS }) {
            return Ok(0x80040111);
        }
        self.audio_object(
            img,
            if legacy {
                Kind::XAudioFactory
            } else {
                Kind::Factory
            },
            None,
            out,
        )
    }

    pub(super) fn audio_enumerator(
        &mut self,
        img: &mut Image,
        context: u32,
        iid: u64,
        out: u64,
    ) -> Result<u64> {
        if context & 1 == 0 {
            return Ok(0x80040154);
        }
        if !matches!(read_guid(img, iid)?, UNKNOWN | ENUMERATOR) {
            return Ok(NO_INTERFACE);
        }
        let endpoint = self.audio.endpoint();
        if self.guest_debug {
            eprintln!("compat audio endpoint={endpoint:?}");
        }
        self.audio_object(img, Kind::Enumerator, endpoint, out)
    }
    fn audio_string(&mut self, img: &mut Image, value: &str, out: u64) -> Result<u64> {
        if img.put64(out, 0).is_err() {
            return Ok(POINTER);
        }
        let bytes: Vec<_> = value
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        let addr = self.task_alloc_bytes(img, bytes.len() as u64)?;
        let at = img.writable(addr, bytes.len())?;
        img.mem[at..at + bytes.len()].copy_from_slice(&bytes);
        img.put64(out, addr)?;
        Ok(0)
    }

    pub(super) fn audio_call(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        self.audio.retire_ports();
        let [this, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        // Each 16-byte object carries its primary interface and an optional IMMEndpoint at +8.
        let base = this & !8;
        let Some(obj) = self.audio.objects.get_mut(&base) else {
            return Ok(POINTER);
        };
        let kind = if base == this {
            obj.kind
        } else if obj.kind == Kind::Device {
            Kind::Endpoint
        } else {
            return Ok(POINTER);
        };
        let ep = obj.endpoint;
        match op {
            "Audio::QueryInterface" => {
                if img.put64(c, 0).is_err() || b == 0 {
                    return Ok(POINTER);
                }
                let iid = read_guid(img, b)?;
                let ptr = if iid == UNKNOWN || iid == obj.kind.interface().0 {
                    base
                } else if obj.kind == Kind::Device && iid == ENDPOINT {
                    base + 8
                } else {
                    return Ok(NO_INTERFACE);
                };
                img.put64(c, ptr)?;
                obj.refs = obj.refs.saturating_add(1);
                return Ok(0);
            }
            "Audio::AddRef" => {
                obj.refs = obj.refs.saturating_add(1);
                return Ok(obj.refs.into());
            }
            "Audio::Release" => return Ok(self.release_audio(base)),
            _ => (),
        }
        match (kind, op) {
            (Kind::Factory | Kind::XAudioFactory, "Audio::CreateInstance") => {
                if img.put64(d, 0).is_err() || c == 0 {
                    return Ok(POINTER);
                }
                if b != 0 {
                    return Ok(0x80040110);
                }
                if kind == Kind::XAudioFactory {
                    return Ok(self.xaudio_legacy_instance(img, 1, c, d));
                }
                self.audio_enumerator(img, 1, c, d)
            }
            (Kind::Factory | Kind::XAudioFactory, "Audio::LockServer") => {
                let locks = &mut self.audio.locks[usize::from(kind == Kind::XAudioFactory)];
                *locks = if b as u32 != 0 {
                    locks.saturating_add(1)
                } else {
                    locks.saturating_sub(1)
                };
                Ok(0)
            }
            (Kind::Enumerator, "Audio::EnumAudioEndpoints") => {
                if img.put64(d, 0).is_err() {
                    return Ok(POINTER);
                }
                if b as u32 > 2 || c as u32 & !15 != 0 {
                    return Ok(INVALID_ARG);
                }
                self.audio_object(
                    img,
                    Kind::Collection,
                    ep.filter(|_| b as u32 != 1 && c & 1 != 0),
                    d,
                )
            }
            (Kind::Enumerator, "Audio::GetDefaultAudioEndpoint") => {
                if img.put64(d, 0).is_err() {
                    return Ok(POINTER);
                }
                if b as u32 > 1 || c as u32 > 2 {
                    return Ok(INVALID_ARG);
                }
                if ep.is_none() || b as u32 == 1 {
                    return Ok(NO_DEVICE);
                }
                self.audio_object(img, Kind::Device, ep, d)
            }
            (Kind::Enumerator, "Audio::GetDevice") => {
                if img.put64(c, 0).is_err() || b == 0 {
                    return Ok(POINTER);
                }
                let id = string(img, b, true)?;
                if !ep.is_some_and(|p| p.key().eq_ignore_ascii_case(&id)) {
                    return Ok(NO_DEVICE);
                }
                self.audio_object(img, Kind::Device, ep, c)
            }
            (Kind::Enumerator, "Audio::RegisterEndpointNotificationCallback") => {
                if b == 0 || img.read64(b).and_then(|v| img.offset(v, 64)).is_err() {
                    return Ok(POINTER);
                }
                if self.audio.subscriptions.len() >= 64 {
                    return Ok(0x8007000e);
                }
                self.audio.subscriptions.insert((base, b));
                Ok(0)
            }
            (Kind::Enumerator, "Audio::UnregisterEndpointNotificationCallback") => {
                if b == 0 {
                    return Ok(POINTER);
                }
                Ok(if self.audio.subscriptions.remove(&(base, b)) {
                    0
                } else {
                    NO_DEVICE
                })
            }
            (Kind::Collection, "Audio::GetCount") => put32(img, b, u32::from(ep.is_some())),
            (Kind::Collection, "Audio::Item") => {
                if img.put64(c, 0).is_err() {
                    return Ok(POINTER);
                }
                if b as u32 != 0 || ep.is_none() {
                    return Ok(INVALID_ARG);
                }
                self.audio_object(img, Kind::Device, ep, c)
            }
            (Kind::Device, "Audio::GetId") => self.audio_string(img, &ep.unwrap().key(), b),
            (Kind::Device, "Audio::GetState") => put32(img, b, 1),
            (Kind::Endpoint, "Audio::GetDataFlow") => put32(img, b, 0),
            (Kind::Device, "Audio::Activate") => {
                let out = img.read64(cpu.gpr[4] + 40)?;
                if img.put64(out, 0).is_err() || b == 0 {
                    return Ok(POINTER);
                }
                if read_guid(img, b)? != CLIENT {
                    return Ok(NO_INTERFACE);
                }
                if c & 1 == 0 || d != 0 {
                    return Ok(INVALID_ARG);
                }
                self.audio_object(img, Kind::Client, ep, out)
            }
            (Kind::Device, "Audio::OpenPropertyStore") => {
                if img.put64(c, 0).is_err() {
                    return Ok(POINTER);
                }
                if b as u32 != 0 {
                    return Ok(DENIED);
                }
                self.audio_object(img, Kind::Store, ep, c)
            }
            (Kind::Store, "Audio::GetCount") => put32(img, b, PROPERTIES.len() as u32),
            (Kind::Store, "Audio::GetAt") => {
                let Some(&(id, pid)) = PROPERTIES.get(b as u32 as usize) else {
                    return Ok(INVALID_ARG);
                };
                let Ok(at) = img.writable(c, 20) else {
                    return Ok(POINTER);
                };
                img.mem[at..at + 16].copy_from_slice(&id);
                put32(img, c + 16, pid)
            }
            (Kind::Store, "Audio::GetValue") => {
                let Ok(at) = img.writable(c, 24) else {
                    return Ok(POINTER);
                };
                img.mem[at..at + 24].fill(0);
                let Ok(key) = img.offset(b, 20) else {
                    return Ok(POINTER);
                };
                let pid = u32::from_le_bytes(img.mem[key + 16..key + 20].try_into().unwrap());
                match (read_guid(img, b)?, pid) {
                    (FRIENDLY, 14) => {
                        self.audio_string(img, ep.unwrap().name, c + 8)?;
                        img.mem[at] = 31;
                    }
                    (DEVICE_FORMAT, 0) | (OEM_FORMAT, 3) => {
                        // The endpoint has one native float format. Clients may
                        // need its channel layout before activating IAudioClient.
                        self.mix_format(img, ep.unwrap(), c + 16)?;
                        img.mem[at + 8..at + 12]
                            .copy_from_slice(&(FORMAT_BYTES as u32).to_le_bytes());
                        img.mem[at] = 65; // VT_BLOB
                    }
                    _ => {}
                }
                Ok(0)
            }
            (Kind::Store, "Audio::SetValue" | "Audio::Commit") => Ok(DENIED),
            (Kind::Client, _) => self.client_call(img, op, cpu, ep.unwrap()),
            (Kind::Render, _) => self.render_call(img, op, cpu),
            (Kind::Capture, _) => self.capture_call(img, op, cpu),
            (Kind::Clock, _) => self.audio_clock(img, op, cpu, ep.unwrap()),
            _ => Err(format!("unsupported audio call {op}")),
        }
    }

    pub(super) fn clear_variant(&mut self, img: &mut Image, p: u64) -> Result<u64> {
        let Ok(at) = img.writable(p, 24) else {
            return Ok(INVALID_ARG);
        };
        let data = &img.mem[at..at + 24];
        match u16::from_le_bytes(data[..2].try_into().unwrap()) {
            0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 10 | 11 | 16..=23 | 64 => (),
            30 | 31 | 72 => {
                let ptr = u64::from_le_bytes(data[8..16].try_into().unwrap());
                self.task_free(ptr)?;
            }
            65 | 0x1011 => {
                let ptr = u64::from_le_bytes(data[16..24].try_into().unwrap());
                self.task_free(ptr)?;
            }
            13 => {
                let ptr = u64::from_le_bytes(data[8..16].try_into().unwrap());
                if ptr != 0 && self.mf_release(ptr).is_err() {
                    return Ok(NOT_IMPL);
                }
            }
            _ => return Ok(NOT_IMPL),
        }
        img.mem[at..at + 24].fill(0);
        Ok(0)
    }
}
