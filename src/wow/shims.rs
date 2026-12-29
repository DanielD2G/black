//! Calls that a table of types cannot describe: exceptions, lists and
//! atomics with 32-bit contents, and arguments behind a format string.
use super::bridge::{Arguments, Bridge, Frame, Function, HANDLER_DONE, Output, Scratch};
use super::context;
use super::types::{self, Signature, Structure, Types};
use crate::pe::Result;
use crate::vm::Vm;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::SeqCst};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Shim {
    Raise,
    Unwind,
    Capture,
    /// Returns its argument.
    Same,
    /// The value at this index of a window, or of its class, is a function.
    Procedure(i32),
    /// Whether a 64-bit system runs a 32-bit program, as here.
    Wow64,
    List(List),
    Atomic(Atomic),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum List {
    Init,
    Push,
    Pop,
    Flush,
    Depth,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Atomic {
    Increment,
    Decrement,
    Exchange,
    Add,
    Compare,
    Compare64,
}

pub(super) fn find(symbol: &str) -> Option<Shim> {
    Some(match symbol {
        "RaiseException" => Shim::Raise,
        "RtlUnwind" => Shim::Unwind,
        "RtlCaptureContext" => Shim::Capture,
        "EncodePointer"
        | "DecodePointer"
        | "RtlEncodePointer"
        | "RtlDecodePointer"
        | "EncodeSystemPointer"
        | "DecodeSystemPointer" => Shim::Same,
        "GetWindowLongA" | "GetWindowLongW" | "SetWindowLongA" | "SetWindowLongW" => {
            Shim::Procedure(-4)
        }
        "GetClassLongA" | "GetClassLongW" | "SetClassLongA" | "SetClassLongW" => {
            Shim::Procedure(-24)
        }
        "IsWow64Process" => Shim::Wow64,
        "InitializeSListHead" | "RtlInitializeSListHead" => Shim::List(List::Init),
        "InterlockedPushEntrySList" | "RtlInterlockedPushEntrySList" => Shim::List(List::Push),
        "InterlockedPopEntrySList" | "RtlInterlockedPopEntrySList" => Shim::List(List::Pop),
        "InterlockedFlushSList" | "RtlInterlockedFlushSList" => Shim::List(List::Flush),
        "QueryDepthSList" | "RtlQueryDepthSList" => Shim::List(List::Depth),
        "InterlockedIncrement" => Shim::Atomic(Atomic::Increment),
        "InterlockedDecrement" => Shim::Atomic(Atomic::Decrement),
        "InterlockedExchange" => Shim::Atomic(Atomic::Exchange),
        "InterlockedExchangeAdd" => Shim::Atomic(Atomic::Add),
        "InterlockedCompareExchange" => Shim::Atomic(Atomic::Compare),
        "InterlockedCompareExchange64" => Shim::Atomic(Atomic::Compare64),
        _ => return None,
    })
}

/// Whether a 32-bit program can call this function of Windows: something here
/// says what its arguments are.
pub(crate) fn describes(library: &str, symbol: &str) -> bool {
    let symbol = twin(ordinal(library, symbol).unwrap_or(symbol));
    find(symbol).is_some() || line(symbol).is_some() || types::function(symbol).is_some()
}

/// The name of a function that the program imports by number.
pub(crate) fn ordinal(library: &str, number: &str) -> Option<&'static str> {
    Some(match (library, number) {
        ("ws2_32.dll" | "wsock32.dll", "#1") => "accept",
        ("ws2_32.dll" | "wsock32.dll", "#2") => "bind",
        ("ws2_32.dll" | "wsock32.dll", "#3") => "closesocket",
        ("ws2_32.dll" | "wsock32.dll", "#4") => "connect",
        ("ws2_32.dll" | "wsock32.dll", "#5") => "getpeername",
        ("ws2_32.dll" | "wsock32.dll", "#6") => "getsockname",
        ("ws2_32.dll" | "wsock32.dll", "#7") => "getsockopt",
        ("ws2_32.dll" | "wsock32.dll", "#8") => "htonl",
        ("ws2_32.dll" | "wsock32.dll", "#9") => "htons",
        ("ws2_32.dll", "#10") | ("wsock32.dll", "#12") => "ioctlsocket",
        ("ws2_32.dll", "#11") | ("wsock32.dll", "#10") => "inet_addr",
        ("ws2_32.dll", "#12") | ("wsock32.dll", "#11") => "inet_ntoa",
        ("ws2_32.dll" | "wsock32.dll", "#13") => "listen",
        ("ws2_32.dll" | "wsock32.dll", "#14") => "ntohl",
        ("ws2_32.dll" | "wsock32.dll", "#15") => "ntohs",
        ("ws2_32.dll" | "wsock32.dll", "#16") => "recv",
        ("ws2_32.dll" | "wsock32.dll", "#17") => "recvfrom",
        ("ws2_32.dll" | "wsock32.dll", "#18") => "select",
        ("ws2_32.dll" | "wsock32.dll", "#19") => "send",
        ("ws2_32.dll" | "wsock32.dll", "#20") => "sendto",
        ("ws2_32.dll" | "wsock32.dll", "#21") => "setsockopt",
        ("ws2_32.dll" | "wsock32.dll", "#22") => "shutdown",
        ("ws2_32.dll" | "wsock32.dll", "#23") => "socket",
        ("ws2_32.dll" | "wsock32.dll", "#51") => "gethostbyaddr",
        ("ws2_32.dll" | "wsock32.dll", "#52") => "gethostbyname",
        ("ws2_32.dll" | "wsock32.dll", "#53") => "getprotobyname",
        ("ws2_32.dll" | "wsock32.dll", "#54") => "getprotobynumber",
        ("ws2_32.dll" | "wsock32.dll", "#55") => "getservbyname",
        ("ws2_32.dll" | "wsock32.dll", "#56") => "getservbyport",
        ("ws2_32.dll" | "wsock32.dll", "#57") => "gethostname",
        ("ws2_32.dll" | "wsock32.dll", "#101") => "WSAAsyncSelect",
        ("ws2_32.dll" | "wsock32.dll", "#102") => "WSAAsyncGetHostByAddr",
        ("ws2_32.dll" | "wsock32.dll", "#103") => "WSAAsyncGetHostByName",
        ("ws2_32.dll" | "wsock32.dll", "#108") => "WSACancelAsyncRequest",
        ("ws2_32.dll" | "wsock32.dll", "#109") => "WSASetBlockingHook",
        ("ws2_32.dll" | "wsock32.dll", "#110") => "WSAUnhookBlockingHook",
        ("ws2_32.dll" | "wsock32.dll", "#111") => "WSAGetLastError",
        ("ws2_32.dll" | "wsock32.dll", "#112") => "WSASetLastError",
        ("ws2_32.dll" | "wsock32.dll", "#113") => "WSACancelBlockingCall",
        ("ws2_32.dll" | "wsock32.dll", "#114") => "WSAIsBlocking",
        ("ws2_32.dll" | "wsock32.dll", "#115") => "WSAStartup",
        ("ws2_32.dll" | "wsock32.dll", "#116") => "WSACleanup",
        ("ws2_32.dll" | "wsock32.dll", "#151") => "__WSAFDIsSet",
        ("oleaut32.dll", "#2") => "SysAllocString",
        ("oleaut32.dll", "#4") => "SysAllocStringLen",
        ("oleaut32.dll", "#6") => "SysFreeString",
        ("oleaut32.dll", "#7") => "SysStringLen",
        ("oleaut32.dll", "#8") => "VariantInit",
        ("oleaut32.dll", "#9") => "VariantClear",
        ("oleaut32.dll", "#12") => "VariantChangeType",
        ("oleaut32.dll", "#15") => "SafeArrayCreate",
        ("oleaut32.dll", "#16") => "SafeArrayDestroy",
        ("oleaut32.dll", "#17") => "SafeArrayGetDim",
        ("oleaut32.dll", "#19") => "SafeArrayGetUBound",
        ("oleaut32.dll", "#20") => "SafeArrayGetLBound",
        ("oleaut32.dll", "#23") => "SafeArrayAccessData",
        ("oleaut32.dll", "#24") => "SafeArrayUnaccessData",
        ("oleaut32.dll", "#77") => "SafeArrayGetVartype",
        ("dinput8.dll", "#1") => "DirectInput8Create",
        ("dsound.dll", "#1") => "DirectSoundCreate",
        ("dsound.dll", "#2") => "DirectSoundEnumerateA",
        ("dsound.dll", "#3") => "DirectSoundEnumerateW",
        ("dsound.dll", "#6") => "DirectSoundCaptureCreate",
        ("dsound.dll", "#7") => "DirectSoundCaptureEnumerateA",
        ("dsound.dll", "#8") => "DirectSoundCaptureEnumerateW",
        ("dsound.dll", "#9") => "GetDeviceID",
        ("dsound.dll", "#10") => "DirectSoundFullDuplexCreate",
        ("dsound.dll", "#11") => "DirectSoundCreate8",
        ("dsound.dll", "#12") => "DirectSoundCaptureCreate8",
        ("xinput1_3.dll" | "xinput1_4.dll", "#2") => "XInputGetState",
        ("xinput1_3.dll" | "xinput1_4.dll", "#3") => "XInputSetState",
        ("xinput1_3.dll" | "xinput1_4.dll", "#4") => "XInputGetCapabilities",
        ("xinput1_3.dll" | "xinput1_4.dll", "#5") => "XInputEnable",
        ("xinput1_3.dll" | "xinput1_4.dll", "#7") => "XInputGetBatteryInformation",
        ("xinput1_3.dll" | "xinput1_4.dll", "#100") => "XInputGetStateEx",
        ("xinput1_3.dll" | "xinput1_4.dll", "#108") => "XInputGetCapabilitiesEx",
        ("xaudio2_8.dll" | "xaudio2_9.dll", "#1") => "XAudio2Create",
        ("xaudio2_8.dll" | "xaudio2_9.dll", "#7") => "XAudio2CreateWithVersionInfo",
        ("shell32.dll", "#155") => "ILFree",
        ("shell32.dll", "#165") => "SHCreateDirectory",
        ("shell32.dll", "#189") => "ILCreateFromPathA",
        // Black has neither of these, which programs import by number, and
        // answers zero: no administrator, and nothing to do for the controls.
        ("shell32.dll", "#680") => "IsUserAnAdmin",
        ("comctl32.dll", "#17") => "InitCommonControls",
        ("wldap32.dll", "#10") => "ldap_abandon",
        ("wldap32.dll", "#13" | "#46") => "ldap_unbind",
        ("wldap32.dll", "#16") => "LdapGetLastError",
        ("wldap32.dll", "#22") => "ldap_err2string",
        // What takes an entry apart. There are none, so all of them refuse.
        ("wldap32.dll", "#26" | "#27" | "#30" | "#32" | "#33" | "#35") => "ldap_get_dn",
        ("wldap32.dll", "#41") => "ldap_msgfree",
        ("wldap32.dll", "#50") => "ldap_search_s",
        ("wldap32.dll", "#60") => "ldap_simple_bind_s",
        ("wldap32.dll", "#79" | "#200" | "#301") => "ldap_memfree",
        ("wldap32.dll", "#143") => "ldap_init",
        ("wldap32.dll", "#211") => "ldap_set_option",
        _ => return absent(library, number),
    })
}

/// The same for functions that Black has not, and that the import libraries of
/// Microsoft name only by number. With its types, such a call answers zero and
/// the program goes on, as a 64-bit one does.
fn absent(library: &str, number: &str) -> Option<&'static str> {
    let list = match library {
        "comctl32.dll" => {
            "2 MenuHelp 3 ShowHideMenuCtl 4 GetEffectiveClientRect 5 DrawStatusTextA \
             6 CreateStatusWindowA 8 CreateMappedBitmap 13 MakeDragList 14 LBItemFromPt \
             15 DrawInsert 16 CreateUpDownControl 410 SetWindowSubclass 411 GetWindowSubclass \
             412 RemoveWindowSubclass 413 DefSubclassProc"
        }
        "oleaut32.dll" => {
            "3 SysReAllocString 5 SysReAllocStringLen 10 VariantCopy 11 VariantCopyInd \
             13 VariantTimeToDosDateTime 14 DosDateTimeToVariantTime 18 SafeArrayGetElemsize \
             21 SafeArrayLock 22 SafeArrayUnlock 25 SafeArrayGetElement 26 SafeArrayPutElement \
             27 SafeArrayCopy 28 DispGetParam 29 DispGetIDsOfNames 30 DispInvoke \
             31 CreateDispTypeInfo 32 CreateStdDispatch 33 RegisterActiveObject \
             34 RevokeActiveObject 35 GetActiveObject 36 SafeArrayAllocDescriptor \
             37 SafeArrayAllocData 38 SafeArrayDestroyDescriptor 39 SafeArrayDestroyData \
             40 SafeArrayRedim 41 SafeArrayAllocDescriptorEx 42 SafeArrayCreateEx \
             43 SafeArrayCreateVectorEx 44 SafeArraySetRecordInfo 45 SafeArrayGetRecordInfo \
             46 VarParseNumFromStr 47 VarNumFromParseNum 57 SafeArraySetIID 67 SafeArrayGetIID \
             87 VarFormat 97 VarFormatDateTime 107 VarFormatNumber 117 VarFormatPercent \
             127 VarFormatCurrency 128 VarWeekdayName 129 VarMonthName 141 VarAdd 142 VarAnd \
             146 DispCallFunc 147 VariantChangeTypeEx 148 SafeArrayPtrOfIndex \
             149 SysStringByteLen 150 SysAllocStringByteLen 152 VarEqv 155 VarMod 156 VarMul \
             157 VarOr 158 VarPow 159 VarSub 160 CreateTypeLib 161 LoadTypeLib 162 LoadRegTypeLib \
             163 RegisterTypeLib 164 QueryPathOfRegTypeLib 167 VarXor 168 VarAbs 169 VarFix \
             170 OaBuildVersion 173 VarNeg 174 VarNot 180 CreateTypeLib2 183 LoadTypeLibEx \
             184 SystemTimeToVariantTime 185 VariantTimeToSystemTime 186 UnRegisterTypeLib \
             200 GetErrorInfo 201 SetErrorInfo 202 CreateErrorInfo 322 GetRecordInfoFromGuids \
             323 GetRecordInfoFromTypeInfo 401 OleLoadPictureEx 411 SafeArrayCreateVector \
             412 SafeArrayCopyData 413 VectorFromBstr 414 BstrFromVector 415 OleIconToCursor \
             416 OleCreatePropertyFrameIndirect 417 OleCreatePropertyFrame 418 OleLoadPicture \
             419 OleCreatePictureIndirect 420 OleCreateFontIndirect 421 OleTranslateColor \
             422 OleLoadPictureFile 423 OleSavePictureFile 424 OleLoadPicturePath"
        }
        "shell32.dll" => {
            "2 SHChangeNotifyRegister 4 SHChangeNotifyDeregister 16 ILFindLastID \
             17 ILRemoveLastID 18 ILClone 19 ILCloneFirst 21 ILIsEqual 23 ILIsParent \
             24 ILFindChild 25 ILCombine 28 SHILCreateFromPath 100 SHRestricted \
             102 SHCoCreateInstance 152 ILGetSize 153 ILGetNext 154 ILAppendID \
             162 SHSimpleIDListFromPath 171 PathCleanupSpec 178 SHObjectProperties \
             190 ILCreateFromPathW 195 SHFree 196 SHAlloc 644 SHChangeNotification_Lock \
             645 SHChangeNotification_Unlock 727 SHGetImageList"
        }
        "shlwapi.dll" => {
            "12 SHCreateMemStream 16 SHCreateThread 169 IUnknown_AtomicRelease \
             172 IUnknown_GetWindow 174 IUnknown_SetSite 176 IUnknown_QueryService \
             199 IUnknown_Set 213 IStream_Reset 214 IStream_Size 215 SHAnsiToUnicode \
             217 SHUnicodeToAnsi 219 QISearch 256 IUnknown_GetSite 437 IsOS"
        }
        "ws2_32.dll" | "wsock32.dll" => {
            "104 WSAAsyncGetProtoByNumber 105 WSAAsyncGetProtoByName 106 WSAAsyncGetServByPort \
             107 WSAAsyncGetServByName 1107 WSARecvEx 1140 TransmitFile 1141 AcceptEx \
             1142 GetAcceptExSockaddrs"
        }
        "xaudio2_8.dll" | "xaudio2_9.dll" => {
            "2 CreateAudioReverb 3 CreateAudioVolumeMeter 4 CreateFX 5 X3DAudioCalculate \
             6 X3DAudioInitialize"
        }
        "xinput1_3.dll" | "xinput1_4.dll" => {
            "6 XInputGetDSoundAudioDeviceGuids 8 XInputGetKeystroke"
        }
        _ => return None,
    };
    let number = number.strip_prefix('#')?;
    let mut words = list.split(' ');
    loop {
        let (known, name) = (words.next()?, words.next()?);
        if known == number {
            return Some(name);
        }
    }
}

