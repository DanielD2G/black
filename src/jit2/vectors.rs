//! Keep x5..x7 as host addresses across straight-line vector code. Only pair
//! loads inside a probed stack range. Guard hoisted loads before any effect.
use super::{Cpu, Emit, ExitKind, Instruction, M, OpKind, R, ir::Node, memory, order};

#[derive(Clone, Copy, Debug, PartialEq)]
struct Address {
    base: R,
    index: R,
    scale: u32,
    store: bool,
    bytes: u32,
}

impl Address {
    fn new(i: &Instruction) -> Option<Self> {
        let bytes = i.memory_size().size() as u32;
        if !(bytes == 16
            || (matches!(bytes, 4 | 8)
                && matches!(
                    i.mnemonic(),
                    M::Movss
                        | M::Movsd
                        | M::Mulss
                        | M::Mulsd
                        | M::Addss
                        | M::Addsd
                        | M::Subss
                        | M::Subsd
                        | M::Divss
                        | M::Divsd
                        | M::Mov
                )))
            || !i.memory_base().is_gpr64()
            || matches!(i.segment_prefix(), R::FS | R::GS)
            || !(i.op0_kind() == OpKind::Memory || i.op1_kind() == OpKind::Memory)
        {
            return None;
        }
        Some(Self {
            base: i.memory_base(),
            index: i.memory_index(),
            scale: i.memory_index_scale(),
            bytes,
            store: i.op0_kind() == OpKind::Memory,
        })
    }
}

#[derive(Clone, Copy, Debug)]
struct Span {
    address: Address,
    low: i64,
    high: i64,
}

#[derive(Default, Debug)]
pub(super) struct Bases {
    spans: [Option<Span>; 3],
    operands: super::opt::operands::Operands,
    pairs: super::opt::pairs::Pairs,
}

fn vector(i: &Instruction) -> bool {
    (i.op0_register().is_xmm() || i.op1_register().is_xmm())
        && !i.op0_register().is_gpr()
        && i.encoding() == iced_x86::EncodingKind::Legacy
        && !super::extended::uses_snapshot(i)
}

// A run of integer copies can use the same address plan. Restrict it to
// plain MOVs to avoid lending a cached base to an unrelated selector.
fn copy_word(i: &Instruction) -> bool {
    i.mnemonic() == M::Mov
        && i.memory_index() == R::None
        && i.memory_base().is_gpr64()
        && i.memory_base() != R::RSP
        && (i.op0_register().is_gpr() || i.op1_register().is_gpr())
        && !matches!(i.segment_prefix(), R::FS | R::GS)
        && matches!(i.memory_size().size(), 4 | 8)
}

impl Bases {
    pub(super) fn plan(e: &mut Emit, region: &super::ir::Region) -> Self {
        // Full mode retains each original vector access and its fences.
        if crate::tso::order_bulk() {
            return Self::default();
        }
        if e.packed_limits {
            super::opt::range::guard(e, &region.nodes);
            // The same backedge that bypasses the stack probes can bypass
            // the conversion constants, also for a loop without stack probes.
            let reusable = e.stable_stack != 0 || e.exits.is_empty();
            if memory::in_vm()
                && region
                    .nodes
                    .iter()
                    .any(|n| n.inst.mnemonic() == M::Cvtps2dq)
                && !region
                    .nodes
                    .iter()
                    .any(|n| matches!(n.inst.mnemonic(), M::Ldmxcsr | M::Vldmxcsr))
            {
                e.ip = region.nodes[0].inst.ip();
                let offset = std::mem::offset_of!(Cpu, mxcsr) as u32;
                e.emit(0xb9400390 | (offset / 4) << 10);
                e.emit(0x530d3a10); // ubfx w16,w16,#13,#2 (MXCSR.RC)
                e.emit(0x34000050); // cbz w16,+8
                e.exit(ExitKind::Bail(e.ip), None);
                e.default_rounding = true;
            }
            if reusable {
                e.stable_stack = e.words.len();
            }
        }
        Self {
            operands: super::opt::operands::Operands::plan(e, region),
            pairs: super::opt::pairs::Pairs::plan(&region.nodes),
            ..Self::default()
        }
    }
    pub(super) fn prepare(&mut self, e: &mut Emit, nodes: &mut [Node]) -> Option<u32> {
        if e.bounded_conversion && self.pairs.dead_index(e.count, nodes) {
            nodes[0].skip = true;
        }
        self.operands.prepare(e, &nodes[0]);
        super::opt::range::broadcast(e, nodes);
        if e.stack_access
            && let Some(reg) = self.pairs.source(e.count)
        {
            e.vector_source = Some(reg);
        }
        let address = self.address(e, nodes)?;
        if e.stack_access {
            self.pairs.load(e, address);
        }
        Some(address)
    }

