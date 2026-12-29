use super::paths::{CLIENT, NARROW_CLIENT};
use super::{Cpu, Image, Result, set_error, string};
use std::collections::BTreeMap;

const ROOT: &str = r"C:\Program Files (x86)\Steam";
const HKCU: u32 = 0x8000_0001;
const HKLM: u32 = 0x8000_0002;
const START: u64 = 0x8000;
const END: u64 = START + 256;

#[cfg(target_os = "android")]
pub(super) fn is_client(path: &str) -> bool {
    path.eq_ignore_ascii_case(super::paths::client())
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Process,
    Active,
    Install,
}

#[cfg(black_steam)]
#[derive(Default, PartialEq)]
enum Pipe {
    #[default]
    Available,
    Borrowed,
    Connected,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Legacy {
    User,
    Friends,
    Apps,
    Utils,
}

impl Legacy {
    fn lookup(slot: usize, version: &str) -> Option<Self> {
        match (slot, version) {
            (5 | 12, "SteamUser017" | "SteamUser019") => Some(Self::User),
            (8 | 12, "SteamFriends014") => Some(Self::Friends),
            (9 | 12, "SteamUtils007" | "SteamUtils009") => Some(Self::Utils),
            (12 | 15, "STEAMAPPS_INTERFACE_VERSION006") => Some(Self::Apps),
            _ => None,
        }
    }

    // SDK 1.29 and 1.42 have different tails. Only project verified common methods.
    fn target(self) -> (&'static str, &'static [u64]) {
        match self {
            Self::User => ("ISteamUser023", &[0, 1, 2]),
            Self::Friends => ("ISteamFriends017", &[0, 2]),
            Self::Utils => ("ISteamUtils010", &[0, 1, 2, 3, 8, 9, 15, 17, 18]),
            Self::Apps => (
                "ISteamApps008",
                &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 15, 17, 19, 20],
            ),
        }
    }
}

#[derive(Default)]
pub(super) struct Discovery {
    #[cfg(black_steam)]
    client: u64,
    #[cfg(black_steam)]
    legacy: [(u64, u64); 4],
    #[cfg(black_steam)]
    pipe: Pipe,
    #[cfg(black_steam)]
    release_thread: Option<unsafe extern "C" fn(i32)>,
    pid: Option<i32>,
    handles: BTreeMap<u64, Kind>,
}

enum Value {
    Dword(u32),
    Text(&'static str),
}

fn put32(image: &mut Image, va: u64, n: u32) -> Result<()> {
    let p = image.writable(va, 4)?;
    image.mem[p..p + 4].copy_from_slice(&n.to_le_bytes());
    Ok(())
}

impl Value {
    fn query(&self, image: &mut Image, wide: bool, ty: u64, data: u64, size: u64) -> Result<u64> {
        if size == 0 && data != 0 {
            return Ok(87);
        }
        let (kind, len) = match self {
            Self::Dword(_) => (4, 4),
            Self::Text(path) => (1, (path.len() + 1) * if wide { 2 } else { 1 }),
        };
        if ty != 0 {
            put32(image, ty, kind)?
        }
        if size == 0 {
            return Ok(0);
        }
        let p = image.writable(size, 4)?;
        let cap = u32::from_le_bytes(image.mem[p..p + 4].try_into().unwrap()) as usize;
        image.mem[p..p + 4].copy_from_slice(&(len as u32).to_le_bytes());
        if data == 0 {
            return Ok(0);
        }
        if cap < len {
            return Ok(234);
        }
        let p = image.writable(data, len)?;
        let dst = &mut image.mem[p..p + len];
        match self {
            Self::Dword(value) => dst.copy_from_slice(&value.to_le_bytes()),
            Self::Text(path) if wide => {
                for (chunk, c) in dst
                    .as_chunks_mut::<2>()
                    .0
                    .iter_mut()
                    .zip(path.encode_utf16().chain([0]))
                {
                    *chunk = c.to_le_bytes();
                }
            }
            Self::Text(path) => {
                dst[..len - 1].copy_from_slice(path.as_bytes());
                dst[len - 1] = 0;
            }
        }
        Ok(0)
    }
}

impl Discovery {
    #[cfg(black_steam)]
    pub(super) fn attach(&mut self, told: Option<i32>) {
        let named = || std::env::var("BLACK_STEAM_PID").ok()?.parse().ok();
        self.pid = told.or_else(named).filter(|&pid| pid > 1);
    }

