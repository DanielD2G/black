use super::*;
use std::collections::VecDeque;
use std::ffi::{CString, c_char, c_void};
use steam_manual::{Dispatch, Message, Native};
type Interface = *mut *mut *mut c_void;

pub(super) struct Session {
    get: unsafe extern "C" fn(i32, *mut Message, *mut u64) -> bool,
    free: unsafe extern "C" fn(i32),
    result: unsafe extern "C" fn(i32, u64, *mut u8, i32, i32, *mut bool) -> bool,
    manual: Option<Box<Dispatch>>,
    pub(super) dll: *mut c_void,
    pub(super) client: Interface,
    pub(super) pipe: i32,
    pub(super) user: i32,
    apps: Interface,
    extra: BTreeMap<String, (Interface, u64)>,
    groups: sockets::Groups,
    /// Methods of the interfaces of a 32-bit program.
    tables: BTreeMap<String, Vec<table::Method>>,
    /// What `steam_version` found.
    versions: BTreeMap<String, Option<&'static str>>,
    guest_apps: u64,
    guest_friends: u64,
    friends17: Interface,
    persona: u64,
    guest_utils: u64,
    utils10: Interface,
    utils11: Interface,
    guest_user: u64,
    user23: Interface,
    apps8: Interface,
    languages: [u64; 2],
    stats: steam_stats::Access,
    texts: BTreeMap<Vec<u8>, u64>,
    /// Events of Black for the game, with their kind.
    own: VecDeque<(i32, Vec<u8>)>,
    pub(super) initialized: bool,
    pub(super) app: u32,
}

// These method offsets are scoped to the specific Steamworks interface versions requested below.
macro_rules! method {
    ($object:expr,$index:expr,$signature:ty) => {{ std::mem::transmute::<*mut c_void, $signature>((*$object).add($index).read()) }};
}

mod effect;
mod netutils;
mod sockets;
mod table;

/// Whether the methods of a version are known.
#[cfg(black_steam)]
pub(super) fn describes(version: &str) -> bool {
    table::methods(version).is_some()
}

const SCREENSHOTS: &str = "STEAMSCREENSHOTS_INTERFACE_VERSION003";
/// No Steam Input: in version 007 Init fails and there are no controllers, so the game reads
/// them through XInput. Init, Shutdown, RunFrame, BNewDataAvailable, GetConnectedControllers,
/// TriggerVibration, SetLEDColor, GetInputTypeForHandle.
const NO_INPUT: [usize; 8] = [0, 1, 3, 5, 6, 30, 33, 37];

/// Another version of the native client, or null.
unsafe fn client(dll: *mut c_void, version: &std::ffi::CStr) -> Interface {
    let factory = unsafe { libc::dlsym(dll, c"CreateInterface".as_ptr()) };
    if factory.is_null() {
        return std::ptr::null_mut();
    }
    type Create = unsafe extern "C" fn(*const c_char, *mut i32) -> Interface;
    let create = unsafe { std::mem::transmute::<*mut c_void, Create>(factory) };
    unsafe { create(version.as_ptr(), std::ptr::null_mut()) }
}

fn unavailable(cause: &str) -> Option<Session> {
    eprintln!("Steam unavailable: {cause}. Achievements and statistics will not be saved");
    None
}

impl steam_init::Client for Session {
    fn provides(&self, kind: steam_init::Interface, version: &std::ffi::CStr) -> bool {
        use steam_init::Interface as Kind;
        let object = unsafe {
            match kind {
                Kind::Utils => method!(
                    self.client,
                    9,
                    unsafe extern "C" fn(Interface, i32, *const c_char) -> Interface
                )(self.client, self.pipe, version.as_ptr()),
                _ => {
                    let slot = match kind {
                        Kind::User => 5,
                        Kind::Friends => 8,
                        Kind::Apps => 15,
                        Kind::Generic => 12,
                        Kind::Utils => unreachable!(),
                    };
                    method!(
                        self.client,
                        slot,
                        unsafe extern "C" fn(Interface, i32, i32, *const c_char) -> Interface
                    )(self.client, self.user, self.pipe, version.as_ptr())
                }
            }
        };
        !object.is_null()
    }

    fn initialize(&mut self) -> Result<()> {
        self.init()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        drop(self.manual.take());
        unsafe {
            if let Some(&(native, _)) = self.extra.get(sockets::VERSION) {
                self.groups.close(native);
            }
            if self.user != 0 {
                method!(self.client, 4, unsafe extern "C" fn(Interface, i32, i32))(
                    self.client,
                    self.user,
                    self.pipe,
                )
            }
            if self.pipe != 0 {
                method!(self.client, 1, unsafe extern "C" fn(Interface, i32) -> bool)(
                    self.client,
                    self.pipe,
                );
            }
        }
    }
}

/// The files a game keeps through Steam are saves as well.
fn hold_cloud(version: &str) {
    if version.starts_with("STEAMREMOTESTORAGE_") {
        waits::saves();
    }
}

impl Session {
    pub(super) fn init_manual(&mut self) {
        if self.manual.is_none() {
            self.manual = Some(Box::new(Dispatch::new(Native {
                user: self.user,
                pipe: self.pipe,
                client: self.client.cast(),
                run: unsafe { method!(self.client, 19, unsafe extern "C" fn(*mut c_void)) },
                get: self.get,
                free: self.free,
                result: self.result,
            })));
        }
    }

    pub(super) fn init(&mut self) -> Result<()> {
        if !unsafe { method!(self.apps, 0, unsafe extern "C" fn(Interface) -> bool)(self.apps) } {
            return Err("Steam did not confirm current game subscription".into());
        }
        self.initialized = true;
        eprintln!(
            "Steam API connected to current user, achievements {:?}",
            self.stats
        );
        Ok(())
    }

