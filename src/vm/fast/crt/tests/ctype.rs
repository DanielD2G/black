use crate::{pe::IMPORTS, win::load::Load};

const ISSPACE: &str = "api-ms-win-crt-string-l1-1-0.dll!isspace";

// Two independent call sites share one IAT slot. Each visits every byte
// once per 256 iterations, including vertical tab and non-ASCII input.
fn space_loop(iterations: u64, counted: bool) -> crate::vm::Vm<'static> {
    let mut vm = crate::tests::vm(&[
        0x0f, 0xb6, 0xcb, // movzx ecx, bl
        0xff, 0x15, 119, 0, 0, 0, // call [rip+119]
        0x01, 0xc7, // add edi, eax
        0x0f, 0xb6, 0xcb, // movzx ecx, bl
        0x83, 0xf1, 0x20, // xor ecx, 32
        0xff, 0x15, 105, 0, 0, 0, // call [rip+105]
        0x01, 0xc7, // add edi, eax
        0xff, 0xcb, 0x75, 0xe3, // dec ebx; jne loop
        0x89, 0xf8, 0xc3, // mov eax, edi; ret
    ]);
    vm.image.imports.insert(IMPORTS, ISSPACE.into());
    vm.image.put64(vm.image.entry + 128, IMPORTS).unwrap();
    vm.cpu.gpr[3] = iterations;
    vm.limit = 8 * iterations;
    vm.sys.load = counted.then(|| Box::new(Load::new()));
    vm
}

#[test]
#[ignore = "ARM64 x64 import benchmark, run with --ignored --nocapture"]
fn bench_isspace() {
    use std::time::Instant;
    const N: u64 = 1 << 19;
    for counted in [true, false] {
        let mut samples = [0; 7];
        for sample in &mut samples {
            let mut vm = space_loop(N, counted);
            let start = Instant::now();
            let result = vm.invoke(vm.image.entry);
            *sample = start.elapsed().as_nanos();
            assert_eq!(result, Ok(12 * (N / 256)));
            assert_eq!(vm.calls, 2 * N);
            if let Some(load) = &vm.sys.load {
                let [fast, dispatcher] = load.calls.imports[&(vm.image.tid, IMPORTS)];
                assert_eq!(fast + dispatcher, vm.calls);
                eprintln!("fast={fast} dispatcher={dispatcher}");
            }
        }
        samples.sort_unstable();
        eprintln!(
            "counted={counted} ns/call={:.2} samples_ns={samples:?}",
            samples[3] as f64 / (2 * N) as f64
        );
    }
}

#[test]
fn both_space_sites_chain_after_warmup() {
    let mut vm = space_loop(256, true);
    assert_eq!(vm.invoke(vm.image.entry), Ok(12));
    assert_eq!(vm.calls, 512);
    let [fast, dispatcher] = vm.sys.load.unwrap().calls.imports[&(vm.image.tid, IMPORTS)];
    assert_eq!(fast + dispatcher, 512);
    if super::enabled() {
        assert!(fast > 500, "fast={fast} dispatcher={dispatcher}");
    } else {
        assert_eq!(fast, 0);
    }
}

#[test]
fn byte_handlers_match_dispatch_and_preserve_declined_frames() {
    use super::{Cpu, enabled, redirected, resolve};
    use crate::win::{byte_classify, byte_import};

    for name in [
        "vcruntime140.dll!isspace",
        "api-ms-win-crt-private-l1-1-0.dll!isspace",
        "api-ms-win-crt-string-l1-1-0.dll!_o_isspace",
        "api-ms-win-crt-string-l1-1-0.dll!__toascii",
        "api-ms-win-crt-convert-l1-1-0.dll!isspace",
        "msvcrt.dll!_o_isspace",
        "ucrtbase.dll!_o_isascii",
        "ucrtbase.dll!isspace_l",
    ] {
        assert!(resolve(name).is_none(), "{name}");
    }
    for op in [
        "isspace",
        "isalpha",
        "isalnum",
        "isblank",
        "iscntrl",
        "isdigit",
        "isgraph",
        "islower",
        "isprint",
        "ispunct",
        "isupper",
        "isxdigit",
        "isascii",
        "__isascii",
        "_isctype",
        "__iscsym",
        "__iscsymf",
        "__toascii",
        "_tolower",
        "_toupper",
        "tolower",
        "toupper",
    ] {
        for name in [
            format!("msvcrt.dll!{op}"),
            format!("ucrtbase.dll!{op}"),
            format!("api-ms-win-crt-string-l1-1-0.dll!{op}"),
            format!("api-ms-win-crt-convert-l1-1-0.dll!{op}"),
            format!("api-ms-win-crt-private-l1-1-0.dll!_o_{op}"),
            format!("ucrtbase.dll!_o_{op}"),
        ] {
            let (dll, symbol) = byte_import(&name).unwrap();
            let handler = resolve(&name);
            assert!(redirected(&name).is_none(), "{name}");
            assert_eq!(
                handler.is_some(),
                enabled() && byte_classify(dll, symbol, 0, 0).is_some(),
                "{name}"
            );
            let Some(call) = handler else { continue };
            let mut expected = Cpu::default();
            expected.gpr[4] = 0x1234_5678;
            for arg in (0..=256).chain([0xffff_fffe, u64::MAX, 0xaaaa_aaaa_0000_000b]) {
                expected.gpr[0] = u64::MAX;
                expected.gpr[1] = arg;
                expected.gpr[2] = 0xffff_ffff_0000_00ac;
                let mut cpu = expected.clone();
                let value = byte_classify(dll, symbol, arg, expected.gpr[2]);
                assert_eq!(call(&mut cpu), u32::from(value.is_none()), "{name}({arg})");
                if let Some(value) = value {
                    expected.gpr[0] = value;
                }
                assert_eq!(cpu, expected, "{name}({arg})");
            }
        }
    }
}

#[test]
fn cached_case_conversion_replays_invalid_argument_in_dispatch() {
    let mut vm = crate::tests::vm(&[
        0x89, 0xd9, // mov ecx, ebx
        0xff, 0x15, 120, 0, 0, 0, // call [rip+120]
        0xff, 0xc3, 0xeb, 0xf4, // inc ebx; jmp loop
    ]);
    vm.image
        .imports
        .insert(IMPORTS, "ucrtbase.dll!_o_tolower".into());
    vm.image.put64(vm.image.entry + 128, IMPORTS).unwrap();
    vm.cpu.gpr[3] = 240;
    assert_eq!(
        vm.invoke(vm.image.entry),
        Err("invalid ctype argument".into())
    );
    assert_eq!(vm.cpu.gpr[0], 255);
    assert_eq!(vm.cpu.gpr[1], 256);
    assert_eq!(vm.cpu.gpr[4], vm.image.stack - 8);
    assert_eq!(vm.image.read64(vm.cpu.gpr[4]), Ok(vm.image.entry + 8));
}
