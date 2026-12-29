use super::*;
use iced_x86::{
    Code, EncodingKind as Encoding, MandatoryPrefix as Prefix, OpCodeInfo, OpCodeTableKind as Table,
};
use std::collections::BTreeSet;
use std::io::Write;

fn prefixes(op: &OpCodeInfo) -> Vec<Vec<u8>> {
    use Table::*;
    let mut bytes = Vec::new();
    if op.address_size() == 32 {
        bytes.push(0x67);
    }
    match op.encoding() {
        Encoding::Legacy => {
            if op.fwait() {
                bytes.push(0x9b);
            }
            if op.operand_size() == 16 || op.mandatory_prefix() == Prefix::P66 {
                bytes.push(0x66);
            }
            match op.mandatory_prefix() {
                Prefix::PF3 => bytes.push(0xf3),
                Prefix::PF2 => bytes.push(0xf2),
                _ => {}
            }
            if op.operand_size() == 64 && !op.default_op_size64() {
                bytes.push(0x48);
            }
            bytes.extend_from_slice(match op.table() {
                Normal => &[],
                T0F => &[0x0f],
                T0F38 => &[0x0f, 0x38],
                T0F3A => &[0x0f, 0x3a],
                _ => unreachable!(),
            });
            let mut variants = vec![bytes.clone()];
            for (enabled, prefix) in [
                (op.can_use_lock_prefix(), 0xf0),
                (op.can_use_rep_prefix(), 0xf3),
                (op.can_use_repne_prefix(), 0xf2),
            ] {
                if enabled {
                    let mut variant = bytes.clone();
                    variant.insert(0, prefix);
                    variants.push(variant);
                }
            }
            variants
        }
        Encoding::D3NOW => vec![vec![0x0f, 0x0f]],
        Encoding::VEX | Encoding::XOP | Encoding::EVEX => {
            let map = match op.table() {
                Normal => 0,
                T0F => 1,
                T0F38 => 2,
                T0F3A => 3,
                MAP5 => 5,
                MAP6 => 6,
                MAP8 => 8,
                MAP9 => 9,
                MAP10 => 10,
                _ => unreachable!(),
            };
            let pp = match op.mandatory_prefix() {
                Prefix::PNP => 0,
                Prefix::P66 => 1,
                Prefix::PF3 => 2,
                Prefix::PF2 => 3,
                _ => unreachable!(),
            };
            let mut variants = Vec::new();
            for source in [0, 2] {
                let p = (op.w() as u8) << 7 | (15 - source) << 3 | pp;
                let l = op.l() as u8;
                if op.encoding() == Encoding::EVEX {
                    for mask in [0, 1] {
                        variants.push(vec![0x62, 0xf0 | map, p | 4, l << 5 | 8 | mask]);
                    }
                } else {
                    let lead = if op.encoding() == Encoding::XOP {
                        0x8f
                    } else {
                        0xc4
                    };
                    variants.push(vec![lead, 0xe0 | map, p | l << 2]);
                }
            }
            variants
        }
        _ => Vec::new(),
    }
}

fn samples(op: &OpCodeInfo) -> BTreeSet<Vec<u8>> {
    let mut found = BTreeSet::new();
    for mut bytes in prefixes(op) {
        let mut opcode = op.op_code() as u8;
        if op.encoding() != Encoding::D3NOW {
            if op.op_code_len() == 2 {
                bytes.push((op.op_code() >> 8) as u8);
            }
            // 90 alone decodes as NOP.
            if op.mnemonic() == M::Xchg && opcode == 0x90 {
                opcode += 1;
            }
            bytes.push(opcode);
        }
        let reg = if op.is_reserved_nop() {
            1
        } else {
            op.group_index().max(0) as u8
        };
        let rm = u8::try_from(op.rm_group_index()).unwrap_or(1);
        // Register, base and SIB addressing, with distinct indices for VSIB.
        for mode in [0xc0 | rm, rm, 4] {
            let mut candidate = bytes.clone();
            candidate.push(mode | reg << 3);
            if mode == 4 {
                candidate.push(0x19);
            }
            if op.encoding() == Encoding::D3NOW {
                candidate.push(opcode);
            }
            candidate.resize(15, 1);
            let i = decode(&candidate);
            if i.code() == op.code() {
                candidate.truncate(i.len());
                found.insert(candidate);
            }
        }
    }
    found
}

fn decode(bytes: &[u8]) -> Instruction {
    Decoder::with_ip(64, bytes, 0x140001000, DecoderOptions::NONE).decode()
}