/// The headers leave the function out and have one with the same types.
fn twin(symbol: &str) -> &str {
    match symbol {
        "__wtzname" => "__tzname",
        "_get_wtzname" => "_get_tzname",
        "set_terminate" => "_set_purecall_handler",
        "_set_thread_local_invalid_parameter_handler" => "_set_invalid_parameter_handler",
        _ => symbol,
    }
}

/// The types of a function.
pub(super) fn signature(types: &Types, symbol: &str) -> Option<Rc<Signature>> {
    let symbol = twin(symbol);
    line(symbol)
        .map(|line| Rc::new(types.parse(line)))
        .or_else(|| types.function(symbol))
        .or_else(|| decorated(symbol).map(|line| Rc::new(types.parse(&line))))
}

/// The types of `_Function@8`, whose name says how many bytes it takes. The
/// first libraries of X3DAudio have such names.
fn decorated(symbol: &str) -> Option<String> {
    let (_, bytes) = symbol.strip_prefix('_')?.rsplit_once('@')?;
    let bytes: usize = bytes.parse().ok().filter(|n| n % 4 == 0 && *n <= 256)?;
    Some("su".to_owned() + &" u".repeat(bytes / 4))
}

/// Functions that the headers leave out or whose types say too much.
fn line(symbol: &str) -> Option<&'static str> {
    Some(match symbol {
        "timeBeginPeriod" | "timeEndPeriod" => "si i",
        // Their size is an argument, so who fills them in looks at it.
        "GetProcessMemoryInfo" | "K32GetProcessMemoryInfo" | "GetRawInputBuffer" => "si u u i",
        "GetModuleInformation" | "K32GetModuleInformation" => "si u u u i",
        "GetCurrentPackageId" | "GetCurrentPackageFamilyName" | "GetCurrentPackageFullName" => {
            "si u u"
        }
        // The last one is only a value for who takes the packet.
        "PostQueuedCompletionStatus" => "si u i u u",
        // The sound writes to the header of the program when it has played it.
        "waveOutPrepareHeader"
        | "waveOutUnprepareHeader"
        | "waveOutWrite"
        | "waveInPrepareHeader"
        | "waveInUnprepareHeader"
        | "waveInAddBuffer" => "si u u i",
        // Made in the layout of the program and known by its address.
        "freeaddrinfo" | "FreeAddrInfoW" | "FreeAddrInfoExW" => "sv u",
        "CorExitProcess" => "sv i",
        "RtlMoveMemory" | "RtlCopyMemory" | "RtlCopyMemoryNonTemporal" => "sv u u u",
        "RtlCompareMemoryUlong" => "su u u i",
        "RtlFillMemory" | "RtlFillMemoryUlong" => "sv u u i",
        "RtlZeroMemory" => "sv u u",
        "_lock" | "_unlock" | "_amsg_exit" => "cv i",
        "_purecall" | "terminate" | "?terminate@@YAXXZ" | "__std_terminate" => "cv",
        "__dllonexit" => "cu u u u",
        "_callnewh" => "ci u",
        // What a longjmp calls to end the objects of a frame. Black has none of
        // these, and without them the longjmp still arrives.
        "__CxxLongjmpUnwind" | "_seh_longjmp_unwind" | "_seh_longjmp_unwind4" => "si u",
        "_set_new_mode" => "ci i",
        "_wassert" => "cv u u i",
        "rand_s" => "ci u",
        "_sopen_dispatch" | "_wsopen_dispatch" => "ci u i i i u i",
        // What follows is the mode of a new file, not the arguments of a format.
        "_open" | "_wopen" => "ci u i i",
        "_sopen" | "_wsopen" => "ci u i i i",
        "_get_terminate" | "_get_thread_local_invalid_parameter_handler" => "cu",
        // The rest of what msvcp140.dll calls, which is in no header.
        "_lock_locales" | "_unlock_locales" => "cv",
        "___lc_collate_cp_func" => "ci",
        "___lc_locale_name_func"
        | "_Getdays"
        | "_Getmonths"
        | "_Gettnames"
        | "_W_Getdays"
        | "_W_Getmonths"
        | "_W_Gettnames" => "cu",
        "_Strftime" | "_Wcsftime" => "cu u u u u u",
        "__strncnt" | "__wcsncnt" => "cu u u",
        "_get_stream_buffer_pointers" => "ci u Pu Pu Pu",
        _ => return None,
    })
}

