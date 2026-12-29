//! The optimizer and the portable cache use a fixed logical register bank.
//! Color only instruction operands, once, before appending literal pools.
//! This does not change instruction offsets or fault/branch metadata.
const GPR: [u32; 32] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 19, 20, 21, 22, 29, 16, 17, 18, 11, 12, 13, 14, 23, 24, 25,
    26, 27, 28, 15, 30, 31,
];
const SIMD: [u32; 32] = [
    0, 1, 2, 3, 4, 5, 6, 7, 22, 23, 24, 25, 26, 27, 28, 29, 16, 17, 18, 19, 20, 21, 8, 9, 10, 11,
    12, 13, 14, 15, 30, 31,
];

#[inline]
fn field(w: u32, pos: u32, vector: bool) -> u32 {
    let reg = (w >> pos) & 31;
    let bank = if vector { &SIMD } else { &GPR };
    (reg ^ bank[reg as usize]) << pos
}

fn rename(w: u32) -> u32 {
    let g = |pos| field(w, pos, false);
    let v = |pos| field(w, pos, true);
    let delta = match (w >> 25) & 15 {
        // Immediate arithmetic. ADR and MOV wide have no Rn.
        8 | 9 => match (w >> 23) & 7 {
            0 | 1 | 5 => g(0),
            7 => g(0) ^ g(5) ^ g(16), // EXTR
            _ => g(0) ^ g(5),
        },
        // Immediate branches carry no registers except CBZ / TBZ.
        10 | 11 => match w >> 24 {
            0xd6 => g(5),
            0xd5 if w & 0x00100000 != 0 => g(0), // MRS / MSR, not hints
            _ if w & 0x7c000000 == 0x34000000 => g(0),
            _ => 0,
        },
        4 | 6 | 12 | 14 => {
            let vector = w & (1 << 26) != 0;
            let rt = field(w, 0, vector);
            if w & 0x3b000000 == 0x18000000 {
                rt // literal
            } else if w & 0x3a000000 == 0x28000000 {
                rt ^ field(w, 10, vector) ^ g(5) // pair
            } else if w & 0x3f000000 == 0x08000000 {
                rt ^ g(5) ^ g(16) ^ g(10) // exclusive or CAS
            } else if w & 0x3b200000 == 0x38200000 || w & 0x3e800000 == 0x0c800000 {
                rt ^ g(5) ^ g(16) // indexed or LSE
            } else {
                rt ^ g(5)
            }
        }
        5 | 13 => {
            match w & 0x7fe00000 {
                0x5ac00000 => g(0) ^ g(5), // reverse, CLZ
                0x3a400000 | 0x7a400000 => g(5) ^ if w & 0x800 == 0 { g(16) } else { 0 }, // CCMP
                0x3a000000 if w & 0x400 != 0 => g(5), // RMIF / SETF
                _ if w & 0x1f000000 == 0x1b000000 => g(0) ^ g(5) ^ g(10) ^ g(16),
                _ => g(0) ^ g(5) ^ g(16),
            }
        }
        7 | 15 => {
            if w & 0x5f000000 == 0x1f000000 {
                v(0) ^ v(5) ^ v(10) ^ v(16) // scalar fused
            } else if w & 0x5f000000 == 0x1e000000 {
                if w & 0xfc00 == 0 {
                    // Integer/FP conversions and bitwise transfers.
                    match (w >> 16) & 7 {
                        2 | 3 | 7 => v(0) ^ g(5),
                        _ => g(0) ^ v(5),
                    }
                } else if w & 0x1c00 == 0x1000 {
                    v(0) // FMOV immediate
                } else if w & 0x7c00 == 0x4000 {
                    v(0) ^ v(5) // unary FP
                } else if w & 0xfc00 == 0x2000 {
                    v(5) ^ v(16) // FCMP
                } else {
                    v(0) ^ v(5) ^ v(16)
                }
            } else if w & 0x01000000 != 0 {
                if w & 0x400 == 0 {
                    v(0) ^ v(5) ^ v(16)
                }
                // by element
                else if w & 0x00780000 == 0 {
                    v(0)
                }
                // MOVI
                else {
                    v(0) ^ v(5)
                } // shift immediate
            } else if w & 0x00e00400 == 0x400 {
                // SIMD copy. imm5 and imm4 are lane numbers, not registers.
                match (w >> 11) & 15 {
                    1 | 3 if w & 0x20000000 == 0 => v(0) ^ g(5),
                    5 | 7 if w & 0x20000000 == 0 => g(0) ^ v(5),
                    _ => v(0) ^ v(5),
                }
            } else if w & 0x003e0c00 == 0x00200800
                || w & 0x003e0c00 == 0x00300800
                || w & 0xffffcc00 == 0x4e284800
                || w & 0xffffcc00 == 0x5e280800
            {
                v(0) ^ v(5) // SIMD unary, across lanes, AES and SHA
            } else {
                v(0) ^ v(5) ^ v(16)
            }
        }
        _ => 0,
    };
    w ^ delta
}

pub(super) fn remap(words: &mut [u32]) {
    for w in words {
        *w = rename(*w);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_operand_fields_change() {
        let samples = [
            (0x8b0c0362, 0x8b140362), // add x2,x27,RSP
            (0xb400000f, 0xb400001d), // cbz RDI
            (0x35fffe13, 0x35fffe0b), // cbnz R8D,back
            (0xb5fffe13, 0xb5fffe0b), // cbnz R8,back
            (0x10000051, 0x10000051), // adr x17,ready
            (0xd61f0200, 0xd61f0200), // br x16
            (0xf81f8d81, 0xf81f8e81), // str x1,[RSP,#-8]!
            (0xf8408580, 0xf8408680), // ldr x0,[RSP],#8
            (0xd53b421d, 0xd53b420f), // mrs parity,NZCV
            (0x4e284ad6, 0x4e284908), // aese v22.16b,v22.16b
            (0x5e280ad6, 0x5e280908), // sha1h s22,s22
            (0x4e181eb6, 0x4e181da8), // ins v22.d[1],x21
            (0x4eb61ed6, 0x4ea81d08), // mov v22.16b,v22.16b
            (0x6f3f5456, 0x6f3f5448), // sli v22.4s,v2.4s,#31
            (0x541b5f00, 0x541b5f00), // b.eq
            (0xd29b5f0b, 0xd29b5f13), // movz with register-like immediate
        ];
        for (logical, physical) in samples {
            assert_eq!(rename(logical), physical, "{logical:08x}");
            assert_eq!(rename(physical), logical, "{physical:08x}");
        }
        // x18 is platform-reserved. Only the vector bank may use v18.
        assert_eq!(GPR[18], 18);
        for reg in 0..32 {
            assert_eq!(GPR[GPR[reg] as usize], reg as u32);
            assert_eq!(SIMD[SIMD[reg] as usize], reg as u32);
        }
    }
}
