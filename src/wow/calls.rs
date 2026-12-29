//! Calls that never leave translated code. The first call of an import turns
//! its types into a short plan, if a leaf handler exists for it. From then on
//! any thread converts the arguments by that plan and runs the handler as if a
//! 64-bit program had called it, without the lock of the dispatcher. Whatever
//! a plan does not cover is declined with nothing changed, and `bridge` makes
//! the call.
use super::GATES;
use super::gates::Gates;
use super::objects::{BACK, TWINS};
use super::types::{Convention, Count, Element, Field, Signature, Type, Types};
use crate::native::Cpu;
use crate::vm::fast::jit::Landing;
use crate::vm::fast::{self, Handler};

/// Space below the stack pointer for the 64-bit frame and copies.
const WINDOW: u64 = 2048;
/// Elements of an array that a plan converts.
const ELEMENTS: u32 = 128;
/// Arguments of a function that has a plan.
const MOST: usize = 16;
/// Where the first four arguments of a 64-bit call are.
const REGISTERS: [usize; 4] = [1, 2, 8, 9];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Source {
    /// A pointer or a handle.
    Word,
    Int,
    Key,
    Long,
    /// A structure by value that passes by reference.
    Address,
    /// Only calls without it are simple.
    Null,
    Lock,
    Words {
        count: Length,
        writable: bool,
    },
    Struct {
        /// Index of the layout.
        layout: u8,
        count: Length,
        writable: bool,
    },
}

/// How many elements an array has, by the offset of a parameter.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Length {
    One,
    Parameter(u16),
    Bytes(u16),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Argument {
    /// From the stack pointer, which is at the return address.
    at: u16,
    index: u8,
    source: Source,
}

/// An argument that is just the word in its place of the stack: all the bits
/// to take, or none if it is something else.
#[derive(Clone, Copy, Default)]
struct Direct {
    bits: u32,
    /// The same, if it is a pointer or a handle, which can name a gate.
    named: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Bytes(u16),
    Word,
    Size,
}

#[derive(Debug, PartialEq)]
struct Layout {
    sizes: [u32; 2],
    parts: Box<[([u16; 2], Part)]>,
    /// Whether the 64-bit one can have bytes that are in no part.
    gaps: bool,
    /// Whether it starts with its size.
    sized: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Return {
    Word,
    Int,
    Long,
}

/// Calls so short that optimized code has them in assembly, see
/// `jit2::flow::narrow`. Only the libraries of Windows have them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Leaf {
    Enter,
    Leave,
    Tls,
    Fls,
    Error,
    SetError,
    Thread,
}

fn leaf(library: &str, symbol: &str) -> Option<Leaf> {
    if !matches!(
        crate::win::api_set_host(library),
        "kernel32.dll" | "kernelbase.dll"
    ) {
        return None;
    }
    Some(match symbol {
        "EnterCriticalSection" => Leaf::Enter,
        "LeaveCriticalSection" => Leaf::Leave,
        "TlsGetValue" => Leaf::Tls,
        "FlsGetValue" => Leaf::Fls,
        "GetLastError" => Leaf::Error,
        "SetLastError" => Leaf::SetError,
        "GetCurrentThreadId" => Leaf::Thread,
        _ => return None,
    })
}

/// The assembly for a gate, if this flight can use it.
pub(crate) fn assembly(cpu: &Cpu, gate: u64) -> Option<Leaf> {
    if cpu.fast.leaves.tid == 0 {
        return None;
    }
    let gates = unsafe { (cpu.fast.gates as *const Gates).as_ref()? };
    gates.plan(gate)?.leaf
}

pub(super) struct Plan {
    handler: Handler,
    /// The 64-bit address of the import.
    target: u64,
    /// What most arguments are, for all of them.
    words: [Direct; MOST],
    /// How many arguments there are.
    count: usize,
    /// The arguments that take more than their word.
    others: Box<[Argument]>,
    layouts: Box<[Layout]>,
    result: Return,
    /// Bytes of the return address and the arguments. It has at least four
    /// words of them, which are read whether they are arguments or not.
    size: u16,
    /// Bytes that the call takes off the stack besides the return address.
    clear: u16,
    /// Whether it uses memory below the stack pointer.
    window: bool,
    /// Whether an argument is also in a vector register.
    real: bool,
    /// The answer, if it is always the same.
    answer: Option<u64>,
    leaf: Option<Leaf>,
}

/// Handlers that look at the stack of their caller, or whose result is not
/// what the types say.
fn odd(symbol: &str) -> bool {
    matches!(
        symbol,
        "NtCurrentTeb" | "RtlCaptureStackBackTrace" | "CaptureStackBackTrace"
    ) || symbol.starts_with("GetQueuedCompletionStatus")
}

/// Runtime libraries are 32-bit code here.
fn runtime(library: &str) -> bool {
    library.starts_with("api-ms-win-crt-")
        || library.starts_with("msvc")
        || library.starts_with("vcruntime")
        || library.starts_with("ucrtbase")
}

