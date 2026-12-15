use super::detected;
use crate::tests::vm;

fn bytes(state: [u8; 16]) -> [u64; 2] {
    [
        u64::from_le_bytes(state[..8].try_into().unwrap()),
        u64::from_le_bytes(state[8..].try_into().unwrap()),
    ]
}

fn gf(mut a: u8, mut b: u8) -> u8 {
    let mut result = 0;
    for _ in 0..8 {
        if b & 1 != 0 {
            result ^= a;
        }
        b >>= 1;
        a = (a << 1) ^ if a & 128 != 0 { 0x1b } else { 0 };
    }
    result
}

fn substitute(x: u8) -> u8 {
    let inv = (0..254).fold(1, |a, _| gf(a, x));
    (1..=4).fold(inv ^ 0x63, |a, k| a ^ inv.rotate_left(k))
}

fn mix(x: [u8; 16], inverse: bool) -> [u8; 16] {
    let row = if inverse {
        [14, 11, 13, 9]
    } else {
        [2, 3, 1, 1]
    };
    std::array::from_fn(|i| (0..4).fold(0, |a, k| a ^ gf(x[(i & !3) + ((i + k) % 4)], row[k])))
}

#[test]
fn aes_rounds_are_independent_even_if_key_aliases_destination() {
    if !detected!("aes") {
        return;
    }
    let sbox: [u8; 256] = std::array::from_fn(|j| substitute(j as u8));
    let mut inv = [0u8; 256];
    for (k, &x) in sbox.iter().enumerate() {
        inv[x as usize] = k as u8;
    }
    for op in 0xdc..=0xdf {
        let inverse = op >= 0xde;
        let mut v = vm(&[0xc4, 0xe2, 0x7d, op, 0xc9, 0xc3]);
        let mut expected = [0; 4];
        for h in 0..2 {
            let input: [u8; 16] = std::array::from_fn(|j| (37 * j + 115 * h) as u8);
            let key: [u8; 16] = std::array::from_fn(|j| (53 * j + 98 * h + 13) as u8);
            let shifted = std::array::from_fn(|j| {
                let k = (j + if inverse { 12 } else { 4 } * (j % 4)) % 16;
                let x = input[k] as usize;
                if inverse { inv[x] } else { sbox[x] }
            });
            let state = if op & 1 == 0 {
                mix(shifted, inverse)
            } else {
                shifted
            };
            let r = 2 * h..2 * h + 2;
            v.cpu.ymm[0][r.clone()].copy_from_slice(&bytes(input));
            v.cpu.ymm[1][r.clone()].copy_from_slice(&bytes(key));
            expected[r].copy_from_slice(&bytes(std::array::from_fn(|j| state[j] ^ key[j])));
        }
        v.run().unwrap();
        assert_eq!(v.cpu.ymm[1], expected, "{op:x}");
    }
}

#[test]
fn key_schedule_and_inverse_mix_use_the_source_only() {
    if !detected!("aes") {
        return;
    }
    let x: [u8; 16] = std::array::from_fn(|j| (9 + 17 * j) as u8);
    let [a, b] = bytes(x);
    for c in [0, 1, 7, 0x80, 0xff] {
        let mut v = vm(&[
            0xc4, 0xe2, 0x79, 0xdb, 0xc1, 0xc4, 0xe3, 0x79, 0xdf, 0xc9, c, 0xc3,
        ]);
        v.cpu.ymm[0] = [1, 2, 3, 4];
        v.cpu.ymm[1] = [a, b, 7, 8];
        v.run().unwrap();
        let [a, b] = bytes(mix(x, true));
        assert_eq!(v.cpu.ymm[0], [a, b, 0, 0]);
        let word = |k: usize| {
            let w = u32::from_le_bytes(std::array::from_fn(|i| substitute(x[k + i])));
            u64::from(w) | (u64::from(w.rotate_right(8) ^ u32::from(c)) << 32)
        };
        assert_eq!(v.cpu.ymm[1], [word(4), word(12), 0, 0]);
    }
}

#[test]
fn carryless_ignores_other_selector_bits_and_checks_full_memory() {
    if !detected!("pmull") {
        return;
    }
    let a = [
        0xfedcba9876543210,
        0x20179001f6501211,
        0xad54218642d3f197,
        0x8123456789abcdef,
    ];
    let b = [
        0x7000800af15adfef,
        0x839199713319af12,
        0x0d72f395bd48b072,
        0x432187640b7135df,
    ];
    for selector in [0, 1, 16, 17, 0xee, 0xef, 0xfe, 0xff] {
        let mut v = vm(&[0xc4, 0xe3, 0x7d, 0x44, 0xc9, selector, 0xc3]);
        v.cpu.ymm[0] = a;
        v.cpu.ymm[1] = b;
        v.run().unwrap();
        for h in [0, 2] {
            let x = u128::from(a[h + usize::from(selector & 1)]);
            let y = b[h + usize::from((selector >> 4) & 1)];
            let r = (0..64)
                .filter(|j| (y >> j) & 1 == 1)
                .fold(0, |sum, j| sum ^ (x << j));
            assert_eq!(&v.cpu.ymm[1][h..h + 2], &[r as u64, (r >> 64) as u64]);
        }
    }
    let mut v = vm(&[0xc4, 0xe3, 0x7d, 0x44, 0x0b, 0, 0xc3]);
    v.cpu.ymm[1] = b;
    v.cpu.gpr[3] = v.image.base + v.image.main_len as u64 - 16;
    assert!(v.run().unwrap_err().contains("memory access"));
    assert_eq!(v.cpu.ymm[1], b);
}

