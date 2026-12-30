use super::content::Whole;
use super::*;
use crate::pe::Export;
use crate::pe::dll::{Module, is_dll, layout, moves};
use std::ops::Range;

#[cfg(feature = "import-audit")]
pub mod audit;
pub(super) mod builtin;
mod forward;
mod guest;
mod statics;
mod windows_files;

const VULKAN: &str = "vulkan-1.dll";
const MAX_DLLS: usize = 256;
const MAX_MAPPED: usize = 1 << 30;
pub(super) const NO_ROOM: &str = "no room for the library";

pub(crate) enum Request {
    Attach(Range<usize>, AfterAttach),
    Jump(u64),
    Detach(usize),
}

const RUNTIME_PATH: &str = r"C:\Windows\System32\msvcrt.dll";
/// `wow::RUNTIME` is also this library, unless the game brings it.
const UNIVERSAL_PATH: &str = r"C:\Windows\System32\ucrtbase.dll";

/// Where a library of a compiler is in the order in which they start. Nothing
/// takes the place of one that a 32-bit program does not bring.
pub(crate) fn of_compiler(library: &str) -> Option<usize> {
    ["ucrtbase", "vcruntime", "msvcr", "concrt", "msvcp"]
        .iter()
        .position(|name| library.starts_with(name))
        .filter(|_| library != "msvcrt.dll")
}

pub(crate) enum AfterAttach {
    Return,
    Lookup {
        owner: u64,
        dependencies: Vec<usize>,
    },
    Jump(u64),
}

// One slot per import. A holder of a clone sees every later write as a new
// allocation, so comparing two of them is normally one pointer test.
#[derive(Default, Clone)]
pub(crate) struct Redirects(std::sync::Arc<Vec<u64>>);

impl Redirects {
    fn bind(&mut self, imports: usize, index: usize, target: u64) {
        let slots = std::sync::Arc::make_mut(&mut self.0);
        if slots.len() <= index {
            slots.resize(imports, 0);
        }
        slots[index] = target;
    }

    // Follow another table and report whether its contents had changed.
    pub(crate) fn follow(&mut self, other: &Self) -> bool {
        if std::sync::Arc::ptr_eq(&self.0, &other.0) {
            return false;
        }
        let changed = self.0 != other.0;
        self.0 = other.0.clone();
        changed
    }
}

impl std::ops::Deref for Redirects {
    type Target = [u64];

    fn deref(&self) -> &[u64] {
        &self.0
    }
}

impl From<Vec<u64>> for Redirects {
    fn from(slots: Vec<u64>) -> Self {
        Self(slots.into())
    }
}

#[derive(Default)]
pub(crate) struct Libraries {
    pub(super) bytes: usize,
    pub(super) missing_frame_handler: Option<bool>,
    projections: Vec<std::ops::Range<u64>>,
    pub(super) images: builtin::Images,
    pub(crate) entries: Vec<Library>,
    pub(crate) pending: Option<Request>,
    pub(crate) redirects: Redirects,
    deferred: Vec<(usize, usize)>,
    vulkan_imports_builtin: bool,
    statics: BTreeSet<String>,
    /// Libraries imported only while the corresponding plug-in is present.
    below: BTreeMap<String, BTreeSet<String>>,
    /// Where qsort is, once something needs it.
    sort: u64,
}

enum Guest {
    NoLibrary,
    NoExport,
    Target {
        address: u64,
        #[cfg_attr(not(feature = "import-audit"), allow(dead_code))]
        forwarded: bool,
    },
}

struct Load {
    name: String,
    path: String,
    image: Image,
}

pub(crate) struct Library {
    pub(crate) module: Module,
    pub(crate) notify_threads: bool,
    pub(crate) initialized: bool,
    pub(super) path: String,
    pub(crate) name: String,
    refs: usize,
    alive: bool,
    dependencies: Vec<usize>,
}

impl Library {
    /// Whether it is `wow::RUNTIME`, which leaves most functions to Black.
    pub(super) fn is_own(&self) -> bool {
        matches!(&*self.path, RUNTIME_PATH | UNIVERSAL_PATH)
    }

    pub(crate) fn release(&mut self) -> bool {
        if self.refs == usize::MAX || self.refs == 0 {
            return false;
        }
        self.refs -= 1;
        self.refs == 0 && self.initialized
    }
}

