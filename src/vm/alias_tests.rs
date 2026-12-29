use super::*;
use crate::tests::{map, vm};

const RX: u64 = 0x6_1000_0000;
const RW: u64 = 0x6_2000_0000;
const TARGET: u64 = 0xc300_0000_01b8; // mov eax,1; ret

#[test]
fn shared_code_observes_writable_alias_and_permission_changes() {
    for protection in [2, 0x20] {
        let mut v = vm(&[0x88, 0x03, 0xff, 0xe6]); // mov [rbx],al; jmp rsi
        v.image
            .test_shared_views(&[(RX, 65536, 4096, protection), (RW, 0, 131072, 4)]);
        if protection == 2 {
            v.image.exec.push(RX..RX + 6);
        }
        let writer = RW + 65536;
        v.image.put64(writer, TARGET).unwrap();
        assert_eq!(v.invoke(RX), Ok(1));
        v.cpu.gpr[6] = RX;
        v.cpu.gpr[3] = writer + 1;
        for n in [42, 17] {
            v.cpu.gpr[0] = n;
            assert_eq!(v.run(), Ok(n));
            assert_eq!(v.image.read64(RX + 1).unwrap() as u8, n as u8);
            v.image.windows[1].protection = 2;
            v.image.protect_pages(RW, RW + 131072, 2);
            assert!(v.image.put64(writer, TARGET).is_err());
            v.image.windows[1].protection = 4;
            v.image.protect_pages(RW, RW + 131072, 4);
        }
        v.image.unmap_pages(RW, 131072);
        v.image.windows.pop();
        map(&mut v.image, RW, 4096, 4);
        v.cpu.gpr[3] = RW + 1;
        v.cpu.gpr[0] = 73;
        assert_eq!(v.run(), Ok(17));
        assert_eq!(v.image.read64(RW + 1).unwrap() as u8, 73);
        v.image.unmap_pages(RW, 4096);
        v.image.windows.pop();
        assert!(v.run().is_err());
        assert_eq!((v.ip, v.cpu.fault), (v.image.entry, RW + 1));
        assert_eq!(v.image.read64(RX + 1).unwrap() as u8, 17);
    }
}

#[test]
fn executable_alias_observes_stores_across_a_page_edge() {
    let mut v = vm(&[0x48, 0x89, 0x3b, 0xff, 0xe6]);
    v.image
        .test_shared_views(&[(RX, 65536, 4096, 0x20), (RW, 0, 131072, 4)]);
    v.image.put64(RW + 65536, TARGET).unwrap();
    assert_eq!(v.invoke(RX), Ok(1));
    v.cpu.gpr[6] = RX;
    v.cpu.gpr[3] = RW + 65535;
    v.cpu.gpr[7] = u64::from_le_bytes([0, 0xb8, 42, 0, 0, 0, 0xc3, 0]);
    assert_eq!(v.run(), Ok(42));
    assert!(v.image.code(RW + 65536).is_err());
}

#[test]
fn stale_native_link_cannot_enter_an_unmapped_reprotected_or_replaced_view() {
    for change in 0..3 {
        let mut v = vm(&[0xff, 0xe6]); // jmp rsi
        v.tier2 = None; // Inspect baseline cache entries and native links.
        map(&mut v.image, RX, 4096, 0x40);
        v.image.put64(RX, TARGET).unwrap();
        v.cpu.gpr[6] = RX;
        assert_eq!(v.invoke(RX), Ok(1));
        assert_eq!(v.table.links[Dispatch::index(RX)].target(), Some(RX));
        assert_eq!(v.run(), Ok(1));
        if change == 1 {
            v.image.windows[0].protection = 2;
            v.image.protect_pages(RX, RX + 4096, 2);
        } else {
            v.image.windows.pop();
            v.image.unmap_pages(RX, 4096);
        }
        if change == 2 {
            map(&mut v.image, RX, 4096, 0x40);
            v.image.put64(RX, 0xc300_0000_49b8).unwrap();
            assert_eq!(v.run(), Ok(73));
        } else {
            assert!(v.run().is_err(), "change={change}");
            assert_eq!(v.ip, RX);
        }
    }
}

