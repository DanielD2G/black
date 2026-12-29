use super::{
    Cpu, Image, System,
    mf::{
        Guid, Hr, INVALID, NO_INTERFACE, NOT_IMPL, OUT_OF_MEMORY, POINTER, UNKNOWN, Video, arg,
        guid, guid_at, out, put32, put64, read,
    },
};
use std::collections::BTreeMap;
mod graph;
mod seeking;
use graph::Graph;

const CLASS_GRAPH: Guid = guid(0xe436ebb3_524f_11ce_9f53_0020af0ba770);
const CLASS_NO_THREAD: Guid = guid(0xe436ebb8_524f_11ce_9f53_0020af0ba770);
const CLASS_CLOCK: Guid = guid(0xe436ebb1_524f_11ce_9f53_0020af0ba770);
const CLASS_FACTORY: Guid = guid(0x00000001_0000_0000_c000_000000000046);
const IID_GRAPH: Guid = guid(0x56a868a9_0ad4_11ce_b03a_0020af0ba770);
const IID_FILTER_GRAPH: Guid = guid(0x56a8689f_0ad4_11ce_b03a_0020af0ba770);
const IID_GRAPH2: Guid = guid(0x36b73882_c2c8_11cf_8b46_00805f6cef60);
const IID_CONTROL: Guid = guid(0x56a868b1_0ad4_11ce_b03a_0020af0ba770);
const IID_POSITION: Guid = guid(0x56a868b2_0ad4_11ce_b03a_0020af0ba770);
const IID_VIDEO: Guid = guid(0x56a868b5_0ad4_11ce_b03a_0020af0ba770);
const IID_VIDEO2: Guid = guid(0x329bb360_f6ea_11d1_9038_00a0c9697298);
const IID_FILTER: Guid = guid(0x56a86899_0ad4_11ce_b03a_0020af0ba770);
const IID_PERSIST: Guid = guid(0x0000010c_0000_0000_c000_000000000046);
const IID_SEEKING: Guid = guid(0x36b73880_c2c8_11cf_8b46_00805f6cef60);
const IID_CLOCK: Guid = guid(0x56a86897_0ad4_11ce_b03a_0020af0ba770);
const NOT_CONNECTED: u64 = 0x80040209;
const BAD_FILE: u64 = 0x8004022f;
const UNSUPPORTED_STREAM: u64 = 0x80040265;
const NOT_PAUSED: u64 = 0x80040225;
const NOT_STOPPED: u64 = 0x80040224;

const COM: &[&str] = &["QueryInterface", "AddRef", "Release"];
const DISPATCH: &[&str] = &["GetTypeInfoCount", "GetTypeInfo", "GetIDsOfNames", "Invoke"];
const METHODS: [&[&str]; 8] = [
    &[
        "AddFilter",
        "RemoveFilter",
        "EnumFilters",
        "FindFilterByName",
        "ConnectDirect",
        "Reconnect",
        "Disconnect",
        "SetDefaultSyncSource",
        "Connect",
        "Render",
        "RenderFile",
        "AddSourceFilter",
        "SetLogFile",
        "Abort",
        "ShouldOperationContinue",
        "AddSourceFilterForMoniker",
        "ReconnectEx",
        "RenderEx",
    ],
    &[
        "Run",
        "Pause",
        "Stop",
        "GetState",
        "RenderFile",
        "AddSourceFilter",
        "get_FilterCollection",
        "get_RegFilterCollection",
        "StopWhenReady",
    ],
    &[
        "GetClassID",
        "Stop",
        "Pause",
        "Run",
        "GetState",
        "SetSyncSource",
        "GetSyncSource",
    ],
    &[
        "GetCapabilities",
        "CheckCapabilities",
        "IsFormatSupported",
        "QueryPreferredFormat",
        "GetTimeFormat",
        "IsUsingTimeFormat",
        "SetTimeFormat",
        "GetDuration",
        "GetStopPosition",
        "GetCurrentPosition",
        "ConvertTimeFormat",
        "SetPositions",
        "GetPositions",
        "GetAvailable",
        "SetRate",
        "GetRate",
        "GetPreroll",
    ],
    &[
        "get_Duration",
        "put_CurrentPosition",
        "get_CurrentPosition",
        "get_StopTime",
        "put_StopTime",
        "get_PrerollTime",
        "put_PrerollTime",
        "put_Rate",
        "get_Rate",
        "CanSeekForward",
        "CanSeekBackward",
    ],
    &[
        "get_AvgTimePerFrame",
        "get_BitRate",
        "get_BitErrorRate",
        "get_VideoWidth",
        "get_VideoHeight",
        "put_SourceLeft",
        "get_SourceLeft",
        "put_SourceWidth",
        "get_SourceWidth",
        "put_SourceTop",
        "get_SourceTop",
        "put_SourceHeight",
        "get_SourceHeight",
        "put_DestinationLeft",
        "get_DestinationLeft",
        "put_DestinationWidth",
        "get_DestinationWidth",
        "put_DestinationTop",
        "get_DestinationTop",
        "put_DestinationHeight",
        "get_DestinationHeight",
        "SetSourcePosition",
        "GetSourcePosition",
        "SetDefaultSourcePosition",
        "SetDestinationPosition",
        "GetDestinationPosition",
        "SetDefaultDestinationPosition",
        "GetVideoSize",
        "GetVideoPaletteEntries",
        "GetCurrentImage",
        "IsUsingDefaultSource",
        "IsUsingDefaultDestination",
        "GetPreferredAspectRatio",
    ],
    &["GetTime", "AdviseTime", "AdvisePeriodic", "Unadvise"],
    &["CreateInstance", "LockServer"],
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Interface {
    Builder,
    Control,
    Filter,
    Seeking,
    Position,
    Video,
    Clock,
    Factory,
}
const INTERFACES: [Interface; 8] = [
    Interface::Builder,
    Interface::Control,
    Interface::Filter,
    Interface::Seeking,
    Interface::Position,
    Interface::Video,
    Interface::Clock,
    Interface::Factory,
];

impl Interface {
    fn dispatch(self) -> &'static [&'static str] {
        if matches!(self, Self::Control | Self::Position | Self::Video) {
            DISPATCH
        } else {
            &[]
        }
    }

    fn methods(self) -> &'static [&'static str] {
        METHODS[self as usize]
    }

    fn address(self, base: u64) -> u64 {
        base + (self as u64) * 8
    }
}

