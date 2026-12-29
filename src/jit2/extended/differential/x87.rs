//! Random x87 code against tier one, which runs every instruction in the
//! software unit. Whatever address tier two stops at, on its own, for a branch
//! or for a fault, the whole state there has to be the same.
use super::*;
use crate::wow::{self, Decoder};
use iced_x86::Instruction;

mod frames;

const PAGE: usize = 16384;
/// Nothing is mapped around here.
const HOLE: u64 = 2 * PAGE as u64 + 256;
/// Set for the process that runs all of this as a 32-bit program.
const NARROW: &str = "BLACK_TEST_NARROW_X87";

/// Where the code is.
fn origin() -> u64 {
    if wow::enabled() { 0x40_1000 } else { IP }
}

fn harness() -> Harness {
    let h = Harness::new();
    // The image in there is a 64-bit one.
    wow::enable(std::env::var_os(NARROW).is_some());
    h
}

struct Memory(*mut u8);
impl Memory {
    // Data in the first page and nothing in the third.
    fn new() -> Self {
        // SAFETY: a fresh private mapping.
        unsafe {
            let p = libc::mmap(
                std::ptr::null_mut(),
                4 * PAGE,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANON,
                -1,
                0,
            );
            assert_ne!(p, libc::MAP_FAILED);
            assert_eq!(
                libc::mprotect(p.byte_add(2 * PAGE), PAGE, libc::PROT_NONE),
                0
            );
            Self(p.cast())
        }
    }
}
impl Drop for Memory {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.0.cast(), 4 * PAGE) };
    }
}

const FLOATS: [u32; 14] = [
    0,
    0x8000_0000,
    0x3f80_0000,
    0xbf00_0000,
    0x0000_0001, // denormals
    0x807f_ffff,
    0x0080_0000,
    0x7f7f_ffff,
    0x7f80_0000,
    0xff80_0000,
    0x7fc0_0001,
    0x7f80_0001, // signaling
    0x4f00_0000, // 2^31
    0x46ff_fe80, // just under 2^15
];

fn double(r: &mut Random) -> u64 {
    let n = r.next();
    match n >> 8 & 15 {
        0 => 0,
        1 => 1 << 63,
        2 => 1f64.to_bits(),
        3 => n >> 12,                              // denormal
        4 => 0x7ff0 << 48 | n & 1 << 63,           // infinity
        5 => 0x7ff0 << 48 | n >> 12 | n & 1 << 63, // NaN
        6 => 0x7fe0 << 48 | n >> 12,               // close to the largest
        7 => 0x0010 << 48 | n >> 12,               // and to the smallest
        8 => ((n as i32) as f64).to_bits(),
        9 => (((n as i32) as f64) / 2.).to_bits(),
        10 => f64::from(FLOATS[(n >> 16) as usize % FLOATS.len()] as i32).to_bits(),
        11 => 0x3000 << 48 | n >> 4,
        _ => f64::from(n as f32 / 1e14).to_bits() ^ n >> 40 << 63,
    }
}

fn extended(r: &mut Random) -> [u8; 10] {
    let n = r.next();
    let (m, e) = match n & 15 {
        0 => (r.next() | 1 << 63, 0x3fff + (n >> 16 & 7) as u16), // 64 bits
        1 => (r.next(), (n >> 16) as u16),                        // anything
        2 => (1 << 63, 0x7ffe),
        3 => (r.next() >> 1, 0), // denormal
        4 => (0xc90f_daa2_2168_c235, 0x4000),
        5 => (0xc000_0000_0000_0000, 0xffff),
        6 => (r.next() | 1 << 63, 0x3c01 - (n >> 16 & 63) as u16), // denormal as a double
        _ => {
            let bits = double(r);
            let e = (bits >> 52 & 0x7ff) as u16;
            let sign = (bits >> 48) as u16 & 0x8000;
            match e {
                0 => (0, sign),
                0x7ff => (bits << 11 | 1 << 63, sign | 0x7fff),
                _ => (bits << 11 | 1 << 63, sign | (e + 15360)),
            }
        }
    };
    let mut v = [0; 10];
    v[..8].copy_from_slice(&m.to_le_bytes());
    v[8..].copy_from_slice(&(e ^ (n >> 60) as u16 >> 3 << 15).to_le_bytes());
    v
}

fn state(r: &mut Random, memory: &mut [u8]) -> Cpu {
    let mut cpu = r.state(memory);
    if wow::enabled() {
        for v in &mut cpu.gpr {
            *v &= u64::from(u32::MAX);
        }
    }
    for chunk in memory[128..512].as_chunks_mut::<8>().0 {
        let n = r.next();
        match n & 7 {
            0 | 1 => chunk.copy_from_slice(&double(r).to_le_bytes()),
            2..=5 => {
                for part in chunk.as_chunks_mut::<4>().0 {
                    let n = r.next();
                    let v = match n & 3 {
                        0 => FLOATS[(n >> 8) as usize % FLOATS.len()],
                        1 => (n >> 40) as u32 & 0x7fff,
                        _ => (((n >> 32) as i32) as f32 / 65536.).to_bits(),
                    };
                    part.copy_from_slice(&v.to_le_bytes());
                }
            }
            6 => {
                let v = extended(r);
                chunk.copy_from_slice(&v[..8]);
            }
            _ => {}
        }
    }
    let n = r.next();
    cpu.x87_control =
        0x3f | match n & 7 {
            0..=3 => 0x200,
            4 | 5 => 0x300,
            6 => 0,
            _ => n >> 8 & 0x300,
        } | (n >> 16 & 3) << 10;
    if n >> 20 & 31 == 0 {
        cpu.x87_control &= !(n >> 32 & 0x3f);
    }
    cpu.mxcsr = 0x1f80;
    if n >> 40 & 3 != 0 {
        cpu.mxcsr |= (cpu.x87_control >> 10 & 3) << 13;
    }
    if n >> 42 & 3 == 0 {
        cpu.mxcsr |= n >> 44 & 0x8040;
    }
    // LDCW reads this one.
    let cw = 0x3f | (n >> 50 & 3) << 10 | if n >> 52 & 3 == 0 { 0x300 } else { 0x200 };
    memory[136..138].copy_from_slice(&(cw as u16).to_le_bytes());
    let top = r.next() as u16 & 7;
    cpu.x87.status = top << 11 | r.next() as u16 & 0x4700;
    if n >> 54 & 1 != 0 {
        cpu.x87.status |= 32;
    }
    if n >> 25 & 31 == 0 {
        // What FLDCW leaves behind that unmasks a flag which is up.
        cpu.x87.status |= 0x8080 | 1 << ((n >> 40) % 6);
        cpu.x87_control &= !(1 << ((n >> 40) % 6));
    }
    for slot in &mut cpu.x87.stack {
        *slot = extended(r);
    }
    // ST(0) to ST(3), or in a few cases some other set.
    cpu.x87.used = if n >> 56 & 31 == 0 {
        r.next() as u8
    } else {
        0x0fu8.rotate_left(top.into())
    };
    cpu.x87.opcode = 0x123;
    cpu.gpr[1] = 1 + (n >> 60);
    cpu.gpr[7] = 256;
    cpu.gs = 16;
    cpu
}

