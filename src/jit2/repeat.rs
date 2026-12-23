use super::{Cpu, Emit, Instruction, M, R, offset_of};
use iced_x86::OpKind;

fn string_access(e: &mut Emit, op: u32) {
    if crate::tso::order_bulk() {
        e.access(op);
    } else {
        e.raw_access(op);
    }
}

pub(super) fn emit(e: &mut Emit, i: &Instruction) -> bool {
    let copy = matches!(i.mnemonic(), M::Movsb | M::Movsw | M::Movsd | M::Movsq);
    if !(copy || matches!(i.mnemonic(), M::Stosb | M::Stosw | M::Stosd | M::Stosq))
        || i.op0_kind() != OpKind::MemoryESRDI
        || matches!(i.segment_prefix(), R::FS | R::GS)
    {
        return false;
    }
    let n = i.memory_size().size() as u32;
    let rep = i.has_rep_prefix() || i.has_repne_prefix();
    let begin = e.words.len();
    if rep {
        e.emit(0xb4000009);
    }
    e.emit(0xf9400383 | (offset_of!(Cpu, user_flags) as u32 / 8) << 10);
    e.imm(4, n as u64);
    e.emit(0x36500043); // tbz w3,#10,forward
    e.emit(0xcb0403e4); // neg x4,x4
    if rep && super::memory::in_vm() {
        preflight(e, copy, n);
    }
    let done = rep.then(|| bulk(e, copy, n));
    let body = e.words.len();
    let op = 0x38206b60 | n.trailing_zeros() << 30;
    let access = if rep { string_access } else { Emit::fault };
    if copy {
        access(e, op | 1 << 22 | 14 << 16);
    }
    access(e, op | 15 << 16 | if copy { 0 } else { 8 });
    if copy {
        e.emit(0x8b0401ce);
    }
    e.emit(0x8b0401ef);
    if let Some(at) = done {
        e.emit(0xd1000529);
        e.emit(0xb5000009 | ((body as u32).wrapping_sub(e.words.len() as u32) & 0x7ffff) << 5);
        e.words[at] |= ((e.words.len() - at) as u32) << 5;
        e.words[begin] |= ((e.words.len() - begin) as u32) << 5;
    }
    true
}

// A fixed forward REP on a stable mapping touches at most two pages. Probe
// both endpoints before issuing stores. On rejection the whole instruction
// can be replayed with the original indices and flags, including DF.
pub(super) fn fixed(e: &mut Emit, nodes: &[super::ir::Node]) -> bool {
    let op = &nodes[e.count].inst;
    if !matches!(op.mnemonic(), M::Stosb | M::Movsb)
        || !op.has_rep_prefix()
        || op.op0_kind() != OpKind::MemoryESRDI
        || matches!(op.segment_prefix(), R::FS | R::GS)
        || !super::memory::stable_mapping()
    {
        return false;
    }
    let Some(def) = nodes[..e.count]
        .iter()
        .rev()
        .find(|node| node.defs.iter().any(|v| v.slot == super::ir::Slot::Gpr(1)))
    else {
        return false;
    };
    if def.skip
        || def.inst.mnemonic() != M::Mov
        || !matches!(def.inst.op0_register(), R::ECX | R::RCX)
    {
        return false;
    }
    let Ok(size) = def.inst.try_immediate(1) else {
        return false;
    };
    if !(128..=4096).contains(&size) || size % 128 != 0 {
        return false;
    }
    let copy = op.mnemonic() == M::Movsb;
    e.ip = op.ip();
    e.emit(0xf9400383 | (offset_of!(Cpu, user_flags) as u32 / 8) << 10);
    e.emit(0x36500043); // tbz w3,#10,+8
    e.exit(super::ExitKind::Bail(e.ip), None);
    // With a shared backing page the virtual distance alone cannot
    // disprove overlap. Only distances 1..31 can feed a single LDP.
    if copy {
        e.emit(0xcb0e01e5);
        e.emit(0x92402ca5);
        e.emit(0xb4000085); // cbz x5,+16
        e.emit(0xd10080a5); // sub x5,x5,#32
        e.emit(0xb6f80045); // tbz x5,#63,+8
        e.exit(super::ExitKind::Bail(e.ip), None);
        e.emit(0x8b0e0365); // add x5,x27,x14
        string_access(e, 0x394000bf);
        string_access(e, 0x394000bf | ((size as u32 - 1) << 10));
    } else {
        e.emit(0x4e010d00); // dup v0.16b,w8
    }
    e.emit(0x8b0f0366);
    e.emit(0x910000c1 | ((size as u32 - 1) << 10));
    for addr in [6, 1] {
        string_access(e, 0x085f7c02 | addr << 5);
        string_access(e, 0x08037c02 | addr << 5);
        e.emit(0x35ffffc3);
    }
    e.imm(1, size / 128);
    let start = e.words.len();
    for pair in 0..4 {
        if copy {
            string_access(e, 0xad4004a0 | pair << 16);
            string_access(e, 0xad0004c0 | pair << 16);
        } else {
            string_access(e, 0xad0000c0 | pair << 16);
        }
    }
    if copy {
        e.emit(0x910200a5);
    }
    e.emit(0x910200c6);
    e.emit(0xd1000421);
    e.emit(0xb5000001 | ((start.wrapping_sub(e.words.len()) as u32 & 0x7ffff) << 5));
    if copy {
        e.emit(0xcb1b00ae); // sub x14,x5,x27
    }
    e.emit(0xcb1b00cf);
    e.emit(0xaa1f03e9);
    true
}

