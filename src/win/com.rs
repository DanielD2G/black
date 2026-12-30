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
    security: bool,
    ole: BTreeMap<u64, u32>,
    drops: BTreeMap<u64, u64>,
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
        self.com.ole.remove(&teb);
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

    fn security(&mut self, cpu: &Cpu, img: &Image) -> Result<u64> {
        if self.com.security {
            return Ok(0x80010119);
        }
        let count = cpu.gpr[2] as i32;
        let sp = cpu.gpr[4];
        let auth = img.read32(sp + 40)?;
        let impersonation = img.read32(sp + 48)?;
        let flags = img.read32(sp + 64)?;
        if count < -1
            || (count > 0 && cpu.gpr[8] == 0)
            || cpu.gpr[9] != 0
            || img.read64(sp + 72)? != 0
            || auth > 6
            || impersonation > 4
            || flags & 0x30 == 0x30
            || flags & 0xc == 0xc
            || (flags & 0x8 != 0 && cpu.gpr[1] == 0)
        {
            return Ok(INVALID);
        }
        // Black has in-process COM only. Don't claim to have registered RPC services.
        if count > 0 {
            return Ok(0x8001011a);
        }
        self.com.security = true;
        Ok(0)
    }

    fn reference(&mut self, img: &Image, ptr: u64, add: bool) -> Result<()> {
        if ptr == 0 {
            return Ok(());
        }
        if let Some(obj) = self.com.objects.get_mut(&ptr) {
            if add {
                obj.refs = obj.refs.saturating_add(1);
            } else {
                self.com_release(ptr);
            }
            return Ok(());
        }
        let table = img.read64(ptr)?;
        let proc = img.read64(
            table
                .checked_add(if add { 8 } else { 16 })
                .ok_or("COM vtable")?,
        )?;
        if !windows::proc_valid(img, proc) {
            return Err("invalid IUnknown method".into());
        }
        self.windows.pending = Some(windows::Callback::Reference(windows::Call {
            proc,
            args: [ptr, 0, 0, 0],
        }));
        Ok(())
    }

    fn medium(&mut self, img: &mut Image, ptr: u64) -> Result<u64> {
        if ptr == 0 {
            return Ok(0);
        }
        let p = img.offset(ptr, 24)?;
        let ty = img.read32(ptr)?;
        let handle = img.read64(ptr + 8)?;
        let owner = img.read64(ptr + 16)?;
        if owner != 0 {
            self.reference(img, owner, false)?;
        } else if handle != 0 {
            let mut cpu = Cpu::default();
            cpu.gpr[1] = handle;
            match ty {
                1 => {
                    self.global_memory("GlobalFree", &cpu, img)?;
                }
                2 => {
                    self.disk("DeleteFileW", &cpu, img, false, &[])?;
                    self.task_free(handle)?;
                }
                4 | 8 => self.reference(img, handle, false)?,
                16 => {
                    self.delete_gdi(img, &cpu)?;
                }
                _ => (),
            }
        }
        img.writable(ptr, 24)?;
        img.mem[p..p + 24].fill(0);
        Ok(0)
    }

    pub(super) fn ole(&mut self, img: &mut Image, cpu: &Cpu, op: &str) -> Result<u64> {
        let [a, b] = [cpu.gpr[1], cpu.gpr[2]];
        match op {
            "ReleaseStgMedium" => self.medium(img, a),
            "OleInitialize" => {
                if a != 0 {
                    return Ok(INVALID);
                }
                if let Some(count) = self.com.ole.get_mut(&img.teb) {
                    *count += 1;
                    return Ok(1);
                }
                match &mut self.apartment {
                    Some((2, n)) => *n += 1,
                    Some(_) => return Ok(0x80010106),
                    None => {
                        self.leave_sta(img.teb);
                        self.apartment = Some((2, 1));
                    }
                }
                self.com.ole.insert(img.teb, 1);
                Ok(0)
            }
            "OleUninitialize" => {
                if let Some(n) = self.com.ole.get_mut(&img.teb) {
                    *n -= 1;
                    if *n == 0 {
                        self.com.ole.remove(&img.teb);
                        self.uninitialize_apartment(img.teb);
                    }
                }
                Ok(0)
            }
            _ if !self.windows.is_window(a) => Ok(0x80040102),
            "RegisterDragDrop" => {
                if !self.com.ole.contains_key(&img.teb) {
                    return Ok(0x8007000e);
                }
                if self.com.drops.contains_key(&a) {
                    return Ok(0x80040101);
                }
                if b == 0 {
                    return Ok(INVALID);
                }
                self.reference(img, b, true)?;
                self.com.drops.insert(a, b);
                Ok(0)
            }
            _ => {
                let Some(target) = self.com.drops.remove(&a) else {
                    return Ok(0x80040100);
                };
                self.reference(img, target, false)?;
                Ok(0)
            }
        }
    }

    pub(super) fn uninitialize_apartment(&mut self, teb: u64) {
        self.apartment = match self.apartment {
            Some((mode, n)) if n > 1 => Some((mode, n - 1)),
            Some((2, _)) => {
                self.leave_sta(teb);
                None
            }
            _ => None,
        };
    }

    pub(super) fn com_call(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        match op {
            "CoInitializeSecurity" => self.security(cpu, img),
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
            "CoCreateFreeThreadedMarshaler" | "RoGetBufferMarshaler" => {
                // Both return an in-process marshaler. The WinRT call has no outer unknown.
                let out = if op == "RoGetBufferMarshaler" { a } else { b };
                if out == 0 || img.put64(out, 0).is_err() {
                    return Ok(POINTER);
                }
                let p = self.com_object(img, Kind::Marshaler)?;
                img.put64(out, p)?;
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

#[test]
fn buffer_marshaler_exposes_imarshal_and_releases_its_reference() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    let mut cpu = Cpu::default();
    cpu.gpr[4] = img.stack - 128;
    let out = img.stack - 256;
    cpu.gpr[1] = out;
    sys.call(
        "api-ms-win-core-winrt-robuffer-l1-1-0.dll!RoGetBufferMarshaler",
        &mut cpu,
        &mut img,
        false,
        &[],
    )
    .unwrap();
    assert_eq!(cpu.gpr[0], 0);
    let p = img.read64(out).unwrap();
    assert_ne!(p, 0);
    assert_eq!(sys.com_query(&mut img, p, MARSHAL, out + 8), Ok(0));
    assert_eq!(img.read64(out + 8), Ok(p));
    assert_eq!(sys.com_release(p), 1);
    assert_eq!(sys.com_release(p), 0);
    assert!(!sys.com.objects.contains_key(&p));
}

#[test]
fn windows_security_initializes_once_per_process() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    let mut cpu = Cpu::default();
    cpu.gpr[4] = img.stack - 128;
    sys.call("ole32.dll!CoInitializeEx", &mut cpu, &mut img, false, &[])
        .unwrap();
    cpu.gpr[2] = u32::MAX.into();
    img.put64(cpu.gpr[4] + 40, 0).unwrap();
    img.put64(cpu.gpr[4] + 48, 3).unwrap();
    let sp = cpu.gpr[4];
    for expected in [0, 0x80010119] {
        cpu.gpr[4] = sp;
        sys.call(
            "ole32.dll!CoInitializeSecurity",
            &mut cpu,
            &mut img,
            false,
            &[],
        )
        .unwrap();
        assert_eq!(cpu.gpr[0], expected);
    }
}

#[test]
fn windows_drag_drop_owns_a_reference_until_revoked() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    let mut cpu = Cpu::default();
    let target = sys.com_object(&mut img, Kind::Marshaler).unwrap();
    let mut call = |op: &str, a, b| {
        cpu.gpr[4] = img.stack - 128;
        cpu.gpr[1] = a;
        cpu.gpr[2] = b;
        sys.call(&format!("ole32.dll!{op}"), &mut cpu, &mut img, false, &[])
            .unwrap();
        cpu.gpr[0]
    };
    assert_eq!(call("CoInitialize", 0, 0), 0);
    assert_eq!(call("RegisterDragDrop", DESKTOP_HWND, target), 0x8007000e);
    assert_eq!(call("OleInitialize", 0, 0), 0);
    assert_eq!(call("RegisterDragDrop", DESKTOP_HWND, target), 0);
    assert_eq!(call("RegisterDragDrop", DESKTOP_HWND, target), 0x80040101);
    assert_eq!(call("RevokeDragDrop", DESKTOP_HWND, 0), 0);
    assert_eq!(call("RevokeDragDrop", DESKTOP_HWND, 0), 0x80040100);
    call("OleUninitialize", 0, 0);
    assert_eq!(sys.com.objects[&target].refs, 1);
    assert_eq!(sys.apartment, Some((2, 1)));
}
