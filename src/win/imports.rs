use super::*;

#[allow(
    unreachable_patterns,
    unused_variables,
    clippy::match_like_matches_macro
)]
fn dispatched(dll: &str, op: &str) -> bool {
    include!(concat!(env!("OUT_DIR"), "/exports.rs"))
}

#[allow(
    unused_variables,
    clippy::match_single_binding,
    clippy::match_like_matches_macro
)]
pub(super) fn stopping_stub(dll: &str, op: &str) -> bool {
    byte_classify(dll, op, 0, 0).is_none() && include!(concat!(env!("OUT_DIR"), "/stubs.rs"))
}

// The caller has applied byte_import and api_set_host. Synthetic COM methods
// are internal dispatch entries, not exports available to GetProcAddress.
pub(super) fn builtin(dll: &str, op: &str) -> bool {
    if stopping_stub(dll, op) || op.contains("::") {
        return false;
    }
    if dispatched(dll, op) {
        return true;
    }
    match dll {
        "msvcrt.dll" | "ucrtbase.dll" | "vcruntime140.dll" | "api-ms-win-crt-heap-l1-1-0.dll"
            if heap::Op::parse(op).is_some() =>
        {
            true
        }
        "kernel32.dll" | "kernelbase.dll"
            if sync::interlocked::parse(op).is_some()
                || sync::interlocked::Pair::parse(op).is_some() =>
        {
            true
        }
        "dinput8.dll" => matches!(op, "DirectInput8Create" | "#1"),
        "quartz.dll" => dshow::exports(op),
        "d3d9.dll" => d3d9::exports(op),
        "opengl32.dll" => wgl::exports(op),
        "xaudio2_8.dll" | "xaudio2_9.dll" => xaudio::exports(dll, op),
        "vulkan-1.dll" => vkguest::exports(op),
        "ddraw.dll" => ddraw::exports(op),
        "dsound.dll" => dsound::exports(op),
        "mfplat.dll" | "mf.dll" | "mfreadwrite.dll" => mf::exports(dll, op),
        "winhttp.dll" => winhttp::exports(op),
        #[cfg(any(target_os = "android", black_mac_vulkan))]
        "d3d11.dll" => op == "D3D11CreateDevice",
        #[cfg(any(target_os = "android", black_mac_vulkan))]
        "d3d12.dll" => matches!(
            op,
            "#101"
                | "D3D12CreateDevice"
                | "D3D12SerializeRootSignature"
                | "D3D12SerializeVersionedRootSignature"
        ),
        #[cfg(any(target_os = "android", black_mac_vulkan))]
        "dxgi.dll" => matches!(
            op,
            "CreateDXGIFactory"
                | "CreateDXGIFactory1"
                | "CreateDXGIFactory2"
                | "DXGIGetDebugInterface"
                | "DXGIGetDebugInterface1"
        ),
        "baselib.dll" if baselib_loader::operation(op).is_some() => true,
        "baselib.dll" => {
            let op = op
                .strip_prefix('?')
                .and_then(|s| s.split_once("@il2cpp_baselib@@"))
                .map_or(op, |(n, _)| n);
            matches!(
                op,
                "Baselib_Thread_GetCurrentThreadId" | "Baselib_Thread_YieldExecution"
            ) || op
                .strip_prefix("Baselib_SystemSemaphore_")
                .is_some_and(|s| {
                    matches!(
                        s,
                        "Free"
                            | "FreeInplace"
                            | "Create"
                            | "CreateInplace"
                            | "Release"
                            | "Acquire"
                            | "TryAcquire"
                            | "TryTimedAcquire"
                    )
                })
        }
        "steam_api64.dll" => {
            matches!(
                op,
                "SteamAPI_RegisterCallback"
                    | "SteamAPI_RegisterCallResult"
                    | "SteamAPI_UnregisterCallback"
                    | "SteamAPI_UnregisterCallResult"
                    | "SteamAPI_RunCallbacks"
            ) || cfg!(target_os = "android") && dll::steam_export(op)
        }
        _ if xinput::is_dll(dll) => xinput::Operation::lookup(dll, op).is_some(),
        _ => {
            byte_classify(dll, op, 0, 0).is_some()
                || matches!(
                    (dll, op),
                    (
                        "api-ms-win-crt-runtime-l1-1-0.dll",
                        "_initterm" | "_initterm_e"
                    ) | ("api-ms-win-crt-utility-l1-1-0.dll" | "msvcrt.dll", "qsort")
                        | ("user32.dll", "GetThreadDesktop")
                        | ("hid.dll", "HidD_FreePreparsedData")
                )
        }
    }
}

