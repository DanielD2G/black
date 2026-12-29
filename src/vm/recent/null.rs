use super::*;
use iced_x86::{Instruction, InstructionInfoFactory, OpAccess, OpKind, Register};

#[derive(Debug, PartialEq)]
pub(super) struct Origin {
    pub(super) entry: u64,
    pub(super) site: u64,
    pub(super) kind: &'static str,
    pub(super) copies: usize,
    pub(super) detail: String,
}

fn writer(i: &Instruction, access: OpAccess) -> &'static str {
    use Mnemonic::*;
    if matches!(access, OpAccess::CondWrite | OpAccess::ReadCondWrite) {
        return "conditional";
    }
    if i.op0_register().is_gpr() && i.op0_register().size() < 4 {
        return "partial";
    }
    match i.mnemonic() {
        Pop => "stack-load",
        Mov | Movzx | Movsx | Movsxd if i.op1_kind() == OpKind::Memory => {
            if i.segment_prefix() == Register::GS {
                "thread-load"
            } else if i.is_ip_rel_memory_operand() {
                "relative-load"
            } else if i.memory_base() == Register::RSP {
                "stack-load"
            } else {
                "indirect-load"
            }
        }
        Xor | Sub if i.op0_register() == i.op1_register() => "clear",
        Mov if i.op1_kind() == OpKind::Register => "narrow-copy",
        Mov => "constant",
        _ => "computed",
    }
}

struct Source {
    index: Option<usize>,
    kind: &'static str,
    reg: Register,
    copies: usize,
}

fn source(info: &mut InstructionInfoFactory, prefix: &[Instruction], mut reg: Register) -> Source {
    let mut copies = 0;
    for (index, i) in prefix.iter().enumerate().rev() {
        let Some(write) = info.info(i).used_registers().iter().find(|r| {
            r.register().full_register() == reg
                && matches!(
                    r.access(),
                    OpAccess::Write
                        | OpAccess::CondWrite
                        | OpAccess::ReadWrite
                        | OpAccess::ReadCondWrite
                )
        }) else {
            continue;
        };
        if i.mnemonic() == Mnemonic::Mov && i.op0_register() == reg && i.op1_register().is_gpr64() {
            reg = i.op1_register();
            copies += 1;
            continue;
        }
        return Source {
            index: Some(index),
            kind: writer(i, write.access()),
            reg,
            copies,
        };
    }
    Source {
        index: None,
        kind: "block-input",
        reg,
        copies,
    }
}

fn base_path(
    info: &mut InstructionInfoFactory,
    prefix: &[Instruction],
    reg: Register,
    depth: u8,
) -> String {
    if !reg.is_gpr64() {
        return "other".into();
    }
    let src = source(info, prefix, reg);
    if src.reg == Register::RSP {
        return "stack".into();
    }
    let Some(index) = src.index else {
        return match src.reg {
            Register::RCX => "input-rcx",
            Register::RAX => "input-rax",
            _ => "input",
        }
        .into();
    };
    let i = &prefix[index];
    if i.mnemonic() == Mnemonic::Lea && i.is_ip_rel_memory_operand() {
        return "relative-address".into();
    }
    if depth == 0
        || i.mnemonic() != Mnemonic::Mov
        || !i.op0_register().is_gpr64()
        || i.op1_kind() != OpKind::Memory
        || i.segment_prefix() == Register::FS
    {
        return src.kind.into();
    }
    // The load may have overwritten its own base. Follow definitions, never fault-time values.
    let base = match src.kind {
        "thread-load" if i.memory_base() == Register::None => "teb".into(),
        "indirect-load" => base_path(info, &prefix[..index], i.memory_base(), depth - 1),
        _ => return src.kind.into(),
    };
    if base == "teb" && i.memory_index() == Register::None {
        return match i.memory_displacement64() {
            0x30 => "teb",
            0x58 => "tls-vector",
            0x60 => "peb",
            _ => "teb-load",
        }
        .into();
    }
    if base == "tls-vector"
        && i.memory_displacement64() < 0x4000
        && i.memory_displacement64().is_multiple_of(8)
        && (i.memory_index() == Register::None || i.memory_index_scale() == 8)
    {
        return "tls-slot".into();
    }
    format!("{base}-load")
}

fn trace(entry: u64, prefix: &[Instruction], reg: Register) -> Origin {
    let mut info = InstructionInfoFactory::new();
    let src = source(&mut info, prefix, reg);
    let mut detail = String::new();
    if let Some(index) = src.index
        && src.kind == "indirect-load"
    {
        let i = &prefix[index];
        let base = base_path(&mut info, &prefix[..index], i.memory_base(), 3);
        let indexed = i.memory_index() != Register::None;
        let width = i.memory_size().size();
        detail = format!(" base={base} indexed={indexed} width={width}");
        let offset = i.memory_displacement64();
        if base == "peb" && !indexed && offset < 0x800 && i.segment_prefix() != Register::FS {
            detail.push_str(&format!(" peb_offset={offset:#x}"));
        }
    }
    Origin {
        entry,
        site: src.index.map_or(entry, |n| prefix[n].ip()),
        kind: src.kind,
        copies: src.copies,
        detail,
    }
}