    /// Connect as the game that Steam launched. `None` means that Steam cannot answer now,
    /// and the game goes on without it. A wrong game or a missing license is an error.
    pub(super) fn connect(expected: u32) -> Result<Option<Self>> {
        for var in ["SteamAppId", "SteamGameId"] {
            if std::env::var(var).ok().and_then(|v| v.parse().ok()) != Some(expected) {
                return Err(format!("Steam launch required for {expected} ({var})"));
            }
        }
        let root = std::env::var("BLACK_STEAM_ROOT").map_err(|_| "no Steam installation")?;
        let lib = CString::new(format!("{root}/androidarm64/libsteamclient.so"))
            .map_err(|_| "Steam path")?;
        unsafe {
            let dll = libc::dlopen(lib.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
            if dll.is_null() {
                return Ok(unavailable("could not load Valve ARM64 client"));
            }
            let get = libc::dlsym(dll, c"Steam_BGetCallback".as_ptr());
            let free = libc::dlsym(dll, c"Steam_FreeLastCallback".as_ptr());
            let result = libc::dlsym(dll, c"Steam_GetAPICallResult".as_ptr());
            if get.is_null() || free.is_null() || result.is_null() {
                return Ok(unavailable("missing native Steam event API"));
            }
            let factory = libc::dlsym(dll, c"CreateInterface".as_ptr());
            if factory.is_null() {
                return Ok(unavailable("Steam interface factory not available"));
            }
            let create = std::mem::transmute::<
                *mut c_void,
                unsafe extern "C" fn(*const c_char, *mut i32) -> Interface,
            >(factory);
            let client = create(c"SteamClient023".as_ptr(), std::ptr::null_mut());
            if client.is_null() {
                return Ok(unavailable("SteamClient023 unavailable"));
            }
            eprintln!("SteamClient023 acquired");
            let pipe = method!(client, 0, unsafe extern "C" fn(Interface) -> i32)(client);
            if pipe == 0 {
                return Ok(unavailable("Steam refused IPC pipe"));
            }
            let user =
                method!(client, 2, unsafe extern "C" fn(Interface, i32) -> i32)(client, pipe);
            let mut session = Session {
                dll,
                manual: None,
                get: std::mem::transmute::<
                    *mut c_void,
                    unsafe extern "C" fn(i32, *mut Message, *mut u64) -> bool,
                >(get),
                free: std::mem::transmute::<*mut c_void, unsafe extern "C" fn(i32)>(free),
                result: std::mem::transmute::<
                    *mut c_void,
                    unsafe extern "C" fn(i32, u64, *mut u8, i32, i32, *mut bool) -> bool,
                >(result),
                apps: std::ptr::null_mut(),
                extra: Default::default(),
                groups: Default::default(),
                tables: Default::default(),
                versions: Default::default(),
                guest_apps: 0,
                guest_friends: 0,
                friends17: std::ptr::null_mut(),
                persona: 0,
                guest_utils: 0,
                utils10: std::ptr::null_mut(),
                utils11: std::ptr::null_mut(),
                guest_user: 0,
                user23: std::ptr::null_mut(),
                apps8: std::ptr::null_mut(),
                languages: [0; 2],
                stats: steam_stats::Access::choose(|name| std::env::var_os(name)),
                texts: BTreeMap::new(),
                own: VecDeque::new(),
                initialized: false,
                client,
                pipe,
                user,
                app: expected,
            };
            if user == 0 {
                return Ok(unavailable("Steam has no connected user"));
            }
            let utils = method!(
                client,
                9,
                unsafe extern "C" fn(Interface, i32, *const c_char) -> Interface
            )(client, pipe, c"SteamUtils011".as_ptr());
            if utils.is_null() {
                return Err("SteamUtils011 unavailable".into());
            }
            let app = method!(utils, 8, unsafe extern "C" fn(Interface) -> u32)(utils);
            if app != expected {
                return Err(format!("Steam reported app {app}, expected {expected}"));
            }
            let apps = method!(
                client,
                15,
                unsafe extern "C" fn(Interface, i32, i32, *const c_char) -> Interface
            )(
                client,
                user,
                pipe,
                c"STEAMAPPS_INTERFACE_VERSION009".as_ptr(),
            );
            if apps.is_null() {
                return Err("SteamApps009 unavailable".into());
            }
            if !method!(apps, 6, unsafe extern "C" fn(Interface, u32) -> bool)(apps, app) {
                return Err(format!("Steam did not confirm subscription for {app}"));
            }
            session.apps = apps;
            session.utils11 = utils;
            eprintln!("Steam confirmed app={app} subscribed=true");
            Ok(Some(session))
        }
    }
}

impl System {
    pub(super) fn steam_interface(
        &mut self,
        image: &mut Image,
        user: i32,
        name: &str,
    ) -> Result<u64> {
        if crate::wow::enabled() {
            return self.extra_steam_interface(image, user, name);
        }
        match name {
            "STEAMAPPS_INTERFACE_VERSION008" => self.apps_interface(image, user),
            "SteamFriends017" => self.friends_interface(image, user),
            "SteamUtils010" => self.utils_interface(image),
            "SteamUser023" => self.user_interface(image, user),
            _ => self.extra_steam_interface(image, user, name),
        }
    }

    pub(super) fn apps_interface(&mut self, image: &mut Image, user: i32) -> Result<u64> {
        let s = self.steam.as_ref().ok_or("no Steam user")?;
        if s.user != user {
            return Err("Steam user mismatch".into());
        }
        if s.guest_apps != 0 {
            return Ok(s.guest_apps);
        }
        let native = unsafe {
            method!(
                s.client,
                15,
                unsafe extern "C" fn(Interface, i32, i32, *const c_char) -> Interface
            )(
                s.client,
                user,
                s.pipe,
                c"STEAMAPPS_INTERFACE_VERSION008".as_ptr(),
            )
        };
        if native.is_null() {
            return Err("SteamApps008 unavailable".into());
        }
        let obj = self.steam_object(image, "ISteamApps008", 30)?;
        let s = self.steam.as_mut().unwrap();
        s.apps8 = native;
        s.guest_apps = obj;
        eprintln!("SteamApps008 connected");
        Ok(obj)
    }

    pub(super) fn apps_call(
        &mut self,
        image: &mut Image,
        this: u64,
        cpu: &Cpu,
        name: &str,
        flat: bool,
    ) -> Result<u64> {
        let s = self.steam.as_ref().ok_or("no Steam user")?;
        if s.guest_apps != this || s.apps8.is_null() {
            return Err("invalid SteamApps object".into());
        }
        let apps = s.apps8;
        let slot = name
            .strip_prefix("ISteamApps008.")
            .and_then(|n| n.parse::<usize>().ok())
            .ok_or("SteamApps method")?;
        self.apps_method(image, apps, slot, cpu, name, flat)
    }

