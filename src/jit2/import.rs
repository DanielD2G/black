//! Guarded calls into the same leaf handlers used by the baseline translator.
//! Binding is a publication hint only. A changed IAT slot, disabled flight or
//! exhausted budget must still leave a normal guest CALL on the stack.
use super::{Cpu, Emit, ExitKind};
use crate::wow::Decoder;
use crate::{
    pe::{IMPORTS, Image},
    vm::fast::{self, Context, Handler, jit},
    win::dll::Redirects,
};
use iced_x86::{DecoderOptions, Instruction, Mnemonic, OpKind, Register};
use std::{cell::Cell, collections::BTreeMap, mem::offset_of, rc::Rc};

mod heap;
mod section;
mod transfer;

#[derive(Default)]
pub(super) struct Bindings {
    names: BTreeMap<u64, Rc<str>>,
    // Instrumented runs count every call in the shared transfer instead.
    off: bool,
    redirects: Redirects,
}

impl Bindings {
    pub(super) fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// Returns whether previously bound calls may be stale.
    pub(super) fn configure(&mut self, off: bool, redirects: &Redirects) -> bool {
        let changed = self.redirects.follow(redirects);
        if self.off == off && !changed {
            return false;
        }
        self.off = off;
        !self.names.is_empty()
    }

    // A loaded DLL replaces this import. Only the handler table knows it.
    fn redirected(&self, target: u64) -> bool {
        self.off
            || self
                .redirects
                .get(((target - IMPORTS) >> 4) as usize)
                .is_some_and(|&p| p != 0)
    }

    // Hosts can edit image metadata between Vm::run invocations.
    pub(super) fn valid(&self, image: &Image) -> bool {
        self.names
            .iter()
            .all(|(ip, name)| image.imports.get(ip) == Some(name))
    }
}

#[derive(Clone, Copy)]
enum Abi {
    Counter,
    HeapAlloc,
    HeapFree,
    ThreadId,
    Tls,
    Scalar,
    Section(bool),
    Copy(bool),
}

// All handlers below write only RAX on success. Keep new handler families
// on the baseline until their complete input and output sets are known.
fn abi(name: &str) -> Option<Abi> {
    let (_, op) = name.split_once('!')?;
    match op {
        "QueryPerformanceCounter" => Some(Abi::Counter),
        "HeapAlloc" => Some(Abi::HeapAlloc),
        "HeapFree" => Some(Abi::HeapFree),
        "EnterCriticalSection" => Some(Abi::Section(false)),
        "LeaveCriticalSection" => Some(Abi::Section(true)),
        "TlsGetValue" => Some(Abi::Tls),
        "GetCurrentThreadId" => Some(Abi::ThreadId),
        "memcpy" | "memmove" => Some(Abi::Copy(false)),
        "memset" => Some(Abi::Copy(true)),
        "GetCurrentProcessId"
        | "GetCurrentProcess"
        | "GetCurrentThread"
        | "GetLastError"
        | "GetCurrentProcessorNumber"
        | "GetTickCount"
        | "GetTickCount64"
        | "NtCurrentTeb"
        | "RtlGetLastWin32Error"
        | "timeGetTime"
        | "_Query_perf_frequency"
        | "_Query_perf_counter"
        | "TryEnterCriticalSection"
        | "AcquireSRWLockExclusive"
        | "AcquireSRWLockShared"
        | "TryAcquireSRWLockExclusive"
        | "TryAcquireSRWLockShared"
        | "ReleaseSRWLockExclusive"
        | "ReleaseSRWLockShared"
        | "QueryPerformanceFrequency"
        | "GetSystemTimeAsFileTime"
        | "GetSystemTimePreciseAsFileTime"
        | "TlsGetValue2"
        | "FlsGetValue"
        | "FlsGetValue2"
        | "SetLastError"
        | "RtlSetLastWin32Error"
        | "GetThreadId"
        | "GetProcessId"
        | "GetProcessIdOfThread"
        | "GetCurrentProcessorNumberEx"
        | "strlen"
        | "wcslen"
        | "malloc"
        | "free"
        | "_msize"
        | "TlsSetValue"
        | "FlsSetValue"
        | "strcmp"
        | "strchr"
        | "calloc"
        | "realloc"
        | "memcmp"
        | "strncmp"
        | "memchr"
        | "HeapSize"
        | "HeapReAlloc" => Some(Abi::Scalar),
        _ => None,
    }
}