impl Libraries {
    pub(super) fn mapped_bases(&self) -> impl Iterator<Item = u64> + '_ {
        self.entries
            .iter()
            .filter(|e| e.alive)
            .map(|e| e.module.base)
            .chain(self.projections.iter().map(|r| r.start))
    }

    pub(super) fn projection_size(&self, base: u64) -> Option<u64> {
        self.projections
            .iter()
            .find(|r| r.start == base)
            .map(|r| r.end - base)
    }

    pub(super) fn projected(&self, base: u64, size: u64) -> bool {
        self.projections
            .iter()
            .any(|r| base < r.end && base.saturating_add(size.max(1)) > r.start)
    }

    pub(crate) fn named(&self, key: &str) -> Option<u64> {
        self.by_name(key).map(|(_, entry)| entry.module.base)
    }
    fn by_name(&self, key: &str) -> Option<(usize, &Library)> {
        self.entries
            .iter()
            .enumerate()
            .find(|(_, entry)| entry.alive && entry.name == key)
    }
    pub(super) fn at(&self, address: u64) -> Option<&Library> {
        self.entries
            .iter()
            .find(|entry| entry.alive && entry.module.contains(address))
    }
    pub(super) fn by_base(&self, base: u64) -> Option<&Library> {
        self.entries
            .iter()
            .find(|entry| entry.alive && entry.module.base == base)
    }
    pub(super) fn retain(&mut self, base: u64, flags: u32) {
        if let Some(lib) = self
            .entries
            .iter_mut()
            .find(|e| e.alive && e.module.base == base)
        {
            if flags & 1 != 0 {
                lib.refs = usize::MAX;
            } else if flags & 2 == 0 {
                lib.refs = lib.refs.saturating_add(1);
            }
        }
    }
    pub(super) fn disable_threads(&mut self, image: &mut Image, base: u64) -> Result<u64> {
        if let Some(lib) = self
            .entries
            .iter_mut()
            .find(|e| e.alive && e.module.base == base)
            && lib.module.tls_size == 0
        {
            lib.notify_threads = false;
            return Ok(1);
        }
        set_error(image, 87)?;
        Ok(0)
    }
}

pub(super) fn steam_export(name: &str) -> bool {
    matches!(
        name,
        "SteamAPI_GetHSteamUser"
            | "SteamAPI_GetHSteamPipe"
            | "SteamAPI_ManualDispatch_Init"
            | "SteamAPI_ManualDispatch_RunFrame"
            | "SteamAPI_ManualDispatch_GetNextCallback"
            | "SteamAPI_ManualDispatch_FreeLastCallback"
            | "SteamAPI_ManualDispatch_GetAPICallResult"
            | "SteamAPI_Init"
            | "SteamAPI_IsSteamRunning"
            | "SteamAPI_RegisterCallResult"
            | "SteamAPI_RegisterCallback"
            | "SteamAPI_RestartAppIfNecessary"
            | "SteamAPI_RunCallbacks"
            | "SteamAPI_Shutdown"
            | "SteamAPI_UnregisterCallResult"
            | "SteamAPI_UnregisterCallback"
            | "SteamInternal_SteamAPI_Init"
            | "SteamInternal_ContextInit"
            | "SteamInternal_CreateInterface"
            | "SteamInternal_FindOrCreateUserInterface"
    ) || steam_flat::lookup(name).is_some()
        || steam_flat::client_getter(name)
        || crate::wow::enabled()
            && (name == "SteamAPI_InitSafe"
                || steam_flat::unversioned(name)
                || steam_flat::narrow(name).is_some())
}

fn local_name(name: &str) -> Option<(String, String)> {
    let mut path = name.replace('/', "\\");
    let file = path.rsplit('\\').next()?;
    if !file.contains('.') {
        path.push_str(".dll")
    }
    let key = guest_path(&path).ok()?;
    let name = key.rsplit('\\').next()?;
    // A 32-bit program has code of its own for these.
    let builtin =
        |name: &str| !(crate::wow::enabled() && matches!(name, "ucrtbase.dll" | "msvcrt.dll"));
    if name.starts_with("api-ms-")
        || name.starts_with("ext-ms-")
        || matches!(
            name,
            "ntdll.dll"
                | "kernel32.dll"
                | "kernelbase.dll"
                | "msvcrt.dll"
                | "ucrtbase.dll"
                | "advapi32.dll"
                | "user32.dll"
                | "dwmapi.dll"
                | "shell32.dll"
                | "ole32.dll"
                | "combase.dll"
                | "steam_api64.dll"
                | "steamclient64.dll"
                | "d3d11.dll"
                | "d3d12.dll"
                | "dxgi.dll"
        ) && builtin(name)
    {
        return None;
    }
    Some((name.to_owned(), path))
}

impl System {
    #[cfg(test)]
    pub(crate) fn mount_dll_fixture(&mut self, root: &std::path::Path) {
        self.files.mount = Some(super::content::Mount::new(root, "fixture.exe").unwrap());
    }