    fn live_pid(&self) -> Option<u32> {
        self.pid
            .filter(|&pid| pid > 1 && unsafe { libc::kill(pid, 0) } == 0)
            .map(|p| p as u32)
    }

    /// Whether the Steam client of this session has ended.
    #[cfg(black_steam)]
    pub(super) fn closed(&self) -> bool {
        self.pid.is_some_and(|pid| {
            let missing = unsafe { libc::kill(pid, 0) } != 0;
            missing && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
        })
    }

    fn open(&mut self, kind: Kind) -> Result<u64> {
        let h = (START..END)
            .find(|h| !self.handles.contains_key(h))
            .ok_or("Steam discovery handle limit")?;
        self.handles.insert(h, kind);
        Ok(h)
    }

    #[cfg(black_steam)]
    pub(super) fn virtual_root(root: u32, path: &str) -> bool {
        Self::default().key(root.into(), path).is_some()
    }

    fn key(&self, root: u64, path: &str) -> Option<Kind> {
        let active = r"software\valve\steam\activeprocess";
        let install = r"software\valve\steam";
        let path = path.trim_end_matches('\\');
        if root as u32 == HKCU && path.eq_ignore_ascii_case(active)
            || self.handles.get(&root) == Some(&Kind::Install)
                && path.eq_ignore_ascii_case("activeprocess")
        {
            Some(Kind::Active)
        } else if matches!(root as u32, HKCU | HKLM) && path.eq_ignore_ascii_case(install) {
            Some(Kind::Install)
        } else {
            None
        }
    }

    fn value(&self, key: Kind, name: &str) -> Option<Value> {
        match (key, name) {
            (Kind::Active, "pid") => self.live_pid().map(Value::Dword),
            (Kind::Active, "steamclientdll64") => Some(Value::Text(CLIENT)),
            (Kind::Active, "steamclientdll") if crate::wow::enabled() => {
                Some(Value::Text(NARROW_CLIENT))
            }
            (Kind::Install, "installpath" | "steampath") => Some(Value::Text(ROOT)),
            _ => None,
        }
    }

