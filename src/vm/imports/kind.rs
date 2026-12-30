//! What a name means to the dispatcher. Programs repeat the same imports, so
//! the names are compared once and later calls look at this instead.
use super::super::ConditionOp;
use crate::win::{System, api_set_host, byte_classify, byte_import, glance::Ask};

/// The imports that the VM carries out by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::vm) enum Own {
    /// Left to `System::call`, like any name that is not below.
    None,
    Query,
    Compare,
    Classify,
    GetChar,
    PutChar,
    PeekMessage,
    Unwind,
    UnwindEx,
    SpecificHandler,
    LookupFunction,
    DeleteFiber,
    SwitchToFiber,
    RaiseException,
    FailFast,
    #[cfg(black_steam)]
    SteamContext,
    Jump,
    SteamEvent,
    Threadpool,
    Spawn,
    ExitThread,
    Priority(bool),
    Suspend(bool),
    ThreadContext,
    ExceptionFilter,
    Search,
    Sort,
    CrtControl,
    CrtExit,
    ExitTable,
    Initializers(bool),
    /// `System::call`, and then the callbacks of the freed slots.
    FreeSlots,
}

impl Own {
    fn parse(name: &str) -> Self {
        match name {
            "user32.dll!PeekMessageA" | "user32.dll!PeekMessageW" => return Self::PeekMessage,
            #[cfg(black_steam)]
            "steam_api64.dll!SteamInternal_ContextInit" => return Self::SteamContext,
            "steam_api64.dll!SteamAPI_RegisterCallback"
            | "steam_api64.dll!SteamAPI_RegisterCallResult"
            | "steam_api64.dll!SteamAPI_UnregisterCallback"
            | "steam_api64.dll!SteamAPI_UnregisterCallResult"
            | "steam_api64.dll!SteamAPI_RunCallbacks" => return Self::SteamEvent,
            "api-ms-win-crt-utility-l1-1-0.dll!qsort" | "msvcrt.dll!qsort" => return Self::Sort,
            "api-ms-win-crt-runtime-l1-1-0.dll!_initterm" => return Self::Initializers(false),
            "api-ms-win-crt-runtime-l1-1-0.dll!_initterm_e" => return Self::Initializers(true),
            _ => {}
        }
        let Some((dll, op)) = byte_import(name) else {
            return Self::None;
        };
        if matches!(name.as_bytes().first(), Some(b'a' | b'm' | b'u'))
            && byte_classify(dll, op, 0, 0).is_some()
        {
            return Self::Classify;
        }
        match (dll, op) {
            (
                "msvcrt.dll"
                | "ucrtbase.dll"
                | "vcruntime140.dll"
                | "api-ms-win-crt-string-l1-1-0.dll",
                "strpbrk" | "strspn" | "strcspn" | "strchr" | "strrchr" | "strstr",
            ) => Self::Query,
            (
                "msvcrt.dll"
                | "ucrtbase.dll"
                | "vcruntime140.dll"
                | "api-ms-win-crt-string-l1-1-0.dll",
                "strcoll" | "strcmp" | "strncmp" | "_stricmp" | "_strnicmp",
            ) => Self::Compare,
            (
                "msvcrt.dll" | "ucrtbase.dll" | "api-ms-win-crt-stdio-l1-1-0.dll",
                "getc" | "fgetc",
            ) => Self::GetChar,
            (
                "msvcrt.dll" | "ucrtbase.dll" | "api-ms-win-crt-stdio-l1-1-0.dll",
                "putc" | "fputc",
            ) => Self::PutChar,
            _ => match Self::exported(api_set_host(dll), op) {
                Self::None if matches!(op, "FlsFree" | "RtlFlsFree" | "DeleteFiber") => {
                    Self::FreeSlots
                }
                own => own,
            },
        }
    }