fn instruction(r: &mut Random, depth: &mut i32, out: &mut Vec<u8>, fault: bool) {
    let n = r.next();
    let k = (n >> 32) as u8;
    let memory = |out: &mut Vec<u8>, op: u8, reg: u8| {
        // [rdi+disp8], or [rsi+disp8] in a page without access.
        let rm = if fault { 6 } else { 7 };
        out.extend([op, 0x40 | reg << 3 | rm, (k & 0x7f) & !1]);
    };
    // Now and then a register that is empty.
    let st = if n >> 48 & 63 == 0 {
        k & 7
    } else {
        k % (*depth).clamp(1, 8) as u8
    };
    let push = *depth < 7;
    match n % 100 {
        0..=9 if push => {
            let forms = [
                (0xd9, 0),
                (0xd9, 0),
                (0xdd, 0),
                (0xdf, 0),
                (0xdb, 0),
                (0xdf, 5),
            ];
            let (op, reg) = forms[k as usize % forms.len()];
            memory(out, op, reg);
            *depth += 1;
        }
        10 | 11 if push => {
            memory(out, 0xdb, 5);
            *depth += 1;
        }
        12..=16 if push => {
            out.extend([0xd9, 0xc0 | st]);
            *depth += 1;
        }
        17..=19 if push => {
            out.extend([0xd9, 0xe8 + k % 7]);
            *depth += 1;
        }
        20..=29 if *depth > 1 || fault => {
            let forms = [
                (0xd9, 3),
                (0xd9, 3),
                (0xdd, 3),
                (0xdf, 3),
                (0xdb, 3),
                (0xdf, 7),
                (0xdb, 7),
                (0xdf, 1),
                (0xdb, 1),
                (0xdd, 1),
            ];
            let (op, reg) = forms[k as usize % forms.len()];
            memory(out, op, reg);
            *depth -= 1;
        }
        30..=36 => {
            let forms = [(0xd9, 2), (0xd9, 2), (0xdd, 2), (0xdf, 2), (0xdb, 2)];
            let (op, reg) = forms[k as usize % forms.len()];
            memory(out, op, reg);
        }
        37..=49 => {
            // Memory arithmetic and comparisons.
            let op = [0xd8, 0xd8, 0xdc, 0xda, 0xde][k as usize % 5];
            let reg = (n >> 56) as u8 & 7;
            if reg != 3 || *depth > 1 {
                memory(out, op, reg);
                *depth -= i32::from(reg == 3);
            }
        }
        50..=57 => out.extend([
            0xd8,
            0xc0 | [0, 1, 4, 5, 6, 7, 2, 0][(n >> 56) as usize & 7] << 3 | st,
        ]),
        58..=61 => out.extend([
            0xdc,
            0xc0 | [0, 1, 4, 5, 6, 7, 0, 1][(n >> 56) as usize & 7] << 3 | st,
        ]),
        62..=67 if *depth > 1 => {
            out.extend([
                0xde,
                0xc0 | [0, 1, 4, 5, 6, 7, 0, 1][(n >> 56) as usize & 7] << 3 | st,
            ]);
            *depth -= 1;
        }
        68..=72 => out.extend([0xd9, 0xc8 | st]),
        73 | 74 => out.extend([0xdd, 0xd0 | st]),
        75 | 76 if *depth > 1 => {
            out.extend([0xdd, 0xd8 | st]);
            *depth -= 1;
        }
        77..=79 => out.extend([0xd9, [0xe0, 0xe1, 0xfa, 0xfc, 0xe4, 0xe5][k as usize % 6]]),
        80 | 81 => {
            // Comparisons for either set of flags.
            let (op, base, pop) = [
                (0xdd, 0xe0, 0),
                (0xdd, 0xe8, 1),
                (0xd8, 0xd8, 1),
                (0xdb, 0xf0, 0),
                (0xdb, 0xe8, 0),
                (0xdf, 0xf0, 1),
                (0xdf, 0xe8, 1),
            ][(n >> 56) as usize % 7];
            if *depth > pop {
                out.extend([op, base | st]);
                *depth -= pop;
            }
        }
        82 if *depth > 2 => {
            out.extend([[0xda, 0xe9], [0xde, 0xd9]][k as usize & 1]);
            *depth -= 2;
        }
        83..=85 => out.extend([0xda | k & 1, 0xc0 | (n >> 56) as u8 & 0x18 | st]),
        86 | 87 => {
            let op = [
                0xf0, 0xf1, 0xf3, 0xf5, 0xf8, 0xf9, 0xfd, 0xfe, 0xff, 0xf2, 0xf4, 0xfb,
            ][k as usize % 12];
            let pop = matches!(op, 0xf1 | 0xf3 | 0xf9);
            let grow = matches!(op, 0xf2 | 0xf4 | 0xfb);
            if *depth > 1 && (push || !grow) {
                out.extend([0xd9, op]);
                *depth += i32::from(grow) - i32::from(pop);
            }
        }
        88 => out.extend([0xdf, 0xe0]),       // fnstsw ax
        89 => out.extend([0xd9, 0x7f, 0x90]), // fnstcw [rdi-112]
        90 => out.extend([0xd9, 0x6f, 0x78_u8.wrapping_neg()]), // fldcw [rdi-120]
        91 => match k & 3 {
            0 => out.extend([0xd9, 0xd0]),
            1 => out.push(0x9b),
            2 => out.extend([0xdb, 0xe2]), // fnclex
            _ => {
                out.extend([0xd9, 0xf7, 0xd9, 0xf6]); // fincstp, fdecstp
            }
        },
        92 => out.extend([0x01, 0xc8]), // add eax,ecx
        93 => out.extend([0x8b, 0x47, 0x10, 0x31, 0xd2]), // mov eax,[rdi+16]; xor edx,edx
        94 => out.extend([0x89, 0x4f, 0x20]), // mov [rdi+32],ecx
        95 => out.extend([0x0f, 0x58, 0xc1]), // addps
        96 | 97 => out.extend([0x39, 0xc8, 0x70 | k & 15, 2, 0xd9, 0xc8]), // cmp; jcc over fxch
        98 if push => {
            // FST or FSTP, and what it wrote back again.
            let op = [0xd9, 0xd9, 0xd9, 0xdd][(n >> 56) as usize & 3];
            let pop = (n >> 58) as u8 & 1;
            memory(out, op, 2 | pop);
            memory(out, op, 0);
            *depth += i32::from(pop == 0);
        }
        _ => out.extend([0x48, 0x8d, 0x04, 0x08]), // lea rax,[rax+rcx]
    }
    *depth = (*depth).clamp(1, 8);
}

