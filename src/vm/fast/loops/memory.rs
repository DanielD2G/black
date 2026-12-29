use super::*;

// A small value domain suffices for loop-invariant addresses, scalar
// lengths, fill bytes and indexed byte writes before the transfer.
#[derive(Clone, Copy, PartialEq)]
enum Value {
    Reg(usize),
    Imm(u64),
    Index(u32, u32),
}

#[derive(PartialEq)]
pub(super) struct Transfer {
    call: Value,
    indirect: bool,
    dst: Value,
    src: Value,
    size: Value,
    fill: bool,
    store: Option<(Value, u32, u32, u32, u32)>,
}

impl Value {
    fn narrow(self, mask: u32) -> Option<Self> {
        match self {
            Self::Index(s, m) => Some(Self::Index(s, m & mask)),
            Self::Imm(i) => Some(Self::Imm(i & u64::from(mask))),
            _ => None,
        }
    }

    fn get(self, cpu: &Cpu, i: u32) -> u64 {
        match self {
            Self::Reg(r) => cpu.gpr[r],
            Self::Imm(n) => n,
            Self::Index(s, m) => u64::from((i >> s) & m),
        }
    }
}

fn reg(r: R) -> Option<usize> {
    (r.is_gpr() && !matches!(r, R::AH | R::BH | R::CH | R::DH)).then(|| r.full_register().number())
}

impl Transfer {
    pub(super) fn parse(
        call: &Instruction,
        setup: &[Instruction],
        idx: usize,
        bound: usize,
        handler: Handler,
    ) -> Option<Self> {
        let is =
            |op| super::super::crt::resolve(op).is_some_and(|h| std::ptr::fn_addr_eq(h, handler));
        let fill = is("msvcrt.dll!memset");
        if !fill && !is("msvcrt.dll!memcpy")
            || [0, 1, 2, 8].contains(&idx)
            || [0, 1, 2, 8].contains(&bound)
        {
            return None;
        }
        let mut regs: [Value; 16] = std::array::from_fn(Value::Reg);
        regs[idx] = Value::Index(0, u32::MAX);
        let mut store = None;
        for i in setup {
            if i.mnemonic() == M::Nop {
                continue;
            }
            if i.op0_kind() == Op::Memory {
                if store.is_some()
                    || i.mnemonic() != M::Mov
                    || i.memory_size().size() != 1
                    || i.memory_displacement64() != 0
                    || i.memory_index_scale() != 1
                    || !i.memory_base().is_gpr64()
                    || !i.memory_index().is_gpr64()
                {
                    return None;
                }
                let a = regs[reg(i.memory_base())?];
                let b = regs[reg(i.memory_index())?];
                let (base, shift, mask) = match (a, b) {
                    (base, Value::Index(s, m)) | (Value::Index(s, m), base) => (base, s, m),
                    _ => return None,
                };
                let Value::Index(vs, vm) = regs[reg(i.op1_register())?] else {
                    return None;
                };
                store = Some((base, shift, mask, vs, vm));
                continue;
            }
            let d = i.op0_register();
            let r = reg(d)?;
            if !matches!(r, 0 | 1 | 2 | 8) || !(d.is_gpr32() || d.is_gpr64()) {
                return None;
            }
            regs[r] = match i.mnemonic() {
                M::Mov if i.op1_kind() == Op::Register => {
                    let value = regs[reg(i.op1_register())?];
                    if d.is_gpr32() {
                        value.narrow(u32::MAX)?
                    } else {
                        value
                    }
                }
                M::Mov => Value::Imm(i.try_immediate(1).ok()?),
                M::Movzx if i.op1_register().is_gpr8() => {
                    regs[reg(i.op1_register())?].narrow(255)?
                }
                M::And if d.is_gpr32() => regs[r].narrow(i.try_immediate(1).ok()? as u32)?,
                M::Shr if d.is_gpr32() => {
                    let Value::Index(s, m) = regs[r] else {
                        return None;
                    };
                    let by = i.try_immediate(1).ok()? as u32 & 31;
                    if s + by >= 32 {
                        return None;
                    }
                    Value::Index(s + by, m >> by)
                }
                _ => return None,
            }
        }
        let call_addr = match call.op0_kind() {
            Op::Register => regs[reg(call.op0_register())?],
            Op::Memory if call.is_ip_rel_memory_operand() => {
                Value::Imm(call.ip_rel_memory_address())
            }
            Op::Memory
                if call.memory_index() == R::None
                    && call.memory_displacement64() == 0
                    && call.memory_base().is_gpr64() =>
            {
                regs[reg(call.memory_base())?]
            }
            _ => return None,
        };
        let stable =
            |v| matches!(v, Value::Imm(_)) || matches!(v,Value::Reg(r) if !matches!(r,0|1|2|8));
        if !stable(regs[1])
            || !stable(regs[8])
            || !(stable(regs[2]) || fill && matches!(regs[2], Value::Index(..)))
            || !stable(call_addr)
            || store.is_some_and(|(base, ..)| !stable(base))
        {
            return None;
        }
        Some(Self {
            call: call_addr,
            indirect: call.op0_kind() == Op::Memory,
            dst: regs[1],
            src: regs[2],
            size: regs[8],
            fill,
            store,
        })
    }