    /// Versions 008 and 009 share these methods and their slots.
    fn apps_method(
        &mut self,
        image: &mut Image,
        apps: Interface,
        slot: usize,
        cpu: &Cpu,
        name: &str,
        flat: bool,
    ) -> Result<u64> {
        let [arg, c, d] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        unsafe {
            match slot {
                0..=3 | 9 | 27 => {
                    Ok(method!(apps, slot, unsafe extern "C" fn(Interface) -> bool)(apps) as u64)
                }
                6 | 7 | 19 => Ok(
                    method!(apps, slot, unsafe extern "C" fn(Interface, u32) -> bool)(
                        apps, arg as u32,
                    ) as u64,
                ),
                10 | 23 => Ok(
                    method!(apps, slot, unsafe extern "C" fn(Interface) -> i32)(apps) as u32 as u64,
                ),
                8 => Ok(
                    method!(apps, 8, unsafe extern "C" fn(Interface, u32) -> u32)(apps, arg as u32)
                        as u64,
                ),
                11 => {
                    let addr = image.read64(cpu.gpr[4] + 40)?;
                    let cap = image.read64(cpu.gpr[4] + 48)? as i32;
                    if !(1..=65536).contains(&cap) {
                        return Ok(0);
                    }
                    let (id_addr, flag_addr, buf) = (
                        image.writable(c, 4)?,
                        image.writable(d, 1)?,
                        image.writable(addr, cap as usize)?,
                    );
                    let (mut id, mut available) = (0u32, false);
                    let ok = method!(
                        apps,
                        11,
                        unsafe extern "C" fn(
                            Interface,
                            i32,
                            *mut u32,
                            *mut bool,
                            *mut c_char,
                            i32,
                        ) -> bool
                    )(
                        apps,
                        arg as i32,
                        &mut id,
                        &mut available,
                        image.mem[buf..buf + cap as usize].as_mut_ptr().cast(),
                        cap,
                    );
                    if ok {
                        image.mem[id_addr..id_addr + 4].copy_from_slice(&id.to_le_bytes());
                        image.mem[flag_addr] = available as u8;
                    }
                    Ok(ok as u64)
                }
                15 => {
                    let cap = c as i32;
                    if !(1..=65536).contains(&cap) {
                        return Ok(0);
                    }
                    let p = image.writable(arg, cap as usize)?;
                    Ok(method!(
                        apps,
                        15,
                        unsafe extern "C" fn(Interface, *mut c_char, i32) -> bool
                    )(
                        apps,
                        image.mem[p..p + cap as usize].as_mut_ptr().cast(),
                        cap,
                    ) as u64)
                }
                17 => {
                    let cap = d as u32;
                    if cap > 65536 {
                        return Err("depot count limit".into());
                    }
                    let mut depots = vec![0u32; cap as usize];
                    let n = method!(
                        apps,
                        17,
                        unsafe extern "C" fn(Interface, u32, *mut u32, u32) -> u32
                    )(apps, arg as u32, depots.as_mut_ptr(), cap);
                    if n > cap {
                        return Err("depot count overflow".into());
                    }
                    if n != 0 {
                        let p = image.writable(c, 4 * n as usize)?;
                        for (i, id) in depots[..n as usize].iter().enumerate() {
                            image.mem[p + i * 4..p + i * 4 + 4].copy_from_slice(&id.to_le_bytes());
                        }
                    }
                    Ok(n as u64)
                }
                20 => {
                    let owner = method!(apps, 20, unsafe extern "C" fn(Interface) -> u64)(apps);
                    steam_flat::return_id(image, flat, arg, owner)
                }
                4 | 5 => {
                    let known = self.steam.as_ref().unwrap().languages[slot - 4];
                    if known != 0 {
                        return Ok(known);
                    }
                    let ptr =
                        method!(apps, slot, unsafe extern "C" fn(Interface) -> *const c_char)(apps);
                    if ptr.is_null() {
                        return Err("Steam language unavailable".into());
                    }
                    let out = self.native_text(image, ptr)?;
                    self.steam.as_mut().unwrap().languages[slot - 4] = out;
                    Ok(out)
                }
                _ => Err(format!("unsupported {name}")),
            }
        }
    }
}

impl System {
    pub(super) fn user_interface(&mut self, image: &mut Image, user: i32) -> Result<u64> {
        let s = self.steam.as_ref().ok_or("no Steam user")?;
        if s.user != user {
            return Err("Steam user mismatch".into());
        }
        if s.guest_user != 0 {
            return Ok(s.guest_user);
        }
        let native = unsafe {
            method!(
                s.client,
                5,
                unsafe extern "C" fn(Interface, i32, i32, *const c_char) -> Interface
            )(s.client, user, s.pipe, c"SteamUser023".as_ptr())
        };
        if native.is_null() {
            return Err("SteamUser023 unavailable".into());
        }
        let obj = self.steam_object(image, "ISteamUser023", 33)?;
        let s = self.steam.as_mut().unwrap();
        s.user23 = native;
        s.guest_user = obj;
        eprintln!("SteamUser023 connected");
        Ok(obj)
    }