/// Integer code that is the same in a 32-bit program, where a REX prefix is an
/// INC or a DEC. EBP and what addresses memory stay.
fn integer(r: &mut Random, out: &mut Vec<u8>) {
    let n = r.next();
    let (d, s) = (n as u8 & 3, (n >> 8) as u8 & 7);
    let (rm, k, imm) = (0xc0 | s << 3 | d, (n >> 16) as usize, (n >> 32) as u8);
    match n >> 40 & 7 {
        0..=2 => {
            let ops = [
                0x89, 0x01, 0x29, 0x31, 0x21, 0x09, 0x11, 0x19, 0x39, 0x85, 0x38, 0x84,
            ];
            out.extend([ops[k % ops.len()], rm]);
        }
        3 => out.extend([0x83, rm, imm]),
        4 => out.extend([0xc1, 0xc0 | [4, 5, 7][k % 3] << 3 | d, imm & 31]),
        5 => out.extend([0xff, 0xc0 | imm & 8 | d]),
        6 => out.extend([0x0f, [0xb6, 0xbe, 0xb7, 0xbf][k % 4], 0xc0 | d << 3 | s]),
        _ => out.extend([0x39, rm, 0x0f, 0x90 | imm & 15, 0xc0 | d]),
    }
}

/// A number goes over the stack, like an argument, while RSP moves.
fn passed(r: &mut Random, depth: &mut i32, out: &mut Vec<u8>) {
    let n = r.next();
    let wide = |out: &mut Vec<u8>, bytes: &[u8]| {
        if !wow::enabled() {
            out.push(0x48);
        }
        out.extend(bytes);
    };
    // Two slots of eight bytes, or four of a 32-bit program.
    let pushes = if wow::enabled() { 4 } else { 2 };
    match n & 3 {
        0 => out.extend(&[0x50, 0x51, 0x52, 0x53][..pushes]),
        1 => wide(out, &[0x83, 0xec, 16]),
        2 => wide(out, &[0x8d, 0x64, 0x24, 0xf0]),
        _ => {
            out.extend(&[0x51, 0x52][..pushes / 2]);
            wide(out, &[0x83, 0xec, 8]);
        }
    }
    let at = (n >> 2) as u8 & 8;
    let (op, reg) = [(0xdd, 3), (0xdd, 3), (0xd9, 3), (0xdf, 7), (0xdd, 2)][(n >> 8) as usize % 5];
    if reg == 2 || *depth > 1 {
        out.extend([op, 0x44 | reg << 3, 0x24, at]);
        *depth -= i32::from(reg != 2);
    }
    match n >> 16 & 3 {
        0 => {}
        1 => integer(r, out),
        _ => instruction(r, depth, out, false),
    }
    match n >> 18 & 3 {
        0 if *depth < 7 => {
            out.extend([0xdd, 0x44, 0x24, at]); // fld qword [rsp+at]
            *depth += 1;
        }
        1 => out.extend([0xf2, 0x0f, 0x10, 0x44, 0x24, at]), // movsd xmm0,[rsp+at]
        2 => out.extend([0x8b, 0x44, 0x24, at, 0x8b, 0x54, 0x24, at + 4]),
        _ => {}
    }
    match n >> 20 & 3 {
        0 => out.extend(&[0x58, 0x5a, 0x58, 0x5a][..pushes]),
        1 => wide(out, &[0x83, 0xc4, 16]),
        2 => wide(out, &[0x8d, 0x64, 0x24, 16]),
        _ => {
            wide(out, &[0x83, 0xc4, 8]);
            out.extend(&[0x5b, 0x5a][..pushes / 2]);
        }
    }
}

/// Integer and SSE code, which shares registers with the x87 code around it.
fn other(r: &mut Random, out: &mut Vec<u8>) {
    if r.next() & 31 == 0 {
        // Another rounding for the rest of the guest, and for this too:
        // stmxcsr [rdi+96]; xor dword [rdi+96],n; ldmxcsr [rdi+96]
        let n = r.next();
        let rounding = [0x20, 0x40, 0x60, 0x80][n as usize & 3];
        out.extend([0x0f, 0xae, 0x5f, 0x60, 0x81, 0x77, 0x60]);
        out.extend([(n >> 2) as u8 & 0x40, rounding, 0, 0]);
        out.extend([0x0f, 0xae, 0x57, 0x60]);
        return;
    }
    match r.next() & 3 {
        0 if wow::enabled() => integer(r, out),
        0 => {
            r.integer_op(out);
            if out.ends_with(&[0x0f, 0xaf, out[out.len() - 1]]) {
                // IMUL leaves flags undefined that FCMOV reads.
                out.extend([0x39, 0xc8]);
            }
        }
        1 if wow::enabled() => {
            let mut bytes = Vec::new();
            r.vector_op(&mut bytes);
            // Without its prefix half of this would work on MMX registers,
            // which shows what is left in the empty ones.
            bytes.remove(usize::from(bytes[0] >> 4 != 4));
            out.extend(bytes);
        }
        1 => r.vector_op(out),
        2 => r.memory_op(out),
        _ => {
            // Words and lanes of one object.
            let n = r.next();
            let store = (n >> 2 & 1) as u8;
            let mut disp = || (r.next() as u8 & 0x1f) << 2;
            for k in 0..n >> 4 & 3 {
                let reg = (n >> (8 + 2 * k)) as u8 & 3;
                if n & 3 == 0 {
                    out.push(0x48);
                }
                out.extend([0x8b - 2 * store, 0x47 | reg << 3, disp()]);
            }
            for k in 0..n >> 16 & 3 {
                let form = (n >> (20 + 4 * k)) as usize & 15;
                let reg = (n >> (40 + 3 * k)) as u8 & 7;
                let (prefix, op) = [
                    (0xf3, 0x10),
                    (0xf3, 0x11),
                    (0xf2, 0x10),
                    (0xf2, 0x11),
                    (0xf3, 0x58),
                    (0xf3, 0x59),
                    (0xf3, 0x5c),
                    (0xf2, 0x58),
                ][form & 7];
                out.extend([prefix, 0x0f, op, 0x47 | reg << 3, disp()]);
            }
        }
    }
}

