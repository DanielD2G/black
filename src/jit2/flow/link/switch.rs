//! Keep the guest load, flags and fault sites. A watched table can dispatch
//! by checked slot address. Otherwise the full guest PC is the lookup key.
use super::{Builder, Cpu, Emit, Image, leaf::Leaves};
use crate::native::Dispatch;
use crate::wow::Decoder;
use iced_x86::{DecoderOptions, Instruction, Mnemonic as M, OpKind, Register as R};
use std::ops::Range;

const MAX_ENTRIES: usize = 256;
const MAX_SPAN: u64 = 1024;

pub(super) struct Table {
    targets: Vec<u64>,
    dispatch: DispatchKind,
    leaves: Option<Leaves>,
}

enum DispatchKind {
    ByTarget {
        span: usize,
    },
    BySlot {
        address: u64,
        relative: Option<(u32, u64)>,
    },
}

pub(super) struct Calls {
    adr: usize,
    slots: Vec<Option<u64>>,
}

impl Calls {
    pub(super) fn emit(self, b: &mut Builder) {
        let entries = b.words.len();
        b.words[self.adr] |= ((entries - self.adr) as u32) << 5;
        let unknown = entries + self.slots.len();
        for _ in &self.slots {
            b.jump(unknown);
        }
        b.words.push(super::RESTORE); // leave with the real x0
        b.jump(0);
        for (i, target) in self.slots.into_iter().enumerate() {
            if let Some(target) = target {
                b.edge(entries + i, target, super::Entry::Call);
            }
        }
    }
}

pub(super) struct Watch {
    address: u64,
    bytes: Vec<u8>,
    code: Vec<(u64, Vec<u8>)>,
}

impl Watch {
    pub(super) fn ranges(&self) -> impl Iterator<Item = Range<u64>> + '_ {
        std::iter::once(self.address..self.address + self.bytes.len() as u64).chain(
            self.code
                .iter()
                .map(|(ip, bytes)| *ip..*ip + bytes.len() as u64),
        )
    }

    pub(super) fn valid(&self, image: &Image) -> bool {
        readonly(image, self.address, self.bytes.len()) == Some(self.bytes.as_slice())
            && self
                .code
                .iter()
                .all(|(ip, bytes)| image.code(*ip).is_ok_and(|s| s.starts_with(bytes)))
    }
}

fn readonly(image: &Image, table: u64, len: usize) -> Option<&[u8]> {
    if table < image.base || table.checked_add(len as u64)? > image.readonly_end {
        return None;
    }
    let p = image.offset(table, len).ok()?;
    let stop = p.checked_add(len)?;
    if stop > image.main_len
        || !image
            .permissions
            .get(p >> 12..=(stop - 1) >> 12)?
            .iter()
            .all(|&prot| matches!(prot, 2 | 0x20))
    {
        return None;
    }
    Some(&image.mem[p..stop])
}

// Recognition from a backwards decode alone is only a hint. Verify the
// actual emitted suffix, anchored to its registered guest load. This also
// rejects traces entering at ADD/JMP and old AOT bodies with another ABI.
fn slot(e: &Emit, seq: &[Instruction], base: Option<u64>) -> Option<Option<(u32, u64)>> {
    let (tail, relative) = if let Some(va) = base {
        let tail = seq.get(seq.len().checked_sub(3)?..)?;
        (tail, Some((crate::jit2::gpr(tail[0].memory_base()), va)))
    } else {
        (seq.last_chunk::<1>()?.as_slice(), None)
    };
    let mut probe = Emit::default();
    super::memory::with_bounds((0, 0), || {
        for i in tail {
            if !probe.select(i, i.rflags_modified(), false) {
                return None;
            }
            #[cfg(test)]
            if i.flow_control() == iced_x86::FlowControl::Next {
                probe.steps(1);
            }
        }
        Some(())
    })?;
    let load = probe.sites.first()?.word;
    let expected = probe.words[load];
    if !(base.is_some() && expected & !31 == 0xb8a66b60 || base.is_none() && expected == 0xf8666b60)
    {
        return None;
    }
    // Slow paths may follow the terminal exit.
    let words = &e.words[..if e.tail == 0 { e.words.len() } else { e.tail }];
    let start = words.len().checked_sub(probe.words.len())?;
    (e.sites
        .iter()
        .any(|s| s.word == start + load && s.ip == tail[0].ip())
        && words.ends_with(&probe.words))
    .then_some(relative)
}

fn bound(prefix: &[Instruction], index: R) -> Option<usize> {
    let i = match prefix {
        [.., cmp, ja] if cmp.mnemonic() == M::Cmp && ja.mnemonic() == M::Ja => cmp,
        [.., mask] if mask.mnemonic() == M::And => mask,
        _ => return None,
    };
    let reg = i.op0_register();
    if !(reg.is_gpr32() || reg.is_gpr64()) || reg.full_register() != index {
        return None;
    }
    let n = i.try_immediate(1).ok()?.checked_add(1)?;
    (n >= 2 && n <= MAX_ENTRIES as u64).then_some(n as usize)
}