    pub(super) fn user_call(
        &mut self,
        image: &mut Image,
        this: u64,
        out: u64,
        name: &str,
        flat: bool,
    ) -> Result<u64> {
        let s = self.steam.as_ref().ok_or("no Steam user")?;
        if s.guest_user != this || s.user23.is_null() {
            return Err("invalid SteamUser object".into());
        }
        let user = s.user23;
        unsafe {
            match name {
                "ISteamUser023.0" => Ok(method!(user, 0, unsafe extern "C" fn(Interface) -> i32)(
                    user,
                ) as u32 as u64),
                "ISteamUser023.1" => {
                    Ok(method!(user, 1, unsafe extern "C" fn(Interface) -> bool)(user) as u64)
                }
                "ISteamUser023.2" => {
                    let id = method!(user, 2, unsafe extern "C" fn(Interface) -> u64)(user);
                    steam_flat::return_id(image, flat, out, id)
                }
                "ISteamUser023.12" => {
                    Ok(method!(user, 12, unsafe extern "C" fn(Interface) -> u32)(user) as u64)
                }
                "ISteamUser023.14" => {
                    // Steam answers with callback 168. Its layout is the same on Windows.
                    let text = if out == 0 {
                        None
                    } else {
                        Some(byte_string(image, out, 1024, None)?)
                    };
                    Ok(method!(
                        user,
                        14,
                        unsafe extern "C" fn(Interface, *const c_char) -> u32
                    )(
                        user, text.map_or(std::ptr::null(), |t| t.as_ptr().cast())
                    ) as u64)
                }
                "ISteamUser023.17" => {
                    method!(user, 17, unsafe extern "C" fn(Interface, u32))(user, out as u32);
                    Ok(0)
                }
                "ISteamUser023.19" => {
                    Ok(method!(user, 19, unsafe extern "C" fn(Interface) -> bool)(user) as u64)
                }
                "ISteamUser023.24" => Ok(
                    method!(user, 24, unsafe extern "C" fn(Interface) -> i32)(user) as u32 as u64,
                ),
                _ => Err(format!("unsupported {name}")),
            }
        }
    }
}

impl System {
    pub(super) fn steam_object(
        &mut self,
        image: &mut Image,
        name: &str,
        count: u64,
    ) -> Result<u64> {
        let module = self
            .module("steam_api64.dll")
            .or_else(|| self.module("steamclient64.dll"))
            .ok_or("missing Steam module")?;
        let obj = self.alloc(image, (count + 1) * 8)?;
        image.put64(obj, obj + 8)?;
        for index in 0..count {
            let addr = self.resolve(image, module, format!("{name}.{index}"))?;
            image.put64(obj + 8 + 8 * index, addr)?;
        }
        Ok(obj)
    }
    pub(super) fn utils_interface(&mut self, image: &mut Image) -> Result<u64> {
        let s = self.steam.as_ref().ok_or("no Steam user")?;
        if s.guest_utils != 0 {
            return Ok(s.guest_utils);
        }
        let native = unsafe {
            method!(
                s.client,
                9,
                unsafe extern "C" fn(Interface, i32, *const c_char) -> Interface
            )(s.client, s.pipe, c"SteamUtils010".as_ptr())
        };
        if native.is_null() {
            return Err("SteamUtils010 unavailable".into());
        }
        let obj = self.steam_object(image, "ISteamUtils010", 39)?;
        let s = self.steam.as_mut().unwrap();
        s.utils10 = native;
        s.guest_utils = obj;
        eprintln!("SteamUtils010 connected");
        Ok(obj)
    }
    pub(super) fn utils_call(
        &mut self,
        image: &mut Image,
        this: u64,
        cpu: &Cpu,
        name: &str,
    ) -> Result<u64> {
        let s = self.steam.as_ref().ok_or("no Steam user")?;
        if s.guest_utils != this || s.utils10.is_null() {
            return Err("invalid SteamUtils object".into());
        }
        let utils = s.utils10;
        let slot = name
            .strip_prefix("ISteamUtils010.")
            .and_then(|n| n.parse::<usize>().ok())
            .ok_or("SteamUtils method")?;
        unsafe {
            match slot {
                0..=3 | 9 | 15 | 21 => {
                    Ok(method!(utils, slot, unsafe extern "C" fn(Interface) -> u32)(utils) as u64)
                }
                4 | 23 => {
                    let text = method!(
                        utils,
                        slot,
                        unsafe extern "C" fn(Interface) -> *const c_char
                    )(utils);
                    self.native_text(image, text)
                }
                5 | 6 => image_call(utils, slot, cpu, image),
                8 => Ok(method!(utils, 8, unsafe extern "C" fn(Interface) -> u8)(utils) as u64),
                17 | 18 | 24 | 26 | 28 | 30 | 34 => {
                    Ok(method!(utils, slot, unsafe extern "C" fn(Interface) -> bool)(utils) as u64)
                }
                _ => Err(format!("unsupported {name}")),
            }
        }
    }
}

impl System {
    pub(super) fn friends_interface(&mut self, image: &mut Image, user: i32) -> Result<u64> {
        let s = self.steam.as_ref().ok_or("no Steam user")?;
        if s.user != user {
            return Err("Steam user mismatch".into());
        }
        if s.guest_friends != 0 {
            return Ok(s.guest_friends);
        }
        let native = unsafe {
            method!(
                s.client,
                8,
                unsafe extern "C" fn(Interface, i32, i32, *const c_char) -> Interface
            )(s.client, user, s.pipe, c"SteamFriends017".as_ptr())
        };
        if native.is_null() {
            return Err("SteamFriends017 unavailable".into());
        }
        let obj = self.steam_object(image, "ISteamFriends017", 80)?;
        let s = self.steam.as_mut().unwrap();
        s.friends17 = native;
        s.guest_friends = obj;
        eprintln!("SteamFriends017 connected");
        Ok(obj)
    }
    pub(super) fn friends_call(
        &mut self,
        image: &mut Image,
        this: u64,
        arg: u64,
        name: &str,
    ) -> Result<u64> {
        let s = self.steam.as_ref().ok_or("no Steam user")?;
        // The flat export can also receive the version 018 object. Its
        // SetRichPresence entry moved from slot 43 to slot 41.
        if name == "ISteamFriends017.43"
            && let Some(&(native, object)) = s.extra.get("SteamFriends018")
            && this == object
        {
            return self.friends_method(image, native, 43, 41, arg, name);
        }
        if s.guest_friends != this || s.friends17.is_null() {
            return Err("invalid SteamFriends object".into());
        }
        let friends = s.friends17;
        let slot = name
            .strip_prefix("ISteamFriends017.")
            .and_then(|n| n.parse::<usize>().ok())
            .ok_or("SteamFriends method")?;
        self.friends_method(image, friends, slot, slot, arg, name)
    }

    /// `kind` is the slot of version 017 and `slot` the one of the version of `friends`.
    fn friends_method(
        &mut self,
        image: &mut Image,
        friends: Interface,
        kind: usize,
        slot: usize,
        arg: u64,
        name: &str,
    ) -> Result<u64> {
        unsafe {
            match kind {
                0 => {
                    let known = self.steam.as_ref().unwrap().persona;
                    if known != 0 {
                        return Ok(known);
                    }
                    let name = method!(
                        friends,
                        slot,
                        unsafe extern "C" fn(Interface) -> *const c_char
                    )(friends);
                    if name.is_null() {
                        return Err("Steam display name unavailable".into());
                    }
                    let out = self.native_text(image, name)?;
                    self.steam.as_mut().unwrap().persona = out;
                    Ok(out)
                }
                2 => Ok(
                    method!(friends, slot, unsafe extern "C" fn(Interface) -> i32)(friends) as u32
                        as u64,
                ),
                7 => {
                    let name = method!(
                        friends,
                        slot,
                        unsafe extern "C" fn(Interface, u64) -> *const c_char
                    )(friends, arg);
                    self.native_text(image, name)
                }
                // SetRichPresence returns false when the bridge cannot publish the update.
                43 => Ok(0),
                _ => Err(format!("unsupported {name}")),
            }
        }
    }
}

impl System {
    pub(super) fn steam_manual_call(
        &mut self,
        image: &mut Image,
        cpu: &Cpu,
        op: &str,
    ) -> Result<u64> {
        self.collect_screenshots();
        let session = self.steam.as_mut().unwrap();
        let mut dispatch = session
            .manual
            .take()
            .ok_or("Steam manual dispatch not initialized")?;
        dispatch.own.append(&mut session.own);
        let result = dispatch.call(self, image, cpu, op);
        self.steam.as_mut().unwrap().manual = Some(dispatch);
        result
    }