/// A body that a trace repeats.
fn looped(r: &mut Random) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut depth = 4;
    let length = 1 + r.next() % 9;
    for _ in 0..length {
        let fault = r.next() & 63 == 0;
        instruction(r, &mut depth, &mut bytes, fault);
    }
    // The next turn starts with four again.
    for _ in depth..4 {
        bytes.extend([0xd9, 0xe8]);
    }
    for _ in 4..depth {
        bytes.extend([0xdd, 0xd8]);
    }
    bytes.extend([0xff, 0xc9, 0x75, 0u8.wrapping_sub(bytes.len() as u8 + 4)]); // dec ecx; jnz
    bytes
}

/// Code that moves numbers and computes nothing.
fn moved(r: &mut Random) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut depth = 4;
    for _ in 0..1 + r.next() % 8 {
        let n = r.next();
        let (k, st) = ((n >> 8) as usize, (n >> 16) as u8 % depth);
        let mut memory = |forms: &[(u8, u8)]| {
            let (op, reg) = forms[k % forms.len()];
            bytes.extend([op, 0x47 | reg << 3, (n >> 24) as u8 & 0x7e]);
        };
        match n & 15 {
            0..=4 if depth < 7 => {
                memory(&[
                    (0xd9, 0),
                    (0xdd, 0),
                    (0xdd, 0),
                    (0xdb, 5),
                    (0xdf, 0),
                    (0xdb, 0),
                    (0xdf, 5),
                ]);
                depth += 1;
            }
            5..=9 if depth > 1 => {
                memory(&[(0xdd, 3), (0xdd, 3), (0xdb, 7)]);
                depth -= 1;
            }
            10 => memory(&[(0xdd, 2)]),
            11 => bytes.extend([0xd9, 0xc8 | st]),
            12 => bytes.extend([0xd9, 0xe0 | k as u8 & 1]),
            13 if depth < 7 => {
                bytes.extend([0xd9, 0xc0 | st]);
                depth += 1;
            }
            14 => bytes.extend([0xdd, 0xd0 | st]),
            _ => bytes.extend([0x8b, 0x47, 0x10]),
        }
    }
    bytes
}

/// Code on both sides of a call whose leaf goes into the same region. With
/// `mix` there is other code in the caller, and no fault.
fn called(r: &mut Random, mix: bool) -> Vec<u8> {
    let mut depth = 4;
    let block = |r: &mut Random, depth: &mut i32, most: u64, mix: bool| {
        let mut bytes = Vec::new();
        for _ in 0..r.next() % most {
            let n = r.next();
            if n >> 8 & 15 == 0 {
                passed(r, depth, &mut bytes);
            } else if mix && n & 3 == 0 {
                other(r, &mut bytes);
            } else {
                instruction(r, depth, &mut bytes, !mix && n & 63 == 0);
            }
        }
        bytes
    };
    let mut bytes = block(r, &mut depth, 6, mix);
    let mut leaf = vec![0x8d, 0x49, 1]; // lea ecx,[rcx+1]
    let n = r.next();
    let frame = n & 1 != 0;
    // The caller leaves a double on the stack for it.
    let argument = n & 6 == 0 && depth > 1;
    if argument {
        bytes.extend(&[0x48, 0x83, 0xec, 8, 0xdd, 0x1c, 0x24][usize::from(wow::enabled())..]);
        depth -= 1;
    }
    if frame {
        leaf.push(0x55); // push rbp
        leaf.extend(&[0x48, 0x89, 0xe5][usize::from(wow::enabled())..]); // mov rbp,rsp
    }
    if argument {
        let word = wow::word() as u8;
        // fld qword [rbp+2*word], or [rsp+word]
        leaf.extend(&[0xdd, 0x45, 2 * word][..if frame { 3 } else { 0 }]);
        leaf.extend(&[0xdd, 0x44, 0x24, word][..if frame { 0 } else { 4 }]);
        depth += 1;
    }
    // Nothing here may change RBP.
    leaf.extend(block(r, &mut depth, 6, false));
    if frame {
        leaf.push(0xc9); // leave
    }
    if n & 0xf0 == 0 {
        leaf.extend([0x48, 0x89, 0x04, 0x24]); // mov [rsp],rax
    }
    leaf.push(0xc3);
    let mut after = Vec::new();
    if argument {
        after.extend(&[0x48, 0x83, 0xc4, 8][usize::from(wow::enabled())..]); // add rsp,8
    }
    after.extend(block(r, &mut depth, 8, mix));
    bytes.push(0xe8);
    bytes.extend((after.len() as u32 + 5).to_le_bytes());
    bytes.extend(after);
    bytes.push(0xe9); // jmp over the leaf
    bytes.extend((leaf.len() as u32).to_le_bytes());
    bytes.extend(leaf);
    bytes
}

/// Blocks of one instruction each.
fn single(
    h: &mut Harness,
    p: &Program,
) -> std::collections::HashMap<u64, (Instruction, arm::Block)> {
    Decoder::with_ip(64, &p.bytes, origin(), DecoderOptions::NONE)
        .into_iter()
        .map(|i| {
            assert!(!i.is_invalid(), "{:02x?}", p.bytes);
            let at = (i.ip() - origin()) as usize;
            let (_, block) = arm::translate(
                i.ip(),
                &p.bytes[at..at + i.len()],
                false,
                &mut h.pages,
                &mut h.table,
                &Default::default(),
            )
            .unwrap()
            .next()
            .unwrap();
            (i.ip(), (i, block))
        })
        .collect()
}

fn fpcr() -> u64 {
    let v;
    // SAFETY: only reads the register.
    unsafe { std::arch::asm!("mrs {}, fpcr", out(reg) v) };
    v
}

fn attempt(p: &Program) -> Option<Emit> {
    let start = origin();
    let fetch = |ip: u64| {
        let bytes = p.bytes.get(ip.checked_sub(start)? as usize..)?;
        (!bytes.is_empty()).then(|| bytes.to_vec())
    };
    compile(start, fetch, |_, _| p.taken)
}