/// Where the format and the `va_list` are, in functions that have one.
pub(super) fn list(symbol: &str) -> Option<(usize, usize)> {
    Some(match symbol {
        "__stdio_common_vsnprintf_s" | "__stdio_common_vsnwprintf_s" => (4, 6),
        _ if symbol.starts_with("__stdio_common_vs") => (3, 5),
        _ if symbol.starts_with("__stdio_common_vf") => (2, 4),
        "wvsprintfA" | "wvsprintfW" => (1, 2),
        _ => return None,
    })
}

/// The call that reads or replaces the procedure of a window: a function of the
/// program, which Windows only knows by its gate.
pub(super) fn procedure(types: &Types, function: &Function) -> Option<Rc<Function>> {
    let kind = types.function("CallWindowProcW")?.parameters[0].clone();
    let signature = function.signature.as_ref()?;
    let mut parameters = signature.parameters.clone();
    if let Some(value) = parameters.get_mut(2) {
        *value = kind.clone();
    }
    Some(Rc::new(Function {
        name: function.name.clone(),
        signature: Some(Rc::new(Signature {
            convention: signature.convention,
            result: kind,
            parameters,
            variadic: false,
        })),
        ..Function::default()
    }))
}

/// The structure behind the last parameter of a callback that takes a number.
pub(super) fn behind(bridge: &Bridge, signature: &Signature, words: &[u32]) -> Option<u32> {
    use super::types::Type::{Int, Word};
    match (&signature.parameters[..], words) {
        // WNDPROC, and nothing else, has these types.
        ([Word, Int, Word, Word], &[_, id, parameter, _]) if signature.result == Word => {
            message(bridge, id, parameter)
        }
        // Nor these another than HOOKPROC. The only hooks here see messages.
        ([Int, Word, Word], &[code, ..]) if signature.result == Word && code as i32 >= 0 => {
            bridge.types.structure_named("tagMSG")
        }
        _ => None,
    }
}

