use super::*;

// The last iteration goes through the ordinary block to publish flags and the branch.
const BATCH: u32 = 32;
const STEPS: u32 = BATCH - 1;

struct Stream {
    cursor: R,
    counter: R,
    delta: u32,
    double: bool,
    setup: Emit,
    body: Emit,
    retry: Vec<usize>,
    pointer: u32,
    advances: bool,
    loaded: u16,
    dirty: u16,
    upper: [u16; 16],
}

impl Stream {
    fn compile(ip: u64, bytes: &[u8], count: u64, tso: bool) -> Option<Emit> {
        if !(5..=32).contains(&count) {
            return None;
        }
        let mut decoder = Decoder::with_ip(64, bytes, ip, DecoderOptions::NONE);
        let first = decoder.decode();
        if !first.op0_register().is_xmm() && !first.op1_register().is_xmm() {
            return None;
        }
        let mut ops = Vec::with_capacity(count as usize);
        ops.push(first);
        ops.extend(decoder);
        let [body @ .., step, dec, branch] = ops.as_slice() else {
            return None;
        };
        let counter = dec.op0_register();
        let cursor = step.op0_register();
        if ops.len() as u64 != count
            || branch.mnemonic() != M::Jne
            || branch.near_branch_target() != ip
            || !(counter.is_gpr32() || counter.is_gpr64())
            || !cursor.is_gpr64()
            || cursor == counter.full_register()
            || step.mnemonic() != M::Add
        {
            return None;
        }
        match dec.mnemonic() {
            M::Dec => {}
            M::Sub if dec.try_immediate(1).ok()? == 1 => {}
            M::Add if dec.try_immediate(1).ok()? == u64::MAX => {}
            M::Add if counter.is_gpr32() && dec.try_immediate(1).ok()? == u64::from(u32::MAX) => {}
            _ => return None,
        }
        let delta = u32::try_from(step.try_immediate(1).ok()?).ok()?;
        if !(1..=16).contains(&delta) {
            return None;
        }
        let double = match body
            .iter()
            .find(|op| op.op0_kind() == Op::Memory)?
            .mnemonic()
        {
            M::Movss => false,
            M::Movsd => true,
            _ => return None,
        };
        let mut stream = Self {
            cursor,
            counter,
            delta,
            double,
            setup: Emit {
                tso,
                ..Default::default()
            },
            body: Emit::default(),
            retry: Vec::new(),
            pointer: A,
            advances: false,
            loaded: 0,
            dirty: 0,
            upper: std::array::from_fn(|i| 1 << i),
        };
        stream.setup.get(A, slot(counter).ok()?);
        // Only try once per batch, including on mappings which always require slow stores.
        stream.setup.emit(0x720000bf | ((BATCH.ilog2() - 1) << 10)); // tst w5, #31
        stream.retry_if(0x54000001);
        stream.setup.emit(0xf100029f | (BATCH << 10)); // cmp x20, #32
        stream.retry_if(0x54000003);
        for op in body {
            stream.operation(op)?;
        }
        stream.finish(count as u32)
    }

    fn retry_if(&mut self, branch: u32) {
        self.retry.push(self.setup.words.len());
        self.setup.emit(branch);
    }

    fn xmm(&mut self, r: R) -> Option<u32> {
        if !r.is_xmm() {
            return None;
        }
        let index = reg(r).ok()?;
        let n = r.number() as u32;
        if self.loaded & (1 << n) == 0 {
            self.setup.emit(0x3dc00000 | (index << 10) | (16 + n));
            self.loaded |= 1 << n;
        }
        Some(16 + n)
    }

    fn memory(&mut self, i: &Instruction, store: bool, v: u32) -> Option<()> {
        let base = i.memory_base();
        let index = i.memory_index();
        let width = if self.double { 8 } else { 4 };
        // x5..x10 survive the speculative probes. Each stream has its own post-index.
        if self.pointer > 10
            || i.memory_size().size() != width
            || !matches!(base, R::RIP | R::None) && !base.is_gpr64()
            || index != R::None && !index.is_gpr64()
            || [base, index].contains(&self.counter.full_register())
        {
            return None;
        }
        let stride = self.delta
            * (u32::from(base == self.cursor)
                + i.memory_index_scale() * u32::from(index == self.cursor));
        let span = width + (STEPS * stride) as usize;
        if span > 512 {
            return None;
        }
        self.advances |= stride != 0;
        self.setup.address(i, true).ok()?;
        self.setup.probe(span, store);
        self.setup.mov(self.pointer, PTR);
        let op = if store { 0xbc000000 } else { 0xbc400000 };
        let offset = if stride == 0 {
            0
        } else {
            0x400 | (stride << 12)
        };
        // Only the probes go through Emit::access. Order the post-indexed
        // operations in the loop itself, including across the back edge.
        let full = self.setup.tso && diagnostic_fences();
        if full {
            self.body.emit(order::ISH);
        }
        self.body
            .emit(op | (u32::from(self.double) << 30) | offset | (self.pointer << 5) | v);
        if full {
            self.body.emit(order::ISH);
        }
        self.pointer += 1;
        Some(())
    }