impl System {
    pub(super) fn public_proc(
        &mut self,
        image: &Image,
        module: u64,
        symbol: String,
    ) -> Result<u64> {
        let Some((dll, _)) = self.modules.iter().find(|(_, h)| **h == module) else {
            return Ok(0);
        };
        let name = format!("{dll}!{symbol}");
        let (dll, op) = byte_import(&name).ok_or("invalid DLL symbol")?;
        // steamclient64 is installed only after attaching to the real client.
        // Its synthetic vtable entries are private, unlike the two DLL exports.
        if !(builtin(api_set_host(dll), op)
            || dll == "steam_api64.dll" && dll::steam_export(op)
            || dll == "steamclient64.dll"
                && matches!(op, "CreateInterface" | "Steam_ReleaseThreadLocalMemory"))
        {
            return Ok(0);
        }
        self.resolve(image, module, symbol)
    }
}

/// Whether this diagnostic run skips unsupported operations instead of stopping.
pub(crate) fn surveying() -> bool {
    static ON: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var_os("BLACK_SURVEY").is_some_and(|s| s == "1"));
    *ON
}

/// In a survey run, name a failed operation once and go on. Otherwise return the failure.
pub(super) fn skip(name: &str, cause: String) -> Result<()> {
    if !surveying() {
        return Err(cause);
    }
    note(&format!("survey skipped {name}: {cause}"));
    Ok(())
}

/// Report a tolerated condition the first time it appears.
pub(super) fn note(line: &str) {
    static SEEN: std::sync::Mutex<BTreeSet<String>> = std::sync::Mutex::new(BTreeSet::new());
    if let Ok(mut seen) = SEEN.lock()
        && seen.len() < 512
        && !seen.contains(line)
    {
        eprintln!("compat {line}");
        seen.insert(line.to_owned());
    }
}

#[derive(Default)]
pub(super) struct Missing {
    strict: bool,
    logged: Option<BTreeSet<String>>,
    failures: BTreeSet<String>,
}

impl Missing {
    // Optional exports can be queried on every frame. Keep one diagnostic
    // per symbol even without BLACK_LOG, bounded for guest-supplied names.
    fn report(&mut self, name: &str, tid: u32, ret: u64, source: &str) {
        if self.failures.len() >= 512 || self.failures.contains(name) {
            return;
        }
        let name: String = name
            .chars()
            .take(256)
            .flat_map(char::escape_debug)
            .collect();
        if self.failures.insert(name.clone()) {
            eprintln!(
                "compat missing import {name} tid={tid} ip={ret:#x} error=127 source={source}"
            );
        }
    }

    pub(super) fn unavailable(&mut self, name: &str, code: u64) -> u64 {
        if let Some(log) = &mut self.logged
            && !log.contains(name)
        {
            log.insert(name.to_owned());
            eprintln!("compat unavailable {name} result={code:#x}");
        }
        code
    }

    pub(super) fn from_environment() -> Self {
        Self {
            strict: std::env::var_os("BLACK_STRICT_IMPORTS").is_some_and(|s| s == "1"),
            logged: std::env::var_os("BLACK_LOG").map(|_| BTreeSet::new()),
            ..Self::default()
        }
    }
}

impl System {
    pub(crate) fn surveying() -> bool {
        surveying()
    }

    pub(crate) fn skip_steam(cause: String) -> Result<()> {
        skip("Steam event", cause)
    }