// REP may span multiple pages. Probe the low address, each intervening
// page and the last byte before touching the guest registers. Use an
// exclusive byte pair for write permission without changing memory.
fn preflight(e: &mut Emit, copy: bool, n: u32) {
    e.emit(0xd340fd21 | ((26 - n.trailing_zeros()) << 16)); // lsr x1,x9,#limit
    e.emit(0xb4000041);
    e.exit(super::ExitKind::Bail(e.ip), None);
    e.emit(0xd1000526);
    e.emit(0x9b047cc6); // x6 = (count-1) * signed stride
    for va in if copy { 14..=15 } else { 15..=15 } {
        e.emit(0x8b000360 | va << 16); // add x0,x27,va
        e.emit(0x8b060001); // add x1,x0,x6
        e.emit(0x36f80084); // tbz x4,#63,forward
        e.emit(0xaa0003e2);
        e.emit(0xaa0103e0);
        e.emit(0xaa0203e1);
        if n > 1 {
            e.emit(0x91000021 | (n - 1) << 10);
        }
        let probe = |e: &mut Emit, base: u32| {
            if va == 15 {
                string_access(e, 0x085f7c02 | base << 5); // ldxrb w2,[base]
                string_access(e, 0x08037c02 | base << 5); // stxrb w3,w2,[base]
                e.emit(0x35ffffc3);
            } else {
                string_access(e, 0x3940001f | base << 5); // ldrb wzr,[base]
            }
        };
        probe(e, 1);
        let top = e.words.len();
        probe(e, 0);
        e.emit(0x91400400); // add x0,x0,#4096
        e.emit(0xcb000022); // sub x2,x1,x0
        e.emit(0xb6f80002 | (top.wrapping_sub(e.words.len()) as u32 & 0x3fff) << 5);
    }
}

