mod aliases;

// Several CRT operations are implemented on their contract but not on ucrtbase.
pub(super) const CRT: [&str; 14] = [
    "api-ms-win-crt-conio-l1-1-0.dll",
    "api-ms-win-crt-convert-l1-1-0.dll",
    "api-ms-win-crt-environment-l1-1-0.dll",
    "api-ms-win-crt-filesystem-l1-1-0.dll",
    "api-ms-win-crt-heap-l1-1-0.dll",
    "api-ms-win-crt-locale-l1-1-0.dll",
    "api-ms-win-crt-math-l1-1-0.dll",
    "api-ms-win-crt-private-l1-1-0.dll",
    "api-ms-win-crt-process-l1-1-0.dll",
    "api-ms-win-crt-runtime-l1-1-0.dll",
    "api-ms-win-crt-stdio-l1-1-0.dll",
    "api-ms-win-crt-string-l1-1-0.dll",
    "api-ms-win-crt-time-l1-1-0.dll",
    "api-ms-win-crt-utility-l1-1-0.dll",
];

#[inline]
pub(super) fn is_contract(dll: &str) -> bool {
    dll.starts_with("api-ms-") || dll.starts_with("ext-ms-")
}

#[inline]
pub(crate) fn api_set_host(dll: &str) -> &str {
    if is_contract(dll) && !dll.starts_with("api-ms-win-crt-") {
        redirect(dll).unwrap_or(dll)
    } else {
        dll
    }
}

pub(super) fn target(dll: &str) -> Option<&str> {
    if dll.starts_with("api-ms-win-crt-") {
        return CRT.contains(&dll).then_some(dll);
    }
    redirect(dll)
}

