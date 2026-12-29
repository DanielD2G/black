use super::*;

// Every pair of bits encodes one source lane. Pick a single NEON operation
// matching the most lanes at compile time, then repair only the differences.
const SHUFFLE_SEED: [u8; 256] = {
    let choices = [
        0xe4, 0xb1, 0x39, 0x4e, 0x93, 0x44, 0xee, 0xa0, 0xf5, 0x50, 0xfa, 0x88, 0xdd, 0, 0x55,
        0xaa, 0xff,
    ];
    let mut seeds = [0; 256];
    let mut mask = 0;
    while mask < seeds.len() {
        let mut best = 5;
        let mut k = 0;
        while k < choices.len() {
            let diff = mask as u8 ^ choices[k];
            let cost = ((diff | (diff >> 1)) & 0x55).count_ones();
            if cost < best {
                best = cost;
                seeds[mask] = choices[k];
            }
            k += 1;
        }
        mask += 1;
    }
    seeds
};

impl Emit {
    fn permute_source(&mut self, i: &Instruction, k: u32, v: u32, size: usize) -> Result<()> {
        if size == 16 {
            return self.vload(i, k, v, 0, 16);
        }
        let load = 0xad400000 | ((v + 1) << 10) | v;
        if i.op_kind(k) == Op::Memory {
            self.vector_mem(i, 32, false)?;
            self.access(load | PTR << 5);
        } else {
            self.emit(load | reg(i.op_register(k))? << 15);
        }
        Ok(())
    }

    pub(super) fn permute(&mut self, i: &Instruction, size: usize) -> Result<()> {
        let dest = reg(i.op0_register())?;
        let mask = u32::from(i.immediate8());
        let mut pair = [2, 3];
        match i.mnemonic() {
            M::Vperm2f128 | M::Vperm2i128 => {
                // The memory operand must be readable even if both halves are zeroed.
                self.permute_source(i, 2, 2, size)?;
                self.permute_source(i, 1, 0, size)?;
                if mask & 0x88 != 0 {
                    self.emit(0x4f00e404);
                }
                pair = [mask, mask >> 4].map(|n| if n & 8 != 0 { 4 } else { n & 3 });
            }
            M::Vpermq | M::Vpermpd | M::Vpermilpd if i.op2_kind() == Op::Immediate8 => {
                self.permute_source(i, 1, 0, size)?;
                for half in 0..size as u32 / 16 {
                    let (lo, hi) = if i.mnemonic() == M::Vpermilpd {
                        let bits = mask >> (2 * half);
                        (2 * half + (bits & 1), 2 * half + ((bits >> 1) & 1))
                    } else {
                        let bits = mask >> (4 * half);
                        (bits & 3, (bits >> 2) & 3)
                    };
                    pair[half as usize] = self.permute_qwords(2 + half, lo, hi);
                }
            }
            M::Vpermilpd => {
                self.permute_source(i, 2, 2, size)?;
                self.permute_source(i, 1, 0, size)?;
                for half in 0..size as u32 / 16 {
                    // Only bit 1 of each qword selects the high element.
                    let v = 2 + half;
                    self.emit(0x4f7e5400 | (v << 5) | v);
                    self.emit(0x4f410400 | (v << 5) | v);
                    self.emit(0x4e080404 | (half << 5));
                    self.emit(0x4e180405 | (half << 5));
                    self.rr(0x6e601c00, v, 5, 4);
                }
            }
            M::Vpermd | M::Vpermps | M::Vpermilps => {
                let local = i.mnemonic() == M::Vpermilps;
                let (data, indices) = if local { (1, 2) } else { (2, 1) };
                self.permute_source(i, data, 0, size)?;
                self.permute_source(i, indices, 2, size)?;
                // Each selector s maps to the four TBL bytes s*0x04040404 | 0x03020100.
                self.emit(if local { 0x4f000464 } else { 0x4f0004e4 });
                self.emit(0x4f00e485);
                self.imm(A, 0x03020100);
                self.emit(0x4e040ca6);
                for half in 0..size as u32 / 16 {
                    let v = 2 + half;
                    self.rr(0x4e201c00, v, v, 4);
                    self.rr(0x4ea09c00, v, v, 5);
                    self.rr(0x4ea01c00, v, v, 6);
                    let table = if local { half << 5 } else { 1 << 13 };
                    self.emit(0x4e000000 | table | (v << 16) | v);
                }
            }
            _ => return Err("unsupported permutation".into()),
        }
        if size == 16 {
            self.emit(0x4f00e403);
        }
        self.emit(0xad000000 | (dest << 15) | (pair[1] << 10) | pair[0]);
        Ok(())
    }

    pub(super) fn shuffle_dwords(&mut self, i: &Instruction, size: usize) -> Result<()> {
        self.permute_source(i, 1, 0, size)?;
        let mask = u32::from(i.immediate8());
        let result = if mask == 0xe4 { 0 } else { 2 };
        if result != 0 {
            for half in 0..size as u32 / 16 {
                self.shuffle_half(mask, half, result + half);
            }
        }
        if i.encoding() == EncodingKind::Legacy {
            return self.vstore(i, result, 0, size);
        }
        if size == 16 {
            self.emit(0x4f00e400 | (result + 1));
        }
        let slot = reg(i.op0_register())?;
        self.emit(0xad000000 | (slot << 15) | ((result + 1) << 10) | result);
        Ok(())
    }

    fn shuffle_half(&mut self, mask: u32, src: u32, dst: u32) {
        if mask == 0x1b {
            self.emit(0x4ea00800 | (src << 5) | dst);
            self.rr(0x6e004000, dst, dst, dst);
            return;
        }
        let seed = u32::from(SHUFFLE_SEED[mask as usize]);
        match seed {
            0xe4 => self.rr(0x4ea01c00, dst, src, src),
            0xb1 => self.emit(0x4ea00800 | (src << 5) | dst),
            0x39 | 0x4e | 0x93 => self.rr(0x6e000000 | ((seed & 3) << 13), dst, src, src),
            0x44 | 0xee => self.emit(0x4e080400 | ((seed & 2) << 19) | (src << 5) | dst),
            0xa0 => self.rr(0x4e802800, dst, src, src),
            0xf5 => self.rr(0x4e806800, dst, src, src),
            0x50 => self.rr(0x4e803800, dst, src, src),
            0xfa => self.rr(0x4e807800, dst, src, src),
            0x88 => self.rr(0x4e801800, dst, src, src),
            0xdd => self.rr(0x4e805800, dst, src, src),
            _ => self.emit(0x4e040400 | ((seed & 3) << 19) | (src << 5) | dst),
        }
        let mut diff = (mask ^ seed) | ((mask ^ seed) >> 1);
        diff &= 0x55;
        while diff != 0 {
            let shift = diff.trailing_zeros();
            let select = (mask >> shift) & 3;
            self.emit(0x6e040400 | (shift << 18) | (select << 13) | (src << 5) | dst);
            diff &= diff - 1;
        }
    }

    fn permute_qwords(&mut self, dst: u32, lo: u32, hi: u32) -> u32 {
        let (a, b) = (lo / 2, hi / 2);
        match (lo & 1, hi & 1) {
            (0, 0) => self.rr(0x4ec03800, dst, a, b),
            (1, 1) => self.rr(0x4ec07800, dst, a, b),
            (1, 0) => self.rr(0x6e004000, dst, a, b),
            _ if a == b => return a,
            _ => {
                self.emit(0x4e080400 | (a << 5) | dst);
                self.emit(0x6e184400 | (b << 5) | dst);
            }
        }
        dst
    }
}

#[cfg(test)]
mod tests;
