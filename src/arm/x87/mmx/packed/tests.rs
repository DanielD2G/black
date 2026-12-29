use super::*;
use crate::tests::vm;

#[test]
fn packed_results_and_exact_memory_widths() {
    let a = 0x80007fff7ff601ff;
    let b = 0x807f7fe4800001ffu64;
    for (op, expected) in [
        (0x60, 0x807f00f60101ffff),   // punpcklbw
        (0x61, 0x80007ff601ff01ff),   // punpcklwd
        (0x62, 0x800001ff7ff601ff),   // punpckldq
        (0x63, 0x807f807f807f7f7f),   // packsswb
        (0x64, 0x000000ffff000000),   // pcmpgtb
        (0x65, 0x0000ffffffff0000),   // pcmpgtw
        (0x66, 0x00000000ffffffff),   // pcmpgtd
        (0x67, 0x00ff00ff00ffffff),   // packuswb
        (0x68, 0x80807f007f7fe4ff),   // punpckhbw
        (0x69, 0x807f80007fe47fff),   // punpckhwd
        (0x6a, 0x807f7fe480007fff),   // punpckhdq
        (0x6b, 0x8000800080007fff),   // packssdw
        (0x74, 0xff00ff000000ffff),   // pcmpeqb
        (0x75, 0x000000000000ffff),   // pcmpeqw
        (0x76, 0x0000000000000000),   // pcmpeqd
        (0xd4, 0x007fffe3fff603fe),   // paddq
        (0xd5, 0x8000801c0000fc01),   // pmullw
        (0xd8, 0x0000001b00f60000),   // psubusb
        (0xd9, 0x0000001b00000000),   // psubusw
        (0xda, 0x80007fe47f0001ff),   // pminub
        (0xdb, 0x80007fe4000001ff),   // pand
        (0xdc, 0xff7ffefffff602ff),   // paddusb
        (0xdd, 0xffffffe3fff603fe),   // paddusw
        (0xde, 0x807f7fff80f601ff),   // pmaxub
        (0xdf, 0x007f000080000000),   // pandn
        (0xe0, 0x80407ff2807b01ff),   // pavgb
        (0xe3, 0x80407ff27ffb01ff),   // pavgw
        (0xe4, 0x403f3ff13ffb0003),   // pmulhuw
        (0xe5, 0x3fc03ff1c0050003),   // pmulhw
        (0xe8, 0x0081001b7ff60000),   // psubsb
        (0xe9, 0xff81001b7fff0000),   // psubsw
        (0xea, 0x80007fe4800001ff),   // pminsw
        (0xeb, 0x807f7ffffff601ff),   // por
        (0xec, 0x807f7fe3fff602fe),   // paddsb
        (0xed, 0x80007ffffff603fe),   // paddsw
        (0xee, 0x807f7fff7ff601ff),   // pmaxsw
        (0xef, 0x007f001bfff60000),   // pxor
        (0xf4, 0x3ffb01feec0dfc01),   // pmuludq
        (0xf5, 0x7fb2001cc008fc01),   // pmaddwd
        (0xf6, 0x0000000000000191),   // psadbw
        (0xf8, 0x0081001bfff60000),   // psubb
        (0xf9, 0xff81001bfff60000),   // psubw
        (0xfa, 0xff81001bfff60000),   // psubd
        (0xfb, 0xff81001afff60000),   // psubq
        (0xfc, 0x007ffee3fff602fe),   // paddb
        (0xfd, 0x007fffe3fff603fe),   // paddw
        (0xfe, 0x007fffe3fff603fe),   // paddd
        (0x3800, 0x0080800000ff0100), // pshufb
        (0x3801, 0x006381ffffff81f5), // phaddw
        (0x3802, 0x007f81e3fff681fe), // phaddd
        (0x3803, 0x006381ffffff7fff), // phaddsw
        (0x3804, 0xc000231dc080ff02), // pmaddubsw
        (0x3805, 0xff6581ffffff8209), // phsubw
        (0x3806, 0xff80821bfff58200), // phsubd
        (0x3807, 0x7fff7fff7fff8209), // phsubsw
        (0x3808, 0x80007f0181000101), // psignb
        (0x3809, 0x80007fff800a01ff), // psignw
        (0x380a, 0x7fff80018009fe01), // psignd
        (0x380b, 0x7f817fe3800a0008), // pmulhrsw
        (0x381c, 0x807f7f1c80000101), // pabsb
        (0x381d, 0x7f817fe4800001ff), // pabsw
        (0x381e, 0x7f80801c7ffffe01), // pabsd
    ] {
        for memory in [false, true] {
            let mut code = vec![0x0f];
            if op > 255 {
                code.push(0x38);
            }
            code.extend([op as u8, if memory { 0x3b } else { 0xf9 }, 0xc3]);
            let mut v = vm(&code);
            let n = if (0x60..=0x62).contains(&op) { 4 } else { 8 };
            let end = v.image.main_len;
            v.image.mem[end - n..end].copy_from_slice(&b.to_le_bytes()[..n]);
            v.cpu.gpr[3] = v.image.base + (end - n) as u64;
            v.cpu.x87.stack[7] = pack(a, 17);
            v.cpu.x87.stack[1] = pack(b, 23);
            v.cpu.x87.status = TOP | C0 | C2;
            v.cpu.set_flags(0xad7);
            let flags = v.cpu.flags();
            v.run().unwrap();
            assert_eq!(v.cpu.x87.stack[7], pack(expected, 0xffff), "{code:x?}");
            assert_eq!(v.cpu.x87.stack[1], pack(b, 23));
            assert_eq!(v.cpu.x87.used, 255);
            assert_eq!(v.cpu.x87.status, C0 | C2);
            assert_eq!(v.cpu.flags(), flags);
            if memory {
                v.cpu.gpr[3] += 1;
                v.cpu.x87.status = TOP;
                v.cpu.x87.used = 1;
                assert!(v.run().unwrap_err().contains("memory access"), "{code:x?}");
                assert_eq!(v.cpu.x87.stack[7], pack(expected, 0xffff));
                assert_eq!(v.cpu.x87.used, 1);
                assert_eq!(v.cpu.x87.status, TOP);
            }
        }
    }
}