fn redirect(dll: &str) -> Option<&'static str> {
    let host = match dll {
        "api-ms-win-core-apiquery-l1-1-0.dll"
        | "api-ms-win-core-rtlsupport-l1-1-0.dll"
        | "api-ms-win-core-rtlsupport-l1-2-0.dll" => "ntdll.dll",
        "api-ms-win-core-winrt-l1-1-0.dll"
        | "api-ms-win-core-winrt-robuffer-l1-1-0.dll"
        | "api-ms-win-core-winrt-string-l1-1-0.dll"
        | "api-ms-win-core-winrt-string-l1-1-1.dll" => "combase.dll",
        "api-ms-win-core-com-l1-1-0.dll"
        | "api-ms-win-core-com-l1-1-1.dll"
        | "api-ms-win-core-com-l2-1-0.dll"
        | "api-ms-win-core-com-l2-1-1.dll" => "ole32.dll",
        "api-ms-win-core-version-l1-1-0.dll"
        | "api-ms-win-core-version-l1-1-1.dll"
        | "api-ms-win-core-versionansi-l1-1-0.dll" => "version.dll",
        "api-ms-win-core-commandlinetoargv-l1-1-0.dll" => "shell32.dll",
        "api-ms-win-core-registry-l1-1-0.dll"
        | "api-ms-win-core-registry-l2-1-0.dll"
        | "api-ms-win-core-registry-l2-2-0.dll"
        | "api-ms-win-core-registry-l2-3-0.dll"
        | "api-ms-win-eventing-provider-l1-1-0.dll"
        | "api-ms-win-security-base-l1-1-0.dll"
        | "api-ms-win-security-cryptoapi-l1-1-0.dll"
        | "api-ms-win-security-sddl-ansi-l1-1-0.dll"
        | "api-ms-win-security-sddl-l1-1-0.dll"
        | "api-ms-win-security-systemfunctions-l1-1-0.dll"
        | "api-ms-win-security-trustee-l1-1-0.dll"
        | "api-ms-win-security-trustee-l1-1-1.dll"
        | "ext-ms-win-advapi32-npusername-l1-1-0.dll"
        | "ext-ms-win-advapi32-registry-l1-1-0.dll" => "advapi32.dll",
        "api-ms-win-core-console-ansi-l2-1-0.dll"
        | "api-ms-win-core-file-ansi-l1-1-0.dll"
        | "api-ms-win-core-file-ansi-l2-1-0.dll"
        | "api-ms-win-core-io-l1-1-0.dll"
        | "api-ms-win-core-io-l1-1-1.dll"
        | "api-ms-win-core-job-l2-1-0.dll"
        | "api-ms-win-core-localization-ansi-l1-1-0.dll"
        | "api-ms-win-core-namedpipe-ansi-l1-1-0.dll"
        | "api-ms-win-core-processenvironment-ansi-l1-1-0.dll"
        | "api-ms-win-core-synch-ansi-l1-1-0.dll" => "kernel32.dll",
        "api-ms-win-appmodel-runtime-l1-1-0.dll"
        | "api-ms-win-appmodel-runtime-l1-1-1.dll"
        | "api-ms-win-appmodel-runtime-l1-1-2.dll"
        | "api-ms-win-core-apiquery-l2-1-0.dll"
        | "api-ms-win-core-console-l1-1-0.dll"
        | "api-ms-win-core-console-l2-1-0.dll"
        | "api-ms-win-core-datetime-l1-1-0.dll"
        | "api-ms-win-core-datetime-l1-1-1.dll"
        | "api-ms-win-core-debug-l1-1-0.dll"
        | "api-ms-win-core-debug-l1-1-1.dll"
        | "api-ms-win-core-errorhandling-l1-1-0.dll"
        | "api-ms-win-core-errorhandling-l1-1-1.dll"
        | "api-ms-win-core-errorhandling-l1-1-2.dll"
        | "api-ms-win-core-errorhandling-l1-1-3.dll"
        | "api-ms-win-core-fibers-l1-1-0.dll"
        | "api-ms-win-core-fibers-l1-1-1.dll"
        | "api-ms-win-core-fibers-l1-1-2.dll"
        | "api-ms-win-core-file-l1-1-0.dll"
        | "api-ms-win-core-file-l1-2-0.dll"
        | "api-ms-win-core-file-l1-2-1.dll"
        | "api-ms-win-core-file-l1-2-2.dll"
        | "api-ms-win-core-file-l2-1-0.dll"
        | "api-ms-win-core-file-l2-1-1.dll"
        | "api-ms-win-core-file-l2-1-2.dll"
        | "api-ms-win-core-handle-l1-1-0.dll"
        | "api-ms-win-core-heap-l1-1-0.dll"
        | "api-ms-win-core-heap-l1-2-0.dll"
        | "api-ms-win-core-heap-l2-1-0.dll"
        | "api-ms-win-core-interlocked-l1-1-0.dll"
        | "api-ms-win-core-job-l1-1-0.dll"
        | "api-ms-win-core-interlocked-l1-2-0.dll"
        | "api-ms-win-core-libraryloader-l1-1-0.dll"
        | "api-ms-win-core-libraryloader-l1-1-1.dll"
        | "api-ms-win-core-libraryloader-l1-2-0.dll"
        | "api-ms-win-core-libraryloader-l1-2-1.dll"
        | "api-ms-win-core-libraryloader-l1-2-2.dll"
        | "api-ms-win-core-libraryloader-l2-1-0.dll"
        | "api-ms-win-core-localization-l1-1-0.dll"
        | "api-ms-win-core-localization-l1-2-0.dll"
        | "api-ms-win-core-localization-l1-2-1.dll"
        | "api-ms-win-core-localization-l1-2-2.dll"
        | "api-ms-win-core-localization-l2-1-0.dll"
        | "api-ms-win-core-memory-l1-1-0.dll"
        | "api-ms-win-core-memory-l1-1-1.dll"
        | "api-ms-win-core-memory-l1-1-2.dll"
        | "api-ms-win-core-memory-l1-1-3.dll"
        | "api-ms-win-core-memory-l1-1-4.dll"
        | "api-ms-win-core-namedpipe-l1-1-0.dll"
        | "api-ms-win-core-path-l1-1-0.dll"
        | "api-ms-win-core-processenvironment-l1-1-0.dll"
        | "api-ms-win-core-processenvironment-l1-2-0.dll"
        | "api-ms-win-core-processthreads-l1-1-0.dll"
        | "api-ms-win-core-processthreads-l1-1-1.dll"
        | "api-ms-win-core-processthreads-l1-1-2.dll"
        | "api-ms-win-core-processthreads-l1-1-3.dll"
        | "api-ms-win-core-processtopology-l1-1-0.dll"
        | "api-ms-win-core-profile-l1-1-0.dll"
        | "api-ms-win-core-psapi-l1-1-0.dll"
        | "api-ms-win-core-psapi-ansi-l1-1-0.dll"
        | "api-ms-win-core-string-l1-1-0.dll"
        | "api-ms-win-core-string-l2-1-0.dll"
        | "api-ms-win-core-synch-l1-1-0.dll"
        | "api-ms-win-core-synch-l1-2-0.dll"
        | "api-ms-win-core-synch-l1-2-1.dll"
        | "api-ms-win-core-sysinfo-l1-1-0.dll"
        | "api-ms-win-core-sysinfo-l1-2-0.dll"
        | "api-ms-win-core-sysinfo-l1-2-1.dll"
        | "api-ms-win-core-sysinfo-l2-1-0.dll"
        | "api-ms-win-core-systemtopology-l1-1-0.dll"
        | "api-ms-win-core-threadpool-l1-1-0.dll"
        | "api-ms-win-core-threadpool-l1-2-0.dll"
        | "api-ms-win-core-timezone-l1-1-0.dll"
        | "ext-ms-win-kernel32-package-current-l1-1-0.dll" => "kernelbase.dll",
        _ => return aliases::redirect(dll),
    };
    Some(host)
}

#[cfg(test)]
mod tests {
    use crate::win::{Cpu, Image, System, paths, string};

