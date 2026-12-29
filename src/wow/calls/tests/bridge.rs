//! Every function of the headers, called by its plan and by the bridge. The
//! 64-bit side has to find the same in both, also where its frame is: a wait
//! that was interrupted goes on in the dispatcher only then. And the program
//! has to find the same when they return. BLACK_WOW_SEED picks other arguments.
use super::*;
use crate::vm::{Vm, fast::Context};
use crate::wow::bridge::{Bridge, CALL_DONE, Function};
use crate::wow::types::Structure;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

/// What the program owns on both sides of its stack pointer.
const STACK: u64 = WINDOW + 256;
/// Bytes of its other memory where something can start, few enough for things
/// to overlap, and more behind them for what is longer.
const STARTS: u64 = 1024;
const TAIL: u64 = WINDOW + 128;
/// In front of them are locks, each in a piece of its own.
const LOCKS: u64 = 4;
const PIECE: u64 = 64;
const RETURN: u32 = 0x40_1234;

#[derive(Debug, Default, PartialEq)]
struct Found {
    registers: [u64; 5],
    reals: [u64; 4],
    /// From the frame up to the stack of the program.
    frame: Vec<u8>,
}

thread_local! {
    /// The stack pointer of the program, how many arguments, and a seed.
    static CALL: Cell<(u64, u64, u64)> = Default::default();
    static FOUND: RefCell<Found> = Default::default();
}

/// Notes the call, and writes over half of the copies that came with it.
extern "C" fn scribble(cpu: &mut Cpu) -> u32 {
    let (stack, count, mut seed) = CALL.get();
    let frame = cpu.gpr[4];
    let bytes = |from: u64| {
        let len = (stack - from) as usize;
        unsafe { std::slice::from_raw_parts_mut(cpu.fast.write(from, len).unwrap(), len) }
    };
    FOUND.set(Found {
        registers: [1, 2, 8, 9, 4].map(|r| cpu.gpr[r]),
        reals: [0, 1, 2, 3].map(|i| cpu.ymm[i][0]),
        frame: bytes(frame).to_vec(),
    });
    let mut value = || match random(&mut seed) % 8 {
        0 => 0,
        1 => 1 << 40,
        2 => u64::MAX,
        3 => crate::pe::IMPORTS + 32,
        4 => GATES + 64,
        5 => random(&mut seed) >> 40,
        _ => random(&mut seed),
    };
    for unit in bytes(frame + 8 + 8 * count.max(4)).chunks_mut(8) {
        let new = value().to_le_bytes();
        if value() & 1 == 0 {
            unit.copy_from_slice(&new[..unit.len()]);
        }
    }
    for register in [0, 1, 2, 8, 9] {
        cpu.gpr[register] = value();
    }
    0
}

/// How many words of the stack a parameter takes.
fn slots(kind: &Type) -> usize {
    match kind {
        Type::Long | Type::Double => 2,
        Type::Bytes(n) => n.div_ceil(4) as usize,
        _ => 1,
    }
}

/// A program below 4 GB.
struct Caller {
    vm: Vm<'static>,
    seed: u64,
    gates: [u32; 3],
    data: u64,
    counts: BTreeMap<&'static str, u32>,
}

impl Caller {
    fn new(seed: u64) -> Self {
        let mut file = crate::tests::pe(&[0xc3]);
        file[0x98 + 24..][..8].copy_from_slice(&0x1000_0000u64.to_le_bytes());
        let mut vm = Vm::new(crate::pe::Image::parse(&file).unwrap());
        let data = (vm.image.stack - 0x10000).next_multiple_of(PIECE);
        assert!(data < GATES);
        let mut bridge = Box::<Bridge>::default();
        bridge.gates.set_twins(data - 0x8000);
        for lock in 1..=LOCKS {
            let at = data - PIECE * lock;
            vm.section(&mut bridge, at).unwrap();
            vm.lock(&mut bridge, at + PIECE / 2).unwrap();
        }
        let gates = [1 << 40, 1 << 41, 0x1234_5678_9abc].map(|v| bridge.gates.narrow(v));
        vm.bridge = Some(bridge);
        Self {
            vm,
            seed,
            gates,
            data,
            counts: BTreeMap::new(),
        }
    }

    fn below(&mut self, n: u64) -> u64 {
        random(&mut self.seed) % n
    }

    fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.below(from.len() as u64) as usize]
    }

    fn word(&mut self) -> u32 {
        match self.below(8) {
            0 => 0,
            1 => self.pick(&self.gates.clone()),
            2 => u32::MAX - self.below(3) as u32,
            3 => (GATES + 16 * self.below(8)) as u32,
            4 => self.below(100) as u32,
            _ => random(&mut self.seed) as u32,
        }
    }

    fn structure(&mut self, id: u32) -> Option<Rc<Structure>> {
        self.vm.bridge.as_mut().unwrap().types.structure(id)
    }

    fn spans(&self, stack: u64) -> [Range<usize>; 2] {
        let front = PIECE * LOCKS;
        [
            (self.data - front, front + STARTS + TAIL),
            (stack - STACK, 2 * STACK),
        ]
        .map(|(at, len)| {
            let at = self.vm.image.offset(at, len as usize).unwrap();
            at..at + len as usize
        })
    }

    /// The memory of the program, with its stack in the second part.
    fn memory(&self, stack: u64) -> [Vec<u8>; 2] {
        self.spans(stack).map(|s| self.vm.image.mem[s].to_vec())
    }

    fn set_memory(&mut self, stack: u64, memory: &[Vec<u8>; 2]) {
        for (span, bytes) in self.spans(stack).into_iter().zip(memory) {
            self.vm.image.mem[span].copy_from_slice(bytes);
        }
    }

    /// The words of a call that a plan can mostly make.
    fn arguments(&mut self, signature: &Signature, stack: u64) -> Vec<u32> {
        // The size of what a parameter counts, in bytes or else in elements.
        let mut counted = [0; MOST];
        for kind in &signature.parameters {
            let (count, size) = match *kind {
                Type::Words { count, .. } => (count, 4),
                Type::Struct { count, id, .. } => {
                    (count, self.structure(id).map_or(4, |s| s.sizes[0]))
                }
                _ => continue,
            };
            match count {
                Count::Parameter(k) => counted[usize::from(k)] = 1,
                Count::Bytes(k) => counted[usize::from(k)] = size,
                _ => {}
            }
        }
        let mut words = Vec::new();
        for (kind, size) in signature.parameters.iter().zip(counted) {
            let word = match kind {
                Type::Key if self.below(2) == 0 => 0x8000_0000 + self.below(8) as u32,
                Type::Overlapped | Type::Callback(_) | Type::List => {
                    u32::from(self.below(32) == 0) * 0x40_0000
                }
                Type::CriticalSection | Type::Lock if self.below(8) != 0 => {
                    let half = u64::from(*kind == Type::Lock) * PIECE / 2;
                    (self.data - PIECE * (1 + self.below(LOCKS)) + half) as u32
                }
                Type::Words { .. } | Type::Struct { .. } => {
                    let at = match self.below(16) {
                        0 => 0,
                        1 => 0xe000_0000,
                        // An argument itself.
                        2 => stack + 4 * self.below(8),
                        _ => self.data + self.below(STARTS),
                    };
                    at as u32 & self.pick(&[!0, !3, !3])
                }
                _ if size != 0 => self
                    .pick(&[1, 2, 3, 5, 0, 9, 129, u32::MAX])
                    .wrapping_mul(size)
                    .wrapping_add(self.below(size.into()) as u32),
                _ => self.word(),
            };
            words.push(word);
            for _ in 1..slots(kind) {
                let word = self.word();
                words.push(word);
            }
        }
        words
    }

    /// Fills the memory of the program with anything, and sizes where a
    /// structure has its own.
    fn prepare(&mut self, signature: &Signature, stack: u64, words: &[u32]) -> [Vec<u8>; 2] {
        let mut memory = self.memory(stack);
        let [data, on_stack] = &mut memory;
        let data = data[(PIECE * LOCKS) as usize..].chunks_mut(4);
        for to in data.chain(on_stack.chunks_mut(4)) {
            to.copy_from_slice(&self.word().to_le_bytes());
        }
        let above = on_stack[STACK as usize..].chunks_mut(4);
        for (to, word) in above.zip([&RETURN].into_iter().chain(words)) {
            to.copy_from_slice(&word.to_le_bytes());
        }
        self.set_memory(stack, &memory);
        let mut at = 0;
        for kind in &signature.parameters {
            if let Type::Struct { id, .. } = *kind
                && let Some(structure) = self.structure(id)
            {
                for ([offset, _], field) in structure.fields.iter().flatten() {
                    let to = u64::from(words[at]) + u64::from(*offset);
                    let inside = (self.data..self.data + STARTS + TAIL - 4).contains(&to);
                    if matches!(field, Field::Size) && inside && self.below(2) == 0 {
                        self.vm.image.put32(to, structure.sizes[0]).unwrap();
                    }
                }
            }
            at += slots(kind);
        }
        self.memory(stack)
    }

    /// Whether something else that comes back lies over the size of a structure.
    /// The bridge looks at the size again then, and the plan does not.
    fn resized(&mut self, signature: &Signature, words: &[u32]) -> bool {
        let first: Vec<_> = (signature.parameters.iter())
            .scan(0, |next, kind| {
                *next += slots(kind);
                Some(*next - slots(kind))
            })
            .collect();
        let value = |k: u8| u64::from(words[first[usize::from(k)]]);
        let mut written: Vec<Range<u64>> = Vec::new();
        for (kind, &at) in signature.parameters.iter().zip(&first) {
            let (count, size, sized) = match *kind {
                Type::Words { writable, count, .. } if writable => (count, 4, false),
                Type::Struct { writable, count, id } if writable => match self.structure(id) {
                    Some(structure) => (count, structure.sizes[0].into(), structure.sized()),
                    None => continue,
                },
                _ => continue,
            };
            let bytes = match count {
                Count::Parameter(k) => value(k) * size,
                Count::Bytes(k) => value(k),
                _ => size,
            };
            let start = u64::from(words[at]);
            let sizes = (start..start + bytes).step_by(size as usize);
            let mut sizes = sizes.take(ELEMENTS as usize);
            if sized && sizes.any(|at| written.iter().any(|w| w.start < at + 4 && at < w.end)) {
                return true;
            }
            written.push(start..start + bytes);
        }
        false
    }

    /// Makes a call both ways. Says whether the plan took it.
    fn compare(&mut self, gate: u32, signature: &Signature, line: &str) -> bool {
        let stack = self.data + 0x4000 - 4 * self.below(16);
        let mut words = self.arguments(signature, stack);
        while self.resized(signature, &words) {
            words = self.arguments(signature, stack);
        }
        let before = self.prepare(signature, stack, &words);
        let what = format!("{line} {words:x?}");
        let gates = Arc::as_ptr(&self.vm.bridge.as_ref().unwrap().gates);
        let mut fast = Context::view(&self.vm.image);
        fast.gates = gates as usize;
        let start = Cpu {
            gpr: std::array::from_fn(|i| match i {
                4 => stack,
                _ => random(&mut self.seed) & 0xffff_ffff,
            }),
            ymm: [[3; 4]; 16],
            remaining: 1,
            fast,
            ..Cpu::default()
        };
        CALL.set((stack, signature.parameters.len() as u64, self.seed));

        *self.vm.cpu = start.clone();
        let (declined, next) = enter(&mut self.vm.cpu, gate.into()).split();
        let registers = self.vm.cpu.gpr;
        assert_eq!(self.vm.cpu.ymm, start.ymm, "{what}");
        let memory = self.memory(stack);
        let top = STACK as usize;
        if declined {
            assert_eq!(next, u64::from(gate), "{what}");
            assert_eq!(registers[..8], start.gpr[..8], "{what}");
            assert!(
                memory[0] == before[0] && memory[1][top..] == before[1][top..],
                "{what}"
            );
            return false;
        }
        assert_eq!(next, u64::from(RETURN), "{what}");
        let found = FOUND.take();

        self.set_memory(stack, &before);
        let vm = &mut self.vm;
        *vm.cpu = start.clone();
        vm.ip = gate.into();
        let bridge = vm.bridge.as_mut().unwrap();
        bridge.threads.entry(vm.image.tid).or_default().narrow = true;
        assert_eq!(vm.cross(), Ok(true), "{what}");
        scribble(&mut vm.cpu);
        vm.cpu.gpr[4] += 8;
        vm.ip = CALL_DONE;
        assert_eq!(vm.cross(), Ok(true), "{what}");
        assert_eq!(vm.ip, u64::from(RETURN), "{what}");
        let bridged = FOUND.take();

        let plan = unsafe { &*gates }.plan(gate.into()).unwrap();
        assert_eq!(found.registers, bridged.registers, "{what}");
        if plan.real {
            let n = plan.count.min(4);
            assert_eq!(found.reals[..n], bridged.reals[..n], "{what}");
        }
        // Without a window nobody looks at the frame.
        assert!(!plan.window || found.frame == bridged.frame, "{what}");
        // The program expects nothing in ECX, and in EDX only half a result.
        let long = plan.result == Return::Long;
        for (register, value) in registers[..8].iter().enumerate() {
            if register != 1 && (register != 2 || long) {
                assert_eq!(*value, self.vm.cpu.gpr[register], "{register} {what}");
            }
        }
        let bridged = self.memory(stack);
        assert!(
            memory[0] == bridged[0] && memory[1][top..] == bridged[1][top..],
            "{what}"
        );
        self.note(signature, &words, long);
        true
    }

    fn count(&mut self, what: &'static str) {
        *self.counts.entry(what).or_default() += 1;
    }

    fn note(&mut self, signature: &Signature, words: &[u32], long: bool) {
        let mut at = 0;
        for (index, kind) in signature.parameters.iter().enumerate() {
            let word = words[at];
            at += slots(kind);
            self.count(match kind {
                Type::Long | Type::Double => "long",
                Type::Float => "float",
                Type::Bytes(9..) => "block",
                Type::Key => "key",
                _ if word == 0 => "zero",
                Type::CriticalSection | Type::Lock => "lock",
                Type::Words { writable: true, .. } => "words out",
                Type::Words { .. } => "words in",
                Type::Struct { writable: true, .. } => "structures out",
                Type::Struct { .. } => "structures in",
                _ if u64::from(word) < GATES => "number",
                _ if index < 4 => "gate in a register",
                _ => "gate on the stack",
            });
        }
        if long {
            self.count("long result");
        }
    }

    /// Offers a function and calls it.
    fn run(&mut self, line: &str, calls: u32) {
        let bridge = self.vm.bridge.as_mut().unwrap();
        let signature = Rc::new(bridge.types.parse(line));
        let target = 1 << 40;
        let Some(plan) = Plan::with_handler(&mut bridge.types, scribble, target, &signature) else {
            return;
        };
        let function = Function {
            signature: Some(signature.clone()),
            planned: Cell::new(true),
            ..Function::default()
        };
        let gate = bridge.method(target, function);
        bridge.gates.set_plan(gate, plan);
        for _ in 0..calls {
            let taken = self.compare(gate, &signature, line);
            self.count(if taken { "taken" } else { "declined" });
        }
    }

    /// A function that nobody has, with types in any order.
    fn invent(&mut self, layouts: &[u32]) -> String {
        const KINDS: [&str; 22] = [
            "R", "R", "S", "S", "S", "Pu", "Pu", "Qv", "Qv", "i", "i", "i", "u", "u", "f", "l",
            "d", "r", "X", "Y", "V3", "V20",
        ];
        let count = 1 + self.below(MOST as u64);
        let kinds: Vec<_> = (0..count).map(|_| self.pick(&KINDS)).collect();
        let numbers: Vec<_> = (0..kinds.len()).filter(|&i| kinds[i] == "i").collect();
        let mut line = String::from(self.pick(&["sv", "ci", "su", "cl", "sr"]));
        for kind in kinds {
            line.extend([" ", kind]);
            if matches!(kind, "R" | "S") {
                line.push_str(&self.pick(layouts).to_string());
            }
            if matches!(kind, "R" | "S" | "Pu" | "Qv") && !numbers.is_empty() {
                let of = self.pick(&numbers);
                line.push_str(&match self.below(3) {
                    0 => String::new(),
                    1 => format!("#{of}"),
                    _ => format!("#b{of}"),
                });
            }
        }
        line
    }
}

#[test]
fn a_plan_makes_the_call_that_the_bridge_makes() {
    let seed = std::env::var("BLACK_WOW_SEED").ok();
    let mut caller = Caller::new(seed.map_or(11, |s| s.parse().unwrap()));
    let mut lines: Vec<_> = include_str!("../../signatures.txt")
        .lines()
        .filter(|l| l.starts_with("F ") || l.starts_with("M "))
        .filter_map(|l| l.splitn(3, ' ').nth(2))
        .collect();
    lines.sort_unstable();
    lines.dedup();
    for line in lines {
        caller.run(line, 2);
    }
    let types = &mut caller.vm.bridge.as_mut().unwrap().types;
    let layouts: Vec<_> = (0..4096)
        .filter(|&id| layout(types, id).is_some())
        .collect();
    for _ in 0..3000 {
        let line = caller.invent(&layouts);
        caller.run(&line, 2);
    }
    for what in [
        "long",
        "float",
        "block",
        "key",
        "lock",
        "words out",
        "words in",
        "structures out",
        "structures in",
        "gate in a register",
        "gate on the stack",
        "long result",
        "declined",
    ] {
        assert!(caller.counts.get(what) > Some(&300), "{what}");
    }
}