fn decode(image: &Image, ip: u64) -> Option<Instruction> {
    Some(Decoder::with_ip(64, image.code(ip).ok()?, ip, DecoderOptions::NONE).decode())
}

pub(crate) fn promote(image: &Image, ret: u64, name: &str) -> bool {
    let Some(abi) = abi(name) else { return false };
    // A rel32 CALL delegates the actual IAT load to a JMP thunk. Only
    // the baseline supports that second lookup and its dynamic return tag.
    if let Some(start) = ret.checked_sub(5)
        && let Some(call) = decode(image, start)
        && call.is_call_near()
        && call.next_ip() == ret
    {
        return false;
    }
    // Preserve the baseline's counted-loop implementations. They amortize
    // validation across many calls and account for every iteration.
    if matches!(abi, Abi::Copy(_) | Abi::Section(_))
        && let Ok(bytes) = image.code(ret)
    {
        let mut d = Decoder::with_ip(64, bytes, ret, DecoderOptions::NONE);
        if matches!(abi, Abi::Section(false)) {
            // The section loop also depends on its first CALL staying linked:
            // update [mem],reg; mov rcx,lock; call leave; inc; cmp; jne.
            let update = d.decode();
            if update.op0_kind() != OpKind::Memory
                || d.decode().mnemonic() != Mnemonic::Mov
                || d.decode().mnemonic() != Mnemonic::Call
            {
                return true;
            }
        }
        if d.decode().mnemonic() == Mnemonic::Inc
            && d.decode().mnemonic() == Mnemonic::Cmp
            && d.decode().mnemonic() == Mnemonic::Jne
        {
            return false;
        }
    }
    true
}

#[derive(Clone, Copy)]
struct Call {
    ip: u64,
    ret: u64,
    target: u64,
    handler: Handler,
    abi: Abi,
    size: Option<u32>,
    unbounded: bool,
}

fn lookup<'a>(image: &'a Image, cpu: &Cpu, e: &Emit) -> Option<(u64, u64, &'a Rc<str>)> {
    let last = e.exits.last()?;
    let ExitKind::Call { target: None, ret } = last.kind else {
        return None;
    };
    let call = decode(image, last.ip)?;
    let target = match call.op0_kind() {
        OpKind::Register if call.op0_register().is_gpr64() => {
            let reg = call.op0_register();
            // A nearby MOV may set up the register inside this same block.
            // The emitted guard still uses the actual value at the CALL.
            if let Some(p) = last.ip.checked_sub(7)
                && let Some(mov) = decode(image, p)
                && mov.mnemonic() == Mnemonic::Mov
                && mov.op0_register() == reg
                && mov.is_ip_rel_memory_operand()
                && mov.next_ip() == last.ip
            {
                image.read64(mov.ip_rel_memory_address()).ok()?
            } else {
                cpu.gpr[reg.number()]
            }
        }
        OpKind::Memory => {
            let address = call.virtual_address(0, 0, |reg, _, _| {
                if reg.is_segment_register() {
                    Some(cpu.segment_base(reg))
                } else if reg.is_gpr() {
                    Some(cpu.gpr[reg.full_register().number()])
                } else {
                    None
                }
            })?;
            image.read64(address).ok()?
        }
        _ => return None,
    };
    (target >= IMPORTS).then_some((target, ret, image.imports.get(&target)?))
}

pub(super) fn prefer_baseline(image: &Image, cpu: &Cpu, e: &Emit) -> bool {
    lookup(image, cpu, e)
        .is_some_and(|(_, ret, name)| fast::resolve(name).is_some() && !promote(image, ret, name))
}

// Look for a recent MOV R8[D],imm. This is only a specialization candidate:
// the actual size in x19 is always checked, even for a straight-line caller.
fn size_hint(image: &Image, ip: u64) -> Option<u32> {
    for distance in 6..=32 {
        let Some(p) = ip.checked_sub(distance) else {
            break;
        };
        let Some(mov) = decode(image, p) else {
            continue;
        };
        if mov.mnemonic() == Mnemonic::Mov
            && matches!(mov.op0_register(), Register::R8D | Register::R8)
            && mov.next_ip() <= ip
            && let Ok(n @ 0..=64) = mov.try_immediate(1)
        {
            return Some(n as u32);
        }
    }
    None
}

thread_local! {
    #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
    static CALL: Cell<Option<Call>> = const { Cell::new(None) };
}

