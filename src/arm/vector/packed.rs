use super::*;

impl Emit {
    pub(super) fn packed_sequence(&mut self, i: &Instruction, size: usize) -> Result<()> {
        let ops: &[u32] = match i.mnemonic() {
            // SSHL and USHL inspect only the low byte of each count. Clamp dwords
            // with UMIN and mask the qword results when any count bit above 5 is set.
            M::Vpsllvd => &[0x4f010402, 0x6ea26c21, 0x6ea14402],
            M::Vpsrlvd => &[0x4f010402, 0x6ea26c21, 0x6ea0b821, 0x6ea14402],
            M::Vpsravd => &[0x4f010402, 0x6ea26c21, 0x6ea0b821, 0x4ea14402],
            M::Vpsllvq => &[0x6f7a0422, 0x4ee09842, 0x6ee14400, 0x4e201c42],
            M::Vpsrlvq => &[0x6f7a0422, 0x4ee09842, 0x6ee0b821, 0x6ee14400, 0x4e201c42],
            M::Addsubps | M::Vaddsubps => &[0x4ea1d402, 0x4e21d403, 0x6e0c2462, 0x6e1c6462],
            M::Addsubpd | M::Vaddsubpd => &[0x4ee1d402, 0x4e61d403, 0x6e184462],
            M::Maxps | M::Vmaxps => &[0x6ea1e402, 0x6e611c02],
            M::Minps | M::Vminps => &[0x6ea0e422, 0x6e611c02],
            M::Pmuldq | M::Vpmuldq => &[0x4e801800, 0x4e811821, 0x0ea1c002],
            M::Pmuludq | M::Vpmuludq => &[0x4e801800, 0x4e811821, 0x2ea1c002],
            M::Packsswb | M::Vpacksswb => &[0x0e214802, 0x4e214822],
            M::Packssdw | M::Vpackssdw => &[0x0e614802, 0x4e614822],
            M::Packuswb | M::Vpackuswb => &[0x2e212802, 0x6e212822],
            M::Packusdw | M::Vpackusdw => &[0x2e612802, 0x6e612822],
            M::Pmulhw | M::Vpmulhw => &[0x0e61c002, 0x4e61c003, 0x4e435842],
            M::Pmulhuw | M::Vpmulhuw => &[0x2e61c002, 0x6e61c003, 0x4e435842],
            // RSHRN preserves the wrapping -32768 * -32768 case.
            M::Pmulhrsw | M::Vpmulhrsw => &[0x0e61c002, 0x4e61c003, 0x0f118c42, 0x4f118c62],
            M::Pmaddwd | M::Vpmaddwd => &[0x0e61c002, 0x4e61c003, 0x4ea3bc42],
            // The unsigned/signed byte products fit in i16, but the pair sums must saturate.
            M::Pmaddubsw | M::Vpmaddubsw => &[
                0x2f08a402, 0x0f08a423, 0x4e639c42, 0x4e602842, 0x6f08a400, 0x4f08a421, 0x4e619c00,
                0x4e602800, 0x0e614842, 0x4e614802,
            ],
            M::Psadbw | M::Vpsadbw => &[0x6e217402, 0x6e202842, 0x6e602842, 0x6ea02842],
            M::Psignb | M::Vpsignb => return self.packed_sign(i, size, 0),
            M::Psignw | M::Vpsignw => return self.packed_sign(i, size, 1),
            M::Psignd | M::Vpsignd => return self.packed_sign(i, size, 2),
            M::Pshufb | M::Vpshufb => &[0x4f04e5e2, 0x4e221c21, 0x4e010002],
            _ => return self.lane_sequence(i, size),
        };
        self.binary_sequence(i, size, ops)
    }

    fn packed_sign(&mut self, i: &Instruction, size: usize, lane: u32) -> Result<()> {
        let width = lane << 22;
        let rhs = i.op_count() - 1;
        if i.op_kind(rhs) == Op::Register && i.op_register(rhs) == i.op_register(rhs - 1) {
            for half in 0..size as u32 / 16 {
                self.vload(i, rhs, 0, half, size)?;
                self.emit(0x4e20b802 | width); // ABS wraps the signed minimum.
                self.vstore(i, 2, half, size)?;
            }
            return Ok(());
        }
        // CMLT - CMGT gives -1, 0, or 1. MUL keeps the low bits of each lane.
        self.binary_sequence(
            i,
            size,
            &[
                0x4e208822 | width,
                0x4e20a823 | width,
                0x6e228462 | width,
                0x4e229c02 | width,
            ],
        )
    }