/// The code that guests with one thread and with several get, and with the
/// stack where the compiler knows it or not. None may stop with another state.
fn build(h: &mut Harness, p: &Program, seed: u64) -> Emit {
    use crate::jit2::{SHIPPED, aot, memory, order::PRESUME, with_unbounded};
    let n = seed >> 8;
    let order = [0, 0, 1, 1, 1, 2][(n >> 8) as usize % 6];
    let end = if n & 2 == 0 { 0 } else { SIZE as u64 };
    SHIPPED.set(n & 12 != 0);
    PRESUME.set(n & 48 != 0);
    let emit = crate::tso::with_mode(order, || {
        with_unbounded(n & 1 != 0, || {
            memory::with_bounds((0, end), || {
                let emit = attempt(p).unwrap();
                if wow::enabled() {
                    // The module of the harness is a 64-bit one.
                    return emit;
                }
                aot::round_trip(&mut h.module, &p.bytes, &emit)
            })
        })
    });
    SHIPPED.set(false);
    PRESUME.set(false);
    emit
}

#[derive(Default, Debug)]
struct Count {
    whole: usize,
    early: usize,
    faults: usize,
    precision: usize,
    /// An ordered access that the guest did not align.
    split: usize,
    /// At a branch, because of the budget or an interrupt.
    stopped: usize,
    /// With an exception that nobody took yet.
    pending: usize,
}

fn check(h: &mut Harness, memory: &Memory, p: &Program, seed: u64, states: usize, n: &mut Count) {
    check_with(h, memory, p, seed, states, n, HOLE);
}

/// One program in many modes.
fn check_modes(
    h: &mut Harness,
    memory: &Memory,
    p: &Program,
    seed: u64,
    states: usize,
    n: &mut Count,
) {
    let mut seeds = Random(seed);
    for _ in 0..20 {
        check(h, memory, p, seeds.next(), states / 20, n);
    }
}

/// Random programs of one kind, with what RSI holds in each. The first one has
/// `seed` itself.
fn random(
    make: fn(&mut Random, u64) -> (Program, u64),
    seed: u64,
    regions: usize,
    states: usize,
) -> Count {
    let mut h = harness();
    let memory = Memory::new();
    let mut n = Count::default();
    let mut seeds = Random(seed);
    for region in 0..regions {
        let seed = if region == 0 { seed } else { seeds.next() };
        let (p, source) = make(&mut Random(seed), seed);
        if !p.bytes.is_empty() {
            check_with(&mut h, &memory, &p, seed, states, &mut n, source);
        }
    }
    println!("{n:?}");
    n
}

/// `source` is what RSI holds.
fn check_with(
    h: &mut Harness,
    memory: &Memory,
    p: &Program,
    seed: u64,
    states: usize,
    n: &mut Count,
    source: u64,
) {
    // FNSTSW would carry the difference that `precision` counts, unless the
    // flag is there from the start, and FNCLEX takes it away.
    let has = |op: [u8; 2]| p.bytes.windows(2).any(|w| w == op);
    let shows = has([0xdf, 0xe0]);
    if shows && has([0xdb, 0xe2]) {
        return;
    }
    let emit = build(h, p, seed);
    let blocks = single(h, p);
    let code = flow::publish_once(&emit);
    let end = origin() + p.bytes.len() as u64;
    let mut random = Random(seed ^ 0x5be0_cd19_137e_2179);
    for index in 0..states {
        let mut a = state(&mut random, &mut h.image.mem[..SIZE]);
        a.gpr[6] = source;
        if shows {
            a.x87.status |= 32;
        }
        let mut b = a.clone();
        b.remaining = index as u64 & 3;
        // What a loop without a budget looks at.
        *b.interrupt.get_mut() = u32::from(index % 5 == 0);
        if index & 4 != 0 {
            // As if a region before had left the number on top.
            crate::arm::x87::region::unsettle(&mut b, (index * 5) & 63);
        }
        let data = unsafe { std::slice::from_raw_parts_mut(memory.0, SIZE) };
        data.copy_from_slice(&h.image.mem[..SIZE]);
        let before = fpcr();
        // SAFETY: every access is inside the mapping, or faults in its third page.
        let actual = unsafe { code.run(&mut b, memory.0) };
        assert_eq!(fpcr(), before, "FPCR of the host, seed={seed:016x}");
        let hole = 2 * PAGE as u64..3 * PAGE as u64;
        let split = b.trap == 1 && b.jit.unaligned && !hole.contains(&b.fault);
        match b.trap {
            0 if actual == end => n.whole += 1,
            1 if split => n.split += 1,
            1 if b.fault == 0 => n.early += 1,
            1 => n.faults += 1,
            _ => n.stopped += 1,
        }
        n.pending += usize::from(a.x87.status & 0x80 != 0);
        let fault = b.trap == 1 && b.fault != 0;
        let context = || {
            let code = Decoder::with_ip(64, &p.bytes, origin(), DecoderOptions::NONE)
                .into_iter()
                .map(|i| format!("{:x} {i}", i.ip()))
                .collect::<Vec<_>>();
            format!(
                "seed={seed:016x} state={index} cw={:x} mxcsr={:x} stop={actual:x} trap={} {code:#?}",
                a.x87_control, a.mxcsr, b.trap
            )
        };
        let context = context();
        assert!(
            !fault || split || hole.contains(&b.fault),
            "fault={:x} {context}",
            b.fault
        );
        let mut ip = origin();
        let mut undefined = 0;
        // A loop comes by the same address with another count in ECX.
        while ip != actual || a.gpr[1] != b.gpr[1] {
            a.remaining = 1;
            let (i, block) = &blocks[&ip];
            undefined = undefined & !i.rflags_modified() | i.rflags_undefined();
            ip = block.code.run(&mut a, &mut h.image, &h.table);
            assert_eq!(a.trap, 0, "reference {ip:x} {context}");
        }
        if fault {
            // A store that faults has raised its flags already. They are the
            // ones it raises when it runs again.
            let code = &p.bytes[(actual - origin()) as usize..];
            if matches!(code[0], 0xd9 | 0xdb | 0xdd | 0xdf) {
                b.x87.status &= a.x87.status | !0x3f;
            }
            if split && code[0] == 0xdb && code[1] >> 3 & 7 == 7 {
                // FSTP of 80 bits is two stores, and the second one is what the
                // guest did not align. Both run again.
                let done = b.fault as usize - 8..b.fault as usize;
                data[done.clone()].copy_from_slice(&h.image.mem[done]);
            }
        }
        if b.x87.status & !a.x87.status == 32 {
            // A result that only a double had to round, before any other.
            n.precision += 1;
            b.x87.status &= !32;
        }
        assert_eq!(b.x87.occupied(), a.x87.occupied(), "x87 {context}");
        assert_eq!(b.x87_control, a.x87_control, "control {context}");
        assert_eq!(b.mxcsr, a.mxcsr, "MXCSR {context}");
        assert_eq!(b.gpr, a.gpr, "GPR {context}");
        assert_eq!(b.ymm, a.ymm, "YMM {context}");
        let mask = 0x8d5 & flag_mask(undefined);
        assert_eq!(b.flags() & mask, a.flags() & mask, "RFLAGS {context}");
        if data != &h.image.mem[..SIZE] {
            let at = (0..SIZE).find(|&n| data[n] != h.image.mem[n]).unwrap();
            panic!("memory[{at:#x}] {context}");
        }
    }
}

