// In-process COM identity and one-shot marshaling for objects managed by Black.
// A foreign vtable cannot be invoked under the system lock.
use super::*;

const UNKNOWN: u128 = 0x46000000000000c00000000000000000;
const THREADING: u128 = UNKNOWN + 0x1ce;
const CALLBACK: u128 = UNKNOWN + 0x1da;
const MARSHAL: u128 = UNKNOWN + 3;
const STREAM: u128 = UNKNOWN + 12;
const POINTER: u64 = 0x80004003;
const NO_INTERFACE: u64 = 0x80004002;
const NOT_INITIALIZED: u64 = 0x800401f0;
const INVALID: u64 = 0x80070057;

fn iid(img: &Image, p: u64) -> Option<u128> {
    let i = img.offset(p, 16).ok()?;
    Some(u128::from_le_bytes(img.mem[i..i + 16].try_into().unwrap()))
}

#[derive(Default)]
pub(super) struct Com {
    servers: u32,
    contexts: BTreeMap<u64, u64>,
    objects: BTreeMap<u64, Object>,
}
struct Object {
    refs: u32,
    kind: Kind,
}
#[derive(Clone, Copy)]
enum Kind {
    Context(u64),
    Callback(u64),
    Marshaler,
    Stream(u64),
}

impl System {
    fn com_object(&mut self, img: &mut Image, kind: Kind) -> Result<u64> {
        if self.com.objects.len() >= 8192 {
            return Ok(0);
        }
        let module = self.module("ole32.dll").ok_or("OLE module missing")?;
        let p = self.alloc(img, 15 * 8)?;
        img.put64(p, p + 8)?;
        for k in 0..14 {
            let op = match (kind, k) {
                (_, 0) => "Com::QueryInterface",
                (_, 1) => "Com::AddRef",
                (_, 2) => "Com::Release",
                (Kind::Context(_), 3) => "Com::GetCurrentApartmentType",
                (Kind::Context(_), 4) => "Com::GetCurrentThreadType",
                (Kind::Callback(_), 3) => "Com::ContextCallback",
                (Kind::Marshaler, 3) => "Com::GetUnmarshalClass",
                (Kind::Marshaler, 4) => "Com::GetMarshalSizeMax",
                (Kind::Marshaler, 8) => "Com::DisconnectObject",
                _ => "Com::Unavailable",
            };
            let method = self.resolve(img, module, op.into())?;
            img.put64(p + (k + 1) * 8, method)?;
        }
        self.com.objects.insert(p, Object { refs: 1, kind });
        Ok(p)
    }

    fn com_release(&mut self, p: u64) -> u64 {
        let Some(obj) = self.com.objects.get_mut(&p) else {
            return 0;
        };
        // A borrowed context token has a reference owned by its apartment.
        if obj.refs > 1
            || matches!(obj.kind, Kind::Context(key) if self.com.contexts.get(&key) == Some(&p))
        {
            obj.refs = obj.refs.saturating_sub(1).max(1);
            return obj.refs as u64;
        }
        let kind = obj.kind;
        self.com.objects.remove(&p);
        self.free(p);
        if let Kind::Stream(target) | Kind::Callback(target) = kind {
            self.com_release(target);
        }
        0
    }

    pub(super) fn leave_sta(&mut self, teb: u64) {
        if let Some(owner) = self.com.contexts.remove(&teb) {
            self.com_release(owner);
        }
    }

    fn com_query(&mut self, img: &mut Image, p: u64, id: u128, out: u64) -> Result<u64> {
        let Some(obj) = self.com.objects.get(&p) else {
            return Ok(NO_INTERFACE);
        };
        let ptr = match (obj.kind, id) {
            (Kind::Callback(owner), UNKNOWN | THREADING) => owner,
            (_, UNKNOWN)
            | (Kind::Context(_), THREADING)
            | (Kind::Marshaler, MARSHAL)
            | (Kind::Stream(_), STREAM)
            | (Kind::Callback(_), CALLBACK) => p,
            (Kind::Context(_), CALLBACK) => {
                let callback = self.com_object(img, Kind::Callback(p))?;
                if callback == 0 {
                    return Ok(0x8007000e);
                }
                let owner = self.com.objects.get_mut(&p).unwrap();
                owner.refs = owner.refs.saturating_add(1);
                img.put64(out, callback)?;
                return Ok(0);
            }
            _ => return Ok(NO_INTERFACE),
        };
        let Some(obj) = self.com.objects.get_mut(&ptr) else {
            return Ok(NO_INTERFACE);
        };
        obj.refs = obj.refs.saturating_add(1);
        img.put64(out, ptr)?;
        Ok(0)
    }