/// The workers of a program can spend a good part of a frame here.
pub(crate) extern "C" fn switch(cpu: &mut Cpu) -> u32 {
    if cpu.concurrent == 0 || cpu.fast.nested || interrupted(cpu) {
        return 1;
    }
    // It may wait for a thread that it has just signalled.
    fast::help(cpu);
    unsafe { libc::sched_yield() };
    // Nobody says whether another thread ran. The dispatcher answers the same
    // to a program whose threads run at once, and it may count these answers
    // to decide when to sleep.
    cpu.gpr[0] = 0;
    0
}

fn interrupted(cpu: &Cpu) -> bool {
    cpu.interrupt.load(std::sync::atomic::Ordering::Relaxed) != 0
}

fn handler(library: &str, symbol: &str, name: &str) -> Option<Handler> {
    if runtime(library) || odd(symbol) {
        return None;
    }
    if symbol == "SwitchToThread"
        && matches!(
            crate::win::api_set_host(library),
            "kernel32.dll" | "kernelbase.dll"
        )
    {
        return Some(switch);
    }
    fast::resolve(name)
}

impl Plan {
    /// Whether it can be called without leaving optimized code at all.
    pub(super) fn short(&self) -> bool {
        self.leaf.is_some()
    }

    /// `name` is the one of the import, with its library.
    pub(super) fn new(
        types: &mut Types,
        name: &str,
        target: u64,
        signature: &Signature,
    ) -> Option<Self> {
        let (library, symbol) = name.rsplit_once('!')?;
        let handler = handler(library, symbol, name)?;
        let mut plan = Self::with_handler(types, handler, target, signature)?;
        plan.leaf = leaf(library, symbol);
        Some(plan)
    }

    fn with_handler(
        types: &mut Types,
        handler: Handler,
        target: u64,
        signature: &Signature,
    ) -> Option<Self> {
        if signature.variadic
            || !matches!(signature.convention, Convention::Standard | Convention::C)
        {
            return None;
        }
        let result = match signature.result {
            Type::Word | Type::Key => Return::Word,
            Type::Int | Type::Void => Return::Int,
            Type::Long => Return::Long,
            _ => return None,
        };
        let mut offsets = Vec::new();
        let mut end = 4u16;
        for kind in &signature.parameters {
            offsets.push(end);
            end = end.checked_add(match kind {
                Type::Long | Type::Double => 8,
                Type::Bytes(n) => u16::try_from(*n).ok()?.checked_next_multiple_of(4)?,
                _ => 4,
            })?;
        }
        let length = |count: Count| {
            Some(match count {
                Count::One => Length::One,
                Count::Parameter(k) => Length::Parameter(*offsets.get(usize::from(k))?),
                Count::Bytes(k) => Length::Bytes(*offsets.get(usize::from(k))?),
                Count::Indirect(_) | Count::Texture(_) => return None,
            })
        };
        let mut layouts = Vec::new();
        let mut words = [Direct::default(); MOST];
        let mut others = Vec::new();
        for (index, (kind, &at)) in signature.parameters.iter().zip(&offsets).enumerate() {
            let source = match kind {
                Type::Word | Type::Guid | Type::Object(_) => Source::Word,
                Type::Int | Type::Float | Type::Bytes(1..=4) => Source::Int,
                Type::Key => Source::Key,
                Type::Long | Type::Double | Type::Bytes(5..=8) => Source::Long,
                Type::Bytes(9..) => Source::Address,
                Type::Overlapped | Type::Callback(_) | Type::List => Source::Null,
                Type::CriticalSection | Type::Lock => Source::Lock,
                Type::Words {
                    kind,
                    writable,
                    count,
                } => {
                    if *writable && *kind != Element::Word {
                        return None;
                    }
                    Source::Words {
                        count: length(*count)?,
                        writable: *writable,
                    }
                }
                Type::Struct {
                    id,
                    writable,
                    count,
                } => match (layout(types, *id), length(*count)) {
                    (Some(layout), Some(count)) => {
                        layouts.push(layout);
                        Source::Struct {
                            layout: u8::try_from(layouts.len() - 1).ok()?,
                            count,
                            writable: *writable,
                        }
                    }
                    _ => Source::Null,
                },
                _ => return None,
            };
            let direct = words.get_mut(index)?;
            if usize::from(at) == 4 + 4 * index && matches!(source, Source::Word | Source::Int) {
                direct.bits = u32::MAX;
                if source == Source::Word {
                    direct.named = u32::MAX;
                }
            } else {
                let index = index as u8;
                others.push(Argument { at, index, source });
            }
        }
        // The slow path clears them the same way.
        let clear = match signature.convention {
            Convention::C => 0,
            _ => end - 4,
        };
        Some(Self {
            handler,
            target,
            window: offsets.len() > 4
                || others
                    .iter()
                    .any(|a| matches!(a.source, Source::Words { .. } | Source::Struct { .. })),
            real: signature
                .parameters
                .iter()
                .take(4)
                .any(|k| matches!(k, Type::Float | Type::Double)),
            words,
            count: offsets.len(),
            others: others.into(),
            layouts: layouts.into(),
            result,
            size: end.max(4 + 16),
            clear,
            answer: None,
            leaf: None,
        })
    }

