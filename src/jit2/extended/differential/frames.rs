//! One path of x87 code as every kind of guest gets it: in both sizes, for one
//! thread and for many, with a limit and without. Tier one runs it next to
//! that, one instruction at a time. Frames often end where the memory does, so
//! a fault may come at any access.
use super::*;
use crate::{
    jit2::{SHIPPED, diff::doubles, memory, order, with_unbounded},
    wow,
};
use iced_x86::{Mnemonic as M, OpKind};
use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
};

/// Where the code lies in both sizes.
const START: u64 = 0x40_1000;
/// All that a 32-bit program can name.
const SPAN: usize = 1 << 32;

/// Two pages at an address whose lower half is zero, nothing up to the end of
/// what a guest can name, and nothing right below.
struct Space {
    mapping: *mut libc::c_void,
    origin: *mut u8,
}

impl Space {
    fn new() -> Self {
        let flags = libc::MAP_PRIVATE | libc::MAP_ANON;
        // SAFETY: a fresh anonymous mapping, released only in Drop.
        unsafe {
            let p = std::ptr::null_mut();
            let mapping = libc::mmap(p, 3 * SPAN, libc::PROT_NONE, flags, -1, 0);
            assert_ne!(mapping, libc::MAP_FAILED);
            let origin = mapping.byte_add(PAGE + mapping.align_offset(PAGE));
            let origin = origin.map_addr(|a| a.next_multiple_of(SPAN));
            let rw = libc::PROT_READ | libc::PROT_WRITE;
            assert_eq!(libc::mprotect(origin, 2 * PAGE, rw), 0);
            Self {
                mapping,
                origin: origin.cast(),
            }
        }
    }
}

impl Drop for Space {
    fn drop(&mut self) {
        // SAFETY: nothing keeps an address into the mapping.
        unsafe { libc::munmap(self.mapping, 3 * SPAN) };
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Alone,
    Metered,
    Coarse,
    Unbounded,
}

#[derive(Clone, Copy, Debug)]
struct Guest {
    wide: bool,
    kind: Kind,
    /// Its memory starts at address zero of the host.
    flat: bool,
    /// Without the counters between instructions that only tests have.
    shipped: bool,
}

impl Guest {
    fn new(seed: u64, wide: bool) -> Self {
        let kind = [
            Kind::Unbounded,
            Kind::Unbounded,
            Kind::Coarse,
            Kind::Metered,
            Kind::Alone,
        ][(seed >> 8) as usize % 5];
        let parallel = matches!(kind, Kind::Coarse | Kind::Unbounded);
        Self {
            wide,
            kind,
            // A 32-bit program would need the first 4 GiB of this process.
            flat: wide && parallel && seed >> 16 & 1 != 0,
            shipped: seed >> 17 & 3 != 0,
        }
    }

