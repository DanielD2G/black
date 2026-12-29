// Wine's schema names the host, not its exports. Each group also names a member
// from the SDK api_location metadata or the MinGW/Wine import definitions.
// Only the tests need the symbol. Loading a contract returns the shared host.
macro_rules! contracts {
    ($($host:literal { $($symbol:ident => $($name:literal)|+;)+ })+) => {
        pub(super) fn redirect(dll: &str) -> Option<&'static str> {
            match dll {
                $($($($name)|+ => Some($host),)+)+
                _ => None,
            }
        }

        #[cfg(test)]
        const CALLS: &[(&str, &str, &str)] = &[
            $($($(($name, $host, stringify!($symbol)),)+)+)+
        ];
    };
}

contracts! {
    "combase.dll" {
        RoSetErrorReportingFlags =>
            "api-ms-win-core-winrt-error-l1-1-0.dll"
            | "api-ms-win-core-winrt-error-l1-1-1.dll";
    }
    "kernelbase.dll" {
        FreeConsole => "api-ms-win-core-console-l1-2-0.dll";
        SetConsoleTitleW => "api-ms-win-core-console-l2-2-0.dll";
        GetConsoleWindow => "api-ms-win-core-console-l3-2-0.dll";
        MulDiv => "api-ms-win-core-largeinteger-l1-1-0.dll";
        CompareStringA =>
            "api-ms-win-core-localization-obsolete-l1-1-0.dll"
            | "api-ms-win-core-localization-obsolete-l1-2-0.dll"
            | "api-ms-win-core-localization-obsolete-l1-3-0.dll"
            | "api-ms-win-deprecated-apis-obsolete-l1-1-0.dll";
        GlobalAlloc => "api-ms-win-core-misc-l1-1-0.dll";
        CreatePipe => "api-ms-win-core-namedpipe-l1-2-0.dll";
        K32GetModuleBaseNameW => "api-ms-win-core-psapi-obsolete-l1-1-0.dll";
        QueryUnbiasedInterruptTime => "api-ms-win-core-realtime-l1-1-0.dll";
        QueryInterruptTime => "api-ms-win-core-realtime-l1-1-1.dll";
        GetCurrentProcessId => "api-ms-win-downlevel-kernel32-l1-1-0.dll";
    }
    "kernel32.dll" {
        GlobalAlloc => "api-ms-win-core-heap-obsolete-l1-1-0.dll";
        SetDllDirectoryA => "api-ms-win-core-kernel32-legacy-ansi-l1-1-0.dll";
        MulDiv =>
            "api-ms-win-core-kernel32-legacy-l1-1-0.dll"
            | "api-ms-win-core-kernel32-legacy-l1-1-1.dll"
            | "api-ms-win-core-kernel32-legacy-l1-1-2.dll"
            | "api-ms-win-core-kernel32-legacy-l1-1-3.dll"
            | "api-ms-win-core-kernel32-legacy-l1-1-4.dll"
            | "api-ms-win-core-kernel32-legacy-l1-1-5.dll"
            | "api-ms-win-downlevel-kernel32-l2-1-0.dll";
        GetActiveProcessorCount => "api-ms-win-core-processtopology-obsolete-l1-1-0.dll";
        EncodePointer => "api-ms-win-core-util-l1-1-0.dll";
    }
    "msvcrt.dll" {
        strlen => "api-ms-win-core-crt-l1-1-0.dll";
        _time64 => "api-ms-win-core-crt-l2-1-0.dll";
    }
    "advapi32.dll" {
        RegOpenKeyExW =>
            "api-ms-win-core-localregistry-l1-1-0.dll"
            | "api-ms-win-downlevel-advapi32-l1-1-0.dll";
        OpenProcessToken => "api-ms-win-core-processsecurity-l1-1-0.dll";
        ConvertStringSecurityDescriptorToSecurityDescriptorW => "api-ms-win-downlevel-advapi32-l2-1-0.dll";
        GetSidSubAuthority => "api-ms-win-security-base-l1-2-0.dll";
    }
    "ole32.dll" {
        CoTaskMemAlloc => "api-ms-win-downlevel-ole32-l1-1-0.dll";
        CoInitialize =>
            "api-ms-win-ole32-ie-l1-1-0.dll"
            | "ext-ms-win-com-ole32-l1-1-1.dll"
            | "ext-ms-win-com-ole32-l1-1-2.dll"
            | "ext-ms-win-com-ole32-l1-1-3.dll"
            | "ext-ms-win-com-ole32-l1-2-0.dll"
            | "ext-ms-win-com-ole32-l1-3-0.dll"
            | "ext-ms-win-com-sta-l1-1-0.dll";
    }
    "psapi.dll" {
        GetModuleBaseNameW => "ext-ms-win-base-psapi-l1-1-0.dll";
    }
    "shlwapi.dll" {
        PathRemoveFileSpecW =>
            "api-ms-win-core-shlwapi-legacy-l1-1-0.dll"
            | "api-ms-win-downlevel-shlwapi-l1-1-0.dll";
    }
    "shell32.dll" {
        CommandLineToArgvW =>
            "api-ms-win-downlevel-shell32-l1-1-0.dll"
            | "api-ms-win-shcore-obsolete-l1-1-0.dll";
        SHCreateDirectoryExW => "api-ms-win-shell-shdirectory-l1-1-0.dll";
        SHGetFolderPathW =>
            "api-ms-win-shell-shellfolders-l1-1-0.dll"
            | "ext-ms-win-shell32-shellfolders-l1-1-0.dll"
            | "ext-ms-win-shell32-shellfolders-l1-1-1.dll"
            | "ext-ms-win-shell32-shellfolders-l1-2-0.dll"
            | "ext-ms-win-shell32-shellfolders-l1-2-1.dll";
    }
    "version.dll" {
        VerQueryValueW => "api-ms-win-downlevel-version-l1-1-0.dll";
    }
    "winmm.dll" {
        waveOutGetErrorTextW => "api-ms-win-mm-mme-l1-1-0.dll";
        timeGetDevCaps => "api-ms-win-mm-time-l1-1-0.dll";
    }
    "dinput8.dll" {
        DirectInput8Create => "ext-ms-win-dx-dinput8-l1-1-0.dll";
    }
    "xinput1_4.dll" {
        XInputGetState => "ext-ms-win-gaming-xinput-l1-1-0.dll";
    }
    "setupapi.dll" {
        SetupDiGetClassDevsW =>
            "ext-ms-win-setupapi-classinstallers-l1-1-0.dll"
            | "ext-ms-win-setupapi-classinstallers-l1-1-1.dll"
            | "ext-ms-win-setupapi-classinstallers-l1-1-2.dll";
    }
    "imm32.dll" {
        ImmGetContext =>
            "ext-ms-win-imm-l1-1-0.dll"
            | "ext-ms-win-imm-l1-1-1.dll"
            | "ext-ms-win-imm-l1-1-2.dll";
    }
    "dwmapi.dll" {
        DwmGetWindowAttribute => "ext-ms-win-dwmapi-ext-l1-1-0.dll";
    }
    "gdi32.dll" {
        CreateCompatibleDC =>
            "ext-ms-win-gdi-dc-create-l1-1-0.dll"
            | "ext-ms-win-gdi-dc-create-l1-1-1.dll";
        GetStockObject => "ext-ms-win-gdi-dc-l1-2-0.dll";
        GetDeviceCaps =>
            "ext-ms-win-gdi-devcaps-l1-1-0.dll"
            | "ext-ms-win-rtcore-gdi-devcaps-l1-1-0.dll";
        CreateSolidBrush =>
            "ext-ms-win-gdi-draw-l1-1-0.dll"
            | "ext-ms-win-gdi-draw-l1-1-1.dll";
        SetTextColor =>
            "ext-ms-win-gdi-font-l1-1-0.dll"
            | "ext-ms-win-gdi-font-l1-1-1.dll";
        GetStretchBltMode =>
            "ext-ms-win-gdi-internal-desktop-l1-1-0.dll"
            | "ext-ms-win-gdi-internal-desktop-l1-1-1.dll"
            | "ext-ms-win-gdi-internal-desktop-l1-1-2.dll"
            | "ext-ms-win-gdi-internal-desktop-l1-1-3.dll"
            | "ext-ms-win-gdi-internal-desktop-l1-1-4.dll";
        CreateRectRgn =>
            "ext-ms-win-gdi-rgn-l1-1-0.dll"
            | "ext-ms-win-rtcore-gdi-rgn-l1-1-0.dll";
        DeleteObject => "ext-ms-win-rtcore-gdi-object-l1-1-0.dll";
    }
    "user32.dll" {
        GetDC =>
            "api-ms-win-ntuser-dc-access-l1-1-0.dll"
            | "ext-ms-win-ntuser-dc-access-ext-l1-1-0.dll"
            | "ext-ms-win-rtcore-ntuser-dc-access-l1-1-0.dll";
        GetWindowDC => "ext-ms-win-ntuser-draw-l1-1-0.dll";
        GetClientRect =>
            "api-ms-win-ntuser-ie-window-l1-1-0.dll"
            | "api-ms-win-rtcore-ntuser-window-l1-1-0.dll"
            | "ext-ms-win-ntuser-uicontext-ext-l1-1-0.dll"
            | "ext-ms-win-ntuser-window-l1-1-0.dll"
            | "ext-ms-win-ntuser-window-l1-1-1.dll"
            | "ext-ms-win-ntuser-window-l1-1-2.dll"
            | "ext-ms-win-ntuser-window-l1-1-3.dll"
            | "ext-ms-win-ntuser-window-l1-1-4.dll"
            | "ext-ms-win-rtcore-ntuser-window-ext-l1-1-0.dll"
            | "ext-ms-win-rtcore-ntuser-window-l1-1-0.dll";
        PtInRect =>
            "api-ms-win-ntuser-rectangle-l1-1-0.dll"
            | "ext-ms-win-ntuser-rectangle-ext-l1-1-0.dll";
        GetSystemMetrics =>
            "api-ms-win-ntuser-sysparams-l1-1-0.dll"
            | "ext-ms-win-ntuser-sysparams-ext-l1-1-0.dll"
            | "ext-ms-win-rtcore-ntuser-sysparams-l1-1-0.dll";
        GetSystemMetricsForDpi =>
            "ext-ms-win-ntuser-private-l1-3-1.dll"
            | "ext-ms-win-ntuser-private-l1-3-2.dll"
            | "ext-ms-win-ntuser-private-l1-3-3.dll"
            | "ext-ms-win-ntuser-private-l1-4-0.dll"
            | "ext-ms-win-ntuser-private-l1-5-0.dll"
            | "ext-ms-win-ntuser-private-l1-6-0.dll";
        GetPointerDevices =>
            "api-ms-win-rtcore-ntuser-wmpointer-l1-1-0.dll"
            | "api-ms-win-rtcore-ntuser-wmpointer-l1-2-0.dll"
            | "ext-ms-win-rtcore-ntuser-wmpointer-l1-1-0.dll";
        GetRawInputDeviceList =>
            "ext-ms-win-ntuser-rawinput-l1-1-0.dll"
            | "ext-ms-win-ntuser-rawinput-l1-2-0.dll"
            | "ext-ms-win-rtcore-ntuser-rawinput-l1-1-0.dll"
            | "ext-ms-win-rtcore-ntuser-rawinput-l1-2-0.dll";
        GetCaretBlinkTime => "ext-ms-win-ntuser-caret-l1-1-0.dll";
        SetCursor =>
            "ext-ms-win-ntuser-gui-l1-1-0.dll"
            | "ext-ms-win-ntuser-gui-l1-2-0.dll"
            | "ext-ms-win-rtcore-ntuser-cursor-l1-1-0.dll";
        GetPhysicalCursorPos => "ext-ms-win-ntuser-gui-l1-3-0.dll";
        MapVirtualKeyW =>
            "ext-ms-win-ntuser-keyboard-l1-1-0.dll"
            | "ext-ms-win-ntuser-keyboard-l1-1-1.dll"
            | "ext-ms-win-ntuser-keyboard-l1-2-0.dll"
            | "ext-ms-win-ntuser-keyboard-l1-3-0.dll";
        GetSystemMenu =>
            "ext-ms-win-ntuser-menu-l1-1-0.dll"
            | "ext-ms-win-ntuser-menu-l1-1-1.dll"
            | "ext-ms-win-ntuser-menu-l1-1-2.dll";
        SetCapture => "ext-ms-win-ntuser-mouse-l1-1-0.dll";
        RegisterWindowMessageW =>
            "api-ms-win-ntuser-ie-message-l1-1-0.dll"
            | "ext-ms-win-ntuser-message-l1-1-0.dll"
            | "ext-ms-win-ntuser-message-l1-1-1.dll"
            | "ext-ms-win-rtcore-ntuser-message-l1-1-0.dll";
        RegisterWindowMessageA => "ext-ms-win-rtcore-ntuser-message-ansi-l1-1-0.dll";
        RegisterClipboardFormatW =>
            "api-ms-win-rtcore-ntuser-clipboard-l1-1-0.dll"
            | "ext-ms-win-ntuser-misc-l1-1-0.dll"
            | "ext-ms-win-ntuser-misc-l1-2-0.dll"
            | "ext-ms-win-ntuser-misc-l1-3-0.dll"
            | "ext-ms-win-ntuser-misc-l1-5-0.dll"
            | "ext-ms-win-ntuser-misc-l1-5-1.dll"
            | "ext-ms-win-ntuser-misc-l1-6-0.dll"
            | "ext-ms-win-ntuser-misc-l1-7-0.dll";
        MsgWaitForMultipleObjectsEx =>
            "api-ms-win-rtcore-ntuser-synch-l1-1-0.dll"
            | "ext-ms-win-ntuser-synch-l1-1-0.dll"
            | "ext-ms-win-rtcore-ntuser-synch-ext-l1-1-0.dll";
        RegisterClassW =>
            "ext-ms-win-ntuser-windowclass-l1-1-0.dll"
            | "ext-ms-win-ntuser-windowclass-l1-1-1.dll";
        RegisterClassA => "ext-ms-win-rtcore-ntuser-window-ansi-l1-1-0.dll";
        GetUserObjectInformationA => "ext-ms-win-ntuser-windowstation-ansi-l1-1-0.dll";
        GetProcessWindowStation =>
            "ext-ms-win-ntuser-windowstation-l1-1-0.dll"
            | "ext-ms-win-ntuser-windowstation-l1-1-1.dll";
        SetProcessDPIAware =>
            "ext-ms-win-rtcore-ntuser-dpi-l1-1-0.dll"
            | "ext-ms-win-rtcore-ntuser-dpi-l1-2-0.dll";
        GetSysColor => "ext-ms-win-rtcore-ntuser-syscolors-l1-1-0.dll";
    }
}

#[cfg(test)]
mod tests;
