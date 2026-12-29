use super::*;
use crate::{
    jit2::{compile, flow, memory},
    native::Cpu,
};

const IP: u64 = 0x1000;
const PAGE: usize = 16384;

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

#[derive(Default)]
struct Code(Vec<u8>);

impl Code {
    // Register-direct when `disp` is None. Byte registers always need REX.
    fn op(&mut self, wide: bool, op: &[u8], reg: u8, rm: u8, disp: Option<i8>) {
        self.0
            .push(0x40 | u8::from(wide) << 3 | (reg >> 3) << 2 | rm >> 3);
        self.0.extend(op);
        let mode = if disp.is_some() { 0x40 } else { 0xc0 };
        self.0.push(mode | (reg & 7) << 3 | rm & 7);
        self.0.extend(disp.map(|d| d as u8));
    }

    fn update(&mut self, r: &mut Random, reg: u8, bytes: i8) {
        match r.below(3) {
            0 => self.op(true, &[0x8d], reg, reg, Some(bytes)),
            1 => {
                self.op(true, &[0x83], 0, reg, None);
                self.0.push(bytes as u8);
            }
            _ => {
                self.op(true, &[0x83], 5, reg, None);
                self.0.push(-bytes as u8);
            }
        }
    }

    fn repeat(&mut self) {
        let back = -(self.0.len() as i64 + 2);
        self.0.extend([0x75, i8::try_from(back).unwrap() as u8]);
    }
}

struct Loop {
    code: Vec<u8>,
    from: (u8, i64),
    to: (u8, i64),
    counter: u8,
    value: u8,
}

// A random loop of the supported shape. Both offsets locate the first element.
fn random(r: &mut Random) -> Loop {
    let mut names = [0u8, 1, 2, 3, 6, 7, 8, 9, 10, 11];
    for n in (1..names.len()).rev() {
        names.swap(n, r.below(n as u64 + 1) as usize);
    }
    let [p, q, counter, value, ..] = names;
    let mut c = Code::default();
    let (from, wide): (i8, bool) =
        [(1, false), (2, false), (4, false), (4, false), (8, true)][r.below(5) as usize];
    let signed = u8::from(from < 4 && r.below(2) == 0) << 3;
    let to: i8 = if wide { 8 } else { 1 << r.below(3) };
    let early = r.below(2) == 0;
    let mut moved = 0;
    if early {
        c.update(r, p, from);
        moved = from;
    }
    let disp = r.below(40) as i8 - 20;
    match from {
        1 => c.op(false, &[0x0f, 0xb6 | signed], value, p, Some(disp)),
        2 => c.op(false, &[0x0f, 0xb7 | signed], value, p, Some(disp)),
        _ => c.op(wide, &[0x8b], value, p, Some(disp)),
    }
    let from_ = (p, i64::from(disp + moved));
    if !early {
        c.update(r, p, from);
    }
    let mut constants = 0;
    for _ in 0..r.below(5) {
        match r.below(9) {
            n @ 0..5 => {
                c.op(wide, &[0xc1], [0, 1, 4, 5, 7][n as usize], value, None);
                c.0.push(r.next() as u8);
            }
            5 => {
                // bswap has its register in the opcode.
                c.0.extend([
                    0x40 | u8::from(wide) << 3 | value >> 3,
                    0x0f,
                    0xc8 | value & 7,
                ]);
            }
            6 => c.op(wide, &[0xf7], 2 + r.below(2) as u8, value, None),
            _ if constants < 3 => {
                constants += 1;
                c.op(
                    wide,
                    &[0x81],
                    [0, 1, 4, 5, 6][r.below(5) as usize],
                    value,
                    None,
                );
                c.0.extend((r.next() as u32).to_le_bytes());
            }
            _ => {}
        }
    }
    let early = r.below(2) == 0;
    let mut moved = 0;
    if early {
        c.update(r, q, to);
        moved = to;
    }
    let disp = r.below(40) as i8 - 20;
    if to == 2 {
        c.0.push(0x66);
    }
    c.op(
        wide,
        &[if to == 1 { 0x88 } else { 0x89 }],
        value,
        q,
        Some(disp),
    );
    let to_ = (q, i64::from(disp + moved));
    if !early {
        c.update(r, q, to);
    }
    let long = r.below(2) == 0;
    if r.below(2) == 0 {
        c.op(long, &[0x83], 5, counter, None); // sub counter,1
        c.0.push(1);
    } else {
        // DEC keeps the carry of the last ADD or SUB. Give it one.
        c.op(true, &[0x83], 0, p, None);
        c.0.push(0);
        c.op(long, &[0xff], 1, counter, None);
    }
    c.repeat();
    Loop {
        code: c.0,
        from: from_,
        to: to_,
        counter,
        value,
    }
}

