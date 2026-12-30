use crate::win::{Cpu, Image, System, api_set_host, paths, string, xinput::BlackPad};

struct Guest<'a> {
    sys: System,
    img: &'a mut Image,
}

impl Guest<'_> {
    fn call(&mut self, name: &str, args: &[u64]) -> u64 {
        let mut cpu = Cpu::default();
        let sp = self.img.stack - 256;
        cpu.gpr[4] = sp;
        for (i, &arg) in args.iter().enumerate() {
            if i < 4 {
                cpu.gpr[[1, 2, 8, 9][i]] = arg;
            } else {
                self.img.put64(sp + 8 * (i as u64 + 1), arg).unwrap();
            }
        }
        self.sys
            .call(name, &mut cpu, self.img, false, &[])
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        cpu.gpr[0]
    }

    fn text(&mut self, s: &str, wide: bool) -> u64 {
        let p = self.img.stack - 4096;
        paths::write(self.img, p, s, wide, s.len()).unwrap();
        p
    }

    fn presence(&mut self, contract: &str) -> u64 {
        let p = self.text(contract, true);
        let d = self.img.stack - 512;
        self.call("ntdll.dll!RtlInitUnicodeString", &[d, p]);
        self.img.put64(d + 16, u64::MAX).unwrap();
        assert_eq!(
            self.call(
                "ntdll.dll!ApiSetQueryApiSetPresenceEx",
                &[d, d + 16, d + 17]
            ),
            0
        );
        self.img.read64(d + 16).unwrap()
    }
}

#[test]
fn aliases_require_their_real_host() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut g = Guest {
        sys: System::new(&img),
        img: &mut img,
    };
    for &(dll, host, symbol) in super::CALLS {
        assert_eq!(api_set_host(dll), host, "{dll}");
        assert_eq!(g.presence(dll), 0xffff_ffff_ffff_0101, "{dll}");
        let module = g.sys.module(host).unwrap();
        let p = g.text(
            &dll.strip_suffix(".dll").unwrap().to_ascii_uppercase(),
            true,
        );
        assert_eq!(g.call("kernel32.dll!LoadLibraryW", &[p]), module, "{dll}");
        let p = g.text(symbol, false);
        let addr = g.call("kernel32.dll!GetProcAddress", &[module, p]);
        assert_eq!(
            &*g.sys.functions[&addr],
            format!("{host}!{symbol}"),
            "{dll}"
        );
        let (name, handle) = g.sys.modules.remove_entry(host).unwrap();
        assert_eq!(g.presence(dll), 0xffff_ffff_ffff_0001, "{dll}");
        assert_eq!(g.sys.module(dll), None, "{dll}");
        g.sys.modules.insert(name, handle);
    }
}

#[test]
fn crt_contracts_load_as_distinct_modules() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut g = Guest {
        sys: System::new(&img),
        img: &mut img,
    };
    let mut handles = std::collections::BTreeSet::new();
    for name in super::super::CRT {
        assert_eq!(g.presence(name), 0xffff_ffff_ffff_0101, "{name}");
        let p = g.text(name, false);
        let module = g.call("kernel32.dll!LoadLibraryA", &[p]);
        assert_ne!(module, 0, "{name}");
        assert!(handles.insert(module), "{name}");
        assert_eq!(Some(module), g.sys.module(name));
    }
}

#[test]
fn missing_contracts_do_not_borrow_a_loaded_host() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut g = Guest {
        sys: System::new(&img),
        img: &mut img,
    };
    for name in [
        "api-ms-win-core-largeinteger-l1-1-1.dll",
        "api-ms-win-crt-process-l1-1-1.dll",
        "api-ms-win-mm-joystick-l1-1-0.dll",
        "api-ms-win-dwmapi-l1-1-0.dll",
        "ext-ms-win-ntuser-dialogbox-l1-1-0.dll",
        "ext-ms-win-ntuser-window-l1-1-5.dll",
        "ext-ms-win-gdi-draw-l1-1-01.dll",
        "ext-ms-win-gdi-unknown-l1-1-0.dll",
        "ext-ms-win-rtcore-ntuser-draw-l1-1-0.dll",
        "ext-ms-win-com-ole32-l1-1-0.dll",
        "ext-ms-win-com-ole32-l1-4-0.dll",
        "ext-ms-win-gaming-xinput-l1-1-1.dll",
        "ext-ms-win-setupapi-inf-l1-1-1.dll",
    ] {
        assert_eq!(api_set_host(name), name);
        assert_eq!(g.presence(name), 0xffff_ffff_ffff_0000, "{name}");
        assert_eq!(g.sys.module(name), None, "{name}");
        let p = g.text(name, false);
        assert_eq!(g.call("kernel32.dll!LoadLibraryA", &[p]), 0, "{name}");
        assert_eq!(g.call("kernel32.dll!GetLastError", &[]), 126);
    }
}