fn words([a, b, c, d]: [u32; 4]) -> [u64; 4] {
    let pack = |a: u32, b: u32| u64::from(a) << 32 | u64::from(b);
    [pack(c, d), pack(a, b), 0x1100, 0x1122]
}

#[test]
fn sha1_rounds_ignore_high_selector_bits() {
    if !detected!("sha2") {
        return;
    }
    let state = [0x470113cd, 0x921bef19, 0x323641d5, 0xbd1afe8d];
    let message = [0x01dcf805, 0xec9191a9, 0x88a26f22, 0xcd72bc1e];
    for selector in [0, 1, 2, 3, 0xfc, 0xfd, 0xfe, 0xff] {
        let mut v = vm(&[0x0f, 0x3a, 0xcc, 0xca, selector, 0xc3]);
        v.cpu.ymm[1] = words(state);
        v.cpu.ymm[2] = words(message);
        v.run().unwrap();
        let [mut a, mut b, mut c, mut d] = state;
        let mut e = 0;
        for w in message {
            let (f, k) = match selector & 3 {
                0 => ((b & c) ^ (!b & d), 0x5a827999),
                1 => (b ^ c ^ d, 0x6ed9eba1),
                2 => ((b & c) ^ (b & d) ^ (c & d), 0x8f1bbcdc),
                _ => (b ^ c ^ d, 0xca62c1d6),
            };
            let next = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(w)
                .wrapping_add(k);
            (a, b, c, d, e) = (next, a, b.rotate_left(30), c, d);
        }
        assert_eq!(v.cpu.ymm[1], words([a, b, c, d]));
        assert_eq!(v.cpu.ymm[2], words(message));
    }
}

#[test]
fn sha256_implicit_key_is_read_before_destination_write() {
    if !detected!("sha2") {
        return;
    }
    for overlap in [false, true] {
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h]: [u32; 8] = [
            0x7b710199, 0xc318001d, 0xcff0a007, 0x3cd144cf, 0x174bc8cc, 0x179cd132, 0x63c94bf7,
            0x0f280c9d,
        ];
        let mut v = vm(&[0x0f, 0x38, 0xcb, if overlap { 0xc2 } else { 0xca }, 0xc3]);
        let dst = usize::from(!overlap);
        v.cpu.ymm[0] = words([0xfedcba98, 0x01234567, 0x43212345, 0x8902ad7e]);
        v.cpu.ymm[dst] = words([c, d, g, h]);
        v.cpu.ymm[2] = words([a, b, e, f]);
        let key = v.cpu.ymm[0][0];
        v.run().unwrap();
        for w in [key as u32, (key >> 32) as u32] {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add((e & f) ^ (!e & g))
                .wrapping_add(w);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let t2 = s0.wrapping_add((a & b) ^ (a & c) ^ (b & c));
            (a, b, c, d, e, f, g, h) = (t1.wrapping_add(t2), a, b, c, d.wrapping_add(t1), e, f, g);
        }
        assert_eq!(v.cpu.ymm[dst], words([a, b, e, f]));
    }
}

#[test]
fn message_updates_observe_sha1_and_sha256_word_order() {
    if !detected!("sha2") {
        return;
    }
    let [a, b, c, d]: [u32; 4] = [0x2233ab09, 0x7ac8babe, 0x1f77e819, 0x2bb02711];
    let [x, y, z, w]: [u32; 4] = [0x7edd4568, 0x9d198650, 0x7236abc4, 0x308f2147];
    let t = (a ^ y).rotate_left(1);
    let s0 = |v: u32| v.rotate_right(7) ^ v.rotate_right(18) ^ (v >> 3);
    let s1 = |v: u32| v.rotate_right(17) ^ v.rotate_right(19) ^ (v >> 10);
    let lo = d.wrapping_add(s1(y));
    let hi = c.wrapping_add(s1(x));
    for (op, expected) in [
        (0xc8, [a.rotate_left(30).wrapping_add(x), y, z, w]),
        (0xc9, [a ^ c, b ^ d, c ^ x, d ^ y]),
        (
            0xca,
            [
                t,
                (b ^ z).rotate_left(1),
                (c ^ w).rotate_left(1),
                (d ^ t).rotate_left(1),
            ],
        ),
        (
            0xcc,
            [
                a.wrapping_add(s0(w)),
                b.wrapping_add(s0(a)),
                c.wrapping_add(s0(b)),
                d.wrapping_add(s0(c)),
            ],
        ),
        (
            0xcd,
            [a.wrapping_add(s1(hi)), b.wrapping_add(s1(lo)), hi, lo],
        ),
    ] {
        let mut v = vm(&[0x0f, 0x38, op, 0x0b, 0xc3]);
        v.cpu.ymm[1] = words([a, b, c, d]);
        let p = v.image.gs + 0x400;
        let input = words([x, y, z, w]);
        v.cpu.gpr[3] = p;
        v.image.put64(p, input[0]).unwrap();
        v.image.put64(p + 8, input[1]).unwrap();
        v.run().unwrap();
        assert_eq!(v.cpu.ymm[1], words(expected), "{op:x}");
    }
}