    /// For an import that takes nothing and always gives the same word.
    pub(super) fn answer(target: u64, value: u64) -> Self {
        extern "C" fn nothing(_: &mut Cpu) -> u32 {
            0
        }
        Self {
            handler: nothing,
            target,
            words: Default::default(),
            count: 0,
            others: Box::default(),
            layouts: Box::default(),
            result: Return::Word,
            size: 4 + 16,
            clear: 0,
            window: false,
            real: false,
            answer: Some(value),
            leaf: None,
        }
    }
}

fn layout(types: &mut Types, id: u32) -> Option<Layout> {
    let structure = types.structure(id)?;
    let small = |n: u32| u16::try_from(n).ok();
    let parts = structure
        .fields
        .as_ref()?
        .iter()
        .map(|(at, field)| {
            let part = match field {
                Field::Bytes(n) => Part::Bytes(small(*n)?),
                Field::Word => Part::Word,
                Field::Size => Part::Size,
                Field::Callback(_) | Field::Array(..) | Field::Value => return None,
            };
            Some(([small(at[0])?, small(at[1])?], part))
        })
        .collect::<Option<Box<[_]>>>()?;
    // Parts that overlap or are out of order count as a gap too.
    let mut end = 0;
    let mut gaps = false;
    for &([_, at], part) in &parts {
        gaps |= u32::from(at) != end;
        end = u32::from(at)
            + match part {
                Part::Bytes(n) => n.into(),
                Part::Word => 8,
                Part::Size => 4,
            };
    }
    Some(Layout {
        sizes: structure.sizes,
        gaps: gaps || end != structure.sizes[1],
        sized: structure.sized(),
        parts,
    })
}

/// Memory of the call below the stack pointer. Checked as a whole.
struct Window {
    /// The host address of guest address zero, as far as the window goes.
    base: *mut u8,
    top: u64,
    end: u64,
}

impl Window {
    #[inline]
    fn take(&mut self, size: u64) -> Option<u64> {
        let at = self.top.checked_sub(size)? & !15;
        if at < self.end {
            return None;
        }
        self.top = at;
        Some(at)
    }

    #[inline]
    fn host(&self, at: u64) -> *mut u8 {
        self.base.wrapping_add(at as usize)
    }
}

/// What to convert back after the call. Every address was checked before.
#[derive(Clone, Copy)]
enum Output<'a> {
    Words(*const u64, *mut u32, u32),
    Struct(&'a Layout, *const u8, *mut u8, u32),
}

#[inline]
unsafe fn load<T: Copy>(at: *const u8, offset: u16) -> T {
    unsafe { at.add(offset.into()).cast::<T>().read_unaligned() }
}

#[inline]
unsafe fn save<T>(at: *mut u8, offset: u16, value: T) {
    unsafe { at.add(offset.into()).cast::<T>().write_unaligned(value) }
}

/// Part of a structure, which is mostly a field or two.
#[inline]
unsafe fn copy(from: *const u8, to: *mut u8, n: u16) {
    unsafe {
        match n {
            4 => save::<u32>(to, 0, load(from, 0)),
            8 => save::<u64>(to, 0, load(from, 0)),
            _ => from.copy_to(to, n.into()),
        }
    }
}

impl Layout {
    /// Whether the program has an older version, which is shorter.
    #[inline]
    unsafe fn older(&self, narrow: *const u8) -> bool {
        self.sized && (1..self.sizes[0]).contains(&unsafe { load(narrow, 0) })
    }

    unsafe fn grow(&self, gates: &Gates, narrow: *const u8, wide: *mut u8) {
        if self.gaps {
            unsafe { wide.write_bytes(0, self.sizes[1] as usize) };
        }
        for &([from, to], part) in &self.parts {
            unsafe {
                match part {
                    Part::Bytes(n) => copy(narrow.add(from.into()), wide.add(to.into()), n),
                    Part::Word => save(wide, to, gates.wide(load(narrow, from))),
                    Part::Size => {
                        let value: u32 = load(narrow, from);
                        let [small, large] = self.sizes;
                        save(wide, to, if value == small { large } else { value });
                    }
                }
            }
        }
    }

