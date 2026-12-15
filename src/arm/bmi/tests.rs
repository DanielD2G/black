use crate::tests::vm;

const VALUES: [u64; 19] = [
    0,
    1,
    2,
    3,
    31,
    32,
    63,
    64,
    127,
    255,
    256,
    0x1f01,
    0x2000,
    0x4040,
    0xff04,
    1 << 31,
    1 << 63,
    0x8123_779f_5566_8822,
    u64::MAX,
];

fn shuffle(value: u64, mask: u64, deposit: bool) -> u64 {
    let (mut packed, mut answer) = (0, 0);
    for bit in 0..64 {
        if mask & (1 << bit) != 0 {
            let (from, to) = if deposit {
                (packed, bit)
            } else {
                (bit, packed)
            };
            answer |= ((value >> from) & 1) << to;
            packed += 1;
        }
    }
    answer
}

#[test]
fn bmi_widths_flags_memory_and_register_aliasing() {
    for wide in [false, true] {
        let bits: u64 = if wide { 64 } else { 32 };
        let mask = u64::MAX >> (64 - bits);
        for (op, pp, extension) in [
            (0xf2, 0, 0),
            (0xf3, 0, 1),
            (0xf3, 0, 2),
            (0xf3, 0, 3),
            (0xf5, 0, 0),
            (0xf5, 2, 0),
            (0xf5, 3, 0),
            (0xf6, 3, 0),
            (0xf7, 0, 0),
        ] {
            for mem in [false, true] {
                for dst in [0u8, 3, 6] {
                    let vex = if op == 0xf3 { dst } else { 6 };
                    let reg = if op == 0xf3 { extension } else { dst };
                    let code = [
                        0x49,
                        0x8b,
                        0xd0,
                        0xc4,
                        0xe2,
                        ((15 - vex) << 3) | pp | (u8::from(wide) << 7),
                        op,
                        if mem { 3 } else { 0xc3 } | reg << 3,
                        0xc3,
                    ];
                    let mut v = vm(&code);
                    let addr = v.image.gs + 0x705;
                    for x in VALUES {
                        for y in VALUES {
                            v.cpu.gpr[3] = if mem { addr } else { x };
                            v.cpu.gpr[6] = y;
                            v.cpu.gpr[8] = y;
                            v.image.put64(addr, x).unwrap();
                            let x = x & mask;
                            let y = y & mask;
                            let index = y & 255;
                            let mut carry = false;
                            let mut same_flags = false;
                            let answer = match (op, pp, extension) {
                                (0xf2, _, _) => x & !y,
                                (0xf3, _, 1) => {
                                    carry = x == 0;
                                    x & x.wrapping_sub(1)
                                }
                                (0xf3, _, 2) => {
                                    carry = x == 0;
                                    x ^ x.wrapping_sub(1)
                                }
                                (0xf3, _, 3) => {
                                    carry = x != 0;
                                    x.isolate_lowest_one()
                                }
                                (0xf5, 0, _) => {
                                    carry = index >= bits;
                                    if carry { x } else { x & ((1 << index) - 1) }
                                }
                                (0xf5, _, _) => {
                                    same_flags = true;
                                    shuffle(y, x, pp == 3)
                                }
                                (0xf6, _, _) => {
                                    same_flags = true;
                                    ((u128::from(x) * u128::from(y)) >> bits) as u64
                                }
                                (0xf7, _, _) => {
                                    let len = (y >> 8) & 255;
                                    if index >= bits {
                                        0
                                    } else {
                                        let m = if len >= bits { mask } else { (1 << len) - 1 };
                                        (x >> index) & m
                                    }
                                }
                                _ => unreachable!(),
                            } & mask;
                            v.cpu.set_flags(0xcd5);
                            let flags = v.cpu.flags();
                            v.run().unwrap();
                            assert_eq!(
                                v.cpu.gpr[dst as usize], answer,
                                "{code:x?} x={x:x} y={y:x}"
                            );
                            if op == 0xf6 && dst != 6 {
                                assert_eq!(v.cpu.gpr[6], x.wrapping_mul(y) & mask);
                            }
                            if same_flags {
                                assert_eq!(v.cpu.flags(), flags);
                            } else {
                                let defined = if op == 0xf7 { 0xc41 } else { 0xcc1 };
                                let result = 0x400
                                    | u64::from(carry)
                                    | (u64::from(answer == 0) << 6)
                                    | ((answer >> (bits - 1)) << 7);
                                assert_eq!(
                                    v.cpu.flags() & defined,
                                    result & defined,
                                    "{code:x?} x={x:x} y={y:x}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn bmi_rejects_unmapped_input_before_changing_flags_or_destination() {
    for (op, prefix) in [
        (0xf2, 0xc8),
        (0xf3, 0xf8),
        (0xf5, 0xc8),
        (0xf5, 0xca),
        (0xf6, 0xcb),
        (0xf7, 0xc8),
    ] {
        let mut v = vm(&[
            0xc4,
            0xe2,
            prefix,
            op,
            if op == 0xf3 { 0x0b } else { 3 },
            0xc3,
        ]);
        v.cpu.set_flags(0x8d5);
        let flags = v.cpu.flags();
        v.cpu.gpr[0] = 0xcafe;
        v.cpu.gpr[6] = 0xdead;
        assert!(v.run().unwrap_err().contains("memory access"));
        assert_eq!(v.cpu.flags(), flags);
        assert_eq!(v.cpu.gpr[0], 0xcafe);
        assert_eq!(v.cpu.gpr[6], 0xdead);
    }
}

#[test]
fn immediate_bextr_masks_length_and_index() {
    for wide in [false, true] {
        for ctrl in [0u32, 0x100, 0xffff_0301, 0x201f, 0x413f, 0x8040] {
            let mut code = vec![0x8f, 0xea, if wide { 0xf8 } else { 0x78 }, 0x10, 0xc3];
            code.extend(ctrl.to_le_bytes());
            code.push(0xc3);
            let mut v = vm(&code);
            v.cpu.gpr[3] = u64::MAX;
            let bits: u32 = if wide { 64 } else { 32 };
            let n = bits.saturating_sub(ctrl & 255).min(ctrl >> 8 & 255);
            assert_eq!(v.run(), Ok(if n == 64 { u64::MAX } else { (1 << n) - 1 }));
        }
    }
}