fn loops(r: &mut Random, _: u64) -> (Program, u64) {
    let bytes = looped(r);
    (Program { bytes, taken: true }, HOLE)
}

#[test]
fn loops_match_the_software_unit() {
    let n = random(loops, SEED ^ 2, 400, 24);
    assert!(n.whole > 1000 && n.faults > 100, "{n:?}");
}

fn moves(r: &mut Random, _: u64) -> (Program, u64) {
    let bytes = moved(r);
    let taken = false;
    (Program { bytes, taken }, HOLE)
}

#[test]
fn moves_match_the_software_unit_in_every_mode() {
    let n = random(moves, SEED ^ 8, 1000, 64);
    // Some leave because the guest unmasked what a NaN or a denormal raises.
    assert!(n.whole > 40_000 && n.early > 100, "{n:?}");
}

fn calls(r: &mut Random, seed: u64) -> (Program, u64) {
    let mix = seed & 1 != 0;
    let bytes = called(r, mix);
    let taken = false;
    let source = if mix { seed >> 60 } else { HOLE };
    (Program { bytes, taken }, source)
}

#[test]
fn calls_match_the_software_unit() {
    let n = random(calls, SEED ^ 7, 1000, 24);
    assert!(n.whole > 5000 && n.faults > 100, "{n:?}");
}

#[test]
fn products_with_80_bits_match_the_software_unit() {
    let mut h = harness();
    let memory = Memory::new();
    let mut n = Count::default();
    // fmul st,st(1); fxch st(2); fmul st,st(3)
    let p = Program {
        bytes: vec![0xd8, 0xc9, 0xd9, 0xca, 0xd8, 0xcb],
        taken: false,
    };
    check_modes(&mut h, &memory, &p, SEED ^ 3, 20_000, &mut n);
    assert!(n.whole > 15_000, "{n:?}");
}

#[test]
fn a_slot_popped_later_keeps_its_register() {
    let mut h = harness();
    let memory = Memory::new();
    let mut n = Count::default();
    // The last one reads the slot that the first one writes, empty by then.
    let p = Program {
        bytes: vec![
            0xde, 0xc9, // fmulp
            0xde, 0xc7, // faddp st(7),st
            0xdf, 0x6f, 0x68, // fild qword [rdi+104]
            0xdb, 0x7f, 0x58, // fstp tbyte [rdi+88]
            0xd8, 0xe7, // fsub st,st(7)
        ],
        taken: false,
    };
    check_modes(&mut h, &memory, &p, SEED ^ 4, 500, &mut n);
    assert!(n.early > 400, "{n:?}");
}

#[test]
fn a_write_back_forgets_the_address_of_the_moves_before_it() {
    let mut h = harness();
    let memory = Memory::new();
    let mut n = Count::default();
    let p = Program {
        bytes: vec![
            0xdd, 0x5f, 0x40, // fstp qword [rdi+64]
            0x8b, 0x47, 0x10, // mov eax,[rdi+16]
            0x8b, 0x4f, 0x18, // mov ecx,[rdi+24]
            0xf3, 0x0f, 0x10, 0x47, 0x14, // movss xmm0,[rdi+20]
            0xdd, 0x5f, 0x48, // fstp qword [rdi+72]
            0x89, 0x47, 0x60, // mov [rdi+96],eax
            0x89, 0x4f, 0x68, // mov [rdi+104],ecx
            0xf3, 0x0f, 0x11, 0x47, 0x64, // movss [rdi+100],xmm0
        ],
        taken: false,
    };
    check_modes(&mut h, &memory, &p, SEED ^ 5, 500, &mut n);
    assert!(n.whole > 400 && n.faults == 0, "{n:?}");
}

// It computes nothing, but the region may have to leave there.
#[test]
fn a_wait_finds_a_pending_exception() {
    let mut h = harness();
    let memory = Memory::new();
    let programs: [&[u8]; 3] = [
        // add eax,ecx; wait; xor edx,edx
        &[0x01, 0xc8, 0x9b, 0x31, 0xd2],
        // mov [rdi+72],eax; wait; fnstsw ax
        &[0x89, 0x47, 0x48, 0x9b, 0xdf, 0xe0],
        // call leaf; jmp over it; leaf: wait; ret
        &[0xe8, 2, 0, 0, 0, 0xeb, 2, 0x9b, 0xc3],
    ];
    for bytes in programs {
        let p = Program {
            bytes: bytes.to_vec(),
            taken: false,
        };
        let mut n = Count::default();
        let mut seeds = Random(SEED ^ 9);
        for _ in 0..64 {
            check(&mut h, &memory, &p, seeds.next(), 100, &mut n);
        }
        assert!(n.whole > 3000 && n.pending > 100, "{n:?}");
    }
}

// Loads are doubles in every mode. What rounds has to look at it.
#[test]
fn values_from_memory_round_as_the_precision_says() {
    let mut h = harness();
    let memory = Memory::new();
    let mut n = Count::default();
    let programs: [&[u8]; 6] = [
        // fld dword [rdi+64]; fld qword [rdi+72]; fmulp; fstp dword [rdi+96]
        &[
            0xd9, 0x47, 0x40, 0xdd, 0x47, 0x48, 0xde, 0xc9, 0xd9, 0x5f, 0x60,
        ],
        // fld1; fchs; fdiv dword [rdi+64]; fst qword [rdi+96]
        &[0xd9, 0xe8, 0xd9, 0xe0, 0xd8, 0x77, 0x40, 0xdd, 0x57, 0x60],
        // fild dword [rdi+64]; fsqrt; fstp tbyte [rdi+96]
        &[0xdb, 0x47, 0x40, 0xd9, 0xfa, 0xdb, 0x7f, 0x60],
        // fld qword [rdi+64]; fst dword [rdi+96]; frndint; fstp qword [rdi+104]
        &[
            0xdd, 0x47, 0x40, 0xd9, 0x57, 0x60, 0xd9, 0xfc, 0xdd, 0x5f, 0x68,
        ],
        // fild qword [rdi+64]; fld qword [rdi+72]; fcmovb st,st(1); fadd st,st(1);
        // fstp dword [rdi+96]
        &[
            0xdf, 0x6f, 0x40, 0xdd, 0x47, 0x48, 0xda, 0xc1, 0xd8, 0xc1, 0xd9, 0x5f, 0x60,
        ],
        // fld qword [rdi+64]; fabs; fstp dword [rdi+96]
        &[0xdd, 0x47, 0x40, 0xd9, 0xe1, 0xd9, 0x5f, 0x60],
    ];
    for (k, bytes) in programs.into_iter().enumerate() {
        let p = Program {
            bytes: bytes.to_vec(),
            taken: false,
        };
        check_modes(&mut h, &memory, &p, SEED ^ (16 + k as u64), 4000, &mut n);
    }
    assert!(n.whole > 10_000, "{n:?}");
}

