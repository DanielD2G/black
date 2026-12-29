//! Calls between the program and Windows. Both sides use the stack of the
//! guest thread: a call builds a 64-bit frame below the 32-bit one, and the
//! import behind it runs as if a 64-bit program had made it. A callback does
//! the opposite. No side waits inside the other on the host stack, so an
//! import can block, or switch to another thread, as always.
use super::calls::Plan;
use super::enabled;
use super::gates::{Gate, Gates, NUMBERED, STEP, TOKENS};
use super::objects::{BACK, Tables};
use super::shims::{self, Shim};
use super::types::{Convention, Count, Element, Signature, Type, Types};
use super::types::{STEAM_CONTEXT, STEAM_EVENT, STEAM_RESULT, STEAM_SIZE};
use super::{GATES, gates};
use crate::hash::Numbers;
use crate::native::Cpu;
use crate::pe::{IMPORTS, Image, RETURN, Result};
use crate::vm::Vm;
use crate::win::dll::{Redirects, of_compiler};
use std::cell::Cell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

pub(super) const CALLBACK_DONE: u64 = TOKENS;
pub(super) const HANDLER_DONE: u64 = TOKENS + 16;
/// Where an import returns, next to the other tokens of the dispatcher.
pub(super) const CALL_DONE: u64 = RETURN + 72;

#[derive(Default)]
pub(super) struct Function {
    pub name: Rc<str>,
    pub signature: Option<Rc<Signature>>,
    pub shim: Option<Shim>,
    /// The parameter with a window message, whose last one can point anywhere.
    pub message: Option<usize>,
    /// It returns a Steam interface, whose version is the last text it takes.
    pub steam: bool,
    /// It belongs to Steam, whose caller takes the arguments off the stack, so
    /// that it can run without a signature.
    pub flat: bool,
    /// The parameters with a format and its `va_list`.
    pub list: Option<(usize, usize)>,
    /// Whether translated code was offered a plan.
    pub planned: Cell<bool>,
}

#[derive(Default)]
pub(super) struct Thread {
    /// Whether the program runs, and not Windows for it.
    pub narrow: bool,
    pub frames: Vec<Frame>,
}

pub(super) enum Frame {
    Call(Box<Call>),
    Callback(Box<Callback>),
    Handler(Box<shims::Handler>),
}

impl Frame {
    /// The stack pointer stays at or below this while the frame is in use.
    fn stack(&self) -> u64 {
        match self {
            Self::Call(call) => call.stack,
            Self::Callback(callback) => callback.stack,
            Self::Handler(handler) => handler.top(),
        }
    }
}

pub(super) struct Call {
    pub stack: u64,
    pub ret: u32,
    /// Bytes that a standard call takes off the stack.
    pub clear: u32,
    function: Rc<Function>,
    outputs: Vec<Output>,
    /// The call only loaded a library. Repeat the one at this gate, with the
    /// registers that it takes.
    pub repeat: Option<(u32, [u64; 3])>,
}

pub(super) struct Callback {
    stack: u64,
    result: Type,
    outputs: Vec<Output>,
}

/// Something to convert back once the call is over.
pub(super) enum Output {
    Struct {
        id: u32,
        wide: u64,
        narrow: u64,
    },
    Structs {
        id: u32,
        wide: u64,
        narrow: u64,
        count: u32,
        available: u64,
    },
    Words {
        kind: Element,
        wide: u64,
        narrow: u64,
        count: u32,
    },
    Sockets {
        wide: u64,
        narrow: u64,
    },
    /// The result is an object of Steam, with the version at this address.
    Steam {
        version: u64,
    },
    /// The structure belongs to Windows, and the program had the copy.
    Reverse {
        id: u32,
        wide: u64,
        narrow: u64,
    },
}

/// Space below the stack pointer.
pub(super) struct Scratch(pub u64);

impl Scratch {
    pub(super) fn take(&mut self, size: u64) -> u64 {
        self.0 = (self.0 - size) & !15;
        self.0
    }
}

pub(crate) struct Bridge {
    pub(super) types: Types,
    /// Translated code of every thread reads this table.
    pub(super) gates: Arc<Gates>,
    callbacks: Numbers<(u32, u32), u32>,
    functions: Numbers<u32, Rc<Function>>,
    pub(super) threads: Numbers<u32, Thread>,
    /// The frames of the fibers that do not run.
    fibers: Numbers<u64, Vec<Frame>>,
    pub(super) tables: Tables,
    /// 64-bit copies of locks, by their 32-bit address.
    pub(super) shadows: Numbers<u64, u64>,
    /// Libraries that the program was given, or that have no file.
    asked: HashSet<String>,
    /// How many imports were looked through for the runtime library.
    seen: usize,
    /// The libraries of its compiler that the program has yet to load, the next
    /// one at the end. Nobody has looked before its first call.
    compiler: Option<Vec<String>>,
    redirects: Redirects,
}

impl Default for Bridge {
    fn default() -> Self {
        Self {
            types: Types::new(),
            gates: Arc::default(),
            callbacks: Numbers::default(),
            functions: Numbers::default(),
            threads: Numbers::default(),
            fibers: Numbers::default(),
            tables: Tables::default(),
            shadows: Numbers::default(),
            asked: HashSet::new(),
            seen: 0,
            compiler: None,
            redirects: Redirects::default(),
        }
    }
}

/// The address of an import as the program stores it.
pub(crate) fn gate(address: u64) -> u64 {
    gates::import(address)
        .filter(|_| enabled())
        .unwrap_or(address)
}

/// Say once what the headers did not describe.
fn unknown(what: String) {
    static SEEN: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let mut seen = SEEN.lock().unwrap();
    if !seen.contains(&what) {
        eprintln!("no 32-bit {what}");
        seen.push(what);
    }
}

