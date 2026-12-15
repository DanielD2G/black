use super::*;
use crate::pe::Export;
use crate::pe::dll::{Module, layout};
use std::ops::Range;

mod forward;

const VULKAN: &str = "vulkan-1.dll";
const MAX_DLLS: usize = 48;
const MAX_MAPPED: usize = 256 << 20;

pub(crate) enum Request {
    Attach(Range<usize>, AfterAttach),
    Jump(u64),
    Detach(usize),
}

pub(crate) enum AfterAttach {
    Return,
    Lookup {
        owner: u64,
        dependencies: Vec<usize>,
    },
    Jump(u64),
}

#[derive(Default)]
pub(crate) struct Libraries {
    pub(super) bytes: usize,
    projections: Vec<std::ops::Range<u64>>,
    pub(crate) entries: Vec<Library>,
    pub(crate) pending: Option<Request>,
    pub(crate) redirects: Vec<u64>,
    deferred: Vec<(usize, usize)>,
    vulkan_imports_builtin: bool,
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
    pub(super) name: String,
    refs: usize,
    alive: bool,
    dependencies: Vec<usize>,
}

impl Library {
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

    pub(super) fn projected(&self, base: u64, size: u64) -> bool {
        self.projections
            .iter()
            .any(|r| base < r.end && base.saturating_add(size.max(1)) > r.start)
    }

    pub(super) fn named(&self, key: &str) -> Option<u64> {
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
            | "SteamInternal_FindOrCreateUserInterface"
    ) || steam_flat::lookup(name).is_some()
}