    unsafe fn copy_back(&self, gates: &Gates, wide: *const u8, narrow: *mut u8) {
        for &([to, from], part) in &self.parts {
            unsafe {
                match part {
                    Part::Bytes(n) => copy(wide.add(from.into()), narrow.add(to.into()), n),
                    Part::Word => save(narrow, to, gates.narrow(load(wide, from))),
                    Part::Size => {
                        let value: u32 = load(wide, from);
                        let [small, large] = self.sizes;
                        save(narrow, to, if value == large { small } else { value });
                    }
                }
            }
        }
    }
}

/// The 64-bit copy behind a lock of the program, if it is in order. The lock
/// names its copy, and the copy names the lock.
#[inline]
fn twin(cpu: &Cpu, gates: &Gates, narrow: u32) -> Option<u64> {
    let word = cpu.fast.read(narrow.into(), 4)?.cast::<u32>();
    let wide = u64::from(unsafe { word.read_unaligned() });
    let base = gates.twins();
    if base == 0 || wide.wrapping_sub(base) & !TWINS != 0 {
        return None;
    }
    let back = cpu.fast.read(wide + BACK, 8)?.cast::<u64>();
    (unsafe { back.read_unaligned() } == u64::from(narrow)).then_some(wide)
}

/// An array of the program. An empty one has to be somewhere too: the bridge
/// passes any other pointer on as it is.
#[inline]
fn array(cpu: &Cpu, narrow: u32, bytes: usize) -> Option<*const u8> {
    cpu.fast.read(narrow.into(), bytes.max(1))
}

impl Plan {
    /// The first arguments that name a gate, which few do.
    #[cold]
    fn name(&self, cpu: &mut Cpu, gates: &Gates, first: [u32; 4]) {
        for ((word, direct), register) in first.into_iter().zip(self.words).zip(REGISTERS) {
            if direct.named != 0 {
                cpu.gpr[register] = gates.wide(word);
            }
        }
    }

    /// Returns None with the registers changed but no other effect.
    #[inline]
    fn call(&self, cpu: &mut Cpu, gates: &Gates) -> Option<u32> {
        let stack = cpu.gpr[4];
        let narrow = cpu.fast.read(stack, self.size.into())?;
        let ret = unsafe { load(narrow, 0) };
        // A frame makes a thousand calls, each of another function than the
        // one before. So the work common to all has no branches for the
        // processor to guess wrong, and leaves the values where they go.
        let first: [u32; 4] = unsafe {
            [
                load(narrow, 4),
                load(narrow, 8),
                load(narrow, 12),
                load(narrow, 16),
            ]
        };
        let [a, b, c, d] = self.words.first_chunk().unwrap();
        cpu.gpr[1] = (first[0] & a.bits).into();
        cpu.gpr[2] = (first[1] & b.bits).into();
        cpu.gpr[8] = (first[2] & c.bits).into();
        cpu.gpr[9] = (first[3] & d.bits).into();
        let highest = (first[0] & a.named)
            .max(first[1] & b.named)
            .max(first[2] & c.named)
            .max(first[3] & d.named);
        if u64::from(highest) >= GATES {
            self.name(cpu, gates, first);
        }
        let mut window = Window {
            base: std::ptr::null_mut(),
            top: 0,
            end: 0,
        };
        if self.window {
            let start = stack.checked_sub(WINDOW)?;
            window = Window {
                base: cpu
                    .fast
                    .write(start, WINDOW as usize)?
                    .wrapping_sub(start as usize),
                top: stack,
                // Room for a return address below the last piece.
                end: start + 8,
            };
        }
        let mut outputs = [None; 4];
        let mut pending = 0;
        let mut values = [0u64; MOST];
        let length = |count: Length, size: u32| {
            let n = match count {
                Length::One => 1,
                Length::Parameter(at) => unsafe { load::<u32>(narrow, at) },
                Length::Bytes(at) => unsafe { load::<u32>(narrow, at) / size.max(1) },
            };
            (n <= ELEMENTS).then_some(n)
        };
        for argument in &self.others {
            let word: u32 = unsafe { load(narrow, argument.at) };
            let value = match argument.source {
                Source::Int => word.into(),
                Source::Word => gates.wide(word),
                Source::Key if word >> 28 == 8 => word as i32 as i64 as u64,
                Source::Key => gates.wide(word),
                Source::Long => unsafe { load(narrow, argument.at) },
                Source::Address => stack + u64::from(argument.at),
                _ if word == 0 => 0,
                Source::Null => return None,
                Source::Lock => twin(cpu, gates, word)?,
                Source::Words { count, writable } => {
                    let n = length(count, 4)?;
                    let bytes = 4 * n as usize;
                    let from = array(cpu, word, bytes)?.cast::<u32>();
                    let wide = window.take(8 * u64::from(n.max(1)))?;
                    if n != 0 {
                        let to = window.host(wide).cast::<u64>();
                        for i in 0..n as usize {
                            unsafe { to.add(i).write(gates.wide(from.add(i).read_unaligned())) };
                        }
                        if writable {
                            let back = cpu.fast.write(word.into(), bytes)?.cast();
                            *outputs.get_mut(pending)? = Some(Output::Words(to, back, n));
                            pending += 1;
                        }
                    }
                    wide
                }
                Source::Struct {
                    layout,
                    count,
                    writable,
                } => {
                    let layout = &self.layouts[usize::from(layout)];
                    let [small, large] = layout.sizes.map(|n| n as usize);
                    let n = length(count, small as u32)?;
                    let bytes = small * n as usize;
                    let from = array(cpu, word, bytes)?;
                    let wide = window.take(large as u64 * u64::from(n.max(1)))?;
                    if n != 0 {
                        let to = window.host(wide);
                        for i in 0..n as usize {
                            let from = from.wrapping_add(i * small);
                            if unsafe { layout.older(from) } {
                                return None;
                            }
                            unsafe { layout.grow(gates, from, to.add(i * large)) };
                        }
                        if writable {
                            let back = cpu.fast.write(word.into(), bytes)?;
                            *outputs.get_mut(pending)? = Some(Output::Struct(layout, to, back, n));
                            pending += 1;
                        }
                    }
                    wide
                }
            };
            match REGISTERS.get(usize::from(argument.index)) {
                Some(&register) => cpu.gpr[register] = value,
                None => values[usize::from(argument.index)] = value,
            }
        }
        // An interrupted wait only goes on in the dispatcher if every register
        // and the frame are the ones that `enter_call` makes.
        if self.real {
            for (index, register) in REGISTERS.into_iter().enumerate() {
                cpu.ymm[index][0] = cpu.gpr[register];
            }
        }
        if !self.window {
            cpu.gpr[4] = (stack.checked_sub(48)? & !15) + 8;
        } else {
            let base = window.take(8 * self.count.max(4) as u64)? - 8;
            let frame = window.host(base).cast::<u64>();
            unsafe { frame.write(super::bridge::CALL_DONE) };
            let mut index = 4;
            while index < self.count {
                let direct = self.words[index];
                let word: u32 = unsafe { load(narrow, 4 + 4 * index as u16) };
                let value = if u64::from(word & direct.named) >= GATES {
                    gates.wide(word)
                } else {
                    u64::from(word & direct.bits) | values[index]
                };
                unsafe { frame.add(1 + index).write(value) };
                index += 1;
            }
            cpu.gpr[4] = base;
        }
        if let Some(value) = self.answer {
            cpu.gpr[0] = value;
        }
        if !fast::invoke(cpu, self.target, self.handler) {
            return None;
        }
        for output in outputs[..pending].iter().flatten() {
            match *output {
                Output::Words(wide, narrow, count) => {
                    for i in 0..count as usize {
                        unsafe {
                            let value = gates.narrow(wide.add(i).read());
                            narrow.add(i).write_unaligned(value);
                        }
                    }
                }
                Output::Struct(layout, wide, narrow, count) => {
                    let [small, large] = layout.sizes.map(|n| n as usize);
                    for i in 0..count as usize {
                        unsafe {
                            layout.copy_back(gates, wide.add(i * large), narrow.add(i * small));
                        }
                    }
                }
            }
        }
        Some(ret)
    }
}

