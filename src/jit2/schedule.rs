//! An independent load can precede an integer multiply. On a signal the
//! dispatcher replays both guest instructions from the saved pre-pair state.
//! This removes the multiply's overflow computation when the next flag
//! producer kills it and exposes load/multiply parallelism to the host.
use super::{
    M, OpKind,
    ir::{self, Region},
    memory,
};

pub(super) fn loads(region: &mut Region) {
    if !memory::in_vm() {
        return;
    }
    let nodes = &mut region.nodes;
    let mut changed = false;
    for index in 1..nodes.len() {
        let mul = &nodes[index - 1];
        let load = &nodes[index];
        if mul.inst.mnemonic() != M::Imul
            || mul.inst.op_count() != 3
            || mul.inst.op1_kind() != OpKind::Register
            || !matches!(
                load.inst.mnemonic(),
                M::Mov | M::Movzx | M::Movsx | M::Movsxd
            )
            || load.inst.op1_kind() != OpKind::Memory
            || !load.inst.op0_register().is_gpr()
            || load.inst.is_ip_rel_memory_operand()
            || mul.inst.next_ip() != load.inst.ip()
            || mul
                .defs
                .iter()
                .any(|w| load.uses.iter().chain(&load.defs).any(|v| v.slot == w.slot))
            || load
                .defs
                .iter()
                .any(|w| mul.uses.iter().any(|v| v.slot == w.slot))
        {
            continue;
        }
        let ip = mul.inst.ip();
        nodes.swap(index - 1, index);
        nodes[index - 1].inst.set_ip(ip);
        changed = true;
    }
    if changed {
        ir::rename(nodes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jit2::{compile, flow};
    use crate::native::Cpu;

    #[test]
    fn independent_load_can_replay_product_without_clobbering_input_flags() {
        // imul eax,edx,12345 / movzx ebx,byte [rcx] / test bl,bl
        let code = b"\x69\xc2\x39\x30\0\0\x0f\xb6\x19\x84\xdb";
        let mut v = crate::tests::vm(code);
        let ip = v.image.entry;
        let e = memory::with_image(&v.image, || {
            compile(
                ip,
                |p| Some(code.get((p - ip) as usize..)?.to_vec()),
                |_, _| false,
            )
        })
        .unwrap();
        assert_eq!(e.sites[0].ip, ip);
        let published = flow::publish_once(&e);
        let mut cpu = Cpu::default();
        cpu.gpr[0] = 7;
        cpu.gpr[2] = 9;
        cpu.set_flags(0x8d5);
        let flags = cpu.flags();
        let run = |p, c: &mut Cpu| unsafe { published.run(c, p) };
        assert_eq!(memory::run(&mut v.image, &mut cpu, run), Some(ip));
        assert_eq!(
            (cpu.trap, cpu.completed, cpu.gpr[0], cpu.flags()),
            (1, 0, 7, flags)
        );
        cpu.trap = 0;
        cpu.gpr[1] = ip;
        assert_eq!(
            memory::run(&mut v.image, &mut cpu, run),
            Some(ip + code.len() as u64)
        );
        assert_eq!((cpu.gpr[0], cpu.gpr[3]), (9 * 12345, 0x69));
    }

    #[test]
    fn dependencies_keep_load_after_product() {
        for modrm in [0x18, 0x11, 0x01] {
            // [rax] reads the product, EDX is the source, EAX the destination.
            let bytes = [0x6b, 0xc2, 7, 0x0f, 0xb6, modrm];
            let mut region = ir::build(
                0,
                |ip| Some(bytes.get(ip as usize..)?.to_vec()),
                |_, _| false,
            );
            memory::with_bounds((0, 0), || loads(&mut region));
            assert_eq!(region.nodes[0].inst.mnemonic(), M::Imul);
        }
    }
}
