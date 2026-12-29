//! Every instruction whose flags a side exit may have to build, under every
//! condition, on both arms, with and without a reader on the followed path.
use super::*;
use crate::jit2::ir;
use iced_x86::Instruction;

pub(super) const PRODUCERS: &[&[u8]] = &[
    b"\x39\xc8",                     // cmp eax,ecx
    b"\x48\x39\xc8",                 // cmp rax,rcx
    b"\x66\x39\xc8",                 // cmp ax,cx
    b"\x38\xc8",                     // cmp al,cl
    b"\x38\xcc",                     // cmp ah,cl
    b"\x38\xe9",                     // cmp cl,ch
    b"\x83\xf8\x00",                 // cmp eax,0
    b"\x48\x83\xf8\x00",             // cmp rax,0
    b"\x83\xf8\xff",                 // cmp eax,-1
    b"\x48\x3d\x00\x00\x00\x80",     // cmp rax,-2^31
    b"\x3c\x00",                     // cmp al,0
    b"\x3c\x7f",                     // cmp al,127
    b"\x80\xfc\x00",                 // cmp ah,0
    b"\x66\x83\xf8\x00",             // cmp ax,0
    b"\x66\x83\xf8\xf0",             // cmp ax,-16
    b"\x85\xc0",                     // test eax,eax
    b"\x48\x85\xc0",                 // test rax,rax
    b"\x66\x85\xc0",                 // test ax,ax
    b"\x84\xc0",                     // test al,al
    b"\x84\xe4",                     // test ah,ah
    b"\x85\xc8",                     // test eax,ecx
    b"\x84\xc8",                     // test al,cl
    b"\x84\xcc",                     // test ah,cl
    b"\xa8\x04",                     // test al,4
    b"\xa8\x80",                     // test al,128
    b"\xa8\x0f",                     // test al,15
    b"\xf6\xc4\x80",                 // test ah,128
    b"\xf6\xc1\xf0",                 // test cl,240
    b"\x66\xa9\x00\x80",             // test ax,32768
    b"\xa9\x00\x00\x00\x80",         // test eax,2^31
    b"\x48\xa9\x00\x00\x00\x80",     // test rax,-2^31
    b"\x48\xa9\x00\x00\x00\x40",     // test rax,2^30
    b"\x21\xc8",                     // and eax,ecx
    b"\x48\x83\xe0\xf0",             // and rax,-16
    b"\x24\x10",                     // and al,16
    b"\x09\xc8",                     // or eax,ecx
    b"\x09\xc0",                     // or eax,eax
    b"\x48\x31\xc8",                 // xor rax,rcx
    b"\x31\xc0",                     // xor eax,eax
    b"\x30\xc0",                     // xor al,al
    b"\x28\xe4",                     // sub ah,ah
    b"\x30\xc8",                     // xor al,cl
    b"\x01\xc8",                     // add eax,ecx
    b"\x01\xc0",                     // add eax,eax
    b"\x48\x05\x78\x56\x34\x12",     // add rax,0x12345678
    b"\x29\xc8",                     // sub eax,ecx
    b"\x48\x29\xc8",                 // sub rax,rcx
    b"\x29\xc0",                     // sub eax,eax
    b"\x83\xe8\x01",                 // sub eax,1
    b"\x28\xc8",                     // sub al,cl
    b"\xff\xc0",                     // inc eax
    b"\x48\xff\xc8",                 // dec rax
    b"\xfe\xc8",                     // dec al
    b"\xf7\xd8",                     // neg eax
    b"\x83\x7f\x08\x00",             // cmp dword [rdi+8],0
    b"\x48\x83\x7f\x08\x00",         // cmp qword [rdi+8],0
    b"\x80\x7f\x08\x00",             // cmp byte [rdi+8],0
    b"\x80\x7f\x08\x40",             // cmp byte [rdi+8],64
    b"\x66\x83\x7f\x08\x05",         // cmp word [rdi+8],5
    b"\x39\x47\x08",                 // cmp [rdi+8],eax
    b"\x48\x3b\x47\x08",             // cmp rax,[rdi+8]
    b"\x3a\x67\x08",                 // cmp ah,[rdi+8]
    b"\x85\x47\x08",                 // test [rdi+8],eax
    b"\xf6\x47\x08\x10",             // test byte [rdi+8],16
    b"\xf7\x47\x08\x00\x00\x00\x80", // test dword [rdi+8],2^31
    b"\x03\x47\x08",                 // add eax,[rdi+8]
    b"\x48\x2b\x47\x08",             // sub rax,[rdi+8]
    b"\x23\x47\x08",                 // and eax,[rdi+8]
    b"\x83\x47\x08\x01",             // add dword [rdi+8],1
    b"\x0f\xba\xe0\x05",             // bt eax,5
    b"\x48\x0f\xba\xe0\x7f",         // bt rax,127
    b"\x66\x0f\xba\xe0\x1f",         // bt ax,31
    b"\x0f\xba\x67\x08\x2b",         // bt dword [rdi+8],43
    b"\x48\x0f\xba\x67\x08\x3e",     // bt qword [rdi+8],62
    b"\x0f\xa3\xc8",                 // bt eax,ecx
    b"\x48\x0f\xab\xc8",             // bts rax,rcx
    b"\x0f\xb3\xc8",                 // btr eax,ecx
    b"\x0f\xba\xf8\x1f",             // btc eax,31
    b"\x0f\xb3\xc0",                 // btr eax,eax
    b"\x89\xc8\x83\xe0\x07",         // mov eax,ecx; and eax,7
    b"\x89\xc8\x29\xd0",             // mov eax,ecx; sub eax,edx
    b"\xc1\xe1\x03\x31\xc8",         // shl ecx,3; xor eax,ecx
];

