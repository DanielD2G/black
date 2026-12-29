//! Random runs of stack operations as parallel guests get them, against the
//! same instructions compiled one by one. The stack ends at a page without
//! access, and at one that cannot be written, so every push, pop and slot also
//! faults in the middle of a run.
use crate::{
    jit2::{Cpu, ExitKind, SHIPPED, aot, compile, diff::flag_mask, flow, memory, order},
    pe::Image,
};
use iced_x86::{Decoder, Mnemonic};

const PAGE: usize = 16384;
/// All that a 32-bit program can name, plus the longest displacement.
const SPAN: usize = (1 << 32) + 2 * PAGE;

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u8 {
        (self.next() % n) as u8
    }
}

/// One page of stack in a range that nothing else can touch, with one more
/// page in front of it.
struct Stack(*mut u8);

impl Stack {
    fn new() -> Self {
        let flags = libc::MAP_PRIVATE | libc::MAP_ANON;
        // SAFETY: a fresh anonymous mapping, released only in Drop.
        unsafe {
            let p = std::ptr::null_mut();
            let p = libc::mmap(p, PAGE + SPAN, libc::PROT_NONE, flags, -1, 0);
            assert_ne!(p, libc::MAP_FAILED);
            let p = p.byte_add(PAGE);
            let rw = libc::PROT_READ | libc::PROT_WRITE;
            assert_eq!(libc::mprotect(p, 2 * PAGE, rw), 0);
            assert_eq!(libc::mprotect(p, PAGE, libc::PROT_READ), 0);
            Self(p.cast())
        }
    }
    fn bytes(&mut self) -> &mut [u8] {
        // SAFETY: the middle page is mapped for reading and writing.
        unsafe { std::slice::from_raw_parts_mut(self.0.add(PAGE), PAGE) }
    }
}

impl Drop for Stack {
    fn drop(&mut self) {
        // SAFETY: nothing keeps an address into the mapping.
        unsafe { libc::munmap(self.0.sub(PAGE).cast(), PAGE + SPAN) };
    }
}

// Any register but RSP.
fn reg(r: &mut Random) -> u8 {
    [0, 1, 2, 3, 5, 6, 7][r.below(7) as usize]
}

fn instruction(r: &mut Random, wide: bool) -> Vec<u8> {
    let mut out = form(r, wide);
    if wide && r.below(4) == 0 {
        // The other eight registers, or the low byte of RSP and its neighbours.
        let high = r.below(2) << 2;
        match out[0] {
            0x48 => out[0] |= 4,
            0x50..=0x5f => out.insert(0, 0x41),
            0x0f | 0x88 | 0x8a => out.insert(0, 0x40 | high),
            0x66 | 0xf2 | 0xf3 => out.insert(1, 0x44),
            _ => (),
        }
    }
    out
}