    /// Other code used x5 to x7.
    pub(super) fn forget(&mut self) {
        self.spans.fill(None);
    }

    fn address(&mut self, e: &mut Emit, nodes: &[Node]) -> Option<u32> {
        let i = &nodes[0].inst;
        if e.vector_source.is_some() {
            return None;
        }
        let integer = copy_word(i);
        if integer {
            // x6 is the scratch address in the ordinary integer path.
            self.spans[1] = None;
            if i.op0_register().is_gpr() {
                let written = i.op0_register().full_register();
                for slot in &mut self.spans {
                    if slot.is_some_and(|s| s.address.base == written || s.address.index == written)
                    {
                        *slot = None;
                    }
                }
                if i.memory_base() == written {
                    return None;
                }
            }
        } else if !vector(i) {
            self.forget();
            return None;
        }
        let address = Address::new(i)?;
        let scale = i64::from(address.bytes);
        let encode = |d: i64, reg: u32| (((d / scale) as u32) << 10) | (reg << 5);
        let disp = i.memory_displacement64() as i64;
        // STLUR and LDAPUR do not reach as far as the other forms.
        let near = !integer || crate::tso::mode() != 1 || (-256..256).contains(&disp);
        if near && order::operand(i, address.bytes).is_some() {
            return None;
        }
        for (k, slot) in self.spans.iter().enumerate() {
            if let Some(span) = slot
                && span.address == address
                && (span.low..=span.high).contains(&disp)
                && (disp - span.low) % scale == 0
            {
                return Some(encode(disp - span.low, 5 + k as u32));
            }
        }
        let k =
            self.spans.iter().enumerate().position(|(k, s)| {
                s.is_none() && !(integer && k == 1) && !(k == 2 && e.host_stack)
            })?;
        let mut low = disp;
        let mut high = disp;
        let mut shared = false;
        for next in nodes[1..].iter().take_while(|n| {
            if integer {
                copy_word(&n.inst) && n.inst.op0_register().full_register() != address.base
            } else {
                vector(&n.inst)
            }
        }) {
            if (e.stack_access && next.may_fault) || Address::new(&next.inst) != Some(address) {
                continue;
            }
            let offset = next.inst.memory_displacement64() as i64;
            let span = if scale == 16 { 1024 } else { 4095 * scale };
            if high.max(offset).abs_diff(low.min(offset)) <= span as u64
                && (offset - disp) % scale == 0
            {
                low = low.min(offset);
                high = high.max(offset);
                shared = true;
            }
        }
        if !shared {
            return None;
        }

        let reg = 5 + k as u32;
        if e.stack_access && low >= 0 && low % scale == 0 && high < 4096 * scale {
            low = 0;
        }
        let mut first = *i;
        first.set_memory_displacement64(low as u64);
        e.ip = i.ip();
        if let Some(index) = e.stack_index(&first) {
            e.emit(0x8b0000e0 | index << 16 | reg); // add reg,x7,index
        } else {
            let va = if first.memory_index() == R::None && low == 0 {
                super::gpr(first.memory_base())
            } else {
                e.addr(&first, reg);
                reg
            };
            if va != reg || !order::flat() {
                e.emit(0x8b000360 | va << 16 | reg); // add base,x27,base
            }
        }
        self.spans[k] = Some(Span { address, low, high });
        Some(encode(disp - low, reg))
    }
}