impl Vm<'_> {
    pub(super) fn null_origin(&self) -> Option<Origin> {
        if self.cpu.trap != 1 || self.cpu.fault >= 4096 {
            return None;
        }
        // Linked execution can fault inside a different block than the last host dispatch.
        let done = self.cpu.completed as usize;
        let mut candidates = self.cache.iter().filter_map(|(&entry, block)| {
            if self.ip.wrapping_sub(entry) >= block.bytes.len() as u64
                || done >= block.count as usize
            {
                return None;
            }
            let mut d = Decoder::with_ip(64, &block.bytes, entry, DecoderOptions::NONE);
            let prefix: Vec<_> = (0..done).map(|_| d.decode()).collect();
            if self.ip != d.ip() {
                return None;
            }
            let i = d.decode();
            let base = i.memory_base();
            if !base.is_gpr64()
                || self.cpu.gpr[base.number()] != 0
                || i.memory_index() != Register::None
                || matches!(i.segment_prefix(), Register::GS | Register::FS)
                || !(0..i.op_count()).any(|n| i.op_kind(n) == OpKind::Memory)
            {
                return None;
            }
            Some(trace(entry, &prefix, base))
        });
        let origin = candidates.next()?;
        candidates.next().is_none().then_some(origin)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fault(prefix: &[u8]) -> Vm<'static> {
        let mut code = prefix.to_vec();
        code.extend_from_slice(&[0x8b, 0x40, 8, 0xc3]);
        let mut vm = crate::tests::vm(&code);
        vm.recent = Some(Box::default());
        vm.cpu.gpr[3] = vm.image.stack - 256;
        assert_eq!(vm.run(), Err("memory access 0x8".into()));
        vm
    }

    #[test]
    fn initial_null_does_not_invent_a_producer() {
        let vm = fault(&[]);
        let origin = vm.null_origin().unwrap();
        assert_eq!(origin.kind, "block-input");
        assert_eq!(origin.entry, vm.ip);
    }

    #[test]
    fn follows_register_copies_to_the_load_and_skips_reads() {
        let vm = fault(&[
            0x90, 0x48, 0x8b, 0x0b, // mov rcx,[rbx]
            0x48, 0x89, 0xc8, // mov rax,rcx
            0x48, 0x85, 0xc0, // test rax,rax
        ]);
        let origin = vm.null_origin().unwrap();
        assert_eq!(origin.kind, "indirect-load");
        assert_eq!(origin.copies, 1);
        assert_eq!(origin.site, vm.image.entry + 1);
        assert_eq!(origin.detail, " base=input indexed=false width=8");
    }

    #[test]
    fn distinguishes_null_loads_at_identical_offsets_without_reading_guest_data() {
        let mut code = [0x90; 17];
        let mut check = |start: &[u8], end: [u8; 4], detail: &str| {
            code.fill(0x90);
            code[..start.len()].copy_from_slice(start);
            code[13..].copy_from_slice(&end);
            let vm = fault(&code);
            let origin = vm.null_origin().unwrap();
            assert_eq!(origin.kind, "indirect-load");
            assert_eq!(origin.site, origin.entry + 13);
            assert_eq!(origin.copies, 0);
            assert_eq!(origin.detail, detail);
        };
        let load = [0x48, 0x8b, 0x40, 8];
        let mut teb = [
            0x65, 0x48, 0x8b, 4, 0x25, 0x30, 0, 0, 0, 0x48, 0x8b, 0x40, 0x58,
        ];
        check(&teb, load, " base=tls-vector indexed=false width=8");
        teb[12] = 0x60;
        check(
            &teb,
            [0x48, 0x8b, 0x40, 0x28],
            " base=peb indexed=false width=8 peb_offset=0x28",
        );
        check(
            &[0x65, 0x48, 0x8b, 4, 0x25, 0x58, 0, 0, 0, 0x48, 0x8b, 0],
            load,
            " base=tls-slot indexed=false width=8",
        );
        check(
            &[
                0x65, 0x48, 0x8b, 0x0c, 0x25, 0x58, 0, 0, 0, 0x31, 0xc0, 0xff, 0xc0,
            ],
            [0x48, 0x8b, 4, 0xc1],
            " base=tls-vector indexed=true width=8",
        );
        check(
            &[0x48, 0x89, 0xe0],
            load,
            " base=stack indexed=false width=8",
        );
        check(
            &[0x48, 0x8d, 5, 0x39, 0, 0, 0],
            load,
            " base=relative-address indexed=false width=8",
        );
    }

    #[test]
    fn identifies_clear_after_branch_and_ignores_non_null_base() {
        let mut vm = fault(&[0xeb, 0, 0x31, 0xc0]);
        let origin = vm.null_origin().unwrap();
        assert_eq!(origin.kind, "clear");
        assert_eq!(origin.entry, vm.image.entry + 2);
        vm.cpu.gpr[0] = 1;
        assert_eq!(vm.null_origin(), None);
    }
}