/// Call what is behind a gate, for translated code. All state of the program
/// is in `cpu` and the return address on its stack. Declining has no effects.
pub(crate) extern "C" fn enter(cpu: &mut Cpu, gate: u64) -> Landing {
    let gates = cpu.fast.gates as *const Gates;
    // Attached by `Vm::attach_gates` until the flight ends.
    if let Some(gates) = unsafe { gates.as_ref() }
        && let Some(plan) = gates.plan(gate)
        && cpu.remaining != 0
    {
        let registers = *cpu.gpr.first_chunk::<8>().unwrap();
        let mut reals = [0; 4];
        if plan.real {
            let [a, b, c, d, ..] = &cpu.ymm;
            reals = [a[0], b[0], c[0], d[0]];
        }
        let ret = plan.call(cpu, gates);
        let value = cpu.gpr[0];
        *cpu.gpr.first_chunk_mut::<8>().unwrap() = registers;
        if plan.real {
            let [a, b, c, d, ..] = &mut cpu.ymm;
            [a[0], b[0], c[0], d[0]] = reals;
        }
        if let Some(ret) = ret {
            match plan.result {
                Return::Int => cpu.gpr[0] = value as u32 as u64,
                Return::Word => cpu.gpr[0] = gates.narrow(value).into(),
                Return::Long => {
                    cpu.gpr[0] = value as u32 as u64;
                    cpu.gpr[2] = value >> 32;
                }
            }
            cpu.gpr[4] = registers[4] + 4 + u64::from(plan.clear);
            cpu.jit.calls += 1;
            cpu.remaining -= 1;
            return Landing::new(cpu.dirty != 0, ret.into());
        }
    }
    Landing::new(true, gate)
}

#[cfg(test)]
mod tests {
    use super::*;

