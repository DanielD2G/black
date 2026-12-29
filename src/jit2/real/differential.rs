//! BLACK_REAL_SEED (hex) selects the run. BLACK_REAL_CASE=sha256:rva
//! replays one entry unchanged, independent of corpus order. BLACK_REAL_LIMIT
//! defaults to 32 (maximum 256). BLACK_REAL_RETRY_SEED (hex) retries bounds
//! and limit once. results.tsv is the first run, retries.tsv the second.
//! Only the last outcome of each distinct (module hash, RVA) counts as an exit.
use super::{
    sandbox::{Random, Sandbox},
    *,
};
use crate::{
    arm,
    jit2::{self, ExitKind},
    native::Cpu,
};
use iced_x86::{
    Decoder, DecoderOptions, FlowControl as Flow, Instruction, InstructionInfoFactory,
    Mnemonic as M, Register, RflagsBits as F,
};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

const LIMIT: usize = 32;
fn cl_shift(i: &Instruction) -> bool {
    match i.mnemonic() {
        M::Shl | M::Sal | M::Shr | M::Sar | M::Rcl | M::Rcr | M::Rol | M::Ror => {
            i.op1_register() == Register::CL
        }
        M::Shld | M::Shrd => i.op2_register() == Register::CL,
        _ => false,
    }
}

fn undefined_after(undef: u32, i: &Instruction, cl: u8) -> u32 {
    let next = (undef & !i.rflags_modified()) | i.rflags_undefined();
    if !cl_shift(i) {
        return next;
    }
    // iced resolves immediate counts, but cannot know the effective CL.
    let bytes = if i.op0_register().is_gpr() {
        i.op0_register().size()
    } else {
        i.memory_size().size()
    };
    let mut count = cl & if bytes == 8 { 63 } else { 31 };
    if matches!(i.mnemonic(), M::Rcl | M::Rcr) && bytes < 4 {
        count %= (8 * bytes + 1) as u8;
    }
    match count {
        0 => undef,
        1 => next & !F::OF,
        _ => next,
    }
}

fn mask(undef: u32) -> u64 {
    let mut mask = !0;
    for (flag, bit) in [
        (F::CF, 0),
        (F::PF, 2),
        (F::AF, 4),
        (F::ZF, 6),
        (F::SF, 7),
        (F::OF, 11),
    ] {
        if undef & flag != 0 {
            mask &= !(1 << bit)
        }
    }
    mask
}

fn mismatch(a: &Cpu, b: &Cpu, flags: u64) -> Option<String> {
    for (i, (x, y)) in a.gpr.iter().zip(&b.gpr).enumerate() {
        if x != y {
            return Some(format!("gpr{i}={x:x}/{y:x}"));
        }
    }
    for (i, (x, y)) in a.ymm.iter().zip(&b.ymm).enumerate() {
        if x != y {
            return Some(format!("ymm{i}={x:x?}/{y:x?}"));
        }
    }
    if (a.flags() ^ b.flags()) & flags != 0 {
        return Some(format!(
            "flags={:x}/{:x} mask={flags:x}",
            a.flags(),
            b.flags()
        ));
    }
    macro_rules! compare {
        ($($f:ident),+) => {
            $(if a.$f != b.$f {
                return Some(format!("{}={:x?}/{:x?}", stringify!($f), a.$f, b.$f));
            })+
        };
    }
    compare!(mxcsr, x87_control, x87, gs, fs, selectors);
    None
}

