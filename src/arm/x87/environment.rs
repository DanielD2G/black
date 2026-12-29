use super::*;

impl State {
    fn tags(&self) -> u16 {
        let mut tags = 0;
        for i in 0..8 {
            let (m, e) = split(self.stack[i]);
            let tag = if self.used & (1 << i) == 0 {
                3
            } else if m == 0 && e & SPECIAL == 0 {
                1
            } else if e & SPECIAL == 0 || e & SPECIAL == SPECIAL || m < INTEGER {
                2
            } else {
                0
            };
            tags |= tag << (i * 2);
        }
        tags
    }
}

pub(super) unsafe fn transfer(cpu: &mut Cpu, ptr: *mut Raw, code: u32) {
    let wide = code & 1 != 0;
    let full = code & 2 != 0;
    let store = code & 4 != 0;
    let step = if wide { 4 } else { 2 };
    let env = step * 7;
    let len = env + if full { 80 } else { 0 };
    let s = &mut cpu.x87;
    if store {
        let data = unsafe { std::slice::from_raw_parts_mut(ptr.cast::<u8>(), len) };
        data[..env].fill(0xff);
        for (i, v) in [
            cpu.x87_control as u16,
            s.status,
            s.tags(),
            s.ip as u16,
            0,
            s.operand as u16,
            0,
        ]
        .into_iter()
        .enumerate()
        {
            data[i * step..i * step + 2].copy_from_slice(&v.to_le_bytes());
        }
        if wide {
            data[12..16].copy_from_slice(&(s.ip as u32).to_le_bytes());
            data[18..20].copy_from_slice(&s.opcode.to_le_bytes());
            data[20..24].copy_from_slice(&(s.operand as u32).to_le_bytes());
        }
        if full {
            for (i, slot) in data[env..].as_chunks_mut::<10>().0.iter_mut().enumerate() {
                slot.copy_from_slice(&s.stack[(s.top() + i) & 7]);
            }
            init(cpu);
        } else {
            cpu.x87_control |= 0x3f;
            s.status &= !0x8080;
        }
    } else {
        let data = unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), len) };
        let get = |i: usize| u16::from_le_bytes([data[i * step], data[i * step + 1]]);
        cpu.x87_control = get(0).into();
        s.status = get(1) & !0x8080;
        s.exception(cpu.x87_control as u16, s.status & 0x3f);
        let tags = get(2);
        s.used = 0;
        for i in 0..8 {
            if (tags >> (2 * i)) & 3 != 3 {
                s.used |= 1 << i;
            }
        }
        if wide {
            s.ip = u32::from_le_bytes(data[12..16].try_into().unwrap()).into();
            s.opcode = u16::from_le_bytes([data[18], data[19]]) & 0x7ff;
            s.operand = u32::from_le_bytes(data[20..24].try_into().unwrap()).into();
        } else {
            s.ip = get(3).into();
            s.opcode = 0;
            s.operand = get(5).into();
        }
        for (i, slot) in data[env..].as_chunks::<10>().0.iter().enumerate() {
            s.stack[(s.top() + i) & 7].copy_from_slice(slot);
        }
    }
}

/// The 32-bit form of FNSAVE, for a thread that stays as it was.
pub(crate) const AREA: usize = 108;

pub(crate) fn fsave(cpu: &Cpu, area: &mut [u8; AREA]) {
    let mut copy = cpu.clone();
    unsafe { transfer(&mut copy, area.as_mut_ptr().cast(), 7) };
}

pub(crate) fn frstor(cpu: &mut Cpu, area: &[u8; AREA]) {
    unsafe { transfer(cpu, area.as_ptr().cast_mut().cast(), 3) };
}
