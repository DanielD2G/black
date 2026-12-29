use super::*;

mod reference;

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0.wrapping_mul(0x2545f4914f6cdd1d)
    }

    /// Usually a number within 2^spread of one, and often with few bits.
    fn raw(&mut self, spread: u64) -> Raw {
        let m = match self.next() >> 60 {
            0 => 0,
            1 => u64::MAX,
            2 => INTEGER,
            3 => INTEGER | self.next() & 255,
            4..8 => (self.next() | INTEGER) & !0 << 11,
            8..10 => (self.next() | INTEGER) & !0 << 40,
            _ => self.next() | INTEGER,
        };
        let sign = self.next() as u16 & SIGN;
        let e = match self.next() >> 59 {
            0 => return pack(m & !INTEGER, sign),
            1 => SPECIAL,
            2 => self.next() as u16 & SPECIAL,
            _ => (BIAS as u64 - spread + self.next() % (2 * spread)) as u16,
        };
        pack(m, e | sign)
    }

    fn control(&mut self) -> u16 {
        0x37f | self.next() as u16 & 0xc00
    }
}

fn same_binary(op: M, x: Raw, y: Raw, cw: u16) {
    let want = reference::binary(op, x, y, cw);
    assert_eq!(binary(op, x, y, cw), want, "{op:?} {x:x?} {y:x?} {cw:x}");
}

fn same_unary(op: M, x: Raw, cw: u16) {
    let want = reference::unary(op, x, cw);
    assert_eq!(unary(op, x, cw), want, "{op:?} {x:x?} {cw:x}");
}

fn random(turns: u64, seed: u64) {
    std::thread::scope(|s| {
        for thread in 1..=4 {
            s.spawn(move || {
                let r = &mut Random(seed.wrapping_mul(thread));
                for turn in 0..turns {
                    let spread = [1, 3, 10, 45, 80][turn as usize % 5];
                    let (x, y, cw) = (r.raw(spread), r.raw(spread), r.control());
                    same_binary(M::Fpatan, x, y, cw);
                    if turn & 1 == 0 {
                        same_binary(M::Fyl2x, x, y, cw);
                        same_binary(M::Fyl2xp1, x, y, cw);
                    }
                    if turn & 3 == 0 {
                        for op in [M::Fsin, M::Fcos, M::Fsincos, M::Fptan, M::F2xm1] {
                            same_unary(op, x, cw);
                        }
                    }
                }
            });
        }
    });
}

#[test]
fn random_values_match_the_reference() {
    random(1_500_000, 0x9e3779b97f4a7c15);
}

#[test]
#[ignore = "a billion results take minutes"]
fn random_values_match_the_reference_long() {
    let time = std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap();
    let seed = time.as_nanos() as u64 | 1;
    println!("seed {seed:#x}");
    random(80_000_000, seed);
}

#[test]
fn quotients_match_the_reference() {
    let r = &mut Random(0xd1342543de82ef95);
    for turn in 0..2_000_000 {
        let mut word = || {
            let v = u128::from(r.next()) << 64 | u128::from(r.next());
            let n = r.next() as u32 & 127;
            let v = match r.next() & 7 {
                0 => v & !0 << 64,
                1 => v | u128::from(u64::MAX),
                2 => !0 >> n,
                3 => 1 << n,
                _ => v >> (n / 2),
            };
            (v >> 2) as i128
        };
        let b = word().max(1);
        let a = word() % b.saturating_mul(2);
        assert_eq!(ratio(a, b), reference::ratio(a, b), "{turn}: {a:x} {b:x}");
    }
}

// The table steps by 1/64: quotients at the steps, half way between two of them
// and next to both.
#[test]
fn arctangent_steps_match_the_reference() {
    for n in 0..=128u64 {
        for near in -40..=40i64 {
            for x in [1 << 7, 3 << 6, 0xff] {
                let y = ((n * x) << 47).wrapping_add_signed(near);
                let (a, b) = (integer((x << 54) as i64), result(y, BIAS + 63, 0));
                let small = if y == 0 {
                    b
                } else {
                    scale(b, integer(-37), 0x37f).0
                };
                for cw in [0x37f, 0x77f, 0xb7f, 0xf7f] {
                    for (x, y) in [(a, b), (b, a), (a, small), (small, a)] {
                        same_binary(M::Fpatan, x, y, cw);
                    }
                }
            }
        }
    }
}

// A shortcut that is never sure of its result would be right and useless.
#[test]
fn shortcuts_are_mostly_certain() {
    let r = &mut Random(0xbf58476d1ce4e5b9);
    let mut unsure = 0;
    for turn in 0..100_000 {
        let d = i128::from(r.next() | INTEGER) << 61;
        let n = (i128::from(r.next() | INTEGER) << 61) >> (1 + turn % 41);
        let (v, error) = near(n, d);
        unsure += u32::from(!certain(v, error));
    }
    assert!(unsure < 1000, "{unsure}");
}

#[test]
fn certain_results_round_the_same_in_the_whole_range() {
    let r = &mut Random(0x94d049bb133111eb);
    let mut sure = 0;
    for _ in 0..200_000 {
        let shift = r.next() % 40;
        // Few bits below the 64 of a result, to be close to both limits.
        let v = (i128::from(r.next() | INTEGER) << 62 | i128::from(r.next() >> 58) << 57) >> shift;
        let v = v + i128::from(r.next() as i32 >> (r.next() & 31));
        let error = u128::from(r.next() >> 33 >> (r.next() & 31));
        if certain(v, error) {
            sure += 1;
            for cw in [0x37f, 0x77f, 0xb7f, 0xf7f] {
                let want = out(v, 0, 0, cw);
                assert_eq!(out(v - error as i128, 0, 0, cw), want, "{v:x} {error:x}");
                assert_eq!(out(v + error as i128, 0, 0, cw), want, "{v:x} {error:x}");
            }
        }
    }
    assert!(sure > 20_000, "{sure}");
}