pub(super) fn with_call<T>(
    bindings: &mut Bindings,
    image: &Image,
    cpu: &Cpu,
    e: &Emit,
    publish: impl FnOnce() -> T,
) -> T {
    let call = lookup(image, cpu, e).and_then(|(target, ret, name)| {
        if bindings.redirected(target) {
            return None;
        }
        let handler = fast::resolve(name)?;
        let abi = abi(name)?;
        let ip = e.exits.last()?.ip;
        let size = if matches!(abi, Abi::Copy(_) | Abi::HeapAlloc) {
            size_hint(image, ip)
        } else {
            None
        };
        bindings.names.insert(target, name.clone());
        Some(Call {
            ip,
            ret,
            target,
            handler,
            abi,
            size,
            unbounded: e.unbounded,
        })
    });
    let old = CALL.replace(call);
    let result = publish();
    CALL.set(old);
    result
}

struct Code<'a> {
    words: &'a mut Vec<u32>,
    misses: Vec<usize>,
}

const FAST: usize = offset_of!(Cpu, fast);
pub(super) const LAZY: usize = offset_of!(Cpu, jit) + offset_of!(jit::Flight, saved_vectors);

// The entry stub saves host d8..d15, FPCR and FPSR exactly once. Use
// x17 as the return address since x30 holds the dispatch counter. The
// stub preserves NZCV and x0..x3, including pending import arguments.
pub(super) fn ensure_fp(words: &mut Vec<u32>) {
    words.extend([
        0xf9405bf0, // ldr x16,[sp,#176]
        0xb4000070, // cbz x16,ready
        0x10000051, // adr x17,ready
        0xd61f0200, // br x16
    ]);
}

// A C call clobbers v16..v31, even when its handler only takes integers.
// Save the guest halves once per chain of scalar calls. A nonzero marker
// makes Cpu.ymm authoritative until the next vector block or final exit.
fn vectors(words: &mut Vec<u32>, restore: bool) {
    words.push(0xf9400002 | LAZY_SLOT); // ldr x2,[x28,#saved_vectors]
    let skip = words.len();
    words.push(if restore { 0xb4000002 } else { 0xb5000002 });
    if restore {
        ensure_fp(words);
    }
    move_vectors(words, restore);
    words[skip] |= ((words.len() - skip) as u32) << 5;
}

const LAZY_SLOT: u32 = ((LAZY as u32 / 8) << 10) | (28 << 5);
// ensure_fp, sixteen registers, the marker and a branch.
const LOAD: usize = 4 + 16 + 1 + 1;

fn move_vectors(words: &mut Vec<u32>, restore: bool) {
    for i in 0..16 {
        let q = offset_of!(Cpu, ymm) as u32 / 16 + i * 2;
        let op = if restore { 0x3dc00000 } else { 0x3d800000 };
        words.push(op | (q << 10) | (28 << 5) | (16 + i));
    }
    // x28 is always nonzero inside a flight.
    words.push(0xf9000000 | LAZY_SLOT | if restore { 31 } else { 28 });
}

fn uses_vectors(e: &Emit) -> bool {
    if e.x87_only {
        return false;
    }
    // Conservatively include every A64 SIMD/FP instruction and every
    // load/store with V=1, including temporaries used by integer lowering.
    e.words
        .iter()
        .any(|w| matches!((w >> 25) & 15, 6 | 7 | 14 | 15))
}

pub(super) fn ensure_vectors(words: &mut Vec<u32>, e: &Emit) {
    if e.x87_only {
        // It finds out by itself whether FPCR is right.
    } else if uses_vectors(e) {
        vectors(words, true);
    } else if e.words.iter().any(|w| w & !0x20_003f == 0xd51b4400) {
        // MRS/MSR FPCR or FPSR, including LDMXCSR without any SIMD.
        ensure_fp(words);
    }
}

/// The load of the vectors for a block that needs them, to be kept away from
/// its hot words. Only the first such block after a host call runs it.
/// Returns where it starts.
pub(super) fn load_vectors(words: &mut Vec<u32>, e: &Emit) -> Option<usize> {
    if !uses_vectors(e) {
        return None;
    }
    let start = words.len();
    ensure_fp(words);
    move_vectors(words, true);
    words.push(0x14000000); // b body, see test_vectors
    Some(start)
}