enum Kind {
    Graph(Graph),
    Clock { last: Option<u64> },
    Factory,
}

struct Object {
    cls: Guid,
    refs: u32,
    kind: Kind,
}

impl Kind {
    fn interface(&self, iid: Guid) -> Hr<Interface> {
        match (self, iid) {
            (Self::Graph(_), IID_FILTER_GRAPH | IID_GRAPH | IID_GRAPH2 | UNKNOWN) => {
                Ok(Interface::Builder)
            }
            (Self::Graph(_), IID_CONTROL) => Ok(Interface::Control),
            (Self::Graph(_), IID_FILTER | IID_PERSIST) => Ok(Interface::Filter),
            (Self::Graph(_), IID_SEEKING) => Ok(Interface::Seeking),
            (Self::Graph(_), IID_POSITION) => Ok(Interface::Position),
            (Self::Graph(_), IID_VIDEO | IID_VIDEO2) => Ok(Interface::Video),
            (Self::Clock { .. }, UNKNOWN | IID_CLOCK) => Ok(Interface::Clock),
            (Self::Factory, UNKNOWN | CLASS_FACTORY) => Ok(Interface::Factory),
            _ => Err(NO_INTERFACE),
        }
    }

    fn interfaces(&self) -> &'static [Interface] {
        match self {
            Self::Graph(_) => &INTERFACES[..6],
            Self::Clock { .. } => &INTERFACES[6..7],
            Self::Factory => &INTERFACES[7..],
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    tables: [u64; 8],
    objects: BTreeMap<u64, Object>,
}

pub(super) fn exports(op: &str) -> bool {
    matches!(
        op,
        "DllGetClassObject" | "AMGetErrorTextA" | "AMGetErrorTextW"
    ) || op.strip_prefix("DShow::").is_some_and(|name| {
        COM.contains(&name)
            || DISPATCH.contains(&name)
            || METHODS.iter().any(|methods| methods.contains(&name))
    })
}

pub(super) fn class(id: &[u8]) -> bool {
    id == CLASS_GRAPH || id == CLASS_NO_THREAD || id == CLASS_CLOCK
}

impl State {
    fn get(&self, ptr: u64) -> Hr<(u64, Interface)> {
        let (&base, obj) = self.objects.range(..=ptr).next_back().ok_or(POINTER)?;
        let interface = *INTERFACES.get(((ptr - base) / 8) as usize).ok_or(POINTER)?;
        if ptr != interface.address(base) || !obj.kind.interfaces().contains(&interface) {
            return Err(POINTER);
        }
        Ok((base, interface))
    }

    fn retain(&mut self, base: u64) -> Hr {
        let obj = self.objects.get_mut(&base).ok_or(POINTER)?;
        obj.refs = obj.refs.saturating_add(1);
        Ok(obj.refs.into())
    }

    fn graph(&mut self, base: u64) -> Hr<&mut Graph> {
        let Kind::Graph(g) = &mut self.objects.get_mut(&base).ok_or(POINTER)?.kind else {
            return Err(NO_INTERFACE);
        };
        Ok(g)
    }
}

impl System {
    fn dshow_table(&mut self, img: &mut Image, interface: Interface) -> Hr {
        let slot = interface as usize;
        if self.dshow.tables[slot] != 0 {
            return Ok(self.dshow.tables[slot]);
        }
        let module = self.module("quartz.dll").ok_or(NOT_IMPL)?;
        let mut bytes = Vec::new();
        for method in COM
            .iter()
            .chain(interface.dispatch())
            .chain(interface.methods())
        {
            let proc = self
                .resolve(img, module, format!("DShow::{method}"))
                .map_err(|_| OUT_OF_MEMORY)?;
            if proc == 0 {
                return Err(NOT_IMPL);
            }
            bytes.extend_from_slice(&proc.to_le_bytes());
        }
        let table = self
            .alloc(img, bytes.len() as u64)
            .map_err(|_| OUT_OF_MEMORY)?;
        out(img, table, bytes.len())?.copy_from_slice(&bytes);
        self.dshow.tables[slot] = table;
        Ok(table)
    }

