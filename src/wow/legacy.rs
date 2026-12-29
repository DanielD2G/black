//! Instructions that x64 dropped. They are rare enough to leave the block and
//! run here.
use super::Decoder;
use crate::pe::Result;
use crate::vm::Vm;
use iced_x86::{Instruction, Mnemonic as M};

const CARRY: u64 = 1;
const ADJUST: u64 = 1 << 4;
const OVERFLOW: u64 = 1 << 11;
const STATUS: u64 = 0x8d5;

pub(crate) fn supports(m: M) -> bool {
    matches!(
        m,
        M::Aaa | M::Aad | M::Aam | M::Aas | M::Bound | M::Daa | M::Das | M::Into | M::Salc
    )
}

/// The new AX and status flags.
fn adjust(m: M, ax: u16, flags: u64, base: u8) -> (u16, u64) {
    let [al, ah] = ax.to_le_bytes();
    let carry = flags & CARRY != 0;
    let low = al & 15 > 9 || flags & ADJUST != 0;
    let mut out = flags & !STATUS;
    let ax = match m {
        M::Daa | M::Das => {
            let high = al > 0x99 || carry;
            let step = if low { 6 } else { 0 } + if high { 0x60 } else { 0 };
            let value = if m == M::Daa {
                al.wrapping_add(step)
            } else {
                al.wrapping_sub(step)
            };
            // The low digit of DAS can borrow on its own.
            let high = high || m == M::Das && low && al < 6;
            out |= (u64::from(low) * ADJUST) | (u64::from(high) * CARRY);
            u16::from_le_bytes([value, ah])
        }
        M::Aaa | M::Aas => {
            out |= u64::from(low) * (ADJUST | CARRY);
            let value = match (low, m) {
                (false, _) => ax,
                (true, M::Aaa) => ax.wrapping_add(0x106),
                (true, _) => ax.wrapping_sub(0x106),
            };
            value & 0xff0f
        }
        M::Aam => u16::from_le_bytes([al % base, al / base]),
        M::Aad => u16::from(al.wrapping_add(ah.wrapping_mul(base))),
        M::Salc => {
            return (
                u16::from_le_bytes([if carry { 0xff } else { 0 }, ah]),
                flags,
            );
        }
        _ => unreachable!(),
    };
    let al = ax as u8;
    out |= u64::from(al.count_ones().is_multiple_of(2)) << 2;
    out |= u64::from(al == 0) << 6 | u64::from(al & 0x80);
    (ax, out)
}

impl Vm<'_> {
    /// Run the instruction and give the exception it raises, if any.
    pub(crate) fn legacy(&mut self, ip: u64) -> Result<Option<u32>> {
        let i = Decoder::with_ip(32, self.image.code(ip)?, ip, 0).decode();
        let raised = match i.mnemonic() {
            M::Into => (self.cpu.flags() & OVERFLOW != 0).then_some(0xc000_0095),
            M::Bound => (!self.within(&i)?).then_some(0xc000_008c),
            M::Aam if i.immediate8() == 0 => Some(0xc000_0094),
            m => {
                let base = if matches!(m, M::Aam | M::Aad) {
                    i.immediate8()
                } else {
                    0
                };
                let rax = self.cpu.gpr[0];
                let (ax, flags) = adjust(m, rax as u16, self.cpu.flags(), base);
                self.cpu.gpr[0] = rax & !0xffff | u64::from(ax);
                self.cpu.set_flags(flags);
                None
            }
        };
        // INTO traps after the instruction and the rest fault at it.
        if raised.is_none() || i.mnemonic() == M::Into {
            self.ip = i.next_ip();
        }
        Ok(raised)
    }

    fn within(&self, i: &Instruction) -> Result<bool> {
        let wide = i.op0_register().is_gpr32();
        let register = |r: iced_x86::Register| {
            if r == iced_x86::Register::None {
                0
            } else {
                self.cpu.gpr[r.full_register().number()]
            }
        };
        let at = register(i.memory_base())
            .wrapping_add(register(i.memory_index()).wrapping_mul(i.memory_index_scale().into()))
            .wrapping_add(i.memory_displacement64())
            & 0xffff_ffff;
        let bound = |k: u64| -> Result<i32> {
            Ok(if wide {
                self.image.read32(at + 4 * k)? as i32
            } else {
                (self.image.read32(at)? >> (16 * k)) as i16 as i32
            })
        };
        let index = register(i.op0_register());
        let index = if wide {
            index as i32
        } else {
            index as i16 as i32
        };
        Ok(bound(0)? <= index && index <= bound(1)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimal_adjustments_follow_the_carries() {
        // 19 + 28 leaves 41 with a half carry.
        assert_eq!(adjust(M::Daa, 0x41, ADJUST, 0).0, 0x47);
        let (ax, flags) = adjust(M::Daa, 0xae, 0, 0); // 79 + 35
        assert_eq!((ax, flags & CARRY), (0x14, CARRY));
        let (ax, flags) = adjust(M::Das, 0xee, ADJUST | CARRY, 0); // 35 - 47
        assert_eq!((ax, flags & CARRY), (0x88, CARRY));
        assert_eq!(adjust(M::Aaa, 0x0b, 0, 0), (0x101, ADJUST | CARRY));
        assert_eq!(adjust(M::Aas, 0x1ff, ADJUST, 0).0, 0x009);
        assert_eq!(adjust(M::Aam, 63, 0, 10).0, 0x603);
        assert_eq!(adjust(M::Aad, 0x603, 0, 10).0, 63);
        assert_eq!(adjust(M::Salc, 0x1200, CARRY, 0), (0x12ff, CARRY));
    }
}