#[test]
fn vector_bases_follow_changes_to_guest_registers_and_keep_site_ips() {
    use super::{Cpu, compile, flow};
    let code = b"\x0f\x28\x48\x10\x0f\x28\x10\x48\x83\xc0\x20\x0f\x29\x08\x0f\x29\x50\x10";
    let e = compile(
        0,
        |ip| Some(code.get(ip as usize..)?.to_vec()),
        |_, _| false,
    )
    .unwrap();
    assert_eq!(
        e.sites.iter().map(|s| s.ip).collect::<Vec<_>>(),
        [0, 4, 11, 14]
    );
    let p = flow::publish_once(&e);
    let mut cpu = Cpu::default();
    let mut mem = [1u128, 2, 0, 0];
    assert_eq!(
        unsafe { p.run(&mut cpu, mem.as_mut_ptr().cast()) },
        code.len() as u64
    );
    assert_eq!(mem, [1, 2, 2, 1]);
}

#[test]
fn strided_words_and_scalar_lanes_keep_their_width_and_fault_order() {
    use super::{compile, flow};
    let bytes=b"\x8b\x41\xf0\x89\x02\x8b\x41\xf4\x89\x42\x04\x8b\x41\xf8\x89\x42\x08\x8b\x41\xfc\x89\x42\x0c\xf3\x0f\x10\x41\xf0\xf3\x0f\x59\x41\xf4\xf3\x0f\x58\x41\xf8\xf3\x0f\x11\x42\x10";
    let e = compile(
        0,
        |ip| Some(bytes.get(ip as usize..)?.to_vec()),
        |_, _| false,
    )
    .unwrap();
    assert_eq!(e.sites.len(), 12);
    assert!(e.sites.windows(2).all(|s| s[0].ip < s[1].ip));
    assert_eq!(
        e.sites
            .iter()
            .filter(|s| e.words[s.word] & 0x3b000000 == 0x39000000)
            .count(),
        11
    );
    let p = flow::publish_once(&e);
    let mut cpu = Cpu::default();
    cpu.gpr[1] = 16;
    cpu.gpr[2] = 16;
    let mut data = [2., 3., 5., 7., 0., 0., 0., 0., 0., 123f32];
    assert_eq!(
        unsafe { p.run(&mut cpu, data.as_mut_ptr().cast()) },
        bytes.len() as u64
    );
    assert_eq!(data[4..], [2., 3., 5., 7., 11., 123.]);
}

#[test]
fn a_conversion_from_memory_keeps_the_bases_of_the_code_around() {
    use super::{Cpu, compile, flow};
    // movups xmm0,[rax+16]; movsd xmm1,[rbx+16]; cvtsi2sd xmm2,[rcx+36];
    // movups xmm3,[rax+32]; movsd xmm4,[rbx+24]
    let code = b"\x0f\x10\x40\x10\xf2\x0f\x10\x4b\x10\xf2\x0f\x2a\x51\x24\
        \x0f\x10\x58\x20\xf2\x0f\x10\x63\x18";
    let e = compile(
        0,
        |ip| Some(code.get(ip as usize..)?.to_vec()),
        |_, _| false,
    )
    .unwrap();
    // Two of them share a base each.
    assert!(e.words.iter().any(|w| w & 31 == 5) && e.words.iter().any(|w| w & 31 == 6));
    let mut mem: [u64; 24] = std::array::from_fn(|n| 0x0101_0101_0101 * (n as u64 + 1));
    let mut cpu = Cpu::default();
    (cpu.gpr[3], cpu.gpr[1]) = (64, 128);
    let ip = unsafe { flow::publish_once(&e).run(&mut cpu, mem.as_mut_ptr().cast()) };
    assert_eq!(ip, code.len() as u64);
    assert_eq!(cpu.ymm[0][..2], mem[2..4]);
    assert_eq!(cpu.ymm[1][..2], [mem[10], 0]);
    let int = (mem[20] >> 32) as i32;
    assert_eq!(cpu.ymm[2][0], f64::from(int).to_bits());
    assert_eq!(cpu.ymm[3][..2], mem[4..6]);
    assert_eq!(cpu.ymm[4][..2], [mem[11], 0]);
}