#[test]
fn static_alias_imports_execute_the_inventory() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    for &(contract, _, symbol) in super::CALLS {
        let mut g = Guest {
            sys: System::new(&img),
            img: &mut img,
        };
        let import = format!("{contract}!{symbol}");
        g.exercise(&import, symbol);
    }
}

impl Guest<'_> {
    fn register(&mut self, import: &str, wide: bool) -> u64 {
        let class = self.img.stack - 1024;
        let name = self.text("ContractTest", wide);
        for i in 0..9 {
            self.img.put64(class + i * 8, 0).unwrap();
        }
        self.img.put64(class + 8, self.img.entry).unwrap();
        self.img.put64(class + 64, name).unwrap();
        self.call(import, &[class])
    }

    fn exercise(&mut self, name: &str, symbol: &str) {
        let out = self.img.stack - 2048;
        self.img.put64(out, 0).unwrap();
        match symbol {
            "FreeConsole" | "SetConsoleTitleW" | "GetConsoleWindow" => {
                assert_eq!(self.call("kernel32.dll!AllocConsole", &[]), 1);
                match symbol {
                    "FreeConsole" => {
                        assert_eq!(self.call(name, &[]), 1);
                        assert_eq!(self.call("kernel32.dll!GetConsoleCP", &[]), 0);
                    }
                    "SetConsoleTitleW" => {
                        let text = self.text("Black", true);
                        assert_eq!(self.call(name, &[text]), 1);
                        assert_eq!(self.call("kernel32.dll!GetConsoleTitleW", &[out, 64]), 5);
                        assert_eq!(string(self.img, out, true).unwrap(), "Black");
                    }
                    _ => {
                        self.call("kernel32.dll!SetLastError", &[0]);
                        assert_eq!(self.call(name, &[]), 0);
                        assert_eq!(self.call("kernel32.dll!GetLastError", &[]), 0);
                        self.call("kernel32.dll!FreeConsole", &[]);
                        assert_eq!(self.call(name, &[]), 0);
                        assert_eq!(self.call("kernel32.dll!GetLastError", &[]), 6);
                    }
                }
            }
            "MulDiv" => assert_eq!(self.call(name, &[7, 5, 2]), 18),
            "CompareStringA" => {
                let p = self.text("abAB", false);
                assert_eq!(self.call(name, &[0x409, 1, p, 2, p + 2, 2]), 2);
            }
            "GlobalAlloc" => {
                let h = self.call(name, &[0, 128]);
                assert_ne!(h, 0);
                assert!(self.call("kernel32.dll!GlobalSize", &[h]) >= 128);
                assert_eq!(self.call("kernel32.dll!GlobalFree", &[h]), 0);
            }
            "CreatePipe" => {
                assert_eq!(self.call(name, &[out, out + 8, 0, 0]), 1);
                let (r, w) = (
                    self.img.read64(out).unwrap(),
                    self.img.read64(out + 8).unwrap(),
                );
                assert_ne!(r, w);
                assert_eq!(self.call("kernel32.dll!CloseHandle", &[r]), 1);
                assert_eq!(self.call("kernel32.dll!CloseHandle", &[w]), 1);
            }
            "K32GetModuleBaseNameW" | "GetModuleBaseNameW" => {
                let module = self.sys.module("kernel32.dll").unwrap();
                assert_eq!(self.call(name, &[u64::MAX, module, out, 64]), 12);
                assert_eq!(string(self.img, out, true).unwrap(), "kernel32.dll");
            }
            "RoSetErrorReportingFlags" => {
                assert_eq!(self.call(name, &[1]), 0);
                assert_eq!(
                    self.call("kernelbase.dll!RoGetErrorReportingFlags", &[out]),
                    0
                );
                assert_eq!(self.img.read64(out), Ok(1));
            }
            "GetCurrentProcessId" => assert_eq!(self.call(name, &[]), std::process::id() as u64),
            "QueryInterruptTime" | "QueryUnbiasedInterruptTime" => {
                let before = self.sys.counter() / 100;
                self.call(name, &[out]);
                let after = self.sys.counter() / 100;
                assert!((before..=after).contains(&self.img.read64(out).unwrap()));
            }
            "SetDllDirectoryA" => {
                let dir = self.text(r"C:\Windows", false);
                assert_eq!(self.call(name, &[dir]), 1);
                assert_eq!(self.call("kernel32.dll!GetDllDirectoryA", &[64, out]), 10);
                assert_eq!(string(self.img, out, false).unwrap(), r"C:\Windows");
            }
            "GetActiveProcessorCount" => assert!(self.call(name, &[0]) > 0),
            "EncodePointer" => {
                let encoded = self.call(name, &[out]);
                assert_eq!(self.call("kernel32.dll!DecodePointer", &[encoded]), out);
            }
            "strlen" => {
                let s = self.text("Black", false);
                assert_eq!(self.call(name, &[s]), 5);
            }
            "_time64" => {
                let seconds = self.call(name, &[out]);
                assert!(seconds > 0);
                assert_eq!(self.img.read64(out), Ok(seconds));
            }
            "RegOpenKeyExW" => {
                assert_eq!(self.call(name, &[0x80000001, 0, 0, 1, out]), 0);
                let key = self.img.read64(out).unwrap();
                assert_ne!(key, 0);
                assert_eq!(self.call("advapi32.dll!RegCloseKey", &[key]), 0);
            }
            "OpenProcessToken" => {
                assert_eq!(self.call(name, &[u64::MAX, 8, out]), 1);
                let token = self.img.read64(out).unwrap();
                assert_eq!(self.call("kernel32.dll!CloseHandle", &[token]), 1);
            }
            "ConvertStringSecurityDescriptorToSecurityDescriptorW" => {
                let s = self.text("D:(A;;GR;;;WD)", true);
                assert_eq!(self.call(name, &[s, 1, out, 0]), 1);
                let d = self.img.read64(out).unwrap();
                assert_eq!(self.img.read64(d).unwrap() as u32, 0x8004_0001);
            }
            "GetSidSubAuthority" => {
                self.img.put64(out, 0x0500_0000_0000_0201).unwrap();
                self.img.put64(out + 8, 32 | (544 << 32)).unwrap();
                assert_eq!(self.call(name, &[out, 1]), out + 12);
            }
            "CoTaskMemAlloc" => {
                let p = self.call(name, &[32]);
                self.img.put64(p, 0x3456).unwrap();
                self.call("ole32.dll!CoTaskMemFree", &[p]);
            }
            "CoInitialize" => {
                assert_eq!(self.call(name, &[0]), 0);
                assert_eq!(self.call("ole32.dll!CoInitializeEx", &[0, 0]), 0x80010106);
                self.call("ole32.dll!CoUninitialize", &[]);
            }
            "PathRemoveFileSpecW" => {
                let p = self.text(r"C:\data\file.bin", true);
                assert_eq!(self.call(name, &[p]), 1);
                assert_eq!(string(self.img, p, true).unwrap(), r"C:\data");
            }
            "CommandLineToArgvW" => {
                let p = self.text(r#"black "a b""#, true);
                let argv = self.call(name, &[p, out]);
                assert_eq!(self.img.read64(out), Ok(2));
                let arg = self.img.read64(argv + 8).unwrap();
                assert_eq!(string(self.img, arg, true).unwrap(), "a b");
            }
            "SHCreateDirectoryExW" => {
                let dir = self.text(r"C:\Black\nested", true);
                assert_eq!(self.call(name, &[0, dir, 0]), 0);
                assert_eq!(self.call(name, &[0, dir, 0]), 183);
            }
            "SHGetFolderPathW" => {
                assert_eq!(self.call(name, &[0, 5, 0, 0, out]), 0);
                assert_eq!(
                    string(self.img, out, true).unwrap(),
                    r"C:\Users\Player\Documents"
                );
            }
            "VerQueryValueW" => {
                self.img.put64(out, 44 | (4 << 16)).unwrap();
                paths::write(self.img, out + 6, "VS_VERSION_INFO", true, 15).unwrap();
                let root = self.text(r"\", true);
                assert_eq!(self.call(name, &[out, root, out + 64, out + 72]), 1);
                assert_eq!(self.img.read64(out + 64), Ok(out + 40));
                assert_eq!(self.img.read64(out + 72).unwrap() as u32, 4);
            }
            "waveOutGetErrorTextW" => {
                assert_eq!(self.call(name, &[32, out, 64]), 0);
                assert_eq!(
                    string(self.img, out, true).unwrap(),
                    "Unsupported waveform format."
                );
            }
            "timeGetDevCaps" => {
                assert_eq!(self.call(name, &[out, 8]), 0);
                assert_eq!(self.img.read64(out), Ok(1 | 1000 << 32));
            }
            "DirectInput8Create" => {
                self.img.put64(out, 0x4da2_483a_bf79_8031).unwrap();
                self.img.put64(out + 8, 0x0097_36ed_645d_99aa).unwrap();
                assert_eq!(
                    self.call(name, &[self.img.base, 0x800, out, out + 16, 0]),
                    0
                );
                let object = self.img.read64(out + 16).unwrap();
                assert_ne!(self.img.read64(object).unwrap(), 0);
            }
            "XInputGetState" => {
                let mut v = crate::tests::vm(&[0x48, 0x89, 0xfa, 0xff, 0xe6]); // mov rdx,rdi; jmp rsi
                v.test_pad(
                    0,
                    BlackPad {
                        buttons: 0x1000,
                        ..Default::default()
                    },
                );
                v.image.imports.insert(crate::pe::IMPORTS, name.into());
                v.cpu.gpr[6] = crate::pe::IMPORTS;
                v.cpu.gpr[7] = v.image.stack - 256;
                assert_eq!(v.run(), Ok(0));
                assert_eq!(v.image.read64(v.image.stack - 252).unwrap() as u16, 0x1000);
            }
            "SetupDiGetClassDevsW" => {
                let list = self.call(name, &[0, 0, 0, 20]);
                assert_eq!(
                    self.call("setupapi.dll!SetupDiDestroyDeviceInfoList", &[list]),
                    1
                );
            }
            _ => self.desktop(name, symbol, out),
        }
    }

    fn desktop(&mut self, name: &str, symbol: &str, out: u64) {
        match symbol {
            "ImmGetContext" | "GetSystemMenu" => {
                let class = self.register("user32.dll!RegisterClassW", true);
                let hwnd = self.call(
                    "user32.dll!CreateWindowExW",
                    &[0, class, 0, 0x80000, 0, 0, 32, 32, 0, 0, 0, 0],
                );
                assert_ne!(hwnd, 0);
                assert_ne!(self.call(name, &[hwnd, 0]), 0);
            }
            "GetClientRect" | "DwmGetWindowAttribute" => {
                let desktop = self.call("user32.dll!GetDesktopWindow", &[]);
                if symbol == "GetClientRect" {
                    assert_eq!(self.call(name, &[desktop, out]), 1);
                } else {
                    assert_eq!(self.call(name, &[desktop, 9, out, 16]), 0);
                }
                assert_eq!(self.img.read64(out + 8), Ok(1920 | 1080 << 32));
            }
            "GetDC" | "GetWindowDC" => {
                let dc = self.call(name, &[0]);
                assert_ne!(dc, 0);
                assert_eq!(self.call("user32.dll!ReleaseDC", &[0, dc]), 1);
            }
            "CreateCompatibleDC" => {
                let dc = self.call(name, &[0]);
                assert_eq!(self.call("gdi32.dll!DeleteDC", &[dc]), 1);
            }
            "GetStockObject" => {
                let brush = self.call(name, &[0]);
                assert_eq!(self.call("gdi32.dll!GetObjectType", &[brush]), 2);
            }
            "GetDeviceCaps" | "GetStretchBltMode" | "SetTextColor" => {
                let dc = self.call("user32.dll!GetDC", &[0]);
                match symbol {
                    "GetDeviceCaps" => assert_eq!(self.call(name, &[dc, 88]), 96),
                    "GetStretchBltMode" => {
                        self.call("gdi32.dll!SetStretchBltMode", &[dc, 3]);
                        assert_eq!(self.call(name, &[dc]), 3);
                    }
                    _ => {
                        self.call(name, &[dc, 0x123456]);
                        assert_eq!(self.call("gdi32.dll!GetTextColor", &[dc]), 0x123456);
                    }
                }
            }
            "CreateSolidBrush" | "CreateRectRgn" => {
                let object = self.call(name, &[1, 2, 3, 4]);
                assert_eq!(self.call("gdi32.dll!DeleteObject", &[object]), 1);
            }
            "DeleteObject" => {
                let brush = self.call("gdi32.dll!CreateSolidBrush", &[0x112233]);
                assert_eq!(self.call(name, &[brush]), 1);
                assert_eq!(self.call(name, &[brush]), 0);
            }
            "PtInRect" => {
                self.img.put64(out + 8, 2 | 3 << 32).unwrap();
                assert_eq!(self.call(name, &[out, 1 | 2 << 32]), 1);
                assert_eq!(self.call(name, &[out, 2 | 2 << 32]), 0);
            }
            "GetSystemMetrics" | "GetSystemMetricsForDpi" => {
                assert_eq!(self.call(name, &[0, 96]), 1920);
                assert_eq!(self.call(name, &[1, 96]), 1080);
            }
            "GetPointerDevices" => {
                self.img.put64(out, u64::MAX).unwrap();
                assert_eq!(self.call(name, &[out, 0]), 1);
                assert_eq!(self.img.read64(out), Ok(0xffff_ffff_0000_0000));
            }
            "GetRawInputDeviceList" => {
                self.sys.update_pad(0, Some(BlackPad::default()));
                assert_eq!(self.call(name, &[0, out, 16]), 0);
                assert_eq!(self.img.read64(out), Ok(1));
            }
            "GetCaretBlinkTime" => assert_eq!(self.call(name, &[]), 530),
            "SetCursor" => {
                let cursor = self.call("user32.dll!LoadCursorW", &[0, 32512]);
                assert_ne!(cursor, 0);
                self.call(name, &[cursor]);
                assert_eq!(self.call("user32.dll!GetCursor", &[]), cursor);
            }
            "GetPhysicalCursorPos" => {
                self.call("user32.dll!SetCursorPos", &[20, 42]);
                assert_eq!(self.call(name, &[out]), 1);
                assert_eq!(self.img.read64(out), Ok(20 | 42 << 32));
            }
            "MapVirtualKeyW" => assert_eq!(self.call(name, &[0x41, 0]), 0x1e),
            "SetCapture" => {
                let desktop = self.call("user32.dll!GetDesktopWindow", &[]);
                assert_eq!(self.call(name, &[desktop]), 0);
                assert_eq!(self.call("user32.dll!GetCapture", &[]), desktop);
                assert_eq!(self.call("user32.dll!ReleaseCapture", &[]), 1);
            }
            "RegisterWindowMessageW" | "RegisterWindowMessageA" | "RegisterClipboardFormatW" => {
                let s = self.text("Black.Test", symbol.ends_with('W'));
                let id = self.call(name, &[s]);
                assert!((0xc000..=0xffff).contains(&id));
                assert_eq!(self.call(name, &[s]), id);
            }
            "MsgWaitForMultipleObjectsEx" => assert_eq!(self.call(name, &[0, 0, 0, 0xff, 0]), 258),
            "RegisterClassW" | "RegisterClassA" => {
                assert_ne!(self.register(name, symbol.ends_with('W')), 0);
            }
            "GetUserObjectInformationA" => {
                let h = self.call("user32.dll!GetProcessWindowStation", &[]);
                assert_eq!(self.call(name, &[h, 2, out, 32, 0]), 1);
                assert_eq!(string(self.img, out, false).unwrap(), "WinSta0");
            }
            "GetProcessWindowStation" => assert_ne!(self.call(name, &[]), 0),
            "SetProcessDPIAware" => {
                assert_eq!(self.call(name, &[]), 1);
                assert_eq!(self.call("user32.dll!IsProcessDPIAware", &[]), 1);
            }
            "GetSysColor" => assert_eq!(self.call(name, &[5]), 0xffffff),
            _ => panic!("missing call for {name}"),
        }
    }
}
