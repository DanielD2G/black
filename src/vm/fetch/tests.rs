use super::*;
use crate::pe::IMPORTS;
use crate::tests::vm;

const EDGE: u64 = 0x6_2000_1000;
const SKIP: &[u8] = &[
    0x48, 0x89, 0xb2, 248, 0, 0, 0, // mov [rdx+248],rsi
    0xb8, 0xff, 0xff, 0xff, 0xff, 0xc3,
];

fn guest(handler: &[u8]) -> Vm<'static> {
    let mut code = vec![
        0xff, 0xe3, // jmp rbx
        0xc3, // resume here
        0x48, 0x8b, 0x01, // mov rax,[rcx]
        0x48, 0x89, 0x07, // mov [rdi],rax
        0x48, 0x8b, 0x51, 8, // mov rdx,[rcx+8]
        0x48, 0x8b, 0x82, 248, 0, 0, 0, // mov rax,[rdx+248]
        0x48, 0x89, 0x47, 8, // mov [rdi+8],rax
    ];
    code.extend_from_slice(handler);
    let mut v = vm(&code);
    v.sys.vectored.push((1, v.image.entry + 3));
    v.cpu.gpr[6] = v.image.entry + 2;
    v.cpu.gpr[7] = v.image.stack - 0x8000;
    v
}

fn page(v: &mut Vm, base: u64, protection: u64) -> usize {
    crate::tests::map(&mut v.image, base, 4096, protection)
}

fn record(v: &Vm, pc: u64, status: u64) -> u64 {
    let saved = v.cpu.gpr[7];
    let p = v.image.read64(saved).unwrap();
    assert_eq!(v.image.read64(saved + 8), Ok(pc));
    assert_eq!(v.image.read64(p), Ok(status), "pc={pc:#x}");
    assert_eq!(v.image.read64(p + 16), Ok(pc));
    p
}

fn execute_fault(v: &Vm, pc: u64, fault: u64) {
    let p = record(v, pc, 0xc0000005);
    assert_eq!(v.image.read64(p + 24), Ok(2));
    assert_eq!(v.image.read64(p + 32), Ok(8));
    assert_eq!(v.image.read64(p + 40), Ok(fault));
}

#[test]
fn truncated_after_a_completed_instruction_reports_next_page_but_original_rip() {
    for protection in [None, Some(1), Some(2), Some(4)] {
        let mut v = guest(SKIP);
        let edge = page(&mut v, EDGE - 4096, 0x20) + 4096;
        if let Some(protection) = protection {
            page(&mut v, EDGE, protection);
        }
        v.image.mem[edge - 7..edge].copy_from_slice(&[0xb8, 42, 0, 0, 0, 0x48, 0xb8]);
        v.cpu.gpr[3] = EDGE - 7;
        assert_eq!(v.run(), Ok(42));
        execute_fault(&v, EDGE - 2, EDGE);
        assert!(!v.cache.contains_key(&(EDGE - 2)));
    }
}

#[test]
fn first_inaccessible_byte_is_the_jump_target_on_non_executable_pages() {
    for protection in [None, Some(1), Some(2), Some(4)] {
        let mut v = guest(SKIP);
        if let Some(protection) = protection {
            page(&mut v, EDGE, protection);
        }
        v.cpu.gpr[0] = 19;
        v.cpu.gpr[3] = EDGE + 37;
        assert_eq!(v.run(), Ok(19));
        execute_fault(&v, EDGE + 37, EDGE + 37);
    }
}

#[test]
fn complete_invalid_encodings_at_page_end_are_not_execute_faults() {
    for op in [
        &[0x06][..],
        &[0x66, 0x06],
        &[0xf0, 0x90],
        &[0x0f, 0x0b],
        &[0x66; 15],
    ] {
        let mut v = guest(SKIP);
        let edge = page(&mut v, EDGE - 4096, 0x20) + 4096;
        v.image.mem[edge - op.len()..edge].copy_from_slice(op);
        let pc = EDGE - op.len() as u64;
        v.cpu.gpr[3] = pc;
        assert_eq!(v.run(), Ok(0));
        let p = record(&v, pc, 0xc000001d);
        assert_eq!(v.image.read64(p + 24), Ok(0));
    }
}

#[test]
fn a_return_ending_the_page_never_fetches_the_next_byte() {
    let mut v = guest(SKIP);
    let edge = page(&mut v, EDGE - 4096, 0x20) + 4096;
    v.image.mem[edge - 1] = 0xc3;
    v.cpu.gpr[3] = EDGE - 1;
    v.cpu.gpr[0] = 42;
    assert_eq!(v.run(), Ok(42));
    assert_eq!(v.image.read64(v.cpu.gpr[7]), Ok(0));
}

#[test]
fn adjacent_executable_views_check_both_halves_of_a_cached_instruction() {
    let mut v = guest(SKIP);
    v.chain = false;
    let edge = page(&mut v, EDGE - 4096, 0x20) + 4096;
    let next = page(&mut v, EDGE, 0x40);
    v.image.mem[edge - 2..edge].copy_from_slice(&[0xb8, 1]);
    v.image.mem[next..next + 4].copy_from_slice(&[2, 3, 4, 0xc3]);
    v.cpu.gpr[3] = EDGE - 2;
    assert_eq!(v.run(), Ok(0x04030201));
    let count = v.compiled;
    assert_eq!(v.invoke(v.image.entry), Ok(0x04030201));
    assert_eq!(v.compiled, count);
    v.image.mem[next] = 9;
    assert_eq!(v.invoke(v.image.entry), Ok(0x04030901));
    assert_eq!(v.compiled, count + 1);
    assert_eq!(v.image.read64(v.cpu.gpr[7]), Ok(0));
    let page = v
        .image
        .windows
        .iter_mut()
        .find(|w| w.start == EDGE)
        .unwrap();
    page.protection = 4;
    v.image.protect_pages(EDGE, EDGE + 4096, 4);
    v.table.sync(&v.image);
    assert_eq!(v.invoke(v.image.entry), Ok(0x04030901));
    execute_fault(&v, EDGE - 2, EDGE);
}