#[test]
fn every_exit_has_the_flags_its_path_left_out() {
    let mut h = Harness::new();
    let mut r = Random(SEED);
    let mut stats = Stats::default();
    for mode in [0, 1] {
        for bytes in PRODUCERS {
            // In 32 bits a REX prefix is a DEC, whose PF has no meaning after a BT.
            let undefined = if crate::wow::enabled() {
                undefined(bytes, 0)
            } else {
                0
            };
            for cc in 0x70..0x80 {
                if undefined & reads(cc & 15) != 0 {
                    continue;
                }
                for taken in [true, false] {
                    // mov edx,ebx keeps the flags; xor edx,edx replaces them.
                    for next in [[0x89, 0xda], [0x31, 0xd2]] {
                        let mut bytes = bytes.to_vec();
                        // A second reader finds what the first one left.
                        bytes.extend([cc, 100]);
                        if taken {
                            *bytes.last_mut().unwrap() = 1;
                            bytes.push(0xcc);
                        }
                        bytes.extend(next);
                        let p = Program { bytes, taken };
                        let check = || h.check(&p, r.next(), 12, &mut stats);
                        crate::tso::with_mode(mode, check);
                    }
                }
            }
        }
    }
    assert!(stats.cold > 10_000);
}

/// The flags without a meaning behind `bytes`, if `before` had none ahead.
pub(super) fn undefined(bytes: &[u8], before: u32) -> u32 {
    Decoder::with_ip(64, bytes, entry(), DecoderOptions::NONE)
        .into_iter()
        .fold(before, |u, i| forget(u, &i))
}

/// The flags that a condition looks at.
pub(super) fn reads(cc: u8) -> u32 {
    match cc >> 1 {
        0 => F::OF,
        1 => F::CF,
        2 => F::ZF,
        3 => F::CF | F::ZF,
        4 => F::SF,
        5 => F::PF,
        6 => F::SF | F::OF,
        _ => F::SF | F::OF | F::ZF,
    }
}

/// Code which reads the flags in `mask`, one SETcc each, or all but OF with
/// LAHF. A last bit leaves the others to who called.
fn readers(mask: u32, undefined: u32) -> Vec<u8> {
    let mut bytes = vec![];
    for (n, cc) in [2, 4, 8, 0, 10].into_iter().enumerate() {
        if mask >> n & 1 == 0 {
            continue;
        }
        if crate::wow::enabled() {
            let to = [3, 7, 5, 6, 2][n];
            bytes.extend([0x0f, 0x90 | cc, 0xc0 | to]); // setcc bl, bh, ch, dh or dl
        } else {
            bytes.extend([0x41, 0x0f, 0x90 | cc, 0xc0 | n as u8]); // setcc r8b..r12b
        }
    }
    if mask & 32 != 0 {
        bytes.push(0x9f); // lahf
        if undefined & F::AF != 0 {
            bytes.extend([0x80, 0xe4, 0xef]); // and ah,0xef
        }
    }
    if mask & 64 == 0 {
        bytes.extend([0x39, 0xd2]); // cmp edx,edx
    }
    bytes.push(0xc3);
    bytes
}

