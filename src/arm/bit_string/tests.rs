use crate::{pe::Window, tests::vm};

fn code(n: u32, action: u8, lock: bool, imm: Option<u8>) -> Vec<u8> {
    let mut out = Vec::new();
    if lock {
        out.push(0xf0);
    }
    if n == 16 {
        out.push(0x66);
    }
    if n == 64 {
        out.push(0x48);
    }
    if let Some(index) = imm {
        out.extend([0x0f, 0xba, 0x23 | action << 3, index]);
    } else {
        out.extend([0x0f, 0xa3 + action * 8, 0x33]);
    }
    out.push(0xc3);
    out
}
#[test]
fn signed_bit_offsets_and_masked_immediates_update_only_the_selected_bit() {
    for action in 0..=3 {
        for lock in [false, true] {
            if action == 0 && lock {
                continue;
            }
            for n in [16, 32, 64] {
                for imm in [None, Some(0), Some(7), Some(32), Some(255)] {
                    let bytes = code(n, action, lock, imm);
                    let mut v = vm(&bytes);
                    let base = v.image.gs + 0x53b;
                    v.cpu.gpr[3] = base;
                    let start = v.image.offset(base - 16, 32).unwrap();
                    for idx in -128i64..128 {
                        let bit = imm.map_or(idx, |j| i64::from(u32::from(j) % n));
                        let offset = (16 + (bit >> 3)) as usize;
                        let mask = 1u8 << (bit & 7);
                        for pattern in [0x55, 0xaa] {
                            let mut want = [pattern; 32];
                            v.image.mem[start..start + 32].copy_from_slice(&want);
                            v.cpu.gpr[6] = (idx as u64)
                                | (u64::MAX.checked_shl(n).unwrap_or_default()
                                    & 0x5555_5555_5555_5555);
                            v.cpu.set_flags(0xcd5);
                            let flags = (v.cpu.flags() & !1) | u64::from(want[offset] & mask != 0);
                            want[offset] = match action {
                                0 => pattern,
                                1 => pattern | mask,
                                2 => pattern & !mask,
                                _ => pattern ^ mask,
                            };
                            v.run().unwrap();
                            assert_eq!(v.cpu.flags(), flags, "{bytes:x?} {idx}");
                            assert_eq!(&v.image.mem[start..start + 32], &want);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn protected_bit_string_write_preserves_flags_on_fault() {
    for action in 0..=3 {
        let mut v = vm(&code(64, action, action != 0, None));
        let base = 0x5100_0000_0000;
        let offset = v.image.mem.len();
        v.image.mem.resize(offset + 4096, 0x80);
        v.image.windows.push(Window {
            start: base,
            size: 4096,
            offset,
            protection: 2,
        });
        v.cpu.gpr[3] = base + 4096;
        v.cpu.gpr[6] = u64::MAX;
        v.cpu.set_flags(0x8d4);
        let before = v.cpu.flags();
        if action == 0 {
            v.run().unwrap();
            assert_eq!(v.cpu.flags(), before | 1);
        } else {
            assert!(v.run().unwrap_err().contains("memory access"));
            assert_eq!(v.cpu.flags(), before);
            assert_eq!(v.ip, v.image.entry);
            assert_eq!(v.cpu.fault, base + 4095);
        }
        assert_eq!(v.image.mem[offset + 4095], 0x80);
    }
}

#[test]
fn offset_wrap_precedes_segment_addition() {
    let mut v = vm(&[0x65, 0x67, 0xf0, 0x0f, 0xab, 0x33, 0xc3]);
    v.cpu.gpr[3] = 0xffff_ffff;
    v.cpu.gpr[6] = 0x502 * 8 + 1;
    let start = v.image.offset(v.image.gs + 0x501, 1).unwrap();
    v.image.mem[start] = 0;
    v.run().unwrap();
    assert_eq!(v.image.mem[start], 2);
}