    mod bridge;

    const GATE: u64 = GATES + 32;

    struct Program {
        memory: Vec<u32>,
        cpu: Box<Cpu>,
        gates: Box<Gates>,
        types: Types,
    }

    impl Program {
        fn new() -> Self {
            let mut memory = vec![0u32; 2048];
            let gates = Box::new(Gates::default());
            let mut cpu = Box::<Cpu>::default();
            cpu.fast.mem = memory.as_mut_ptr() as usize;
            cpu.fast.len = 4 * memory.len();
            cpu.fast.gates = &raw const *gates as usize;
            cpu.remaining = 100;
            let types = Types::new();
            Self {
                memory,
                cpu,
                gates,
                types,
            }
        }

        fn plan(&mut self, line: &str, handler: Handler) -> bool {
            self.plan_gate(GATE, line, handler)
        }

        fn plan_gate(&mut self, gate: u64, line: &str, handler: Handler) -> bool {
            let signature = self.types.parse(line);
            let plan = Plan::with_handler(&mut self.types, handler, 1 << 48, &signature);
            let some = plan.is_some();
            if let Some(plan) = plan {
                self.gates.set_plan(gate as u32, plan);
            }
            some
        }

        fn call(&mut self, words: &[u32]) -> (bool, u64) {
            self.call_gate(GATE, words)
        }

        /// Call with a stack pointer that is not a multiple of eight.
        fn call_gate(&mut self, gate: u64, words: &[u32]) -> (bool, u64) {
            let at = 1801;
            self.memory[at] = 0x40_1234;
            self.memory[at + 1..][..words.len()].copy_from_slice(words);
            self.cpu.gpr = [7; 16];
            self.cpu.gpr[4] = 4 * at as u64;
            enter(&mut self.cpu, gate).split()
        }
    }