    /// Diagnostic runs and launchers for players: name an operation Black does not support and let the program
    /// go on with a zero result, so that one run finds several of them.
    pub(crate) fn survey(name: &str, cause: String, cpu: &mut Cpu, stack: u64) -> Result<()> {
        if !surveying() {
            return Err(cause);
        }
        // A graphics or Steam call that fails its checks leaves the rest of the program usable.
        let service = [
            "d3d12.dll!",
            "dxgi.dll!",
            "steam_api64.dll!",
            "steamclient64.dll!",
        ]
        .iter()
        .any(|dll| name.starts_with(dll));
        if !service && !cause.starts_with("unsupported ") {
            return Err(format!("{cause} in {name}"));
        }
        skip(name, cause)?;
        cpu.gpr[0] = 0;
        cpu.gpr[4] = stack + 8;
        Ok(())
    }

    pub(super) fn missing_proc(
        &mut self,
        image: &mut Image,
        handle: u64,
        symbol: &str,
        ret: u64,
    ) -> Result<()> {
        let name = if handle == 0 || handle == image.base {
            self.files.executable().rsplit('\\').next()
        } else if let Some(library) = self.libraries.by_base(handle) {
            Some(library.name.as_str())
        } else {
            self.modules
                .iter()
                .find(|(_, h)| **h == handle)
                .map(|(name, _)| name.as_str())
        };
        let import = match name {
            Some(module) => format!("{module}!{symbol}"),
            None => format!("{handle:#x}!{symbol}"),
        };
        self.missing
            .report(&import, image.tid, ret, "GetProcAddress");
        set_error(image, 127)
    }

    // Resolve static imports once per dispatch-cache miss. Keep internal
    // vtable slots (System::functions) out of public export validation.
    pub(crate) fn builtin_import(name: &str) -> bool {
        byte_import(name).is_some_and(|(dll, op)| builtin(api_set_host(dll), op))
    }

    pub(crate) fn unbound(
        &mut self,
        name: &str,
        cpu: &mut Cpu,
        image: &mut Image,
        trace: bool,
    ) -> Result<()> {
        let (dll, symbol) = byte_import(name).ok_or("malformed import")?;
        if self.guest_import(image, api_set_host(dll), symbol, trace)? {
            return Ok(());
        }
        self.missing_call(name, cpu, image)
    }