fn build(code: &[u8], batches: bool) -> Emit {
    OFF.set(!batches);
    let e = compile(
        IP,
        |ip| {
            let tail = code.get(ip.checked_sub(IP)? as usize..)?;
            (!tail.is_empty()).then(|| tail.to_vec())
        },
        |_, _| true,
    );
    OFF.set(false);
    e.unwrap()
}

// Returns the number of entries, the exit and the final state.
fn run(e: &Emit, start: &Cpu, memory: &mut [u8]) -> (u64, u64, Cpu) {
    let code = flow::publish_once(e);
    let mut cpu = start.clone();
    let mut entries = 0;
    loop {
        entries += 1;
        let ip = memory::enter(memory.as_mut_ptr(), &mut cpu, |base, cpu| unsafe {
            code.run(cpu, base)
        });
        if ip != IP || cpu.trap != 0 {
            return (entries, ip, cpu);
        }
    }
}

fn same(a: &Cpu, b: &Cpu, what: &str) {
    assert_eq!(a.gpr, b.gpr, "{what}");
    assert_eq!(a.flags(), b.flags(), "{what}");
    assert_eq!(a.ymm, b.ymm, "{what}");
}

fn converts(tso: u8, unbounded: bool) {
    let mut r = Random(0x5eed + u64::from(tso));
    let (mut batched, mut near) = (0, 0);
    for case in 0..1500 {
        let l = random(&mut r);
        let what = format!("case {case} {:02x?}", l.code);
        let (fast, plain) = crate::tso::with_mode(tso, || {
            crate::jit2::with_unbounded(unbounded, || (build(&l.code, true), build(&l.code, false)))
        });
        assert!(fast.words.len() > plain.words.len() + 20, "{what}");
        for _ in 0..4 {
            let turns = 1 + r.below(150);
            let mut memory: Vec<u8> = (0..4096).map(|_| r.next() as u8).collect();
            let mut cpu = Cpu {
                gpr: std::array::from_fn(|_| r.next()),
                ymm: std::array::from_fn(|_| std::array::from_fn(|_| r.next())),
                mxcsr: 0x1f80,
                ..Cpu::default()
            };
            cpu.set_flags(r.next());
            let from = 1400 + r.below(64);
            // Apart, exactly in place, or so close that the turns interfere.
            let apart = r.below(3);
            let to = match apart {
                0 => 2700 + r.below(64),
                1 => from,
                _ => from + r.below(600) - 300,
            };
            cpu.gpr[l.from.0 as usize] = from.wrapping_add_signed(-l.from.1);
            cpu.gpr[l.to.0 as usize] = to.wrapping_add_signed(-l.to.1);
            cpu.gpr[l.counter as usize] = turns;
            let mut expected = memory.clone();
            let a = run(&plain, &cpu, &mut expected);
            let b = run(&fast, &cpu, &mut memory);
            assert_eq!(
                (a.0, a.1, a.2.trap),
                (turns, IP + l.code.len() as u64, 0),
                "{what}"
            );
            assert_eq!((b.1, b.2.trap), (a.1, 0), "{what}");
            same(&a.2, &b.2, &what);
            assert_eq!(memory, expected, "{what} {from} {to} {turns}");
            batched += u64::from(b.0 < a.0);
            near += u64::from(apart == 2 && b.0 < a.0);
            if apart == 0 {
                let one = if fast.words.contains(&(0x4e183ce0 | gpr64(l.value))) {
                    16
                } else {
                    32
                };
                assert_eq!(b.0, turns - (turns - 1) / one * (one - 1), "{what}");
            }
        }
    }
    assert!(batched > 1000 && near > 50, "{batched} {near}");
}