    #[cfg(any(black_steam, test))]
    pub(crate) fn project_dll(
        &mut self,
        image: &mut Image,
        file: &[u8],
        handle: u64,
    ) -> Result<()> {
        let (_, size) = layout(file)?;
        let end = handle
            .checked_add(size as u64)
            .ok_or("DLL projection overflow")?;
        if self.libraries.bytes + size > MAX_MAPPED
            || self
                .reservations
                .iter()
                .any(|(&p, &n)| handle < p + n && end > p)
        {
            return Err("DLL projection budget or reservation conflict".into());
        }
        self.libraries.bytes += image.project_dll(file, handle)?;
        self.libraries.projections.push(handle..end);
        self.reservations.insert(handle, size as u64);
        Ok(())
    }

    fn prepare_library(
        &mut self,
        image: &Image,
        loads: &mut Vec<Load>,
        name: String,
        path: String,
    ) -> Result<bool> {
        self.place_library(image, loads, name, path, None)
    }

    /// With a `limit`, one that may go anywhere goes right below it, and its own address stays free.
    fn place_library(
        &mut self,
        image: &Image,
        loads: &mut Vec<Load>,
        name: String,
        path: String,
        limit: Option<u64>,
    ) -> Result<bool> {
        let narrow = crate::wow::enabled();
        let own = |path: &str| Some((path.to_owned(), crate::wow::RUNTIME.to_vec().into()));
        let found = if narrow && name == "msvcrt.dll" {
            own(RUNTIME_PATH)
        } else {
            let found = self.files.library(&path)?;
            // One of 64 bits next to the program is for another.
            let fits = |file: &(String, Whole)| is_dll(&file.1);
            if narrow && name == "ucrtbase.dll" && !found.as_ref().is_some_and(fits) {
                own(UNIVERSAL_PATH)
            } else {
                found
            }
        };
        let Some((path, data)) = found else {
            return Ok(false);
        };
        // A library may have any extension, so any file can be asked for, even the program.
        if !is_dll(&data) {
            return Ok(false);
        }
        let (preferred, size) = layout(&data)?;
        let index = self.libraries.entries.len() + loads.len();
        let pending = loads.iter().map(|l| l.image.main_len).sum::<usize>();
        if index >= MAX_DLLS
            || self.libraries.bytes + pending + size > MAX_MAPPED
            || image.windows.len() + loads.len() >= crate::pe::MAX_WINDOWS
        {
            return Err(format!("{NO_ROOM} {name}"));
        }
        let mut occupied = std::iter::once((image.base, image.main_len as u64))
            .chain(self.reservations.iter().map(|(&p, &n)| (p, n)))
            .chain(
                loads
                    .iter()
                    .map(|l| (l.image.base, l.image.main_len as u64)),
            )
            .collect::<Vec<_>>();
        occupied.sort_unstable();
        let below = |limit: u64| {
            let mut base = limit.checked_sub(size as u64)? & !0xffff;
            for &(start, len) in occupied.iter().rev() {
                if base >= start + len {
                    break;
                }
                if base + size as u64 > start {
                    base = start.checked_sub(size as u64)? & !0xffff;
                }
            }
            (base >= 65536).then_some(base)
        };
        // Prefer the PE base. If it is occupied or above the reservation, search
        // again from the first legal Windows allocation granule.
        let find = |mut base: u64| {
            for &(start, len) in &occupied {
                if base.checked_add(size as u64)? <= start {
                    break;
                }
                if base < start + len {
                    base = (start + len).next_multiple_of(65536);
                }
            }
            (base.checked_add(size as u64)? <= self.memory_end()).then_some(base)
        };
        let base = limit
            .filter(|_| moves(&data))
            .and_then(below)
            .or_else(|| find(preferred))
            .or_else(|| find(65536))
            .ok_or_else(|| format!("{NO_ROOM} {name}"))?;
        let first =
            image.imports.len() + loads.iter().map(|l| l.image.imports.len()).sum::<usize>();
        let part = Module::prepare(&data, data.digest, base, first, index as u32 + 1)?;
        loads.push(Load {
            name,
            path,
            image: part,
        });
        Ok(true)
    }

    fn install_libraries(
        &mut self,
        image: &mut Image,
        mut loads: Vec<Load>,
        trace: bool,
        after: AfterAttach,
    ) -> Result<()> {
        self.stage_below(image, &mut loads, false)?;
        self.install_prepared(image, loads, trace, after)
    }