    /// Also through the format of the cache on disk.
    fn compile(self, module: &mut Image, code: &[u8], taken: bool) -> Emit {
        let fetch = |ip: u64| {
            let rest = code.get(ip.checked_sub(START)? as usize..)?;
            (!rest.is_empty()).then(|| rest.to_vec())
        };
        let mut make = || {
            let emit = compile(START, fetch, |_, _| taken).unwrap();
            crate::jit2::aot::round_trip(module, code, &emit)
        };
        let parallel = matches!(self.kind, Kind::Coarse | Kind::Unbounded);
        SHIPPED.set(self.shipped);
        order::PRESUME.set(parallel);
        order::set_flat(self.flat);
        let emit = with_unbounded(self.kind == Kind::Unbounded, || match self.kind {
            Kind::Alone => make(),
            Kind::Metered => memory::concurrent(make),
            _ => crate::tso::with_mode(1, || memory::concurrent(make)),
        });
        SHIPPED.set(false);
        order::PRESUME.set(false);
        order::set_flat(false);
        emit
    }
}

/// What the runs went through.
#[derive(Default, Debug)]
struct Seen {
    whole: usize,
    left: usize,
    early: usize,
    faults: usize,
    unaligned: usize,
    /// A result that the next instruction stores, and a store that the next
    /// one loads again.
    stored: usize,
    reloaded: usize,
    calls: usize,
    controls: usize,
}

fn operation(i: &Instruction) -> bool {
    use M::*;
    matches!(
        i.mnemonic(),
        Fadd | Faddp
            | Fsub
            | Fsubp
            | Fsubr
            | Fsubrp
            | Fmul
            | Fmulp
            | Fdiv
            | Fdivp
            | Fdivr
            | Fdivrp
            | Fsqrt
            | Fiadd
            | Fisub
            | Fisubr
            | Fimul
            | Fidiv
            | Fidivr
    )
}

fn real_store(i: &Instruction) -> bool {
    matches!(i.mnemonic(), M::Fst | M::Fstp)
        && i.op0_kind() == OpKind::Memory
        && i.memory_size().size() <= 8
}

fn stores(i: &Instruction) -> bool {
    use M::*;
    matches!(i.mnemonic(), Fst | Fstp | Fist | Fistp | Fisttp)
}

fn same_place(a: &Instruction, b: &Instruction) -> bool {
    a.memory_base() == b.memory_base()
        && a.memory_displacement64() == b.memory_displacement64()
        && a.memory_size() == b.memory_size()
}

impl Seen {
    fn step(&mut self, last: &Instruction, i: &Instruction) {
        self.stored += usize::from(operation(last) && real_store(i));
        self.reloaded += usize::from(
            real_store(last)
                && i.mnemonic() == M::Fld
                && i.op0_kind() == OpKind::Memory
                && same_place(last, i),
        );
        self.calls += usize::from(last.mnemonic() == M::Ret);
        self.controls += usize::from(last.mnemonic() == M::Fldcw);
    }
}

/// `depth` values are on the x87 stack at first.
struct Path {
    bytes: Vec<u8>,
    depth: u32,
    repeat: bool,
}

fn path(seed: u64, wide: bool) -> Path {
    let mut r = Random(seed);
    let n = r.next();
    let repeat = n >> 8 & 3 == 0;
    match n & 7 {
        0..=4 => {
            let depth = if n >> 10 & 1 != 0 { 4 } else { 0 };
            let bytes = doubles::path(r.next(), wide, depth, repeat, START);
            Path {
                bytes,
                depth,
                repeat,
            }
        }
        5 | 6 if repeat => Path {
            bytes: looped(&mut r),
            depth: 4,
            repeat,
        },
        5 | 6 => {
            let mut bytes = Vec::new();
            let mut depth = 4;
            for _ in 0..1 + r.next() % 24 {
                let fault = r.next() & 63 == 0;
                instruction(&mut r, &mut depth, &mut bytes, fault);
            }
            if bytes.is_empty() {
                bytes.push(0x90);
            }
            Path {
                bytes,
                depth: 4,
                repeat: false,
            }
        }
        _ => Path {
            bytes: called(&mut r, false),
            depth: 4,
            repeat: false,
        },
    }
}

/// RBP, RSP and RDI, and the first address without access.
struct Places {
    base: usize,
    limit: u64,
    pointers: [u64; 3],
}

fn places(n: u64, guest: Guest) -> Places {
    // The end of the data is the end of the memory, or that is far away.
    let edge = !guest.flat && n >> 8 & 1 != 0;
    let limit = if edge { SIZE } else { 2 * PAGE } as u64;
    let (near, k) = (SIZE as u64, (n >> 12 & 7) * 8);
    let frame = 448;
    let mut pointers = [frame, frame - u64::from(doubles::FRAME), 256];
    match n & 15 {
        // The slots by another name.
        0 | 1 if !guest.flat => pointers[2] = frame - 48,
        2 => pointers[2] = limit + 128 + k,
        3 => pointers = [limit + 64 + k, limit + 64, 256],
        4 if edge => pointers[2] = near - k,
        5 | 6 if edge => pointers[0] = near + 56 - k,
        7 | 8 if edge => pointers[1] = near - k,
        // Below zero is no memory of a program, so nobody wraps around there.
        9 | 10 if !edge && !guest.flat => pointers[0] = k / 2,
        _ => {}
    }
    if n >> 16 & 7 == 0 {
        pointers[(n >> 20) as usize % 3] += 1 + (n >> 24 & 6);
    }
    Places {
        base: if edge { 2 * PAGE - SIZE } else { 0 },
        limit,
        pointers,
    }
}

fn check(h: &mut Harness, space: &Space, guest: Guest, seed: u64, states: usize, n: &mut Seen) {
    let p = path(seed, guest.wide);
    let code = &p.bytes;
    // RBP would lie in memory as an address of the host.
    let flat = guest.flat && !code.contains(&0x55);
    let guest = Guest { flat, ..guest };
    let published = flow::publish_once(&guest.compile(&mut h.module, code, p.repeat));
    let mut steps = HashMap::new();
    let mut decoder = wow::Decoder::with_ip(64, code, START, DecoderOptions::NONE);
    let (mut status, mut clears) = (false, false);
    while decoder.can_decode() {
        let i = decoder.decode();
        assert!(!i.is_invalid(), "seed={seed:x} {code:02x?}");
        status |= i.mnemonic() == M::Fnstsw;
        clears |= i.mnemonic() == M::Fnclex;
        let at = (i.ip() - START) as usize;
        let bytes = &code[at..at + i.len()];
        let (pages, table) = (&mut h.pages, &mut h.table);
        let block = arm::translate(i.ip(), bytes, false, pages, table, &Default::default());
        steps.insert(i.ip(), (i, block.unwrap().next().unwrap().1));
    }
    if status && clears {
        // FNSTSW would carry the difference that is allowed below.
        return;
    }
    let end = START + code.len() as u64;
    let host = if guest.flat {
        space.origin.addr() as u64
    } else {
        0
    };
    let mut random = Random(seed ^ 0x1f83_d9ab_fb41_bd6b);
    for index in 0..states {
        let mut a = state(&mut random, &mut h.image.mem[..SIZE]);
        let place = places(random.next(), guest);
        if p.depth == 0 {
            a.x87.used = 0;
        }
        if status {
            a.x87.status |= 32;
        }
        for (reg, value) in [5, 4, 7].into_iter().zip(place.pointers) {
            a.gpr[reg] = value;
        }
        a.gpr[6] = place.limit + 256;
        if !guest.wide {
            for reg in &mut a.gpr {
                *reg &= u64::from(u32::MAX);
            }
        }
        let mut b = a.clone();
        b.remaining = index as u64 & 3;
        for reg in 4..8 {
            b.gpr[reg] += host;
        }
        // SAFETY: the first two pages are there.
        let data = unsafe {
            let data = std::slice::from_raw_parts_mut(space.origin.add(place.base), SIZE);
            data.copy_from_slice(&h.image.mem[..SIZE]);
            data
        };
        let base = if guest.flat {
            std::ptr::null_mut()
        } else {
            data.as_mut_ptr()
        };
        let before = fpcr();
        // SAFETY: a stray access hits memory without access and leaves.
        let actual = unsafe { published.run(&mut b, base) };
        assert_eq!(fpcr(), before, "FPCR of the host, seed={seed:x}");
        for reg in 4..8 {
            b.gpr[reg] -= host;
        }
        if host != 0 {
            if b.x87.operand >= host {
                b.x87.operand -= host;
            }
            b.fault = b.fault.wrapping_sub(host);
        }
        let context = || {
            let mut list: Vec<_> = steps.values().map(|s| s.0).collect();
            list.sort_by_key(Instruction::ip);
            let list: Vec<_> = list.iter().map(|i| format!("{:x} {i}", i.ip())).collect();
            format!(
                "seed={seed:x} state={index} {guest:?} places={:x?} cw={:x} mxcsr={:x} stop={actual:x} trap={} fault={:x} {list:#?}",
                place.pointers, a.x87_control, a.mxcsr, b.trap, b.fault,
            )
        };
        let context = context();
        let mut again = false;
        match b.trap {
            0 if actual == end => n.whole += 1,
            0 => n.left += 1,
            // Ordered accesses stay inside of 16 bytes.
            _ if b.jit.unaligned => {
                assert!(matches!(guest.kind, Kind::Coarse | Kind::Unbounded));
                n.unaligned += 1;
                again = true;
            }
            _ if b.fault.wrapping_add(host) == 0 => n.early += 1,
            _ => {
                let low = b.fault as u32 as u64;
                assert!((place.limit..SPAN as u64).contains(&low), "{context}");
                n.faults += 1;
                again = true;
            }
        }
        let (mut ip, mut done, mut undefined) = (START, 0, 0);
        let mut last = Instruction::default();
        // A loop comes by the same address with another count in ECX.
        while ip != actual || a.gpr[1] != b.gpr[1] {
            let (i, block) = steps
                .get(&ip)
                .unwrap_or_else(|| panic!("tier one went to {ip:x} {context}"));
            n.step(&last, i);
            last = *i;
            undefined = undefined & !i.rflags_modified() | i.rflags_undefined();
            a.remaining = 1;
            ip = block.code.run(&mut a, &mut h.image, &h.table);
            assert_eq!(a.trap, 0, "tier one at {ip:x} {context}");
            done += 1;
        }
        if b.trap != 0 && !p.repeat {
            assert_eq!(b.completed, done, "completed {context}");
        }
        if b.x87.status & !a.x87.status == 32 {
            // A result that only a double had to round, before any other.
            b.x87.status &= !32;
        }
        let stop = steps
            .get(&actual)
            .map(|s| s.0)
            .filter(|i| again && stores(i));
        if stop.is_some() {
            // It has raised its flags already, the ones it raises again, and
            // so has a load that takes its value from this store.
            b.x87.status &= a.x87.status | !0x3f;
        }
        assert_eq!(b.x87.occupied(), a.x87.occupied(), "x87 {context}");
        assert_eq!(b.x87_control, a.x87_control, "control {context}");
        assert_eq!(b.mxcsr, a.mxcsr, "MXCSR {context}");
        assert_eq!(b.gpr, a.gpr, "GPR {context}");
        assert_eq!(b.ymm, a.ymm, "YMM {context}");
        let mask = 0x8d5 & flag_mask(undefined);
        assert_eq!(b.flags() & mask, a.flags() & mask, "RFLAGS {context}");
        if let Some(i) = stop.filter(|i| i.memory_size().size() == 10) {
            // The first eight bytes are there when the other two fault. That
            // is seen before at the end of a page, but these bounds are not.
            let at = a.gpr[i.memory_base().number()].wrapping_add(i.memory_displacement64());
            let at = SIZE.min(at as usize)..SIZE.min(at as usize + 8);
            data[at.clone()].copy_from_slice(&h.image.mem[at]);
        }
        if data != &h.image.mem[..SIZE] {
            let at = (0..SIZE).find(|&n| data[n] != h.image.mem[n]).unwrap();
            panic!("memory[{at:#x}] {context}");
        }
    }
}

fn run(wide: bool, seed: u64, paths: usize, states: usize) -> Seen {
    let mut h = Harness::new();
    let space = Space::new();
    // The harness has parsed a 64-bit program.
    wow::enable(!wide);
    let mut n = Seen::default();
    let mut seeds = Random(seed);
    for path in 0..paths {
        let seed = if path == 0 { seed } else { seeds.next() };
        let guest = Guest::new(seed, wide);
        check(&mut h, &space, guest, seed, states, &mut n);
    }
    println!("wide={wide} {n:?}");
    n
}

// BLACK_DIFF_SEED=<seed in hex> BLACK_DIFF_CASES=1 repeats a failure.
fn cases(paths: usize) -> (u64, usize) {
    let paths = std::env::var("BLACK_DIFF_CASES").map_or(paths, |v| v.parse().unwrap());
    let seed = std::env::var("BLACK_DIFF_SEED").map_or(SEED ^ 32, |v| {
        u64::from_str_radix(v.trim_start_matches("0x"), 16).unwrap()
    });
    (seed, paths)
}

fn test(wide: bool) {
    let (seed, paths) = cases(1500);
    let n = run(wide, seed, paths, 16);
    if paths >= 1500 {
        let runs = paths * 16;
        assert!(n.whole > runs / 4 && n.faults > runs / 20, "{n:?}");
        assert!(n.unaligned > runs / 100, "{n:?}");
        assert!(
            n.stored.min(n.reloaded).min(n.calls).min(n.controls) > 100,
            "{n:?}"
        );
    }
}

#[test]
fn frames_match_tier_one_for_every_guest() {
    test(true);
}

/// What the test `name` of this file prints as the only one of a process. The
/// size of the program is a property of the process.
fn child(name: &str, variable: &str, value: &str) -> String {
    let name = format!("jit2::diff::extended::x87::frames::{name}");
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &name, "--nocapture"])
        .env(variable, value)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{text}{errors}");
    text
}