fn gpr64(n: u8) -> u32 {
    u32::from(n) + if n < 8 { 8 } else { 11 }
}

#[test]
fn batches_match_single_turns_for_random_conversions() {
    converts(1, false);
    converts(0, true);
}

// mov ecx,[rdx] / lea r8,[r8+4] / ror ecx,8 / lea rdx,[rdx+4]
// mov [r8-4],ecx / sub rax,1 / jne
const SWAP: &[u8] =
    b"\x8b\x0a\x4d\x8d\x40\x04\xc1\xc9\x08\x48\x8d\x52\x04\x41\x89\x48\xfc\x48\x83\xe8\x01\x75\xe9";
// movzx eax,byte[r8] / lea r8,[r8+1] / mov [r9],eax / lea r9,[r9+4]
// sub rdx,1 / jne
const WIDEN: &[u8] =
    b"\x41\x0f\xb6\x00\x4d\x8d\x40\x01\x41\x89\x01\x4d\x8d\x49\x04\x48\x83\xea\x01\x75\xeb";

fn detect(code: &[u8]) -> Option<Plan> {
    Plan::new(&super::detect(IP, &mut |ip| {
        Some(code.get((ip - IP) as usize..)?.to_vec())
    })?)
}

#[test]
fn only_loops_with_one_independent_element_per_turn_are_batched() {
    let swap = detect(SWAP).unwrap();
    assert_eq!((swap.count(), swap.turns), (32, 7));
    assert_eq!(swap.steps, [Step::Rotate(8)]);
    assert_eq!((swap.from.offset, swap.to.offset), (0, 0));
    assert!(detect(WIDEN).is_some());
    let edit = |at: usize, byte: u8| {
        let mut code = SWAP.to_vec();
        code[at] = byte;
        detect(&code)
    };
    assert!(edit(5, 8).is_none()); // the store skips elements
    assert!(edit(12, 0xfc).is_none()); // the source runs backwards
    assert!(edit(20, 2).is_none()); // two turns per count
    assert!(edit(21, 0x74).is_none()); // JE
    assert!(edit(22, 0xeb).is_none()); // back into the loop
    assert!(edit(1, 0x09).is_none()); // mov ecx,[rcx]
    assert!(edit(15, 0x50).is_none()); // stores another register
    // A volatile spin and a sum both carry a value between turns.
    assert!(detect(b"\x8b\x0a\x85\xc9\x75\xfa").is_none());
    assert!(detect(b"\x03\x0a\x48\x83\xc2\x04\x48\xff\xc8\x75\xf5").is_none());
}

#[test]
fn a_batch_can_be_disabled_and_needs_a_schedule_without_exact_slots() {
    let words = |tso, unbounded, on| {
        crate::tso::with_mode(tso, || {
            crate::jit2::with_unbounded(unbounded, || build(SWAP, on).words.len())
        })
    };
    let plain = words(1, false, false);
    assert!(words(1, false, true) > plain);
    assert_eq!(words(2, false, true), words(2, false, false));
    assert_eq!(words(0, false, true), words(0, false, false));
    assert!(words(0, true, true) > words(0, true, false));
}

// Two mapped pages between two unmapped ones.
struct Guarded(*mut u8);

impl Guarded {
    fn new() -> Self {
        unsafe {
            let map = libc::mmap(
                std::ptr::null_mut(),
                4 * PAGE,
                libc::PROT_NONE,
                libc::MAP_PRIVATE | libc::MAP_ANON,
                -1,
                0,
            );
            assert_ne!(map, libc::MAP_FAILED);
            let inside = map.byte_add(PAGE);
            let access = libc::PROT_READ | libc::PROT_WRITE;
            assert_eq!(libc::mprotect(inside, 2 * PAGE, access), 0);
            Self(map.cast())
        }
    }

