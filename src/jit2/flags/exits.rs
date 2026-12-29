//! What a side exit has to deliver is often more than the followed path reads:
//! all flags for unknown code, four of them for a caller. Decide for each Jcc
//! which flags its producer computes ahead of the branch. The exit builds the
//! others out of line, from registers which still hold what it needs.
use super::*;
use crate::jit2::{ir, sse};

const NZCV: u32 = F::CF | F::ZF | F::SF | F::OF;
const PA: u32 = F::PF | F::AF;
/// Instead of the live flags of a comparison: leave NZCV as FCMP sets them.
pub(in crate::jit2) const RAW: u32 = 1 << 31;

/// What is known about the operands after an FCMP.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::jit2) enum Order {
    Unknown,
    Ordered,
    Unordered,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum On {
    /// Guest flags, in their usual places.
    #[default]
    Flags,
    /// The value itself. Its producer set no flags.
    Zero,
    Bit(u32),
    Low,
    /// NZCV of an FCMP. Without a condition this exit is never taken.
    Compare(Option<u32>, Order),
}

// Side exits by what they look at, without and with flags to build.
#[cfg(test)]
thread_local! {
    #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
    pub(in crate::jit2) static SEEN: std::cell::Cell<[[u32; 2]; 6]> =
        const { std::cell::Cell::new([[0; 2]; 6]) };
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Check {
    on: On,
    /// Flags that the exit builds, from the instruction at `from`.
    late: u32,
    from: usize,
}

fn high(r: R) -> bool {
    matches!(r, R::AH | R::BH | R::CH | R::DH)
}

fn size(i: &Instruction) -> usize {
    match i.op0_kind() {
        OpKind::Memory => i.memory_size().size(),
        _ => i.op0_register().size(),
    }
}

/// Where the first operand of `i`, or its result, is after it ran.
fn value(i: &Instruction) -> u32 {
    let r = i.op0_register();
    if i.op0_kind() == OpKind::Memory || high(r) {
        0
    } else {
        gpr(r)
    }
}

/// Needs the final liveness, and the instructions as they will be selected.
pub(super) fn plan(nodes: &mut [Node]) {
    let x87 = nodes.iter().any(|n| {
        (iced_x86::Code::Fadd_m32fp..=iced_x86::Code::Fcomip_st0_sti).contains(&n.inst.code())
    });
    let mut last = None;
    for n in 0..nodes.len() {
        if nodes[n].skip {
            continue;
        }
        let i = &nodes[n].inst;
        if matches!(
            i.mnemonic(),
            M::Comiss | M::Comisd | M::Ucomiss | M::Ucomisd
        ) {
            compared(nodes, n);
        } else if i.is_jcc_short_or_near()
            && let Some(from) = last
            && matches!(nodes[n].check.on, On::Flags)
        {
            let (before, after) = nodes.split_at_mut(n);
            pair(&mut before[from], &mut after[0], from, x87);
        }
        last = Some(n);
    }
}

fn pair(p: &mut Node, j: &mut Node, from: usize, x87: bool) {
    let i = &p.inst;
    let m = i.mnemonic();
    let c = j.inst.condition_code();
    let (a, b) = (i.op0_register(), i.op1_register());
    let memory = i.op0_kind() == OpKind::Memory;
    if matches!(c, C::p | C::np) || i.has_lock_prefix() || !(memory || a.is_gpr()) {
        return;
    }
    let size = size(i);
    // Such an operand is in a scratch register, and x87 code between both
    // instructions may use it.
    let scratch = high(b) || i.op1_kind() == OpKind::Memory;
    let known = match m {
        M::Cmp | M::Test => !(x87 && (scratch || memory || high(a))),
        M::And | M::Or | M::Xor | M::Inc | M::Dec => !memory && size >= 4,
        M::Add | M::Sub => !memory && size >= 4 && a != b && !(x87 && scratch),
        M::Bt => {
            matches!(c, C::b | C::ae) && i.op1_kind() == OpKind::Immediate8 && !(x87 && memory)
        }
        _ => false,
    };
    if !known {
        return;
    }
    // The others are undefined after BT, and stay.
    let set = if m == M::Bt {
        F::CF
    } else {
        i.rflags_modified() & STATUS
    };
    let (path, side) = (j.path & set, j.side & set);
    let need = path | j.inst.rflags_read() & set;
    let constant = i.try_immediate(1).ok();
    let mask = u64::MAX >> (64 - 8 * size);
    let itself = match m {
        M::Test => i.op1_kind() == OpKind::Register && a == b,
        M::Cmp => constant == Some(0),
        M::Add | M::Sub => side == 0,
        _ => true,
    };
    let on = if path != 0 || m != M::Bt && !matches!(c, C::e | C::ne) {
        On::Flags
    } else if m == M::Bt {
        // From memory it is one byte.
        let n = i.immediate8() as u32 & (8 * size as u32 - 1);
        On::Bit(if memory { n & 7 } else { n })
    } else if m == M::Test
        && let Some(n) = constant
        && (n & mask).is_power_of_two()
    {
        On::Bit((n & mask).trailing_zeros() + if high(a) { 8 } else { 0 })
    } else if !itself || matches!(m, M::Cmp | M::Test) && size >= 4 && side != 0 && side & PA == 0 {
        // CMP with zero has every flag such an exit asks for.
        On::Flags
    } else if size >= 4 || memory {
        On::Zero
    } else if high(a) {
        On::Flags
    } else {
        On::Low
    };
    let (live, have) = if on == On::Flags {
        // What comes at no cost with the flags that are needed anyway.
        let all = need & F::CF != 0;
        let live = need
            | match m {
                M::Cmp if size < 4 && constant.is_some() && need & !(F::CF | F::ZF) == 0 => {
                    F::CF | F::ZF
                }
                M::Cmp | M::Sub => NZCV,
                M::Test if itself && size >= 4 => NZCV,
                M::Or | M::Xor => NZCV,
                _ if all => NZCV,
                _ if size >= 4 => NZCV & !F::CF,
                _ => 0,
            } & set;
        (p.live & live, live)
    } else {
        (0, 0)
    };
    let missing = side & !have;
    j.check = Check {
        on,
        // Building one flag of NZCV replaces them all.
        late: if missing & NZCV != 0 { side } else { missing },
        from,
    };
    p.live = live;
}

/// How to leave at `c`, and what an exit and the followed path know then.
fn decide(c: C, taken: bool, known: Order) -> Option<(Option<u32>, Order, Order)> {
    use Order::*;
    // x86 reads "unordered" as equal and less at once.
    let of = |c: C| {
        Some(match c {
            C::ae => (10, Ordered),
            C::b => (11, Unknown),
            C::a => (12, Ordered),
            C::be => (13, Unknown),
            C::p => (6, Unordered),
            C::np => (7, Ordered),
            _ => return None,
        })
    };
    let not = |c: C| match c {
        C::ae => C::b,
        C::b => C::ae,
        C::a => C::be,
        C::be => C::a,
        C::p => C::np,
        C::np => C::p,
        c => c,
    };
    let (leave, stay) = if taken { (not(c), c) } else { (c, not(c)) };
    match known {
        Unknown => {
            let (cc, out) = of(leave)?;
            Some((Some(cc), out, of(stay)?.1))
        }
        Ordered => {
            let cc = match c {
                C::p | C::np => return (stay == C::np).then_some((None, Ordered, Ordered)),
                C::e => 0,
                C::ne => 1,
                C::ae => 2,
                C::b => 3,
                C::a => 8,
                C::be => 9,
                _ => return None,
            };
            Some((Some(cc ^ u32::from(taken)), Ordered, Ordered))
        }
        Unordered => {
            let holds = match c {
                C::e | C::b | C::be | C::p => true,
                C::ne | C::ae | C::a | C::np => false,
                _ => return None,
            };
            (holds == taken).then_some((None, Unordered, Unordered))
        }
    }
}

// Two of three conditions differ between FCMP and COMISD, and the difference
// is only worth its instructions if somebody reads the flags as such. Follow
// the comparison to its last reader. Any other one needs the guest flags.
fn compared(nodes: &mut [Node], at: usize) {
    let mut known = Order::Unknown;
    let mut live = nodes[at].live & STATUS;
    let mut checks = Vec::new();
    for (n, node) in nodes.iter().enumerate().skip(at + 1) {
        if live == 0 {
            break;
        }
        if node.skip {
            continue;
        }
        let i = &node.inst;
        if i.is_jcc_short_or_near() {
            let Some((cc, out, stay)) = decide(i.condition_code(), node.taken, known) else {
                return;
            };
            let have = if out == Order::Ordered {
                F::ZF | F::CF | F::OF
            } else {
                0
            };
            let side = node.side & STATUS;
            checks.push((
                n,
                Check {
                    on: On::Compare(cc, out),
                    late: if side & !have == 0 { 0 } else { side },
                    from: at,
                },
            ));
            known = stay;
            live = node.path & STATUS;
            continue;
        }
        let modified = i.rflags_modified() & STATUS;
        if node.may_fault
            || i.flow_control() != Flow::Next
            || i.is_string_instruction()
            || i.rflags_read() & STATUS != 0
            || modified != 0 && (ir::conditional_flags(i) || live & !modified != 0)
        {
            return;
        }
        live &= !modified;
    }
    if live != 0 || checks.is_empty() {
        return;
    }
    nodes[at].live = RAW;
    for (n, check) in checks {
        nodes[n].check = check;
    }
}

/// Emit the Jcc at `e.count`.
pub(super) fn leave(e: &mut Emit, nodes: &[Node]) {
    let n = &nodes[e.count];
    let j = &n.inst;
    e.ip = j.ip();
    #[cfg(test)]
    e.steps(1);
    let Check { on, late, from } = n.check;
    #[cfg(test)]
    {
        let kind = match on {
            On::Flags => 0,
            On::Zero => 1,
            On::Bit(_) => 2,
            On::Low => 3,
            On::Compare(Some(_), _) => 4,
            On::Compare(None, _) => 5,
        };
        let mut seen = SEEN.get();
        seen[kind][usize::from(late != 0)] += 1;
        SEEN.set(seen);
    }
    let from = &nodes[from].inst;
    let c = j.condition_code();
    // Without flags: the exit is for a value other than zero, or a bit set.
    let nonzero = u32::from(matches!(c, C::ne | C::b) != n.taken);
    let mut op = match on {
        On::Zero => 0x34000000 | u32::from(size(from) == 8) << 31 | nonzero << 24 | value(from),
        On::Bit(bit) => {
            let r = if from.op0_kind() == OpKind::Memory {
                0
            } else {
                gpr(from.op0_register())
            };
            0x36000000 | nonzero << 24 | (bit & 32) << 26 | (bit & 31) << 19 | r
        }
        On::Low => {
            let bits = 8 * size(from) as u32;
            e.emit(0x7200001f | (bits - 1) << 10 | value(from) << 5); // tst w,#mask
            0x54000000 | nonzero
        }
        On::Compare(None, _) => return,
        On::Compare(Some(cc), _) => 0x54000000 | cc,
        On::Flags if matches!(c, C::p | C::np) => {
            e.parity();
            0x36000010 | u32::from((c == C::np) != n.taken) << 24
        }
        On::Flags => 0x54000000 | e.cond(c).unwrap() ^ u32::from(n.taken),
    };
    if op & 0x7e000000 == 0x36000000 {
        if e.far {
            // ubfx x16,x,#bit,#1; cbz or cbnz
            let bit = op >> 19 & 31 | op >> 26 & 32;
            e.emit(0xd3400010 | bit << 16 | bit << 10 | (op & 31) << 5);
            op = 0x34000010 | op & 1 << 24;
        }
        e.near = !e.far;
    }
    let mut words = Vec::new();
    if late != 0 {
        let (start, stack) = (e.words.len(), e.host_stack);
        if let On::Compare(_, order) = on {
            sse::flags(e, order, late);
        } else {
            int::rebuild(e, from, late);
        }
        words = e.words.split_off(start);
        e.host_stack = stack;
    }
    let to = if n.taken {
        j.next_ip()
    } else {
        j.near_branch_target()
    };
    e.exit_on(op, ExitKind::Direct(to), &words);
}