fn form(r: &mut Random, wide: bool) -> Vec<u8> {
    let word = if wide { 8 } else { 4 };
    let (a, b, x) = (reg(r), reg(r), r.below(4));
    let slot = (r.below(24).wrapping_sub(12)).wrapping_mul(word);
    let move_by = (1 + r.below(6)) * word;
    let w = |bytes: &[u8]| {
        let mut out = vec![];
        if wide {
            out.push(0x48);
        }
        out.extend(bytes);
        out
    };
    // Beyond what LDUR and LDAPUR reach, with every alignment.
    let far = |r: &mut Random, op: &[u8]| {
        let mut to = (r.next() % 18000) as i32 - 9000;
        if r.below(4) != 0 {
            to &= -16;
        }
        let mut out = op.to_vec();
        out.push(0x85 | x << 3);
        out.extend(to.to_le_bytes());
        out
    };
    // Mostly aligned slots.
    let any = slot.wrapping_add(if r.below(4) == 0 { r.below(16) } else { 0 });
    // Moves of the stack often follow each other.
    let forms = [20, 62, FORMS][r.below(3) as usize];
    match r.below(forms) {
        0..=5 => vec![0x50 | a],
        6 => vec![0x6a, slot],
        7 => vec![0x68, slot, a, b, slot],
        8 => vec![0xff, 0x75, slot],       // push [rbp+n]
        9 => vec![0xff, 0x74, 0x24, slot], // push [rsp+n]
        10..=12 => vec![0x58 | a],
        13 => w(&[0x83, 0xec, move_by]),             // sub rsp,n
        14 => w(&[0x83, 0xc4, move_by]),             // add rsp,n
        15 => w(&[0x8d, 0x64, 0x24, slot]),          // lea rsp,[rsp+n]
        16 => w(&[0x89, 0xe5]),                      // mov rbp,rsp
        17 => w(&[0x89, 0xec]),                      // mov rsp,rbp
        18 => vec![0xc9],                            // leave
        19 => w(&[0x8d, 0x44 | a << 3, 0x24, slot]), // lea a,[rsp+n]
        20 => w(&[0x8b, 0x44 | a << 3, 0x24, slot]),
        21 => w(&[0x89, 0x44 | a << 3, 0x24, slot]),
        22 => w(&[0x8b, 0x45 | a << 3, slot]), // mov a,[rbp+n]
        23 => w(&[0x89, 0x45 | a << 3, slot]),
        24 => vec![0xf2, 0x0f, 0x10 | b & 1, 0x44 | x << 3, 0x24, slot], // movsd
        25 => vec![0x0f, 0x10 | b & 1, 0x44 | x << 3, 0x24, slot],       // movups
        26 => vec![0xf2, 0x0f, 0x10 | b & 1, 0x45 | x << 3, slot],
        27 => w(&[
            [0x89, 0x01, 0x85, 0x39][r.below(4) as usize],
            0xc0 | b << 3 | a,
        ]),
        28 => vec![0xb8 | a, slot, 0, 0, 0],
        29 => vec![0x0f, 0x54, 0x44 | x << 3, 0x24, slot], // andps x,[rsp+n]
        30 => vec![0x0f, 0x10 | b & 1, 0x44 | x << 3, 0x24, slot & !15],
        31 => vec![0x66, 0x0f, 0x2e, 0x44 | x << 3, 0x24, slot], // ucomisd
        32 => vec![0xf2, 0x0f, 0x2c, 0x44 | a << 3, 0x24, slot], // cvttsd2si
        33 => vec![0xc7, 0x44, 0x24, slot, a, b, slot, x],       // mov dword [rsp+n],imm
        34 => vec![[0x54, 0x5c][usize::from(x == 0)]],           // push rsp, pop rsp
        35 => w(&[0x89, 0xe0 | a]),                              // mov a,rsp
        36 => w(&[0x83, 0xe4, 0xf0]),                            // and rsp,-16
        37 => far(r, &[0xf2, 0x0f, 0x10 | b & 1]),               // movsd [rbp+n]
        38 => far(r, &[0xf3, 0x0f, 0x10 | b & 1]),               // movss
        39 => far(r, &[0x0f, 0x10 | b & 1]),                     // movups
        40 => far(r, &w(&[0x89 | b & 2])),                       // mov
        41 => far(r, &[0x0f, [0xb6, 0xbf][usize::from(b & 1)]]), // movzx, movsx
        42 => vec![0xf2, 0x0f, 0x58, 0x45 | x << 3, slot | 1],   // addsd x,[rbp+n]
        43..=44 => {
            // add, or, adc, sbb, and, sub, xor, cmp [rbp+n],a
            w(&[r.below(8) << 3 | 1, 0x45 | a << 3, any])
        }
        45 => w(&[0xff, 0x45 | (b & 1) << 3, any]), // inc, dec [rbp+n]
        46 => w(&[0xf7, 0x55 | (b & 1) << 3, any]), // not, neg [rbp+n]
        47 => w(&[0xc1, 0x65, any, r.below(8)]),    // shl [rbp+n],k
        48 => vec![0x0f, 0x90 | r.below(16), 0x45, any], // setcc [rbp+n]
        49 => vec![0xf2, 0x0f, 0x2a, 0x45 | x << 3, any], // cvtsi2sd x,[rbp+n]
        50..=53 => {
            // mov, sqrt, add, mul, cvt, sub, min, div of doubles or floats
            let op = b"\x10\x51\x58\x59\x5a\x5c\x5d\x5e"[r.below(8) as usize];
            vec![0xf2 | r.below(2), 0x0f, op, 0xc0 | x << 3 | r.below(4)]
        }
        54 => vec![0xf2 | r.below(2), 0x0f, 0x2a, 0xc0 | x << 3 | a], // cvtsi2sd, cvtsi2ss
        55 => {
            // movlhps, movaps, xorps, addps, or a register with itself
            let op = b"\x16\x28\x57\x58"[r.below(4) as usize];
            let y = if r.below(3) == 0 { x } else { r.below(4) };
            vec![0x0f, op, 0xc0 | x << 3 | y]
        }
        56 => vec![0x66, 0x0f, 0x6e, 0xc0 | x << 3 | a], // movd
        57 => vec![0xf3, 0x0f, 0x7e, 0xc0 | x << 3 | r.below(4)], // movq
        58 => far(r, &[0xf2, 0x0f, 0x2a]),               // cvtsi2sd x,[rbp+n]
        59..=61 => vec![0x70 | r.below(10), 0],          // jcc to the next one
        62..=64 => w(&[0x83, 0xc0 | r.below(8) << 3 | a, slot]), // group 1
        65 => {
            // rol, ror, shl, shr, sar a,k
            let op = [0, 1, 4, 5, 7][r.below(5) as usize];
            w(&[0xc1, 0xc0 | op << 3 | a, r.below(33)])
        }
        66 => w(&[
            [0xff, 0xf7][usize::from(b & 1)],
            0xc0 | (b & 1) << 4 | (x & 1) << 3 | a,
        ]),
        67 => w(&[0x8d, 0x40 | a << 3 | b, slot]), // lea a,[b+n]
        68 => w(&[0x8d, 0x44 | a << 3, x << 6 | reg(r) << 3 | b, slot]),
        69 => vec![0x88 | b & 2, 0x44 | a << 3, 0x24, any], // mov [rsp+n],r8
        70 => vec![0x66, 0x89 | b & 2, 0x44 | a << 3, 0x24, any], // and r16
        71 => vec![0x66, 0x50 | (b & 1) << 3 | a],          // push, pop r16
        72 => w(&[0x0f, 0xb6 | b & 1 | (x & 1) << 3, 0xc0 | a << 3 | reg(r)]),
        73 => w(&[0x0f, 0x40 | r.below(16), 0xc0 | a << 3 | b]), // cmovcc
        74 => w(&[0x0f, 0x40 | r.below(16), 0x44 | a << 3, 0x24, slot]),
        75 => w(&[0x0f, 0xaf, 0xc0 | a << 3 | b]), // imul a,b
        76 => w(&[0x6b, 0xc0 | a << 3 | b, slot]), // imul a,b,k
        77 => w(&[0x83, 0x7c, 0x24, any, b]),      // cmp [rsp+n],k
        78 => vec![0xf6, 0x44, 0x24, any, b << 4], // test byte [rsp+n],k
        79 => vec![0x64 | x & 1, 0x8b, 0x44 | a << 3, 0x24, slot], // fs, gs
        80 => vec![0x64 | x & 1, 0x89, 0x44 | a << 3, 0x24, slot],
        81 => w(&[0x8b, 0x44 | a << 3, x << 6 | b << 3 | 4, slot]), // [rsp+b*n+k]
        82 => w(&[0x89, 0x44 | a << 3, x << 6 | b << 3 | 4, slot]),
        83 => vec![
            0xc5,
            0xf8 | (x & 1) << 2,
            0x10 | b & 1,
            0x44 | x << 3,
            0x24,
            slot,
        ], // vmovups
        84 => vec![0xc5, 0xfb, 0x58, 0x44 | x << 3, 0x24, slot], // vaddsd x,xmm0,[rsp+n]
        85 => w(&[0x87, 0x44 | a << 3, 0x24, slot]),             // xchg [rsp+n],a
        86 => vec![0xf0, 0x0f, 0xc1, 0x44 | a << 3, 0x24, slot], // lock xadd
        87 => w(&[0x99]),                                        // cdq, cqo
        88 => w(&[0x98]),                                        // cwde, cdqe
        89 => w(&[0x89, 0xc4 | a << 3]),                         // mov rsp,a
        90 => w(&[[0x01, 0x09, 0x21, 0x29][x as usize], 0xc4 | a << 3]), // add rsp,a
        91 => w(&[0x39, 0xe0 | a]),                              // cmp a,rsp
        92 => w(&[0x3b, 0x64, 0x24, slot]),                      // cmp rsp,[rsp+n]
        93 => vec![0x0f, 0x28 | b & 1, 0x44 | x << 3, 0x24, slot & !15], // movaps
        94 => vec![0x0f, 0x90 | r.below(16), 0xc0 | a],          // setcc r8
        95 => w(&[0x11 | (b & 1) << 3, 0xc0 | a << 3 | reg(r)]), // adc, sbb
        96 => w(&[0x89, 0x64, 0x24, slot]),                      // mov [rsp+n],rsp
        97 => {
            // mov esp,k: a stack pointer that wraps
            let mut out = vec![0xbc];
            out.extend(i32::from(slot as i8).to_le_bytes());
            out
        }
        98..=105 => vec![
            [0xdd, 0xdd, 0xd9, 0xdb, 0xdc, 0xd8][r.below(6) as usize],
            0x44,
            0x24,
            slot,
        ],
        106..=109 => vec![
            [0xdd, 0xdd, 0xd9, 0xdb][r.below(4) as usize],
            0x5c,
            0x24,
            slot,
        ],
        110 => vec![
            0xd9,
            [0xc0, 0xc9, 0xee, 0xe8, 0xe0, 0xc1][r.below(6) as usize],
        ],
        111 => vec![0xde, [0xc1, 0xc9, 0xe9][r.below(3) as usize]], // faddp, fmulp, fsubp
        112 => vec![0xdf, 0xe0],                                    // fnstsw ax
        _ => vec![0x70 | r.below(16), JUMP],                        // jcc over a few
    }
}