    // The build reads these patterns to know what the modules export.
    fn exported(dll: &str, function: &str) -> Self {
        match (dll, function) {
            ("kernel32.dll" | "kernelbase.dll" | "ntdll.dll", "RtlLookupFunctionEntry") => {
                Self::LookupFunction
            }
            (
                "api-ms-win-crt-private-l1-1-0.dll" | "vcruntime140.dll" | "ntdll.dll",
                "__C_specific_handler",
            ) => Self::SpecificHandler,
            ("kernel32.dll" | "kernelbase.dll" | "ntdll.dll", "RtlUnwind") => Self::Unwind,
            ("kernel32.dll" | "kernelbase.dll" | "ntdll.dll", "RtlUnwindEx") => Self::UnwindEx,
            ("kernel32.dll" | "kernelbase.dll", op) => match op {
                "DeleteFiber" => Self::DeleteFiber,
                "SwitchToFiber" => Self::SwitchToFiber,
                "RaiseException" => Self::RaiseException,
                "RaiseFailFastException" => Self::FailFast,
                "CreateThreadpool"
                | "SetThreadpoolThreadMinimum"
                | "SetThreadpoolThreadMaximum"
                | "CloseThreadpool"
                | "CreateThreadpoolWork"
                | "SubmitThreadpoolWork"
                | "WaitForThreadpoolWorkCallbacks"
                | "CloseThreadpoolWork"
                | "CreateThreadpoolWait"
                | "SetThreadpoolWait"
                | "SetThreadpoolWaitEx"
                | "WaitForThreadpoolWaitCallbacks"
                | "CloseThreadpoolWait"
                | "TrySubmitThreadpoolCallback"
                | "CreateThreadpoolTimer"
                | "SetThreadpoolTimer"
                | "SetThreadpoolTimerEx"
                | "IsThreadpoolTimerSet"
                | "WaitForThreadpoolTimerCallbacks"
                | "CloseThreadpoolTimer"
                | "CallbackMayRunLong"
                | "FreeLibraryWhenCallbackReturns"
                | "SetEventWhenCallbackReturns"
                | "QueueUserWorkItem"
                | "RegisterWaitForSingleObject"
                | "UnregisterWait"
                | "UnregisterWaitEx"
                | "CreateTimerQueue"
                | "CreateTimerQueueTimer"
                | "ChangeTimerQueueTimer"
                | "DeleteTimerQueueTimer"
                | "DeleteTimerQueue"
                | "DeleteTimerQueueEx" => Self::Threadpool,
                "CreateThread" | "CreateRemoteThread" | "CreateRemoteThreadEx" => Self::Spawn,
                "ExitThread" | "FreeLibraryAndExitThread" => Self::ExitThread,
                "SetThreadPriority" => Self::Priority(true),
                "GetThreadPriority" => Self::Priority(false),
                "SuspendThread" => Self::Suspend(true),
                "ResumeThread" => Self::Suspend(false),
                "GetThreadContext" | "TerminateThread" | "SetThreadContext" => Self::ThreadContext,
                "UnhandledExceptionFilter" => Self::ExceptionFilter,
                _ => Self::None,
            },
            ("api-ms-win-crt-private-l1-1-0.dll", "__intrinsic_setjmpex" | "longjmp")
            | (
                "vcruntime140.dll" | "ucrtbase.dll" | "msvcrt.dll",
                "__intrinsic_setjmp" | "_setjmp" | "longjmp",
            ) => Self::Jump,
            (
                "api-ms-win-crt-runtime-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll",
                "_beginthread" | "_beginthreadex",
            ) => Self::Spawn,
            (
                "api-ms-win-crt-runtime-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll",
                "_endthread" | "_endthreadex",
            ) => Self::ExitThread,
            ("api-ms-win-crt-utility-l1-1-0.dll" | "msvcrt.dll" | "ucrtbase.dll", "bsearch") => {
                Self::Search
            }
            (
                "api-ms-win-crt-runtime-l1-1-0.dll" | "ucrtbase.dll",
                "abort"
                | "terminate"
                | "__std_terminate"
                | "_invalid_parameter_noinfo"
                | "_invalid_parameter_noinfo_noreturn",
            )
            | ("api-ms-win-crt-heap-l1-1-0.dll" | "ucrtbase.dll", "_callnewh") => Self::CrtControl,
            (
                "api-ms-win-crt-runtime-l1-1-0.dll" | "ucrtbase.dll" | "msvcrt.dll",
                "exit" | "_exit" | "_Exit" | "quick_exit" | "_cexit" | "_c_exit",
            ) => Self::CrtExit,
            ("api-ms-win-crt-runtime-l1-1-0.dll" | "ucrtbase.dll", "_execute_onexit_table") => {
                Self::ExitTable
            }
            _ => Self::None,
        }
    }
}

/// The work that an import may leave to a thread outside of the world lock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::vm) struct Jobs {
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    pub graphics: bool,
    /// Signals an object of the kernel.
    pub signal: bool,
    /// A file or sound.
    pub media: bool,
}

impl Jobs {
    fn parse(name: &str) -> Self {
        let Some((dll, op)) = name.split_once('!') else {
            return Self::default();
        };
        #[cfg(any(target_os = "android", black_mac_vulkan))]
        if matches!(dll, "d3d12.dll" | "d3d11.dll" | "dxgi.dll")
            || matches!(op, "xessD3D12Execute" | "ffxDispatch")
        {
            return Self {
                graphics: true,
                ..Self::default()
            };
        }
        let dll = api_set_host(dll);
        let kernel = matches!(dll, "kernel32.dll" | "kernelbase.dll");
        Self {
            signal: kernel && super::super::synchronization::signals(op),
            media: if kernel {
                System::file_import(op)
            } else {
                System::audio_import(dll, op) || System::stream_import(dll, op)
            },
            ..Self::default()
        }
    }
}

#[derive(Clone, Copy)]
pub(in crate::vm) struct Kind {
    pub own: Own,
    pub jobs: Jobs,
    pub ask: Option<Ask>,
    pub condition: Option<ConditionOp>,
    /// Native code can answer it without the dispatcher.
    pub fast: bool,
    // Where the operation starts, after the module and any prefix.
    op: Option<u16>,
}