/// Whether Windows reaches the program through this address.
pub(crate) fn is_gate(address: u64) -> bool {
    enabled() && (GATES..TOKENS).contains(&address)
}

impl Bridge {
    /// A pointer or a handle, as the program passes it.
    pub(super) fn wide(&self, value: u32) -> u64 {
        self.gates.wide(value)
    }

    pub(super) fn narrow(&self, value: u64) -> u32 {
        self.gates.narrow(value)
    }

    /// The address that Windows calls for a function of the program.
    pub(super) fn callback(&mut self, target: u32, signature: u32) -> u64 {
        // Small numbers are not functions: some parameters take both.
        if target < 0x10000 || u64::from(target) >= GATES {
            return self.wide(target);
        }
        if let Some(&known) = self.callbacks.get(&(target, signature)) {
            return known.into();
        }
        let address = self.gates.add(Gate::Callback { target, signature });
        self.callbacks.insert((target, signature), address);
        address.into()
    }

    /// Name an address that was only a value, for calls through a table.
    pub(super) fn method(&mut self, target: u64, function: Function) -> u32 {
        let address = self.gates.add(Gate::Value(target));
        self.functions.insert(address, Rc::new(function));
        address
    }
}

/// Lend the gates to translated code until the end of its flight.
pub(crate) fn attach_gates(
    bridge: &mut Option<Box<Bridge>>,
    redirects: &Redirects,
    cpu: &mut Cpu,
    stats: bool,
) {
    let bridge = bridge.get_or_insert_default();
    if bridge.redirects.follow(redirects) {
        for (index, _) in redirects.iter().enumerate().filter(|r| *r.1 != 0) {
            bridge.gates.revoke(GATES + index as u64 * STEP);
        }
    }
    cpu.fast.gates = Arc::as_ptr(&bridge.gates) as usize;
    if stats {
        cpu.jit.counter = crate::vm::fast::counted as *const () as usize;
    }
    if bridge.gates.stale() {
        cpu.fast.leaves = Default::default();
    } else {
        crate::vm::fast::leaves(cpu, bridge.gates.twins());
    }
}