const FORMS: u64 = 118;
/// The distance of a branch until the length of what follows is known.
const JUMP: u8 = 0x7f;

/// Leave out what would find too few or too many values on the x87 stack.
fn balanced(list: &mut Vec<Vec<u8>>, depth: &mut i32) {
    list.retain(|i| {
        let (need, turn) = match i[..] {
            [0xdf, 0xe0] => (0, 0),
            [0xd9, 0xee | 0xe8] => (0, 1),
            [0xd9, 0xc0] => (1, 1),
            [0xd9, 0xc1] => (2, 1),
            [0xd9, 0xe0] => (1, 0),
            [0xd9, 0xc9] => (2, 0),
            [0xde, _] => (2, -1),
            [0xdc | 0xd8, ..] => (1, 0),
            [0xd9..=0xdd, 0x5c, ..] => (1, -1),
            [0xd9..=0xdd, 0x44, ..] => (0, 1),
            _ => return true,
        };
        let fits = *depth >= need && *depth + turn <= 8;
        *depth += if fits { turn } else { 0 };
        fits
    });
}

/// A few instructions, whose branches stay among them.
fn block(r: &mut Random, wide: bool, most: u64, depth: &mut i32) -> Vec<Vec<u8>> {
    let mut list = (0..r.below(most)).map(|_| instruction(r, wide)).collect();
    balanced(&mut list, depth);
    for n in 0..list.len() {
        if let [0x70..=0x7f, JUMP] = list[n][..] {
            let over = r.below(5) as usize;
            let rest = list[n + 1..].iter().take(over);
            list[n][1] = rest.map(Vec::len).sum::<usize>() as u8;
        }
    }
    list
}