impl Kind {
    pub(super) fn parse(name: &str) -> Self {
        Self {
            own: Own::parse(name),
            jobs: Jobs::parse(name),
            ask: Ask::parse(name),
            condition: name
                .split_once('!')
                .and_then(|(_, op)| ConditionOp::parse(op)),
            fast: super::super::fast::resolve(name).is_some(),
            op: byte_import(name).and_then(|(_, op)| u16::try_from(name.len() - op.len()).ok()),
        }
    }

    #[inline]
    pub(in crate::vm) fn op(self, name: &str) -> Option<&str> {
        self.op.map(|at| &name[usize::from(at)..])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_belongs_to_the_vm_only_in_its_modules() {
        let own = |name| Kind::parse(name).own;
        assert_eq!(own("kernel32.dll!SetErrorMode"), Own::None);
        assert_eq!(own("kernelbase.dll!CreateThread"), Own::Spawn);
        assert_eq!(
            own("api-ms-win-core-processthreads-l1-1-0.dll!CreateThread"),
            Own::Spawn
        );
        assert_eq!(own("user32.dll!CreateThread"), Own::None);
        assert_eq!(own("ntdll.dll!RtlUnwindEx"), Own::UnwindEx);
        assert_eq!(
            own("api-ms-win-crt-private-l1-1-0.dll!__C_specific_handler"),
            Own::SpecificHandler
        );
        assert_eq!(own("user32.dll!__C_specific_handler"), Own::None);
        assert_eq!(own("ntdll.dll!SwitchToFiber"), Own::None);
        assert_eq!(
            own("api-ms-win-crt-private-l1-1-0.dll!__intrinsic_setjmpex"),
            Own::Jump
        );
        assert_eq!(own("api-ms-win-crt-private-l1-1-0.dll!longjmp"), Own::Jump);
        assert_eq!(own("user32.dll!longjmp"), Own::None);
        assert_eq!(own("user32.dll!__intrinsic_setjmpex"), Own::None);
        assert_eq!(own("msvcrt.dll!strchr"), Own::Query);
        assert_eq!(own("api-ms-win-crt-private-l1-1-0.dll!strchr"), Own::Query);
        assert_eq!(own("vcruntime140.dll!strcmp"), Own::Compare);
        assert_eq!(own("ucrtbase.dll!toupper"), Own::Classify);
        assert_eq!(own("vcruntime140.dll!isspace"), Own::None);
        assert_eq!(own("ucrtbase.dll!fputc"), Own::PutChar);
        assert_eq!(own("ucrtbase.dll!_fputc_nolock"), Own::None);
        assert_eq!(own("ntdll.dll!RtlFlsFree"), Own::FreeSlots);
        assert_eq!(own("kernel32.dll!SuspendThread"), Own::Suspend(true));
        assert_eq!(
            own("api-ms-win-crt-runtime-l1-1-0.dll!_initterm_e"),
            Own::Initializers(true)
        );
        assert_eq!(own("ucrtbase.dll!_initterm_e"), Own::None);
        assert_eq!(own("ucrtbase.dll!qsort"), Own::None);
        assert_eq!(own("no module"), Own::None);
    }

    #[test]
    fn only_some_imports_can_leave_work_to_another_thread() {
        let jobs = |name| {
            let jobs = Kind::parse(name).jobs;
            (jobs.signal, jobs.media)
        };
        assert_eq!(jobs("kernel32.dll!SetErrorMode"), (false, false));
        assert_eq!(jobs("kernel32.dll!SetEvent"), (true, false));
        assert_eq!(
            jobs("api-ms-win-core-synch-l1-2-0.dll!WakeByAddressAll"),
            (true, false)
        );
        assert_eq!(jobs("kernelbase.dll!ReadFile"), (false, true));
        assert_eq!(jobs("kernel32.dll!MapViewOfFile"), (false, true));
        assert_eq!(jobs("ucrtbase.dll!fread"), (false, true));
        assert_eq!(jobs("ucrtbase.dll!fwrite"), (false, false));
        assert_eq!(jobs("user32.dll!SetEvent"), (false, false));
        assert_eq!(jobs("winmm.dll!waveOutWrite"), (false, true));
        assert_eq!(jobs("winmm.dll!timeGetTime"), (false, false));
        assert_eq!(jobs("ole32.dll!CoCreateInstance"), (false, true));
        assert_eq!(jobs("dsound.dll!DirectSoundCreate"), (false, true));
    }

    #[test]
    fn the_operation_is_what_follows_the_module() {
        let name = "ucrtbase.dll!_o__stricmp";
        assert_eq!(Kind::parse(name).own, Own::Compare);
        assert_eq!(Kind::parse(name).op(name), Some("_stricmp"));
        let name = "kernel32.dll!SetErrorMode";
        assert_eq!(Kind::parse(name).op(name), Some("SetErrorMode"));
        assert_eq!(Kind::parse("SetErrorMode").op("SetErrorMode"), None);
    }
}