fn trap_difference(a: &Cpu, b: &Cpu) -> Option<String> {
    if a.trap != b.trap {
        return Some(format!("trap={:x}/{:x}", a.trap, b.trap));
    }
    if a.trap != 0
        && (a.fault, a.fault_address, a.fault_write, a.completed)
            != (b.fault, b.fault_address, b.fault_write, b.completed)
    {
        return Some("fault metadata".into());
    }
    None
}
#[derive(Debug, Default)]
struct Report {
    attempted: usize,
    states: usize,
    compared: usize,
    exits: usize,
    retried: BTreeMap<&'static str, usize>,
    blocks: usize,
    instructions: usize,
    end: BTreeMap<&'static str, usize>,
    n1_compile_publish: Duration,
    n2_compile: Duration,
    n2_publish: Duration,
    n1_run: Duration,
    n2_run: Duration,
}
struct Case {
    ip: u64,
    steps: usize,
    detail: String,
    limit: usize,
}
impl Case {
    fn run(&mut self, m: &Module, s: &mut Sandbox, seed: u64, t: &mut Report) -> &'static str {
        let mut random = Random(seed);
        let mut a = s.reset(&mut random);
        let mut b = a.clone();
        let mut factory = InstructionInfoFactory::new();
        let mut undef = 0;
        while self.steps < self.limit {
            let ip = self.ip;
            let Some(code) = m.code(ip) else {
                return "outside";
            };
            let mut regs = a.gpr.map(Some);
            let cl = a.gpr[1] as u8;
            let mut ops = Vec::new();
            let mut stop = None;
            for i in Decoder::with_ip(64, code, ip, DecoderOptions::NONE)
                .into_iter()
                // Keep the original per-publication bound even on long paths.
                .take((self.limit - self.steps).min(LIMIT))
            {
                // Re-read CL from the compared state if a preceding
                // instruction in this block could have changed it.
                if cl_shift(&i) && regs[1].is_none() {
                    break;
                }
                if let Err(reason) = s.check(&mut factory, &i, &mut regs, &a, &mut random) {
                    stop = Some(reason);
                    break;
                }
                ops.push(i);
                if i.flow_control() != Flow::Next {
                    break;
                }
            }
            let Some(last) = ops.last() else {
                return stop.unwrap_or("outside");
            };
            let len = (last.next_ip() - ip) as usize;
            let start = Instant::now();
            let one = arm::compile(ip, &code[..len], false, None)
                .and_then(|batch| batch.publish_one(&mut s.pages));
            t.n1_compile_publish += start.elapsed();
            let Ok(block) = one else {
                self.detail = format!("{:?}", ops[0].code());
                return "n1_gap";
            };
            let count = block.count as usize;
            assert!(count > 0 && count <= ops.len());
            assert_eq!(block.bytes.len(), (ops[count - 1].next_ip() - ip) as usize);
            let start = Instant::now();
            let two = jit2::compile(
                ip,
                |p| {
                    let off = p.checked_sub(ip)? as usize;
                    (off < block.bytes.len() && ops[..count].iter().any(|i| i.ip() == p))
                        .then(|| block.bytes[off..].to_vec())
                },
                |_, _| false,
            );
            t.n2_compile += start.elapsed();
            let Some(e) = two else {
                self.detail = format!("{:?}", ops[0].code());
                return "n2_gap";
            };
            if e.count != count {
                let cut = &ops[e.count];
                self.detail = format!(
                    "prefix={}/{count} at={:x} {:?}",
                    e.count,
                    cut.ip(),
                    cut.code()
                );
                return "n2_short";
            }
            let start = Instant::now();
            let published = jit2::flow::publish_once(&e);
            t.n2_publish += start.elapsed();
            a.remaining = 1;
            b.remaining = 1;
            let start = Instant::now();
            let x = block.code.run(&mut a, &mut s.a, &s.table);
            t.n1_run += start.elapsed();
            let start = Instant::now();
            // SAFETY: check() proved each access within private data. Both
            // translations are detached, without successors or import bindings.
            let y = unsafe { published.run(&mut b, s.b.jit_base()) };
            t.n2_run += start.elapsed();
            t.blocks += 1;
            if x != y && e.exits.iter().any(|exit| exit.kind == ExitKind::Bail(y)) {
                self.detail = format!("retry={y:x}");
                return "n2_bail";
            }
            // N1 reports #DE (or requests wide division); N2 leaves at
            // the DIV guard. Compare the pre-DIV state *before* replay,
            // including the flags that DIV itself would leave undefined.
            let retry = a.trap != 0
                && b.trap == 0
                && x == y
                && (a.trap == 2 || a.trap & !31 == arm::division::WIDE_DIV)
                && ops.get(a.completed as usize).is_some_and(|i| {
                    i.ip() == x
                        && matches!(
                            i.mnemonic(),
                            iced_x86::Mnemonic::Div | iced_x86::Mnemonic::Idiv
                        )
                })
                && e.exits
                    .iter()
                    .any(|exit| exit.kind == ExitKind::Bail(y) && exit.completed == a.completed);
            let done = if retry { a.completed as usize } else { count };
            for i in &ops[..done] {
                undef = undefined_after(undef, i, cl);
            }
            let diff = if x != y {
                Some(format!("ip={x:x}/{y:x}"))
            } else {
                mismatch(&a, &b, mask(undef)).or_else(|| s.difference())
            };
            if let Some(reason) = diff {
                self.detail = format!("{reason} bytes={:02x?}", block.bytes);
                return "mismatch";
            }
            if retry {
                let div = &m.code(x).unwrap()[..ops[done].len()];
                let one = arm::compile(x, div, false, None)
                    .unwrap()
                    .publish_one(&mut s.pages)
                    .unwrap();
                b.remaining = 1;
                let after = one.code.run(&mut b, &mut s.b, &s.table);
                if after != x
                    || b.completed != 0
                    || mismatch(&a, &b, mask(undef))
                        .or_else(|| s.difference())
                        .is_some()
                {
                    self.detail = format!("DIV retry at {x:x}");
                    return "mismatch";
                }
                // N1 counts relative to its block, replay relative to DIV.
                b.completed += done as u64;
            }
            if let Some(reason) = trap_difference(&a, &b) {
                self.detail = format!("{reason} bytes={:02x?}", block.bytes);
                return "mismatch";
            }
            self.ip = x;
            self.steps += done;
            t.instructions += done;
            if retry {
                return "div_retry";
            }
            if a.trap != 0 {
                return "trap";
            }
            match ops[count - 1].flow_control() {
                Flow::Call | Flow::IndirectCall => return "call",
                Flow::Return => return "return",
                Flow::IndirectBranch => return "indirect",
                _ => (),
            }
        }
        "limit"
    }
}

