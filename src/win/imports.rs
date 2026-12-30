use super::*;

/// What the dispatchers answer by name, in order.
static NAMES: &[(&str, &[&str])] = include!(concat!(env!("OUT_DIR"), "/names.rs"));

pub(crate) fn names(dll: &str) -> &'static [&'static str] {
    NAMES
        .binary_search_by_key(&dll, |entry| entry.0)
        .map_or(&[], |index| NAMES[index].1)
}

fn dispatched(dll: &str, op: &str) -> bool {
    names(dll).binary_search(&op).is_ok()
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
    dispatched(dll, op) || listed(dll, op)
}

// What the dispatchers do not name in a pattern.
fn listed(dll: &str, op: &str) -> bool {
    match dll {
        "msvcrt.dll" if !crate::wow::enabled() && time::variable(op).is_some() => true,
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
        // Answered by `wow`, for the only programs that ask to know.
        "kernel32.dll" | "kernelbase.dll" if op == "IsWow64Process" => crate::wow::enabled(),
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
        "d3d11.dll" => matches!(op, "D3D11CreateDevice" | "D3D11CreateDeviceAndSwapChain"),
        #[cfg(any(target_os = "android", black_mac_vulkan))]
        "d3d12.dll" => matches!(
            op,
            "#101"
                | "D3D12CreateDevice"
                | "D3D12SerializeRootSignature"
                | "D3D12SerializeVersionedRootSignature"
                | "D3D12CreateRootSignatureDeserializer"
                | "D3D12CreateVersionedRootSignatureDeserializer"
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
            ) || cfg!(black_steam) && dll::steam_export(op)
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

/// The error of Windows for a function that is not there.
const NO_CALL: u64 = 120;

/// What a function that nobody has answers. A status of zero says that all went well, and then the program
/// uses what was never written, so those fail. A name says what it returns by how it starts.
fn absent(dll: &str, op: &str) -> u64 {
    // And the ones that start so and return a number, an address or a truth.
    let (code, families, others): (u64, &[&str], &[&str]) = match dll {
        "ntdll.dll"
            if matches!(
                op,
                "RtlRunOnceExecuteOnce" | "RtlUTF8ToUnicodeN" | "RtlAcquirePrivilege"
            ) =>
        {
            return 0xc0000002;
        }
        "ntdll.dll" => (
            0xc0000002,
            &["Nt", "Zw", "Ldr"],
            &[
                "NtGetCurrentProcessorNumber",
                "NtGetCurrentProcessorNumberEx",
                "NtGetTickCount",
                "ZwGetCurrentProcessorNumber",
                "ZwGetCurrentProcessorNumberEx",
                "LdrControlFlowGuardEnforced",
                "LdrFlushAlternateResourceModules",
                "LdrGetFailureData",
                "LdrIsModuleSxsRedirected",
                "LdrProcessRelocationBlock",
                "LdrProcessRelocationBlockEx",
                "LdrResolveDelayLoadedAPI",
                "LdrSetMUICacheType",
                "LdrStandardizeSystemPath",
                "LdrUnloadAlternateResourceModule",
                "LdrUnloadAlternateResourceModuleEx",
            ],
        ),
        "ole32.dll" | "combase.dll" => (
            dxgi::NOT_IMPLEMENTED,
            &[
                "Co",
                "Ole",
                "Stg",
                "Create",
                "CLSIDFrom",
                "ProgIDFrom",
                "IIDFrom",
                "StringFromCLSID",
                "StringFromIID",
                "GetClassFile",
                "GetConvertStg",
                "GetErrorInfo",
                "GetHGlobalFrom",
                "GetRunningObjectTable",
                "SetConvertStg",
                "SetErrorInfo",
                "BindMoniker",
                "MkParseDisplayName",
                "MonikerCommonPrefixWith",
                "MonikerRelativePathTo",
                "PropVariant",
                "FreePropVariantArray",
                "FmtIdToPropStgName",
                "PropStgNameToFmtId",
                "Read",
                "Write",
                "DoDragDrop",
                "RegisterDragDrop",
                "RevokeDragDrop",
            ],
            &[
                "CoAddRefServerProcess",
                "CoBuildVersion",
                "CoDosDateTimeToFileTime",
                "CoFileTimeToDosDateTime",
                "CoGetCurrentProcess",
                "CoIsHandlerConnected",
                "CoIsOle1Class",
                "CoLoadLibrary",
                "CoReleaseServerProcess",
                "CoTaskMemAlloc",
                "CoTaskMemRealloc",
                "OleBuildVersion",
                "OleCreateMenuDescriptor",
                "OleDuplicateData",
                "OleGetIconOfClass",
                "OleGetIconOfFile",
                "OleIsRunning",
                "OleMetafilePictFromIconAndLabel",
                "StgConvertPropertyToVariant",
                "StgConvertVariantToProperty",
                "StgPropertyLengthAsVariant",
            ],
        ),
        "wer.dll"
        | "kernel32.dll"
        | "kernelbase.dll"
        | "api-ms-win-core-windowserrorreporting-l1-1-0.dll"
        | "api-ms-win-core-windowserrorreporting-l1-1-1.dll" => {
            (dxgi::NOT_IMPLEMENTED, &["Wer"], &[])
        }
        "dwmapi.dll" => (dxgi::NOT_IMPLEMENTED, &["Dwm"], &["DwmDefWindowProc"]),
        "dxcore.dll" => (dxgi::NOT_IMPLEMENTED, &["DXCore"], &[]),
        "dxgi.dll" => (
            dxgi::NOT_IMPLEMENTED,
            &["DXGI", "CreateDXGI"],
            &["DXGID3D10GetLayeredDeviceSize"],
        ),
        "d3d11.dll" => (
            dxgi::NOT_IMPLEMENTED,
            &["D3D11", "CreateDirect3D11"],
            &["D3D11CoreGetLayeredDeviceSize"],
        ),
        "d3d12.dll" => (
            dxgi::NOT_IMPLEMENTED,
            &["D3D12"],
            &[
                "D3D12CoreGetLayeredDeviceSize",
                "D3D12PIXEventsReplaceBlock",
                "D3D12PIXGetThreadInfo",
                "D3D12PIXReportCounter",
            ],
        ),
        _ if dll.starts_with("d3dcompiler_") => (dxgi::NOT_IMPLEMENTED, &["D3D"], &[]),
        "mf.dll" | "mfplat.dll" | "mfreadwrite.dll" | "mfcore.dll" | "mfplay.dll" | "evr.dll" => (
            dxgi::NOT_IMPLEMENTED,
            &["MF"],
            &[
                "MFCompareFullToPartialMediaType",
                "MFGetSystemTime",
                "MFGetUncompressedVideoFormat",
                "MFHeapAlloc",
                "MFIsFormatYUV",
                "MFMapDX9FormatToDXGIFormat",
                "MFMapDXGIFormatToDX9Format",
            ],
        ),
        "d2d1.dll" => (dxgi::NOT_IMPLEMENTED, &["D2D1Create"], &[]),
        "dwrite.dll" => (dxgi::NOT_IMPLEMENTED, &["DWriteCreate"], &[]),
        "shell32.dll" => (
            dxgi::NOT_IMPLEMENTED,
            &[
                "SHCreate",
                "SHBindTo",
                "SHAssocEnumHandlers",
                "SHEmptyRecycleBin",
                "SHFileOperation",
                "SHGetDesktopFolder",
                "SHGetFolder",
                "SHGetIDListFromObject",
                "SHGetImageList",
                "SHGetItemFrom",
                "SHGetKnownFolder",
                "SHGetLocalizedName",
                "SHGetMalloc",
                "SHGetNameFromIDList",
                "SHGetPropertyStore",
                "SHGetSpecialFolderLocation",
                "SHGetStockIconInfo",
                "SHOpenFolderAndSelectItems",
                "SHParseDisplayName",
                "SHQuery",
                "SHSetKnownFolderPath",
                "GetCurrentProcessExplicitAppUserModelID",
                "SetCurrentProcessExplicitAppUserModelID",
            ],
            &[
                "SHCreateProcessAsUserW",
                "SHCreatePropSheetExtArray",
                "SHCreatePropSheetExtArrayEx",
            ],
        ),
        "gdi32.dll" => (0xc0000002, &["D3DKMT"], &[]),
        "bcrypt.dll" => (0xc0000002, &["BCrypt"], &[]),
        "gdiplus.dll" => (
            6,
            &["Gdip", "GdiplusStartup", "GdiplusNotificationHook"],
            &["GdipAlloc", "GdipCreateHalftonePalette"],
        ),
        "advapi32.dll" => (
            NO_CALL,
            &[
                "Reg",
                "EventActivityIdControl",
                "GetEffectiveRightsFromAcl",
                "GetExplicitEntriesFromAcl",
                "GetNamedSecurityInfo",
                "GetSecurityInfo",
                "SetEntriesInAcl",
                "SetNamedSecurityInfo",
                "SetSecurityInfo",
            ],
            &[],
        ),
        "rpcrt4.dll" => (
            NO_CALL,
            &["Uuid", "RpcString", "RpcBinding"],
            &["UuidCompare", "UuidEqual", "UuidHash", "UuidIsNil"],
        ),
        "iphlpapi.dll" => (
            NO_CALL,
            &["Get", "ConvertInterface", "Notify"],
            &["GetRTTAndHopCount"],
        ),
        "netapi32.dll" => (NO_CALL, &["Net"], &[]),
        "mpr.dll" => (NO_CALL, &["WNet"], &[]),
        "dnsapi.dll" => (NO_CALL, &["DnsQuery"], &[]),
        "wininet.dll" => (NO_CALL, &["InternetErrorDlg"], &[]),
        "cfgmgr32.dll" | "setupapi.dll" => (
            32,
            &["CM_"],
            &[
                "CM_MapCrToWin32Err",
                "CM_Is_Version_Available",
                "CM_Is_Version_Available_Ex",
            ],
        ),
        "winmm.dll" => (
            8,
            &["midi", "mixer", "timeKillEvent", "waveIn", "waveOut"],
            &[
                "midiInGetNumDevs",
                "midiOutGetNumDevs",
                "mixerGetNumDevs",
                "waveInGetNumDevs",
                "waveOutGetNumDevs",
            ],
        ),
        // Also the socket that is none.
        "ws2_32.dll" => (
            u64::MAX,
            &["WSA"],
            &[
                "WSAAsyncGetHostByAddr",
                "WSAAsyncGetHostByName",
                "WSAAsyncGetProtoByName",
                "WSAAsyncGetProtoByNumber",
                "WSAAsyncGetServByName",
                "WSAAsyncGetServByPort",
                "WSACloseEvent",
                "WSAConnectByList",
                "WSAConnectByNameA",
                "WSAConnectByNameW",
                "WSACreateEvent",
                "WSAGetOverlappedResult",
                "WSAIsBlocking",
                "WSAResetEvent",
                "WSASetBlockingHook",
                "WSASetEvent",
            ],
        ),
        _ => return 0,
    };
    // `NtdllDefWindowProc_W` and `WerpGetFlags` are of nobody.
    let begins = |family: &&str| {
        op.strip_prefix(*family).is_some_and(|rest| {
            rest.is_empty() || rest.starts_with(|c: char| c.is_ascii_uppercase() || c == '_')
        })
    };
    if others.contains(&op) || !families.iter().any(begins) {
        return 0;
    }
    code
}

impl System {
    pub(super) fn public_proc(
        &mut self,
        image: &mut Image,
        module: u64,
        symbol: String,
    ) -> Result<u64> {
        let Some((dll, _)) = self.modules.iter().find(|(_, h)| **h == module) else {
            return Ok(0);
        };
        if public(dll, &symbol) {
            if dll == "msvcrt.dll"
                && let Some(offset) = time::variable(&symbol)
            {
                return self.zone_variable(image, offset);
            }
            self.resolve(image, module, symbol)
        } else if let Some(name) = self.imitated_ordinal(module, &symbol) {
            self.resolve(image, module, name)
        } else {
            Ok(0)
        }
    }
}

/// Whether the library itself says that it has no such function.
pub(super) fn withheld(dll: &str, symbol: &str) -> bool {
    if xinput::is_dll(dll) {
        return xinput::Operation::lookup(dll, symbol).is_none();
    }
    !match dll {
        "ntdll.dll" => ntdll::exports(symbol),
        "quartz.dll" => dshow::exports(symbol),
        "d3d9.dll" => symbol == "Direct3DCreate9Ex" || d3d9::exports(symbol),
        "opengl32.dll" => wgl::exports(symbol),
        "xaudio2_8.dll" | "xaudio2_9.dll" => xaudio::exports(dll, symbol),
        "vulkan-1.dll" => vkguest::exports(symbol),
        "ddraw.dll" => ddraw::exports(symbol),
        "dsound.dll" => dsound::exports(symbol),
        "mfplat.dll" | "mf.dll" | "mfreadwrite.dll" => mf::exports(dll, symbol),
        "winhttp.dll" => winhttp::exports(symbol),
        "dwmapi.dll" => matches!(symbol, "DwmGetWindowAttribute" | "DwmSetWindowAttribute"),
        "bcrypt.dll"
        | "bcryptprimitives.dll"
        | "ncrypt.dll"
        | "cryptbase.dll"
        | "cryptnet.dll"
        | "msasn1.dll" => builtin(dll, symbol),
        _ => true,
    }
}

/// Whether a program finds the function in the library.
pub(super) fn public(dll: &str, symbol: &str) -> bool {
    if withheld(dll, symbol) {
        return false;
    }
    let name = format!("{dll}!{symbol}");
    let Some((dll, op)) = byte_import(&name) else {
        return false;
    };
    if matches!(op, "GetWriteWatch" | "ResetWriteWatch") {
        return false;
    }
    // steamclient64 is installed only after attaching to the real client.
    // Its synthetic vtable entries are private, unlike the two DLL exports.
    if !(builtin(api_set_host(dll), op)
        || dll == "steam_api64.dll" && dll::steam_export(op)
        || dll == "steamclient64.dll"
            && matches!(op, "CreateInterface" | "Steam_ReleaseThreadLocalMemory"))
    {
        return false;
    }
    // Nobody knows what such a function takes off the stack of a 32-bit
    // program. The functions of Steam leave that to who calls them.
    !crate::wow::enabled()
        || dll.starts_with("steam")
        || crate::wow::describes(api_set_host(dll), op)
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

/// In a survey run, a failure of earlier queued work does not belong to the call that flushes it.
/// One that ends the program keeps a mark, so that it does not pass for a refused creation.
#[cold]
pub(super) fn queued(cause: String) -> Result<()> {
    if surveying() && !cause.starts_with("unsupported ") {
        return Err(format!("{QUEUED}{cause}"));
    }
    skip("queued draw", cause)
}

const QUEUED: &str = "queued draw: ";

/// What a function gives back. Only a status can tell the program that the call failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Returns {
    Status,
    Nothing,
    /// A number, an address or a structure.
    Value,
}

/// The place of a method in the table of its interface, its name and what it returns.
pub(super) type Row = (u64, &'static str, Returns);

/// The argument of a creation call, counted from the object, that receives the result.
fn created(name: &str) -> Option<u64> {
    let (dll, method) = name.split_once('!')?;
    Some(match (dll, method) {
        (
            "d3d11.dll",
            "CreateBuffer"
            | "CreateTexture1D"
            | "CreateTexture2D"
            | "CreateTexture3D"
            | "CreateShaderResourceView"
            | "CreateUnorderedAccessView"
            | "CreateRenderTargetView"
            | "CreateDepthStencilView"
            | "OpenSharedResource",
        ) => 3,
        (
            "d3d11.dll",
            "CreateVertexShader"
            | "CreateHullShader"
            | "CreateDomainShader"
            | "CreateGeometryShader"
            | "CreatePixelShader"
            | "CreateComputeShader",
        ) => 4,
        (
            "d3d11.dll",
            "CreateBlendState"
            | "CreateDepthStencilState"
            | "CreateRasterizerState"
            | "CreateSamplerState"
            | "CreateQuery"
            | "CreatePredicate"
            | "CreateCounter"
            | "CreateDeferredContext",
        ) => 2,
        ("d3d11.dll", "CreateClassLinkage") => 1,
        ("d3d11.dll", "CreateInputLayout") => 5,
        ("d3d11.dll", "CreateGeometryShaderWithStreamOutput") => 9,
        ("d3d11.dll", "D3D11CreateDevice") => 7,
        ("dxgi.dll", "CreateDXGIFactory" | "CreateDXGIFactory1") => 1,
        ("dxgi.dll", "CreateDXGIFactory2" | "CreateSoftwareAdapter") => 2,
        ("dxgi.dll", "CreateSwapChain") => 3,
        ("dxgi.dll", "CreateSwapChainForComposition") => 4,
        ("dxgi.dll", "CreateSwapChainForCoreWindow") => 5,
        ("dxgi.dll", "CreateSwapChainForHwnd") => 6,
        ("d3d12.dll", "D3D12SerializeVersionedRootSignature") => 1,
        ("d3d12.dll", "D3D12SerializeRootSignature") => 2,
        (
            "d3d12.dll",
            "D3D12CreateDevice"
            | "#101"
            | "D3D12CreateRootSignatureDeserializer"
            | "D3D12CreateVersionedRootSignatureDeserializer"
            | "CreateCommandQueue"
            | "CreateCommandAllocator"
            | "CreateGraphicsPipelineState"
            | "CreateComputePipelineState"
            | "CreatePipelineState"
            | "CreateDescriptorHeap"
            | "CreateHeap"
            | "CreateQueryHeap"
            | "CreateStateObject",
        ) => 3,
        (
            "d3d12.dll",
            "CreateCommandQueue1"
            | "CreateFence"
            | "LoadGraphicsPipeline"
            | "LoadComputePipeline"
            | "LoadPipeline"
            | "CreateCommandSignature"
            | "CreatePipelineLibrary"
            | "CreateHeap1",
        ) => 4,
        (
            "d3d12.dll",
            "CreateRootSignature"
            | "CreateCommandList1"
            | "CreateReservedResource"
            | "CreateSharedHandle",
        ) => 5,
        ("d3d12.dll", "CreateCommandList" | "CreateReservedResource1") => 6,
        (
            "d3d12.dll",
            "CreateCommittedResource" | "CreatePlacedResource" | "CreatePlacedResource1",
        ) => 7,
        (
            "d3d12.dll",
            "CreateCommittedResource1" | "CreateCommittedResource2" | "CreateReservedResource2",
        ) => 8,
        ("d3d12.dll", "CreatePlacedResource2") => 9,
        ("d3d12.dll", "CreateCommittedResource3") => 10,
        _ => return None,
    })
}

/// The error of Windows that fits the cause of a failure.
fn failure(cause: &str) -> u64 {
    // The device never does what it did not take, whatever the reason.
    if cause.contains("Vulkan submit") {
        return dxgi::DEVICE_REMOVED;
    }
    match cause.rsplit_once(" returned ") {
        Some((_, "-1" | "-2" | "-10")) => dxgi::OUT_OF_MEMORY,
        Some((_, "-4")) => dxgi::DEVICE_REMOVED,
        _ if cause.starts_with("unsupported ") => dxgi::NOT_IMPLEMENTED,
        _ => dxgi::INVALID_ARG,
    }
}

/// Whether the device is lost with this failure, and not only what the program asked for.
#[cold]
pub(super) fn ends_device(cause: &str) -> bool {
    failure(cause) == dxgi::DEVICE_REMOVED
}

/// End a failed creation the way a driver does, with a null result and an error code. A program that sees
/// success goes on with an object that does not exist. `None` if the call creates nothing, or if the failure
/// is not about what the program asked for.
pub(super) fn refuse(
    name: &str,
    cause: &str,
    cpu: &Cpu,
    image: &mut Image,
    stack: u64,
) -> Option<u64> {
    let output = created(name)?;
    let code = failure(cause);
    // Direct3D 11 ends the program for these two.
    let ends = code == dxgi::DEVICE_REMOVED || cause.starts_with(QUEUED);
    if ends && name.starts_with("d3d11.dll!") {
        return None;
    }
    let out = match output {
        0..4 => cpu.gpr[[1, 2, 8, 9][output as usize]],
        _ => image.read64(stack + 8 + output * 8).ok()?,
    };
    if out != 0 {
        image.put64(out, 0).ok()?;
    }
    Some(code)
}

/// `BLACK_NOTES=all` reports a tolerated condition each time.
static ALL_NOTES: std::sync::LazyLock<bool> =
    std::sync::LazyLock::new(|| repeats(std::env::var_os("BLACK_NOTES").as_deref()));

/// Report a tolerated condition the first time it appears.
pub(super) fn note(line: &str) {
    static SEEN: std::sync::Mutex<BTreeSet<String>> = std::sync::Mutex::new(BTreeSet::new());
    let told = SEEN
        .lock()
        .map(|mut seen| is_told(&mut seen, line, *ALL_NOTES));
    if told.unwrap_or(*ALL_NOTES) {
        eprintln!("compat {line}");
    }
}

/// One busy check must not hide the first diagnostic from another.
pub(super) fn note_at(place: &'static std::panic::Location<'static>, line: &str) {
    type Seen = BTreeMap<&'static std::panic::Location<'static>, BTreeSet<String>>;
    static SEEN: std::sync::Mutex<Seen> = std::sync::Mutex::new(BTreeMap::new());
    let told =
        (SEEN.lock()).map(|mut seen| is_told(seen.entry(place).or_default(), line, *ALL_NOTES));
    if told.unwrap_or(*ALL_NOTES) {
        eprintln!("compat {line}");
    }
}

fn repeats(switch: Option<&std::ffi::OsStr>) -> bool {
    switch.is_some_and(|value| value == "all")
}

/// Whether to say this: each time with `all`, else once, and after 512 different lines nothing new.
fn is_told(seen: &mut BTreeSet<String>, line: &str, all: bool) -> bool {
    all || seen.len() < 512 && seen.insert(line.to_owned())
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
    fn report(&mut self, name: &str, tid: u32, ret: u64, answer: u64, source: &str) {
        if self.failures.len() >= 512 || self.failures.contains(name) {
            return;
        }
        let name: String = name
            .chars()
            .take(256)
            .flat_map(char::escape_debug)
            .collect();
        let told = match answer {
            0 => String::new(),
            status => format!(" answer={status:#x}"),
        };
        if self.failures.insert(name.clone()) {
            eprintln!(
                "compat missing import {name} tid={tid} ip={ret:#x} error=127{told} source={source}"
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
    /// go on, so that one run finds several of them.
    pub(crate) fn survey(
        &mut self,
        name: &str,
        cause: String,
        cpu: &mut Cpu,
        image: &mut Image,
        stack: u64,
    ) -> Result<()> {
        if !surveying() {
            return Err(cause);
        }
        cpu.gpr[0] = self.excuse(name, cause, cpu, image, stack)?;
        cpu.gpr[4] = stack + 8;
        Ok(())
    }

    /// The same for a graphics call that failed outside the dispatcher. None if it was only waiting for others
    /// when the device went, and has no way to tell: it runs again, without the device.
    #[cold]
    pub(crate) fn survey_job(
        &mut self,
        name: &str,
        cause: String,
        waiting: bool,
        cpu: &Cpu,
        image: &mut Image,
    ) -> Result<Option<u64>> {
        if !surveying() || !name.starts_with("d3d12.dll!") && !name.starts_with("dxgi.dll!") {
            return Err(cause);
        }
        let again = waiting && ends_device(&cause);
        let value = self.excuse(name, cause, cpu, image, cpu.gpr[4])?;
        Ok((value != 0 || !again).then_some(value))
    }

    /// What a program gets from a call that failed. A creation, or a graphics call that returns a status,
    /// reports its error, and any other call zero.
    pub(super) fn excuse(
        &mut self,
        name: &str,
        cause: String,
        cpu: &Cpu,
        image: &mut Image,
        stack: u64,
    ) -> Result<u64> {
        if ends_device(&cause) {
            self.lose_device(name);
        }
        if let Some(code) = refuse(name, &cause, cpu, image, stack) {
            note(&format!("survey refused {name} code={code:#x}: {cause}"));
            return Ok(code);
        }
        let returns = match name.split('!').next() {
            // A function of these two that belongs to no interface returns a status.
            Some("d3d12.dll" | "dxgi.dll") => {
                self.returns.get(name).copied().unwrap_or(Returns::Status)
            }
            // A Steam call that fails its checks leaves the rest of the program usable.
            Some("steam_api64.dll" | "steamclient64.dll") => Returns::Nothing,
            _ if cause.starts_with("unsupported ") => Returns::Nothing,
            _ => return Err(format!("{cause} in {name}")),
        };
        let (answer, told) = match returns {
            Returns::Status => {
                let code = failure(&cause);
                (code, format!(" code={code:#x}"))
            }
            Returns::Nothing => (0, String::new()),
            Returns::Value => (0, " value=0".into()),
        };
        note(&format!("survey skipped {name}{told}: {cause}"));
        Ok(answer)
    }

    /// Write the methods of a graphics interface in its table. What each one returns stays known here,
    /// because the address of the method is all that a program has to call it.
    pub(super) fn fill_methods<'r>(
        &mut self,
        image: &mut Image,
        dll: &str,
        table: u64,
        methods: impl Iterator<Item = &'r Row>,
    ) -> Result<()> {
        let module = self
            .module(dll)
            .ok_or_else(|| format!("{dll} module missing"))?;
        for &(slot, method, returns) in methods {
            let address = self.resolve(image, module, method.to_owned())?;
            image.put64(table + slot * 8, address)?;
            let name = format!("{dll}!{method}");
            if self
                .returns
                .insert(name, returns)
                .is_some_and(|r| r != returns)
            {
                return Err(format!("{dll}!{method} returns two things"));
            }
        }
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
            .report(&import, image.tid, ret, 0, "GetProcAddress");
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
        let answer = byte_import(name).map_or(0, |(dll, op)| absent(api_set_host(dll), op));
        self.missing.report(name, image.tid, ret, answer, "IAT");
        if self.missing.strict {
            return Err(format!("import {name} from {ret:#x}"));
        }
        // Nobody looks at whether the runtime of a compiler did its part.
        if crate::wow::enabled()
            && let Some((dll, op)) = byte_import(name)
            && dll::of_compiler(dll).is_some()
            && !builtin(dll, op)
        {
            return Err(format!("import {name}, which nobody has"));
        }
        set_error(image, 127)?;
        // The caller may read a floating point result instead.
        cpu.gpr[0] = answer;
        cpu.ymm[0][0] = 0;
        cpu.gpr[4] += 8;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_creation_clears_its_output_and_names_the_cause() -> Result<()> {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let (stack, out) = (image.stack - 2048, image.stack - 1024);
        let mut cpu = Cpu::default();
        cpu.gpr[9] = out;
        image.put64(stack + 40, out)?;
        let full = "Vulkan sampler returned -10";
        for (name, cause, code) in [
            ("d3d11.dll!CreateBuffer", full, dxgi::OUT_OF_MEMORY),
            (
                "d3d12.dll!LoadGraphicsPipeline",
                "stream",
                dxgi::INVALID_ARG,
            ),
            ("d3d12.dll!LoadComputePipeline", "stream", dxgi::INVALID_ARG),
            (
                "d3d12.dll!LoadPipeline",
                "unsupported node",
                dxgi::NOT_IMPLEMENTED,
            ),
        ] {
            image.put64(out, 0x1234)?;
            assert_eq!(
                refuse(name, cause, &cpu, &mut image, stack),
                Some(code),
                "{name}"
            );
            assert_eq!(image.read64(out)?, 0, "{name}");
        }
        // The program ends with its device or with an earlier draw, or nothing was to be created.
        let lost = "Vulkan resume returned -4";
        for (name, cause) in [
            ("d3d11.dll!CreateBuffer", lost),
            ("d3d11.dll!CreateBuffer", "queued draw: vertices"),
            ("d3d12.dll!CreateShaderResourceView", "stream"),
        ] {
            image.put64(out, 0x1234)?;
            assert_eq!(refuse(name, cause, &cpu, &mut image, stack), None, "{name}");
            assert_eq!(image.read64(out)?, 0x1234, "{name}");
        }
        // The other two can be told.
        for (name, cause, code) in [
            ("d3d12.dll!CreateDescriptorHeap", lost, dxgi::DEVICE_REMOVED),
            (
                "dxgi.dll!CreateSwapChain",
                "queued draw: vertices",
                dxgi::INVALID_ARG,
            ),
        ] {
            image.put64(out, 0x1234)?;
            let answer = refuse(name, cause, &cpu, &mut image, stack);
            assert_eq!((answer, image.read64(out)?), (Some(code), 0), "{name}");
        }
        Ok(())
    }

    #[test]
    fn only_a_graphics_call_with_a_status_tells_its_failure() -> Result<()> {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let (cpu, stack) = (Cpu::default(), image.stack - 2048);
        let mut answer =
            |name: &str, cause: &str| sys.excuse(name, cause.into(), &cpu, &mut image, stack);
        for (name, cause, value) in [
            // No interface has the first two.
            (
                "d3d12.dll!D3D12GetDebugInterface",
                "layers",
                dxgi::INVALID_ARG,
            ),
            (
                "dxgi.dll!DXGIGetDebugInterface1",
                "unsupported flags",
                dxgi::NOT_IMPLEMENTED,
            ),
            ("steam_api64.dll!SteamAPI_Init", "user", 0),
            ("d3d11.dll!Map", "unsupported map", 0),
            ("user32.dll!MessageBoxW", "unsupported icon", 0),
        ] {
            assert_eq!(answer(name, cause), Ok(value), "{name}");
        }
        for name in ["d3d11.dll!Map", "user32.dll!MessageBoxW"] {
            assert_eq!(answer(name, "stream"), Err(format!("stream in {name}")));
        }
        Ok(())
    }

    #[test]
    fn a_method_returns_the_same_in_every_interface() -> Result<()> {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let table = image.stack - 1024;
        let mut fill = |rows: &[Row]| sys.fill_methods(&mut image, "dxgi.dll", table, rows.iter());
        fill(&[
            (0, "GetDesc", Returns::Status),
            (1, "Release", Returns::Value),
        ])?;
        fill(&[(2, "GetDesc", Returns::Status)])?;
        assert!(fill(&[(2, "GetDesc", Returns::Value)]).is_err());
        Ok(())
    }

    #[test]
    fn a_note_comes_once_or_each_time_with_the_switch() {
        let mut seen = BTreeSet::new();
        for i in 0..512 {
            assert!(is_told(&mut seen, &format!("cause {i}"), false), "{i}");
        }
        assert!(!is_told(&mut seen, "cause 0", false));
        assert!(!is_told(&mut seen, "cause 512", false));
        assert_eq!(seen.len(), 512);
        // Before the list is full a repeated line does not take a place.
        let mut seen = BTreeSet::new();
        assert!(is_told(&mut seen, "cause", false));
        assert!(!is_told(&mut seen, "cause", false));
        assert!(is_told(&mut seen, "another", false));
        // The switch repeats what came before, and what no longer finds a place.
        for i in 0..600 {
            let line = format!("cause {i}");
            assert!(is_told(&mut seen, &line, true) && is_told(&mut seen, &line, true));
        }
        for (value, all) in [
            (None, false),
            (Some(""), false),
            (Some("1"), false),
            (Some("all"), true),
        ] {
            assert_eq!(repeats(value.map(std::ffi::OsStr::new)), all, "{value:?}");
        }
    }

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
        let mut image = crate::tests::vm(&[0xc3]).image;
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
                assert_eq!(
                    sys.public_proc(&mut image, module, op.into()),
                    Ok(0),
                    "{name}"
                );
            }
        }
        assert!(sys.functions.is_empty());
    }

    /// Texts of the sources that can be the name of a function or of a library.
    fn words(folder: &std::path::Path, found: &mut BTreeSet<String>) {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                words(&path, found);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let text = std::fs::read_to_string(&path).unwrap();
                for (at, _) in text.match_indices('"') {
                    let rest = &text[at + 1..];
                    let end =
                        rest.find(|c: char| !(c.is_ascii_alphanumeric() || "_?@#$.-".contains(c)));
                    if let Some(end) = end.filter(|&n| n > 0 && rest[n..].starts_with('"')) {
                        found.insert(rest[..end].to_owned());
                    }
                }
            }
        }
    }

    /// Why a 32-bit program does not get a function that Black has.
    fn only_64_bits(dll: &str, op: &str) -> bool {
        // The names of C++ say how many bits a pointer has.
        if op.starts_with('?') && op.contains("PEAX") {
            return true;
        }
        match dll {
            // Libraries whose files only exist for 64-bit programs.
            "amd_ags_x64.dll"
            | "amd_fidelityfx_dx12.dll"
            | "crs-client.dll"
            | "eossdk-win64-shipping.dll"
            | "gfsdk_aftermath_lib.x64.dll"
            | "gfsdk_ssao_d3d12.win64.dll"
            | "granny2_x64.dll"
            | "libxess.dll"
            | "sl.interposer.dll" => true,
            // Without a table of types. The program finds no such interface.
            "d3d12.dll" | "vulkan-1.dll" => true,
            "d3d11.dll" => op == "D3D11On12CreateDevice",
            // Exceptions of 32 bits do not use tables of functions.
            "kernel32.dll" | "kernelbase.dll" | "ntdll.dll" => {
                op.ends_with("FunctionTable")
                    || matches!(
                        op,
                        "BlackFrame12"
                            | "InterlockedCompareExchange128"
                            | "RtlInstallFunctionTableCallback"
                            | "RtlLookupFunctionEntry"
                            | "RtlUnwindEx"
                            | "RtlVirtualUnwind"
                            | "__C_specific_handler"
                    )
            }
            // Macros for the same names without Ptr.
            "user32.dll" => op.contains("LongPtr"),
            // Their buffer and their frames are others in 32 bits.
            "api-ms-win-crt-private-l1-1-0.dll" => matches!(
                op,
                "__intrinsic_setjmpex" | "longjmp" | "__C_specific_handler"
            ),
            "msvcrt.dll" | "ucrtbase.dll" | "vcruntime140.dll" => {
                op.contains("setjmp") || matches!(op, "longjmp" | "__C_specific_handler")
                    // The 32-bit CRT supplies its own data exports.
                    || dll=="msvcrt.dll" && time::variable(op).is_some()
            }
            // Comes with the program.
            "baselib.dll" => true,
            // Has a table of its own.
            "steam_api64.dll" | "steamclient64.dll" => true,
            _ => false,
        }
    }

    #[test]
    fn a_32_bit_program_can_call_everything_that_it_finds() {
        let mut offered = BTreeSet::new();
        for (dll, names) in NAMES {
            offered.extend(names.iter().map(|name| (dll.to_string(), name.to_string())));
        }
        assert!(offered.len() > 4000, "{} patterns", offered.len());
        offered.retain(|(dll, name)| builtin(dll, name));

        let mut names = BTreeSet::new();
        words(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/win"),
            &mut names,
        );
        let dlls: Vec<_> = names
            .iter()
            .filter(|n| n.ends_with(".dll"))
            .cloned()
            .collect();
        names.extend((1..=512).map(|n| format!("#{n}")));
        for dll in &dlls {
            offered.extend(
                names
                    .iter()
                    .filter(|n| listed(dll, n) && builtin(dll, n))
                    .map(|n| (dll.clone(), n.clone())),
            );
        }
        for (dll, name) in [
            ("xinput1_3.dll", "#2"),
            ("dsound.dll", "#11"),
            ("dinput8.dll", "#1"),
            ("xaudio2_9.dll", "#1"),
            ("opengl32.dll", "glVertex3f"),
            ("vulkan-1.dll", "vkCreateDevice"),
            ("kernel32.dll", "HeapAlloc"),
        ] {
            assert!(offered.contains(&(dll.into(), name.into())), "{dll}!{name}");
        }
        offered.extend(wgl::EXTENSIONS.map(|n| ("opengl32.dll".into(), n.into())));
        let security = network::SECURITY.iter().filter(|n| !n.is_empty());
        offered.extend(
            security.map(|n| ("secur32.dll".into(), n.trim_start_matches("SSPI::").into())),
        );

        let missing: Vec<_> = offered
            .iter()
            .filter(|(dll, name)| {
                !crate::wow::describes(api_set_host(dll), name) && !only_64_bits(dll, name)
            })
            .map(|(dll, name)| format!("{dll}!{name}"))
            .collect();
        assert!(missing.is_empty(), "no 32-bit signature: {missing:#?}");
    }

    #[test]
    fn steam_client_factory_requires_its_handle_and_hides_private_slots() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        let module = sys.module_base - 65536;
        assert_eq!(
            sys.public_proc(&mut image, module, "CreateInterface".into()),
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
    fn a_missing_function_that_returns_a_status_fails() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&image);
        sys.missing = Missing::default();
        let stack = image.stack;
        let mut answer = |name: &str| {
            let mut cpu = Cpu::default();
            cpu.gpr[4] = stack;
            sys.unbound(name, &mut cpu, &mut image, false).unwrap();
            assert_eq!(cpu.gpr[4], stack + 8, "{name}");
            cpu.gpr[0]
        };
        for (status, names) in [
            (
                0xc0000002,
                &[
                    "ntdll.dll!NtAbsent",
                    "ntdll.dll!ZwAbsent",
                    "ntdll.dll!LdrAbsent",
                ][..],
            ),
            (
                0x80004001,
                &[
                    "ole32.dll!CoAbsent",
                    "combase.dll!CoAbsent",
                    "api-ms-win-core-com-l1-1-0.dll!CoAbsent",
                    "wer.dll!WerAbsent",
                    "kernel32.dll!WerAbsent",
                    "api-ms-win-core-windowserrorreporting-l1-1-0.dll!WerAbsent",
                    "dwmapi.dll!DwmAbsent",
                    "d3dcompiler_43.dll!D3DAbsent",
                    "dxcore.dll!DXCoreAbsent",
                    "dxgi.dll!DXGIAbsent",
                    "dxgi.dll!CreateDXGIAbsent",
                    "d3d11.dll!D3D11Absent",
                    "d3d11.dll!CreateDirect3D11Absent",
                    "d3d12.dll!D3D12Absent",
                    "mfplat.dll!MFAbsent",
                ],
            ),
            // A number, an address, a truth, or something that nobody says.
            (
                0,
                &[
                    "kernel32.dll!Absent",
                    "kernel32.dll!CoAbsent",
                    "user32.dll!NtAbsent",
                    "ntdll.dll!RtlAbsent",
                    "ntdll.dll!#8",
                    "ntdll.dll!NtdllDefWindowProc_W",
                    "ntdll.dll!NtGetTickCount",
                    "ntdll.dll!LdrGetFailureData",
                    "ole32.dll!CoTaskMemAlloc",
                    "ole32.dll!CoBuildVersion",
                    "wer.dll!WerpGetFlags",
                    "dwmapi.dll!DwmDefWindowProc",
                    "mfplat.dll!MFHeapAlloc",
                    "mfplat.dll!MFllMulDiv",
                ],
            ),
        ] {
            for name in names {
                assert_eq!(answer(name), status, "{name}");
            }
        }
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