    fn install_prepared(
        &mut self,
        image: &mut Image,
        loads: Vec<Load>,
        trace: bool,
        after: AfterAttach,
    ) -> Result<()> {
        let start = self.libraries.entries.len();
        let first = image.imports.len();
        for Load {
            name,
            path,
            image: part,
        } in loads
        {
            let base = part.base;
            let size = part.main_len;
            if trace {
                eprintln!(
                    "mapped {name} at {base:#x} size={size:#x} imports={} tls={} callbacks={}",
                    part.imports.len(),
                    part.tls_size,
                    part.tls.len()
                );
            }
            let index = self.libraries.entries.len();
            let module = Module::install_mapped(image, part, index as u32 + 1)?;
            self.reservations.insert(base, size as u64);
            self.libraries.bytes += size;
            self.libraries.missing_frame_handler = None;
            self.libraries.entries.push(Library {
                module,
                path,
                name,
                notify_threads: true,
                initialized: false,
                refs: 1,
                alive: true,
                dependencies: vec![],
            });
        }
        let exe = self.files.executable().rsplit('\\').next().unwrap();
        for (index, function) in image.imports.values().enumerate().skip(first) {
            let Some((dll, symbol)) = function.split_once('!') else {
                continue;
            };
            if dll.eq_ignore_ascii_case(exe) {
                if let Some(Export::Address(target)) = image.export_target(symbol)? {
                    forward::bind_slot(
                        &mut image.mem,
                        &image.iat,
                        &mut self.libraries.redirects,
                        index,
                        target,
                    )?;
                }
                continue;
            }
            if !self.modules.contains_key(dll) && !self.is_static(dll) {
                let handle = self.next_handle();
                if handle >= self.client_base() {
                    return Err("too many system libraries".into());
                }
                self.modules.insert(dll.to_string(), handle);
            }
        }
        for index in 0..start {
            if self.libraries.entries[index].alive {
                self.bind_library(image, index, first, false)?;
            }
        }
        // Whoever runs first finds the variables of the others.
        for index in start..self.libraries.entries.len() {
            self.bind_library(image, index, 0, true)?;
        }
        self.bind_deferred(image)?;
        self.bind_guest_code(image, first)?;
        self.libraries.pending = Some(Request::Attach(start..self.libraries.entries.len(), after));
        Ok(())
    }

    #[cfg(any(black_steam, test, feature = "import-audit"))]
    fn steam_api_for_load(&mut self, request: &str) -> Option<u64> {
        let leaf = request.rsplit(['\\', '/']).next()?;
        if !leaf.eq_ignore_ascii_case("steam_api64.dll")
            && !leaf.eq_ignore_ascii_case("steam_api64")
            && !(crate::wow::enabled()
                && (leaf.eq_ignore_ascii_case("steam_api.dll")
                    || leaf.eq_ignore_ascii_case("steam_api")))
        {
            return None;
        }
        // A delay import has no slot in the executable's normal import table.
        let next = self.next_handle();
        Some(*self.modules.entry("steam_api64.dll".into()).or_insert(next))
    }

    pub(super) fn load_library(
        &mut self,
        image: &mut Image,
        request: &str,
        flags: u32,
        trace: bool,
    ) -> Result<u64> {
        self.load_module(image, request, flags, trace, true)
    }

    // The 32-bit bridge uses the same loader for implicit imports.
    pub(super) fn load_module(
        &mut self,
        image: &mut Image,
        request: &str,
        flags: u32,
        trace: bool,
        checked: bool,
    ) -> Result<u64> {
        #[cfg(black_steam)]
        if self.steam.is_some()
            && let Some(handle) = self.module(request)
            && self.module("steamclient64.dll") == Some(handle)
        {
            if !self.libraries.projected(handle, 1) {
                let file = super::content::Entry::steam_client()
                    .map_err(|e| format!("Steam client file: {e}"))?;
                if file.size > 128 << 20 {
                    return Err("Steam client image size".into());
                }
                let mut data = vec![0u8; file.size];
                file.read(0, &mut data)
                    .map_err(|e| format!("Steam client image: {e}"))?;
                self.project_dll(image, &data, handle)?;
            }
            return Ok(handle);
        }
        if flags & 0x63 != 0 {
            return self.load_data(image, request, flags);
        }
        #[cfg(black_steam)]
        if self.steam.is_some()
            && let Some(handle) = self.steam_api_for_load(request)
        {
            return Ok(handle);
        }
        if let Some((name, path)) = local_name(request) {
            if let Some(base) = self.libraries.named(&name) {
                self.libraries.retain(base, 0);
                return Ok(base);
            }
            let mut loads = Vec::new();
            let system = crate::wow::enabled() && matches!(&*name, "msvcrt.dll" | "ucrtbase.dll");
            if system || flags & 0xf00 != 0x800 {
                // No pages, import slots or callbacks are published until the whole request fits.
                let prepared = self
                    .prepare_library(image, &mut loads, name.clone(), path)
                    .and_then(|found| {
                        if found {
                            self.stage_below(image, &mut loads, checked)
                        } else {
                            Ok(false)
                        }
                    });
                match prepared {
                    Ok(true) => {
                        let base = loads[0].image.base;
                        self.install_prepared(image, loads, trace, AfterAttach::Return)?;
                        return Ok(base);
                    }
                    Ok(false) if !loads.is_empty() => {
                        set_error(image, 126)?;
                        return Ok(0);
                    }
                    Err(cause) => {
                        if !cause.starts_with(NO_ROOM) || std::env::var_os("BLACK_LOG").is_some() {
                            eprintln!("compat cannot map {name}: {cause}");
                        }
                        set_error(image, 8)?;
                        return Ok(0);
                    }
                    Ok(false) => (),
                }
            }
            if checked && !Self::imitates(&name) {
                set_error(image, 126)?;
                return Ok(0);
            }
        }
        if let Some(handle) = self.module(request) {
            return Ok(self.keep_loaded(handle));
        }
        set_error(image, 126)?;
        Ok(0)
    }