#[test]
fn a_load_reads_back_what_was_stored() {
    let mut h = harness();
    let memory = Memory::new();
    let programs: [&[u8]; 6] = [
        // fld tbyte [rdi+64]; fstp dword [rdi+96]; fld dword [rdi+96]
        &[0xdb, 0x6f, 0x40, 0xd9, 0x5f, 0x60, 0xd9, 0x47, 0x60],
        // fst qword [rdi+96]; fld qword [rdi+96]; fadd st,st(1)
        &[0xdd, 0x57, 0x60, 0xdd, 0x47, 0x60, 0xd8, 0xc1],
        // fld dword [rdi+64]; fmul dword [rdi+68]; fstp dword [rdi+96];
        // fld dword [rdi+96]; fmul st,st(1)
        &[
            0xd9, 0x47, 0x40, 0xd8, 0x4f, 0x44, 0xd9, 0x5f, 0x60, 0xd9, 0x47, 0x60, 0xd8, 0xc9,
        ],
        // fxam; fstp dword [rsi+64]; fld dword [rsi+64]
        &[0xd9, 0xe5, 0xd9, 0x5e, 0x40, 0xd9, 0x46, 0x40],
        // fxch; ja over the fchs that follows; fst qword [rdi+96];
        // fld qword [rdi+96], where another register is loaded; fadd st,st(3)
        &[
            0xd9, 0xc9, 0x77, 0x02, 0xd9, 0xe0, 0xdd, 0x57, 0x60, 0xdd, 0x47, 0x60, 0xd8, 0xc3,
        ],
        // fst st(7); fst qword [rdi+96]; fld qword [rdi+96] without room
        &[0xdd, 0xd7, 0xdd, 0x57, 0x60, 0xdd, 0x47, 0x60],
    ];
    for (k, bytes) in programs.into_iter().enumerate() {
        let p = Program {
            bytes: bytes.to_vec(),
            taken: false,
        };
        let mut n = Count::default();
        check_modes(&mut h, &memory, &p, SEED ^ (32 + k as u64), 4000, &mut n);
        let most = match k {
            3 => n.faults,
            5 => n.early,
            _ => n.whole,
        };
        assert!(most > 2000, "{n:?}");
    }
}

/// The load overflows the stack before it can find a denormal.
#[test]
fn a_load_with_no_room_raises_no_other_flag() {
    let mut h = Harness::new();
    let memory = Memory::new();
    let mut n = Count::default();
    // After fld qword [rdi+64], and fmul st,st(0) for a double.
    let loads: [&[u8]; 2] = [&[0xdd, 0x47, 0x40], &[0xdd, 0x47, 0x40, 0xd8, 0xc8]];
    let ways: [&[u8]; 2] = [
        // fst st(7), which is where the next one goes
        &[0xdd, 0xd7],
        // fld st(0) until it is full; ja over the fchs that follows, and then
        // nothing is known about the next place
        &[0xd9, 0xc0, 0xd9, 0xc0, 0xd9, 0xc0, 0x77, 0x02, 0xd9, 0xe0],
    ];
    let ends: [&[u8]; 2] = [
        // fst dword [rdi+96]; fld dword [rdi+96]
        &[0xd9, 0x57, 0x60, 0xd9, 0x47, 0x60],
        // the same with qword
        &[0xdd, 0x57, 0x60, 0xdd, 0x47, 0x60],
    ];
    for (k, high) in [0x37d0_0000_u32, 0x1ed0_0000].into_iter().enumerate() {
        for way in ways {
            // mov dword [rdi+64],0; mov dword [rdi+68],high
            let mut bytes = vec![0xc7, 0x47, 0x40, 0, 0, 0, 0, 0xc7, 0x47, 0x44];
            bytes.extend(high.to_le_bytes());
            for part in [loads[k], way, ends[k]] {
                bytes.extend(part);
            }
            let p = Program {
                bytes,
                taken: false,
            };
            check(&mut h, &memory, &p, SEED ^ (80 + k as u64), 500, &mut n);
        }
    }
    assert!(n.early > 1500, "{n:?}");
}

/// Store and load only look alike here.
#[test]
fn a_load_from_another_place_reads_memory() {
    let mut h = Harness::new();
    let memory = Memory::new();
    let mut n = Count::default();
    let programs: [&[u8]; 4] = [
        // fst qword [rdi+96]; fld qword gs:[rdi+96]
        &[0xdd, 0x57, 0x60, 0x65, 0xdd, 0x47, 0x60],
        // fst qword [rdi+rcx*8+64]; fld qword [rdi+rcx*4+64]
        &[0xdd, 0x54, 0xcf, 0x40, 0xdd, 0x44, 0x8f, 0x40],
        // fst dword [rdi+96]; fld qword [rdi+96]
        &[0xd9, 0x57, 0x60, 0xdd, 0x47, 0x60],
        // fst qword [rdi+96]; fld qword [rdi+92]
        &[0xdd, 0x57, 0x60, 0xdd, 0x47, 0x5c],
    ];
    for (k, bytes) in programs.into_iter().enumerate() {
        let p = Program {
            bytes: bytes.to_vec(),
            taken: false,
        };
        check(&mut h, &memory, &p, SEED ^ (48 + k as u64), 500, &mut n);
    }
    assert!(n.whole > 1800, "{n:?}");
}

