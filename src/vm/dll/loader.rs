use super::forward::{
    ATTACHES, FRONT, Fixture, IAT, MIDDLE, VALUE, argument, dll, free, load, lookup, program, put,
    text,
};
use super::*;
use crate::pe::IMPORTS;
use crate::win::xinput::BlackPad;

fn importing(module: &str, symbol: &str) -> Vec<u8> {
    let mut file = program(true);
    put(&mut file, 0x338, 0);
    text(&mut file, 0x370, module);
    text(&mut file, 0x392, symbol);
    file
}

fn controller_dll(module: &str) -> Vec<u8> {
    let mut file = importing(module, "XInputGetState");
    file[0x97] |= 0x20;
    file[0xb0..0xb8].copy_from_slice(&FRONT.to_le_bytes());
    // DllMain records PEB.LoaderLock->OwningThread on both sides of the IAT call.
    let attach = [
        0x83, 0xfa, 1, 0x75, 0x5e, 0x53, 0x48, 0x83, 0xec, 0x20, 0x48, 0x89, 0xcb, 0x65, 0x48,
        0x8b, 4, 0x25, 0x60, 0, 0, 0, 0x48, 0x8b, 0x80, 0x10, 1, 0, 0, 0x48, 0x8b, 0x40, 0x10,
        0x48, 0x89, 0x83, 0xa0, 0x10, 0, 0, 0x89, 0x93, 0xa8, 0x10, 0, 0, 0x48, 0x8d, 0x93, 0xb0,
        0x10, 0, 0, 0x31, 0xc9, 0xff, 0x15, 0x13, 1, 0, 0, 0x89, 0x83, 0xac, 0x10, 0, 0, 0x65,
        0x48, 0x8b, 4, 0x25, 0x60, 0, 0, 0, 0x48, 0x8b, 0x80, 0x10, 1, 0, 0, 0x48, 0x8b, 0x40,
        0x10, 0x48, 0x89, 0x83, 0xc0, 0x10, 0, 0, 0x48, 0x83, 0xc4, 0x20, 0x5b, 0xb8, 1, 0, 0, 0,
        0xc3,
    ];
    file[0x200..0x200 + attach.len()].copy_from_slice(&attach);
    file[0x280..0x286].copy_from_slice(&[0xff, 0x25, 0xca, 0, 0, 0]);
    file[0x2a0..0x2c8].fill(0xcc);
    file
}

#[test]
fn xinput_first_read_under_loader_lock_and_after_late_connection() {
    let pad = BlackPad {
        buttons: 0x9401,
        lt: 19,
        rt: 201,
        lx: i16::MIN,
        ly: i16::MAX,
        rx: -2,
        ry: 513,
    };
    let state = [
        1, 0, 0, 0, 1, 0x90, 19, 201, 0, 128, 255, 127, 254, 255, 1, 2,
    ];
    for module in ["XINPUT1_3.dll", "XINPUT1_4.dll"] {
        for connected in [true, false] {
            let (_files, mut vm) =
                Fixture::new(&program(true), &[("pad.dll", controller_dll(module))]);
            if connected {
                vm.test_pad(0, pad);
            }
            vm.cpu.gpr[1] = argument(&mut vm, "pad.dll");
            assert_eq!(vm.invoke(vm.image.entry), Ok(FRONT));
            assert!(vm.sys.libraries.entries[0].initialized);
            let tid = u64::from(vm.image.tid);
            assert_ne!(tid, 0);
            assert_eq!(vm.image.read64(FRONT + 0x10a0), Ok(tid));
            assert_eq!(vm.image.read64(FRONT + 0x10c0), Ok(tid));
            let status = if connected { 0u64 } else { 1167 };
            assert_eq!(vm.image.read64(FRONT + 0x10a8), Ok(1 | status << 32));
            let p = vm.image.offset(FRONT + 0x10b0, 16).unwrap();
            assert_eq!(
                vm.image.mem[p..p + 16],
                if connected { state } else { [0xcc; 16] }
            );
            let peb = vm.image.read64(vm.image.teb + 0x60).unwrap();
            let lock = vm.image.read64(peb + 0x110).unwrap();
            assert_eq!(vm.image.read64(lock + 16), Ok(0));
            assert_eq!(vm.image.read64(lock + 8), Ok(u32::MAX.into()));
            let out = vm.image.stack - 512;
            let p = vm.image.writable(out, 16).unwrap();
            for online in [connected, true] {
                if online {
                    vm.test_pad(0, pad);
                }
                vm.image.mem[p..p + 16].fill(0xcc);
                vm.cpu.gpr[1] = 0;
                vm.cpu.gpr[2] = out;
                assert_eq!(vm.invoke(FRONT + 0x1080), Ok(if online { 0 } else { 1167 }));
                assert_eq!(
                    vm.image.mem[p..p + 16],
                    if online { state } else { [0xcc; 16] }
                );
            }
            assert_eq!(vm.thread_counts(), (1, 0));
            free(&mut vm, FRONT);
            assert!(vm.image.windows.is_empty());
        }
    }
}