    fn operation(&mut self, i: &Instruction) -> Option<()> {
        if i.encoding() != EncodingKind::Legacy
            || i.segment_prefix() != R::None
            || i.has_lock_prefix()
        {
            return None;
        }
        let m = i.mnemonic();
        let store = i.op0_kind() == Op::Memory;
        let load = i.op1_kind() == Op::Memory;
        let scalar_move = matches!(m, M::Movss | M::Movsd);
        let packed = matches!(
            m,
            M::Movaps | M::Movapd | M::Movups | M::Movupd | M::Xorps | M::Xorpd
        );
        if packed {
            if store || load {
                return None;
            }
        } else if self.double != matches!(m, M::Movsd | M::Mulsd | M::Divsd | M::Addsd | M::Subsd) {
            return None;
        }
        if store {
            if !scalar_move {
                return None;
            }
            let src = self.xmm(i.op1_register())?;
            return self.memory(i, true, src);
        }
        let dst = self.xmm(i.op0_register())?;
        let id = (dst - 16) as usize;
        self.dirty |= 1 << id;
        if load && scalar_move {
            self.upper[id] = 0;
            return self.memory(i, false, dst);
        }
        let src = if load {
            self.memory(i, false, 0)?;
            0
        } else {
            self.xmm(i.op1_register())?
        };
        if packed || scalar_move {
            if matches!(m, M::Xorps | M::Xorpd) {
                self.upper[id] ^= self.upper[(src - 16) as usize];
                self.body.rr(0x6e201c00, dst, dst, src);
            } else {
                if packed {
                    self.upper[id] = self.upper[(src - 16) as usize];
                }
                self.body.rr(0x4ea01c00, dst, src, src);
            }
        } else {
            self.body.rr(
                scalar::scalar_op(m)? | (u32::from(self.double) << 22),
                dst,
                dst,
                src,
            );
        }
        Some(())
    }

    fn finish(mut self, count: u32) -> Option<Emit> {
        if !self.advances {
            return None;
        }
        let e = &mut self.setup;
        e.imm(11, STEPS.into());
        let back = e.words.len();
        e.words.append(&mut self.body.words);
        e.emit(0xf100056b); // subs x11, x11, #1
        e.emit(0x54000001 | (((back.wrapping_sub(e.words.len()) as u32) & 0x7ffff) << 5));

        // Only the low lane feeds arithmetic or memory. Rebuild the others once, provided
        // each output is zero or copies a lane group invariant across all iterations.
        for (x, &hi) in self.upper.iter().enumerate() {
            if self.dirty & (1 << x) == 0 {
                continue;
            }
            let d = 16 + x as u32;
            let index = 13 + 2 * x as u32;
            if hi == 1 << x {
                let store = if self.double {
                    0xfd000000 | (index << 11)
                } else {
                    0xbd000000 | (index << 12)
                };
                e.emit(store | d);
                continue;
            }
            if hi == 0 {
                let copy = if self.double { 0x1e604000 } else { 0x1e204000 };
                e.emit(copy | (d << 5));
            } else {
                let source = hi.trailing_zeros();
                if !hi.is_power_of_two() || self.upper[source as usize] != hi {
                    return None;
                }
                e.emit(0x3dc00000 | ((13 + source * 2) << 10));
                let insert = if self.double { 0x6e080400 } else { 0x6e040400 };
                e.emit(insert | (d << 5));
            }
            e.emit(0x3d800000 | (index << 10));
        }
        let ptr = slot(self.cursor).ok()?;
        let cnt = slot(self.counter).ok()?;
        e.get(A, ptr);
        e.get(B, cnt);
        e.emit(0x910000a5 | ((self.delta * STEPS) << 10));
        let sub = if self.counter.is_gpr32() {
            0x510000c6
        } else {
            0xd10000c6
        };
        e.emit(sub | (STEPS << 10));
        e.put(ptr, A);
        e.put(cnt, B);
        e.emit(0xd1000294 | (STEPS << 10));
        e.emit(0x910002b5 | ((STEPS * count) << 10));

        let end = e.words.len();
        for site in self.retry {
            let delta = (end - site) as u32;
            if e.words[site] == 0 {
                e.words[site] = 0x14000000 | delta;
            } else {
                e.words[site] |= delta << 5;
            }
        }
        e.retry_at(0, end);
        Some(self.setup)
    }
}

