use super::*;

/// RCPPS as x86 computes it, `d` = estimate of 1/`s`, with v`a` and v`b` as
/// scratch. `d` may be `s`; the scratch registers are neither.
///
/// The answer of x86 has 12 bits and depends only on the first 11 bits of the
/// mantissa: it is the reciprocal of the middle of that interval, rounded.
/// Programs refine it with one Newton step and then truncate to an integer.
/// A better estimate ends in another last bit there, so it is not an
/// improvement: 39.0625 refines to 0x3cd1b717 from this value and to
/// 0x3cd1b718 from FRECPE with FRECPS, which puts -120000 / 39.0625 in -3073.
pub(crate) const fn estimate(d: u32, s: u32, a: u32, b: u32) -> [u32; 10] {
    [
        0x4f046400 | a,                    // movi a.4s,#0x80,lsl #24
        0x4ea01c00 | s << 16 | s << 5 | b, // mov b,s
        0x6f2c4400 | a << 5 | b,           // sri b.4s,a.4s,#20: 11 bits and a half
        0x4ea1d800 | s << 5 | d,           // frecpe d,s: infinities and NaN
        0x4f03f600 | a,                    // fmov a.4s,#1.0
        0x6e20fc00 | b << 16 | a << 5 | b, // fdiv b,a,b
        0x4e20e400 | b << 16 | b << 5 | a, // fcmeq a,b,b
        0x6f342400 | b << 5 | b,           // urshr b.4s,b.4s,#12
        0x4f2c5400 | b << 5 | b,           // shl b.4s,b.4s,#12
        0x6ea01c00 | a << 16 | b << 5 | d, // bit d,b,a
    ]
}