    pub(super) fn com_call(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        match op {
            "CoAddRefServerProcess" | "CoReleaseServerProcess" => {
                self.com.servers = if op == "CoAddRefServerProcess" {
                    self.com.servers.saturating_add(1)
                } else {
                    self.com.servers.saturating_sub(1)
                };
                Ok(self.com.servers as u64)
            }
            "CoGetContextToken" | "CoGetObjectContext" => {
                let token = op == "CoGetContextToken";
                let out = if token { a } else { b };
                if img.put64(out, 0).is_err() {
                    return Ok(POINTER);
                }
                let Some(mode) = self.apartment_kind() else {
                    return Ok(NOT_INITIALIZED);
                };
                let key = if mode == 0 { 0 } else { img.teb };
                let p = if let Some(&p) = self.com.contexts.get(&key) {
                    p
                } else {
                    let p = self.com_object(img, Kind::Context(key))?;
                    if p == 0 {
                        return Ok(0x8007000e);
                    }
                    self.com.contexts.insert(key, p);
                    p
                };
                if token {
                    img.put64(out, p)?;
                    return Ok(0);
                }
                let Some(id) = iid(img, a) else {
                    return Ok(POINTER);
                };
                self.com_query(img, p, id, out)
            }
            "CoCreateFreeThreadedMarshaler" => {
                if img.put64(b, 0).is_err() {
                    return Ok(POINTER);
                }
                let p = self.com_object(img, Kind::Marshaler)?;
                img.put64(b, p)?;
                Ok(if p == 0 { 0x8007000e } else { 0 })
            }
            "CoMarshalInterThreadInterfaceInStream" => {
                if img.put64(c, 0).is_err() || b == 0 {
                    return Ok(POINTER);
                }
                if self.apartment_kind().is_none() {
                    return Ok(NOT_INITIALIZED);
                }
                let Some(id) = iid(img, a) else {
                    return Ok(POINTER);
                };
                if !self.com.objects.get(&b).is_some_and(|o| {
                    matches!(
                        o.kind,
                        Kind::Marshaler | Kind::Context(_) | Kind::Callback(_)
                    )
                }) {
                    return Ok(NO_INTERFACE);
                }
                let hr = self.com_query(img, b, id, c)?;
                if hr != 0 {
                    return Ok(hr);
                }
                let target = img.read64(c)?;
                let stream = self.com_object(img, Kind::Stream(target))?;
                img.put64(c, stream)?;
                if stream == 0 {
                    self.com_release(target);
                    return Ok(0x8007000e);
                }
                Ok(0)
            }
            "CoGetInterfaceAndReleaseStream" => {
                let Some(Kind::Stream(target)) = self.com.objects.get(&a).map(|o| o.kind) else {
                    return Ok(INVALID);
                };
                let hr = if img.put64(c, 0).is_err() {
                    POINTER
                } else if self.apartment_kind().is_none() {
                    NOT_INITIALIZED
                } else if let Some(id) = iid(img, b) {
                    self.com_query(img, target, id, c)?
                } else {
                    POINTER
                };
                self.com_release(a);
                Ok(hr)
            }
            // In-process objects expose no IClientSecurity proxy.
            "CoSetProxyBlanket" => Ok(if a == 0 { INVALID } else { NO_INTERFACE }),
            _ if !self.com.objects.contains_key(&a) => Ok(POINTER),
            "Com::QueryInterface" => {
                if img.put64(c, 0).is_err() {
                    return Ok(POINTER);
                }
                let Some(id) = iid(img, b) else {
                    return Ok(POINTER);
                };
                self.com_query(img, a, id, c)
            }
            "Com::AddRef" => {
                let obj = self.com.objects.get_mut(&a).unwrap();
                obj.refs = obj.refs.saturating_add(1);
                Ok(obj.refs as u64)
            }
            "Com::Release" => Ok(self.com_release(a)),
            "Com::GetCurrentApartmentType" | "Com::GetCurrentThreadType" => {
                let Some(mode) = self.apartment_kind() else {
                    return Ok(NOT_INITIALIZED);
                };
                let Ok(i) = img.writable(b, 4) else {
                    return Ok(POINTER);
                };
                let value: u32 = if op == "Com::GetCurrentThreadType" {
                    u32::from(mode != 0)
                } else if mode == 0 {
                    1
                } else if img.tid == 1 {
                    3
                } else {
                    0
                };
                img.mem[i..i + 4].copy_from_slice(&value.to_le_bytes());
                Ok(0)
            }
            "Com::ContextCallback" => {
                if !windows::proc_valid(img, b) || img.offset(c, 16).is_err() {
                    return Ok(INVALID);
                }
                let Some(mode) = self.apartment_kind() else {
                    return Ok(NOT_INITIALIZED);
                };
                // Invoking an STA callback on another thread would break apartment isolation.
                let key = if mode == 0 { 0 } else { img.teb };
                let Kind::Callback(owner) = self.com.objects[&a].kind else {
                    return Ok(NO_INTERFACE);
                };
                if self.com.contexts.get(&key) != Some(&owner) {
                    return Ok(0x8001010e); // RPC_E_WRONG_THREAD
                }
                self.windows.pending = Some(windows::Callback::Dispatch {
                    call: windows::Call {
                        proc: b,
                        args: [c, 0, 0, 0],
                    },
                    out: None,
                });
                Ok(0)
            }
            "Com::GetUnmarshalClass" | "Com::GetMarshalSizeMax" if d as u32 == 3 => {
                let out = img.read64(cpu.gpr[4] + 56)?;
                if op == "Com::GetUnmarshalClass" {
                    let Ok(i) = img.writable(out, 16) else {
                        return Ok(POINTER);
                    };
                    img.mem[i..i + 16].copy_from_slice(&(UNKNOWN + 0x33a).to_le_bytes());
                } else {
                    let Ok(i) = img.writable(out, 4) else {
                        return Ok(POINTER);
                    };
                    img.mem[i..i + 4].copy_from_slice(&32u32.to_le_bytes());
                }
                Ok(0)
            }
            "Com::DisconnectObject" => Ok(0),
            _ => Ok(0x80004001),
        }
    }
}
