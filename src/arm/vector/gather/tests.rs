use crate::tests::vm;

fn pack(bytes: &[u8; 32]) -> [u64; 4] {
    std::array::from_fn(|i| u64::from_le_bytes(bytes[8 * i..8 * i + 8].try_into().unwrap()))
}

#[test]
fn signed_indices_and_mask_signs_for_all_gather_shapes() {
    let src: [u8; 256] = std::array::from_fn(|i| (i as u8).wrapping_mul(73));
    for op in 0x90..=0x93 {
        let stride = if op & 1 == 0 { 4 } else { 8 };
        for width in [4usize, 8] {
            for wide in [false, true] {
                let prefix = 0x69 | if wide { 4 } else { 0 } | if width == 8 { 128 } else { 0 };
                let lanes = if wide { 32 } else { 16 } / stride.max(width);
                for scale in 0..4 {
                    let code = [0xc4, 0xe2, prefix, op, 0x44, 0x0b | scale << 6, 0xf9, 0xc3];
                    let mut v = vm(&code);
                    let addr = v.image.gs + 0x500;
                    let start = v.image.offset(addr, 256).unwrap();
                    v.cpu.gpr[3] = addr + 128 + 7;
                    v.image.mem[start..start + 256].copy_from_slice(&src);
                    for active in 0..1 << lanes {
                        let mut expected = [0; 32];
                        let mut mask = [0x77; 32];
                        let mut indices = [0xbb; 32];
                        for (j, idx) in [-13i64, 11, 0, 3, -5, 7, -11, 9]
                            .into_iter()
                            .take(lanes)
                            .enumerate()
                        {
                            let on = active & (1 << j) != 0;
                            let value = if on { idx } else { i32::MAX as i64 };
                            indices[j * stride..][..stride]
                                .copy_from_slice(&value.to_le_bytes()[..stride]);
                            let slot = &mut expected[j * width..][..width];
                            if on {
                                mask[(j + 1) * width - 1] = 0x80;
                                let pos = (128 + (idx << scale)) as usize;
                                slot.copy_from_slice(&src[pos..pos + width]);
                            } else {
                                slot.fill(0x33);
                            }
                        }
                        v.cpu.set_flags(0x8d5);
                        let flags = v.cpu.flags();
                        v.cpu.ymm[0] = pack(&[0x33; 32]);
                        v.cpu.ymm[1] = pack(&indices);
                        v.cpu.ymm[2] = pack(&mask);
                        v.run().unwrap();
                        assert_eq!(v.cpu.ymm[0], pack(&expected), "{code:x?} mask={active:#x}");
                        assert_eq!(v.cpu.ymm[1], pack(&indices));
                        assert_eq!(v.cpu.ymm[2], [0; 4]);
                        assert_eq!(v.cpu.flags(), flags);
                    }
                }
            }
        }
    }
}

#[test]
fn fault_and_retry_commit_lower_elements_once() {
    let mut v = vm(&[0xc4, 0xe2, 0x69, 0x92, 4, 0x0b, 0xc3]);
    let addr = v.image.gs + 0x550;
    let p = v.image.offset(addr, 16).unwrap();
    v.image.mem[p..p + 16].copy_from_slice(&[0x11; 16]);
    v.cpu.gpr[3] = addr;
    v.cpu.ymm[0] = [u64::MAX; 4];
    v.cpu.ymm[1] = [0x7fff_ffff_0000_0000, 0x0000_000c_7fff_ffff, 0, 0];
    v.cpu.ymm[2] = [
        0x7fff_ffff_8000_0000,
        0x8000_0001_8000_0002,
        u64::MAX,
        u64::MAX,
    ];
    assert!(v.run().unwrap_err().contains("memory access"));
    assert_eq!(v.cpu.fault, addr + 0x7fff_ffff);
    assert_eq!(v.ip, v.image.entry);
    assert_eq!(v.cpu.ymm[0], [0xffff_ffff_1111_1111, u64::MAX, 0, 0]);
    assert_eq!(v.cpu.ymm[2], [0, u64::MAX, 0, 0]);
    v.cpu.trap = 0;
    v.cpu.fault = 0;
    v.cpu.completed = 0;
    v.image.mem[p..p + 16].fill(0x22);
    v.cpu.ymm[1][1] = 0x0000_000c_0000_0008;
    v.run().unwrap();
    assert_eq!(
        v.cpu.ymm[0],
        [0xffff_ffff_1111_1111, 0x2222_2222_2222_2222, 0, 0]
    );
    assert_eq!(v.cpu.ymm[2], [0; 4]);
}

#[test]
fn address_size_wraps_before_applying_gs_even_without_a_base() {
    let mut v = vm(&[
        0x65, 0x67, 0xc4, 0xe2, 0x69, 0x93, 4, 0x8d, 0, 5, 0, 0, 0xc3,
    ]);
    let pos = v.image.offset(v.image.gs + 0x500, 8).unwrap();
    v.image.mem[pos..pos + 8].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
    v.cpu.ymm[1] = [1 << 32, (1 << 32) + 1, 0, 0];
    v.cpu.ymm[2] = [u64::MAX; 4];
    v.run().unwrap();
    assert_eq!(v.cpu.ymm[0], [0x0807060504030201, 0, 0, 0]);
    assert_eq!(v.cpu.ymm[2], [0; 4]);
}