    fn random(seed: &mut u64) -> u64 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        *seed
    }

    fn at(cpu: &Cpu, address: u64) -> u64 {
        unsafe {
            cpu.fast
                .read(address, 8)
                .unwrap()
                .cast::<u64>()
                .read_unaligned()
        }
    }

    #[test]
    fn a_mapped_subresource_and_the_fifth_argument_cross_the_stack() {
        extern "C" fn map(cpu: &mut Cpu) -> u32 {
            let frame = cpu.gpr[4];
            assert_eq!(frame & 15, 8);
            assert_eq!([1, 2, 8, 9].map(|r| cpu.gpr[r]), [0x100, 1 << 40, 3, 4]);
            assert_eq!(at(cpu, frame + 40), 5);
            let out = at(cpu, frame + 48);
            let p = cpu.fast.write(out, 16).unwrap().cast::<[u64; 2]>();
            unsafe { p.write_unaligned([0x1234, 0x20_0000_0010]) };
            cpu.gpr[0] = 0xffff_ffff_8000_0001;
            0
        }
        let mut p = Program::new();
        let id = p.types.structure_named("D3D11_MAPPED_SUBRESOURCE").unwrap();
        assert!(p.types.structure(id).is_some());
        assert!(p.plan(&format!("si u u i i i S{id}"), map));
        let texture = p.gates.narrow(1 << 40);
        assert_eq!(p.call(&[0x100, texture, 3, 4, 5, 64]), (false, 0x40_1234));
        assert_eq!(p.memory[16..19], [0x1234, 0x10, 0x20]);
        assert_eq!(p.cpu.gpr[0], 0x8000_0001);
        assert_eq!(p.cpu.gpr[4], 4 * 1801 + 4 + 24);
        // The other registers are the program's.
        assert_eq!([1, 2, 3, 5, 6, 7].map(|r| p.cpu.gpr[r]), [7; 6]);
        assert_eq!((p.cpu.remaining, p.cpu.jit.calls), (99, 1));
    }

    #[test]
    fn every_word_ends_where_a_64_bit_call_has_its_argument() {
        thread_local! {
            static SEEN: std::cell::Cell<([u64; MOST], [u64; 4])> = Default::default();
        }
        extern "C" fn look(cpu: &mut Cpu) -> u32 {
            let frame = cpu.gpr[4];
            assert_eq!(frame & 15, 8);
            let slot = |i: usize| at(cpu, frame + 8 + 8 * i as u64);
            let seen = std::array::from_fn(|i| match REGISTERS.get(i) {
                Some(&register) => cpu.gpr[register],
                // The stack of the program is above the frame.
                None if frame + 16 + 8 * i as u64 > 4 * 1801 => 0,
                None => slot(i),
            });
            SEEN.set((seen, [0, 1, 2, 3].map(|i| cpu.ymm[i][0])));
            cpu.gpr[0] = 5;
            cpu.gpr[1] = 6;
            0
        }
        let mut p = Program::new();
        let gates = [1 << 40, 1 << 41].map(|value| p.gates.narrow(value));
        let mut seed = 7;
        for round in 0..4000 {
            // Every function of up to four arguments, and some longer ones.
            let (count, mut kinds) = match round {
                0..341 => {
                    let count = [0, 1, 5, 21, 85].iter().rposition(|&n| n <= round).unwrap();
                    (count, round as u64 - [0, 1, 5, 21, 85][count])
                }
                _ => (
                    5 + random(&mut seed) as usize % (MOST - 4),
                    random(&mut seed) >> 8,
                ),
            };
            let (mut line, mut words, mut expected) = (String::from("sv"), Vec::new(), Vec::new());
            for _ in 0..count {
                let word = |seed: &mut u64| match random(seed) % 8 {
                    0 => 0,
                    1 => gates[0],
                    2 => gates[1],
                    3 => u32::MAX,
                    _ => (random(seed) >> 16) as u32,
                };
                let low = word(&mut seed);
                words.push(low);
                let kind = ["u", "i", "f", "l"][kinds as usize % 4];
                kinds /= 4;
                line.extend([" ", kind]);
                expected.push(match kind {
                    "u" => p.gates.wide(low),
                    "l" => {
                        let high = word(&mut seed);
                        words.push(high);
                        u64::from(high) << 32 | u64::from(low)
                    }
                    _ => low.into(),
                });
            }
            p.cpu.remaining = 100;
            p.cpu.ymm = [[3; 4]; 16];
            // What is above the arguments is not one of them.
            p.memory[1802..1840].fill(0xffff_ffff);
            assert!(p.plan(&line, look), "{line}");
            assert_eq!(p.call(&words), (false, 0x40_1234), "{line}");
            let (seen, reals) = SEEN.get();
            assert_eq!(seen[..count], expected, "{line} {words:x?}");
            expected.resize(4.max(count), 0);
            assert_eq!(seen[..4], expected[..4], "{line}");
            if line[2..].split(' ').skip(1).take(4).any(|kind| kind == "f") {
                assert_eq!(reals, expected[..4], "{line}");
            }
            let mut after = [7; 8];
            after[0] = 5;
            after[4] = 4 * (1802 + words.len() as u64);
            assert_eq!(p.cpu.gpr[..8], after, "{line}");
            assert_eq!(p.cpu.ymm, [[3; 4]; 16], "{line}");
        }
    }

    #[test]
    fn a_copy_of_a_structure_has_nothing_of_what_was_there() {
        let (mut types, gates) = (Types::new(), Gates::default());
        let (mut seed, mut seen) = (9, 0);
        for layout in (0..4096).filter_map(|id| layout(&mut types, id)) {
            let [small, large] = layout.sizes.map(|n| n as usize);
            let narrow: Vec<u8> = (0..small).map(|_| random(&mut seed) as u8).collect();
            let [a, b] = [0x00, 0xff].map(|before| {
                let mut wide = vec![before; large];
                unsafe { layout.grow(&gates, narrow.as_ptr(), wide.as_mut_ptr()) };
                wide
            });
            assert_eq!(a, b, "{layout:?}");
            let mut back = narrow.clone();
            unsafe { layout.copy_back(&gates, a.as_ptr(), back.as_mut_ptr()) };
            assert_eq!(back, narrow, "{layout:?}");
            seen += 1;
        }
        assert!(seen > 500);
    }

    #[test]
    fn arrays_are_as_long_as_another_parameter_says() {
        extern "C" fn sum(cpu: &mut Cpu) -> u32 {
            let n = cpu.gpr[1];
            let first = cpu.gpr[2];
            cpu.gpr[0] = (0..n)
                .map(|i| at(cpu, first + 8 * i))
                .fold(cpu.gpr[8], u64::wrapping_add);
            0
        }
        let mut p = Program::new();
        assert!(p.plan("cl i Qv#0 l", sum));
        p.memory[10..13].copy_from_slice(&[5, 6, u32::MAX]);
        assert_eq!(p.call(&[2, 40, 1, 2]), (false, 0x40_1234));
        // A result of 64 bits is in EDX:EAX, and the caller clears the stack.
        assert_eq!((p.cpu.gpr[0], p.cpu.gpr[2]), (12, 2));
        assert_eq!(p.cpu.gpr[4], 4 * 1801 + 4);
        assert_eq!(p.call(&[3, 40, 1, 2]), (false, 0x40_1234));
        assert_eq!((p.cpu.gpr[0], p.cpu.gpr[2]), (11, 2));
        assert!(!p.call(&[0, 40, 1, 0]).0);
        // Too long, or outside the memory of the program.
        for words in [[129, 40, 1, 0], [2, 0xe000_0000, 1, 0]] {
            assert_eq!(p.call(&words), (true, GATE));
            assert_eq!(p.cpu.gpr[..4], [7; 4]);
            assert_eq!(p.cpu.gpr[4], 4 * 1801);
        }
    }

    #[test]
    fn what_a_handler_declines_leaves_no_trace() {
        extern "C" fn never(_: &mut Cpu) -> u32 {
            1
        }
        let mut p = Program::new();
        assert!(p.plan("sv f K0 O", never));
        p.cpu.ymm[0] = [1, 2, 3, 4];
        let before = p.cpu.clone();
        assert_eq!(p.call(&[1, 0, 0]), (true, GATE));
        assert_eq!(p.cpu.ymm, before.ymm);
        assert_eq!(p.cpu.jit, before.jit);
        assert_eq!(p.cpu.gpr[..4], [7; 4]);
        // Callbacks and I/O in the background belong to the dispatcher, and so
        // does everything once the plan is gone.
        extern "C" fn always(_: &mut Cpu) -> u32 {
            0
        }
        assert!(p.plan("sv f K0 O", always));
        assert!(!p.call(&[1, 0, 0]).0);
        assert!(p.call(&[1, 0x40_0000, 0]).0);
        assert!(p.call(&[1, 0, 64]).0);
        p.gates.revoke(GATE);
        assert!(p.call(&[1, 0, 0]).0);
        assert!(!p.gates.stale());
        for line in ["cu u .", "sf u", "xv u", "su Pv"] {
            assert!(!p.plan(line, always), "{line}");
        }
    }

    #[test]
    #[ignore = "ARM64 microbenchmark, pass --ignored --nocapture"]
    fn conversion_cost() {
        extern "C" fn nothing(cpu: &mut Cpu) -> u32 {
            cpu.gpr[0] = 0;
            0
        }
        const ROUNDS: usize = 1 << 16;
        let mut p = Program::new();
        let mapped = p.types.structure_named("D3D11_MAPPED_SUBRESOURCE").unwrap();
        let mapped = format!("si u u i i i S{mapped}");
        let cases: [(&str, &str, &[u32]); 7] = [
            ("one word", "sv u", &[1]),
            ("draw", "sv u i i i", &[1, 6, 0, 0]),
            ("update", "sv u u i u u i i", &[1, 64, 0, 80, 96, 0, 0]),
            ("map", &mapped, &[1, 64, 0, 4, 0, 400]),
            ("one element", "sv u i i Qv#2", &[1, 0, 1, 400]),
            ("four elements", "sv u i i Qv#2", &[1, 0, 4, 400]),
            ("streams", "sv u i i Qv#2 u u", &[1, 0, 1, 400, 440, 480]),
        ];
        let time = |p: &mut Program, order: &[u8]| {
            let best = (0..200)
                .map(|_| {
                    let start = std::time::Instant::now();
                    for &case in order.iter().cycle().take(ROUNDS) {
                        p.cpu.remaining = 100;
                        let case = usize::from(case);
                        assert!(!p.call_gate(GATE + 16 * case as u64, cases[case].2).0);
                    }
                    start.elapsed()
                })
                .min();
            best.unwrap().as_secs_f64() * 1e9 / ROUNDS as f64
        };
        for (case, (name, line, _)) in cases.iter().enumerate() {
            assert!(p.plan_gate(GATE + 16 * case as u64, line, nothing));
            eprintln!("{name:14} {:6.1} ns", time(&mut p, &[case as u8]));
        }
        // An order that the processor cannot learn.
        let mut seed = 1u64;
        let order: Vec<u8> = (0..ROUNDS)
            .map(|_| (random(&mut seed) % cases.len() as u64) as u8)
            .collect();
        eprintln!("{:14} {:6.1} ns", "any order", time(&mut p, &order));
    }

    #[test]
    fn switching_does_not_claim_that_another_thread_ran() {
        let mut p = Program::new();
        assert!(p.plan("si", switch));
        // Only the dispatcher can switch when one thread runs at a time.
        assert!(p.call(&[]).0);
        p.cpu.concurrent = 1;
        assert!(!p.call(&[]).0);
        assert_eq!(p.cpu.gpr[0], 0);
    }

    #[test]
    fn a_lock_and_its_copy_name_each_other() {
        extern "C" fn first(cpu: &mut Cpu) -> u32 {
            cpu.gpr[0] = cpu.gpr[1];
            0
        }
        let mut p = Program::new();
        assert!(p.plan("su X", first));
        assert!(p.call(&[64]).0);
        // The third copy of those that start here.
        p.gates.set_twins(4096);
        let copy = 4096 + 2 * 64;
        p.memory[16] = copy;
        assert!(p.call(&[64]).0);
        p.memory[copy as usize / 4 + BACK as usize / 4] = 64;
        assert!(!p.call(&[64]).0);
        assert_eq!(p.cpu.gpr[0], copy.into());
        // A lock that was copied elsewhere is another lock.
        p.memory[20] = copy;
        assert!(p.call(&[80]).0);
        p.memory[16] = copy + 8;
        assert!(p.call(&[64]).0);
        assert!(!p.call(&[0]).0);
    }
}
