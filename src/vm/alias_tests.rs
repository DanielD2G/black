use super::*;
use crate::pe::Window;
use crate::tests::vm;

const RX: u64 = 0x6100_0000_0100;
const RW: u64 = 0x6200_0000_0000;
const TARGET: [u8; 6] = [0xb8, 1, 0, 0, 0, 0xc3]; // mov eax,1; ret

fn publish_target(v: &mut Vm<'_>, start: usize, protection: u64) {
    v.image.mem[start..start + TARGET.len()].copy_from_slice(&TARGET);
    v.image.windows.push(Window {
        start: RX,
        offset: start,
        size: 4096,
        protection,
    });
    if protection == 2 {
        v.image.exec.push(RX..RX + TARGET.len() as u64);
    }
    v.cpu.gpr[6] = RX;
    let entry = v.image.entry;
    v.image.entry = RX;
    assert_eq!(v.run(), Ok(1));
    assert_eq!(v.table.links[Dispatch::index(RX)].target(), Some(RX));
    v.image.entry = entry;
}

#[test]
fn published_code_observes_late_writable_alias_and_permission_changes() {
    for protection in [2, 0x20] {
        let mut v = vm(&[0x88, 0x03, 0xff, 0xe6]); // mov [rbx],al; jmp rsi
        let p = v.image.mem.len();
        v.image.mem.resize(p + 12288, 0);
        publish_target(&mut v, p + 4096, protection);
        let writer = Window {
            start: RW,
            size: 8192,
            offset: p,
            protection: 4,
        };
        v.image.windows.push(writer);
        v.cpu.gpr[3] = RW + 4097;
        v.cpu.gpr[0] = 42;
        assert_eq!(v.run(), Ok(42));
        assert_eq!(v.image.read64(RX + 1).unwrap() as u8, 42);
        v.image.windows[1].protection = 2;
        v.table.sync(&v.image);
        assert_eq!(v.table.links[Dispatch::index(RX)].target(), Some(RX));
        v.image.windows[1].protection = 4;
        v.cpu.gpr[0] = 17;
        assert_eq!(v.run(), Ok(17));
        v.image.windows.pop();
        v.image.windows.push(Window {
            offset: p + 8192,
            size: 4096,
            ..writer
        });
        v.cpu.gpr[3] = RW + 1;
        v.cpu.gpr[0] = 73;
        let before = v.returns;
        assert_eq!(v.run(), Ok(17));
        assert_eq!(v.returns - before, 1);
        assert_eq!(v.image.read64(RW + 1).unwrap() as u8, 73);
        v.image.windows.pop();
        assert!(v.run().is_err());
        assert_eq!((v.ip, v.cpu.fault), (v.image.entry, RW + 1));
        assert_eq!(v.image.read64(RX + 1).unwrap() as u8, 17);
    }
}

#[test]
fn guarded_main_writes_observe_an_executable_alias_even_across_a_page_edge() {
    for (cross, guarded) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut v = vm(if cross {
            &[0x48, 0x89, 0x3b, 0xff, 0xe6] // mov [rbx],rdi; jmp rsi
        } else {
            &[0x88, 0x03, 0xff, 0xe6]
        });
        let address = v.image.gs + 0x6000;
        let p = v.image.offset(address, 4096).unwrap();
        if guarded {
            v.image.readonly_end = address + 4096;
        } else {
            v.image.readonly_end = address - 4096;
        }
        assert_eq!(v.image.permissions[p >> 12], 4);
        publish_target(&mut v, p, 0x20);
        v.cpu.gpr[3] = if cross { address - 1 } else { address + 1 };
        v.cpu.gpr[7] = u64::from_le_bytes([0, 0xb8, 42, 0, 0, 0, 0xc3, 0]);
        v.cpu.gpr[0] = 42;
        assert_eq!(v.run(), Ok(42), "cross={cross} guarded={guarded}");
        assert!(v.image.code(address).is_err());
        assert_eq!(v.image.permissions[p >> 12], 4);
    }
}

#[test]
fn stale_native_link_cannot_enter_an_unmapped_reprotected_or_replaced_view() {
    for change in 0..3 {
        let mut v = vm(&[0xff, 0xe6]); // jmp rsi
        let p = v.image.mem.len();
        v.image.mem.resize(p + 8192, 0);
        publish_target(&mut v, p, 0x20);
        v.image.windows.push(Window {
            start: RW,
            offset: p,
            size: 4096,
            protection: 4,
        });
        assert_eq!(v.run(), Ok(1));
        match change {
            0 => {
                v.image.windows.remove(0);
            }
            1 => v.image.windows[0].protection = 2,
            _ => {
                v.image.mem[p + 4096..p + 4102].copy_from_slice(&[0xb8, 73, 0, 0, 0, 0xc3]);
                v.image.windows[0].offset = p + 4096;
            }
        }
        if change == 2 {
            assert_eq!(v.run(), Ok(73));
        } else {
            assert!(v.run().is_err(), "change={change}");
            assert_eq!(v.ip, RX);
        }
    }
}