impl Emit {
    pub(in crate::arm) fn scalar_loop(&mut self, offset: usize, bytes: &[u8]) {
        if let Some(mut prefix) = Stream::compile(self.entry, bytes, self.count, self.tso) {
            let size = prefix.words.len();
            for site in &mut self.faults {
                site.word += size;
            }
            for site in &mut prefix.faults {
                site.word += offset;
            }
            self.faults.append(&mut prefix.faults);
            self.words.append(&mut prefix.words);
            self.words[offset..].rotate_right(size);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::vm;

    fn filter(double: bool, dec: &[u8]) -> Vec<u8> {
        let s = if double { 0xf2 } else { 0xf3 };
        let step = if double { 8 } else { 4 };
        let mut code = vec![
            s, 0x0f, 0x10, 0x07, 0x0f, 0x57, 0xc4, s, 0x0f, 0x58, 0xc8, 0x0f, 0x28, 0xd1, s, 0x0f,
            0x59, 0x16, s, 0x0f, 0x10, 0xd8, s, 0x0f, 0x11, 0x14, 0x2f, 0x48, 0x83, 0xc7, step,
        ];
        code.extend(dec);
        code.extend([0x75, 0u8.wrapping_sub((code.len() + 2) as u8), 0xc3]);
        code
    }

    fn eligible(code: &[u8]) -> bool {
        let bytes = &code[..code.len() - 1];
        let count = Decoder::with_ip(64, bytes, 0, DecoderOptions::NONE)
            .into_iter()
            .count();
        Stream::compile(0, bytes, count as u64, false).is_some()
    }

    #[test]
    fn only_full_mode_fences_vector_streams() {
        for double in [false, true] {
            let code = filter(double, &[0xff, 0xcb]);
            let bytes = &code[..code.len() - 1];
            let count = Decoder::with_ip(64, bytes, 0, DecoderOptions::NONE)
                .into_iter()
                .count() as u64;
            for mode in 0..=2 {
                let e = crate::tso::with_mode(mode, || Stream::compile(0, bytes, count, mode != 0))
                    .unwrap();
                let mut accesses = Vec::new();
                for (at, &word) in e.words.iter().enumerate() {
                    // Unscaled or post-indexed LDR/STR S/D through x5..x10.
                    if word & 0xbfa00000 != 0xbc000000 || !(5..=10).contains(&(word >> 5 & 31)) {
                        continue;
                    }
                    let load = word & (1 << 22) != 0;
                    accesses.push(load);
                    if mode == 2 {
                        assert_eq!(e.words[at - 1], order::ISH);
                        assert_eq!(e.words[at + 1], order::ISH);
                    } else {
                        assert_ne!(e.words[at + 1], 0xd50339bf);
                        assert_ne!(e.words[at - 1], order::ISH);
                    }
                }
                assert_eq!(accesses, [true, true, false]);
            }
        }
    }

    #[test]
    fn counted_stream_preserves_lanes_aliases_flags_and_dispatch_budget() {
        for (double, dec) in [
            (false, &[0x83, 0xc3, 0xff][..]),
            (true, &[0x48, 0x83, 0xeb, 1]),
            (false, &[0xff, 0xcb]),
        ] {
            let code = filter(double, dec);
            assert!(eligible(&code));
            let width = if double { 8 } else { 4 };
            for (n, limit, distance) in [
                (31, 256, 0),
                (32, 256, 0),
                (33, 256, width),
                (64, 256, 1024),
                (65, 256, width),
                (64, 31, 1024),
                (64, 32, 1024),
                (64, 33, 1024),
                (0, 32, width),
            ] {
                let run = |chain| {
                    let mut v = vm(&code);
                    v.chain = chain;
                    v.limit = limit;
                    let base = crate::arm::TEST_PAGE;
                    let offset = crate::arm::test_region(&mut v.image, base, 4096, 4, 0);
                    for i in 0..100 {
                        let x = (i as f32 - 33.0) / 128.0;
                        let bits = if double {
                            f64::from(x).to_bits()
                        } else {
                            u64::from(x.to_bits())
                        };
                        let start = offset + i * (width as usize);
                        v.image.mem[start..start + width as usize]
                            .copy_from_slice(&bits.to_le_bytes()[..width as usize]);
                    }
                    v.cpu.gpr[3] = if double { n } else { 0xfeed_1234_0000_0000 | n };
                    v.cpu.gpr[5] = distance;
                    v.cpu.gpr[6] = base + width * 7;
                    v.cpu.gpr[7] = base;
                    v.cpu.set_flags(0x8d5);
                    for (i, q) in v.cpu.ymm.iter_mut().enumerate() {
                        *q = [
                            if double {
                                0.125f64.to_bits()
                            } else {
                                0x1234_0000_3e00_0000
                            },
                            i as u64 + 1,
                            29 + i as u64,
                            43,
                        ];
                    }
                    v.cpu.ymm[4][0] = if double { 1 << 63 } else { 1 << 31 };
                    let result = v.run();
                    assert_eq!(result.is_err(), limit <= n || n == 0);
                    (
                        result,
                        v.ip,
                        v.cpu,
                        v.blocks,
                        v.steps,
                        v.image.mem[offset..].to_vec(),
                    )
                };
                assert_eq!(run(true), run(false), "{double} {n} {limit} {distance}");
            }
        }
    }

    #[test]
    fn crossing_or_restricted_streams_replay_in_guest_order() {
        let code = filter(false, &[0xff, 0xcb]);
        for (input, output, protection) in [
            (4096 - 4 * 31, 0, 4),
            (0, 4096 - 4 * 31, 4),
            (0, 4096 - 4 * 63, 4),
            (0, 0, 2),
            (0, 0, 0x40),
        ] {
            let run = |chain| {
                let mut v = vm(&code);
                v.chain = chain;
                let base = crate::arm::TEST_PAGE;
                let dest = base + 0x10000;
                let offset = crate::arm::test_region(&mut v.image, base, 4096, 4, 0);
                let out = crate::arm::test_region(&mut v.image, dest, 4096, protection, 0);
                v.image.mem[offset..offset + 4096]
                    .as_chunks_mut::<4>()
                    .0
                    .fill(0.25f32.to_le_bytes());
                v.cpu.gpr[3] = 64;
                v.cpu.gpr[5] = dest + output - (base + input);
                v.cpu.gpr[6] = base;
                v.cpu.gpr[7] = base + input;
                let result = v.run();
                assert_eq!(result.is_ok(), protection == 0x40);
                if protection != 0x40 {
                    assert_eq!(
                        v.cpu.fault,
                        if protection == 2 {
                            dest
                        } else if input != 0 {
                            base + 4096
                        } else {
                            dest + 4096
                        }
                    );
                }
                (
                    result,
                    v.ip,
                    v.cpu,
                    v.blocks,
                    v.steps,
                    v.image.mem[out..].to_vec(),
                )
            };
            assert_eq!(run(true), run(false), "{input} {output} {protection}");
        }
    }

    #[test]
    fn stream_stops_before_the_first_write_to_a_readonly_page() {
        let code = filter(false, &[0xff, 0xcb]);
        for valid in [1, 17, 31, 32, 33, 63] {
            let run = |chain| {
                let mut v = vm(&code);
                v.chain = chain;
                let input = v.image.base + 0x2f000;
                let boundary = input + 4096;
                let output = boundary - 4 * valid;
                v.image.mem[0x2f000..0x31000].fill(0x35);
                v.image.protect_pages(boundary, boundary + 65536, 2);
                v.cpu.gpr[3] = 64;
                v.cpu.gpr[5] = output - input;
                v.cpu.gpr[6] = input;
                v.cpu.gpr[7] = input;
                assert!(v.run().is_err());
                assert_eq!(v.cpu.fault, boundary);
                assert_eq!(v.cpu.gpr[3], 64 - valid);
                assert_eq!(&v.image.mem[0x30000..0x30004], &[0x35; 4]);
                (v.ip, v.cpu, v.steps, v.image.mem[0x2f000..0x31000].to_vec())
            };
            assert_eq!(run(true), run(false));
        }
    }

    #[test]
    fn stream_rejects_changing_upper_sources_and_counter_based_addresses() {
        let code = filter(false, &[0xff, 0xcb]);
        for (at, replacement) in [
            (3, &[0x03][..]), // [rbx]
            (6, &[0xcc]),     // xorps xmm1,xmm4
            (7, &[0xf2]),     // addsd
            (14, &[0xf2]),    // mulsd
            (17, &[0x13]),    // [rbx]
            (21, &[0xe0]),    // movss xmm4,xmm0 (still preserves the upper lanes)
            (26, &[0x1f]),    // [rdi+rbx]
            (30, &[17]),
        ] {
            let mut m = code.clone();
            m[at..at + replacement.len()].copy_from_slice(replacement);
            assert_eq!(eligible(&m), at == 21, "{at}");
        }
        assert!(!eligible(&filter(false, &[0x83, 0xeb, 2])));
        assert!(!eligible(&filter(false, &[0x48, 0xff, 0xcf])));
    }
}