fn program(r: &mut Random, wide: bool) -> Vec<Vec<u8>> {
    let mut depth = 0;
    let mut list = block(r, wide, 16, &mut depth);
    if r.below(3) == 0 {
        // A small function, called by its address or through a register.
        let mut leaf = block(r, wide, 6, &mut depth);
        if r.below(3) == 0 {
            leaf.push(b"\xc9".to_vec()); // leave
        }
        leaf.push([&b"\xc3"[..], b"\xc2\x08\0"][r.below(2) as usize].to_vec());
        let after = block(r, wide, 8, &mut depth);
        let length = |l: &[Vec<u8>]| l.iter().map(Vec::len).sum::<usize>() as u32;
        let to = length(&after) + 5;
        if r.below(2) == 0 {
            list.push([&[0xe8][..], &to.to_le_bytes()].concat());
        } else {
            let at = START as u32 + length(&list) + 7 + to;
            list.push([&[0xb8][..], &at.to_le_bytes()].concat());
            list.push(b"\xff\xd0".to_vec());
        }
        list.extend(after);
        list.push([&[0xe9][..], &length(&leaf).to_le_bytes()].concat());
        list.extend(leaf);
    }
    let last = [
        &b"\xe8\0\0\0\0"[..],
        b"\xff\xd1",
        b"\xff\x54\x24\x08",
        b"\xc3",
        b"\x90",
    ];
    list.push(last[r.below(5) as usize].to_vec());
    list
}