    pub(super) fn execute(&self, cpu: &mut Cpu, first: u32, n: u32, target: u64) -> bool {
        self.apply(cpu, first, n, target).is_some()
    }

    fn apply(&self, cpu: &mut Cpu, first: u32, n: u32, target: u64) -> Option<()> {
        let dest = self.dst.get(cpu, first);
        let size = self.size.get(cpu, first) as usize;
        if !(1..=65536).contains(&size) {
            return None;
        }
        let dst = cpu.fast.write(dest, size)?;
        let ret = cpu.fast.read(cpu.gpr[4].checked_sub(8)?, 8)? as usize;
        let callee = self.call.get(cpu, first);
        let slot = if self.indirect {
            let slot = cpu.fast.read(callee, 8)?;
            if unsafe { slot.cast::<u64>().read_unaligned() } != target {
                return None;
            }
            Some(slot as usize)
        } else {
            if callee != target {
                return None;
            }
            None
        };
        let overlaps = |p: usize, len: usize| {
            let hit = |q: usize| p < q + 8 && q < p + len;
            hit(ret) || slot.is_some_and(hit)
        };
        if overlaps(dst as usize, size) {
            return None;
        }
        let store = if let Some((base, s, m, vs, vm)) = self.store {
            let len = m as usize + 1;
            let p = cpu.fast.write(base.get(cpu, first), len)?;
            if overlaps(p as usize, len) {
                return None;
            }
            Some((p, s, m, vs, vm))
        } else {
            None
        };
        let src = if self.fill {
            std::ptr::null()
        } else {
            cpu.fast.read(self.src.get(cpu, first), size)?
        };
        // All addresses are invariant, checked and disjoint from the IAT
        // and stack slot. Keep the guest memory operations in program order.
        macro_rules! transfer {
            ($fill:expr,$size:expr) => {{
                for i in first..first + n {
                    unsafe {
                        if let Some((p, s, m, vs, vm)) = store {
                            p.add(((i >> s) & m) as usize).write(((i >> vs) & vm) as u8);
                        }
                        if $fill {
                            dst.write_bytes(self.src.get(cpu, i) as u8, $size);
                        } else {
                            std::ptr::copy(src, dst, $size);
                        }
                        std::arch::asm!("", options(nostack, preserves_flags));
                    }
                }
            }};
        }
        macro_rules! sized {
            ($f:expr,$($n:literal),*)=>{match size { $($n=>transfer!($f,$n),)* _=>transfer!($f,size) }}
        }
        if self.fill {
            sized!(true, 1, 2, 4, 8, 16, 32, 64, 128, 256)
        } else {
            sized!(false, 1, 2, 4, 8, 16, 32, 64, 128, 256)
        }
        cpu.gpr[0] = dest;
        cpu.gpr[1] = dest;
        cpu.gpr[2] = self.src.get(cpu, first + n - 1);
        cpu.gpr[8] = size as u64;
        Some(())
    }
}