// The preflight covers the full span while mappings are stable. With other
// threads, confine each store batch to one page so a newly armed watch can
// resume at the current RSI, RDI and RCX. No comparison touches NZCV.
fn bulk(e: &mut Emit, copy: bool, n: u32) -> usize {
    let mut slow = vec![e.words.len()];
    e.emit(0xb7f80004); // tbnz x4,#63,backwards
    if copy {
        e.emit(0xcb0e01e5); // sub x5,x15,x14
        e.emit(0x92402ca5); // and x5,x5,#4095, including shared aliases
        e.emit(0xb4000065); // identical offsets are safe
        e.emit(0xd10400a5); // sub x5,x5,#256
        slow.push(e.words.len());
        e.emit(0xb7f80005);
    } else {
        e.emit(0x4e000d00 | n << 16); // dup v0.<lane>,x8
    }
    let stable = super::memory::stable_mapping();
    let shift = 8 - n.trailing_zeros();
    let restart = e.words.len();
    e.emit(0xd340fd21 | shift << 16); // lsr x1,x9,#shift
    slow.push(e.words.len());
    e.emit(0xb4000001);
    let cross = if stable {
        None
    } else {
        e.emit(0x92402de5); // and x5,x15,#4095
        e.emit(0x9103fca5); // add x5,x5,#255
        e.emit(0x37600005); // tbnz w5,#12,small
        Some(e.words.len() - 1)
    };
    let top = e.words.len();
    if copy {
        e.emit(0x8b0e0365); // add x5,x27,x14
    }
    e.emit(0x8b0f0366); // add x6,x27,x15
    if copy {
        for k in 0..8 {
            string_access(e, 0xad4000a0 | (k << 16) | ((2 * k + 1) << 10) | (2 * k));
        }
    }
    for k in 0..8 {
        let pair = if copy {
            ((2 * k + 1) << 10) | (2 * k)
        } else {
            0
        };
        string_access(e, 0xad0000c0 | k << 16 | pair);
    }
    if copy {
        e.emit(0x910401ce);
    }
    e.emit(0x910401ef);
    e.emit(0xd1000129 | (256 / n) << 10);
    if let Some(cross) = cross {
        e.emit(0x14000000 | (restart.wrapping_sub(e.words.len()) as u32 & 0x03ffffff));
        let at = e.words.len();
        e.words[cross] |= ((at - cross) as u32) << 5;
        // At a page edge, finish with aligned vectors, including the last
        // partial batch. An unaligned vector could straddle a protected page.
        e.emit(0x92400de5); // and x5,x15,#15
        slow.push(e.words.len());
        e.emit(0xb5000005);
        let small = e.words.len();
        e.emit(0xd340fd25 | (4 - n.trailing_zeros()) << 16);
        slow.push(e.words.len());
        e.emit(0xb4000005);
        if copy {
            string_access(e, 0x3cee6b60);
        }
        string_access(e, 0x3caf6b60);
        if copy {
            e.emit(0x910041ce);
        }
        e.emit(0x910041ef);
        e.emit(0xd1000129 | (16 / n) << 10);
        e.emit(0x92402de5); // start a new full batch on the next page
        e.emit(0xb5000005 | (small.wrapping_sub(e.words.len()) as u32 & 0x7ffff) << 5);
        e.emit(0x14000000 | (restart.wrapping_sub(e.words.len()) as u32 & 0x03ffffff));
    } else {
        e.emit(0xd1000421); // sub x1,x1,#1
        e.emit(0xb5000001 | (top.wrapping_sub(e.words.len()) as u32 & 0x7ffff) << 5);
    }
    let done = e.words.len();
    for at in slow {
        e.words[at] |= ((done - at) as u32) << 5;
    }
    e.emit(0xb4000009); // cbz x9,done
    done
}