#[test]
fn frames_match_tier_one_in_32_bits() {
    const CHILD: &str = "BLACK_TEST_NARROW_FRAMES";
    if std::env::var_os(CHILD).is_some() {
        return test(false);
    }
    println!("{}", child("frames_match_tier_one_in_32_bits", CHILD, "1"));
}

/// The cache on disk needs this: no address of a process is in its regions.
#[test]
fn frames_compile_alike_in_every_process() {
    const CHILD: &str = "BLACK_TEST_FRAMES_CODE";
    let name = "frames_compile_alike_in_every_process";
    if let Ok(size) = std::env::var(CHILD) {
        let mut h = Harness::new();
        let wide = size == "64";
        wow::enable(!wide);
        let mut words = DefaultHasher::new();
        let mut seeds = Random(SEED ^ 33);
        for _ in 0..800 {
            let seed = seeds.next();
            let p = path(seed, wide);
            let emit = Guest::new(seed, wide).compile(&mut h.module, &p.bytes, p.repeat);
            emit.words.hash(&mut words);
        }
        return println!("<{size} {:x}>", words.finish());
    }
    for size in ["32", "64"] {
        let [first, second] = [0, 1].map(|_| {
            let text = child(name, CHILD, size);
            let at = text.find('<').unwrap()..text.find('>').unwrap();
            text[at].to_owned()
        });
        assert_eq!(first, second);
        assert!(first.starts_with(&format!("<{size} ")));
    }
}