    pub(crate) fn vulkan_import(
        &mut self,
        image: &mut Image,
        cpu: &mut Cpu,
        symbol: &str,
        trace: bool,
    ) -> Result<bool> {
        if self.libraries.vulkan_imports_builtin {
            return Ok(false);
        }
        match self.bind_guest(image, VULKAN, symbol, trace)? {
            Guest::Target { .. } => Ok(true),
            Guest::NoExport => {
                self.missing_call(&format!("{VULKAN}!{symbol}"), cpu, image)?;
                Ok(true)
            }
            Guest::NoLibrary => {
                // Do not mix a local Vulkan loader with built-in exports.
                self.libraries.vulkan_imports_builtin = true;
                Ok(false)
            }
        }
    }

    pub(super) fn guest_import(
        &mut self,
        image: &mut Image,
        dll: &str,
        symbol: &str,
        trace: bool,
    ) -> Result<bool> {
        Ok(matches!(
            self.bind_guest(image, dll, symbol, trace)?,
            Guest::Target { .. }
        ))
    }

    fn bind_guest(
        &mut self,
        image: &mut Image,
        dll: &str,
        symbol: &str,
        trace: bool,
    ) -> Result<Guest> {
        let mut loads = Vec::new();
        let result = self.guest_target(image, dll, symbol, &mut loads)?;
        if let Guest::Target { address, .. } = result {
            if loads.is_empty() {
                self.libraries.pending = Some(Request::Jump(address));
            } else {
                self.install_libraries(image, loads, trace, AfterAttach::Jump(address))?;
            }
        }
        Ok(result)
    }

    // Staging is shared with inspection. Only bind_guest commits mappings and
    // schedules guest callbacks after the whole forwarder chain resolves.
    fn guest_target(
        &mut self,
        image: &mut Image,
        dll: &str,
        symbol: &str,
        loads: &mut Vec<Load>,
    ) -> Result<Guest> {
        let Some((name, path)) = local_name(dll) else {
            return Ok(Guest::NoLibrary);
        };
        let export = if let Some((_, lib)) = self.libraries.by_name(&name) {
            lib.module.export(image, symbol)?
        } else if let Some(lib) = loads.iter().find(|l| l.name == name) {
            lib.image.export_target(symbol)?
        } else if self.prepare_library(image, loads, name, path)? {
            loads.last().unwrap().image.export_target(symbol)?
        } else {
            return Ok(Guest::NoLibrary);
        };
        let forwarded = matches!(export, Some(Export::Forward(_)));
        Ok(
            match self.follow_export(image, export, Some(loads), false)? {
                Some((address, _)) => Guest::Target { address, forwarded },
                None => Guest::NoExport,
            },
        )
    }

    pub(crate) fn free_library(&mut self, image: &mut Image, handle: u64) -> Result<u64> {
        if let Some((index, lib)) = self
            .libraries
            .entries
            .iter_mut()
            .enumerate()
            .find(|(_, lib)| lib.alive && lib.module.base == handle)
        {
            if lib.release() {
                self.libraries.pending = Some(Request::Detach(index));
            }
            return Ok(1);
        }
        if self.modules.values().any(|&h| h == handle & !3) {
            return Ok(1);
        }
        set_error(image, 6)?;
        Ok(0)
    }

    pub(crate) fn retire_library(
        &mut self,
        image: &mut Image,
        index: usize,
        failed: bool,
    ) -> Result<()> {
        let lib = &mut self.libraries.entries[index];
        // Gate numbers outlive the pages of the importer. Never reuse a retired slot.
        let imports = lib.module.imports.clone();
        image.iat[imports.clone()].fill(usize::MAX);
        self.libraries
            .deferred
            .retain(|&(_, i)| !imports.contains(&i));
        self.libraries.below.remove(&lib.name);
        self.libraries.missing_frame_handler = None;
        lib.alive = false;
        lib.initialized = false;
        self.resources
            .retain(|handle, _| !lib.module.contains(*handle));
        image.exec.retain(|r| !lib.module.contains(r.start));
        image.windows.retain(|w| !lib.module.contains(w.start));
        image.unmap_pages(lib.module.base, lib.module.size as u64);
        if self.tls_atexit.is_some_and(|ip| lib.module.contains(ip)) {
            self.tls_atexit = None;
        }
        self.at_exit.retain(|&ip| !lib.module.contains(ip));
        self.at_quick_exit.retain(|&ip| !lib.module.contains(ip));
        if failed {
            self.reservations.remove(&lib.module.base);
            self.libraries.bytes -= lib.module.size;
            self.unbind_library(image, index)?;
            set_error(image, 1114)?;
        }
        Ok(())
    }