/// What the block itself runs, right before its body.
pub(super) fn test_vectors(words: &mut Vec<u32>, load: usize) {
    words.push(0xf9400002 | LAZY_SLOT); // ldr x2,[x28,#saved_vectors]
    let back = (load as i64 - words.len() as i64) as u32;
    words.push(0xb5000002 | (back & 0x7ffff) << 5); // cbnz x2,load
    let end = load + LOAD - 1;
    debug_assert_eq!(words[end], 0x14000000);
    words[end] |= (words.len() - end) as u32;
}

const CALLS: usize = offset_of!(Cpu, jit) + offset_of!(jit::Flight, calls);

impl Call {
    // x30 is the link register for BLR. Use its authoritative Cpu slot
    // across a host call, matching the mode selected by abi::enter.
    fn counter(self) -> u32 {
        let offset = if self.unbounded {
            CALLS
        } else {
            offset_of!(Cpu, remaining)
        };
        (offset as u32 / 8) << 10
    }
}

impl Code<'_> {
    fn miss(&mut self, op: u32) {
        self.misses.push(self.words.len());
        self.words.push(op);
    }

    fn load(&mut self, dst: u32, offset: usize) {
        debug_assert!(offset.is_multiple_of(8));
        self.words
            .push(0xf9400380 | (offset as u32 / 8) << 10 | dst);
    }

    fn imm(&mut self, reg: u32, n: u64) {
        let mut tmp = Emit {
            words: std::mem::take(self.words),
            ..Emit::default()
        };
        tmp.imm(reg, n);
        *self.words = tmp.words;
    }

    fn tls(&mut self, call: Call) {
        // TlsGetValue clears LastError even when the current value is null.
        // Reuse both validated addresses but always reload the current value.
        let cold = self.misses.len();
        const TLS: usize = offset_of!(Cpu, jit) + offset_of!(jit::Flight, tls);
        const _: () = assert!(jit::TLS == 4 && size_of::<[usize; 4]>() == 32 && TLS < 4096);
        self.words.extend([
            0x91000380 | (TLS as u32) << 10 | 5, // add x5,x28,#tls
            0x92400526,                          // and x6,x9,#3
            0x8b0614a5,                          // add x5,x5,x6,lsl #5
            0xa9400ca2,                          // ldp x2,x3,[x5]
            0xa94118a4,                          // ldp x4,x6,[x5,#16]
            0x4a090042,                          // eor w2,w2,w9
        ]);
        self.miss(0x35000002); // cbnz w2,handler
        self.miss(0xb4000003); // cbz x3,handler
        // Another thread may have released this index.
        self.words.extend([
            0xc8dffcc6, // ldar x6,[x6]
            0x9ac924c6, // lsr x6,x6,x9
        ]);
        self.miss(0x36000006); // tbz w6,#0,handler
        self.words.extend([
            0xb900009f, // str wzr,[x4]
            0xf9400068, // ldr x8,[x3]
        ]);
        self.fallback(cold, call);
    }

    fn counter(&mut self, call: Call) {
        let qpc = offset_of!(Cpu, jit) + offset_of!(jit::Flight, qpc);
        let cold = self.misses.len();
        self.load(2, qpc);
        self.load(3, qpc + 8);
        self.words.push(0xca090042); // eor x2,x2,x9
        self.miss(0xb5000002);
        self.miss(0xb4000003); // cbz x3,handler
        // No guest memory access or call can decline past this point.
        // As on Win64 only the nonvolatile registers and result are live.
        vectors(self.words, false);
        let counter = call.counter();
        self.words.push(0xf900039e | counter);
        ensure_fp(self.words);
        self.imm(16, jit::elapsed as *const () as u64);
        self.words.extend([
            0xaa0303e0, // mov x0,x3
            0xd63f0200, // blr x16
            0xf940039e | counter,
        ]);
        self.load(9, qpc);
        self.words.extend([
            0xf8296b60, // str x0,[x27,x9]
            0xd2800028, // mov x8,#1
        ]);
        // Never expose host temporaries to a caller that inspects volatile
        // registers. Keep RCX as the output address and clear the rest.
        for reg in [10, 19, 20, 21, 22, 29] {
            self.words.push(0xaa1f03e0 | reg);
        }
        self.fallback(cold, call);
    }

    // Only misses recorded by the inline operation retry the handler.
    // Earlier guards and a handler decline must replay the pushed CALL.
    fn fallback(&mut self, cold: usize, call: Call) {
        let done = self.words.len();
        self.words.push(0x14000000);
        for at in self.misses.drain(cold..) {
            self.words[at] |= ((done + 1 - at) as u32) << 5;
        }
        self.invoke(call);
        self.words[done] |= (self.words.len() - done) as u32;
    }

    fn invoke(&mut self, call: Call) {
        // The general handler can decline after inspecting its arguments.
        // Use Cpu itself as the replay frame. The same stores pass RCX,
        // RDX, R8 and R9 to the handler. It commits RAX only on success.
        // Logical x19..22 and x29 are caller-saved after publication.
        vectors(self.words, false);
        let counter = call.counter();
        self.words.extend([
            0xd53b4202, // mrs x2,nzcv
            0xa9002788, // stp x8,x9,[x28]
            0xf9000b8a, // str x10,[x28,#16]
            0xa9045393, // stp x19,x20,[x28,#64]
            0xa9055b95, // stp x21,x22,[x28,#80]
            0xa9087782, // stp x2,x29,[x28,#128]
        ]);
        self.words.push(0xf900039e | counter);
        ensure_fp(self.words);
        self.imm(16, call.handler as usize as u64);
        self.words.extend([
            0xaa1c03e0, // mov x0,x28
            0xd63f0200, // blr x16
            0xa9402788,
            0xf9400b8a,
            0xa9445393,
            0xa9455b95,
            0xa9487782,
            0xf940039e | counter,
            0xd51b4202, // msr nzcv,x2
        ]);
        let committed = self.words.len();
        self.words.push(0x34000000); // cbz w0,success
        self.imm(0, call.target);
        self.imm(1, call.ret);
        self.miss(0xb5000000); // nonzero import token
        self.words[committed] |= ((self.words.len() - committed) as u32) << 5;
    }
}