fn any_demand(seed: u64, rounds: usize) {
    use crate::jit2::flags::exits::SEEN;
    let mut h = Harness::new();
    let mut r = Random(seed);
    SEEN.set(Default::default());
    let mut stats = Stats::default();
    for threads in [false, true] {
        for bytes in PRODUCERS {
            let undefined = undefined(bytes, 0);
            // Nobody reads a flag that has no meaning.
            let legal = |mask: u32| {
                let one = [F::CF, F::ZF, F::SF, F::OF, F::PF];
                let mut read = one.iter().enumerate().filter(|(n, _)| mask >> n & 1 != 0);
                read.all(|(_, f)| undefined & f == 0)
                    && (mask & 32 == 0 || undefined & (F::CF | F::ZF | F::SF | F::PF) == 0)
            };
            for cc in 0..16 {
                if undefined & reads(cc) != 0 {
                    continue;
                }
                // Zero and carry have forms of their own.
                let rounds = if (2..6).contains(&cc) {
                    4 * rounds
                } else {
                    rounds
                };
                for n in 0..2 * rounds {
                    let mut pick = || loop {
                        let mask = r.next() as u32 & [127, 3, 31][n % 3];
                        if legal(mask) {
                            return mask;
                        }
                    };
                    let taken = n & 1 != 0;
                    let (mut path, side) = (pick(), pick());
                    if r.next() & 1 != 0 {
                        path = 0;
                    }
                    let (next, target) = if taken { (side, path) } else { (path, side) };
                    let next = readers(next, undefined);
                    let mut code = [bytes, &[0x0f, 0x80 | cc][..]].concat();
                    code.extend((next.len() as u32).to_le_bytes());
                    code.extend(next);
                    code.extend(readers(target, undefined));
                    let p = Program { bytes: code, taken };
                    h.follow(&p, r.next(), 8, threads, &mut stats);
                }
            }
        }
    }
    println!("exits taken: {}, by kind: {:?}", stats.cold, SEEN.get());
    assert!(stats.cold > 10_000);
    assert!(SEEN.get()[..4].iter().flatten().all(|&n| n > 20));
}

#[test]
fn every_exit_has_the_flags_that_the_code_behind_it_reads() {
    any_demand(SEED, 3);
}

#[test]
#[ignore = "the same with many more pairs of readers"]
fn every_exit_has_the_flags_that_the_code_behind_it_reads_long() {
    any_demand(SEED ^ 1, 64);
}

/// The same with nobody left to read the flags, and shifts by a register.
#[test]
fn bits_shifts_and_zeros_without_a_reader_only_change_their_register() {
    let mut h = Harness::new();
    let mut r = Random(SEED);
    // xor edx,edx replaces all flags.
    let mut check = |bytes: &[u8]| {
        let bytes = [bytes, b"\x31\xd2"].concat();
        let p = Program {
            bytes,
            taken: false,
        };
        h.check(&p, r.next(), 24, &mut Stats::default());
        p.compile().words.len()
    };
    for rex in [0x40, 0x48, 0x41, 0x49] {
        for op in [0xa3, 0xab, 0xb3, 0xbb] {
            // bt, bts, btr and btc by a register, then by a constant
            for rm in [0xc8, 0xc0, 0xc9] {
                check(&[rex, 0x0f, op, rm]);
            }
            for bit in [0, 1, 31, 32, 63, 255] {
                check(&[rex, 0x0f, 0xba, 0xe0 | op & 0x18, bit]);
            }
            if rex & 1 == 0 {
                // and ecx,63 keeps the bit string of [rdi+8] in the test memory
                check(&[0x83, 0xe1, 63, rex, 0x0f, op, 0x4f, 8]);
            }
        }
        for rm in [0xc0, 0xc9, 0xe4] {
            // xor and sub of a register with itself, in all widths
            for op in [0x30, 0x31, 0x28, 0x29] {
                if rm != 0xe4 || op & 1 == 0 {
                    check(&[rex, op, rm]);
                    check(&[op, rm]);
                    check(&[0x66, op, rm]);
                }
            }
        }
        for ext in [0, 1, 4, 5, 7] {
            for rm in 0..4 {
                check(&[rex, 0xd3, 0xc0 | ext << 3 | rm]);
            }
        }
    }
    // bts edx,ecx needs the one, a shift and an ORR.
    let end = check(b"");
    assert_eq!(check(b"\x0f\xab\xca") - end, 3);
    assert_eq!(check(b"\xd3\xe0") - end, 1);
}