// Each iteration commits only after both potential reads succeed. On a
// cross-page fault, RCX, the indices and the previous comparison are live.
pub(super) fn read(e: &mut Emit, i: &Instruction) -> bool {
    let load = matches!(i.mnemonic(), M::Lodsb | M::Lodsw | M::Lodsd | M::Lodsq);
    let scan = matches!(i.mnemonic(), M::Scasb | M::Scasw | M::Scasd | M::Scasq);
    if !i.is_string_instruction()
        || (scan && i.op1_kind() != OpKind::MemoryESRDI)
        || (load && i.op1_kind() != OpKind::MemorySegRSI)
        || (!load
            && !scan
            && !(i.op0_kind() == OpKind::MemorySegRSI
                && i.op1_kind() == OpKind::MemoryESRDI
                && matches!(i.mnemonic(), M::Cmpsb | M::Cmpsw | M::Cmpsd | M::Cmpsq)))
        || matches!(i.segment_prefix(), R::FS | R::GS)
    {
        return false;
    }
    let width = i.memory_size().size() as u32;
    let rep = i.has_rep_prefix() || i.has_repne_prefix();
    let start = e.words.len();
    if rep {
        e.emit(0xb4000009);
        e.imm(5, 65536);
    }
    e.emit(0xf9400383 | ((offset_of!(Cpu, user_flags) / 8) as u32) << 10);
    e.imm(4, width as u64);
    e.emit(0x36500043);
    e.emit(0xcb0403e4);
    let body = e.words.len();
    let op = 0x38606b60 | width.trailing_zeros() << 30;
    if scan {
        e.mov(0, 8)
    } else {
        e.fault(op | 14 << 16);
    }
    if load {
        match width {
            8 => e.mov(8, 0),
            4 => e.emit(0x2a0003e8),
            _ => e.emit(0xb3400008 | (width * 8 - 1) << 10),
        }
    } else {
        e.fault(op | 15 << 16 | 1);
        e.emit(0x4a010002); // eor w2,w0,w1
        if width < 4 {
            let shift = 32 - width * 8;
            e.emit(0x4b01001d); // sub w29,w0,w1
            e.emit(0x2a0003e3 | shift << 10);
            e.emit(0x6b01007f | shift << 10);
        } else {
            e.emit(if width == 8 { 0xeb01001d } else { 0x6b01001d });
        }
        e.emit(0xb3607c5d); // bfi x29,x2,#32,#32
        e.emit(0x8b0401ef);
    }
    if !scan {
        e.emit(0x8b0401ce);
    }
    if rep {
        e.emit(0xd1000529);
        let end = e.words.len();
        e.emit(0xb4000009);
        if !load {
            e.emit(0x54000000 | u32::from(!i.has_repne_prefix()));
        }
        e.emit(0xd10004a5);
        e.emit(0xb5000005 | (((body.wrapping_sub(e.words.len()) as u32) & 0x7ffff) << 5));
        e.exit(super::ExitKind::Direct(i.ip()), None);
        let done = e.words.len();
        for at in [start, end] {
            e.words[at] |= ((done - at) as u32) << 5;
        }
        if !load {
            e.words[end + 1] |= ((done - end - 1) as u32) << 5;
        }
    }
    true
}

#[test]
fn repeated_spans_preserve_direction_overlap_flags_and_tails() {
    use super::{compile, flow, memory};
    let image = crate::pe::Image::parse(&crate::tests::pe(&[0xc3])).unwrap();
    for stable in [false, true] {
        for (op, width) in [(0xa4, 1), (0xaa, 1), (0xa5, 4), (0xab, 4)] {
            let code = [0xf3, op];
            let build = || {
                compile(
                    0,
                    |ip| Some(code.get(ip as usize..)?.to_vec()),
                    |_, _| false,
                )
                .unwrap()
            };
            let e = if stable {
                memory::with_image(&image, build)
            } else {
                build()
            };
            let p = flow::publish_once(&e);
            for (start, dest, n, back) in [
                (16, 4112, 4096 / width as u64, false),
                (15, 4113, 4131 / width as u64, false),
                (16, 4112, 1024, false),
                (1024, 4096, 1024, false),
                (32, 256, 700, false),
                (32, 33, 512, false),
                (256, 512, 0, false),
                (4096, 8192, 130, true),
                (16, 4000, 123, false),
                (32, 4096, 63, false),
                (4000, 1024, 172, false),
            ] {
                let mut mem = std::array::from_fn::<_, 16384, _>(|k| (k ^ k >> 8) as u8);
                let mut expected = mem;
                let mut cpu = Cpu::default();
                cpu.set_flags(0x8d5 | if back { 1024 } else { 0 });
                let flags = cpu.flags();
                cpu.gpr[0] = 0x12345678;
                cpu.gpr[1] = n;
                cpu.gpr[6] = start;
                cpu.gpr[7] = dest;
                let (mut src, mut dst) = (start as usize, dest as usize);
                let delta = if back {
                    usize::wrapping_neg(width)
                } else {
                    width
                };
                for _ in 0..n {
                    if op < 0xaa {
                        expected.copy_within(src..src + width, dst);
                        src = src.wrapping_add(delta);
                    } else {
                        expected[dst..dst + width]
                            .copy_from_slice(&cpu.gpr[0].to_le_bytes()[..width]);
                    }
                    dst = dst.wrapping_add(delta);
                }
                assert_eq!(unsafe { p.run(&mut cpu, mem.as_mut_ptr()) }, 2);
                assert_eq!(
                    (cpu.gpr[1], cpu.gpr[6], cpu.gpr[7], cpu.flags()),
                    (0, src as u64, dst as u64, flags)
                );
                assert!(mem == expected, "{op:x} {start} {dest} {n} {back}");
            }
        }
    }
}