fn indexed_call(i: &Instruction) -> bool {
    i.mnemonic() == M::Call
        && i.op0_kind() == OpKind::Memory
        && i.memory_base().is_gpr64()
        && i.memory_index().is_gpr64()
        && i.memory_index_scale() == 8
        && !matches!(i.segment_prefix(), R::FS | R::GS)
}

// Relative switch offsets use an explicit base. Arrays of function
// pointers instead contain absolute addresses.
fn pattern(instructions: &[Instruction], cpu: &Cpu) -> Option<(u64, Option<u64>, usize)> {
    if let Some((call, prefix)) = instructions.split_last()
        && indexed_call(call)
    {
        // Argument setup can separate the mask and the call. No proof of
        // index liveness is needed: the linked dispatch uses actual x0.
        let count = (1..=prefix.len())
            .rev()
            .find_map(|n| bound(&prefix[..n], call.memory_index()))?;
        let base = cpu.gpr[call.memory_base().number()];
        return Some((base.wrapping_add(call.memory_displacement64()), None, count));
    }
    let [prefix @ .., load, add, jump] = instructions else {
        return None;
    };
    let dst = jump.op0_register();
    let base = load.memory_base();
    let index = load.memory_index();
    if jump.mnemonic() != M::Jmp
        || !dst.is_gpr64()
        || add.mnemonic() != M::Add
        || add.op0_register() != dst
        || !base.is_gpr64()
        || add.op1_register() != base
        || dst == base
        || load.mnemonic() != M::Movsxd
        || load.op0_register() != dst
        || load.op1_kind() != OpKind::Memory
        || load.memory_size().size() != 4
        || !index.is_gpr64()
        || load.memory_index_scale() != 4
        || matches!(load.segment_prefix(), R::FS | R::GS)
    {
        return None;
    }
    // GCC may hoist LEA outside the loop. In that case the current register
    // is useful only as a hint, and the same range and content checks apply.
    let (prefix, base_va) = match prefix {
        [rest @ .., lea]
            if lea.mnemonic() == M::Lea
                && lea.op0_register() == base
                && lea.is_ip_rel_memory_operand() =>
        {
            (rest, lea.ip_rel_memory_address())
        }
        _ => (prefix, cpu.gpr[base.number()]),
    };
    let (prefix, index) = match prefix {
        [rest @ .., mov]
            if mov.mnemonic() == M::Mov
                && mov.op0_register().is_gpr32()
                && mov.op0_register().full_register() == index
                && mov.op1_register().is_gpr32() =>
        {
            (rest, mov.op1_register().full_register())
        }
        _ => (prefix, index),
    };
    let count = bound(prefix, index)?;
    Some((
        base_va.wrapping_add(load.memory_displacement64()),
        Some(base_va),
        count,
    ))
}

impl Table {
    pub(super) fn detect(
        image: &Image,
        cpu: &Cpu,
        ip: u64,
        e: &Emit,
        dispatch: &mut Dispatch,
    ) -> Option<(Self, Option<Watch>)> {
        // The conditional may be in the predecessor. Try short suffixes
        // ending exactly at this transfer, including across region boundaries.
        let jump = Decoder::new(64, image.code(ip).ok()?, DecoderOptions::NONE).decode();
        if !(indexed_call(&jump) || jump.mnemonic() == M::Jmp && jump.op0_register().is_gpr64()) {
            return None;
        }
        // Only inspect the executable range containing the transfer. Start
        // decoders at potential CMP / AND opcodes or REX prefixes.
        let section = image.exec.iter().find(|r| r.contains(&ip))?;
        let begin = ip.saturating_sub(64).max(section.start);
        let window = image.code(begin).ok()?;
        let mut seq = [Instruction::default(); 7];
        for offset in (0..(ip - begin) as usize).rev() {
            let bytes = window.get(offset..)?;
            if !matches!(bytes.first(), Some(0x25 | 0x3d | 0x40..=0x4f | 0x81 | 0x83)) {
                continue;
            }
            let mut decoder =
                Decoder::with_ip(64, bytes, begin + offset as u64, DecoderOptions::NONE);
            for n in 0..seq.len() {
                decoder.decode_out(&mut seq[n]);
                if seq[n].is_invalid() || seq[n].ip() > ip {
                    break;
                }
                if seq[n].ip() == ip {
                    if let Some((table, base, count)) = pattern(&seq[..=n], cpu)
                        && let Some(bytes) =
                            readonly(image, table, count * if base.is_some() { 4 } else { 8 })
                        && let Some(mut targets) = Self::read(image, bytes, base)
                    {
                        if count.is_power_of_two()
                            && !e.startup
                            && !crate::jit2::stats::enabled()
                            && image.mem.on_code_write.is_none()
                            && let Some(relative) = slot(e, &seq[..=n], base)
                            && dispatch.track(image, table..table + bytes.len() as u64)
                        {
                            let mut code = Vec::new();
                            let leaves = Leaves::prepare(image, dispatch, e, &targets, &mut code);
                            let watch = Watch {
                                code,
                                address: table,
                                bytes: bytes.to_vec(),
                            };
                            return Some((
                                Self {
                                    targets,
                                    leaves,
                                    dispatch: DispatchKind::BySlot {
                                        address: table,
                                        relative,
                                    },
                                },
                                Some(watch),
                            ));
                        }
                        targets.sort_unstable();
                        targets.dedup();
                        let delta = targets.last()? - targets[0];
                        if delta >= MAX_SPAN {
                            return None;
                        }
                        let span = (delta as usize + 1).next_power_of_two();
                        return Some((
                            Self {
                                targets,
                                leaves: None,
                                dispatch: DispatchKind::ByTarget { span },
                            },
                            None,
                        ));
                    }
                    break;
                }
            }
        }
        None
    }