#[test]
fn synthetic_operands() {
    let add = samples(Code::Add_rm64_r64.op_code());
    let ops = add.iter().map(|bytes| decode(bytes)).collect::<Vec<_>>();
    assert!(ops.iter().any(|i| i.op0_kind() == Op::Register));
    assert!(
        ops.iter()
            .any(|i| i.op0_kind() == Op::Memory && !i.has_lock_prefix())
    );
    assert!(ops.iter().any(|i| i.has_lock_prefix()));
    for code in [
        Code::Movsb_m8_m8,
        Code::VEX_Vpgatherdd_xmm_vm32x_xmm,
        Code::EVEX_Vaddps_xmm_k1z_xmm_xmmm128b32,
        Code::D3NOW_Pfadd_mm_mmm64,
        Code::XOP_Vpmacssww_xmm_xmm_xmmm128_xmm,
    ] {
        assert!(!samples(code.op_code()).is_empty(), "{code:?}");
    }
    assert!(samples(Code::Fstsw_AX.op_code()).is_empty());
}

#[test]
fn report() {
    let mut output = Vec::new();
    writeln!(
        output,
        "code\tmnemonic\tencoding\tcpuid\tcpl3\tstatus\tsamples\temitted\tvm\trejected\tdetail\temitted_hex\tvm_hex\trejected_hex"
    )
    .unwrap();
    for code in Code::values() {
        let op = code.op_code();
        if !op.is_instruction() || !op.mode64() {
            continue;
        }
        let mut reasons = BTreeSet::new();
        let (mut native, mut handled, mut errors) = (Vec::new(), Vec::new(), Vec::new());
        let samples = samples(op);
        let n = samples.len();
        for bytes in samples {
            let i = decode(&bytes);
            assert_eq!(i.code(), code);
            assert_eq!(i.len(), bytes.len());
            let hex = bytes
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>();
            if crate::vm::instruction_exception(&i).is_some() {
                reasons.insert("guest exception only, resumption requires a handler".into());
                handled.push(hex);
                continue;
            }
            if string_store(&i)
                || crate::vm::far_transfer(&i)
                || crate::vm::strings::compare(&i)
                || matches!(
                    i.mnemonic(),
                    M::Cpuid | M::Rdpid | M::Rdrand | M::Rdseed | M::Rdtsc | M::Rdtscp | M::Xgetbv
                )
            {
                handled.push(hex);
                continue;
            }
            let mut e = Emit {
                ip: i.ip(),
                entry: i.ip(),
                ..Default::default()
            };
            match e.instruction(&i, &bytes) {
                Ok(_) => native.push(hex),
                Err(reason) => {
                    errors.push(hex);
                    reasons.insert(reason);
                }
            }
        }
        let (emitted, vm, rejected) = (native.len(), handled.len(), errors.len());
        assert_eq!(n, emitted + vm + rejected);
        let status = if n == 0 {
            reasons.insert(
                if op.fwait() {
                    "separate FWAIT"
                } else if op.decoder_option() != 0 {
                    "nondefault decoder option"
                } else if !op.intel_decoder64() {
                    "not Intel64 decoder"
                } else {
                    "no matching sample"
                }
                .into(),
            );
            "unsampled"
        } else if rejected == n {
            "rejected"
        } else if rejected > 0 {
            "partial"
        } else if code.mnemonic() == M::Xgetbv {
            reasons.insert("BLACK_EXPERIMENTAL_AVX=1 and ECX=0".into());
            "conditional"
        } else if vm == n && !reasons.is_empty() {
            "conditional"
        } else if vm == n {
            "vm"
        } else {
            "emitted"
        };
        let mnemonic = format!("{:?}", code.mnemonic()).to_ascii_lowercase();
        let cpuid = code
            .cpuid_features()
            .iter()
            .map(|f| format!("{f:?}"))
            .collect::<Vec<_>>()
            .join(",");
        let detail = reasons.into_iter().collect::<Vec<_>>().join(" | ");
        writeln!(
            output,
            "{code:?}\t{mnemonic}\t{:?}\t{cpuid}\t{}\t{status}\t{n}\t{emitted}\t{vm}\t{rejected}\t{detail}\t{}\t{}\t{}",
            op.encoding(), op.cpl3(), native.join(" "), handled.join(" "), errors.join(" ")
        ).unwrap();
    }
    std::fs::write(std::env::var_os("BLACK_CPU_INVENTORY").unwrap(), output).unwrap();
}
