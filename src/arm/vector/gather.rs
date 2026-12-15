use super::*;

impl Emit {
    pub(super) fn gather(&mut self, i: &Instruction) -> Result<()> {
        let dst = reg(i.op0_register())?;
        let index = reg(i.memory_index())?;
        let mask = reg(i.op2_register())?;
        if dst == index || dst == mask || index == mask || !i.is_vsib() {
            return Err("invalid gather operands".into());
        }
        let element = i.memory_size().size();
        let stride = if i.is_vsib32() { 4 } else { 8 };
        let lanes = (i.op0_register().size() / element).min(i.memory_index().size() / stride);
        let bytes = lanes * element;
        let address32 = i.memory_base().is_gpr32()
            || (i.memory_base() == R::None && i.memory_displ_size() == 4);
        let mut base = *i;
        base.set_memory_index(R::None);
        self.address(&base, false)?;
        self.mov(A, VA);

        // Normalize mask signs before the first access. A fault leaves completed
        // elements committed and their mask bits clear so a retry skips them.
        let sign = match (element, bytes) {
            (4, 8) => 0x0f210400,
            (4, _) => 0x4f210400,
            _ => 0x4f410400,
        };
        self.emit(0xad400400 | (mask << 15));
        self.emit(sign);
        self.emit(if bytes == 32 { sign | 0x21 } else { 0x4f00e401 });
        self.emit(0xad000400 | (mask << 15));
        for q in bytes as u32 / 8..4 {
            self.put(dst * 2 + q, 31);
        }

        // x6, x7 and x8 walk the state slots for index, mask and destination.
        self.emit(0x91000006 | (index << 14));
        self.emit(0x91000007 | (mask << 14));
        self.emit(0x91000008 | (dst << 14));
        self.imm(9, lanes as u64);
        let start = self.words.len();
        let size = if element == 8 { 1 << 30 } else { 0 };
        self.emit(0xb94000ea | size);
        let skip = self.words.len();
        self.emit(0);
        self.emit(if stride == 4 { 0xb98000cb } else { 0xf94000cb });
        self.rr(
            0x8b000000 | (i.memory_index_scale().trailing_zeros() << 10),
            VA,
            A,
            11,
        );
        if address32 {
            self.narrow(VA, 4, false);
        }
        self.add_segment(i);
        self.scalar_read_at(i, element, 0xb860680a | size);
        self.emit(0xb900010a | size);
        self.emit(0xb90000ff | size);
        self.words[skip] = 0xb400000a | (((self.words.len() - skip) as u32) << 5);
        self.emit(0x910000c6 | ((stride as u32) << 10));
        self.emit(0x910000e7 | ((element as u32) << 10));
        self.emit(0x91000108 | ((element as u32) << 10));
        self.emit(0xf1000529);
        let back = start.wrapping_sub(self.words.len()) as u32;
        self.emit(0x54000001 | ((back & 0x7ffff) << 5));
        Ok(())
    }
}

#[cfg(test)]
mod tests;