/// The structure behind the last parameter of a window message.
pub(super) fn message(bridge: &Bridge, message: u32, _parameter: u32) -> Option<u32> {
    let name = match message {
        0x01 | 0x81 => "tagCREATESTRUCTW",
        0x46 | 0x47 => "tagWINDOWPOS",
        // WM_NOTIFY and WM_COPYDATA only go from the program to itself, and
        // what follows a NMHDR depends on its code: they arrive as they are.
        _ => return None,
    };
    bridge.types.structure_named(name)
}

/// Where the message number is, in functions that pass one on.
pub(super) fn message_index(symbol: &str) -> Option<usize> {
    match symbol {
        "DefWindowProcA"
        | "DefWindowProcW"
        | "SendMessageA"
        | "SendMessageW"
        | "DefDlgProcA"
        | "DefDlgProcW"
        | "SendMessageTimeoutA"
        | "SendMessageTimeoutW" => Some(1),
        "CallWindowProcA" | "CallWindowProcW" | "SendDlgItemMessageA" | "SendDlgItemMessageW" => {
            Some(2)
        }
        _ => None,
    }
}

/// Structures without a layout in the headers.
pub(super) fn odd(
    vm: &mut Vm<'_>,
    structure: &Structure,
    narrow: u64,
    scratch: &mut Scratch,
    outputs: &mut Vec<Output>,
) -> Result<u64> {
    if structure.name == "WSAData" {
        let wide = scratch.take(408);
        let p = vm.image.writable(wide, 408)?;
        vm.image.mem[p..p + 408].fill(0);
        outputs.push(Output::Sockets { wide, narrow });
        return Ok(wide);
    }
    if vm.api_trace {
        eprintln!("no layout for {}", structure.name);
    }
    Ok(narrow)
}