#[test]
fn shift_counts_use_the_whole_qword() {
    let a = 0x80134567fedcba98u64;
    for (op, bits, group) in [
        (0xf1, 16, 6),
        (0xf2, 32, 6),
        (0xf3, 64, 6),
        (0xd1, 16, 2),
        (0xd2, 32, 2),
        (0xd3, 64, 2),
        (0xe1, 16, 4),
        (0xe2, 32, 4),
    ] {
        let mask = u64::MAX >> (64 - bits);
        for count in [
            0u64,
            1,
            bits - 1,
            bits,
            bits + 1,
            128,
            255,
            256,
            0x8000000000000001,
        ] {
            let n = count.min(bits);
            let mut expected = 0;
            for lane in 0..64 / bits {
                let x = (a >> (lane * bits)) & mask;
                let y = match group {
                    6 => x.checked_shl(n as u32).unwrap_or(0),
                    2 => x.checked_shr(n as u32).unwrap_or(0),
                    _ => (((x << (64 - bits)) as i64) >> (64 - bits + n.min(bits - 1))) as u64,
                };
                expected |= (y & mask) << (lane * bits);
            }
            let mut forms = vec![vec![0x0f, op, 0xc1, 0xc3], vec![0x0f, op, 3, 0xc3]];
            if count < 256 {
                forms.push(vec![
                    0x0f,
                    0x71 + (op & 3) - 1,
                    0xc0 + 8 * group,
                    count as u8,
                    0xc3,
                ]);
            }
            for code in forms {
                let mut v = vm(&code);
                v.cpu.x87.stack[0] = pack(a, 0);
                v.cpu.x87.stack[1] = pack(count, 7);
                v.cpu.gpr[3] = v.image.gs + 0x403;
                v.image.put64(v.cpu.gpr[3], count).unwrap();
                v.cpu.set_flags(0xad7);
                let flags = v.cpu.flags();
                v.run().unwrap();
                assert_eq!(
                    v.cpu.x87.stack[0],
                    pack(expected, 0xffff),
                    "{code:x?} {count}"
                );
                assert_eq!(v.cpu.flags(), flags);
            }
        }
    }
}