    pub(super) fn binary_sequence(
        &mut self,
        i: &Instruction,
        size: usize,
        ops: &[u32],
    ) -> Result<()> {
        let rhs = i.op_count() - 1;
        self.emit_pairs(i, size, rhs, false, |e, _| {
            e.words.extend_from_slice(ops);
            2
        })
    }

    pub(super) fn emit_pairs(
        &mut self,
        i: &Instruction,
        size: usize,
        rhs: u32,
        aligned: bool,
        emit: impl Fn(&mut Self, u32) -> u32,
    ) -> Result<()> {
        if i.op_kind(rhs) == Op::Memory {
            self.checked_vector_mem(i, size, false, aligned)?;
        }
        for half in 0..size as u32 / 16 {
            self.vload(i, rhs - 1, 0, half, size)?;
            if i.op_kind(rhs) == Op::Memory {
                self.emit(0x3dc001a1 | (half << 10));
            } else {
                self.vload(i, rhs, 1, half, size)?;
            }
            let result = emit(self, half);
            self.vstore(i, result, half, size)?;
        }
        Ok(())
    }
}

#[test]
fn avx2_shift_counts_are_full_unsigned_lanes() {
    let counts = [
        0,
        1,
        31,
        32,
        63,
        64,
        128,
        255,
        256,
        257,
        1 << 32,
        1 << 63,
        u64::MAX,
    ];
    for op in [0x47, 0x45, 0x46] {
        for qword in [false, true] {
            if qword && op == 0x46 {
                continue;
            }
            let bits = if qword { 64 } else { 32 };
            let mask = u64::MAX >> (64 - bits);
            for wide in [false, true] {
                for src in [0xc2, 3] {
                    for dst in [0, 1, 2] {
                        let prefix = 0x71 | if wide { 4 } else { 0 } | if qword { 128 } else { 0 };
                        let code = [0xc4, 0xe2, prefix, op, src | dst << 3, 0xc3];
                        let mut v = crate::tests::vm(&code);
                        let addr = v.image.gs + 0x401;
                        let p = v.image.offset(addr, 32).unwrap();
                        v.cpu.gpr[3] = addr;
                        for phase in 0..counts.len() {
                            let mut input = [0; 4];
                            let mut shift = [0u64; 4];
                            let mut result = [0; 4];
                            for j in 0..256 / bits {
                                let index = j * bits / 64;
                                let offset = j * bits % 64;
                                let value =
                                    (0x8123_4567_f000_0001u64.rotate_left((j * 7) as u32)) & mask;
                                let count = counts[(phase + j) % counts.len()] & mask;
                                input[index] |= value << offset;
                                shift[index] |= count << offset;
                                if !wide && index >= 2 {
                                    continue;
                                }
                                let out = match op {
                                    0x46 => ((value as i32) >> count.min(31)) as u32 as u64,
                                    _ if count >= bits as u64 => 0,
                                    0x47 => (value << count) & mask,
                                    _ => value >> count,
                                };
                                result[index] |= out << offset;
                            }
                            v.cpu.ymm[0] = [u64::MAX; 4];
                            v.cpu.ymm[1] = input;
                            v.cpu.ymm[2] = shift;
                            for (out, x) in v.image.mem[p..p + 32]
                                .as_chunks_mut::<8>()
                                .0
                                .iter_mut()
                                .zip(shift)
                            {
                                out.copy_from_slice(&x.to_le_bytes());
                            }
                            let mut expected = v.cpu.ymm;
                            expected[dst as usize] = result;
                            v.cpu.set_flags(0x8d5);
                            let flags = v.cpu.flags();
                            v.run().unwrap();
                            assert_eq!(v.cpu.ymm, expected, "{code:x?} phase={phase}");
                            assert_eq!(v.cpu.flags(), flags);
                        }
                    }
                }
            }
        }
    }
}