/// CF, PF, AF, ZF, SF and OF as COMISD and COMISS define them.
fn compared(a: f64, b: f64) -> u64 {
    match a.partial_cmp(&b) {
        None => 0x45,
        Some(std::cmp::Ordering::Less) => 1,
        Some(std::cmp::Ordering::Equal) => 0x40,
        Some(std::cmp::Ordering::Greater) => 0,
    }
}

fn holds(cc: u8, flags: u64) -> bool {
    let f = |bit: u32| flags >> bit & 1 != 0;
    let value = match cc >> 1 {
        0 => f(11),
        1 => f(0),
        2 => f(6),
        3 => f(0) || f(6),
        4 => f(7),
        5 => f(2),
        6 => f(7) != f(11),
        _ => f(6) || f(7) != f(11),
    };
    value != (cc & 1 != 0)
}

#[test]
fn branches_on_a_comparison_of_floats_match_its_definition() {
    let values = [
        0.,
        -0.,
        1.,
        -1.5,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
        -f64::NAN,
    ];
    let compares: [(&[u8], bool); 3] = [
        (b"\x66\x0f\x2f\xc1", true),     // comisd xmm0,xmm1
        (b"\x0f\x2e\xc1", false),        // ucomiss xmm0,xmm1
        (b"\x66\x0f\x2e\x47\x08", true), // ucomisd xmm0,[rdi+8]
    ];
    // Between both: nothing, a copy, a REP that may leave the flags alone.
    let gaps: [&[u8]; 2] = [b"", b"\x89\xda"];
    let ends: [&[u8]; 3] = [b"\x31\xc0", b"\x89\xda", b"\x0f\x93\xc2"];
    let run = |bytes: &[u8], double: bool, hot: &mut dyn FnMut(u64, u64) -> bool| {
        let p = Program {
            bytes: bytes.to_vec(),
            taken: false,
        };
        let e = compile(IP, |ip| p.fetch(ip), &mut *hot).unwrap();
        let code = flow::publish_once(&e);
        for a in values {
            for b in values {
                let mut cpu = Cpu::default();
                let mut memory = [0u64; 8];
                let bits = |v: f64| {
                    if double {
                        v.to_bits()
                    } else {
                        u64::from((v as f32).to_bits())
                    }
                };
                cpu.ymm[0][0] = bits(a);
                cpu.ymm[1][0] = bits(b);
                memory[1] = bits(b);
                cpu.gpr[0] = 7;
                cpu.set_flags(!0);
                // Follow the instructions one by one with the defined flags.
                let (mut ip, mut flags, mut eax, mut edx) = (IP, 0, 7, 0);
                let mut decoder = iced_x86::Decoder::with_ip(64, bytes, IP, 0);
                let mut left = e.count;
                let mut i = Instruction::default();
                let mut path = ir::build(IP, |ip| p.fetch(ip), &mut *hot).nodes.into_iter();
                while left != 0 && decoder.can_decode() {
                    decoder.decode_out(&mut i);
                    let node = path.next().unwrap();
                    assert_eq!(node.inst.ip(), i.ip());
                    left -= 1;
                    ip = i.next_ip();
                    match i.mnemonic() {
                        iced_x86::Mnemonic::Xor => (eax, flags) = (0, 0x44),
                        iced_x86::Mnemonic::Mov => edx = 0,
                        iced_x86::Mnemonic::Setae => edx = u64::from(flags & 1 == 0),
                        _ if i.is_jcc_short_or_near() => {
                            let cc = bytes[(i.ip() - IP) as usize] & 15;
                            let taken = holds(cc, flags);
                            if taken {
                                ip = i.near_branch_target();
                            }
                            if taken != node.taken {
                                break;
                            }
                            decoder.set_position((ip - IP) as usize).unwrap();
                            decoder.set_ip(ip);
                        }
                        _ => flags = compared(a, b),
                    }
                }
                let at = memory.as_mut_ptr().cast();
                let actual = unsafe { code.run(&mut cpu, at) };
                let context = format!("{bytes:02x?} {a} {b}");
                assert_eq!(actual, ip, "{context}");
                assert_eq!(cpu.flags() & 0x8d5, flags, "{context}");
                assert_eq!((cpu.gpr[0], cpu.gpr[2]), (eax, edx), "{context}");
            }
        }
    };
    for (compare, double) in compares {
        for gap in gaps {
            for end in ends {
                for cc in 0x70..0x80 {
                    for taken in [true, false] {
                        let one = [compare, gap, &[cc, 2], b"\x31\xc0", end].concat();
                        run(&one, double, &mut |_, _| taken);
                        for parity in [0x7a, 0x7b] {
                            let two =
                                [compare, gap, &[parity, 0, cc, 2], b"\x31\xc0", end].concat();
                            run(&two, double, &mut |_, _| taken);
                            // The shape of a compiler which avoids a second jump.
                            let over = [
                                compare,
                                gap,
                                &[parity, 2],
                                b"\x31\xc0",
                                &[cc, 2],
                                b"\x31\xc0",
                                end,
                            ]
                            .concat();
                            run(&over, double, &mut |_, _| taken);
                        }
                    }
                }
            }
        }
    }
}