#[test]
fn align_shuffle_and_extract() {
    let a = 0x123456789abcdef0;
    let b = 0x1122334455667788;
    for n in [0, 1, 7, 8, 9, 15, 16, 255] {
        let mut v = vm(&[0x0f, 0x3a, 0x0f, 0xc1, n, 0xc3]);
        v.cpu.x87.stack[0] = pack(a, 0);
        v.cpu.x87.stack[1] = pack(b, 1);
        v.run().unwrap();
        let joined = (u128::from(a) << 64) | u128::from(b);
        assert_eq!(
            v.cpu.x87.stack[0],
            pack(
                joined.checked_shr(8 * u32::from(n)).unwrap_or(0) as u64,
                0xffff
            )
        );
    }
    let mut v = vm(&[
        0x0f, 0x6e, 0xc0, // movd mm0,eax
        0x0f, 0xc4, 0xc3, 0xff, // pinsrw mm0,ebx,3
        0x0f, 0x70, 0xc8, 0x1b, // pshufw mm1,mm0,reverse
        0x0f, 0xc5, 0xd1, 0xfc, // pextrw edx,mm1,0
        0x0f, 0xd7, 0xc9, // pmovmskb ecx,mm1
        0x0f, 0x7e, 0xc8, // movd eax,mm1
        0xc3,
    ]);
    v.cpu.gpr[0] = a;
    v.cpu.gpr[3] = b;
    v.cpu.gpr[1] = u64::MAX;
    v.cpu.gpr[2] = u64::MAX;
    v.run().unwrap();
    assert_eq!(v.cpu.x87.stack[1], pack(0xdef09abc00007788, 0xffff));
    assert_eq!(v.cpu.gpr[2], 0x7788);
    assert_eq!(v.cpu.gpr[1], 0xf1);
    assert_eq!(v.cpu.gpr[0], 0x7788);
}

#[test]
fn packed_chain_aliases_and_faults() {
    let mut v = vm(&[
        0x0f, 0x38, 0x0b, 0xc0, // pmulhrsw mm0,mm0
        0x0f, 0x6f, 0xc8, // movq mm1,mm0
        0x0f, 0xf5, 0xc1, // pmaddwd mm0,mm1
        0x0f, 0x77, // emms
        0x0f, 0xfc, 3, // paddb mm0,[rbx]
        0xc3,
    ]);
    v.cpu.x87.stack[0] = pack(0x8000800080008000, 0);
    v.cpu.gpr[3] = 0;
    v.cpu.x87.status = TOP | C2;
    assert!(v.run().unwrap_err().contains("memory access"));
    assert_eq!(v.cpu.x87.stack[0], pack(0x8000000080000000, 0xffff));
    assert_eq!(v.cpu.x87.stack[1], pack(0x8000800080008000, 0xffff));
    assert_eq!(v.cpu.x87.used, 0);
    assert_eq!(v.cpu.x87.status, C2);
}

#[test]
fn shuffle_all_controls() {
    let x = 0x1756234534984312;
    for control in 0..=255u8 {
        let mut v = vm(&[0x0f, 0x70, 0xc0, control, 0xc3]);
        v.cpu.x87.stack[0] = pack(x, 9);
        let expected = (0..4).fold(0, |r, j| {
            let src = (control >> (2 * j)) & 3;
            r | ((x >> (16 * src)) & 65535) << (16 * j)
        });
        v.run().unwrap();
        assert_eq!(v.cpu.x87.stack[0], pack(expected, 0xffff), "{control:x}");
    }
}

#[test]
fn narrow_moves_and_pending_exception() {
    let mut v = vm(&[
        0x0f, 0x6e, 0x03, // movd mm0,[rbx]
        0x0f, 0xc4, 0x43, 0x02, 0xfe, // pinsrw mm0,[rbx+2],2
        0x0f, 0x7e, 0x43, 0xfc, // movd [rbx-4],mm0
        0xc3,
    ]);
    let end = v.image.main_len;
    v.image.mem[end - 4..end].copy_from_slice(&0xfedcba98u32.to_le_bytes());
    v.cpu.gpr[3] = v.image.base + (end - 4) as u64;
    v.run().unwrap();
    assert_eq!(v.cpu.x87.stack[0], pack(0xfedcfedcba98, 0xffff));
    assert_eq!(
        v.image.read64(v.cpu.gpr[3] - 4).unwrap(),
        0xfedcba98fedcba98
    );

    let mut v = vm(&[0x0f, 0xfd, 3, 0xc3]);
    v.cpu.x87.status = TOP | 128;
    v.cpu.x87.stack[0] = pack(123, 4);
    v.cpu.gpr[3] = 0;
    assert_eq!(v.run().unwrap_err(), "unmasked x87 exception");
    assert_eq!(v.cpu.x87.status, TOP | 128);
    assert_eq!(v.cpu.x87.stack[0], pack(123, 4));
    assert_eq!(v.cpu.x87.used, 0);
}