impl Emit {
    pub(super) fn reciprocal(&mut self, i: &Instruction) -> Result<()> {
        let root = matches!(i.mnemonic(), M::Rsqrtss | M::Vrsqrtss);
        let src = i.op_count() - 1;
        self.vload(i, src - 1, 0, 0, 16)?;
        self.scalar_source(i, src, 1, false)?;
        // RCPSS and RSQRTSS treat denormal inputs as signed zero regardless of DAZ.
        self.words.extend_from_slice(&[
            0x1e260025, 0x531778a6, 0x120100a7, 0x710000df, 0x1a8500e5, 0x1e2700a1,
        ]);
        // MXCSR.RC does not select the estimate. The FP operations leave NZCV intact.
        self.words
            .extend_from_slice(&[0xd53b4409, 0x9268f52a, 0xeb0a013f, 0x54000040, 0xd51b440a]);
        if root {
            self.emit(0x1e21c021);
        }
        if root {
            self.words.extend_from_slice(&[0x1e2e1002, 0x1e211841]);
        } else {
            self.words.extend_from_slice(&estimate(1, 1, 2, 3));
        }
        self.words
            .extend_from_slice(&[0x54000040, 0xd51b4409, 0x1e260028]);
        if root {
            // Negative normal inputs and negative infinity produce x86 indefinite.
            self.emit(0x2a070108);
        } else {
            self.words
                .extend_from_slice(&[0x53177906, 0x710000df, 0x1a8800e8]);
        }
        self.emit(0x4e041d00);
        self.vstore(i, 0, 0, 16)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::tests::vm;

    /// The estimate from integers alone: 11 bits in, 12 bits out.
    pub(crate) fn table(raw: u32) -> f32 {
        let f = f32::from_bits(raw);
        if f.is_nan() || f.is_infinite() || f == 0. || f.is_subnormal() {
            return 1.
                / if f.is_subnormal() {
                    0f32.copysign(f)
                } else {
                    f
                };
        }
        let middle = 2 * (2048 + (raw >> 12 & 2047)) + 1;
        let estimate = ((1 << 25) / middle).div_ceil(2);
        let power = 2f64.powi(127 - (raw >> 23 & 255) as i32);
        (f64::from(estimate) / 4096. * power).copysign(f64::from(f)) as f32
    }

    fn expected(raw: u32, root: bool) -> u32 {
        let sign = raw & 0x8000_0000;
        let f = f32::from_bits(raw);
        if f.is_nan() {
            return raw | 0x0040_0000;
        }
        if f.is_subnormal() || f == 0. {
            return sign | 0x7f80_0000;
        }
        if root && f < 0. {
            return 0xffc0_0000;
        }
        let value = if root { 1. / f.sqrt() } else { table(raw) };
        if value.is_subnormal() {
            sign
        } else {
            value.to_bits()
        }
    }

    #[test]
    fn packed_reciprocal_is_the_estimate_of_x86() {
        assert_eq!(table(0x3f80_0000).to_bits(), 0x3f7f_f000);
        assert_eq!(table(0x4040_0000).to_bits(), 0x3eaa_a000);
        for (code, lanes) in [
            (&[0x0f, 0x53, 0xc1, 0xc3][..], 4),
            (&[0x0f, 0x53, 0xc9, 0xc3], 4),
            (&[0xc5, 0xf8, 0x53, 0xc1, 0xc3], 4),
            (&[0xc5, 0xfc, 0x53, 0xc1, 0xc3], 8),
        ] {
            let to = usize::from(code[code.len() - 2] == 0xc9);
            let mut v = vm(code);
            let run = |v: &mut crate::vm::Vm, raw: [u32; 8]| {
                v.cpu.ymm[1] = unsafe { std::mem::transmute::<[u32; 8], [u64; 4]>(raw) };
                v.run().unwrap();
                let got: [u32; 8] = unsafe { std::mem::transmute(v.cpu.ymm[to]) };
                for (got, raw) in got.into_iter().zip(raw).take(lanes) {
                    assert_eq!(got, table(raw).to_bits(), "{code:x?}, {raw:#x}");
                }
            };
            run(
                &mut v,
                [
                    0,
                    1 << 31,
                    0x7f80_0000,
                    0xff80_0000,
                    0x7fc0_1234,
                    1 << 30,
                    3,
                    0,
                ],
            );
            for index in (0..2048u32).step_by(8) {
                run(
                    &mut v,
                    std::array::from_fn(|lane| {
                        let i = index + lane as u32;
                        (i & 1) << 31 | (40 + i % 160) << 23 | i << 12 | ((i * 5) & 0xfff)
                    }),
                );
            }
        }
    }

    #[test]
    fn scalar_reciprocal_signs_accuracy_and_merge_sources() {
        for vex in [false, true] {
            for opcode in [0x52, 0x53] {
                for rm in [0xc2, 0xc0, 3] {
                    let code = if vex {
                        [0xc5, 0xf2, opcode, rm, 0xc3]
                    } else {
                        [0xf3, 0x0f, opcode, rm, 0xc3]
                    };
                    let mut v = vm(&code);
                    let addr = v.image.gs + 0x505;
                    v.cpu.gpr[3] = addr;
                    let p = v.image.offset(addr, 4).unwrap();
                    let values = [
                        0,
                        1,
                        0x007f_ffff,
                        0x800000,
                        0x3f800000,
                        // 2^126 may or may not underflow on x86.
                        0x7e000000,
                        0x7f7f_ffff,
                        0x7f800000,
                        0x7fc0abcd,
                        0x7f805432,
                    ];
                    for raw in values
                        .into_iter()
                        .chain((1..255u32).map(|j| (j << 23) | ((j * 0x723d) & 0x7fffff)))
                    {
                        for value in [raw, raw | 0x8000_0000] {
                            let result = expected(value, opcode == 0x52);
                            v.image.mem[p..p + 4].copy_from_slice(&value.to_le_bytes());
                            for rc in 0..4 {
                                v.cpu.ymm[0] = [0x1111_2222_0000_0000 | value as u64, 2, 3, 4];
                                v.cpu.ymm[1] = [0x3333_4444_abc0_0000, 6, 7, 8];
                                v.cpu.ymm[2] = [value as u64, 12, 13, 14];
                                v.cpu.set_flags(0x8d5);
                                let flags = v.cpu.flags();
                                v.cpu.mxcsr = 0x1f80 | rc << 13;
                                let mut want = v.cpu.ymm;
                                if vex {
                                    want[0] = [want[1][0], want[1][1], 0, 0];
                                }
                                want[0][0] = want[0][0] & 0xffff_ffff_0000_0000 | result as u64;
                                v.run().unwrap();
                                assert_eq!(v.cpu.ymm, want, "{code:x?}, {value:#x}, rc={rc}");
                                assert_eq!(v.cpu.flags(), flags);
                                assert_eq!(v.cpu.mxcsr, 0x1f80 | rc << 13);
                            }
                        }
                    }
                }
            }
        }
    }
}