/// Out of reach of the constants in a program. A CALL or RET into the program
/// itself would end the run one by one too early.
const START: u64 = 1 << 20;

/// The same in both sizes of program.
const FIXED: [&[&[u8]]; 7] = [
    // push rbx; movups xmm1,[rsp+8]; andps xmm1,[rsp+n]: the last one is not
    // part of the run, and cannot use the address of the one before.
    &[
        b"\x53",
        b"\x0f\x10\x4c\x24\x08",
        b"\x0f\x54\x4c\x24\x10",
        b"\x0f\x54\x4c\x24\x14",
        b"\x90",
    ],
    // push rbx; mov esp,ebp; mov ebp,esp; mov esp,ebp: the first MOV is dead,
    // since the second one can read EBP itself. It is no copy of RSP then.
    &[b"\x53", b"\x89\xec", b"\x89\xe5", b"\x89\xec", b"\x90"],
    // push rbx; mov eax,esp; add eax,8: the copy and the sum are fused.
    &[b"\x53", b"\x89\xe0", b"\x83\xc0\x08", b"\x5b", b"\x90"],
    // push rbx; mov eax,esp; shl eax,3; xor eax,ecx: so are these three.
    &[
        b"\x53",
        b"\x89\xe0",
        b"\xc1\xe0\x03",
        b"\x31\xc8",
        b"\x5b",
        b"\x90",
    ],
    // movsd xmm3,[rsp+8]; vaddsd xmm3,xmm0,[rsp+16]; vcvtss2sd xmm3,xmm1,xmm2:
    // what is above the result is not what was above in its register.
    &[
        b"\xf2\x0f\x10\x5c\x24\x08",
        b"\xc5\xfb\x58\x5c\x24\x10",
        b"\xf2\x0f\x10\x5c\x24\x08",
        b"\xc5\xf2\x5a\xda",
        b"\x90",
    ],
    // mov esp,8; lea esp,[esp-16]: that of a 32-bit program wraps, both at a
    // fault and without one.
    &[b"\xbc\x08\0\0\0", b"\x8d\x64\x24\xf0", b"\x53", b"\x90"],
    &[b"\xbc\x08\0\0\0", b"\x8d\x64\x24\xf0", b"\x90"],
];

/// Compile as for one of many guest threads.
fn parallel<T>(flat: bool, f: impl FnOnce() -> T) -> T {
    order::PRESUME.set(true);
    order::set_flat(flat);
    let result = crate::tso::with_mode(1, || memory::concurrent(f));
    order::PRESUME.set(false);
    order::set_flat(false);
    result
}