    pub(super) fn steam_shutdown(&mut self) {
        if let Some(mut session) = self.steam.take()
            && let Some(mut dispatch) = session.manual.take()
        {
            dispatch.clear(self);
        }
    }

    /// Offer the finished screenshots to the library of Steam, which then tells the game itself.
    /// Otherwise Black does, with ScreenshotReady_t.
    fn collect_screenshots(&mut self) {
        let shots = screenshot::take();
        if shots.is_empty() {
            return;
        }
        let full = self.steam_access() == steam_stats::Access::Full;
        let Some(session) = self.steam.as_mut() else {
            return;
        };
        for shot in shots {
            let [width, height] = shot.size;
            let handle = match session.extra.get(SCREENSHOTS) {
                Some(&(native, _)) if full && !shot.rgb.is_empty() => unsafe {
                    write_screenshot(native, &shot.rgb, width, height)
                },
                _ => 0,
            };
            eprintln!(
                "Steam screenshot {width}x{height} file={} library={}",
                shot.file.is_some(),
                handle != 0
            );
            if handle == 0 {
                // The handle, then k_EResultOK or k_EResultFail.
                let result = if shot.file.is_some() { 1u64 } else { 2 };
                session
                    .own
                    .push_back((2301, (result << 32).to_le_bytes().to_vec()));
            }
        }
    }

    pub fn next_event(&mut self) -> Result<Option<(i32, Vec<u8>)>> {
        self.collect_screenshots();
        // Games keep polling after a failed SteamAPI_Init.
        let Some(s) = self.steam.as_mut().filter(|s| s.initialized) else {
            return Ok(None);
        };
        if s.manual.is_some() {
            return Err("Steam callback queue belongs to manual dispatch".into());
        }
        if let Some(event) = s.own.pop_front() {
            return Ok(Some(event));
        }
        let mut msg = Message::default();
        let mut handle = 0;
        unsafe {
            if !(s.get)(s.pipe, &mut msg, &mut handle) {
                return Ok(None);
            }
            let data = if msg.size == 0 {
                Some(Vec::new())
            } else if msg.data.is_null() || !(1..=1 << 20).contains(&msg.size) {
                None
            } else {
                Some(std::slice::from_raw_parts(msg.data, msg.size as usize).to_vec())
            };
            (s.free)(s.pipe);
            let data = data.ok_or("invalid Steam message")?;
            steam_stats::report(msg.kind, &data);
            Ok(Some((msg.kind, data)))
        }
    }

    pub fn steam_result(&self, handle: u64, kind: i32, len: u32) -> Result<(Vec<u8>, bool)> {
        if len > 1 << 20 {
            return Err("Steam result size".into());
        }
        let s = self
            .steam
            .as_ref()
            .filter(|s| s.initialized)
            .ok_or("Steam API not initialized")?;
        let mut data = vec![0; len as usize];
        let mut failed = false;
        if !unsafe {
            (s.result)(
                s.pipe,
                handle,
                data.as_mut_ptr(),
                len as i32,
                kind,
                &mut failed,
            )
        } {
            // Steam lost the call, for example because it ended. The game gets an I/O failure.
            imports::note(&format!(
                "Steam result {kind} unavailable, reported as failed"
            ));
            return Ok((vec![0; len as usize], true));
        }
        Ok((data, failed))
    }
}

/// With BLACK_STEAM_GAPS=1 a Steam call or interface Black does not have answers as when Steam
/// cannot do it, instead of ending the game. Tests leave it off to find what is missing.
pub(super) fn gaps() -> bool {
    static ON: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var_os("BLACK_STEAM_GAPS").is_some_and(|v| v == "1"));
    *ON
}

impl System {
    /// `hidden` is the second argument, where a method that returns a structure wants it.
    pub(super) fn allow_gap(
        &mut self,
        image: &mut Image,
        hidden: u64,
        result: Result<u64>,
    ) -> Result<u64> {
        let error = match result {
            Err(error) if gaps() && error.starts_with("unsupported ") => error,
            other => return other,
        };
        let answer = steam_gaps::blank(&error["unsupported ".len()..]);
        static SEEN: std::sync::Mutex<BTreeSet<String>> = std::sync::Mutex::new(BTreeSet::new());
        let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
        if seen.len() < 512 && !seen.contains(&error) {
            eprintln!("Steam gap: {error}");
            seen.insert(error);
        }
        drop(seen);
        match answer {
            steam_gaps::Blank::Zero => Ok(0),
            steam_gaps::Blank::Text => self.steam_text(image, b"\0"),
            steam_gaps::Blank::Struct(size) => Ok(steam_gaps::clear(image, hidden, size)),
        }
    }

    /// Steam owns its strings. The game gets one lasting copy of each.
    fn steam_text(&mut self, image: &mut Image, text: &[u8]) -> Result<u64> {
        let session = self.steam.as_ref().ok_or("no Steam session")?;
        if let Some(&address) = session.texts.get(text) {
            return Ok(address);
        }
        let address = self.alloc(image, text.len() as u64)?;
        let at = image.writable(address, text.len())?;
        image.mem[at..at + text.len()].copy_from_slice(text);
        let session = self.steam.as_mut().unwrap();
        session.texts.insert(text.to_vec(), address);
        Ok(address)
    }

    /// The same for a string of the client, which is empty when Steam has none.
    unsafe fn native_text(&mut self, image: &mut Image, text: *const c_char) -> Result<u64> {
        if text.is_null() {
            return self.steam_text(image, b"\0");
        }
        let text = unsafe { std::ffi::CStr::from_ptr(text) }.to_bytes_with_nul();
        self.steam_text(image, text)
    }
}