#[test]
#[ignore = "private x64 corpus"]
fn fuzz() {
    let root_seed = std::env::var("BLACK_REAL_SEED")
        .map(|v| u64::from_str_radix(&v, 16).unwrap())
        .unwrap_or(0x4234_93af_719c_1ea2);
    let only = std::env::var("BLACK_REAL_CASE").ok();
    let limit = std::env::var("BLACK_REAL_LIMIT")
        .map(|v| v.parse::<usize>().unwrap())
        .unwrap_or(LIMIT);
    assert!((1..=256).contains(&limit));
    let retry_seed = std::env::var("BLACK_REAL_RETRY_SEED")
        .ok()
        .map(|v| u64::from_str_radix(&v, 16).unwrap());
    assert_ne!(retry_seed, Some(root_seed));
    let mut retries = retry_seed.map(|_| {
        output(if only.is_some() {
            "replay-retry.tsv"
        } else {
            "retries.tsv"
        })
    });
    let mut out = output(if only.is_some() {
        "replay.tsv"
    } else {
        "results.tsv"
    });
    let start = Instant::now();
    let mut sandbox = Sandbox::new();
    let mut t = Report::default();
    eprintln!("seed={root_seed:016x} limit={limit} retry_seed={retry_seed:x?}");
    corpus(|m| {
        let key = u64::from_str_radix(&m.id[..16], 16).unwrap();
        for &ip in &m.functions {
            let rva = ip - m.base;
            let id = format!("{}:{rva:x}", m.id);
            if only.as_ref().is_some_and(|filter| *filter != id) {
                continue;
            }
            t.attempted += 1;
            let mut compared = false;
            let mut run = |seed: u64, file: &mut BufWriter<fs::File>| {
                let seed = Random(seed ^ key ^ rva).next();
                let mut case = Case {
                    ip,
                    steps: 0,
                    detail: String::new(),
                    limit,
                };
                t.states += 1;
                let result = case.run(m, &mut sandbox, seed, &mut t);
                compared |= case.steps != 0 || result == "mismatch";
                writeln!(
                    file,
                    "{id}\t{seed:016x}\t{result}\t{}\t{:x}\t{}",
                    case.steps, case.ip, case.detail
                )
                .unwrap();
                result
            };
            let first = run(root_seed, &mut out);
            let result = if matches!(first, "bounds" | "limit")
                && let (Some(seed), Some(file)) = (retry_seed, &mut retries)
            {
                let result = run(seed, file);
                *t.retried.entry(first).or_default() += 1;
                result
            } else {
                first
            };
            t.compared += usize::from(compared);
            t.exits += usize::from(matches!(result, "call" | "return" | "indirect"));
            *t.end.entry(result).or_default() += 1;
            if t.attempted.is_multiple_of(25000) {
                eprintln!("progress {t:?} elapsed={:?}", start.elapsed());
                out.flush().unwrap()
            }
        }
        out.flush().unwrap();
        if let Some(file) = &mut retries {
            file.flush().unwrap()
        }
    });
    assert_eq!(t.attempted, t.end.values().sum::<usize>());
    assert_eq!(t.states, t.attempted + t.retried.values().sum::<usize>());
    eprintln!("total {t:?} elapsed={:?}", start.elapsed());
    if only.is_some() {
        assert_eq!(t.attempted, 1)
    } else if retry_seed.is_some() {
        assert!(t.exits >= 200_000)
    } else {
        assert!(t.exits + t.end.get("limit").copied().unwrap_or(0) >= 200_000)
    }
    assert_eq!(t.end.get("mismatch").copied().unwrap_or(0), 0);
}

