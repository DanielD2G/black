use super::*;
use crate::pe::IMPORTS;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) const FRONT: u64 = 0x180000000;
pub(super) const MIDDLE: u64 = FRONT + 0x10000;
const LEAF: u64 = FRONT + 0x20000;
pub(super) const IAT: u64 = 0x1150;
pub(super) const VALUE: u64 = 0x1020;
pub(super) const ATTACHES: u64 = 0x1030;

pub(super) fn put(file: &mut [u8], at: usize, value: u32) {
    file[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

pub(super) fn text(file: &mut [u8], at: usize, value: &str) {
    file[at..at + value.len()].copy_from_slice(value.as_bytes());
    file[at + value.len()] = 0;
}

fn exports(file: &mut [u8], forward: &str) {
    put(file, 0x98 + 112, 0x1040);
    put(file, 0x98 + 116, 0xc0);
    for (i, v) in [7, 2, 2, 0x1070, 0x1078, 0x1080].into_iter().enumerate() {
        put(file, 0x250 + 4 * i, v);
    }
    put(file, 0x270, 0x1098);
    put(file, 0x274, VALUE as u32);
    put(file, 0x278, 0x1088);
    put(file, 0x27c, 0x1090);
    put(file, 0x280, 1 << 16);
    text(file, 0x288, "Probe");
    text(file, 0x290, "Value");
    text(file, 0x298, forward);
}

pub(super) fn dll(base: u64, forward: &str) -> Vec<u8> {
    // DllMain records each attach. The independent Value export returns 42.
    let mut file = crate::tests::pe(&[0xfe, 0x81, 0x30, 0x10, 0, 0, 0xb8, 1, 0, 0, 0, 0xc3]);
    file[0x97] |= 0x20;
    file[0xb0..0xb8].copy_from_slice(&base.to_le_bytes());
    file[0x220..0x226].copy_from_slice(&[0xb8, 42, 0, 0, 0, 0xc3]);
    exports(&mut file, forward);
    file
}

pub(super) fn program(dynamic: bool) -> Vec<u8> {
    // jmp qword ptr [rip + IAT - 0x1006]
    let mut file = crate::tests::pe(&[0xff, 0x25, 0x4a, 1, 0, 0]);
    put(&mut file, 0x98 + 120, 0x1100);
    put(&mut file, 0x98 + 124, 40);
    put(&mut file, 0x300, 0x1130);
    put(&mut file, 0x30c, 0x1170);
    put(&mut file, 0x310, IAT as u32);
    put(&mut file, 0x330, 0x1190);
    if dynamic {
        text(&mut file, 0x370, "KERNEL32.dll");
        text(&mut file, 0x392, "LoadLibraryA");
        put(&mut file, 0x338, 0x11b0);
        text(&mut file, 0x3b2, "GetProcAddress");
    } else {
        text(&mut file, 0x370, "FRONT.dll");
        text(&mut file, 0x392, "Probe");
        file[0x338..0x340].copy_from_slice(&(1u64 << 63 | 7).to_le_bytes());
    }
    file
}

pub(super) struct Fixture(pub(super) PathBuf);

impl Fixture {
    pub(super) fn new(exe: &[u8], files: &[(&str, Vec<u8>)]) -> (Self, Vm<'static>) {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        // android-unit runs the cross-compiled tests in a private temporary directory.
        #[cfg(target_os = "android")]
        let parent = std::env::current_dir().unwrap().join("dll-fixtures");
        #[cfg(not(target_os = "android"))]
        let parent = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target/dll-fixtures");
        fs::create_dir_all(&parent).unwrap();
        let root = parent.join(format!(
            "{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let fixture = Self(root);
        fs::write(fixture.0.join("fixture.exe"), exe).unwrap();
        for (name, file) in files {
            let path = fixture.0.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, file).unwrap();
        }
        let mut vm = Vm::new(Image::parse(exe).unwrap());
        vm.limit = 2000;
        vm.sys.mount_dll_fixture(&fixture.0);
        vm.table.sync(&vm.image);
        (fixture, vm)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

pub(super) fn argument(vm: &mut Vm, s: &str) -> u64 {
    let address = vm.image.stack - 512;
    let offset = vm.image.writable(address, s.len() + 1).unwrap();
    text(&mut vm.image.mem[offset..], 0, s);
    address
}

pub(super) fn load(vm: &mut Vm, name: &str) -> u64 {
    vm.cpu.gpr[1] = argument(vm, name);
    vm.invoke(IMPORTS).unwrap()
}

pub(super) fn lookup(vm: &mut Vm, base: u64, symbol: &str) -> u64 {
    vm.cpu.gpr[1] = base;
    vm.cpu.gpr[2] = if let Some(n) = symbol.strip_prefix('#') {
        n.parse().unwrap()
    } else {
        argument(vm, symbol)
    };
    vm.invoke(IMPORTS + 16).unwrap()
}

fn chain() -> [(&'static str, Vec<u8>); 3] {
    [
        ("Front.dll", dll(FRONT, "mIdDLe.DLL.#7")),
        ("middle.dll", dll(MIDDLE, "LEAF.Probe")),
        ("leaf.dll", dll(LEAF, "leaf.#8")),
    ]
}

#[test]
fn explicit_lookup_loads_a_chain_by_name_and_ordinal_once() {
    let (_files, mut vm) = Fixture::new(&program(true), &chain());
    assert_eq!(load(&mut vm, "front"), FRONT);
    assert_eq!(vm.sys.libraries.entries.len(), 1);
    for symbol in ["Probe", "#7"] {
        let target = lookup(&mut vm, FRONT, symbol);
        assert_eq!(target, LEAF + VALUE);
        assert_eq!(vm.invoke(target), Ok(42));
    }
    assert_eq!(lookup(&mut vm, FRONT, "probe"), 0);
    assert_eq!(vm.image.read64(vm.image.teb + 0x68).unwrap() as u32, 127);
    assert_eq!(vm.sys.libraries.entries.len(), 3);
    for base in [FRONT, MIDDLE, LEAF] {
        assert_eq!(vm.image.read64(base + ATTACHES), Ok(1));
    }
    free(&mut vm, FRONT);
    assert!(vm.image.windows.is_empty());
}

pub(super) fn free(vm: &mut Vm, base: u64) {
    assert_eq!(vm.sys.free_library(&mut vm.image, base), Ok(1));
    if let Some(request) = vm.sys.libraries.pending.take() {
        assert_eq!(vm.finish_library(request), Ok(false));
    }
}

#[test]
fn a_loaded_target_remains_live_until_the_forwarding_owner_is_freed() {
    let (_files, mut vm) = Fixture::new(&program(true), &chain());
    assert_eq!(load(&mut vm, "leaf.dll"), LEAF);
    assert_eq!(load(&mut vm, "middle.dll"), MIDDLE);
    assert_eq!(load(&mut vm, "front.dll"), FRONT);
    let target = lookup(&mut vm, FRONT, "Probe");
    assert_eq!(lookup(&mut vm, FRONT, "#7"), target);
    free(&mut vm, LEAF);
    free(&mut vm, MIDDLE);
    assert_eq!(vm.invoke(target), Ok(42));
    assert_eq!(lookup(&mut vm, FRONT, "#7"), target);
    free(&mut vm, FRONT);
    assert!(vm.image.windows.is_empty());
}

#[test]
fn attach_failure_retires_staged_libraries_and_does_not_return_an_address() {
    let mut files = chain();
    files[1].1[0x200..0x203].copy_from_slice(&[0x31, 0xc0, 0xc3]);
    let (_files, mut vm) = Fixture::new(&program(true), &files);
    assert_eq!(load(&mut vm, "front.dll"), FRONT);
    assert_eq!(lookup(&mut vm, FRONT, "Probe"), 0);
    assert_eq!(vm.image.read64(vm.image.teb + 0x68).unwrap() as u32, 1114);
    assert!(
        vm.image
            .windows
            .iter()
            .all(|w| (FRONT..FRONT + 8192).contains(&w.start))
    );
    assert!(vm.image.code(FRONT + VALUE).is_ok());
    assert!(vm.image.code(LEAF + VALUE).is_err());
    assert_eq!(lookup(&mut vm, FRONT, "Value"), FRONT + VALUE);
}

#[test]
fn static_chain_relocates_colliding_modules_and_attaches_the_leaf_first() {
    let mut files = chain();
    for (_, file) in &mut files[1..] {
        file[0xb0..0xb8].copy_from_slice(&FRONT.to_le_bytes());
        put(file, 0x98 + 112 + 40, 0x11d0);
        put(file, 0x98 + 116 + 40, 8);
        put(file, 0x3d0, 0x1000);
        put(file, 0x3d4, 8);
    }
    // The middle DllMain rejects attachment until the relocated leaf has run.
    let code = &mut files[1].1[0x200..0x20e];
    code[..2].copy_from_slice(&[0x48, 0xb8]);
    code[2..10].copy_from_slice(&(LEAF + ATTACHES).to_le_bytes());
    code[10..].copy_from_slice(&[0x0f, 0xb6, 0x00, 0xc3]);
    let (_files, mut vm) = Fixture::new(&program(false), &files);
    assert_eq!(vm.invoke(vm.image.entry), Ok(42));
    assert_eq!(vm.image.read64(vm.image.base + IAT), Ok(LEAF + VALUE));
}

#[test]
fn static_import_patches_named_and_ordinal_slots_and_copied_pointers() {
    let (_files, mut vm) = Fixture::new(&program(false), &chain());
    let entry = vm.image.entry;
    assert_eq!(vm.invoke(IMPORTS + 16), Ok(42));
    for i in [0, 1] {
        assert_eq!(
            vm.image.read64(vm.image.base + IAT + i * 8),
            Ok(LEAF + VALUE)
        );
        assert_eq!(vm.invoke(IMPORTS + i * 16), Ok(42));
    }
    assert_eq!(vm.invoke(entry), Ok(42));
    assert!(vm.sys.libraries.entries.iter().all(|e| e.initialized));
}

#[test]
fn a_forwarder_loaded_before_its_target_binds_the_existing_static_import() {
    let mut files = chain();
    for (_, dll) in &mut files[1..] {
        let imports = program(true);
        dll[0x98 + 120..0x98 + 128].copy_from_slice(&imports[0x98 + 120..0x98 + 128]);
        dll[0x300..].copy_from_slice(&imports[0x300..]);
    }
    let (_files, mut vm) = Fixture::new(&program(false), &files);
    vm.cpu.gpr[1] = argument(&mut vm, "front");
    vm.cpu.gpr[4] = vm.image.stack;
    vm.sys
        .call(
            "kernel32.dll!LoadLibraryA",
            &mut vm.cpu,
            &mut vm.image,
            false,
            &[],
        )
        .unwrap();
    let request = vm.sys.libraries.pending.take().unwrap();
    assert_eq!(vm.finish_library(request), Ok(false));
    assert_eq!(vm.image.read64(vm.image.base + IAT), Ok(IMPORTS));
    assert_eq!(vm.invoke(vm.image.entry), Ok(42));
    assert_eq!(vm.image.read64(vm.image.base + IAT), Ok(LEAF + VALUE));
    assert_eq!(vm.image.read64(MIDDLE + IAT), Ok(IMPORTS + 32));
    assert_eq!(vm.image.read64(LEAF + IAT), Ok(IMPORTS + 64));
}

#[test]
fn cycles_do_not_publish_dependencies_or_patch_the_iat() {
    let files = [
        ("front.dll", dll(FRONT, "middle.#7")),
        ("middle.dll", dll(MIDDLE, "FrOnT.Probe")),
    ];
    let (_files, mut vm) = Fixture::new(&program(true), &files);
    assert_eq!(load(&mut vm, "front"), FRONT);
    for symbol in ["Probe", "#7"] {
        assert_eq!(lookup(&mut vm, FRONT, symbol), 0);
        assert_eq!(vm.image.read64(vm.image.teb + 0x68).unwrap() as u32, 127);
        assert_eq!(vm.sys.libraries.entries.len(), 1);
        assert!(
            vm.image
                .windows
                .iter()
                .all(|w| (FRONT..FRONT + 8192).contains(&w.start))
        );
        assert!(vm.image.code(FRONT + VALUE).is_ok());
    }
    assert_eq!(lookup(&mut vm, FRONT, "Value"), FRONT + VALUE);
    let (_files, mut vm) = Fixture::new(&program(false), &files);
    assert_eq!(vm.invoke(vm.image.entry), Ok(0));
    assert_eq!(vm.image.read64(vm.image.teb + 0x68).unwrap() as u32, 127);
    assert!(vm.sys.libraries.entries.is_empty());
    assert_eq!(vm.image.read64(vm.image.base + IAT), Ok(IMPORTS));
}

#[test]
fn forwarded_services_use_black_dispatch_and_api_sets() {
    let files = [(
        "front.dll",
        dll(
            FRONT,
            "api-ms-win-core-processthreads-l1-1-0.GetCurrentThreadId",
        ),
    )];
    let (_files, mut vm) = Fixture::new(&program(false), &files);
    assert_eq!(vm.invoke(vm.image.entry), Ok(1));
    let target = vm.image.read64(vm.image.base + IAT).unwrap();
    assert_eq!(
        vm.sys.functions[&target].as_ref(),
        "kernelbase.dll!GetCurrentThreadId"
    );
    assert_eq!(vm.invoke(IMPORTS + 16), Ok(1));

    let mut exe = program(true);
    exports(&mut exe, "XINPUT1_4.#002");
    let (_files, mut vm) = Fixture::new(&exe, &[]);
    let base = vm.image.base;
    let target = lookup(&mut vm, base, "#7");
    assert_eq!(vm.sys.functions[&target].as_ref(), "xinput1_4.dll!#2");
    vm.cpu.gpr[1] = 0;
    vm.cpu.gpr[2] = vm.image.stack - 128;
    assert_eq!(vm.invoke(target), Ok(1167));

    let mut exe = program(true);
    exports(&mut exe, "kernel32.GetProcAddress");
    let (_files, mut vm) = Fixture::new(&exe, &[]);
    assert_eq!(lookup(&mut vm, 0, "Probe"), IMPORTS + 16);
    assert!(vm.sys.functions.is_empty());
}

#[test]
fn missing_malformed_and_unterminated_forwarders_fail_lookup() {
    for target in [
        "missing.Probe",
        "XInput1_4.NoSuchSymbol",
        "kernel32.#65536",
        "kernel32.#-7",
        "kernel32.",
        ".Probe",
        "invalid",
        "../kernel32.GetCurrentThreadId",
        "fixture.exe.#7",
    ] {
        let mut exe = program(true);
        exports(&mut exe, target);
        let (_files, mut vm) = Fixture::new(&exe, &[]);
        assert_eq!(lookup(&mut vm, 0, "Probe"), 0, "{target}");
        assert_eq!(vm.image.read64(vm.image.teb + 0x68).unwrap() as u32, 127);
        assert!(vm.sys.functions.is_empty());
    }
    let mut exe = program(true);
    let target = "kernel32.GetCurrentThreadId";
    exports(&mut exe, target);
    put(&mut exe, 0x98 + 116, 0x58 + target.len() as u32);
    let (_files, mut vm) = Fixture::new(&exe, &[]);
    assert_eq!(lookup(&mut vm, 0, "Probe"), 0);
}

#[test]
fn only_a_dll_of_the_same_machine_loads_whatever_its_extension() {
    let mut other = dll(MIDDLE, "leaf.Probe");
    let pe = u32::from_le_bytes(other[60..64].try_into().unwrap()) as usize;
    other[pe + 4..pe + 6].copy_from_slice(&0x14cu16.to_le_bytes());
    let files = [
        ("front.hdll", dll(FRONT, "leaf.Probe")),
        ("text.dat", b"no library".to_vec()),
        ("short.dll", b"MZ".to_vec()),
        ("empty.dll", vec![]),
        ("program.bin", program(true)),
        ("other.dll", other),
        ("folder.dll/file", vec![1]),
    ];
    let (_files, mut vm) = Fixture::new(&program(true), &files);
    for name in [
        "text.dat",
        "short.dll",
        "empty.dll",
        "program.bin",
        "other.dll",
        "folder.dll",
    ] {
        assert_eq!(load(&mut vm, name), 0, "{name}");
        assert_eq!(vm.image.read64(vm.image.teb + 0x68).unwrap() as u32, 126);
        assert!(vm.sys.libraries.entries.is_empty());
    }
    assert_eq!(load(&mut vm, "front.hdll"), FRONT);
}

#[test]
fn missing_guest_name_and_ordinal_do_not_install_an_unresolved_library() {
    let mut exe = program(false);
    text(&mut exe, 0x392, "Absent");
    exe[0x338..0x340].copy_from_slice(&(1u64 << 63 | 99).to_le_bytes());
    let (_files, mut vm) = Fixture::new(&exe, &[("front.dll", dll(FRONT, "kernel32.Absent"))]);
    for ip in [IMPORTS, IMPORTS + 16] {
        assert_eq!(vm.invoke(ip), Ok(0));
        assert_eq!(vm.image.read64(vm.image.teb + 0x68).unwrap() as u32, 127);
        assert!(vm.sys.libraries.entries.is_empty());
        assert!(vm.sys.libraries.pending.is_none());
    }
}