#[test]
fn handler_can_enable_execution_and_retry_the_same_instruction() {
    let mut handler = vec![
        0x48, 0x8b, 0x07, // mov rax,[rdi]
        0x48, 0x8b, 0x48, 40, // mov rcx,[rax+40]
        0xba, 0, 0x10, 0, 0, // mov edx,4096
        0x41, 0xb8, 0x20, 0, 0, 0, // mov r8d,PAGE_EXECUTE_READ
        0x4c, 0x8d, 0x4f, 16, // lea r9,[rdi+16]
        0x48, 0xb8,
    ];
    handler.extend(IMPORTS.to_le_bytes());
    handler.extend([
        0x48, 0x83, 0xec, 40, 0xff, 0xd0, 0x48, 0x83, 0xc4, 40, 0xf7, 0xd8,
        0xc3, // neg eax, ret
    ]);
    let mut v = guest(&handler);
    v.image
        .imports
        .insert(IMPORTS, "kernel32.dll!VirtualProtect".into());
    let base = v
        .sys
        .virtual_alloc(&mut v.image, 0, 8192, 0x2000, 4)
        .unwrap();
    assert_ne!(base, 0);
    for (addr, prot) in [(base, 0x40), (base + 4096, 4)] {
        assert_eq!(
            v.sys.virtual_alloc(&mut v.image, addr, 4096, 0x1000, prot),
            Ok(addr)
        );
    }
    let edge = base + 4096;
    let a = v.image.writable(edge - 1, 1).unwrap();
    let b = v.image.writable(edge, 5).unwrap();
    v.image.mem[a] = 0xb8;
    v.image.mem[b..b + 5].copy_from_slice(&[0x34, 0x12, 0, 0, 0xc3]);
    v.cpu.gpr[3] = edge - 1;
    assert_eq!(v.run(), Ok(0x1234));
    execute_fault(&v, edge - 1, edge);
    assert_eq!(v.image.read64(v.cpu.gpr[7] + 16), Ok(4));
    assert_eq!(v.calls, 1);
}

#[test]
fn a_truncated_operand_is_not_confused_with_a_legacy_opcode() {
    for op in [&[0xb8, 0x06][..], &[0x66; 14]] {
        let mut v = guest(SKIP);
        let edge = page(&mut v, EDGE - 4096, 0x20) + 4096;
        v.image.mem[edge - op.len()..edge].copy_from_slice(op);
        let pc = EDGE - op.len() as u64;
        v.cpu.gpr[3] = pc;
        assert_eq!(v.run(), Ok(0));
        execute_fault(&v, pc, EDGE);
    }
}

#[test]
fn empty_and_overlong_fetches_do_not_look_beyond_the_architectural_limit() {
    let image = vm(&[0xc3]).image;
    assert_eq!(complete(&image, EDGE, &[]).unwrap_err(), EDGE);
    assert!(!spans_match(&image, EDGE, &[], &[0xc3]));
    let (_, i) = complete(&image, EDGE, &[0x66; 15]).unwrap();
    assert!(i.is_invalid());
    assert_eq!(i.len(), 15);
}

#[test]
fn unhandled_truncated_fetch_preserves_the_fault_location() {
    for handler in [false, true] {
        let mut v = guest(&[0x31, 0xc0, 0xc3]);
        if !handler {
            v.sys.vectored.clear();
        }
        let edge = page(&mut v, EDGE - 4096, 0x20) + 4096;
        v.image.mem[edge - 1] = 0xe9;
        v.cpu.gpr[3] = EDGE - 1;
        let error = v.run().unwrap_err();
        assert!(error.contains("0xc0000005") && error.contains(&format!("{EDGE:#x}")));
        assert_eq!(v.ip, EDGE - 1);
        if handler {
            execute_fault(&v, EDGE - 1, EDGE);
        }
    }
}

#[test]
fn cache_reuses_only_decoded_ranges_across_an_unreadable_gap() {
    for protection in [None, Some(1)] {
        for chain in [false, true] {
            let mut v = vm(&[0xc3]);
            v.tier2 = None; // Inspect baseline cache entries and native links.
            v.chain = chain;
            let first = EDGE - 10;
            let second = EDGE + 4096;
            let left = page(&mut v, EDGE - 4096, 0x20) + 4096 - 10;
            if let Some(protection) = protection {
                page(&mut v, EDGE, protection);
            }
            let right = page(&mut v, second, 0x20);
            let branch = [0xb8, 40, 0, 0, 0, 0xe9, 0, 0x10, 0, 0];
            let finish = [0x83, 0xc0, 2, 0xc3];
            v.image.mem[left..left + 10].copy_from_slice(&branch);
            v.image.mem[right..right + 4].copy_from_slice(&finish);
            v.image.entry = first;
            assert!(v.image.offset(EDGE, 1).is_err());
            assert_eq!(v.run(), Ok(42));
            assert_eq!(*v.cache[&first].bytes, branch);
            assert_eq!(*v.cache[&second].bytes, finish);
            assert_eq!(v.compiled, 2);
            for _ in 0..16 {
                assert_eq!(v.invoke(first), Ok(42));
                assert_eq!(v.compiled, 2);
            }
            assert!(!v.cache.contains_key(&EDGE));
        }
    }
}