const VERSION: &str = "vkEnumerateInstanceVersion";
const INTEGRATED: u64 = 1 << 22;
const LOCAL: u64 = INTEGRATED | 42;

fn vulkan_dll() -> Vec<u8> {
    let mut file = dll(FRONT, "");
    put(&mut file, 0x254, 1);
    put(&mut file, 0x258, 1);
    put(&mut file, 0x270, VALUE as u32);
    text(&mut file, 0x288, VERSION);
    file[0x220..0x229].copy_from_slice(&[0xc7, 1, 42, 0, 0x40, 0, 0x31, 0xc0, 0xc3]);
    file
}

fn dynamic_vulkan() -> Vec<u8> {
    let mut file = program(true);
    // LoadLibraryA, GetProcAddress, then call the resolved version function with the caller's RCX.
    let code = [
        0x53, 0x48, 0x83, 0xec, 0x20, 0x48, 0x89, 0xcb, 0x48, 0x8d, 0x0d, 0x71, 0, 0, 0, 0xff,
        0x15, 0x3b, 1, 0, 0, 0x48, 0x85, 0xc0, 0x74, 0x1c, 0x48, 0x89, 0xc1, 0x48, 0x8d, 0x15,
        0x7c, 0, 0, 0, 0xff, 0x15, 0x2e, 1, 0, 0, 0x48, 0x85, 0xc0, 0x74, 7, 0x48, 0x89, 0xd9,
        0xff, 0xd0, 0xeb, 5, 0xb8, 255, 255, 255, 255, 0x48, 0x83, 0xc4, 0x20, 0x5b, 0xc3,
    ];
    file[0x200..0x200 + code.len()].copy_from_slice(&code);
    text(&mut file, 0x280, "VuLkAn-1.DLL");
    text(&mut file, 0x2a0, VERSION);
    file
}

fn version(vm: &mut Vm, address: u64, expected: u64) {
    let out = vm.image.stack - 512;
    vm.image.put64(out, u64::MAX).unwrap();
    vm.cpu.gpr[1] = out;
    assert_eq!(vm.invoke(address), Ok(0));
    assert_eq!(vm.image.read64(out), Ok(0xffff_ffff_0000_0000 | expected));
}

#[test]
fn vulkan_prefers_local_then_builtin_for_dynamic_and_static_imports() {
    for exe in [dynamic_vulkan(), importing("VULKAN-1.dll", VERSION)] {
        for local in [false, true] {
            let files = [("Vulkan-1.dll", vulkan_dll())];
            let (_files, mut vm) = Fixture::new(&exe, if local { &files } else { &[] });
            let entry = vm.image.entry;
            for _ in 0..2 {
                version(&mut vm, entry, if local { LOCAL } else { INTEGRATED });
            }
            assert_eq!(vm.sys.libraries.entries.len(), usize::from(local));
            if local {
                assert_eq!(vm.image.read64(FRONT + ATTACHES), Ok(1));
            }
        }
    }
}

