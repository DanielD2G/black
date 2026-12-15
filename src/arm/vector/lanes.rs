use super::*;

impl Emit {
    pub(super) fn lane_sequence(&mut self, i: &Instruction, size: usize) -> Result<()> {
        let ops: &[u32] = match i.mnemonic() {
            M::Maxpd | M::Vmaxpd => &[0x6ee1e402, 0x6e611c02],
            M::Minpd | M::Vminpd => &[0x6ee0e422, 0x6e611c02],
            M::Phaddw | M::Vphaddw => &[0x4e61bc02],
            M::Phaddd | M::Vphaddd => &[0x4ea1bc02],
            M::Phaddsw | M::Vphaddsw => &[0x4e411802, 0x4e415803, 0x4e630c42],
            M::Phsubsw | M::Vphsubsw => &[0x4e411802, 0x4e415803, 0x4e632c42],
            M::Phsubw | M::Vphsubw => &[0x4e411802, 0x4e415803, 0x6e638442],
            M::Phsubd | M::Vphsubd => &[0x4e811802, 0x4e815803, 0x6ea38442],
            M::Hsubps | M::Vhsubps => &[0x4e811802, 0x4e815803, 0x4ea3d442],
            M::Hsubpd | M::Vhsubpd => &[0x4ec11802, 0x4ec15803, 0x4ee3d442],
            _ => return self.fused(i, size),
        };
        let rhs = i.op_count() - 1;
        self.emit_pairs(
            i,
            size,
            rhs,
            i.encoding() == EncodingKind::Legacy,
            |e, _| {
                e.words.extend_from_slice(ops);
                2
            },
        )
    }

    pub(super) fn packed_immediate(&mut self, i: &Instruction, size: usize) -> Result<()> {
        let rhs = i.op_count() - 2;
        let mask = u32::from(i.immediate8());
        self.emit_pairs(
            i,
            size,
            rhs,
            i.encoding() == EncodingKind::Legacy,
            |e, half| match i.mnemonic() {
                M::Pblendw | M::Vpblendw => e.blend(mask, 1),
                M::Blendps | M::Vblendps | M::Vpblendd => e.blend(mask >> (4 * half), 2),
                M::Blendpd | M::Vblendpd => e.blend(mask >> (2 * half), 3),
                M::Shufpd | M::Vshufpd => {
                    let select = mask >> (2 * half);
                    e.emit(0x6e080402 | ((select & 1) << 14));
                    e.emit(0x6e180422 | ((select & 2) << 13));
                    2
                }
                M::Palignr | M::Vpalignr => {
                    match mask {
                        0..=15 => e.emit(0x6e000022 | (mask << 11)),
                        16..=31 => {
                            e.emit(0x4f00e401);
                            e.emit(0x6e010002 | ((mask - 16) << 11));
                        }
                        _ => e.emit(0x4f00e402),
                    }
                    2
                }
                M::Dpps | M::Vdpps | M::Dppd | M::Vdppd => {
                    e.dot(mask, matches!(i.mnemonic(), M::Dppd | M::Vdppd));
                    2
                }
                M::Mpsadbw | M::Vmpsadbw => {
                    let select = mask >> (3 * half);
                    for lane in 0..4 {
                        let offset = (select & 4) + lane;
                        let byte = (select & 3) * 4 + lane;
                        e.emit(0x6e000003 | (offset << 11));
                        e.emit(0x0e010424 | (byte << 17));
                        e.emit(if lane == 0 { 0x2e247062 } else { 0x2e245062 });
                    }
                    2
                }
                _ => unreachable!(),
            },
        )
    }

    fn blend(&mut self, mask: u32, shift: u32) -> u32 {
        let lanes = 16 >> shift;
        let mask = mask & ((1_u32 << lanes) - 1);
        let dst = u32::from(mask.count_ones() > lanes / 2);
        for j in 0..lanes {
            if mask >> j & 1 != dst {
                let lane = j << shift;
                self.emit(
                    0x6e000400
                        | (1 << (16 + shift))
                        | (lane << 17)
                        | (lane << 11)
                        | ((1 - dst) << 5)
                        | dst,
                );
            }
        }
        dst
    }

    fn dot(&mut self, mask: u32, double: bool) {
        let precision = u32::from(double);
        let count = 4 >> precision;
        let clear = |lane: u32| 0x4e001fe0u32 | ((1 + 2 * lane) << (18 + precision));
        for j in 0..count {
            if mask & (16 << j) == 0 {
                self.emit(clear(j));
                self.emit(clear(j) | 1);
            }
        }
        self.emit(0x6e21dc02 | (precision << 22));
        self.emit(0x6e22d442 | (precision << 22));
        if !double {
            self.emit(0x6e22d442);
        }
        for j in 0..count {
            if mask & (1 << j) == 0 {
                self.emit(clear(j) | 2);
            }
        }
    }
}