/// The words of the followed path, without its last exit.
fn hot(bytes: &[u8], taken: bool) -> Vec<u32> {
    let p = Program {
        bytes: bytes.to_vec(),
        taken,
    };
    let e = p.compile();
    let end = if e.tail == 0 { e.words.len() } else { e.tail };
    e.words[..end - 1].iter().map(|w| w & 0xff00_001f).collect()
}

#[test]
fn a_side_exit_costs_the_followed_path_one_branch() {
    // xor edx,edx ends each of them.
    let shapes: [(&[u8], &[u32]); 10] = [
        // cmp eax,ecx; jl
        (b"\x39\xc8\x7c\x40\x31\xd2", &[0x6b00001f, 0x5400000b]),
        // test eax,eax; je
        (b"\x85\xc0\x74\x40\x31\xd2", &[0x34000008]),
        // test al,al; jne
        (b"\x84\xc0\x75\x40\x31\xd2", &[0x7200001f, 0x54000001]),
        // test al,4; je
        (b"\xa8\x04\x74\x40\x31\xd2", &[0x36000008]),
        // bt eax,5; jb
        (b"\x0f\xba\xe0\x05\x72\x40\x31\xd2", &[0x37000008]),
        // cmp byte [rdi],0; je
        (b"\x80\x3f\x00\x74\x40\x31\xd2", &[0x38000000, 0x34000000]),
        // and eax,ecx; js
        (b"\x21\xc8\x78\x40\x31\xd2", &[0x6a000008, 0x54000004]),
        // dec eax; jne
        (b"\xff\xc8\x75\x40\x31\xd2", &[0x51000008, 0x35000008]),
        // comisd xmm0,xmm1; jp; jae
        (
            b"\x66\x0f\x2f\xc1\x7a\x40\x73\x40\x31\xd2",
            &[0x1e000000, 0x54000006, 0x54000002],
        ),
        // comisd xmm0,xmm1; jnp +2; xor eax,eax; jae
        (
            b"\x66\x0f\x2f\xc1\x7b\x02\x31\xc0\x73\x40\x31\xd2",
            &[0x1e000000, 0x54000006, 0x54000002],
        ),
    ];
    let end = hot(b"\x31\xd2", false);
    for (bytes, words) in shapes {
        assert_eq!(
            hot(bytes, false),
            [words, &end[..]].concat(),
            "{bytes:02x?}"
        );
    }
}