    pub(crate) fn activate_library(&mut self, image: &mut Image, index: usize) -> Result<()> {
        self.libraries.entries[index].initialized = true;
        self.bind_library(image, index, 0, false)?;
        self.bind_deferred(image)
    }

    pub(crate) fn library_tls(&mut self, image: &mut Image, index: usize, gs: u64) -> Result<()> {
        let module = &self.libraries.entries[index].module;
        if module.tls_size == 0 && module.tls.is_empty() {
            return Ok(());
        }
        let addr = self.alloc(image, module.tls_size.max(1) as u64)?;
        let module = &self.libraries.entries[index].module;
        let n = module.tls_template.len();
        let start = image.writable(addr, n)?;
        image.mem[start..start + n].copy_from_slice(&module.tls_template);
        if crate::wow::enabled() {
            crate::wow::set_module_tls(image, gs, module.tls_index, addr)?;
        }
        image.put64(gs + 0x4000 + module.tls_index as u64 * 8, addr)
    }

    pub(crate) fn new_thread_libraries(&mut self, image: &mut Image, gs: u64) -> Result<()> {
        for i in 0..self.libraries.entries.len() {
            if self.libraries.entries[i].alive {
                self.library_tls(image, i, gs)?;
            }
        }
        Ok(())
    }
}

#[test]
fn libraries_of_a_compiler_start_before_those_that_need_them() {
    let order = [
        "ucrtbase.dll",
        "vcruntime140.dll",
        "msvcr120.dll",
        "msvcp140_1.dll",
    ];
    assert!(order.map(of_compiler).is_sorted());
    assert!(order.iter().all(|name| of_compiler(name).is_some()));
    for other in [
        "msvcrt.dll",
        "kernel32.dll",
        "api-ms-win-crt-heap-l1-1-0.dll",
    ] {
        assert_eq!(of_compiler(other), None, "{other}");
    }
}

#[test]
fn fault_sites_are_module_relative_and_ignore_retired_libraries() {
    let mut image = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&image);
    assert_eq!(
        sys.fault_site(&image, image.entry).as_deref(),
        Some("exe+0x1000")
    );
    assert_eq!(sys.fault_site(&image, 8), None);
    let base = 0x6_4000_0000_u64;
    let mut dll = crate::tests::pe(&[0x90, 0xc3]);
    dll[0x97] |= 0x20;
    dll[0xb0..0xb8].copy_from_slice(&base.to_le_bytes());
    let directory = 0x98 + 112 + 3 * 8;
    dll[directory..directory + 4].copy_from_slice(&0x1100u32.to_le_bytes());
    dll[directory + 4..directory + 8].copy_from_slice(&12u32.to_le_bytes());
    dll[0x300..0x304].copy_from_slice(&0x1000u32.to_le_bytes());
    dll[0x304..0x308].copy_from_slice(&0x1002u32.to_le_bytes());
    sys.libraries.entries.push(Library {
        module: Module::install(&mut image, &dll, base, 1).unwrap(),
        path: "ignored".into(),
        name: "test library.dll".into(),
        notify_threads: true,
        initialized: true,
        refs: 1,
        alive: true,
        dependencies: vec![],
    });
    assert_eq!(
        sys.fault_site(&image, base + 0x1001).as_deref(),
        Some("test_library.dll+0x1001 function=0x1000")
    );
    assert_eq!(
        sys.fault_site(&image, base + 0x1002).as_deref(),
        Some("test_library.dll+0x1002")
    );
    let old = image.stack - 16;
    let first = image
        .windows
        .iter()
        .find(|w| w.start == base)
        .unwrap()
        .protection;
    assert_eq!(sys.protect(&mut image, base, 8192, 8, old), Ok(1));
    assert_eq!(image.read64(old).unwrap() as u32, first as u32);
    assert!(image.writable(base, 8192).is_ok());
    assert!(image.code(base + 0x1001).is_err());
    assert_eq!(sys.protect(&mut image, base + 4096, 4096, 0x80, old), Ok(1));
    assert_eq!(image.read64(old).unwrap() as u32, 8);
    assert!(image.code(base + 0x1001).is_ok());
    sys.libraries.entries[0].alive = false;
    assert_eq!(sys.fault_site(&image, base + 0x1001), None);
}

#[test]
fn a_data_load_needs_an_image_behind_its_handle() {
    let mut v = crate::tests::vm(&[0xc3]);
    let handle = v.sys.client_base();
    let name = "steamclient64.dll";
    v.sys.modules.insert(name.into(), handle);
    assert_eq!(v.sys.load_data(&mut v.image, name, 2), Ok(0));
}