#[test]
fn vulkan_missing_local_export_does_not_mix_loaders() {
    let files = [
        ("vulkan-1.dll", dll(FRONT, "kernel32.GetCurrentThreadId")),
        ("client.dll", vulkan_client()),
    ];
    let (_files, mut vm) = Fixture::new(&dynamic_vulkan(), &files);
    assert_eq!(vm.invoke(vm.image.entry), Ok(u32::MAX.into()));
    assert_eq!(vm.image.read64(vm.image.teb + 0x68).unwrap() as u32, 127);
    let (_files, mut vm) = Fixture::new(&importing("vulkan-1.dll", VERSION), &files);
    assert_eq!(vm.invoke(vm.image.entry), Ok(0));
    assert_eq!(vm.image.read64(vm.image.teb + 0x68).unwrap() as u32, 127);
    assert!(vm.sys.libraries.entries.is_empty());

    let (_files, mut vm) = Fixture::new(&program(true), &files);
    assert_eq!(load(&mut vm, "vulkan-1.dll"), FRONT);
    assert_eq!(load(&mut vm, "client.dll"), MIDDLE);
    assert_eq!(vm.invoke(MIDDLE + VALUE), Ok(0));
    assert_eq!(vm.image.read64(vm.image.teb + 0x68).unwrap() as u32, 127);
}

fn vulkan_client() -> Vec<u8> {
    let mut file = dll(MIDDLE, "");
    let imports = importing("vulkan-1.dll", VERSION);
    file[0x98 + 120..0x98 + 128].copy_from_slice(&imports[0x98 + 120..0x98 + 128]);
    file[0x300..].copy_from_slice(&imports[0x300..]);
    file[0x220..0x226].copy_from_slice(&[0xff, 0x25, 0x2a, 1, 0, 0]);
    file
}

#[test]
fn vulkan_import_from_guest_dll_keeps_system32_proc_address_distinct() {
    let mut exe = program(true);
    text(&mut exe, 0x392, "LoadLibraryExA");
    let files = [
        ("client.dll", vulkan_client()),
        ("vulkan-1.dll", vulkan_dll()),
    ];
    let (_files, mut vm) = Fixture::new(&exe, &files);
    assert_eq!(load(&mut vm, "client.dll"), MIDDLE);
    let slot = vm.image.read64(MIDDLE + IAT).unwrap();
    assert_eq!(slot, IMPORTS + 32);
    vm.cpu.gpr[2] = 0;
    vm.cpu.gpr[8] = 0x800;
    let system = load(&mut vm, "vulkan-1.dll");
    assert_ne!(system, 0);
    assert_ne!(system, FRONT);
    let builtin = lookup(&mut vm, system, VERSION);
    assert_ne!(builtin, slot);
    version(&mut vm, builtin, INTEGRATED);
    assert_eq!(vm.sys.libraries.entries.len(), 1);
    version(&mut vm, MIDDLE + VALUE, LOCAL);
    assert_eq!(vm.image.read64(MIDDLE + IAT), Ok(FRONT + VALUE));
    version(&mut vm, slot, LOCAL);
    version(&mut vm, builtin, INTEGRATED);
    assert_eq!(lookup(&mut vm, system, VERSION), builtin);
}

#[test]
fn vulkan_builtin_import_stays_bound_when_a_private_loader_is_opened_later() {
    let files = [
        ("client.dll", vulkan_client()),
        ("private/vulkan-1.dll", vulkan_dll()),
    ];
    let (_files, mut vm) = Fixture::new(&program(true), &files);
    assert_eq!(load(&mut vm, "client.dll"), MIDDLE);
    let slot = vm.image.read64(MIDDLE + IAT).unwrap();
    version(&mut vm, MIDDLE + VALUE, INTEGRATED);
    assert_eq!(load(&mut vm, r"private\vulkan-1.dll"), FRONT);
    let local = lookup(&mut vm, FRONT, VERSION);
    version(&mut vm, local, LOCAL);
    assert_eq!(vm.image.read64(MIDDLE + IAT), Ok(slot));
    version(&mut vm, MIDDLE + VALUE, INTEGRATED);
    free(&mut vm, FRONT);
    assert!(vm.image.offset(FRONT, 1).is_err());
    version(&mut vm, slot, INTEGRATED);
}
