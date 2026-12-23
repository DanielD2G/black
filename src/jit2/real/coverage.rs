//! Static reachability independent of tier-two selection. Bound fetch to a
//! single basic block so Emit::count maps exactly to decoded source IPs,
//! including elided instructions and fusions but excluding lookahead.
use super::*;
use crate::jit2::{compiler, service, stats};
use iced_x86::{Decoder, DecoderOptions, FlowControl as Flow, Instruction, OpKind};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

#[derive(Default, Debug)]
struct Totals {
    decoded: usize,
    emitted: usize,
    service_exits: usize,
    x64_bytes: usize,
    covered_bytes: usize,
    arm_bytes: usize,
    regions: usize,
    invalid: usize,
    indirect: usize,
    outside: usize,
    compile: Duration,
}

fn block(
    m: &Module,
    mut ops: &[Instruction],
    t: &mut Totals,
    cuts: &mut impl Write,
    gaps: &mut HashMap<iced_x86::Code, usize>,
) {
    while let Some(head) = ops.first() {
        let ip = head.ip();
        let end = ops.last().unwrap().next_ip();
        let begin = Instant::now();
        let result = compiler::translate(ip, Default::default(), |p| {
            // A direct edge can enter a different x86 stream in the
            // middle of an instruction. That target has its own CFG job.
            if !(ip..end).contains(&p) || !ops.iter().any(|i| i.ip() == p) {
                return None;
            }
            Some(&m.bytes[(p - m.base) as usize..(end - m.base) as usize])
        });
        t.compile += begin.elapsed();
        if let Some(e) = result.emit {
            assert!(
                (1..=ops.len()).contains(&e.count),
                "ip={ip:x} emitted={} ops={ops:?}",
                e.count
            );
            t.regions += 1;
            t.emitted += e.count;
            // Synchronous exits (including INT3) have an emitted body,
            // but their effect is implemented by the dispatcher.
            t.service_exits += usize::from(service::terminal(&ops[e.count - 1]));
            t.arm_bytes += e.words.len() * 4;
            t.covered_bytes += (ops[e.count - 1].next_ip() - ip) as usize;
            ops = &ops[e.count..];
        } else {
            *gaps.entry(head.code()).or_default() += 1;
            cut(m, head, cuts);
            ops = &ops[1..];
        }
    }
}
fn cut(m: &Module, i: &Instruction, cuts: &mut impl Write) {
    let bytes = &m.code(i.ip()).unwrap()[..i.len()];
    writeln!(
        cuts,
        "{}\t{:x}\t{:?}\t{:02x?}\t{i}",
        m.id,
        i.ip() - m.base,
        i.code(),
        bytes
    )
    .unwrap();
}

fn walk(m: &Module, cuts: &mut impl Write) -> Totals {
    let mut t = Totals::default();
    let mut gaps = HashMap::new();
    let mut seen = vec![false; m.bytes.len()];
    let mut queue = m.roots.clone();
    let mut ops = Vec::with_capacity(128);
    while let Some(ip) = queue.pop() {
        let Some(bytes) = m.code(ip) else {
            t.outside += 1;
            continue;
        };
        ops.clear();
        let mut decoder = Decoder::with_ip(64, bytes, ip, DecoderOptions::NONE);
        while decoder.can_decode() {
            let pos = (decoder.ip() - m.base) as usize;
            if std::mem::replace(&mut seen[pos], true) {
                break;
            }
            let i = decoder.decode();
            if i.is_invalid() {
                cut(m, &i, cuts);
                t.invalid += 1;
                break;
            }
            t.decoded += 1;
            t.x64_bytes += i.len();
            ops.push(i);
            let flow = i.flow_control();
            if matches!(
                flow,
                Flow::ConditionalBranch | Flow::UnconditionalBranch | Flow::Call
            ) && matches!(
                i.op0_kind(),
                OpKind::NearBranch64 | OpKind::NearBranch32 | OpKind::NearBranch16
            ) {
                queue.push(i.near_branch_target());
            }
            if matches!(flow, Flow::IndirectBranch | Flow::IndirectCall) {
                t.indirect += 1
            }
            if flow != Flow::Next || ops.len() == 128 {
                if matches!(
                    flow,
                    Flow::Next | Flow::ConditionalBranch | Flow::Call | Flow::IndirectCall
                ) {
                    queue.push(i.next_ip());
                }
                break;
            }
        }
        block(m, &ops, &mut t, cuts, &mut gaps);
    }
    let mut top: Vec<_> = gaps.into_iter().collect();
    top.sort_by_key(|&(code, n)| (std::cmp::Reverse(n), code));
    eprintln!("cuts={} {top:?}", t.decoded - t.emitted);
    t
}

#[test]
#[ignore = "private x64 corpus"]
fn compile_all() {
    let mut cuts = output("cuts.tsv");
    corpus(|m| {
        let start = Instant::now();
        let totals = stats::startup(|| walk(m, &mut cuts));
        cuts.flush().unwrap();
        eprintln!("{} {totals:?} elapsed={:?}", m.id, start.elapsed());
    });
}

#[test]
fn follows_call_and_both_arms_once_even_with_chained_unwind() {
    // JZ target, CALL leaf, RET, target: JMP leaf, leaf: RET.
    let mut pe = crate::tests::pe(&[0x74, 6, 0xe8, 3, 0, 0, 0, 0xc3, 0xeb, 0, 0xc3]);
    pe[0x98 + 136..0x98 + 140].copy_from_slice(&0x1100u32.to_le_bytes());
    pe[0x98 + 140..0x98 + 144].copy_from_slice(&24u32.to_le_bytes());
    for (i, n) in [0x1000u32, 0x1008, 0x1140, 0x1008, 0x100a, 0x1144]
        .iter()
        .enumerate()
    {
        pe[0x300 + 4 * i..0x304 + 4 * i].copy_from_slice(&n.to_le_bytes());
    }
    pe[0x340] = 1;
    pe[0x344] = 0x21;
    let m = Module::read(String::new(), &pe);
    assert_eq!(m.roots.len(), 2);
    assert_eq!(m.functions, [m.base + 0x1000]);
    let mut cuts = Vec::new();
    let t = walk(&m, &mut cuts);
    assert_eq!(
        (t.decoded, t.emitted, t.x64_bytes, t.covered_bytes),
        (5, 5, 11, 11)
    );
    assert!(cuts.is_empty());
}