/// A handler of the program that runs for an exception.
pub(super) struct Handler {
    stack: u64,
    pass: Pass,
    record: u32,
    context: u32,
    /// The registration whose handler runs, or the next of the other lists.
    current: u32,
}

impl Handler {
    /// The arguments of the handler go below this.
    pub(super) fn top(&self) -> u64 {
        u64::from(self.record.min(self.context)) - 16
    }
}

enum Pass {
    /// Handlers for the whole process go first.
    Vectored(Vec<u32>),
    Search,
    Filter,
    Unwind {
        target: u32,
        ret: u32,
        value: u32,
        /// EBX, EBP, ESI and EDI of the caller.
        saved: [u64; 8],
    },
}

const CONTEXT: u64 = context::SIZE as u64;
const RECORD: u64 = 80;
const NONCONTINUABLE: u32 = 1;
const UNWINDING: u32 = 2;
const EXIT_UNWIND: u32 = 4;

impl Vm<'_> {
    pub(super) fn shim(
        &mut self,
        bridge: &mut Bridge,
        shim: Shim,
        function: &Function,
        stack: u64,
        ret: u32,
    ) -> Result<bool> {
        let words = [4, 8, 12, 16, 20].map(|at| self.image.read32(stack + at).unwrap_or(0));
        let list = u64::from(words[0]);
        let (result, count) = match shim {
            Shim::Raise => {
                let arguments = (0..words[2].min(15))
                    .map(|i| self.image.read32(u64::from(words[3]) + 4 * u64::from(i)))
                    .collect::<Result<Vec<_>>>()?;
                self.cpu.gpr[4] = stack + 20;
                self.ip = ret.into();
                self.raise(bridge, words[0], words[1], ret, &arguments)?;
                return Ok(true);
            }
            Shim::Unwind => {
                self.unwind(bridge, stack, ret, words)?;
                return Ok(true);
            }
            Shim::Capture => {
                // It describes the frame that EBP points to, so what it
                // reports is where the function that calls it returns.
                let frame = self.cpu.gpr[5];
                let mut cpu = self.cpu.clone();
                cpu.gpr[5] = self.image.read32(frame)?.into();
                cpu.gpr[4] = frame + 8;
                let ip = self.image.read32(frame + 4)?.into();
                let p = self.image.writable(list, context::SIZE)?;
                let data = &mut self.image.mem[p..p + context::SIZE];
                data[..4].copy_from_slice(&context::FULL.to_le_bytes());
                context::save(data, &cpu, ip, context::FULL);
                (self.cpu.gpr[0] as u32, 1)
            }
            Shim::Same => (words[0], 1),
            Shim::Procedure(_) => return Ok(false),
            Shim::Wow64 => {
                // Of another process it is not known.
                let own = self.sys.is_own_process(bridge.wide(words[0]));
                if own {
                    self.image.put32(words[1].into(), 1)?;
                } else {
                    crate::win::set_error(&mut self.image, 6)?;
                }
                (own.into(), 2)
            }
            Shim::List(op) => match op {
                List::Init => {
                    self.image.put64(list, 0)?;
                    (0, 1)
                }
                List::Depth => (self.image.read32(list + 4)? & 0xffff, 1),
                List::Push => {
                    let first = self.image.read32(list)?;
                    self.image.put32(words[1].into(), first)?;
                    self.image.put32(list, words[1])?;
                    let state = self.image.read32(list + 4)?;
                    let depth = state.wrapping_add(1) & 0xffff;
                    let sequence = (state >> 16).wrapping_add(1) << 16;
                    self.image.put32(list + 4, sequence | depth)?;
                    (first, 2)
                }
                List::Pop => {
                    let first = self.image.read32(list)?;
                    if first != 0 {
                        let next = self.image.read32(first.into())?;
                        self.image.put32(list, next)?;
                        let state = self.image.read32(list + 4)?;
                        let depth = state.wrapping_sub(1) & 0xffff;
                        self.image.put32(list + 4, state & 0xffff_0000 | depth)?;
                    }
                    (first, 1)
                }
                List::Flush => {
                    let first = self.image.read32(list)?;
                    let state = self.image.read32(list + 4)?;
                    self.image.put32(list, 0)?;
                    self.image.put32(list + 4, state & 0xffff_0000)?;
                    (first, 1)
                }
            },
            Shim::Atomic(op) => {
                let size = if op == Atomic::Compare64 { 8 } else { 4 };
                let at = self.image.writable(list, size)?;
                let pointer = self.image.mem.atomic_ptr(at, size, true)?;
                if !list.is_multiple_of(size as u64) {
                    return Err(format!("unaligned {}", function.name));
                }
                if op == Atomic::Compare64 {
                    let value = unsafe { AtomicU64::from_ptr(pointer.cast()) };
                    let pair = |k: usize| u64::from(words[k]) | u64::from(words[k + 1]) << 32;
                    let old = value
                        .compare_exchange(pair(3), pair(1), SeqCst, SeqCst)
                        .unwrap_or_else(|v| v);
                    self.cpu.gpr[2] = old >> 32;
                    (old as u32, 5)
                } else {
                    let value = unsafe { AtomicU32::from_ptr(pointer.cast()) };
                    match op {
                        Atomic::Increment => (value.fetch_add(1, SeqCst).wrapping_add(1), 1),
                        Atomic::Decrement => (value.fetch_sub(1, SeqCst).wrapping_sub(1), 1),
                        Atomic::Exchange => (value.swap(words[1], SeqCst), 2),
                        Atomic::Add => (value.fetch_add(words[1], SeqCst), 2),
                        _ => (
                            value
                                .compare_exchange(words[2], words[1], SeqCst, SeqCst)
                                .unwrap_or_else(|v| v),
                            3,
                        ),
                    }
                }
            }
        };
        self.cpu.gpr[0] = result.into();
        self.resume(bridge, stack, ret, 4 * count);
        Ok(true)
    }

    /// Start looking for a handler. The stack pointer and the registers are
    /// those of the place where the exception happened.
    fn raise(
        &mut self,
        bridge: &mut Bridge,
        code: u32,
        flags: u32,
        address: u32,
        arguments: &[u32],
    ) -> Result<()> {
        if self.api_trace {
            eprintln!("exception {code:#x} at {address:#x} {arguments:x?}");
        }
        let stack = self.cpu.gpr[4];
        let mut scratch = Scratch(stack);
        let context = scratch.take(CONTEXT);
        let record = scratch.take(RECORD);
        for (at, value) in [
            (0, code),
            (4, flags & NONCONTINUABLE),
            (8, 0),
            (12, address),
            (16, arguments.len() as u32),
        ] {
            self.image.put32(record + at, value)?;
        }
        for (at, &value) in arguments.iter().enumerate() {
            self.image.put32(record + 20 + 4 * at as u64, value)?;
        }
        self.save_context(context)?;
        let vectored = self
            .sys
            .vectored_handlers()
            .into_iter()
            .rev()
            .map(|handler| bridge.narrow(handler))
            .collect();
        self.next_handler(
            bridge,
            Handler {
                stack,
                pass: Pass::Vectored(vectored),
                record: record as u32,
                context: context as u32,
                current: 0,
            },
        )
    }

    /// An error of the program itself, at the instruction pointer `pc`.
    pub(crate) fn raise_fault(
        &mut self,
        code: u32,
        pc: u64,
        access: Option<(u8, u64)>,
    ) -> Result<bool> {
        let mut bridge = self.bridge.take().unwrap_or_default();
        let narrow = bridge.is_narrow(self.image.tid);
        let result = if narrow {
            self.ip = pc;
            bridge.prune(self.image.tid, self.cpu.gpr[4]);
            let arguments = match access {
                Some((kind, address)) => vec![kind.into(), address as u32],
                None => vec![],
            };
            self.raise(&mut bridge, code, 0, pc as u32, &arguments)
        } else {
            Ok(())
        };
        self.bridge = Some(bridge);
        result.map(|()| narrow)
    }

    fn next_handler(&mut self, bridge: &mut Bridge, mut handler: Handler) -> Result<()> {
        let teb = self.cpu.fs;
        let pointers = |vm: &mut Self, handler: &Handler| -> Result<u32> {
            let at = u64::from(handler.record) - 16;
            vm.image.put32(at, handler.record)?;
            vm.image.put32(at + 4, handler.context)?;
            Ok(at as u32)
        };
        let (target, words) = loop {
            match &mut handler.pass {
                Pass::Vectored(list) => {
                    if let Some(target) = list.pop() {
                        break (target, vec![pointers(self, &handler)?]);
                    }
                    handler.pass = Pass::Search;
                    handler.current = self.image.read32(teb)?;
                }
                Pass::Search => {
                    if handler.current != u32::MAX {
                        let target = self.image.read32(u64::from(handler.current) + 4)?;
                        break (
                            target,
                            vec![handler.record, handler.current, handler.context, 0],
                        );
                    }
                    let filter = self.sys.exception_filter();
                    if filter == 0 {
                        return Err(self.unhandled(&handler)?);
                    }
                    handler.pass = Pass::Filter;
                    let target = bridge.narrow(filter);
                    break (target, vec![pointers(self, &handler)?]);
                }
                Pass::Filter => return Err(self.unhandled(&handler)?),
                Pass::Unwind { target, .. } => {
                    if handler.current == *target || handler.current == u32::MAX {
                        return self.finish_unwind(bridge, handler);
                    }
                    let target = self.image.read32(u64::from(handler.current) + 4)?;
                    break (
                        target,
                        vec![handler.record, handler.current, handler.context, 0],
                    );
                }
            }
        };
        self.image.code(target.into())?;
        let mut scratch = Scratch(handler.top());
        let base = scratch.take(4 * words.len() as u64) - 4;
        self.image.put32(base, HANDLER_DONE as u32)?;
        for (i, &word) in words.iter().enumerate() {
            self.image.put32(base + 4 + 4 * i as u64, word)?;
        }
        self.cpu.gpr[4] = base;
        self.ip = target.into();
        bridge.push(self.image.tid, true, Frame::Handler(Box::new(handler)));
        Ok(())
    }

    pub(super) fn leave_handler(&mut self, bridge: &mut Bridge) -> Result<()> {
        let handler = |f: &Frame| matches!(f, Frame::Handler(_));
        let Some(Frame::Handler(mut handler)) =
            bridge.pop(self.image.tid, self.cpu.gpr[4], handler)
        else {
            return Err("return from an exception without one".into());
        };
        let answer = self.cpu.gpr[0] as u32;
        let resumes = match handler.pass {
            Pass::Vectored(_) | Pass::Filter => answer == u32::MAX,
            Pass::Search => answer == 0,
            Pass::Unwind { .. } => false,
        };
        if resumes {
            if self.image.read32(u64::from(handler.record) + 4)? & NONCONTINUABLE != 0 {
                return Err("continued a noncontinuable exception".into());
            }
            return self.load_context(handler.context.into());
        }
        if matches!(handler.pass, Pass::Search | Pass::Unwind { .. }) {
            let next = self.image.read32(handler.current.into())?;
            if matches!(handler.pass, Pass::Unwind { .. }) {
                self.image.put32(self.cpu.fs, next)?;
            }
            handler.current = next;
        }
        self.next_handler(bridge, *handler)
    }

    fn unhandled(&mut self, handler: &Handler) -> Result<String> {
        let record = u64::from(handler.record);
        let code = self.image.read32(record)?;
        let address = self.image.read32(record + 12)?;
        let words = (0..self.image.read32(record + 16)?.min(4))
            .map(|i| self.image.read32(record + 20 + 4 * u64::from(i)))
            .collect::<Result<Vec<_>>>()?;
        let site = self.uncaught(
            address.into(),
            handler.stack,
            &format!("code={code:#x} words={words:x?}"),
            (code == crate::vm::CPP).then_some(record + 20),
        );
        Ok(format!(
            "unhandled exception {code:#x} at {address:#x} {site} {words:x?}"
        ))
    }

    fn unwind(
        &mut self,
        bridge: &mut Bridge,
        stack: u64,
        ret: u32,
        [target, _, record, value, _]: [u32; 5],
    ) -> Result<()> {
        // A standard call with four parameters.
        let caller = stack + 20;
        let saved = self.cpu.gpr[..8].try_into().unwrap();
        let mut scratch = Scratch(stack);
        let context = scratch.take(CONTEXT);
        self.save_context(context)?;
        let own = scratch.take(RECORD);
        let record = if record == 0 {
            for (at, value) in [(0, 0xc000_0027), (4, 0), (8, 0), (12, ret), (16, 0)] {
                self.image.put32(own + at, value)?;
            }
            own as u32
        } else {
            record
        };
        let flags = self.image.read32(u64::from(record) + 4)?;
        let exits = if target == 0 { EXIT_UNWIND } else { 0 };
        self.image
            .put32(u64::from(record) + 4, flags | UNWINDING | exits)?;
        let current = self.image.read32(self.cpu.fs)?;
        let handler = Handler {
            stack: caller,
            pass: Pass::Unwind {
                target: if target == 0 { u32::MAX } else { target },
                ret,
                value,
                saved,
            },
            record,
            // The handlers run below everything here.
            context: context.min(own) as u32,
            current,
        };
        self.next_handler(bridge, handler)
    }

    fn finish_unwind(&mut self, bridge: &mut Bridge, handler: Handler) -> Result<()> {
        let Pass::Unwind {
            ret, value, saved, ..
        } = handler.pass
        else {
            unreachable!()
        };
        self.cpu.gpr[..8].copy_from_slice(&saved);
        self.cpu.gpr[0] = value.into();
        self.resume(bridge, handler.stack - 4, ret, 0);
        Ok(())
    }

    fn save_context(&mut self, at: u64) -> Result<()> {
        let p = self.image.writable(at, context::SIZE)?;
        let data = &mut self.image.mem[p..p + context::SIZE];
        data.fill(0);
        data[..4].copy_from_slice(&context::ALL.to_le_bytes());
        context::save(data, &self.cpu, self.ip, context::ALL);
        Ok(())
    }

    fn load_context(&mut self, at: u64) -> Result<()> {
        let p = self.image.offset(at, context::SIZE)?;
        let data = &self.image.mem[p..p + context::SIZE];
        let parts = context::requested(data);
        context::load(data, &mut self.cpu, &mut self.ip, parts)
    }

    pub(super) fn sockets(&mut self, wide: u64, narrow: u64) -> Result<()> {
        self.copy_guest(wide, narrow, 4)?;
        self.copy_guest(wide + 16, narrow + 4, 386)?;
        self.copy_guest(wide + 4, narrow + 390, 4)?;
        self.image.put32(narrow + 396, 0)
    }

    /// Convert what follows the format of a call to the printf family.
    pub(super) fn variable(
        &mut self,
        bridge: &Bridge,
        name: &str,
        arguments: &mut Arguments,
        frame: &mut Vec<u64>,
    ) -> Result<()> {
        let symbol = name.rsplit('!').next().unwrap_or(name);
        let format = frame.last().copied().unwrap_or(0);
        for kind in self.extras(symbol, format, false)? {
            frame.push(match kind {
                Extra::Word => bridge.wide(arguments.word(&self.image)?),
                Extra::Size => arguments.word(&self.image)?.into(),
                Extra::Int => arguments.word(&self.image)? as i32 as i64 as u64,
                Extra::Long => arguments.long(&self.image)?,
            });
        }
        Ok(())
    }

    /// The same for a `va_list`, a pointer to the arguments.
    pub(super) fn list(
        &mut self,
        bridge: &Bridge,
        symbol: &str,
        scratch: &mut Scratch,
        frame: &mut [u64],
        format: usize,
        list: usize,
    ) -> Result<()> {
        let mut at = frame[list];
        // The options come first, and say if a text has its size behind it.
        let secure = symbol.contains("scan") && frame[0] & 1 != 0;
        let kinds = self.extras(symbol, frame[format], secure)?;
        let wide = scratch.take(8 * kinds.len().max(1) as u64);
        for (i, kind) in kinds.into_iter().enumerate() {
            let value = match kind {
                Extra::Word => bridge.wide(self.image.read32(at)?),
                Extra::Size => self.image.read32(at)?.into(),
                Extra::Int => self.image.read32(at)? as i32 as i64 as u64,
                Extra::Long => self.image.read64(at)?,
            };
            at += if kind == Extra::Long { 8 } else { 4 };
            self.image.put64(wide + 8 * i as u64, value)?;
        }
        frame[list] = wide;
        Ok(())
    }

    /// The arguments that a format asks for.
    fn extras(&self, symbol: &str, format: u64, secure: bool) -> Result<Vec<Extra>> {
        // wsprintfA takes bytes.
        let wide =
            symbol.contains("wprintf") || symbol.contains("wscanf") || symbol.ends_with("printfW");
        let read = |i: u64| -> Result<u32> {
            let (at, n) = if wide {
                (format + 2 * i, 2)
            } else {
                (format + i, 1)
            };
            let p = self.image.offset(at, n)?;
            let b = &self.image.mem[p..p + n];
            Ok(if wide {
                u16::from_le_bytes([b[0], b[1]]).into()
            } else {
                b[0].into()
            })
        };
        let scans = symbol.contains("scan");
        let mut text = Vec::new();
        if format != 0 {
            for i in 0..65536 {
                match read(i)? {
                    0 => break,
                    c => text.push(char::from_u32(c).unwrap_or('?')),
                }
            }
        }
        Ok(specifiers(&text, scans, secure))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Extra {
    Word,
    /// Without a sign, for who reads 64 bits.
    Size,
    Int,
    /// Eight bytes, a double too.
    Long,
}

fn specifiers(text: &[char], scans: bool, secure: bool) -> Vec<Extra> {
    let mut out = Vec::new();
    let mut i = 0;
    let at = |i: usize| text.get(i).copied().unwrap_or('\0');
    while i < text.len() {
        if text[i] != '%' {
            i += 1;
            continue;
        }
        i += 1;
        if at(i) == '%' {
            i += 1;
            continue;
        }
        let mut skip = false;
        while matches!(at(i), '-' | '+' | ' ' | '#' | '0'..='9' | '.' | '*' | '\'') {
            if at(i) == '*' {
                if scans {
                    skip = true;
                } else {
                    out.push(Extra::Int);
                }
            }
            i += 1;
        }
        let (mut long, mut size) = (false, false);
        loop {
            match (at(i), at(i + 1), at(i + 2)) {
                ('I', '6', '4') => {
                    long = true;
                    i += 3;
                }
                ('I', '3', '2') => i += 3,
                ('l', 'l', _) => {
                    long = true;
                    i += 2;
                }
                ('j', ..) => {
                    long = true;
                    i += 1;
                }
                ('z' | 't' | 'I', ..) => {
                    size = true;
                    i += 1;
                }
                ('h' | 'l' | 'L' | 'w', ..) => i += 1,
                _ => break,
            }
        }
        let conversion = at(i);
        i += 1;
        if scans && conversion == '[' {
            if at(i) == '^' {
                i += 1;
            }
            i += 1;
            while i < text.len() && text[i] != ']' {
                i += 1;
            }
            i += 1;
        }
        if skip || conversion == '\0' {
            continue;
        }
        out.push(match conversion {
            _ if scans => Extra::Word,
            'a' | 'A' | 'e' | 'E' | 'f' | 'F' | 'g' | 'G' => Extra::Long,
            's' | 'S' | 'n' | 'Z' => Extra::Word,
            'p' => Extra::Size,
            _ if long => Extra::Long,
            'u' | 'x' | 'X' | 'o' if size => Extra::Size,
            _ => Extra::Int,
        });
        if secure && matches!(conversion, 's' | 'S' | 'c' | 'C' | '[') {
            out.push(Extra::Size);
        }
    }
    out
}

#[test]
fn every_number_stands_for_a_function_with_types() {
    let libraries = [
        "comctl32",
        "dinput8",
        "dsound",
        "oleaut32",
        "shell32",
        "shlwapi",
        "wldap32",
        "ws2_32",
        "wsock32",
        "xaudio2_8",
        "xaudio2_9",
        "xinput1_3",
        "xinput1_4",
    ];
    for library in libraries.map(|name| format!("{name}.dll")) {
        let known = |number: &String| ordinal(&library, number).is_some();
        let numbers: Vec<_> = (1..=1200).map(|n| format!("#{n}")).filter(known).collect();
        assert!(!numbers.is_empty(), "{library}");
        for number in numbers {
            assert!(describes(&library, &number), "{library} {number}");
        }
    }
    let named = [
        ("oleaut32.dll", "#3", Some("SysReAllocString")),
        ("oleaut32.dll", "#424", Some("OleLoadPicturePath")),
        ("oleaut32.dll", "#425", None),
        ("oleaut32.dll", "SysReAllocString", None),
        // The older library has these three in another order.
        ("ws2_32.dll", "#10", Some("ioctlsocket")),
        ("ws2_32.dll", "#11", Some("inet_addr")),
        ("ws2_32.dll", "#12", Some("inet_ntoa")),
        ("wsock32.dll", "#10", Some("inet_addr")),
        ("wsock32.dll", "#11", Some("inet_ntoa")),
        ("wsock32.dll", "#12", Some("ioctlsocket")),
    ];
    for (library, number, name) in named {
        assert_eq!(ordinal(library, number), name, "{library} {number}");
    }
}

#[test]
fn a_decorated_name_says_what_the_call_takes() {
    let types = Types::new();
    let words = |name| signature(&types, name).map(|s| (s.convention, s.parameters.len()));
    let standard = types::Convention::Standard;
    assert_eq!(words("_X3DAudioCalculate@20"), Some((standard, 5)));
    assert_eq!(words("_Ready@0"), Some((standard, 0)));
    for name in ["_Odd@6", "_Many@4096", "_None@", "Plain@8", "?f@@YAXXZ"] {
        assert_eq!(words(name), None, "{name}");
    }
}

#[test]
fn formats_say_how_much_each_argument_takes() {
    use Extra::{Int, Long, Size, Word};
    let list = |s: &str, scans| specifiers(&s.chars().collect::<Vec<_>>(), scans, false);
    assert_eq!(
        list("%d %% %-*s %5.2f %I64u %lld %hhx %p", false),
        [Int, Int, Word, Long, Long, Long, Int, Size]
    );
    // The size of an address has 32 bits, and a sign only where it is shown.
    assert_eq!(
        list("%zu %Ix %to %zd %Id %td %I32u %ju", false),
        [Size, Size, Size, Int, Int, Int, Int, Long]
    );
    assert_eq!(list("%d %*d %[^]a] %lf", true), [Word, Word, Word]);
}

#[test]
fn a_secure_scan_has_the_size_behind_each_text() {
    use Extra::{Size, Word};
    let list = |s: &str| specifiers(&s.chars().collect::<Vec<_>>(), true, true);
    assert_eq!(
        list("%d %s %*s %7[a-z] %lf %c %*c %hs %zu"),
        [
            Word, Word, Size, Word, Size, Word, Word, Size, Word, Size, Word
        ]
    );
}

#[test]
fn a_32_bit_program_has_the_whole_runtime() {
    let types = Types::new();
    let own = include_str!("msvcrt/msvcrt.def");
    let names = crate::win::imports::names("ucrtbase.dll");
    for name in names {
        assert!(
            own.contains(&format!("\"{name}\" ="))
                || find(name).is_some()
                || signature(&types, name).is_some()
                || types.function(name).is_some()
                // The way of the 64-bit compiler to call setjmp.
                || matches!(*name, "__intrinsic_setjmp" | "_setjmp"),
            "{name}"
        );
    }
    assert!(names.len() > 400, "{}", names.len());
}