    pub(super) fn missing_call(
        &mut self,
        name: &str,
        cpu: &mut Cpu,
        image: &mut Image,
    ) -> Result<()> {
        let ret = image.read64(cpu.gpr[4])?;
        self.missing.report(name, image.tid, ret, "IAT");
        if self.missing.strict {
            return Err(format!("import {name} from {ret:#x}"));
        }
        set_error(image, 127)?;
        cpu.gpr[0] = 0;
        cpu.gpr[4] += 8;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_exports_follow_dispatch_and_reject_synthetic_methods() {
        for name in [
            "kernel32.dll!GetLastError",
            "kernelbase.dll!InterlockedCompareExchangePointer",
            "kernel32.dll!InterlockedPushEntrySList",
            "ucrtbase.dll!_aligned_offset_malloc",
            "msvcrt.dll!calloc",
            "api-ms-win-core-threadpool-l1-1-0.dll!CreateThreadpool",
            "api-ms-win-crt-math-l1-1-0.dll!_fdopen",
            "ws2_32.dll!#115",
            "xinput1_4.dll!#100",
            "user32.dll!MessageBoxW",
            "d3d12.dll!#102",
            "baselib.dll!?Baselib_SystemSemaphore_TryAcquire@il2cpp_baselib@@YA_N",
        ] {
            assert!(System::builtin_import(name), "{name}");
        }
        let image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        for name in [
            "kernel32.dll!GetLastErrorX",
            "kernel32.dll!WindowsNoSuchExport",
            "kernel32.dll!#61337",
            "api-ms-win-unknown-l1-1-0.dll!GetLastError",
            "user32.dll!GetLastError",
            "user32.dll!Unknown",
            "d3d12.dll!Unsupported",
            "ole32.dll!IMalloc::Free",
            "ws2_32.dll!#61337",
            "xinput9_1_0.dll!#100",
        ] {
            assert!(!System::builtin_import(name), "{name}");
            let (dll, op) = name.split_once('!').unwrap();
            if let Some(module) = sys.module(dll) {
                assert_eq!(sys.public_proc(&image, module, op.into()), Ok(0), "{name}");
            }
        }
        assert!(sys.functions.is_empty());
    }

    #[test]
    fn steam_client_factory_requires_its_handle_and_hides_private_slots() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let module = sys.module_base - 65536;
        assert_eq!(
            sys.public_proc(&image, module, "CreateInterface".into()),
            Ok(0)
        );
        sys.modules.insert("steamclient64.dll".into(), module);
        for name in [
            "CreateInterface",
            "Steam_ReleaseThreadLocalMemory",
            "ISteamClient.0",
            "CreateInterfaceA",
        ] {
            let mut cpu = Cpu::default();
            cpu.gpr[4] = image.stack;
            cpu.gpr[1] = module;
            cpu.gpr[2] = image.stack - 128;
            paths::write(&mut image, cpu.gpr[2], name, false, name.len()).unwrap();
            sys.call(
                "kernel32.dll!GetProcAddress",
                &mut cpu,
                &mut image,
                false,
                &[],
            )
            .unwrap();
            if matches!(name, "CreateInterface" | "Steam_ReleaseThreadLocalMemory") {
                assert_eq!(
                    sys.functions[&cpu.gpr[0]].as_ref(),
                    format!("steamclient64.dll!{name}")
                );
            } else {
                assert_eq!(cpu.gpr[0], 0);
                assert_eq!(image.read64(image.teb + 0x68).unwrap() as u32, 127);
            }
        }
    }

    #[test]
    fn get_proc_address_records_names_and_ordinals_without_tracing() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        sys.missing = Missing::default();
        let module = sys.module("msvcrt.dll").unwrap();
        let ptr = image.stack - 128;
        paths::write(&mut image, ptr, "Absent", false, "Absent".len()).unwrap();
        for arg in [ptr, 61337, ptr] {
            let mut cpu = Cpu::default();
            cpu.gpr[1] = module;
            cpu.gpr[2] = arg;
            cpu.gpr[4] = image.stack;
            cpu.gpr[0] = u64::MAX;
            set_error(&mut image, 0).unwrap();
            sys.call(
                "kernel32.dll!GetProcAddress",
                &mut cpu,
                &mut image,
                false,
                &[],
            )
            .unwrap();
            assert_eq!(cpu.gpr[0], 0);
            assert_eq!(image.read64(image.teb + 0x68).unwrap() as u32, 127);
        }
        assert_eq!(sys.missing.failures.len(), 2);
        assert!(sys.missing.failures.contains("msvcrt.dll!Absent"));
        assert!(sys.missing.failures.contains("msvcrt.dll!#61337"));
    }

    #[test]
    fn missing_calls_preserve_the_stack_in_strict_mode_and_log_once_otherwise() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let mut cpu = Cpu::default();
        let symbol = "kernel32.dll!Absent";
        sys.missing = Missing {
            strict: false,
            ..Missing::default()
        };
        for _ in 0..2 {
            cpu.gpr[4] = image.stack;
            cpu.gpr[0] = u64::MAX;
            set_error(&mut image, 0).unwrap();
            sys.unbound(symbol, &mut cpu, &mut image, false).unwrap();
            assert_eq!(cpu.gpr[0], 0);
            assert_eq!(cpu.gpr[4], image.stack + 8);
            assert_eq!(image.read64(image.teb + 0x68).unwrap() as u32, 127);
        }
        assert_eq!(sys.missing.failures.len(), 1);
        sys.missing.strict = true;
        cpu.gpr[4] = image.stack;
        let error = sys
            .unbound(symbol, &mut cpu, &mut image, false)
            .unwrap_err();
        assert!(error.contains(symbol));
        assert_eq!(cpu.gpr[4], image.stack);
    }
}
