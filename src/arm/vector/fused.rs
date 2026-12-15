use super::*;

enum Width {
    Scalar,
    Packed,
}
enum Operation {
    Add,
    Sub,
    NegAdd,
    NegSub,
    AddSub,
    SubAdd,
}

impl Emit {
    pub(super) fn fused(&mut self, i: &Instruction, size: usize) -> Result<()> {
        use Operation::*;
        use Width::*;
        let ([x, y, z], width, double, op) = match i.mnemonic() {
            M::Vfmadd132ps => ([0, 2, 1], Packed, false, Add),
            M::Vfmadd132pd => ([0, 2, 1], Packed, true, Add),
            M::Vfmadd132ss => ([0, 2, 1], Scalar, false, Add),
            M::Vfmadd132sd => ([0, 2, 1], Scalar, true, Add),
            M::Vfmadd213ps => ([1, 0, 2], Packed, false, Add),
            M::Vfmadd213pd => ([1, 0, 2], Packed, true, Add),
            M::Vfmadd213ss => ([1, 0, 2], Scalar, false, Add),
            M::Vfmadd213sd => ([1, 0, 2], Scalar, true, Add),
            M::Vfmadd231ps => ([1, 2, 0], Packed, false, Add),
            M::Vfmadd231pd => ([1, 2, 0], Packed, true, Add),
            M::Vfmadd231ss => ([1, 2, 0], Scalar, false, Add),
            M::Vfmadd231sd => ([1, 2, 0], Scalar, true, Add),
            M::Vfmaddps => ([1, 2, 3], Packed, false, Add),
            M::Vfmaddpd => ([1, 2, 3], Packed, true, Add),
            M::Vfmsub132ps => ([0, 2, 1], Packed, false, Sub),
            M::Vfmsub132pd => ([0, 2, 1], Packed, true, Sub),
            M::Vfmsub132ss => ([0, 2, 1], Scalar, false, Sub),
            M::Vfmsub132sd => ([0, 2, 1], Scalar, true, Sub),
            M::Vfmsub213ps => ([1, 0, 2], Packed, false, Sub),
            M::Vfmsub213pd => ([1, 0, 2], Packed, true, Sub),
            M::Vfmsub213ss => ([1, 0, 2], Scalar, false, Sub),
            M::Vfmsub213sd => ([1, 0, 2], Scalar, true, Sub),
            M::Vfmsub231ps => ([1, 2, 0], Packed, false, Sub),
            M::Vfmsub231pd => ([1, 2, 0], Packed, true, Sub),
            M::Vfmsub231ss => ([1, 2, 0], Scalar, false, Sub),
            M::Vfmsub231sd => ([1, 2, 0], Scalar, true, Sub),
            M::Vfmsubps => ([1, 2, 3], Packed, false, Sub),
            M::Vfmsubpd => ([1, 2, 3], Packed, true, Sub),
            M::Vfnmadd132ps => ([0, 2, 1], Packed, false, NegAdd),
            M::Vfnmadd132pd => ([0, 2, 1], Packed, true, NegAdd),
            M::Vfnmadd132ss => ([0, 2, 1], Scalar, false, NegAdd),
            M::Vfnmadd132sd => ([0, 2, 1], Scalar, true, NegAdd),
            M::Vfnmadd213ps => ([1, 0, 2], Packed, false, NegAdd),
            M::Vfnmadd213pd => ([1, 0, 2], Packed, true, NegAdd),
            M::Vfnmadd213ss => ([1, 0, 2], Scalar, false, NegAdd),
            M::Vfnmadd213sd => ([1, 0, 2], Scalar, true, NegAdd),
            M::Vfnmadd231ps => ([1, 2, 0], Packed, false, NegAdd),
            M::Vfnmadd231pd => ([1, 2, 0], Packed, true, NegAdd),
            M::Vfnmadd231ss => ([1, 2, 0], Scalar, false, NegAdd),
            M::Vfnmadd231sd => ([1, 2, 0], Scalar, true, NegAdd),
            M::Vfnmaddps => ([1, 2, 3], Packed, false, NegAdd),
            M::Vfnmaddpd => ([1, 2, 3], Packed, true, NegAdd),
            M::Vfnmsub132ps => ([0, 2, 1], Packed, false, NegSub),
            M::Vfnmsub132pd => ([0, 2, 1], Packed, true, NegSub),
            M::Vfnmsub132ss => ([0, 2, 1], Scalar, false, NegSub),
            M::Vfnmsub132sd => ([0, 2, 1], Scalar, true, NegSub),
            M::Vfnmsub213ps => ([1, 0, 2], Packed, false, NegSub),
            M::Vfnmsub213pd => ([1, 0, 2], Packed, true, NegSub),
            M::Vfnmsub213ss => ([1, 0, 2], Scalar, false, NegSub),
            M::Vfnmsub213sd => ([1, 0, 2], Scalar, true, NegSub),
            M::Vfnmsub231ps => ([1, 2, 0], Packed, false, NegSub),
            M::Vfnmsub231pd => ([1, 2, 0], Packed, true, NegSub),
            M::Vfnmsub231ss => ([1, 2, 0], Scalar, false, NegSub),
            M::Vfnmsub231sd => ([1, 2, 0], Scalar, true, NegSub),
            M::Vfnmsubps => ([1, 2, 3], Packed, false, NegSub),
            M::Vfnmsubpd => ([1, 2, 3], Packed, true, NegSub),
            M::Vfmaddsub132ps => ([0, 2, 1], Packed, false, AddSub),
            M::Vfmaddsub132pd => ([0, 2, 1], Packed, true, AddSub),
            M::Vfmaddsub213ps => ([1, 0, 2], Packed, false, AddSub),
            M::Vfmaddsub213pd => ([1, 0, 2], Packed, true, AddSub),
            M::Vfmaddsub231ps => ([1, 2, 0], Packed, false, AddSub),
            M::Vfmaddsub231pd => ([1, 2, 0], Packed, true, AddSub),
            M::Vfmaddsubps => ([1, 2, 3], Packed, false, AddSub),
            M::Vfmaddsubpd => ([1, 2, 3], Packed, true, AddSub),
            M::Vfmsubadd132ps => ([0, 2, 1], Packed, false, SubAdd),
            M::Vfmsubadd132pd => ([0, 2, 1], Packed, true, SubAdd),
            M::Vfmsubadd213ps => ([1, 0, 2], Packed, false, SubAdd),
            M::Vfmsubadd213pd => ([1, 0, 2], Packed, true, SubAdd),
            M::Vfmsubadd231ps => ([1, 2, 0], Packed, false, SubAdd),
            M::Vfmsubadd231pd => ([1, 2, 0], Packed, true, SubAdd),
            M::Vfmsubaddps => ([1, 2, 3], Packed, false, SubAdd),
            M::Vfmsubaddpd => ([1, 2, 3], Packed, true, SubAdd),
            _ => return Err("unsupported".into()),
        };
        let precision = u32::from(double) << 22;
        match width {
            Scalar => {
                self.vload(i, 0, 0, 0, 16)?;
                self.vload(i, 1, 1, 0, 16)?;
                self.scalar_source(i, 2, 2, double)?;
                // AArch64 FMSUB subtracts the product from the addend.
                let opcode = match op {
                    Add => 0x1f000003,
                    Sub => 0x1f208003,
                    NegAdd => 0x1f008003,
                    NegSub => 0x1f200003,
                    AddSub | SubAdd => unreachable!(),
                };
                self.emit(opcode | precision | (x << 5) | (y << 16) | (z << 10));
                self.emit(if double { 0x6e080460 } else { 0x6e040460 });
                self.vstore(i, 0, 0, 16)?;
            }
            Packed => {
                let opcode = if matches!(op, NegAdd | NegSub) {
                    0x4ea1cc02
                } else {
                    0x4e21cc02
                };
                let sources = [x, y, z];
                if sources.iter().any(|&k| i.op_kind(k) == Op::Memory) {
                    self.vector_mem(i, size, false)?;
                }
                if matches!(op, AddSub | SubAdd) {
                    // Flip the alternating addend signs before FMLA to round only once.
                    self.emit(0x4f046403); // movi v3.4s, #128, lsl #24
                    if double {
                        self.emit(0x5f605463); // shl d3, d3, #32
                        if matches!(op, SubAdd) {
                            self.emit(0x6e034063); // ext v3.16b, v3.16b, v3.16b, #8
                        }
                    } else {
                        self.emit(if matches!(op, AddSub) {
                            0x6f600463
                        } else {
                            0x4f605463
                        });
                    }
                }
                for half in 0..size as u32 / 16 {
                    for (v, k) in sources.into_iter().enumerate() {
                        if i.op_kind(k) == Op::Memory {
                            self.emit(0x3dc001a0 | (half << 10) | v as u32);
                        } else {
                            self.vload(i, k, v as u32, half, size)?;
                        }
                    }
                    if matches!(op, Sub | NegSub) {
                        self.emit(0x6ea0f842 | precision);
                    } else if matches!(op, AddSub | SubAdd) {
                        self.emit(0x6e231c42);
                    }
                    self.emit(opcode | precision);
                    self.vstore(i, 2, half, size)?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod alternating;
