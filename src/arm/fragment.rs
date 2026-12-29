//! Shared NEON selectors for cold register-file operations. No dispatch,
//! linking, scheduling, accounting or embedded process addresses are allowed.
use super::*;

pub(crate) fn packed(i: &Instruction) -> Option<(Vec<u32>, Vec<FaultSite>)> {
    let mut e = Emit {
        ip: i.ip(),
        tso: crate::tso::mode() != 0,
        x87_checked: true,
        unaligned: true,
        ..Default::default()
    };
    if i.op0_register().is_mm() || i.op1_register().is_mm() {
        e.mmx(i).ok()?;
    } else {
        e.vector(i).ok()?;
    }
    if e.words.iter().any(|&w| w & 0xfe000000 == 0xd6000000)
        || e.faults.iter().any(|s| s.completed == u64::MAX)
    {
        return None;
    }
    Some((e.words, e.faults))
}

/// Whether the baseline translates this vector instruction.
#[cfg(test)]
pub(crate) fn vector(i: &Instruction) -> bool {
    let mut e = Emit {
        ip: i.ip(),
        ..Default::default()
    };
    e.vector(i).is_ok()
}

#[test]
fn tso_fragment_preserves_fault_sites_and_leaves_register_ops_alone() {
    let emit = |mode, operand| {
        // psadbw xmm0, [rdi] or psadbw xmm0, xmm1
        let bytes = [0x66, 0x0f, 0xf6, operand];
        let i = Decoder::with_ip(64, &bytes, 0x1000, DecoderOptions::NONE).decode();
        crate::tso::with_mode(mode, || packed(&i).unwrap())
    };
    let (plain, sites) = emit(0, 0x07);
    let load = plain[sites[0].word];
    for mode in [1, 2] {
        let (ordered, sites) = emit(mode, 0x07);
        assert_eq!(ordered == plain, mode == 1);
        assert_eq!(sites.len(), 1);
        assert_eq!(sites[0].ip, 0x1000);
        assert_eq!(ordered[sites[0].word], load);
        assert_eq!(emit(mode, 0xc1).0, emit(0, 0xc1).0);
    }
}