    fn bytes(&mut self) -> &mut [u8] {
        unsafe { std::slice::from_raw_parts_mut(self.0.add(PAGE), 2 * PAGE) }
    }
}

impl Drop for Guarded {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.0.cast(), 4 * PAGE) };
    }
}

#[test]
fn a_fault_in_a_batch_leaves_the_state_before_its_first_turn() {
    let [fast, plain] = [true, false].map(|on| crate::tso::with_mode(1, || build(SWAP, on)));
    let edge = 3 * PAGE as u64;
    // Turns that fit in front of the unmapped page: in the source or in the
    // destination, on a page boundary and inside of a vector.
    for (from, to) in [
        (edge - 400, edge - 5000),
        (edge - 5000, edge - 400),
        (edge - 5000, edge - 402),
        (edge - 256, edge - 256),
        (edge - 402, edge - 402),
    ] {
        let mut a = Guarded::new();
        let mut b = Guarded::new();
        for memory in [&mut a, &mut b] {
            let mut r = Random(7);
            memory.bytes().fill_with(|| r.next() as u8);
        }
        let mut cpu = Cpu::default();
        cpu.set_flags(0x8d5);
        (cpu.gpr[2], cpu.gpr[8], cpu.gpr[0], cpu.gpr[1]) = (from, to, 5000, 99);
        let whole = |m: &Guarded| unsafe { std::slice::from_raw_parts_mut(m.0, 4 * PAGE) };
        let (_, stop, wanted) = run(&plain, &cpu, whole(&a));
        assert_eq!(wanted.trap, 1);
        // Continue like the baseline would, from the exact start of a turn.
        let (entries, ip, mut state) = run(&fast, &cpu, whole(&b));
        assert_eq!((ip, state.completed), (IP, 0));
        assert!(entries > 1);
        // In place, single turns take the batches that cross a page.
        assert!(from == to || (5000 - state.gpr[0]).is_multiple_of(32));
        (state.trap, state.fault) = (0, 0);
        let (_, ip, state) = run(&plain, &state, whole(&b));
        assert_eq!(
            (ip, state.trap, state.completed),
            (stop, 1, wanted.completed)
        );
        same(&state, &wanted, "fault");
        assert_eq!(a.bytes(), b.bytes());
    }
}

#[test]
#[ignore = "ARM64 loop timing"]
fn conversion_timing() {
    const TURNS: usize = 1 << 21;
    crate::jit2::order::PRESUME.set(true);
    for (name, code, regs) in [
        ("swap", SWAP, [2, 8, 0]),
        ("widen", WIDEN, [8, 9, 2]),
        ("fill", FILL, [2, 1, 9]),
    ] {
        for on in [false, true] {
            let e = crate::tso::with_mode(1, || memory::with_bounds((0, 0), || build(code, on)));
            // Close the loop inside of the region, as linked code does.
            let mut e = e;
            for exit in std::mem::take(&mut e.exits) {
                if exit.kind == ExitKind::Direct(IP) {
                    let back = 0usize.wrapping_sub(exit.word) as u32;
                    let conditional = e.words[exit.word] >> 24 == 0x54;
                    e.words[exit.word] |= if conditional {
                        (back & 0x7ffff) << 5
                    } else {
                        back & 0x3ffffff
                    };
                } else {
                    e.exits.push(exit);
                }
            }
            let code = flow::publish_once(&e);
            let turns = if name == "fill" { TURNS / 32 } else { TURNS };
            let mut memory = vec![0u8; 8 * TURNS + 64];
            let mut best = f64::MAX;
            for _ in 0..5 {
                let mut cpu = Cpu::default();
                if name == "fill" {
                    memory.fill(0xaa);
                }
                for (r, v) in regs.into_iter().zip([0, 4 * TURNS + 64, turns]) {
                    cpu.gpr[r] = v as u64;
                }
                let start = std::time::Instant::now();
                while unsafe { code.run(&mut cpu, memory.as_mut_ptr()) } == IP {}
                best = best.min(start.elapsed().as_secs_f64() * 1e9 / turns as f64);
                if name == "fill" {
                    assert_eq!(cpu.gpr[1], memory.len() as u64);
                    assert_eq!(memory[4 * TURNS + 63], 0xaa);
                    assert!(memory[4 * TURNS + 64..].iter().all(|&x| x == 0));
                }
            }
            println!("{name} batches={on} ns/element={best:.3}");
        }
    }
}