// Builder places one branch to the linked continuation after this sequence.
// Every miss skips that branch and uses the original call/prediction path.
pub(super) fn emit(words: &mut Vec<u32>, ip: u64, ret: u64) -> bool {
    let Some(call) = CALL.get().filter(|c| (c.ip, c.ret) == (ip, ret)) else {
        return false;
    };
    let mut code = Code {
        words,
        misses: Vec::new(),
    };
    // The token prefix is an ARM logical immediate. A small table offset
    // then needs just one SUB, with the full 64-bit comparison still live.
    const _: () = assert!(IMPORTS == 0xffff_0000_0000_0000);
    let offset = call.target - IMPORTS;
    if offset <= 4095 {
        code.words.push(0xd2503c02); // eor x2,x0,#0xffff000000000000
        if offset != 0 {
            code.words.push(0xd1000042 | (offset as u32) << 10);
        }
    } else {
        code.imm(2, call.target);
        code.words.push(0xca020002); // eor x2,x0,x2
    }
    code.miss(0xb5000002);
    if !call.unbounded {
        code.miss(0xb400001e); // cbz x30,normal
    }
    code.load(2, FAST + offset_of!(Context, kernel));
    code.miss(0xb4000002);
    // Fast imports run only in a serial flight. Synchronize their native
    // reads and writes with translated code at both sides of the boundary.
    let ordered =
        crate::tso::order_bulk() || crate::tso::mode() != 0 && !matches!(call.abi, Abi::Copy(_));
    if ordered {
        code.words.push(0xd5033bbf);
    }
    match (call.abi, call.size) {
        (Abi::ThreadId, _) => code
            .words
            .push(0xb9400388 | (((FAST + offset_of!(Context, tid)) as u32 / 4) << 10)),
        (Abi::HeapAlloc, Some(n)) if n != 0 && n.is_multiple_of(16) => code.heap(call, true),
        (Abi::HeapFree, _) => code.heap(call, false),
        (Abi::Counter, _) => code.counter(call),
        (Abi::Tls, _) => code.tls(call),
        (Abi::Section(release), _) => code.section(call, release),
        (Abi::Copy(fill), Some(n)) => code.transfer(fill, n),
        _ => code.invoke(call),
    }
    if ordered {
        code.words.push(0xd5033bbf);
    }
    code.words.push(0x9100218c); // add x12,x12,#8
    if call.unbounded {
        code.words.push(0x910007de); // add x30,x30,#1
    } else {
        code.words.push(0xd10007de); // sub x30,x30,#1
        code.load(2, CALLS);
        code.words.extend([
            0x91000442, // add x2,x2,#1
            0xf9000382 | ((CALLS as u32 / 8) << 10),
        ]);
    }
    let miss = code.words.len() + 1;
    for at in code.misses {
        code.words[at] |= ((miss - at) as u32) << 5;
    }
    true
}

#[cfg(test)]
mod tests;