impl System {
    /// The interface behind a function such as `SteamUser`, for a 32-bit program.
    pub(crate) fn steam_version(&mut self, symbol: &str) -> Option<&'static str> {
        if !steam_flat::unversioned(symbol) {
            return None;
        }
        let session = self.steam.as_mut()?;
        if let Some(&known) = session.versions.get(symbol) {
            return known;
        }
        let library = self.files.library("steam_api.dll").ok().flatten();
        let version = library.and_then(|(_, library)| steam_flat::version(&library, symbol));
        session.versions.insert(symbol.to_owned(), version);
        version
    }

    pub(super) fn extra_steam_interface(
        &mut self,
        image: &mut Image,
        user: i32,
        name: &str,
    ) -> Result<u64> {
        // Some programs ask for it each time that they use it.
        let client_interface = name.starts_with("SteamClient");
        if (crate::wow::enabled() || client_interface)
            && let Some(session) = &self.steam
            && session.user == user
            && let Some(&(_, object)) = session.extra.get(name)
        {
            return Ok(object);
        }
        let count = match name {
            _ if crate::wow::enabled() || client_interface => match table::methods(name) {
                Some(methods) => methods.len() as u64,
                None if gaps() => return Ok(0),
                None => return Err(format!("Steam guest interface {name}")),
            },
            "STEAMAPPTICKET_INTERFACE_VERSION001" if self.steam_ready() => 1,
            "SteamUtils011" if self.steam_ready() => 40,
            "STEAMAPPS_INTERFACE_VERSION009" if self.steam_ready() => 30,
            "SteamFriends018" if self.steam_ready() => 78,
            "STEAMTIMELINE_INTERFACE_V004" if self.steam_ready() => 18,
            "STEAMREMOTEPLAY_INTERFACE_VERSION001" => 8,
            "STEAMREMOTESTORAGE_INTERFACE_VERSION016" => 59,
            SCREENSHOTS => 9,
            "SteamMatchMaking009" => 38,
            "SteamMatchMakingServers002" => 17,
            "SteamParties002" => 12,
            "SteamNetworking006" => 22,
            "SteamNetworkingMessages002" => 6,
            sockets::VERSION => 47,
            netutils::VERSION => netutils::METHODS,
            "SteamMatchGameSearch001" => 14,
            "STEAMMUSICREMOTE_INTERFACE_VERSION001" => 32,
            "STEAMMUSIC_INTERFACE_VERSION001" => 9,
            "STEAMHTTP_INTERFACE_VERSION003" => 25,
            "STEAMUGC_INTERFACE_VERSION020" => 94,
            "STEAMHTMLSURFACE_INTERFACE_VERSION_005" => 37,
            "STEAMINVENTORY_INTERFACE_V003" => 38,
            "STEAMVIDEO_INTERFACE_V007" => 4,
            "STEAMPARENTALSETTINGS_INTERFACE_VERSION001" => 6,
            "STEAMREMOTEPLAY_INTERFACE_VERSION002" => 8,
            "SteamInput006" | "SteamInput007" | "SteamController008" => 64,
            _ if let Some(count) = steam_stats::count(name) => count,
            _ if gaps() => 128,
            _ => return Err(format!("Steam guest interface {name}")),
        };
        let s = self.steam.as_ref().ok_or("no Steam user")?;
        if s.user != user && !(name.starts_with("SteamUtils") && user == 0) {
            return Err("Steam user mismatch".into());
        }
        if let Some(&(_, object)) = s.extra.get(name) {
            return Ok(object);
        }
        let native = if name == "SteamUtils011" {
            s.utils11
        } else if name == "STEAMAPPS_INTERFACE_VERSION009" {
            s.apps
        } else if client_interface {
            let version = CString::new(name).map_err(|_| "invalid Steam version")?;
            unsafe { client(s.dll, &version) }
        } else {
            let version = CString::new(name).map_err(|_| "invalid Steam version")?;
            // The generic call does not answer for these.
            let slot = match name {
                _ if !crate::wow::enabled() => 12,
                _ if name.starts_with("SteamUser0") => 5,
                _ if name.starts_with("SteamFriends") => 8,
                _ if name.starts_with("SteamUtils") => 9,
                _ if name.starts_with("STEAMAPPS_INTERFACE_VERSION") => 15,
                _ => 12,
            };
            unsafe {
                if slot == 9 {
                    method!(
                        s.client,
                        slot,
                        unsafe extern "C" fn(Interface, i32, *const c_char) -> Interface
                    )(s.client, s.pipe, version.as_ptr())
                } else {
                    method!(
                        s.client,
                        slot,
                        unsafe extern "C" fn(Interface, i32, i32, *const c_char) -> Interface
                    )(s.client, user, s.pipe, version.as_ptr())
                }
            }
        };
        if native.is_null() {
            if gaps() {
                return Ok(0);
            }
            return Err(format!("Steam does not provide {name}"));
        }
        let object = self.steam_object(image, &format!("Valve.{name}"), count)?;
        self.steam
            .as_mut()
            .unwrap()
            .extra
            .insert(name.to_owned(), (native, object));
        eprintln!("Steam connected {name}");
        Ok(object)
    }
    pub(super) fn extra_steam_call(
        &mut self,
        image: &mut Image,
        cpu: &mut Cpu,
        op: &str,
    ) -> Result<u64> {
        let (name, n) = op
            .strip_prefix("Valve.")
            .and_then(|s| s.split_once('.'))
            .ok_or("bad Steam operation")?;
        let slot = n.parse::<usize>().map_err(|_| "bad Steam slot")?;
        // Black takes the screenshots itself and has no Steam Input, whatever the program.
        let own = || match name {
            SCREENSHOTS => matches!(slot, 0 | 2),
            "SteamInput007" => NO_INPUT.contains(&slot),
            _ => false,
        };
        if name.starts_with("SteamClient") || crate::wow::enabled() && !own() {
            return self.steam_table_call(image, cpu, name, slot);
        }
        if let Some(method) = steam_stats::windows_method(name, slot) {
            return self.stats_call(image, cpu, method);
        }
        let session = self.steam.as_mut().ok_or("no Steam session")?;
        let &(native, object) = session.extra.get(name).ok_or("Steam object missing")?;
        if cpu.gpr[1] != object {
            return Err("invalid Steam interface".into());
        }
        hold_cloud(name);
        let arg = cpu.gpr[2];
        match name {
            "STEAMAPPS_INTERFACE_VERSION009" => {
                return self.apps_method(image, native, slot, cpu, op, false);
            }
            "SteamFriends018" => {
                let kind = steam_gaps::friends17(slot);
                return self.friends_method(image, native, kind, slot, arg, op);
            }
            _ => {}
        }
        unsafe {
            match (name, slot) {
                (sockets::VERSION, _) if session.initialized => {
                    session
                        .groups
                        .call(native, slot, [arg, cpu.gpr[8], cpu.gpr[9]], image)
                }
                (netutils::VERSION, _) if session.initialized => {
                    netutils::call(native, slot, cpu, image)
                }
                ("SteamUtils011", 0..=3 | 8 | 14 | 20 | 37 | 38) => {
                    Ok(
                        method!(native, slot, unsafe extern "C" fn(Interface) -> u32)(native)
                            as u64,
                    )
                }
                ("SteamUtils011", 4 | 22) => {
                    let text = method!(
                        native,
                        slot,
                        unsafe extern "C" fn(Interface) -> *const c_char
                    )(native);
                    self.native_text(image, text)
                }
                ("SteamUtils011", 5 | 6) => image_call(native, slot, cpu, image),
                ("SteamUtils011", 7) => {
                    Ok(method!(native, slot, unsafe extern "C" fn(Interface) -> u8)(native) as u64)
                }
                ("SteamUtils011", 16 | 17 | 23 | 25 | 27 | 29 | 39) => {
                    Ok(
                        method!(native, slot, unsafe extern "C" fn(Interface) -> bool)(native)
                            as u64,
                    )
                }
                // SetWarningMessageHook: debug text only, and the client cannot call guest code.
                ("SteamUtils011", 15) => Ok(0),
                ("SteamUtils011", 9) if arg as u32 <= 3 => {
                    method!(native, 9, unsafe extern "C" fn(Interface, u32))(native, arg as u32);
                    Ok(0)
                }
                ("STEAMTIMELINE_INTERFACE_V004", 0..=3) => timeline_call(native, slot, cpu, image),
                ("STEAMAPPTICKET_INTERFACE_VERSION001", 0) => {
                    let len = cpu.gpr[9] as u32;
                    if !session.initialized || arg as u32 != session.app || len > 1 << 20 {
                        return Err("Steam ownership query outside active session".into());
                    }
                    let dest = if len == 0 {
                        std::ptr::null_mut()
                    } else {
                        let start = image.writable(cpu.gpr[8], len as usize)?;
                        image.mem[start..start + len as usize].as_mut_ptr()
                    };
                    let mut fields = [std::ptr::null_mut(); 4];
                    for (i, field) in fields.iter_mut().enumerate() {
                        let addr = image.read64(
                            cpu.gpr[4]
                                .checked_add(40 + i as u64 * 8)
                                .ok_or("Steam argument overflow")?,
                        )?;
                        if addr != 0 {
                            if !addr.is_multiple_of(4) {
                                return Err("unaligned Steam output".into());
                            }
                            let offset = image.writable(addr, 4)?;
                            *field = image.mem[offset..offset + 4].as_mut_ptr().cast::<u32>();
                        }
                    }
                    // Steam writes directly to the requesting game's memory.
                    Ok(method!(
                        native,
                        0,
                        unsafe extern "C" fn(
                            Interface,
                            u32,
                            *mut u8,
                            u32,
                            *mut u32,
                            *mut u32,
                            *mut u32,
                            *mut u32,
                        ) -> u32
                    )(
                        native,
                        session.app,
                        dest,
                        len,
                        fields[0],
                        fields[1],
                        fields[2],
                        fields[3],
                    ) as u64)
                }
                ("STEAMREMOTEPLAY_INTERFACE_VERSION001", 0) => {
                    Ok(method!(native, 0, unsafe extern "C" fn(Interface) -> u32)(native) as u64)
                }
                ("STEAMREMOTEPLAY_INTERFACE_VERSION001", 1) => {
                    Ok(
                        method!(native, 1, unsafe extern "C" fn(Interface, i32) -> u32)(
                            native, arg as i32,
                        ) as u64,
                    )
                }
                (SCREENSHOTS, 0) => {
                    let (len, width) = (cpu.gpr[8] as u32, cpu.gpr[9] as u32);
                    let height = image.read64(cpu.gpr[4] + 40)? as u32;
                    let size = u128::from(width) * u128::from(height) * 3;
                    if len == 0 || size != len.into() {
                        return Ok(0);
                    }
                    if self.steam_access() != steam_stats::Access::Full {
                        imports::note("Steam WriteScreenshot not sent");
                        return Ok(0);
                    }
                    let start = image.offset(arg, len as usize)?;
                    let rgb = &image.mem[start..start + len as usize];
                    Ok(write_screenshot(native, rgb, width, height).into())
                }
                (SCREENSHOTS, 2) => {
                    let hooked =
                        method!(native, 7, unsafe extern "C" fn(Interface) -> bool)(native);
                    if hooked {
                        // The game takes its own pictures after ScreenshotRequested_t.
                        session.own.push_back((2302, vec![0]));
                    } else {
                        screenshot::request(session.app);
                    }
                    Ok(0)
                }
                (SCREENSHOTS, 3) => {
                    method!(native, 3, unsafe extern "C" fn(Interface, bool))(
                        native,
                        arg as u8 != 0,
                    );
                    Ok(0)
                }
                ("STEAMREMOTESTORAGE_INTERFACE_VERSION016", 21 | 22 | 57 | 58)
                | (SCREENSHOTS, 7)
                | ("SteamController008", 0 | 1)
                | ("SteamInput006", 1 | 5) => Ok(method!(
                    native,
                    slot,
                    unsafe extern "C" fn(Interface) -> bool
                )(native) as u64),
                ("SteamInput006", 0) => Ok(method!(
                    native,
                    0,
                    unsafe extern "C" fn(Interface, bool) -> bool
                )(native, arg as u8 != 0) as u64),
                ("SteamInput007", _) if NO_INPUT.contains(&slot) => Ok(0),
                ("SteamController008", 2) => {
                    method!(native, 2, unsafe extern "C" fn(Interface))(native);
                    Ok(0)
                }
                ("SteamInput006", 3) => {
                    method!(native, 3, unsafe extern "C" fn(Interface, bool))(
                        native,
                        arg as u8 != 0,
                    );
                    Ok(0)
                }
                ("SteamController008", 3) | ("SteamInput006", 6) => {
                    let mut handles = [0u64; 16];
                    let count = method!(
                        native,
                        slot,
                        unsafe extern "C" fn(Interface, *mut u64) -> i32
                    )(native, handles.as_mut_ptr());
                    if !(0..=16).contains(&count) {
                        return Err("Steam controller count".into());
                    }
                    if count != 0 {
                        image.writable(arg, 8 * count as usize)?;
                    }
                    for (i, &handle) in handles[..count as usize].iter().enumerate() {
                        image.put64(arg + i as u64 * 8, handle)?
                    }
                    Ok(count as u64)
                }
                _ => Err(format!("unsupported {op}")),
            }
        }
    }
}

