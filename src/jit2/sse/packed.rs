use super::*;

fn shuffle(e: &mut Emit, d: u32, s: u32, a: u32, mask: u8) {
    let lane = |n: u32| u32::from((mask >> (2 * n)) & 3);
    if mask == (mask & 3) * 0x55 {
        let dup = 0x4e040400 | lane(0) << 19 | s << 5 | d;
        // A single-entry path cannot enter between the copy and this SHUFPS.
        // Replace only an adjacent register ORR. Fault/exit indices stay stable.
        if a != s && s >= 16 && e.words.last() == Some(&rr(0x4ea01c00, d, s, s)) {
            *e.words.last_mut().unwrap() = dup;
            return;
        }
        if a == s {
            e.emit(dup);
            return;
        }
    }
    match mask {
        0x44 => e.emit(rr(0x4ec03800, d, a, s)), // ZIP1 .2d
        0xee => e.emit(rr(0x4ec07800, d, a, s)), // ZIP2 .2d
        0x88 => e.emit(rr(0x4e801800, d, a, s)), // UZP1
        0xdd => e.emit(rr(0x4e805800, d, a, s)), // UZP2
        0x4e => e.emit(rr(0x6e004000, d, a, s)), // EXT #8
        0xb1 if a == s => e.emit(0x4ea00800 | s << 5 | d), // REV64
        0xe4 if a == s => copy(e, d, s),
        _ => {
            // Keep both inputs intact, including when the destination aliases them.
            copy(e, 1, a);
            for n in 0..4 {
                let src = if n < 2 { a } else { s };
                if n != lane(n) || src != a {
                    insert(e, 4, 1, n, src, lane(n));
                }
            }
            copy(e, d, 1);
        }
    }
}

fn ptest(e: &mut Emit, d: u32, s: u32, live: u32) {
    if live & (RflagsBits::PF | RflagsBits::AF) != 0 {
        e.imm(29, 1);
    }
    if live & (RflagsBits::SF | RflagsBits::OF | RflagsBits::ZF | RflagsBits::CF) == 0 {
        return;
    }
    e.emit(rr(0x4e201c00, 1, d, s));
    e.emit(rr(0x4e601c00, 2, s, d));
    for v in [1, 2] {
        e.emit(0x6e30a800 | v << 5 | v); // UMAXV
        e.emit(0x0e013c00 | v << 5 | (v - 1));
    }
    e.emit(0x7100001f);
    e.emit(0x1a9f17e0); // Z = (d & s) == 0
    e.emit(0x7100003f);
    e.emit(0x1a9f07e1); // C = (~d & s) != 0
    e.emit(0x2a000420);
    e.emit(0x53030800);
    e.emit(0xd51b4200);
}

fn widen(e: &mut Emit, d: u32, mut src: u32, m: M) -> bool {
    let (mut bytes, target, unsigned) = match m {
        M::Pmovsxbw => (1, 2, false),
        M::Pmovsxbd => (1, 4, false),
        M::Pmovsxbq => (1, 8, false),
        M::Pmovsxwd => (2, 4, false),
        M::Pmovsxwq => (2, 8, false),
        M::Pmovsxdq => (4, 8, false),
        M::Pmovzxbw => (1, 2, true),
        M::Pmovzxbd => (1, 4, true),
        M::Pmovzxbq => (1, 8, true),
        M::Pmovzxwd => (2, 4, true),
        M::Pmovzxwq => (2, 8, true),
        M::Pmovzxdq => (4, 8, true),
        _ => return false,
    };
    while bytes < target {
        // SXTL/UXTL read the low half before writing, even when d == src.
        e.emit(0x0f00a400 | u32::from(unsigned) << 29 | bytes << 19 | src << 5 | d);
        bytes *= 2;
        src = d;
    }
    true
}