fn local_name(name: &str) -> Option<(String, String)> {
    let mut path = name.replace('/', "\\");
    let file = path.rsplit('\\').next()?;
    if !file.contains('.') {
        path.push_str(".dll")
    }
    let key = guest_path(&path).ok()?;
    let name = key.rsplit('\\').next()?;
    if !name.ends_with(".dll")
        || name.starts_with("api-ms-")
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
        )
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

    #[cfg(any(target_os = "android", test))]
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
        let Some((path, data)) = self.files.library(&path)? else {
            return Ok(false);
        };
        let (preferred, size) = layout(&data)?;
        let index = self.libraries.entries.len() + loads.len();
        let pending = loads.iter().map(|l| l.image.main_len).sum::<usize>();
        if index >= MAX_DLLS
            || self.libraries.bytes + pending + size > MAX_MAPPED
            || image.windows.len() + loads.len() >= crate::pe::MAX_WINDOWS
        {
            return Err("DLL mapping budget".into());
        }
        let mut base = preferred;
        loop {
            let end = base + size as u64;
            if end > MODULES {
                return Err("DLL address space".into());
            }
            let collision = std::iter::once((image.base, image.main_len as u64))
                .chain(self.reservations.iter().map(|(&p, &n)| (p, n)))
                .chain(
                    loads
                        .iter()
                        .map(|l| (l.image.base, l.image.main_len as u64)),
                )
                .find(|&(p, n)| base < p + n && end > p);
            let Some((start, len)) = collision else { break };
            base = (start + len + 65535) & !65535;
        }
        let first =
            image.imports.len() + loads.iter().map(|l| l.image.imports.len()).sum::<usize>();
        let part = Module::prepare(&data, base, first, index as u32 + 1)?;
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
        for function in image.imports.values().skip(first) {
            let Some((dll, _)) = function.split_once('!') else {
                continue;
            };
            if !self.modules.contains_key(dll) {
                let handle = MODULES + self.modules.len() as u64 * 65536;
                self.modules.insert(dll.to_string(), handle);
            }
        }
        for index in 0..start {
            if self.libraries.entries[index].alive {
                self.bind_library(image, index, first)?;
            }
        }
        self.bind_deferred(image)?;
        self.libraries.pending = Some(Request::Attach(start..self.libraries.entries.len(), after));
        Ok(())
    }

    #[cfg(any(target_os = "android", test))]
    fn steam_api_for_load(&mut self, request: &str) -> Option<u64> {
        let leaf = request.rsplit(['\\', '/']).next()?;
        if !leaf.eq_ignore_ascii_case("steam_api64.dll")
            && !leaf.eq_ignore_ascii_case("steam_api64")
        {
            return None;
        }
        // A delay import has no slot in the executable's normal import table.
        let next = MODULES + self.modules.len() as u64 * 65536;
        Some(*self.modules.entry("steam_api64.dll".into()).or_insert(next))
    }

    pub(super) fn load_library(
        &mut self,
        image: &mut Image,
        request: &str,
        flags: u32,
        trace: bool,
    ) -> Result<u64> {
        if flags & 0x63 != 0 {
            set_error(image, 87)?;
            return Ok(0);
        }
        #[cfg(target_os = "android")]
        if self.steam.is_some()
            && let Some(handle) = self.steam_api_for_load(request)
        {
            return Ok(handle);
        }
        #[cfg(target_os = "android")]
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
        if let Some((name, path)) = local_name(request) {
            if let Some(base) = self.libraries.named(&name) {
                self.libraries.retain(base, 0);
                return Ok(base);
            }
            let mut loads = Vec::new();
            if flags & 0xf00 != 0x800 && self.prepare_library(image, &mut loads, name, path)? {
                let base = loads[0].image.base;
                self.install_libraries(image, loads, trace, AfterAttach::Return)?;
                return Ok(base);
            }
        }
        if let Some(handle) = self.module(request) {
            return Ok(handle);
        }
        set_error(image, 126)?;
        Ok(0)
    }

    pub(crate) fn vulkan_import(
        &mut self,
        image: &mut Image,
        symbol: &str,
        trace: bool,
    ) -> Result<bool> {
        if self.libraries.vulkan_imports_builtin {
            return Ok(false);
        }
        if self.guest_import(image, VULKAN, symbol, trace)? {
            return Ok(true);
        }
        if self.libraries.named(VULKAN).is_some() {
            return Err(format!("missing DLL export {VULKAN}!{symbol}"));
        }
        // A missing local loader binds the static imports to the built-in module once.
        self.libraries.vulkan_imports_builtin = true;
        Ok(false)
    }

    pub(super) fn guest_import(
        &mut self,
        image: &mut Image,
        dll: &str,
        symbol: &str,
        trace: bool,
    ) -> Result<bool> {
        let Some((name, path)) = local_name(dll) else {
            return Ok(false);
        };
        let mut loads = Vec::new();
        let export = if let Some((_, lib)) = self.libraries.by_name(&name) {
            lib.module.export(image, symbol)?
        } else if self.prepare_library(image, &mut loads, name, path)? {
            loads[0].image.export_target(symbol)?
        } else {
            return Ok(false);
        };
        let Some((target, _)) = self.follow_export(image, export, Some(&mut loads))? else {
            if loads.is_empty() {
                return Ok(false);
            }
            return Err(format!("missing DLL export {dll}!{symbol}"));
        };
        if loads.is_empty() {
            self.libraries.pending = Some(Request::Jump(target));
        } else {
            self.install_libraries(image, loads, trace, AfterAttach::Jump(target))?;
        }
        Ok(true)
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
        if self.modules.values().any(|&h| h == handle) {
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
        lib.alive = false;
        lib.initialized = false;
        self.resources
            .retain(|handle, _| !lib.module.contains(*handle));
        image.exec.retain(|r| !lib.module.contains(r.start));
        image.windows.retain(|w| !lib.module.contains(w.start));
        if self.tls_atexit.is_some_and(|ip| lib.module.contains(ip)) {
            self.tls_atexit = None;
        }
        self.at_exit.retain(|&ip| !lib.module.contains(ip));
        self.at_quick_exit.retain(|&ip| !lib.module.contains(ip));
        if failed {
            set_error(image, 1114)?;
        }
        Ok(())
    }

    pub(crate) fn activate_library(&mut self, image: &mut Image, index: usize) -> Result<()> {
        self.libraries.entries[index].initialized = true;
        self.bind_library(image, index, 0)?;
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
fn fault_sites_are_module_relative_and_ignore_retired_libraries() {
    let mut image = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&image);
    assert_eq!(
        sys.fault_site(&image, image.entry).as_deref(),
        Some("exe+0x1000")
    );
    assert_eq!(sys.fault_site(&image, 8), None);
    let base = 0x6f40_0000_0000_u64;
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
    sys.libraries.entries[0].alive = false;
    assert_eq!(sys.fault_site(&image, base + 0x1001), None);
}

#[test]
fn projected_modules_are_read_only_and_not_executable() {
    let mut image = crate::tests::vm(&[0xc3]).image;
    let mut file = image.mem[..512].to_vec();
    file.extend_from_slice(&image.mem[4096..4608]);
    file[0x97] |= 0x20;
    let mut sys = System::new(&image);
    let handle = 0x6fff_0000_0000;
    let len = image.mem.len();
    sys.project_dll(&mut image, &file, handle).unwrap();
    assert_eq!(image.read64(handle).unwrap() as u16, 0x5a4d);
    assert_eq!(image.read64(handle + 4096).unwrap() as u8, 0xc3);
    assert_eq!(image.mem.len(), len + 8192);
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
    let base = 0x6f40_0000_0000_u64;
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