// Two stores before the increment, six with negative displacements.
// The last store uses the double-precision spelling of the same move.
const FILL: &[u8] = &[
    0x0f, 0x29, 0x19, 0x0f, 0x29, 0x59, 16, 0x48, 0x81, 0xc1, 128, 0, 0, 0, 0x0f, 0x29, 0x59, 160,
    0x0f, 0x29, 0x59, 176, 0x0f, 0x29, 0x59, 192, 0x49, 0xff, 0xc9, 0x0f, 0x29, 0x59, 208, 0x0f,
    0x29, 0x59, 224, 0x66, 0x0f, 0x29, 0x59, 240, 0x75, 0xd4,
];

#[test]
fn vector_fills_match_single_turns() {
    for (code, stride) in [
        (FILL, 128),
        (
            &b"\x0f\x11\x09\x48\x83\xc1\x10\x41\x83\xe9\x01\x75\xf3"[..],
            16,
        ),
    ] {
        let [plain, fast] = [false, true].map(|on| crate::tso::with_mode(1, || build(code, on)));
        for turns in [1, 3, 4, 5, 16, 32, 33, 77] {
            let mut memory = vec![0xcc; 16384];
            let mut expected = memory.clone();
            let mut cpu = Cpu::default();
            cpu.ymm[3] = [1, 2, 3, 4];
            cpu.ymm[1] = [5, 6, 7, 8];
            cpu.gpr[1] = 128;
            cpu.gpr[9] = turns;
            cpu.set_flags(0x8d5);
            let a = run(&plain, &cpu, &mut expected);
            let b = run(&fast, &cpu, &mut memory);
            assert_eq!(
                (b.1, b.2.trap, b.2.gpr[1], b.2.gpr[9]),
                (IP + code.len() as u64, 0, 128 + turns * stride, 0)
            );
            assert_eq!(memory, expected);
            same(&a.2, &b.2, "fill");
            if turns * stride > 512 {
                assert!(b.0 < a.0);
            }
        }
    }
}

#[test]
fn fills_require_a_single_contiguous_pattern() {
    for (index, byte) in [(5, 0x51), (6, 32), (10, 64), (26, 0x48)] {
        let mut code = FILL.to_vec();
        code[index] = byte;
        let [a, b] = [true, false].map(|on| crate::tso::with_mode(1, || build(&code, on)));
        assert_eq!(a.words, b.words);
    }
}

#[test]
fn a_fill_can_replay_a_partially_written_batch_at_a_page_fault() {
    let [plain, fast] = [false, true].map(|on| crate::tso::with_mode(1, || build(FILL, on)));
    let mut cpu = Cpu::default();
    cpu.gpr[1] = 3 * PAGE as u64 - 512 - 176;
    cpu.gpr[9] = 12;
    cpu.ymm[3] = [1, 2, 3, 4];
    let mut a = Guarded::new();
    let mut b = Guarded::new();
    let whole = |m: &Guarded| unsafe { std::slice::from_raw_parts_mut(m.0, 4 * PAGE) };
    let (_, stop, expected) = run(&plain, &cpu, whole(&a));
    let (_, ip, mut state) = run(&fast, &cpu, whole(&b));
    assert_eq!((ip, state.trap, state.gpr[9]), (IP, 1, 8));
    (state.trap, state.fault) = (0, 0);
    let (_, ip, state) = run(&plain, &state, whole(&b));
    assert_eq!((ip, state.trap), (stop, 1));
    same(&expected, &state, "replayed fill");
    assert_eq!(a.bytes(), b.bytes());
}