#[test]
fn masked_zero_shift_preserves_defined_and_undefined_parity() {
    let mut decoder = Decoder::new(64, b"\x48\x0f\xaf\xc6\x48\xd3\xe8", DecoderOptions::NONE);
    let mul = decoder.decode();
    let shr = decoder.decode();
    let after_mul = undefined_after(0, &mul, 0);
    assert_ne!(after_mul & F::PF, 0);
    for cl in [0, 64, 128, 192] {
        assert_eq!(undefined_after(after_mul, &shr, cl), after_mul);
        assert_eq!(undefined_after(0, &shr, cl), 0);
    }
    assert_eq!(undefined_after(after_mul, &shr, 65) & (F::PF | F::OF), 0);
    assert_ne!(undefined_after(after_mul, &shr, 66) & F::OF, 0);
}

#[test]
fn detached_transfers_and_computed_memory_stay_bounded() {
    let mut s = Sandbox::new();
    for (code, result, count) in [
        (&b"\x53\x5b\xff\xd0\xcc"[..], "call", 3),
        (&b"\x48\x83\xc8\xff\x48\x89\x18"[..], "bounds", 1),
        (&b"\xeb\xfe"[..], "limit", LIMIT),
        (&b"\x31\xc9\xf7\xf1"[..], "div_retry", 1),
        // IMUL, MOV ECX,64, SHR RAX,CL, RET. The masked count is zero.
        (
            &b"\x48\x0f\xaf\xc6\xb9\x40\0\0\0\x48\xd3\xe8\xc3"[..],
            "return",
            4,
        ),
        (&b"\x48\x89\x11\x48\x8b\x01\xc3"[..], "return", 3),
    ] {
        let m = Module::read(String::new(), &crate::tests::pe(code));
        let mut c = Case {
            ip: m.base + 4096,
            limit: LIMIT,
            steps: 0,
            detail: String::new(),
        };
        let end = c.run(&m, &mut s, 42, &mut Report::default());
        assert_eq!((end, c.steps), (result, count), "{}", c.detail);
    }
}