    fn read(image: &Image, bytes: &[u8], base: Option<u64>) -> Option<Vec<u64>> {
        let width = if base.is_some() { 4 } else { 8 };
        let mut targets = Vec::with_capacity(bytes.len() / width);
        for bytes in bytes.chunks_exact(width) {
            let target = if let Some(base) = base {
                let delta = i32::from_le_bytes(bytes.try_into().unwrap());
                base.checked_add_signed(i64::from(delta))?
            } else {
                u64::from_le_bytes(bytes.try_into().unwrap())
            };
            if target >= crate::pe::IMPORTS || image.code(target).is_err() {
                return None;
            }
            targets.push(target);
        }
        Some(targets)
    }

    pub(super) fn inline(&self) -> bool {
        self.leaves.is_some()
    }

    /// Finish an inlined call or a jump.
    pub(super) fn emit(mut self, b: &mut Builder, jump_ip: Option<u64>) {
        let slots = self.index(b);
        if let Some(leaves) = self.leaves {
            return leaves.emit(b);
        }
        let entries = dispatch_table(b, slots.len());
        for (i, target) in slots.into_iter().enumerate() {
            if let Some(target) = target {
                let poll = jump_ip.is_none_or(|ip| target <= ip);
                b.direct(entries + i, target, poll);
            }
        }
    }

    /// Call through a table placed behind the continuation.
    pub(super) fn call(mut self, b: &mut Builder) -> Calls {
        let slots = self.index(b);
        let adr = b.words.len();
        b.words.extend([
            0x10000003, // adr x3,entries
            0x8b010863, // add x3,x3,x1,lsl #2
            super::SAVE,
            0xd63f0060, // blr x3
        ]);
        Calls { adr, slots }
    }

    // Check the dispatch and leave its table index in x1.
    fn index(&mut self, b: &mut Builder) -> Vec<Option<u64>> {
        let targets = std::mem::take(&mut self.targets);
        match self.dispatch {
            DispatchKind::BySlot { address, relative } => {
                // x6 is the actual address of the guest load. Rotate its
                // alignment bits into the range check, including on wrap.
                // A changed base for a relative table can shift the guest
                // destination even when the effective slot is unchanged.
                b.literal(1, address);
                b.words.push(0xcb0100c1); // sub x1,x6,x1
                let scale = if relative.is_some() { 2 } else { 3 };
                b.words.push(0x93c10021 | scale << 10); // ror x1,x1,#scale
                b.words
                    .push(0xd340fc22 | targets.len().trailing_zeros() << 16);
                if let Some((reg, expected)) = relative {
                    b.literal(3, expected);
                    b.words.push(0xca030003 | reg << 5); // eor x3,base,x3
                    b.words.push(0xaa030042); // orr x2,x2,x3
                }
                b.cb(2, true, 0);
                targets.into_iter().map(Some).collect()
            }
            DispatchKind::ByTarget { span } => {
                let first = targets[0];
                let shift = span.trailing_zeros();
                b.literal(1, first);
                b.words.extend([
                    0xcb010001,               // sub x1,x0,x1
                    0xd340fc22 | shift << 16, // lsr x2,x1,#log2(span)
                ]);
                b.cb(2, true, 0); // Also rejects unsigned underflow
                let mut slots = vec![None; span];
                for target in targets {
                    slots[(target - first) as usize] = Some(target);
                }
                slots
            }
        }
    }
}

pub(super) fn dispatch_table(b: &mut Builder, span: usize) -> usize {
    b.words.extend([
        0x10000063, // adr x3,entries
        0x8b010863, // add x3,x3,x1,lsl #2
        0xd61f0060, // br x3
    ]);
    let entries = b.words.len();
    for _ in 0..span {
        b.jump(0); // unrecognized address: leave with the real x0
    }
    entries
}