#[test]
fn same_block_rechecks_its_next_instruction_even_after_becoming_mixed() {
    let mut v = vm(&[0x88, 0x03, 0xb8, 1, 0, 0, 0, 0xc3]);
    v.cpu.gpr[3] = v.image.entry + 3;
    for n in 2..10 {
        v.cpu.gpr[0] = n;
        assert_eq!(v.run(), Ok(n));
    }
    assert!(!v.image.code_watch().protected(v.image.entry));
    assert_eq!(v.table.links[Dispatch::index(v.image.entry)].target(), None);
}

#[test]
fn import_overwrites_translated_code_without_unlinking_unrelated_pages() {
    let mut v = vm(&[0xff, 0xe6]);
    v.tier2 = None; // Inspect baseline cache entries and native links.
    map(&mut v.image, RX, 4096, 0x40);
    v.image.put64(RX, TARGET).unwrap();
    v.cpu.gpr[6] = RX;
    assert_eq!(v.run(), Ok(1));
    v.image
        .imports
        .insert(crate::pe::IMPORTS, "msvcrt.dll!memset".into());
    v.cpu.gpr[1] = RX + 1;
    v.cpu.gpr[2] = 37;
    v.cpu.gpr[8] = 1;
    assert_eq!(v.invoke(crate::pe::IMPORTS), Ok(RX + 1));
    v.table.sync(&v.image);
    assert_ne!(v.table.links[Dispatch::index(RX)].target(), Some(RX));
    let entry = v.image.entry;
    assert!(
        v.table.links[Dispatch::index(entry)].target() == Some(entry)
            || v.table.secondary_hit(entry)
    );
    assert_eq!(v.run(), Ok(37));
}

#[test]
fn data_faults_preserve_the_exact_ip_address_and_completed_prefix() {
    for write in [false, true] {
        let mut v = vm(&[
            0xb8,
            37,
            0,
            0,
            0,
            0x90,
            0x48,
            if write { 0x89 } else { 0x8b },
            0x03,
            0xc3,
        ]);
        let ptr = v
            .sys
            .virtual_alloc(&mut v.image, 0, 65536, 0x3000, if write { 2 } else { 1 })
            .unwrap();
        assert_ne!(ptr, 0);
        v.cpu.gpr[3] = ptr + 23;
        assert!(v.run().unwrap_err().contains("memory access"));
        assert_eq!(
            (v.ip, v.cpu.trap, v.cpu.completed, v.steps),
            (v.image.entry + 6, 1, 2, 2)
        );
        assert_eq!(
            (v.cpu.fault, v.cpu.fault_write, v.cpu.gpr[0]),
            (ptr + 23, write, 37)
        );
    }
}

#[test]
fn guard_page_fires_once_then_the_vectored_handler_retries_the_load() {
    let mut v = vm(&[
        0x48, 0x8b, 0x03, 0xc3, // mov rax,[rbx]; ret
        0x48, 0x8b, 0x01, // mov rax,[rcx]
        0x48, 0x89, 0x07, // mov [rdi],rax
        0xb8, 0xff, 0xff, 0xff, 0xff, 0xc3, // EXCEPTION_CONTINUE_EXECUTION
    ]);
    let ptr = v
        .sys
        .virtual_alloc(&mut v.image, 0, 4096, 0x3000, 0x104)
        .unwrap();
    assert_ne!(ptr, 0);
    assert!(v.image.read64(ptr).is_err());
    let out = v.image.stack - 8192;
    v.sys.vectored.push((1, v.image.entry + 4));
    v.cpu.gpr[3] = ptr;
    v.cpu.gpr[7] = out;
    assert_eq!(v.run(), Ok(0));
    let record = v.image.read64(out).unwrap();
    assert_eq!(v.image.read64(record), Ok(0x80000001));
    assert_eq!(v.image.read64(record + 16), Ok(v.image.entry));
    assert_eq!(v.image.read64(record + 32), Ok(0));
    assert_eq!(v.image.read64(record + 40), Ok(ptr));
    v.image.put64(ptr, 91).unwrap();
    v.image.put64(out, 0).unwrap();
    assert_eq!(v.run(), Ok(91));
    assert_eq!(v.image.read64(out), Ok(0));
}