    fn call(sys: &mut System, img: &mut Image, name: &str, args: [u64; 3]) -> u64 {
        let mut cpu = Cpu::default();
        cpu.gpr[4] = img.stack - 128;
        [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]] = args;
        sys.call(name, &mut cpu, img, false, &[]).unwrap();
        cpu.gpr[0]
    }

    #[test]
    fn load_and_invoke_by_contract_and_symbol() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let ptr = img.stack - 512;
        let size = ptr + 160;
        for (contract, host, symbol, args, expected) in [
            (
                "api-ms-win-core-fibers-l1-1-1",
                "kernelbase.dll",
                "FlsAlloc",
                [0; 3],
                1,
            ),
            (
                "api-ms-win-core-io-l1-1-1",
                "kernel32.dll",
                "CreateIoCompletionPort",
                [u64::MAX, 0, 0],
                0x5000,
            ),
            (
                "api-ms-win-core-winrt-string-l1-1-1",
                "combase.dll",
                "WindowsIsStringEmpty",
                [0; 3],
                1,
            ),
            (
                "api-ms-win-core-winrt-robuffer-l1-1-0",
                "combase.dll",
                "RoGetBufferMarshaler",
                [0; 3],
                0x80004003,
            ),
            (
                "ext-ms-win-kernel32-package-current-l1-1-0",
                "kernelbase.dll",
                "GetCurrentPackageId",
                [size, 0, 0],
                15700,
            ),
            (
                "api-ms-win-crt-convert-l1-1-0",
                "api-ms-win-crt-convert-l1-1-0.dll",
                "__toascii",
                [0xc1, 0, 0],
                65,
            ),
            (
                "ext-ms-win-advapi32-npusername-l1-1-0",
                "advapi32.dll",
                "GetUserNameW",
                [ptr, size, 0],
                1,
            ),
        ] {
            paths::write(
                &mut img,
                ptr,
                &contract.to_ascii_uppercase(),
                true,
                contract.len(),
            )
            .unwrap();
            let module = call(&mut sys, &mut img, "kernel32.dll!LoadLibraryW", [ptr, 0, 0]);
            assert_eq!(module, sys.module(host).unwrap());
            paths::write(&mut img, ptr, symbol, false, symbol.len()).unwrap();
            let addr = call(
                &mut sys,
                &mut img,
                "kernel32.dll!GetProcAddress",
                [module, ptr, 0],
            );
            let name = sys.functions[&addr].clone();
            assert_eq!(&*name, format!("{host}!{symbol}"));
            img.put64(size, 32).unwrap();
            assert_eq!(call(&mut sys, &mut img, &name, args), expected);
        }
        assert_eq!(img.read64(size), Ok(7));
        assert_eq!(string(&img, ptr, true).unwrap(), "Player");
    }

    #[test]
    fn earlier_revisions_use_the_same_handlers_as_their_current_contracts() {
        let img = crate::tests::vm(&[0xc3]).image;
        let sys = System::new(&img);
        for (family, revision) in [
            ("fibers-l1-1", 2),
            ("file-l1-2", 2),
            ("file-l2-1", 2),
            ("libraryloader-l1-2", 2),
            ("memory-l1-1", 4),
            ("processthreads-l1-1", 3),
            ("synch-l1-2", 1),
            ("winrt-string-l1-1", 1),
        ] {
            let name = |n| format!("api-ms-win-core-{family}-{n}.dll");
            let handle = sys.module(&name(revision)).unwrap();
            for patch in 0..revision {
                assert_eq!(sys.module(&name(patch)), Some(handle));
            }
            assert_eq!(sys.module(&name(revision + 1)), None);
        }
        assert_eq!(sys.module("api-ms-win-crt-private-l1-1-1.dll"), None);
    }

    #[test]
    fn static_imports_reach_the_vm_and_reject_unrecognized_contracts() {
        let invoke = |name: &str| {
            let mut vm = crate::tests::vm(&[0xc3]);
            vm.image.entry = crate::pe::IMPORTS;
            vm.image.imports.insert(vm.image.entry, name.into());
            vm.run()
        };
        assert_ne!(
            invoke("api-ms-win-core-threadpool-l1-1-0.dll!CreateThreadpool").unwrap(),
            0
        );
        assert_eq!(invoke("api-ms-win-core-fibers-l1-1-0.dll!FlsAlloc"), Ok(1));
        for name in [
            "api-ms-win-core-absent-l1-1-0.dll",
            "api-ms-win-core-fibers-l1-1-9.dll",
            "api-ms-win-core-fibers-l1-1-0.dll.tmp",
            "api-ms-win-core-fibers-l1-1-0",
            "ext-ms-win-advapi32-missing-l1-1-0.dll",
        ] {
            assert_eq!(super::api_set_host(name), name);
            assert_eq!(invoke(&format!("{name}!FlsAlloc")), Ok(0));
        }
    }
}