impl System {
    /// What this session may change in the account now.
    fn steam_access(&self) -> steam_stats::Access {
        match &self.steam {
            Some(session) if !self.discovery.closed() => session.stats,
            _ => steam_stats::Access::Closed,
        }
    }

    /// Answer a method of ISteamUserStats, called through its table or its flat export.
    pub(super) fn stats_call(&mut self, image: &mut Image, cpu: &Cpu, method: &str) -> Result<u64> {
        let access = self.steam_access();
        let session = self.steam.as_mut().ok_or("no Steam session")?;
        let (version, native) = session
            .extra
            .iter()
            .find(|(name, (_, object))| *object == cpu.gpr[1] && steam_stats::count(name).is_some())
            .map(|(name, &(native, _))| (name.as_str(), native))
            .ok_or("invalid Steam statistics object")?;
        let text = match unsafe { steam_stats::call(native, version, method, access, cpu, image)? }
        {
            steam_stats::Answer::Value(value) => return Ok(value),
            steam_stats::Answer::Text(text) => text,
        };
        self.steam_text(image, &text)
    }
}

/// ISteamScreenshots::WriteScreenshot. Zero means that the library did not take it.
unsafe fn write_screenshot(native: Interface, rgb: &[u8], width: u32, height: u32) -> u32 {
    unsafe {
        method!(
            native,
            0,
            unsafe extern "C" fn(Interface, *const u8, u32, i32, i32) -> u32
        )(
            native,
            rgb.as_ptr(),
            rgb.len() as u32,
            width as i32,
            height as i32,
        )
    }
}

