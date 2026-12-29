//! Flag lifetime across region exits. Almost every ALU result overwrites the
//! status flags of the previous one, but a region only sees its own path.
//! Look a few instructions past each exit before materializing PF and AF,
//! which AArch64 does not compute.
//!
//! The Win64 ABI leaves flags undefined across CALL and RET. Only PF and AF
//! are dropped there: the other four are nearly free, and some hand-written
//! code returns a predicate in them. A guest handler may observe stale status
//! bits in a faulting CONTEXT when the resumed path overwrites them anyway.
use super::*;
use crate::jit2::{ir, service};
use crate::wow::Decoder;
use iced_x86::DecoderOptions;

const PA: u32 = F::PF | F::AF;
// Enough to cross a few branches to the next ALU operation.
const FUEL: u32 = 24;

#[cfg(test)]
thread_local! {
    #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
    pub(in crate::jit2) static PRUNE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// BLACK_N2_FLAGS=0 materializes the complete state at every region exit.
pub(in crate::jit2) fn enabled() -> bool {
    #[cfg(test)]
    return PRUNE.get();
    #[cfg(not(test))]
    {
        static ENABLED: std::sync::LazyLock<bool> =
            std::sync::LazyLock::new(|| std::env::var("BLACK_N2_FLAGS").as_deref() != Ok("0"));
        *ENABLED && crate::jit2::parallel()
    }
}

/// Subset of `want` that some path from `ip` may observe. Unknown code and an
/// exhausted search observe everything.
fn demand<B: AsRef<[u8]>>(
    mut ip: u64,
    mut want: u32,
    fuel: &mut u32,
    fetch: &mut impl FnMut(u64) -> Option<B>,
) -> u32 {
    let mut seen = 0;
    while want != 0 {
        if *fuel == 0 {
            return seen | want;
        }
        *fuel -= 1;
        let Some(bytes) = fetch(ip) else {
            return seen | want;
        };
        let i = Decoder::with_ip(64, bytes.as_ref(), ip, DecoderOptions::NONE).decode();
        if i.is_invalid() || service::terminal(&i) {
            return seen | want;
        }
        seen |= want & i.rflags_read();
        want &= !i.rflags_read();
        ip = i.next_ip();
        match i.flow_control() {
            Flow::Next => {
                if !ir::conditional_flags(&i) {
                    want &= !i.rflags_modified();
                }
            }
            Flow::UnconditionalBranch => ip = i.near_branch_target(),
            Flow::ConditionalBranch => {
                let side = demand(i.near_branch_target(), want, fuel, fetch);
                seen |= side;
                want &= !side;
            }
            Flow::Call | Flow::IndirectCall | Flow::Return | Flow::IndirectBranch => {
                return seen | want & !PA;
            }
            _ => return seen | want,
        }
    }
    seen
}

/// Narrow the liveness computed by ir::analyze once the region is final.
pub(in crate::jit2) fn prune<B: AsRef<[u8]>>(
    region: &mut Region,
    fetch: &mut impl FnMut(u64) -> Option<B>,
) {
    if !enabled() || !memory::in_vm() {
        return;
    }
    let mut exit = |ip| demand(ip, STATUS, &mut { FUEL }, fetch);
    let mut live = STATUS;
    let last = region.nodes.len().wrapping_sub(1);
    for (k, node) in region.nodes.iter_mut().enumerate().rev() {
        let i = &node.inst;
        match i.flow_control() {
            Flow::Next if service::terminal(i) => live = STATUS,
            Flow::Next => {
                if k == last {
                    live = exit(region.end);
                }
                node.live &= live | !STATUS;
                if !ir::conditional_flags(i) {
                    live &= !i.rflags_modified();
                }
            }
            Flow::UnconditionalBranch => {
                if k == last {
                    live = exit(region.end);
                }
            }
            Flow::ConditionalBranch => {
                if k == last {
                    live = exit(region.end);
                }
                let side = if node.taken {
                    i.next_ip()
                } else {
                    i.near_branch_target()
                };
                (node.path, node.side) = (live, exit(side));
                live |= node.side;
            }
            // An inlined transfer continues along the region instead.
            Flow::Call | Flow::IndirectCall | Flow::Return | Flow::IndirectBranch => {
                if k == last {
                    live = STATUS & !PA;
                }
            }
            _ => live = STATUS,
        }
        live |= i.rflags_read() & STATUS;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IP: u64 = 0x1000;

    fn fetch(bytes: &[u8]) -> impl FnMut(u64) -> Option<Vec<u8>> {
        move |ip| {
            let rest = bytes.get(ip.checked_sub(IP)? as usize..)?;
            (!rest.is_empty()).then(|| rest.to_vec())
        }
    }

    fn look(bytes: &[u8]) -> u32 {
        demand(IP, STATUS, &mut { FUEL }, &mut fetch(bytes))
    }

    #[test]
    fn exits_observe_only_what_a_path_reads() {
        assert_eq!(look(b"\x01\xc8"), 0); // add
        assert_eq!(look(b"\xc3"), STATUS & !PA);
        assert_eq!(look(b"\xff\xd0"), STATUS & !PA);
        assert_eq!(look(b"\xff\xc0\x11\xc8"), F::CF); // inc keeps CF for adc
        assert_eq!(look(b"\x9c"), STATUS); // pushfq
        assert_eq!(look(b"\x9f\x01\xc8"), STATUS & !F::OF); // lahf
        assert_eq!(look(b"\x90"), STATUS); // runs into unknown code
        assert_eq!(look(b"\xd3\xe0\xc3"), STATUS & !PA); // shl eax,cl
        assert_eq!(look(b"\xcc"), STATUS);
        assert_eq!(look(&[0x90; 64]), STATUS);
        // jp +2 / add / add: the parity read is found, then both arms kill.
        assert_eq!(look(b"\x7a\x02\x01\xc8\x01\xc8"), F::PF);
        // jne +1 / ret / setp al / ret
        assert_eq!(
            look(b"\x75\x01\xc3\x0f\x9a\xc0\xc3"),
            STATUS & !F::AF,
            "the far arm still reads PF"
        );
        // A loop without a reader ends by exhausting the search.
        assert_eq!(look(b"\xeb\xfe"), STATUS);
    }

    #[test]
    fn pruning_keeps_parity_for_a_reader_behind_the_side_exit() {
        let mut vm = crate::tests::vm(&[0xc3]);
        let image = &mut vm.image;
        let live = |bytes: &[u8]| {
            let mut region = ir::build(IP, fetch(bytes), |_, _| false);
            PRUNE.set(true);
            memory::with_image(image, || prune(&mut region, &mut fetch(bytes)));
            PRUNE.set(false);
            region.nodes[0].live
        };
        // add eax,ecx / mov edx,[rax] / add edx,ecx
        assert_eq!(live(b"\x01\xc8\x8b\x10\x01\xca"), 0);
        // cmp eax,ecx / jne L / xor edx,edx / ret / L: ret
        assert_eq!(live(b"\x39\xc8\x75\x03\x31\xd2\xc3\xc3"), STATUS & !PA);
        // cmp eax,ecx / jne L / xor edx,edx / ret / L: setp al / ret
        assert_eq!(
            live(b"\x39\xc8\x75\x03\x31\xd2\xc3\x0f\x9a\xc0\xc3"),
            STATUS & !F::AF
        );
    }
}