#[test]
fn string_reads_stop_on_the_first_match_or_mismatch() {
    use super::{compile, flow};
    for (bytes, rcx, src, dst, zero, al) in [
        (&[0xf3, 0xa6][..], 1, 3, 11, false, 0),
        (&[0x66, 0xf2, 0xaf], 2, 0, 12, true, 0x0405),
        (&[0xac], 4, 1, 8, false, 1),
        (&[0x48, 0xad], 4, 8, 8, false, 1),
    ] {
        let emit = compile(
            0,
            |ip| Some(bytes.get(ip as usize..)?.to_vec()),
            |_, _| false,
        )
        .unwrap();
        let code = flow::publish_once(&emit);
        let mut buf = [1, 2, 3, 4, 5, 6, 7, 8, 1, 2, 5, 4, 0, 0, 0, 0];
        let mut cpu = Cpu::default();
        cpu.gpr[0] = if bytes.contains(&0xaf) { 0x405 } else { 0 };
        cpu.gpr[1] = 4;
        cpu.gpr[7] = 8;
        assert_eq!(
            unsafe { code.run(&mut cpu, buf.as_mut_ptr()) },
            bytes.len() as u64
        );
        assert_eq!((cpu.gpr[1], cpu.gpr[6], cpu.gpr[7]), (rcx, src, dst));
        assert_eq!(cpu.flags() & 64 != 0, zero);
        assert_eq!(cpu.gpr[0] & 255, al & 255);
    }
}

#[test]
fn fixed_transfer_replays_overlaps_and_direction_changes() {
    for count in [128u32, 256, 4096] {
        for op in [0xa4, 0xaa] {
            let mut code = vec![0xb9];
            code.extend(count.to_le_bytes());
            code.extend([0xf3, op, 0xc3]);
            for (distance, backwards) in [
                (1, false),
                (31, false),
                (32, false),
                (4096, false),
                (1, true),
            ] {
                let run = |optimized: bool| {
                    let mut v = crate::tests::vm(&code);
                    v.tier2 = optimized.then(|| Box::new(super::flow::Flow::new(0)));
                    let src = v.image.stack - 16387;
                    let start = v.image.offset(src, 8192).unwrap();
                    for (i, byte) in v.image.mem[start..start + 8192].iter_mut().enumerate() {
                        *byte = (i ^ (i >> 6)) as u8;
                    }
                    v.cpu.gpr[0] = 0x55;
                    v.cpu.gpr[6] = src + if backwards { u64::from(count - 1) } else { 0 };
                    v.cpu.gpr[7] = v.cpu.gpr[6] + distance;
                    v.cpu.set_flags(0x8d5 | if backwards { 0x400 } else { 0 });
                    v.run().unwrap();
                    (
                        v.cpu.gpr,
                        v.cpu.flags(),
                        v.image.mem[start..start + 8192].to_vec(),
                    )
                };
                assert_eq!(
                    run(true),
                    run(false),
                    "{op:x} {count} {distance} {backwards}"
                );
            }
        }
    }
}