fn check(wide: bool, flat: bool, unbounded: bool, programs: std::ops::Range<u64>) {
    let mut stack = Stack::new();
    let base = if flat { std::ptr::null_mut() } else { stack.0 };
    let edge = stack.0.addr() as u64 - base.addr() as u64 + PAGE as u64;
    let run = |code: &flow::Published, cpu: &mut Cpu| {
        // SAFETY: a stray access hits the guard pages and leaves the region.
        memory::enter(base, cpu, |base, cpu| unsafe { code.run(cpu, base) })
    };
    let mut module = Image::parse(&crate::tests::pe(&[])).unwrap();
    // The last program parsed decides the mode of the process.
    crate::wow::enable(!wide);
    let count = programs.end - programs.start;
    // What accessed memory while RSP was somewhere else, and how often.
    let mut behind = std::collections::BTreeMap::new();
    let (mut traps, mut inlined, mut held) = (0, 0, 0);
    for seed in programs {
        let mut r = Random(seed);
        let list = match FIXED.get(seed as usize) {
            Some(list) => list.iter().map(|i| i.to_vec()).collect(),
            None => program(&mut r, wide),
        };
        let mut code = vec![];
        let mut starts = vec![0];
        for i in list {
            code.extend(i);
            starts.push(code.len());
        }
        let at = |ip: u64, end: usize| {
            let from = ip.checked_sub(START)? as usize;
            code.get(from..end).map(<[u8]>::to_vec)
        };
        let decode = |n: usize| {
            let bits = if wide { 64 } else { 32 };
            Decoder::new(bits, &code[starts[n]..starts[n + 1]], 0).decode()
        };
        let follow = r.next();
        SHIPPED.set(r.next() & 1 != 0);
        let whole = parallel(flat, || {
            crate::jit2::with_unbounded(unbounded, || {
                let e = compile(
                    START,
                    |ip| at(ip, code.len()).filter(|b| !b.is_empty()),
                    |ip, _| follow >> (ip & 63) & 1 != 0,
                )
                .unwrap();
                aot::round_trip(&mut module, &code, &e)
            })
        });
        SHIPPED.set(false);
        for site in whole.sites.iter().filter(|s| s.stack != 0) {
            let i = decode(starts.binary_search(&((site.ip - START) as usize)).unwrap());
            *behind.entry(i.mnemonic()).or_insert(0) += 1;
            held += u64::from(whole.held.iter().any(|h| h.0 == site.word));
        }
        // The RET of a leaf in the region leaves if it goes somewhere else.
        inlined += u64::from(whole.exits.iter().any(|x| {
            let n = starts.binary_search(&((x.ip - START) as usize));
            matches!(x.kind, ExitKind::Bail(_)) && decode(n.unwrap()).mnemonic() == Mnemonic::Ret
        }));
        let whole = flow::publish_once(&whole);
        let single: Vec<_> = starts
            .windows(2)
            .map(|s| {
                let one = compile(
                    START + s[0] as u64,
                    |ip| at(ip, s[1]).filter(|b| !b.is_empty()),
                    |_, _| false,
                );
                flow::publish_once(&one.unwrap())
            })
            .collect();
        // None for the end of the program, or for somewhere else.
        let find = |ip: u64| {
            let n = starts.binary_search(&(ip.checked_sub(START)? as usize));
            n.ok().filter(|&n| n < single.len())
        };
        for _ in 0..24 {
            for b in stack.bytes() {
                *b = r.next() as u8;
            }
            let near = |r: &mut Random| {
                let at = u64::from(r.below(16)) * 16;
                // Some stacks are not aligned.
                let odd = if r.below(6) == 0 {
                    u64::from(r.below(16))
                } else {
                    0
                };
                match r.below(3) {
                    0 => edge + at + odd,
                    1 => edge + PAGE as u64 - at - odd,
                    _ => edge + PAGE as u64 / 2 + odd,
                }
            };
            let mut cpu = Cpu {
                gpr: std::array::from_fn(|_| {
                    let any = r.next();
                    match any & 3 {
                        0 => any >> 58,
                        1 => near(&mut r),
                        _ => any.rotate_left(24) >> if wide { 0 } else { 32 },
                    }
                }),
                ymm: std::array::from_fn(|_| std::array::from_fn(|_| r.next())),
                mxcsr: 0x1f80,
                x87_control: 0x27f,
                fs: u64::from(r.below(3)) * 16,
                gs: u64::from(r.below(3)) * 16,
                remaining: u64::from(r.below(4)),
                ..Cpu::default()
            };
            cpu.set_flags(r.next() & 0x8d5);
            cpu.gpr[4] = near(&mut r);
            cpu.gpr[5] = near(&mut r);
            let mut expected = cpu.clone();
            let before = stack.bytes().to_vec();
            let ip = run(&whole, &mut cpu);
            let after = stack.bytes().to_vec();
            stack.bytes().copy_from_slice(&before);
            let context = format!(
                "wide={wide} flat={flat} unbounded={unbounded} seed={seed} ip={ip:#x} trap={} {code:02x?}",
                cpu.trap
            );
            let (mut done, mut undefined, mut open) = (0, 0, false);
            let mut at = START;
            loop {
                if at == ip && (done != 0 || cpu.trap != 0) {
                    // A return can lead to an address a second time.
                    let mask = flag_mask(undefined);
                    let same = cpu.gpr == expected.gpr
                        && cpu.ymm == expected.ymm
                        && cpu.flags() & mask == expected.flags() & mask;
                    if same || done >= 64 {
                        break;
                    }
                }
                let Some(n) = find(at) else { break };
                let i = decode(n);
                open = undefined & i.rflags_read() != 0;
                if open {
                    break;
                }
                undefined = undefined & !i.rflags_modified() | i.rflags_undefined();
                at = run(&single[n], &mut expected);
                done += 1;
                assert_eq!(expected.trap, 0, "only one by one: {context}");
            }
            if open {
                // Something depends on a flag that nothing defines.
                continue;
            }
            assert_eq!(at, ip, "{context}");
            assert_eq!(cpu.gpr, expected.gpr, "{context}");
            assert!(wide || cpu.gpr.iter().all(|r| r >> 32 == 0), "{context}");
            let mask = flag_mask(undefined);
            assert_eq!(cpu.flags() & mask, expected.flags() & mask, "{context}");
            assert_eq!(cpu.ymm, expected.ymm, "{context}");
            // A result that only a double had to round, and the flags that a
            // store that faults has raised, which it raises again.
            let own = if cpu.trap == 0 { 32 } else { 63 };
            cpu.x87.status &= expected.x87.status | !own;
            assert_eq!(cpu.x87.occupied(), expected.x87.occupied(), "{context}");
            assert!(after == stack.bytes(), "memory {context}");
            if cpu.trap != 0 {
                traps += 1;
                assert_eq!(cpu.completed, done as u64, "{context}");
                // The x87 stack is checked ahead of what uses it, and a load can
                // stand before a product. Then both run again.
                let n = find(ip).unwrap();
                let early = cpu.fault == 0 || decode(n).mnemonic() == Mnemonic::Imul;
                if !cpu.jit.unaligned && !early {
                    run(&single[n], &mut expected);
                    assert_eq!(expected.trap, 1, "only the region: {context}");
                }
            }
        }
    }
    println!("{traps} faults, {inlined} leaves, {held} with x87 values, {behind:?}");
    if count >= PROGRAMS && order::features() & 3 == 3 {
        // The programs reach what they are for.
        assert!(traps > count && inlined > count / 20 && held > count / 50);
        assert!(behind.len() > 20);
    }
}