#[test]
fn projected_modules_report_the_size_of_the_file_image() {
    let mut v = crate::tests::vm(&[0xc3]);
    let handle = v.sys.client_base();
    let name = "steamclient64.dll";
    v.sys.modules.insert(name.into(), handle);
    let mut file = crate::tests::pe(&[0xc3]);
    file[0x97] |= 0x20;
    v.sys.project_dll(&mut v.image, &file, handle).unwrap();
    let info = v.image.stack - 64;
    v.cpu.gpr[1] = u64::MAX;
    v.cpu.gpr[2] = handle;
    v.cpu.gpr[8] = info;
    v.cpu.gpr[9] = 24;
    assert_eq!(
        v.sys
            .process_modules("GetModuleInformation", &v.cpu, &mut v.image),
        Ok(1)
    );
    assert_eq!(v.image.read64(info + 8), Ok(8192));
    assert_eq!(v.sys.imitated_size(handle), None);
}

#[test]
fn projected_modules_are_read_only_and_not_executable() {
    let mut image = crate::tests::vm(&[0xc3]).image;
    let mut file = image.mem[..512].to_vec();
    file.extend_from_slice(&image.mem[4096..4608]);
    file[0x97] |= 0x20;
    let mut sys = System::new(&image);
    let handle = sys.module_base - 65536;
    sys.project_dll(&mut image, &file, handle).unwrap();
    assert_eq!(image.read64(handle).unwrap() as u16, 0x5a4d);
    assert_eq!(image.read64(handle + 4096).unwrap() as u8, 0xc3);
    assert_eq!(image.offset(handle, 8192), Ok(image.mem.offset(handle)));
    assert!(image.code(handle + 4096).is_err());
    assert!(image.put64(handle + 4096, 0).is_err());
    assert!(sys.project_dll(&mut image, &file, handle).is_err());
    let old = image.base + 1024;
    assert_eq!(
        sys.protect(&mut image, handle + 4096, 4096, 4, old)
            .unwrap(),
        0
    );
    assert_eq!(
        sys.virtual_alloc(&mut image, handle, 4096, 0x1000, 4)
            .unwrap(),
        0
    );
    assert_eq!(
        sys.virtual_alloc(&mut image, 0, 4096, 0x3000, 4).unwrap(),
        0x200000000
    );
    let mut cpu = Cpu::default();
    cpu.gpr[4] = image.stack;
    cpu.gpr[1] = handle;
    cpu.gpr[8] = 0x8000;
    sys.call("kernel32.dll!VirtualFree", &mut cpu, &mut image, false, b"")
        .unwrap();
    assert_eq!(cpu.gpr[0], 0);
    assert_eq!(image.read64(handle + 4096).unwrap() as u8, 0xc3);
    let mut vm = crate::tests::vm(&[0x48, 0x89, 0x08, 0xc3]);
    System::new(&vm.image)
        .project_dll(&mut vm.image, &file, handle)
        .unwrap();
    vm.cpu.gpr[0] = handle;
    assert_eq!(vm.run(), Err(format!("memory access {handle:#x}")));
    assert_eq!(vm.image.read64(handle).unwrap() as u16, 0x5a4d);
}

#[cfg(test)]
#[test]
fn steam_delay_import_reuses_the_session_module_and_export() {
    let mut image = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&image);
    assert_eq!(
        sys.load_library(&mut image, "steam_api64.dll", 0, false),
        Ok(0)
    );
    assert_eq!(sys.steam_api_for_load("unrelated.dll"), None);
    let module = sys.steam_api_for_load(r"C:\Ship\Steam_API64.DLL").unwrap();
    assert_eq!(sys.module("steam_api64.dll"), Some(module));
    assert_eq!(sys.steam_api_for_load("steam_api64"), Some(module));
    let export = sys
        .resolve(&image, module, "SteamAPI_RunCallbacks".into())
        .unwrap();
    assert_eq!(
        sys.functions[&export].as_ref(),
        "steam_api64.dll!SteamAPI_RunCallbacks"
    );
    assert_eq!(
        sys.resolve(&image, module, "SteamAPI_RunCallbacks".into()),
        Ok(export)
    );
    assert_eq!(sys.modules.values().filter(|&&m| m == module).count(), 1);
    let init = sys
        .resolve(&image, module, "SteamInternal_SteamAPI_Init".into())
        .unwrap();
    assert_ne!(init, 0);
    let manual_exports = [
        "SteamInternal_CreateInterface",
        "SteamAPI_SteamApps_v008",
        "SteamAPI_ISteamApps_GetCurrentGameLanguage",
        "SteamAPI_GetHSteamPipe",
        "SteamAPI_ManualDispatch_Init",
        "SteamAPI_ManualDispatch_RunFrame",
        "SteamAPI_ManualDispatch_GetNextCallback",
        "SteamAPI_ManualDispatch_FreeLastCallback",
        "SteamAPI_ManualDispatch_GetAPICallResult",
    ];
    for name in manual_exports {
        assert!(steam_export(name));
        assert_ne!(sys.resolve(&image, module, name.into()).unwrap(), 0);
    }
    for (name, expected) in [
        ("SteamInternal_SteamAPI_Init", init),
        ("SteamAPI_ManualDispatch_Unknown", 0),
        ("SteamAPI_SteamApps_v008A", 0),
        ("UnityPluginLoad", 0),
        ("UnityPluginUnload", 0),
        ("SteamAPI_RunCallbacks", export),
    ] {
        let mut cpu = Cpu::default();
        cpu.gpr[4] = image.stack;
        cpu.gpr[1] = module;
        cpu.gpr[2] = image.stack - 128;
        let p = image.writable(cpu.gpr[2], name.len() + 1).unwrap();
        image.mem[p..p + name.len()].copy_from_slice(name.as_bytes());
        image.mem[p + name.len()] = 0;
        sys.call(
            "kernel32.dll!GetProcAddress",
            &mut cpu,
            &mut image,
            false,
            &[],
        )
        .unwrap();
        assert_eq!(cpu.gpr[0], expected);
        if expected == 0 {
            assert_eq!(image.read64(image.teb + 0x68).unwrap() as u32, 127);
        }
    }
    assert_eq!(sys.functions.len(), 2 + manual_exports.len());
}