    fn dshow_new(&mut self, img: &mut Image, cls: Guid, iid: Guid, factory: bool) -> Hr {
        if !class(&cls) {
            return Err(0x80040111);
        }
        let kind = if factory {
            Kind::Factory
        } else if cls == CLASS_CLOCK {
            Kind::Clock { last: None }
        } else {
            Kind::Graph(Graph::default())
        };
        let interface = kind.interface(iid)?;
        if self.dshow.objects.len() >= 256 {
            return Err(OUT_OF_MEMORY);
        }
        let mut bytes = [0u8; 64];
        for &i in kind.interfaces() {
            let at = i as usize * 8;
            bytes[at..at + 8].copy_from_slice(&self.dshow_table(img, i)?.to_le_bytes());
        }
        let base = self.alloc(img, 64).map_err(|_| OUT_OF_MEMORY)?;
        out(img, base, 64)?.copy_from_slice(&bytes);
        self.dshow
            .objects
            .insert(base, Object { cls, refs: 1, kind });
        Ok(interface.address(base))
    }

    fn dshow_release(&mut self, base: u64) -> Hr {
        let obj = self.dshow.objects.get_mut(&base).ok_or(POINTER)?;
        obj.refs -= 1;
        if obj.refs != 0 {
            return Ok(obj.refs.into());
        }
        let obj = self.dshow.objects.remove(&base).unwrap();
        self.free(base);
        if let Kind::Graph(g) = obj.kind
            && let Some(clock) = g.clock
        {
            self.dshow_release(clock)?;
        }
        Ok(0)
    }

    pub(super) fn dshow_instance(
        &mut self,
        img: &mut Image,
        cls: u64,
        ctx: u32,
        iid: u64,
        dest: u64,
    ) -> u64 {
        (|| {
            put64(img, dest, 0)?;
            if ctx & 1 == 0 {
                return Err(0x80040154);
            }
            let ptr = self.dshow_new(img, guid_at(img, cls)?, guid_at(img, iid)?, false)?;
            put64(img, dest, ptr)
        })()
        .unwrap_or_else(|hr| hr)
    }

    pub(super) fn dshow_call(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> u64 {
        self.direct_show(op, cpu, img).unwrap_or_else(|hr| hr)
    }

    fn direct_show(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Hr {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        if op == "DllGetClassObject" {
            put64(img, c, 0)?;
            let ptr = self.dshow_new(img, guid_at(img, a)?, guid_at(img, b)?, true)?;
            return put64(img, c, ptr);
        }
        if matches!(op, "AMGetErrorTextA" | "AMGetErrorTextW") {
            let text = format!("Error: 0x{:x}", a as u32);
            let len = text.len();
            if b == 0 || c as u32 as usize <= len {
                return Ok(0);
            }
            return Ok(
                if super::paths::write(img, b, &text, op.ends_with('W'), len).is_ok() {
                    len as u64
                } else {
                    0
                },
            );
        }
        let method = op.strip_prefix("DShow::").ok_or(NOT_IMPL)?;
        let (base, interface) = self.dshow.get(a)?;
        match method {
            "QueryInterface" => {
                put64(img, c, 0)?;
                let target = self.dshow.objects[&base].kind.interface(guid_at(img, b)?)?;
                self.dshow.retain(base)?;
                return put64(img, c, target.address(base));
            }
            "AddRef" => return self.dshow.retain(base),
            "Release" => return self.dshow_release(base),
            _ if !interface.methods().contains(&method) => return Err(NOT_IMPL),
            _ => {}
        }
        match interface {
            Interface::Factory if method == "CreateInstance" => {
                put64(img, d, 0)?;
                if b != 0 {
                    return Err(0x80040110);
                }
                let ptr =
                    self.dshow_new(img, self.dshow.objects[&base].cls, guid_at(img, c)?, false)?;
                put64(img, d, ptr)
            }
            Interface::Clock if method == "GetTime" => {
                let ticks = self.counter() / 100;
                put64(img, b, ticks)?;
                let Kind::Clock { last } = &mut self.dshow.objects.get_mut(&base).unwrap().kind
                else {
                    return Err(POINTER);
                };
                Ok(u64::from(last.replace(ticks) == Some(ticks)))
            }
            Interface::Seeking | Interface::Position => {
                self.dshow.graph(base)?.seeking(img, cpu, method)
            }
            Interface::Video => self.dshow.graph(base)?.video_call(img, cpu, method),
            Interface::Builder | Interface::Control | Interface::Filter => {
                self.dshow_graph(img, cpu, base, interface, method)
            }
            _ => Err(NOT_IMPL),
        }
    }
}

#[cfg(test)]
mod tests;