const PROGRAMS: u64 = 400;

/// `BLACK_FUZZ_PROGRAMS` and `BLACK_FUZZ_SEED` reach further.
fn programs() -> std::ops::Range<u64> {
    let read = |name, or| std::env::var(name).map_or(or, |n| n.parse().unwrap());
    let from = read("BLACK_FUZZ_SEED", 0);
    from..from + read("BLACK_FUZZ_PROGRAMS", PROGRAMS)
}

#[test]
fn a_run_moves_rsp_once_and_its_fault_sites_know_the_distance() {
    if order::features() & 3 != 3 {
        return;
    }
    let build = |code: &[u8]| {
        let e = parallel(true, || {
            compile(
                0,
                |ip| Some(code.get(ip as usize..)?.to_vec()),
                |_, _| false,
            )
            .unwrap()
        });
        let moves = e
            .words
            .iter()
            .filter(|&&w| w & 0x3f80_03ff == 0x1100_018c)
            .count();
        (moves, e.sites.iter().map(|s| s.stack).collect::<Vec<_>>())
    };
    // push rbx; push rsi; mov rcx,[rbp+8]; push rcx; call rel32
    let call = b"\x53\x56\x48\x8b\x4d\x08\x51\xe8\0\x01\0\0";
    assert_eq!(build(call), (1, vec![0, -8, -16, -16, -24]));
    // pop rsi; pop rbx; mov rsp,rbp; pop rbp; ret
    let epilogue = b"\x5e\x5b\x48\x89\xec\x5d\xc3";
    assert_eq!(build(epilogue), (2, vec![0, 8, 0, 0]));
    // push rbx; cmp ecx,edx; je +0; push rsi. An exit sees RSP itself.
    let exit = b"\x53\x39\xd1\x74\0\x56";
    assert_eq!(build(exit), (2, vec![0, 0]));
    // push rbx; call [rdi+rcx*8]
    assert_eq!(build(b"\x53\xff\x14\xcf"), (2, vec![0, 0, 0]));
    // push rbx; push fs. Tier two leaves the second to tier one.
    assert_eq!(build(b"\x53\x0f\xa0"), (1, vec![0]));
}

#[test]
fn runs_of_stack_operations_match_single_ones() {
    for unbounded in [false, true] {
        check(true, false, unbounded, programs());
        check(true, true, unbounded, programs());
    }
}

#[test]
fn runs_of_stack_operations_match_single_ones_in_32_bits() {
    // The size of the program is a property of the process.
    const CHILD: &str = "BLACK_TEST_NARROW_STACK";
    if std::env::var_os(CHILD).is_some() {
        for unbounded in [false, true] {
            check(false, false, unbounded, programs());
        }
        return;
    }
    let name = "jit2::stack::tests::runs_of_stack_operations_match_single_ones_in_32_bits";
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name])
        .env(CHILD, "1")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}