#[test]
fn resources_are_scoped_to_their_loaded_module() {
    let mut image = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&image);
    let base = 0x6_4000_0000_u64;
    let mut dll = crate::tests::pe(&[0xc3]);
    dll[0x97] |= 0x20;
    dll[0xb0..0xb8].copy_from_slice(&base.to_le_bytes());
    let dir = 0x98 + 112 + 16;
    dll[dir..dir + 4].copy_from_slice(&0x1100u32.to_le_bytes());
    dll[dir + 4..dir + 8].copy_from_slice(&96u32.to_le_bytes());
    let tree = &mut dll[0x300..];
    for (n, (key, offset)) in [(10u32, 0x80000018u32), (77, 0x80000030), (9, 72)]
        .into_iter()
        .enumerate()
    {
        let at = n * 24;
        tree[at + 14] = 1;
        tree[at + 16..at + 20].copy_from_slice(&key.to_le_bytes());
        tree[at + 20..at + 24].copy_from_slice(&offset.to_le_bytes());
    }
    tree[72..76].copy_from_slice(&0x1158u32.to_le_bytes());
    tree[76] = 8;
    tree[88..96].copy_from_slice(b"resource");
    sys.libraries.entries.push(Library {
        module: Module::install(&mut image, &dll, base, 1).unwrap(),
        path: "resource.dll".into(),
        name: "resource.dll".into(),
        notify_threads: false,
        initialized: true,
        refs: 1,
        alive: true,
        dependencies: vec![],
    });
    let call = |sys: &mut System, image: &mut Image, op: &str, args: [u64; 4]| {
        let mut cpu = Cpu::default();
        for (i, arg) in [1, 2, 8, 9].into_iter().zip(args) {
            cpu.gpr[i] = arg;
        }
        sys.resource_call(image, &cpu, op).unwrap()
    };
    let args = [base, 10, 77, 0x409];
    let h = call(&mut sys, &mut image, "FindResourceExW", args);
    assert_eq!(h, base + 0x1148);
    assert_eq!(call(&mut sys, &mut image, "LoadResource", [0, h, 0, 0]), 0);
    assert_eq!(
        call(&mut sys, &mut image, "LoadResource", [base, h, 0, 0]),
        base + 0x1158
    );
    assert_eq!(
        call(&mut sys, &mut image, "SizeofResource", [base, h, 0, 0]),
        8
    );
    assert_eq!(
        image.read64(base + 0x1158),
        Ok(u64::from_le_bytes(*b"resource"))
    );
    for (offset, invalid) in [
        (20u64, 0x80000060u32),
        (44, 48),
        (68, 0x80000048),
        (68, 81),
        (72, 0x1ffc),
        (76, u32::MAX),
    ] {
        let p = image.offset(base + 0x1100 + offset, 4).unwrap();
        let original: [u8; 4] = image.mem[p..p + 4].try_into().unwrap();
        image.mem[p..p + 4].copy_from_slice(&invalid.to_le_bytes());
        assert_eq!(call(&mut sys, &mut image, "FindResourceExW", args), 0);
        image.mem[p..p + 4].copy_from_slice(&original);
    }
    sys.retire_library(&mut image, 0, false).unwrap();
    assert_eq!(
        call(&mut sys, &mut image, "LoadResource", [base, h, 0, 0]),
        0
    );
    assert_eq!(call(&mut sys, &mut image, "FindResourceExW", args), 0);
}