    pub(super) fn call(
        &mut self,
        dll: &str,
        f: &str,
        cpu: &Cpu,
        image: &mut Image,
        trace: bool,
    ) -> Result<Option<u64>> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let sp = cpu.gpr[4];
        let wide = f.ends_with('W');
        let status = match (dll, f) {
            ("advapi32.dll", "RegOpenKeyExW" | "RegOpenKeyExA") if b != 0 => {
                let path = string(image, b, wide)?;
                let Some(kind) = self.key(a, &path) else {
                    return Ok(None);
                };
                let out = image.read64(sp + 40)?;
                if trace {
                    eprintln!("Steam registry open {path:?}")
                }
                if out == 0 || c as u32 != 0 {
                    87
                } else if d as u32 & 0x000d_0026 != 0 {
                    image.put64(out, 0)?;
                    5
                } else {
                    let h = self.open(kind)?;
                    image.put64(out, h)?;
                    0
                }
            }
            ("advapi32.dll", "RegQueryValueExW" | "RegQueryValueExA")
                if (START..END).contains(&a) =>
            {
                let Some(&kind) = self.handles.get(&a).filter(|v| **v != Kind::Process) else {
                    return Ok(Some(6));
                };
                if c != 0 {
                    return Ok(Some(87));
                }
                let mut name = if b == 0 {
                    String::new()
                } else {
                    string(image, b, wide)?
                };
                name.make_ascii_lowercase();
                if trace {
                    eprintln!("Steam registry query {name:?}")
                }
                match self.value(kind, &name) {
                    Some(value) => value.query(
                        image,
                        wide,
                        d,
                        image.read64(sp + 40)?,
                        image.read64(sp + 48)?,
                    )?,
                    None => 2,
                }
            }
            ("advapi32.dll", "RegCloseKey") if (START..END).contains(&a) => {
                if self
                    .handles
                    .get(&a)
                    .is_some_and(|&kind| kind != Kind::Process)
                {
                    self.handles.remove(&a);
                    0
                } else {
                    6
                }
            }
            ("kernel32.dll" | "kernelbase.dll", "OpenProcess") => {
                if self.live_pid() != Some(c as u32) {
                    set_error(image, 87)?;
                    0
                } else if a as u32 & !0x0010_1410 != 0 {
                    set_error(image, 5)?;
                    0
                } else {
                    self.open(Kind::Process)?
                }
            }
            ("kernel32.dll" | "kernelbase.dll", "GetExitCodeProcess")
                if self.handles.get(&a) == Some(&Kind::Process) =>
            {
                // STILL_ACTIVE. A game that finds Steam closed goes on without it.
                put32(image, b, if self.live_pid().is_some() { 259 } else { 0 })?;
                1
            }
            ("kernel32.dll" | "kernelbase.dll", "CloseHandle")
                if self.handles.get(&a) == Some(&Kind::Process) =>
            {
                self.handles.remove(&a);
                1
            }
            _ => return Ok(None),
        };
        Ok(Some(status))
    }
}

#[cfg(black_steam)]
impl super::System {
    fn legacy_interface(&mut self, image: &mut Image, user: i32, kind: Legacy) -> Result<u64> {
        let (obj, _) = self.discovery.legacy[kind as usize];
        if obj != 0 {
            return Ok(obj);
        }
        let canonical = match kind {
            Legacy::User => self.user_interface(image, user)?,
            Legacy::Friends => self.friends_interface(image, user)?,
            Legacy::Apps => self.apps_interface(image, user)?,
            Legacy::Utils => self.utils_interface(image)?,
        };
        let (target, slots) = kind.target();
        let module = self
            .module("steamclient64.dll")
            .ok_or("Steam client module")?;
        let mut table = [[0u8; 8]; 80];
        for (index, entry) in table.iter_mut().enumerate() {
            let family = if slots.contains(&(index as u64)) {
                "Legacy."
            } else {
                "unsupported legacy "
            };
            *entry = self
                .resolve(image, module, format!("{family}{target}.{index}"))?
                .to_le_bytes();
        }
        let bytes = table.as_flattened();
        let obj = self.alloc(image, 8 + bytes.len() as u64)?;
        image.put64(obj, obj + 8)?;
        let start = image.writable(obj + 8, bytes.len())?;
        image.mem[start..start + bytes.len()].copy_from_slice(bytes);
        self.discovery.legacy[kind as usize] = (obj, canonical);
        Ok(obj)
    }

    fn legacy_call(&mut self, image: &mut Image, cpu: &Cpu, method: &str) -> Result<u64> {
        let [this, arg] = [cpu.gpr[1], cpu.gpr[2]];
        let (tag, _) = method.split_once('.').ok_or("Steam method")?;
        let kind = match tag {
            "ISteamUser023" => Legacy::User,
            "ISteamFriends017" => Legacy::Friends,
            "ISteamApps008" => Legacy::Apps,
            "ISteamUtils010" => Legacy::Utils,
            _ => return Err(format!("unsupported Steam version {tag}")),
        };
        let (obj, canonical) = self.discovery.legacy[kind as usize];
        if this == 0
            || this != obj
            || self.discovery.pipe == Pipe::Available
            || (kind != Legacy::Utils && self.discovery.pipe != Pipe::Connected)
        {
            return Err("inactive Steam interface".into());
        }
        match kind {
            Legacy::User => self.user_call(image, canonical, arg, method, false),
            Legacy::Friends => self.friends_call(image, canonical, arg, method),
            Legacy::Apps => self.apps_call(image, canonical, cpu, method, false),
            Legacy::Utils => self.utils_call(image, canonical, cpu, method),
        }
    }