/// ISteamUtils::GetImageSize and GetImageRGBA, which games use for achievement icons.
unsafe fn image_call(native: Interface, slot: usize, cpu: &Cpu, image: &mut Image) -> Result<u64> {
    let (id, first, second) = (cpu.gpr[2] as i32, cpu.gpr[8], cpu.gpr[9]);
    unsafe {
        if slot == 5 {
            let (mut width, mut height) = (0u32, 0u32);
            let ok = method!(
                native,
                5,
                unsafe extern "C" fn(Interface, i32, *mut u32, *mut u32) -> bool
            )(native, id, &mut width, &mut height);
            for (address, value) in [(first, width), (second, height)] {
                if ok && address != 0 {
                    let at = image.writable(address, 4)?;
                    image.mem[at..at + 4].copy_from_slice(&value.to_le_bytes());
                }
            }
            return Ok(u64::from(ok));
        }
        let size = second as i32;
        if first == 0 || !(1..=1 << 26).contains(&size) {
            return Ok(0);
        }
        let at = image.writable(first, size as usize)?;
        Ok(u64::from(method!(
            native,
            6,
            unsafe extern "C" fn(Interface, i32, *mut u8, i32) -> bool
        )(
            native,
            id,
            image.mem[at..at + size as usize].as_mut_ptr(),
            size,
        )))
    }
}

unsafe fn timeline_call(native: Interface, slot: usize, cpu: &Cpu, img: &Image) -> Result<u64> {
    let arg = cpu.gpr[2];
    let delta = |i: usize| {
        let value = f32::from_bits(cpu.ymm[i][0] as u32);
        value
            .is_finite()
            .then_some(value)
            .ok_or("invalid Steam timeline time")
    };
    // Win64 assigns XMM registers by argument position, including the implicit object.
    unsafe {
        match slot {
            0 => {
                let text = byte_string(img, arg, 4096, None)?;
                std::str::from_utf8(text).map_err(|_| "invalid Steam timeline UTF-8")?;
                method!(
                    native,
                    0,
                    unsafe extern "C" fn(Interface, *const c_char, f32)
                )(native, text.as_ptr().cast(), delta(2)?);
            }
            1 => method!(native, 1, unsafe extern "C" fn(Interface, f32))(native, delta(1)?),
            2 if matches!(arg as u32, 1..=4) => {
                method!(native, 2, unsafe extern "C" fn(Interface, u32))(native, arg as u32)
            }
            3 => {
                // AddInstantaneousTimelineEvent. The last three arguments are on the stack.
                let texts = [arg, cpu.gpr[8], cpu.gpr[9]].map(|text| match text {
                    0 => Ok(&b"\0"[..]),
                    _ => byte_string(img, text, 4096, None),
                });
                let [title, description, icon] = texts;
                let stack = |i: u64| img.read64(cpu.gpr[4] + 40 + 8 * i);
                let offset = f32::from_bits(stack(1)? as u32);
                if !offset.is_finite() {
                    return Err("invalid Steam timeline time".into());
                }
                return Ok(method!(
                    native,
                    3,
                    unsafe extern "C" fn(
                        Interface,
                        *const c_char,
                        *const c_char,
                        *const c_char,
                        u32,
                        f32,
                        u32,
                    ) -> u64
                )(
                    native,
                    title?.as_ptr().cast(),
                    description?.as_ptr().cast(),
                    icon?.as_ptr().cast(),
                    stack(0)? as u32,
                    offset,
                    stack(2)? as u32,
                ));
            }
            _ => return Err("invalid Steam timeline call".into()),
        }
    }
    Ok(0)
}

#[cfg(test)]
#[test]
fn timeline_reads_win64_parameters_and_bounds_text() {
    #[repr(C)]
    struct State {
        table: *mut *mut c_void,
        first: u8,
        time: f32,
        mode: u32,
    }
    unsafe extern "C" fn tooltip(this: Interface, text: *const c_char, time: f32) {
        unsafe {
            (*this.cast::<State>()).first = *text.cast();
            (*this.cast::<State>()).time = time;
        }
    }
    unsafe extern "C" fn clear(this: Interface, time: f32) {
        unsafe {
            (*this.cast::<State>()).time = time;
        }
    }
    unsafe extern "C" fn set_mode(this: Interface, mode: u32) {
        unsafe {
            (*this.cast::<State>()).mode = mode;
        }
    }
    let mut table = [
        tooltip as *mut c_void,
        clear as *mut c_void,
        set_mode as *mut c_void,
    ];
    let mut state = State {
        table: table.as_mut_ptr(),
        first: 0,
        time: 0.0,
        mode: 0,
    };
    let native = std::ptr::addr_of_mut!(state).cast();
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut cpu = Cpu::default();
    cpu.gpr[2] = img.stack - 32;
    img.put64(cpu.gpr[2], b'x' as u64).unwrap();
    cpu.ymm[1][0] = 0.75f32.to_bits() as u64;
    cpu.ymm[2][0] = (-0.5f32).to_bits() as u64;
    let call = |slot, cpu: &Cpu| unsafe { timeline_call(native, slot, cpu, &img) };
    assert_eq!(call(0, &cpu), Ok(0));
    assert_eq!((state.first, state.time), (b'x', -0.5));
    assert_eq!(call(1, &cpu), Ok(0));
    assert_eq!(state.time, 0.75);
    cpu.gpr[2] = 4;
    assert_eq!(call(2, &cpu), Ok(0));
    assert_eq!(state.mode, 4);
    cpu.gpr[2] = u64::MAX;
    assert!(call(0, &cpu).is_err());
    assert!(call(2, &cpu).is_err());
    cpu.ymm[1][0] = f32::NAN.to_bits() as u64;
    assert!(call(1, &cpu).is_err());
}