/// A double rounds to a number in its range where x87 still has one beyond.
#[test]
fn results_next_to_the_ends_of_a_double_are_exact() {
    let mut h = Harness::new();
    let memory = Memory::new();
    let mut n = Count::default();
    let one = 0x3ff0 << 48;
    let cases: [(u64, u64, u8); 6] = [
        // fmul and fdiv, to just below the smallest normal number
        (0x3fef_ffff_ffff_ffff, 0x0010 << 48, 0x4f),
        (0x001f_ffff_ffff_ffff, 0x4000 << 48, 0x77),
        // fmul and fadd, to just above the largest one
        (0x7fef_ffff_ffff_ffff, one + 1, 0x4f),
        (0x7fef_ffff_ffff_ffff, 0x7c90 << 48, 0x47),
        // fmul, to the same places of a store of 32 bits
        (0x380f_ffff_ffff_ffff, one, 0x4f),
        (0x47ef_ffff_ffff_ffff, one, 0x4f),
    ];
    let middles: [&[u8]; 3] = [
        &[],
        // fstp qword [rdi+96]; fld qword [rdi+96]
        &[0xdd, 0x5f, 0x60, 0xdd, 0x47, 0x60],
        // fstp dword [rdi+96]; fld dword [rdi+96]
        &[0xd9, 0x5f, 0x60, 0xd9, 0x47, 0x60],
    ];
    for (k, (a, b, op)) in cases.into_iter().enumerate() {
        for middle in middles {
            let mut bytes = Vec::new();
            for (at, v) in [(0x40, a), (0x44, a >> 32), (0x48, b), (0x4c, b >> 32)] {
                bytes.extend([0xc7, 0x47, at]); // mov dword [rdi+at],v
                bytes.extend((v as u32).to_le_bytes());
            }
            // fld qword [rdi+64]; the operation with qword [rdi+72]
            bytes.extend([0xdd, 0x47, 0x40, 0xdc, op, 0x48]);
            bytes.extend(middle);
            bytes.extend([0xdb, 0x7f, 0x50]); // fstp tbyte [rdi+80]
            let p = Program {
                bytes,
                taken: false,
            };
            check(&mut h, &memory, &p, SEED ^ (64 + k as u64), 200, &mut n);
        }
    }
    assert!(n.whole > 3000, "{n:?}");
}

// MMX and a few others work on `State` itself, with no run around them.
#[test]
fn every_instruction_finds_the_number_a_region_left() {
    use iced_x86::Mnemonic as M;
    let mut h = harness();
    let memory = Memory::new();
    let mut n = Count::default();
    let mut codes = std::collections::HashMap::new();
    let mut attempt = |bytes: &[u8]| {
        let i = Decoder::with_ip(64, bytes, origin(), DecoderOptions::NONE).decode();
        let unit = matches!(bytes[0], 0xd8..=0xdf)
            || (0..i.op_count()).any(|n| i.op_register(n).is_mm())
            || matches!(
                i.mnemonic(),
                M::Emms | M::Femms | M::Fxsave | M::Fxsave64 | M::Fxrstor | M::Fxrstor64
            );
        if i.is_invalid() || !unit {
            return;
        }
        // On its own, and in a run that a load opened.
        for before in [&[][..], &[0xd9, 0x47, 0x48]] {
            let p = Program {
                bytes: [before, &bytes[..i.len()]].concat(),
                taken: false,
            };
            let count = 1 + usize::from(!before.is_empty());
            let tries = codes.entry((i.code(), count)).or_insert(0);
            if *tries < 8 && attempt(&p).is_some_and(|e| e.count == count) {
                *tries += 1;
                check(&mut h, &memory, &p, SEED, 16, &mut n);
            }
        }
    };
    for op in 0xd8..=0xdf {
        for form in (0x47..0x80).step_by(8).chain(0xc0..=0xff) {
            attempt(&[op, form, 0x40]);
        }
    }
    for op in (0..=255).flat_map(|op| [vec![op], vec![0x38, op], vec![0x3a, op]]) {
        for prefix in [&[][..], &[0x48], &[0xf2], &[0xf3]] {
            for form in (0x47..0x80).step_by(8).chain((0xc1..=0xff).step_by(8)) {
                attempt(&[prefix, &[0x0f], &op, &[form, 0x40, 1]].concat());
            }
        }
    }
    codes.retain(|_, tries| *tries != 0);
    println!("{} {n:?}", codes.len());
    assert!(codes.len() > 300 && n.whole > 10_000, "{n:?}");
}

#[test]
fn the_same_holds_for_a_32_bit_program() {
    if std::env::var_os(NARROW).is_some() {
        return;
    }
    // The size of the program is a property of the process, and the images in
    // `Harness` change it for a moment.
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["jit2::diff::extended::x87::", "--test-threads=1"])
        .env(NARROW, "1")
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{log}");
    assert!(!log.contains("running 0 tests"), "{log}");
}

/// With integer and SSE code in between.
fn mixed(r: &mut Random, seed: u64) -> (Program, u64) {
    let mut bytes = Vec::new();
    let mut depth = 4;
    for _ in 0..2 + r.next() % 24 {
        match r.next() & 7 {
            0..=3 => instruction(r, &mut depth, &mut bytes, false),
            4 => passed(r, &mut depth, &mut bytes),
            _ => other(r, &mut bytes),
        }
    }
    let taken = false;
    // An index here, with no page to fault in.
    (Program { bytes, taken }, seed >> 60)
}

#[test]
fn x87_code_shares_registers_with_the_rest() {
    let n = random(mixed, SEED ^ 6, 1200, 24);
    assert!(n.whole > 7000 && n.faults == 0, "{n:?}");
}

fn stacks(r: &mut Random, seed: u64) -> (Program, u64) {
    let mut bytes = Vec::new();
    let mut depth = 4;
    let length = 1 + r.next() % if seed & 7 == 0 { 90 } else { 24 };
    for _ in 0..length {
        instruction(r, &mut depth, &mut bytes, false);
    }
    if seed >> 3 & 3 == 0 {
        instruction(r, &mut depth, &mut bytes, true);
        bytes.extend([0x8b, 0x06]); // mov eax,[rsi]
    }
    let taken = false;
    (Program { bytes, taken }, HOLE)
}

#[test]
fn random_stacks_match_the_software_unit() {
    let n = random(stacks, SEED, 600, 48);
    let total = 600 * 48;
    assert!(n.whole > total / 4 && n.faults > total / 20 && n.early < total / 3);
    assert!(n.precision < total / 50, "{n:?}");
}

// BLACK_DIFF_SEED=<seed in hex> BLACK_DIFF_CASES=1 repeats a failure.
#[test]
#[ignore = "millions of x87 cases"]
fn random_stacks_long() {
    let regions = std::env::var("BLACK_DIFF_CASES").map_or(20_000, |v| v.parse().unwrap());
    let seed = std::env::var("BLACK_DIFF_SEED").map_or(SEED ^ 1, |v| {
        u64::from_str_radix(v.trim_start_matches("0x"), 16).unwrap()
    });
    for make in [stacks, mixed, calls, loops, moves] {
        random(make, seed, regions, 48);
    }
}