impl Vm<'_> {
    /// Take the next step between the two modes, if there is one.
    pub(crate) fn cross(&mut self) -> Result<bool> {
        let ip = self.ip;
        let wide = !self
            .bridge
            .as_ref()
            .and_then(|b| b.threads.get(&self.image.tid))
            .is_some_and(|t| t.narrow);
        if wide {
            if ip == CALL_DONE {
                self.with_bridge(|vm, bridge| vm.leave_call(bridge))?;
            } else if ip >> 32 == 0 {
                self.with_bridge(|vm, bridge| vm.enter_callback(bridge))?;
            } else {
                return Ok(false);
            }
        } else if ip == CALLBACK_DONE {
            self.with_bridge(|vm, bridge| vm.leave_callback(bridge))?;
        } else if ip == HANDLER_DONE {
            self.with_bridge(|vm, bridge| vm.leave_handler(bridge))?;
        } else if ip >= GATES {
            self.with_bridge(|vm, bridge| vm.enter_call(bridge))?;
        } else {
            return Ok(false);
        }
        Ok(true)
    }

    /// The address to call a function of the Steam SDK: a method of a callback
    /// object by its number, or the one that fills in the interfaces.
    pub(crate) fn steam_callback(&mut self, target: u64, method: Option<u64>) -> u64 {
        let signature = match method {
            Some(0) => STEAM_RESULT,
            Some(1) => STEAM_EVENT,
            Some(_) => STEAM_SIZE,
            None => STEAM_CONTEXT,
        };
        self.bridge
            .get_or_insert_default()
            .callback(target as u32, signature)
    }

    fn with_bridge(
        &mut self,
        step: impl FnOnce(&mut Self, &mut Bridge) -> Result<()>,
    ) -> Result<()> {
        let mut bridge = self.bridge.take().unwrap_or_default();
        let result = step(self, &mut bridge);
        self.bridge = Some(bridge);
        result
    }

    fn enter_call(&mut self, bridge: &mut Bridge) -> Result<()> {
        let stack = self.cpu.gpr[4];
        let ret = self.image.read32(stack)?;
        bridge.prune(self.image.tid, stack);
        if self.library(bridge, stack, ret)? {
            return Ok(());
        }
        let mut function = self.function(bridge, self.ip as u32)?;
        self.offer(bridge, self.ip as u32, &function);
        if self.api_trace || self.trace {
            let args =
                [4, 8, 12, 16, 20, 24].map(|at| self.image.read32(stack + at).unwrap_or_default());
            eprintln!("call32 {} from {ret:#x} {args:x?}", function.name);
        }
        if let Some(shim) = function.shim {
            if let Shim::Procedure(index) = shim {
                if self.image.read32(stack + 8)? as i32 == index {
                    function = shims::procedure(&bridge.types, &function).unwrap_or(function);
                }
            } else if self.shim(bridge, shim, &function, stack, ret)? {
                return Ok(());
            }
        }
        let mut arguments = Arguments::new(self, stack + 4);
        let mut frame = Vec::with_capacity(8);
        let mut outputs = Vec::new();
        if let Some(signature) = &function.signature {
            if signature.convention == Convention::This || signature.convention == Convention::Fast
            {
                arguments.registers = Some([self.cpu.gpr[1] as u32, self.cpu.gpr[2] as u32]);
                arguments.fast = signature.convention == Convention::Fast;
            }
            for (index, kind) in signature.parameters.iter().enumerate() {
                let value = self.argument(
                    bridge,
                    signature,
                    index,
                    kind,
                    &mut arguments,
                    &frame,
                    &mut outputs,
                );
                let place = |e| format!("argument {index} of {}: {e}", function.name);
                frame.push(value.map_err(place)?);
            }
            if let Some(at) = function.message
                && let Some(&[message, parameter, pointer]) = frame.get(at..at + 3)
                && let Some(id) = shims::message(bridge, message as u32, parameter as u32)
                && pointer != 0
            {
                let size = bridge.types.structure(id).ok_or("unknown structure")?.sizes[1];
                let wide = arguments.scratch.take(size.into());
                self.grow(bridge, &mut arguments.scratch, id, pointer, wide)?;
                outputs.push(Output::Struct {
                    id,
                    wide,
                    narrow: pointer,
                });
                frame[at + 2] = wide;
            }
            if function.steam {
                outputs.push(Output::Steam {
                    // `CreateInterface` has a result after it.
                    version: match &function.name {
                        n if n.ends_with("!CreateInterface") => frame[0],
                        _ => *frame.last().unwrap_or(&0),
                    },
                });
            }
            if let Some((format, list)) = function.list {
                let symbol = function.name.rsplit('!').next().unwrap_or_default();
                self.list(
                    bridge,
                    symbol,
                    &mut arguments.scratch,
                    &mut frame,
                    format,
                    list,
                )?;
            }
            if signature.variadic {
                self.variable(bridge, &function.name, &mut arguments, &mut frame)?;
            }
        } else if !function.flat {
            // Only the function knows how much it takes off the stack.
            return Err(format!("no 32-bit signature for {}", function.name));
        } else {
            unknown(format!("signature for {}", function.name));
            for _ in 0..8 {
                let word = arguments.word(&self.image)?;
                frame.push(bridge.wide(word));
            }
        }
        let clear = match &function.signature {
            Some(s) if s.convention != Convention::C && !s.variadic => arguments.size(),
            _ => 0,
        };
        let scratch = &mut arguments.scratch;
        let base = scratch.take(8 * frame.len().max(4) as u64) - 8;
        self.image.put64(base, CALL_DONE)?;
        // An interrupted wait compares all of them, see `calls`.
        for reg in [1, 2, 8, 9] {
            self.cpu.gpr[reg] = 0;
        }
        for (index, &value) in frame.iter().enumerate() {
            match index {
                0..4 => {
                    self.cpu.gpr[[1, 2, 8, 9][index]] = value;
                    // Only a floating-point parameter is read from here.
                    self.cpu.ymm[index][0] = value;
                }
                _ => self.image.put64(base + 8 + 8 * index as u64, value)?,
            }
        }
        self.cpu.gpr[4] = base;
        let address = self.ip as u32;
        self.ip = bridge.wide(address);
        if self.ip >> 32 == 0 {
            return Err(format!("call to an unknown address {address:#x}"));
        }
        bridge.push(
            self.image.tid,
            false,
            Frame::Call(Box::new(Call {
                stack,
                ret,
                clear,
                function,
                outputs,
                repeat: None,
            })),
        );
        Ok(())
    }

    /// An import can belong to a library that the program brings along. Load
    /// it on the first call, then go straight to it.
    fn library(&mut self, bridge: &mut Bridge, stack: u64, ret: u32) -> Result<bool> {
        let index = (self.ip - GATES) / STEP;
        if index >= NUMBERED {
            return Ok(false);
        }
        if let Some(&target) = self.sys.libraries.redirects.get(index as usize)
            && target != 0
        {
            self.ip = target;
            return Ok(true);
        }
        if bridge.seen == self.image.imports.len()
            && bridge.functions.contains_key(&(self.ip as u32))
        {
            return Ok(false);
        }
        let Some(name) = self.sys.import_name(&self.image, IMPORTS + index * STEP) else {
            return Ok(false);
        };
        let Some((mut library, _)) = name.split_once('!') else {
            return Ok(false);
        };
        // A module can read data of its runtime before it calls it.
        let imports = &self.image.imports;
        let runtime = "msvcrt.dll";
        if bridge.seen != imports.len() && !bridge.asked.contains(runtime) {
            if imports
                .values()
                .skip(bridge.seen)
                .any(|n| n.starts_with(runtime))
            {
                library = runtime;
            }
            bridge.seen = imports.len();
        }
        // Not while one of them starts, whose calls come from another place.
        let needed;
        if (library != runtime || bridge.asked.contains(runtime))
            && (self.image.base..self.image.gs).contains(&ret.into())
            && let Some(next) = self.needed(bridge)?
        {
            needed = next;
            library = &needed;
        }
        if bridge.asked.contains(library) {
            self.brought(library)?;
            return Ok(false);
        }
        bridge.asked.insert(library.to_owned());
        let load = self
            .sys
            .symbol(&mut self.image, "kernel32.dll", "Loader::ImportA")?;
        let registers = [0, 1, 2].map(|r| self.cpu.gpr[r]);
        let gate = self.ip as u32;
        let mut scratch = Scratch(stack);
        let text = scratch.take(library.len() as u64 + 1);
        let p = self.image.writable(text, library.len() + 1)?;
        self.image.mem[p..p + library.len()].copy_from_slice(library.as_bytes());
        self.image.mem[p + library.len()] = 0;
        let base = scratch.take(32) - 8;
        self.image.put64(base, CALL_DONE)?;
        self.cpu.gpr[1] = text;
        self.cpu.gpr[4] = base;
        self.ip = load;
        bridge.push(
            self.image.tid,
            false,
            Frame::Call(Box::new(Call {
                stack,
                ret,
                clear: 0,
                function: Rc::new(Function {
                    name: name.clone(),
                    ..Function::default()
                }),
                outputs: Vec::new(),
                repeat: Some((gate, registers)),
            })),
        );
        Ok(true)
    }

    /// The next library of its compiler to load for the program. Windows starts
    /// none without them, and they have data that nothing here would notice.
    fn needed(&self, bridge: &mut Bridge) -> Result<Option<String>> {
        let list = bridge.compiler.get_or_insert_with(|| {
            let names = (self.image.imports.values()).filter_map(|n| n.split_once('!'));
            let mut found: Vec<_> = names
                .filter_map(|(name, _)| Some((of_compiler(name)?, name.to_owned())))
                .collect();
            found.sort_unstable_by(|a, b| b.cmp(a));
            found.dedup();
            found.into_iter().map(|(_, name)| name).collect()
        });
        while let Some(name) = list.last() {
            if !bridge.asked.contains(name) {
                return Ok(Some(name.clone()));
            }
            self.brought(name)?;
            list.pop();
        }
        Ok(None)
    }

    fn brought(&self, library: &str) -> Result<()> {
        if of_compiler(library).is_some() && self.sys.libraries.named(library).is_none() {
            return Err(format!("no 32-bit {library}, which the program needs"));
        }
        Ok(())
    }

    fn leave_call(&mut self, bridge: &mut Bridge) -> Result<()> {
        let call = |f: &Frame| matches!(f, Frame::Call(_));
        let Some(Frame::Call(call)) = bridge.pop(self.image.tid, self.cpu.gpr[4], call) else {
            return Err("return to the 32-bit program without a call".into());
        };
        if let Some((gate, registers)) = call.repeat {
            self.resume(bridge, call.stack - 4, gate, 0);
            self.cpu.gpr[..3].copy_from_slice(&registers);
            return Ok(());
        }
        for output in &call.outputs {
            self.convert_back(bridge, output)?;
        }
        let mut result = self.cpu.gpr[0];
        // VirtualQuery and others answer with the bytes that they wrote.
        if let Some(signature) = &call.function.signature
            && matches!(signature.result, Type::Word | Type::Int)
            && let Some(Type::SizeOf(id)) = signature.parameters.last()
            && let Some(structure) = bridge.types.structure(*id)
            && result == u64::from(structure.sizes[1])
        {
            result = structure.sizes[0].into();
        }
        let kind = call.function.signature.as_ref().map(|s| &s.result);
        self.result(bridge, kind.unwrap_or(&Type::Word), result)?;
        if self.api_trace || self.trace {
            eprintln!("  {} = {:#x}", call.function.name, self.cpu.gpr[0] as u32);
        }
        self.resume(bridge, call.stack, call.ret, call.clear);
        Ok(())
    }

    /// Continue the program behind a call, with the result already in place.
    pub(super) fn resume(&mut self, bridge: &mut Bridge, stack: u64, ret: u32, clear: u32) {
        for reg in &mut self.cpu.gpr[..8] {
            *reg &= 0xffff_ffff;
        }
        self.cpu.gpr[4] = stack + 4 + u64::from(clear);
        self.ip = ret.into();
        bridge.threads.entry(self.image.tid).or_default().narrow = true;
    }

    fn result(&mut self, bridge: &mut Bridge, kind: &Type, value: u64) -> Result<()> {
        match kind {
            Type::Float => {
                let x = f32::from_bits(self.cpu.ymm[0][0] as u32);
                self.push_real(f64::from(x));
            }
            Type::Double => self.push_real(f64::from_bits(self.cpu.ymm[0][0])),
            Type::Long | Type::Bytes(5..=8) => {
                self.cpu.gpr[0] = value & 0xffff_ffff;
                self.cpu.gpr[2] = value >> 32;
            }
            Type::Object(interface) => {
                self.present(bridge, value, Some(*interface))?;
                self.cpu.gpr[0] = bridge.narrow(value).into();
            }
            Type::Word | Type::Key | Type::Callback(_) => {
                self.cpu.gpr[0] = bridge.narrow(value).into();
            }
            _ => self.cpu.gpr[0] = value & 0xffff_ffff,
        }
        Ok(())
    }

    fn enter_callback(&mut self, bridge: &mut Bridge) -> Result<()> {
        let stack = self.cpu.gpr[4];
        let (target, signature) = match bridge.gates.at(self.ip as u32) {
            Some(Gate::Callback { target, signature }) => {
                (target, bridge.types.callback(signature))
            }
            _ => (self.ip as u32, None),
        };
        bridge.prune(self.image.tid, stack);
        let mut scratch = Scratch(stack);
        let mut words = Vec::with_capacity(8);
        let mut outputs = Vec::new();
        let mut result = Type::Word;
        let input = |vm: &Self, index: usize| match index {
            0..4 => Ok(vm.cpu.gpr[[1, 2, 8, 9][index]]),
            _ => vm.image.read64(stack + 8 + 8 * index as u64),
        };
        if let Some(signature) = &signature {
            result = signature.result.clone();
            for (index, kind) in signature.parameters.iter().enumerate() {
                let value = input(self, index)?;
                let real = |vm: &Self| {
                    if index < 4 {
                        vm.cpu.ymm[index][0]
                    } else {
                        value
                    }
                };
                match kind {
                    Type::Int | Type::Bytes(1..=4) => words.push(value as u32),
                    Type::Long | Type::Bytes(5..=8) => {
                        words.extend([value as u32, (value >> 32) as u32]);
                    }
                    Type::Float => words.push(real(self) as u32),
                    Type::Double => {
                        let bits = real(self);
                        words.extend([bits as u32, (bits >> 32) as u32]);
                    }
                    Type::Struct { id, writable, .. } if value != 0 => {
                        words.push(self.shrink(
                            bridge,
                            &mut scratch,
                            *id,
                            value,
                            *writable,
                            &mut outputs,
                        )?);
                    }
                    Type::Object(interface) => {
                        self.present(bridge, value, Some(*interface))?;
                        words.push(bridge.narrow(value));
                    }
                    Type::Lock => words.push(self.image.read32(value + BACK)?),
                    _ => words.push(bridge.narrow(value)),
                }
            }
            if let Some(id) = shims::behind(bridge, signature, &words)
                && let Some(last) = words.last_mut().filter(|word| **word != 0)
            {
                let value = input(self, signature.parameters.len() - 1)?;
                *last = self.shrink(bridge, &mut scratch, id, value, true, &mut outputs)?;
            }
        } else {
            // Who takes less leaves the rest. A waveform callback has five.
            for index in 0..5 {
                let value = input(self, index).unwrap_or(0);
                words.push(bridge.narrow(value));
            }
        }
        // Methods and fast calls take the first ones only in registers.
        let registers = match signature.as_ref().map(|s| s.convention) {
            Some(Convention::This) => 1,
            Some(Convention::Fast) => 2,
            _ => 0,
        };
        let pushed = &words[words.len().min(registers)..];
        let base = scratch.take(4 * pushed.len() as u64) - 4;
        self.image.put32(base, CALLBACK_DONE as u32)?;
        for (index, &word) in pushed.iter().enumerate() {
            self.image.put32(base + 4 + 4 * index as u64, word)?;
        }
        if self.api_trace || self.trace {
            eprintln!("callback32 {target:#x} {words:x?}");
        }
        for reg in &mut self.cpu.gpr[..8] {
            *reg &= 0xffff_ffff;
        }
        self.cpu.gpr[1] = words.first().copied().unwrap_or(0).into();
        self.cpu.gpr[2] = words.get(1).copied().unwrap_or(0).into();
        self.cpu.gpr[4] = base;
        self.ip = target.into();
        bridge.push(
            self.image.tid,
            true,
            Frame::Callback(Box::new(Callback {
                stack,
                result,
                outputs,
            })),
        );
        Ok(())
    }

    fn leave_callback(&mut self, bridge: &mut Bridge) -> Result<()> {
        let tid = self.image.tid;
        let callback = |f: &Frame| matches!(f, Frame::Callback(_));
        let Some(Frame::Callback(callback)) = bridge.pop(tid, self.cpu.gpr[4], callback) else {
            return Err("return to Windows without a callback".into());
        };
        bridge.threads.entry(tid).or_default().narrow = false;
        for output in &callback.outputs {
            self.convert_back(bridge, output)?;
        }
        let low = self.cpu.gpr[0] as u32;
        self.cpu.gpr[0] = match callback.result {
            Type::Float | Type::Double => {
                let value = self.pop_real();
                self.cpu.ymm[0][0] = if callback.result == Type::Float {
                    (value as f32).to_bits().into()
                } else {
                    value.to_bits()
                };
                0
            }
            Type::Long | Type::Bytes(5..=8) => u64::from(low) | self.cpu.gpr[2] << 32,
            Type::Word | Type::Object(_) | Type::Callback(_) => bridge.wide(low),
            _ => low.into(),
        };
        self.ip = self.image.read64(callback.stack)?;
        self.cpu.gpr[4] = callback.stack + 8;
        Ok(())
    }

    /// What the program calls at this gate.
    fn function(&mut self, bridge: &mut Bridge, address: u32) -> Result<Rc<Function>> {
        if let Some(function) = bridge.functions.get(&address) {
            return Ok(function.clone());
        }
        let target = bridge.wide(address);
        let name = self
            .sys
            .import_name(&self.image, target)
            .ok_or_else(|| format!("call to an unknown gate {address:#x}"))?;
        // Where the dispatcher finds it, which can be another library and name.
        let (library, symbol) = crate::win::byte_import(&name).unwrap_or(("", &name));
        let library = crate::win::api_set_host(library);
        let symbol = shims::ordinal(library, symbol).unwrap_or(symbol);
        // A table of functions names the ones that no library exports.
        let symbol = symbol.rsplit_once("::").map_or(symbol, |(_, name)| name);
        let mut signature = shims::signature(&bridge.types, symbol);
        if signature.is_none()
            && let Some(version) = self.sys.steam_version(symbol)
        {
            signature = Some(Rc::new(bridge.types.parse(&format!("cc{version}"))));
        }
        let function = Rc::new(Function {
            signature,
            shim: shims::find(symbol),
            message: shims::message_index(symbol),
            list: shims::list(symbol),
            planned: Cell::new(false),
            steam: matches!(
                symbol,
                "CreateInterface"
                    | "SteamInternal_CreateInterface"
                    | "SteamInternal_FindOrCreateUserInterface"
                    | "SteamInternal_FindOrCreateGameServerInterface"
            ) || symbol.starts_with("SteamAPI_ISteamClient_GetISteam"),
            flat: library.starts_with("steam"),
            name,
        });
        bridge.functions.insert(address, function.clone());
        Ok(function)
    }

    /// Let translated code make the next calls by itself.
    fn offer(&mut self, bridge: &mut Bridge, address: u32, function: &Function) {
        // The quick answer of GetWindowLong leaves out the procedure.
        if !function.planned.replace(true)
            && matches!(function.shim, None | Some(Shim::Procedure(_)))
            && function.message.is_none()
            && function.list.is_none()
            && !function.steam
            && let Some(signature) = &function.signature
        {
            let target = bridge.wide(address);
            let plan = self
                .sys
                .import_name(&self.image, target)
                .and_then(|name| match &*name {
                    "kernel32.dll!GetProcessHeap" | "kernelbase.dll!GetProcessHeap" => {
                        Some(Plan::answer(target, self.image.process_heap()))
                    }
                    name => Plan::new(&mut bridge.types, name, target, signature),
                });
            if let Some(plan) = plan {
                bridge.gates.set_plan(address, plan);
            }
        }
        if bridge.gates.plan(address.into()).is_some() {
            self.table.publish_gate(address.into());
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn argument(
        &mut self,
        bridge: &mut Bridge,
        signature: &Signature,
        index: usize,
        kind: &Type,
        arguments: &mut Arguments,
        done: &[u64],
        outputs: &mut Vec<Output>,
    ) -> Result<u64> {
        let word = match kind {
            Type::Long | Type::Double => return arguments.long(&self.image),
            Type::Bytes(size) => {
                let size = u64::from(*size).next_multiple_of(4);
                let at = arguments.block(size);
                // Win64 passes a structure of another size by reference.
                return match size {
                    4 => self.image.read32(at).map(u64::from),
                    8 => self.image.read64(at),
                    _ => Ok(at),
                };
            }
            Type::Value(id) => {
                let structure = bridge.types.structure(*id).ok_or("unknown structure")?;
                let at = arguments.block(u64::from(structure.sizes[0]).next_multiple_of(4));
                let size = u64::from(structure.sizes[1]);
                let wide = arguments.scratch.take(size);
                self.grow(bridge, &mut arguments.scratch, *id, at, wide)?;
                return match size {
                    8 => self.image.read64(wide),
                    _ => Ok(wide),
                };
            }
            _ => arguments.word(&self.image)?,
        };
        let pointer = u64::from(word);
        let scratch = &mut arguments.scratch;
        // How many elements an array has, from a parameter that may come later.
        let length = |vm: &Self, count: Count, size: u32| -> Result<u32> {
            let value = |k: u8| match done.get(usize::from(k)) {
                Some(&value) => Ok(value),
                None => arguments
                    .cursor
                    .peek(&vm.image, &signature.parameters, index, k.into()),
            };
            Ok(match count {
                Count::One => 1,
                Count::Parameter(k) => value(k)? as u32,
                Count::Bytes(k) => value(k)? as u32 / size.max(1),
                Count::Indirect(k) => match value(k)? {
                    0 => 0,
                    at => vm.image.read32(at)?,
                },
                Count::Texture(dimensions) => vm.subresources(value(1)?, dimensions)?,
            })
        };
        Ok(match kind {
            Type::Int | Type::Float => word.into(),
            // Predefined keys are sign-extended.
            Type::Key if word >> 28 == 8 => word as i32 as i64 as u64,
            Type::Struct {
                id,
                writable,
                count,
            } if word != 0 => {
                let structure = bridge.types.structure(*id).ok_or("unknown structure")?;
                if structure.fields.is_none() {
                    return shims::odd(self, &structure, pointer, scratch, outputs);
                }
                let [small, large] = structure.sizes.map(u64::from);
                let extent = self.extent(&structure, pointer) as usize;
                if self.image.offset(pointer, extent).is_err() {
                    return Ok(pointer);
                }
                let n = length(self, *count, structure.sizes[0])?;
                // Who only reads says what is wrong with an array that is not
                // all there. Who writes would do it in the 64-bit layout.
                let whole = small as usize * n as usize;
                if n > 1 && !*writable && self.image.offset(pointer, whole).is_err() {
                    return Ok(pointer);
                }
                let wide = scratch.take(large * u64::from(n.max(1)));
                for i in 0..u64::from(n) {
                    self.grow(bridge, scratch, *id, pointer + i * small, wide + i * large)?;
                }
                if *writable {
                    outputs.push(match count {
                        Count::One => Output::Struct {
                            id: *id,
                            wide,
                            narrow: pointer,
                        },
                        Count::Indirect(k) => Output::Structs {
                            id: *id,
                            wide,
                            narrow: pointer,
                            count: n,
                            available: done.get(usize::from(*k)).copied().unwrap_or(0),
                        },
                        _ => Output::Structs {
                            id: *id,
                            wide,
                            narrow: pointer,
                            count: n,
                            available: 0,
                        },
                    });
                }
                wide
            }
            Type::Words {
                kind,
                writable,
                count,
            } if word != 0 => {
                let n = length(self, *count, 4)?;
                if self.image.offset(pointer, 4 * n as usize).is_err() {
                    return Ok(pointer);
                }
                let wide = scratch.take(8 * u64::from(n.max(1)));
                for i in 0..u64::from(n) {
                    let value = bridge.wide(self.image.read32(pointer + 4 * i)?);
                    self.image.put64(wide + 8 * i, value)?;
                }
                if *writable {
                    let guid = |k: usize| {
                        let at = *done.get(k)?;
                        let id = self.guid(at)?;
                        let known = bridge.types.by_guid(id);
                        if known.is_none() {
                            unknown(format!("table for interface {id:032x}"));
                        }
                        known.map(Element::Object)
                    };
                    // The last GUID before it says what the program asks for.
                    let asked = signature.parameters[..index]
                        .iter()
                        .rposition(|kind| *kind == Type::Guid);
                    let kind = match (kind, asked) {
                        (Element::Any, Some(at)) => guid(at).unwrap_or(Element::Any),
                        _ => *kind,
                    };
                    outputs.push(Output::Words {
                        kind,
                        wide,
                        narrow: pointer,
                        count: n,
                    });
                }
                wide
            }
            Type::Callback(id) => bridge.callback(word, *id),
            Type::CriticalSection if word != 0 => self.section(bridge, pointer)?,
            Type::Lock if word != 0 => self.lock(bridge, pointer)?,
            // Pending I/O keeps the original address, even after this call returns.
            Type::Overlapped => word.into(),
            Type::SizeOf(id) => {
                let structure = bridge.types.structure(*id).ok_or("unknown structure")?;
                let [small, large] = structure.sizes;
                if word.is_multiple_of(small) {
                    (word / small * large).into()
                } else {
                    word.into()
                }
            }
            _ => bridge.wide(word),
        })
    }

    pub(super) fn guid(&self, at: u64) -> Option<u128> {
        let p = self.image.offset(at, 16).ok()?;
        let b = &self.image.mem[p..p + 16];
        let mut text = [0; 16];
        for (to, from) in [3, 2, 1, 0, 5, 4, 7, 6, 8, 9, 10, 11, 12, 13, 14, 15]
            .into_iter()
            .enumerate()
        {
            text[to] = b[from];
        }
        Some(u128::from_be_bytes(text))
    }

    // Mip levels times array layers of a D3D11 texture description.
    fn subresources(&self, desc: u64, dimensions: u8) -> Result<u32> {
        let read = |i: u64| self.image.read32(desc + 4 * i);
        let (levels, layers, size) = match dimensions {
            1 => (read(1)?, read(2)?, read(0)?),
            2 => (read(2)?, read(3)?, read(0)?.max(read(1)?)),
            _ => (read(3)?, 1, read(0)?.max(read(1)?).max(read(2)?)),
        };
        let levels = if levels == 0 {
            32 - size.leading_zeros()
        } else {
            levels
        };
        Ok(levels.saturating_mul(layers).min(65536))
    }

    pub(super) fn convert_back(&mut self, bridge: &mut Bridge, output: &Output) -> Result<()> {
        match *output {
            Output::Struct { id, wide, narrow } => self.copy_back(bridge, id, wide, narrow),
            Output::Structs {
                id,
                wide,
                narrow,
                count,
                available,
            } => {
                let count = if available == 0 {
                    count
                } else {
                    count.min(self.image.read32(available)?)
                };
                let structure = bridge.types.structure(id).ok_or("unknown structure")?;
                let [small, large] = structure.sizes.map(u64::from);
                for i in 0..u64::from(count) {
                    self.copy_back(bridge, id, wide + i * large, narrow + i * small)?;
                }
                Ok(())
            }
            Output::Words {
                kind,
                wide,
                narrow,
                count,
            } => {
                for i in 0..u64::from(count) {
                    let value = self.image.read64(wide + 8 * i)?;
                    match kind {
                        Element::Object(interface) => {
                            self.present(bridge, value, Some(interface))?;
                        }
                        Element::Any => self.present(bridge, value, None)?,
                        Element::Word => {}
                    }
                    self.image.put32(narrow + 4 * i, bridge.narrow(value))?;
                }
                Ok(())
            }
            Output::Sockets { wide, narrow } => self.sockets(wide, narrow),
            Output::Steam { version } => {
                let p = self.image.offset(version, 1)?;
                let end = self.image.mem.end(p).min(p + 128);
                let text = std::ffi::CStr::from_bytes_until_nul(&self.image.mem[p..end])
                    .ok()
                    .and_then(|t| t.to_str().ok())
                    .unwrap_or_default();
                let interface = bridge.types.named(text);
                self.present(bridge, self.cpu.gpr[0], interface)
            }
            Output::Reverse { id, wide, narrow } => {
                let mut scratch = Scratch(self.cpu.gpr[4]);
                self.grow(bridge, &mut scratch, id, narrow, wide)
            }
        }
    }
}

impl Bridge {
    // A jump out of a callback leaves its frames behind. They lie below
    // whatever runs next on the same stack.
    pub(super) fn prune(&mut self, tid: u32, stack: u64) {
        let frames = &mut self.threads.entry(tid).or_default().frames;
        while frames.last().is_some_and(|f| f.stack() < stack) {
            frames.pop();
        }
    }

    pub(super) fn push(&mut self, tid: u32, narrow: bool, frame: Frame) {
        let thread = self.threads.entry(tid).or_default();
        thread.narrow = narrow;
        thread.frames.push(frame);
    }

    /// The thread goes on as another fiber, inside the calls that this one
    /// left open. Its stack can be anywhere, and so can its thread.
    pub(crate) fn switch_fiber(&mut self, tid: u32, last: u64, next: u64) {
        let frames = self.fibers.remove(&next).unwrap_or_default();
        let thread = self.threads.entry(tid).or_default();
        let frames = std::mem::replace(&mut thread.frames, frames);
        self.fibers.insert(last, frames);
    }

    pub(crate) fn delete_fiber(&mut self, fiber: u64) {
        self.fibers.remove(&fiber);
    }

    /// Where the call that is running goes back to. None if it stayed in translated code.
    pub(crate) fn called(&self, tid: u32, stack: u64) -> Option<u64> {
        match self.threads.get(&tid)?.frames.last()? {
            Frame::Call(call) if call.stack >= stack => Some(call.ret.into()),
            _ => None,
        }
    }

    pub(super) fn is_narrow(&self, tid: u32) -> bool {
        self.threads.get(&tid).is_some_and(|t| t.narrow)
    }

    /// The frame that has just returned with this stack pointer. Calls that
    /// stay in translated code prune nothing, so frames of an exception that
    /// was caught, or of a callback that was left, can still be above it.
    pub(super) fn pop(&mut self, tid: u32, stack: u64, kind: fn(&Frame) -> bool) -> Option<Frame> {
        let frames = &mut self.threads.get_mut(&tid)?.frames;
        let mut last = None;
        while let Some(frame) = frames.pop_if(|f| f.stack() < stack) {
            if kind(&frame) {
                last = Some(frame);
            }
        }
        // A callback can take more off the stack than it was given.
        frames.pop_if(|f| kind(f)).or(last)
    }
}

/// Reads the arguments of the program one after the other.
pub(super) struct Arguments {
    start: u64,
    cursor: Cursor,
    registers: Option<[u32; 2]>,
    fast: bool,
    taken: usize,
    pub(super) scratch: Scratch,
}

#[derive(Clone, Copy)]
pub(super) struct Cursor(u64);

impl Cursor {
    // Parameter k, while the cursor is behind parameter `index`.
    fn peek(self, image: &Image, kinds: &[Type], index: usize, k: usize) -> Result<u64> {
        let mut at = self.0;
        for kind in kinds.iter().take(k).skip(index + 1) {
            at += match kind {
                Type::Long | Type::Double => 8,
                Type::Bytes(n) => u64::from(*n).next_multiple_of(4),
                _ => 4,
            };
        }
        image.read32(at).map(u64::from)
    }
}

impl Arguments {
    pub(super) fn new(vm: &Vm<'_>, start: u64) -> Self {
        Self {
            start,
            cursor: Cursor(start),
            registers: None,
            fast: false,
            taken: 0,
            scratch: Scratch(vm.cpu.gpr[4]),
        }
    }

    pub(super) fn word(&mut self, image: &Image) -> Result<u32> {
        if let Some(registers) = self.registers
            && self.taken < if self.fast { 2 } else { 1 }
        {
            self.taken += 1;
            return Ok(registers[self.taken - 1]);
        }
        let at = self.block(4);
        image.read32(at)
    }

    pub(super) fn long(&mut self, image: &Image) -> Result<u64> {
        let at = self.block(8);
        image.read64(at)
    }

    pub(super) fn block(&mut self, size: u64) -> u64 {
        let at = self.cursor.0;
        self.cursor.0 += size;
        at
    }

    fn size(&self) -> u32 {
        (self.cursor.0 - self.start) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(stack: u64) -> Frame {
        Frame::Call(Box::new(Call {
            stack,
            ret: 0,
            clear: 0,
            function: Rc::default(),
            outputs: Vec::new(),
            repeat: None,
        }))
    }

    fn callback(stack: u64) -> Frame {
        Frame::Callback(Box::new(Callback {
            stack,
            result: Type::Int,
            outputs: Vec::new(),
        }))
    }

    #[test]
    fn a_callback_returns_over_the_frames_that_were_left_in_it() {
        let is_call = |f: &Frame| matches!(f, Frame::Call(_));
        let is_callback = |f: &Frame| matches!(f, Frame::Callback(_));
        // The program left the inner callback, and the call that made it, for
        // a place in the outer one.
        let mut bridge = Bridge::default();
        for frame in [
            call(0x9000),
            callback(0x8f00),
            call(0x8800),
            callback(0x8700),
        ] {
            bridge.push(1, true, frame);
        }
        let popped = bridge.pop(1, 0x8ef0, is_callback).unwrap();
        assert_eq!(popped.stack(), 0x8f00);
        assert_eq!(bridge.pop(1, 0x8fc0, is_call).unwrap().stack(), 0x9000);
        assert!(bridge.pop(1, 0x9000, is_call).is_none());
        // One that takes too much off the stack is still the one that returns.
        for frame in [call(0x9000), callback(0x8f00), callback(0x8700)] {
            bridge.push(1, true, frame);
        }
        let popped = bridge.pop(1, 0x8f08, is_callback).unwrap();
        assert_eq!(popped.stack(), 0x8f00);
        assert!(bridge.pop(1, 0x8fc0, is_callback).is_none());
        assert!(bridge.pop(1, 0x8fc0, is_call).is_some());
        assert!(bridge.pop(2, 0, is_call).is_none());
    }

    #[test]
    fn a_fiber_goes_on_inside_the_calls_that_it_left_open() {
        let is_call = |f: &Frame| matches!(f, Frame::Call(_));
        let is_callback = |f: &Frame| matches!(f, Frame::Callback(_));
        const MAIN: u64 = 1;
        // Their stacks are below and above the one of the thread.
        const FIBERS: [(u64, u64); 2] = [(2, 0x5000), (3, 0xf000)];
        let mut bridge = Bridge::default();
        for (fiber, stack) in FIBERS {
            bridge.push(1, false, call(0x9000));
            bridge.switch_fiber(1, MAIN, fiber);
            bridge.push(1, true, callback(stack));
            bridge.push(1, false, call(stack - 0x100));
            bridge.switch_fiber(1, fiber, MAIN);
            assert_eq!(bridge.pop(1, 0x9000, is_call).unwrap().stack(), 0x9000);
            assert!(bridge.pop(1, 0x9000, is_call).is_none());
        }
        // Another thread goes on with them.
        for (fiber, stack) in FIBERS {
            bridge.push(2, false, call(0x7000));
            bridge.switch_fiber(2, 4, fiber);
            let popped = bridge.pop(2, stack - 0x100, is_call).unwrap();
            assert_eq!(popped.stack(), stack - 0x100);
            assert_eq!(bridge.pop(2, stack, is_callback).unwrap().stack(), stack);
            bridge.switch_fiber(2, fiber, 4);
            assert_eq!(bridge.pop(2, 0x7000, is_call).unwrap().stack(), 0x7000);
        }
        // A new fiber can have the handle of one that is gone.
        bridge.push(1, false, call(0x9000));
        bridge.switch_fiber(1, MAIN, 2);
        bridge.delete_fiber(MAIN);
        bridge.switch_fiber(1, 2, MAIN);
        assert!(bridge.pop(1, 0, is_call).is_none());
    }
}