    pub(super) fn valve_client_call(
        &mut self,
        image: &mut Image,
        cpu: &Cpu,
        method: &str,
    ) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let s = self.steam.as_mut().ok_or("no Steam session")?;
        let (user, pipe) = (s.user, s.pipe);
        if method == "Steam_ReleaseThreadLocalMemory" {
            let release = match self.discovery.release_thread {
                Some(release) => release,
                None => {
                    let p =
                        unsafe { libc::dlsym(s.dll, c"Steam_ReleaseThreadLocalMemory".as_ptr()) };
                    if p.is_null() {
                        return Err("Steam thread-local memory export unavailable".into());
                    }
                    let release = unsafe {
                        std::mem::transmute::<*mut std::ffi::c_void, unsafe extern "C" fn(i32)>(p)
                    };
                    self.discovery.release_thread = Some(release);
                    release
                }
            };
            unsafe { release(a as i32) };
            return Ok(0);
        }
        if method == "CreateInterface" {
            let requested = string(image, a, false)?;
            if !matches!(
                requested.as_str(),
                "SteamClient014"
                    | "SteamClient017"
                    | "SteamClient018"
                    | "SteamClient019"
                    | "SteamClient020"
                    | "SteamClient021"
                    | "SteamClient022"
                    | "SteamClient023"
            ) && !(crate::wow::enabled()
                && requested.starts_with("SteamClient")
                && super::steam::describes(&requested))
            {
                return Err(format!("Steam factory request {requested}"));
            }
            if self.discovery.client == 0 {
                let obj = self.alloc(image, 49 * 8)?;
                let module = self
                    .module("steamclient64.dll")
                    .ok_or("Steam client module")?;
                image.put64(obj, obj + 8)?;
                for i in 0..48 {
                    let addr = self.resolve(image, module, format!("ISteamClient.{i}"))?;
                    image.put64(obj + 8 + 8 * i, addr)?;
                }
                self.discovery.client = obj;
            }
            if b != 0 {
                put32(image, b, 0)?;
            }
            eprintln!("Steam factory connected {requested}");
            return Ok(self.discovery.client);
        }
        if let Some(operation) = method.strip_prefix("Legacy.") {
            return self.legacy_call(image, cpu, operation);
        }
        if a == 0 || a != self.discovery.client {
            return Err(format!("Steam client export {method}"));
        }
        let slot = method
            .strip_prefix("ISteamClient.")
            .and_then(|s| s.parse::<usize>().ok())
            .ok_or_else(|| format!("Steam client export {method}"))?;
        match slot {
            // Session retains the native pipe until shutdown. The guest borrows it for one client connection.
            0 if self.discovery.pipe == Pipe::Available => {
                self.discovery.pipe = Pipe::Borrowed;
                Ok(pipe as u32 as u64)
            }
            1 if self.discovery.pipe == Pipe::Borrowed && b as i32 == pipe => {
                self.discovery.pipe = Pipe::Available;
                Ok(1)
            }
            2 if self.discovery.pipe == Pipe::Borrowed && b as i32 == pipe => {
                s.init()?;
                self.discovery.pipe = Pipe::Connected;
                Ok(user as u32 as u64)
            }
            4 if self.discovery.pipe == Pipe::Connected && b as i32 == user && c as i32 == pipe => {
                self.discovery.pipe = Pipe::Borrowed;
                Ok(0)
            }
            9 if self.discovery.pipe != Pipe::Available && b as i32 == pipe => {
                let version = string(image, c, false)?;
                eprintln!("Steam client interface {version}");
                if crate::wow::enabled() {
                    self.extra_steam_interface(image, user, &version)
                } else if let Some(kind) = Legacy::lookup(slot, &version) {
                    self.legacy_interface(image, user, kind)
                } else if version == "SteamUtils011" {
                    self.extra_steam_interface(image, user, &version)
                } else if version == "SteamUtils010" {
                    self.utils_interface(image)
                } else if super::steam::gaps() {
                    self.extra_steam_interface(image, user, &version)
                } else {
                    Err(format!("Steam client interface {version}"))
                }
            }
            5 | 8 | 10..=18
                if self.discovery.pipe == Pipe::Connected
                    && b as i32 == user
                    && c as i32 == pipe =>
            {
                let version = string(image, d, false)?;
                if crate::wow::enabled() {
                    return self.extra_steam_interface(image, user, &version);
                }
                if let Some(kind) = Legacy::lookup(slot, &version) {
                    return self.legacy_interface(image, user, kind);
                }
                match (slot, version.as_str()) {
                    (5 | 12, "SteamUser023") => self.user_interface(image, user),
                    (8 | 12, "SteamFriends017") => self.friends_interface(image, user),
                    (12 | 15, "STEAMAPPS_INTERFACE_VERSION008") => self.apps_interface(image, user),
                    (12, "SteamUtils010") => self.utils_interface(image),
                    (12, _)
                    | (8, "SteamFriends018")
                    | (15, "STEAMAPPS_INTERFACE_VERSION009")
                    | (17, "STEAMREMOTESTORAGE_INTERFACE_VERSION016")
                    | (18, "STEAMSCREENSHOTS_INTERFACE_VERSION003") => {
                        self.extra_steam_interface(image, user, &version)
                    }
                    (13, _) if super::steam_stats::count(&version).is_some() => {
                        self.extra_steam_interface(image, user, &version)
                    }
                    _ if super::steam::gaps() => self.extra_steam_interface(image, user, &version),
                    _ => Err(format!("Steam client slot {slot} interface {version}")),
                }
            }
            _ => Err(format!(
                "unsupported {method} or invalid Steam session handles"
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_views_expose_only_shared_slots() {
        for (slot, version, tag, last) in [
            (5, "SteamUser017", "ISteamUser023", 2),
            (12, "SteamUser019", "ISteamUser023", 2),
            (8, "SteamFriends014", "ISteamFriends017", 2),
            (9, "SteamUtils007", "ISteamUtils010", 18),
            (12, "SteamUtils009", "ISteamUtils010", 18),
            (15, "STEAMAPPS_INTERFACE_VERSION006", "ISteamApps008", 20),
        ] {
            let (mapped, indices) = Legacy::lookup(slot, version).unwrap().target();
            assert_eq!(mapped, tag);
            assert_eq!(indices.iter().max(), Some(&last));
            assert!(Legacy::lookup(11, version).is_none());
        }
        assert!(Legacy::lookup(9, "SteamUtils010").is_none());
        assert!(Legacy::lookup(15, "SteamUser019").is_none());
    }

    fn image() -> Image {
        Image {
            base: 0x1000,
            gs: 0x1000,
            teb: 0x1000,
            tid: 1,
            main_len: 4096,
            permissions: vec![4],
            readonly_end: 0,
            missed: Default::default(),
            pe_hashes: vec![],
            mem: crate::pe::arena::Arena::new(4096, false).unwrap(),
            stack: 0x1c00,
            stack_reserve: 0,
            large_addresses: false,
            windows: vec![].into(),
            tls: vec![],
            tls_template: vec![],
            tls_size: 0,
            entry: 0,
            exports: None,
            version: None,
            imports: BTreeMap::new(),
            iat: vec![],
            exec: vec![].into(),
        }
    }

    #[test]
    fn requested_lengths_and_utf16_terminator() {
        let mut image = image();
        let value = Value::Text(CLIENT);
        let expected = ((CLIENT.len() + 1) * 2) as u64;
        assert_eq!(value.query(&mut image, true, 0x1100, 0, 0x1110), Ok(0));
        assert_eq!(image.read64(0x1100), Ok(1));
        assert_eq!(image.read64(0x1110), Ok(expected));
        image.put64(0x1110, expected - 1).unwrap();
        image.put64(0x1200, u64::MAX).unwrap();
        assert_eq!(
            value.query(&mut image, true, 0x1100, 0x1200, 0x1110),
            Ok(234)
        );
        assert_eq!(image.read64(0x1200), Ok(u64::MAX));
        assert_eq!(value.query(&mut image, true, 0x1100, 0x1200, 0x1110), Ok(0));
        assert_eq!(string(&image, 0x1200, true).as_deref(), Ok(CLIENT));
        assert_eq!(image.read64(0x1200 + expected - 2), Ok(0));
        assert_eq!(
            value.query(&mut image, false, 0x1100, 0x1200, 0x1110),
            Ok(0)
        );
        assert_eq!(image.read64(0x1110), Ok(expected / 2));
        assert_eq!(string(&image, 0x1200, false).as_deref(), Ok(CLIENT));
    }

    #[test]
    fn registry_is_read_only_and_uses_live_pid() {
        let mut image = image();
        let mut cpu = Cpu::default();
        let path = b"Software\\Valve\\Steam\\ActiveProcess\0";
        image.mem[0x100..0x100 + path.len()].copy_from_slice(path);
        image.mem[0x200..0x204].copy_from_slice(b"Pid\0");
        let mut d = Discovery::default();
        assert!(d.value(Kind::Active, "pid").is_none());
        d.pid = Some(std::process::id() as i32);
        cpu.gpr[1] = HKCU as i32 as i64 as u64;
        cpu.gpr[2] = 0x1100;
        cpu.gpr[4] = image.stack;
        cpu.gpr[9] = 0x20006;
        image.put64(image.stack + 40, 0x1300).unwrap();
        assert_eq!(
            d.call("advapi32.dll", "RegOpenKeyExA", &cpu, &mut image, false),
            Ok(Some(5))
        );
        assert!(d.handles.is_empty());
        cpu.gpr[9] = 0x20019;
        assert_eq!(
            d.call("advapi32.dll", "RegOpenKeyExA", &cpu, &mut image, false),
            Ok(Some(0))
        );
        cpu.gpr[1] = image.read64(0x1300).unwrap();
        cpu.gpr[2] = 0x1200;
        cpu.gpr[9] = 0x1320;
        image.put64(image.stack + 40, 0x1330).unwrap();
        image.put64(image.stack + 48, 0x1340).unwrap();
        image.put64(0x1340, 4).unwrap();
        assert_eq!(
            d.call("advapi32.dll", "RegQueryValueExA", &cpu, &mut image, false),
            Ok(Some(0))
        );
        assert_eq!(image.read64(0x1320), Ok(4));
        assert_eq!(image.read64(0x1330), Ok(std::process::id() as u64));
        assert_eq!(
            d.call("advapi32.dll", "RegCloseKey", &cpu, &mut image, false),
            Ok(Some(0))
        );
        assert_eq!(
            d.call("advapi32.dll", "RegCloseKey", &cpu, &mut image, false),
            Ok(Some(6))
        );
        cpu.gpr[1] = 0x1000;
        cpu.gpr[8] = std::process::id() as u64;
        let process = d
            .call("kernel32.dll", "OpenProcess", &cpu, &mut image, false)
            .unwrap()
            .unwrap();
        assert_ne!(process, 0);
        cpu.gpr[1] = process;
        cpu.gpr[2] = 0x1330;
        assert_eq!(
            d.call(
                "kernel32.dll",
                "GetExitCodeProcess",
                &cpu,
                &mut image,
                false
            ),
            Ok(Some(1))
        );
        assert_eq!(image.read64(0x1330), Ok(259));
        assert_eq!(
            d.call("kernel32.dll", "CloseHandle", &cpu, &mut image, false),
            Ok(Some(1))
        );
        assert!(d.handles.is_empty());
    }
}