pub(super) fn emit(e: &mut Emit, i: &Instruction, d: u32, s: u32, live: u32) -> bool {
    let m = i.mnemonic();
    let mask = i.immediate8();
    let op = match m {
        M::Haddps => 0x6e20d400,
        M::Haddpd => 0x6e60d400,
        M::Movsldup | M::Movshdup => {
            let op = if m == M::Movshdup {
                0x4e806800
            } else {
                0x4e802800
            };
            e.emit(rr(op, d, s, s));
            return true;
        }
        M::Rcpps => {
            for word in crate::arm::vector::reciprocal::estimate(d, s, 1, 2) {
                e.emit(word);
            }
            return true;
        }
        M::Rsqrtps => {
            e.emit(0x4f03f602); // 1.0
            e.emit(0x6ea1f801 | s << 5);
            e.emit(rr(0x6e20fc00, d, 2, 1));
            return true;
        }
        M::Andps | M::Andpd | M::Pand => 0x4e201c00,
        M::Orps | M::Orpd | M::Por => 0x4ea01c00,
        M::Xorps | M::Xorpd | M::Pxor => 0x6e201c00,
        M::Andnps | M::Andnpd | M::Pandn => {
            e.emit(rr(0x4e601c00, d, s, d));
            return true;
        }
        M::Paddb => 0x4e208400,
        M::Paddw => 0x4e608400,
        M::Paddd => 0x4ea08400,
        M::Paddq => 0x4ee08400,
        M::Psubb => 0x6e208400,
        M::Psubw => 0x6e608400,
        M::Psubd => 0x6ea08400,
        M::Psubq => 0x6ee08400,
        M::Paddsb => 0x4e200c00,
        M::Paddsw => 0x4e600c00,
        M::Paddusb => 0x6e200c00,
        M::Paddusw => 0x6e600c00,
        M::Psubsb => 0x4e202c00,
        M::Psubsw => 0x4e602c00,
        M::Psubusb => 0x6e202c00,
        M::Psubusw => 0x6e602c00,
        M::Pmulhw | M::Pmulhuw | M::Pmaddwd => {
            let op = if m == M::Pmulhuw {
                0x2e60c000
            } else {
                0x0e60c000
            };
            e.emit(rr(op, 1, d, s));
            e.emit(rr(op | 1 << 30, 2, d, s));
            // ADDP wraps the pair sum, UZP2 keeps the high halves.
            e.emit(rr(
                if m == M::Pmaddwd {
                    0x4ea0bc00
                } else {
                    0x4e405800
                },
                d,
                1,
                2,
            ));
            return true;
        }
        M::Pmuldq | M::Pmuludq => {
            e.emit(rr(0x4e801800, 1, d, d));
            e.emit(rr(0x4e801800, 2, s, s));
            e.emit(rr(
                if m == M::Pmuldq {
                    0x0ea0c000
                } else {
                    0x2ea0c000
                },
                d,
                1,
                2,
            ));
            return true;
        }
        M::Pmullw => 0x4e609c00,
        M::Pmulld => 0x4ea09c00,
        M::Pavgb => 0x6e201400,
        M::Pavgw => 0x6e601400,
        M::Pminsb => 0x4e206c00,
        M::Pminsw => 0x4e606c00,
        M::Pminsd => 0x4ea06c00,
        M::Pminub => 0x6e206c00,
        M::Pminuw => 0x6e606c00,
        M::Pminud => 0x6ea06c00,
        M::Pmaxsb => 0x4e206400,
        M::Pmaxsw => 0x4e606400,
        M::Pmaxsd => 0x4ea06400,
        M::Pmaxub => 0x6e206400,
        M::Pmaxuw => 0x6e606400,
        M::Pmaxud => 0x6ea06400,
        M::Pcmpeqb => 0x6e208c00,
        M::Pcmpeqw => 0x6e608c00,
        M::Pcmpeqd => 0x6ea08c00,
        M::Pcmpeqq => 0x6ee08c00,
        M::Pcmpgtb => 0x4e203400,
        M::Pcmpgtw => 0x4e603400,
        M::Pcmpgtd => 0x4ea03400,
        M::Pcmpgtq => 0x4ee03400,
        M::Punpcklbw => 0x4e003800,
        M::Punpcklwd => 0x4e403800,
        M::Punpckldq | M::Unpcklps => 0x4e803800,
        M::Punpcklqdq | M::Unpcklpd => 0x4ec03800,
        M::Punpckhbw => 0x4e007800,
        M::Punpckhwd => 0x4e407800,
        M::Punpckhdq | M::Unpckhps => 0x4e807800,
        M::Punpckhqdq | M::Unpckhpd => 0x4ec07800,
        M::Packsswb | M::Packssdw | M::Packuswb | M::Packusdw => {
            let op = match m {
                M::Packsswb => 0x0e214800,
                M::Packssdw => 0x0e614800,
                M::Packuswb => 0x2e212800,
                _ => 0x2e612800,
            };
            e.emit(op | d << 5 | d);
            if d == s {
                insert(e, 8, d, 1, d, 0);
            } else {
                e.emit(op | 1 << 30 | s << 5 | d);
            }
            return true;
        }
        M::Shufps if e.broadcast_lane.is_some_and(|(r, _)| r == d) => return true,
        M::Shufps | M::Pshufd => {
            shuffle(e, d, s, if m == M::Pshufd { s } else { d }, mask);
            return true;
        }
        M::Shufpd => match mask & 3 {
            0 => 0x4ec03800,
            1 => 0x6e004000,
            2 => {
                insert(e, 8, d, 1, s, 1);
                return true;
            }
            _ => 0x4ec07800,
        },
        M::Pshufb => {
            e.emit(0x4f04e5e1); // MOVI v1.16b, #0x8f
            e.emit(rr(0x4e201c00, 1, s, 1));
            e.emit(rr(0x4e000000, d, d, 1)); // TBL zeroes indices with bit 7 set
            return true;
        }
        M::Pshuflw | M::Pshufhw => {
            let base = if m == M::Pshufhw { 4 } else { 0 };
            let tmp = if d == s { 1 } else { d };
            copy(e, tmp, s);
            for n in 0..4 {
                let lane = u32::from(mask >> (2 * n) & 3);
                if lane != n {
                    insert(e, 2, tmp, base + n, s, base + lane);
                }
            }
            copy(e, d, tmp);
            return true;
        }
        M::Ptest => {
            ptest(e, d, s, live);
            return true;
        }
        _ => return widen(e, d, s, m),
    };
    e.emit(rr(op, d, d, s));
    true
}
