use super::*;
use crate::tests::vm;

const DATA: u64 = 0x0180_fe55_aa00_7fff;

fn mask(active: u8) -> u64 {
    u64::from_le_bytes(std::array::from_fn(|j| {
        if active & (1 << j) == 0 { 0x7f } else { 0x80 }
    }))
}

#[test]
fn masked_bytes_use_only_the_sign_bit_and_leave_the_address_intact() {
    for code in [
        &[0x0f, 0xf7, 0xf9, 0xc3][..],
        &[0x65, 0x67, 0x0f, 0xf7, 0xf9, 0xc3],
    ] {
        let mut v = vm(code);
        let addr = v.image.gs + 0x403;
        let rdi = if code[0] == 0x65 {
            0xabcd1234_00000403
        } else {
            addr
        };
        v.cpu.gpr[7] = rdi;
        v.cpu.x87.stack[7] = pack(DATA, 17);
        v.cpu.set_flags(0xad7);
        let flags = v.cpu.flags();
        for active in 0..=u8::MAX {
            v.image.put64(addr, 0x3333333333333333).unwrap();
            v.cpu.x87.stack[1] = pack(mask(active), 9);
            v.cpu.x87.status = TOP | C2;
            v.cpu.x87.used = 4;
            v.run().unwrap();
            let expected = std::array::from_fn(|j| {
                if active & (1 << j) == 0 {
                    0x33
                } else {
                    DATA.to_le_bytes()[j]
                }
            });
            assert_eq!(
                v.image.read64(addr).unwrap().to_le_bytes(),
                expected,
                "mask={active:x}"
            );
            assert_eq!(v.cpu.gpr[7], rdi);
            assert_eq!(v.cpu.x87.used, 255);
            assert_eq!(v.cpu.x87.status, C2);
            assert_eq!(v.cpu.x87.stack[7], pack(DATA, 17));
            assert_eq!(v.cpu.x87.stack[1], pack(mask(active), 9));
            assert_eq!(v.cpu.flags(), flags);
        }
    }
    let mut v = vm(&[0x0f, 0xf7, 0xdb, 0xc3]);
    v.cpu.gpr[7] = u64::MAX;
    v.cpu.x87.stack[3] = pack(mask(0), 7);
    v.run().unwrap();
    let p = v.image.gs + 0x401;
    v.cpu.gpr[7] = p;
    v.cpu.x87.stack[3] = pack(DATA, 7);
    v.image.put64(p, 0).unwrap();
    v.run().unwrap();
    assert_eq!(v.image.read64(p).unwrap(), 0x0080_fe00_aa00_00ff);
}

#[test]
fn sparse_views_check_only_active_lanes_before_any_store() {
    for protections in [[4, 2], [1, 4], [4, 4]] {
        let mut v = vm(&[0x0f, 0xf7, 0xc1, 0xc3]);
        let page = 0x6f40_0010_0000;
        let p = v.image.mem.len();
        v.image.mem.resize(p + 8192, 0x33);
        for (j, protection) in protections.into_iter().enumerate() {
            v.image.windows.push(crate::pe::Window {
                start: page + j as u64 * 4096,
                size: 4096,
                offset: p + (1 - j) * 4096,
                protection,
            });
        }
        v.cpu.gpr[7] = page + 4092;
        v.cpu.x87.stack[0] = pack(DATA, 5);
        for active in [0, 0x09, 0x90, 0x81, 0xff] {
            v.cpu.trap = 0;
            v.cpu.fault = 0;
            v.image.mem[p..p + 8192].fill(0x33);
            v.cpu.x87.stack[1] = pack(mask(active), 9);
            v.cpu.x87.status = TOP | C2;
            v.cpu.x87.used = 1;
            let before = v.cpu.x87.clone();
            let fault = (0..8).find(|&j| active & (1 << j) != 0 && protections[j / 4] != 4);
            if let Some(j) = fault {
                assert!(v.run().unwrap_err().contains("memory access"));
                assert_eq!(v.cpu.fault, v.cpu.gpr[7] + j as u64);
                assert_eq!(v.cpu.x87, before);
            } else {
                assert_eq!(v.run(), Ok(0), "{protections:?} mask={active:x}");
                assert_eq!(v.cpu.x87.used, 255);
            }
            for (j, byte) in DATA.to_le_bytes().into_iter().enumerate() {
                let offset = p + (8192 - 4 + j) % 8192;
                let write = fault.is_none() && active & (1 << j) != 0;
                assert_eq!(v.image.mem[offset], if write { byte } else { 0x33 });
            }
        }
    }
}

#[test]
fn movntq_uses_the_exact_eight_byte_store_guard() {
    for code in [
        &[0x0f, 0xe7, 0x3b, 0xc3][..],
        &[0x0f, 0xe7, 0x3c, 0x73, 0xc3],
    ] {
        let mut v = vm(code);
        let end = v.image.main_len;
        let addr = v.image.base + (end - 8) as u64;
        v.cpu.gpr[3] = addr - if code[2] == 0x3c { 6 } else { 0 };
        v.cpu.gpr[6] = 3;
        v.cpu.x87.stack[7] = pack(DATA, 17);
        v.cpu.x87.status = TOP | C2;
        v.run().unwrap();
        assert_eq!(v.image.read64(addr).unwrap(), DATA);
        assert_eq!(v.cpu.x87.stack[7], pack(DATA, 17));
        assert_eq!(v.cpu.x87.used, 255);
        assert_eq!(v.cpu.x87.status, C2);
        v.cpu.gpr[3] += 1;
        v.cpu.x87.status = TOP | C1;
        v.cpu.x87.used = 2;
        let before = v.cpu.x87.clone();
        assert!(v.run().unwrap_err().contains("memory access"));
        assert_eq!(v.cpu.x87, before);
        assert_eq!(v.image.read64(addr).unwrap(), DATA);
    }
}

#[test]
fn stores_invalidate_the_following_translated_instruction() {
    for split in [false, true] {
        for (op, rm) in [(0xf7, 0xc1), (0xe7, 0x07)] {
            let mut v = vm(&[0x0f, op, rm, 0xb8, 17, 0, 0, 0, 0xc3]);
            v.split_stores = split;
            v.cpu.gpr[7] = v.image.entry + 4;
            v.cpu.x87.stack[0] = pack(0xc3_0000002a, 17);
            v.cpu.x87.stack[1] = pack(mask(1), 5);
            assert_eq!(v.run(), Ok(42));
        }
    }
}
