mod transfer;
use super::*;
use std::ops::Range;

pub(super) const CONTEXT_SIZE: usize = 1232;

pub(super) fn write_registers(context: &mut [u8], regs: &[u64; 16], ip: u64) {
    for (dst, reg) in context[120..248]
        .as_chunks_mut::<8>()
        .0
        .iter_mut()
        .zip(regs)
    {
        *dst = reg.to_le_bytes();
    }
    context[248..256].copy_from_slice(&ip.to_le_bytes());
}

fn stack_top(image: &Image, teb: u64, sp: u64, size: u64) -> Option<u64> {
    let top = image.read64(teb + 8).ok()?;
    let low = image.read64(teb + 16).ok()?;
    (sp.is_multiple_of(8) && sp >= low && sp.checked_add(size)? <= top).then_some(top)
}

fn outputs(image: &Image, sp: u64) -> Result<[u64; 4]> {
    stack_top(image, image.teb, sp, 72).ok_or("RtlVirtualUnwind arguments outside stack")?;
    Ok([
        image.read64(sp + 40)?,
        image.read64(sp + 48)?,
        image.read64(sp + 56)?,
        image.read64(sp + 64)?,
    ])
}

pub(crate) fn unwind_preserves_code(image: &Image, cpu: &Cpu, op: &str) -> bool {
    let safe = |p, n| !image.touches_code(p, n, cpu.watch_end);
    match op {
        "RtlLookupFunctionEntry" => safe(cpu.gpr[2], 8),
        "RtlCaptureContext" => safe(cpu.gpr[1], CONTEXT_SIZE as u64),
        "RtlVirtualUnwind" => outputs(image, cpu.gpr[4]).is_ok_and(|[ctx, data, frame, ptrs]| {
            safe(ctx, CONTEXT_SIZE as u64)
                && safe(data, 8)
                && safe(frame, 8)
                && (ptrs == 0 || safe(ptrs, 256))
        }),
        _ => false,
    }
}

fn write_context(context: &mut [u8], cpu: &Cpu, regs: &[u64; 16], ret: u64) {
    context[48..52].copy_from_slice(&0x10000fu32.to_le_bytes());
    context[52..56].copy_from_slice(&(cpu.mxcsr as u32).to_le_bytes());
    for (dst, selector) in context[56..68]
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip(cpu.selectors.context())
    {
        *dst = selector.to_le_bytes();
    }
    context[68..72].copy_from_slice(&(cpu.flags() as u32).to_le_bytes());
    write_registers(context, regs, ret);
    crate::arm::x87::fxsave(cpu, (&mut context[256..768]).try_into().unwrap(), false);
}

impl Cpu {
    pub(crate) fn exception_context(&self, out: &mut [u8], ip: u64) {
        write_context(out, self, &self.gpr, ip);
    }

    pub(crate) fn resume_context(&mut self, context: &[u8]) -> Result<u64> {
        let flags = u64::from(word(&context[68..]));
        if flags & Cpu::UNSUPPORTED_FLAGS != 0 || word(&context[48..]) & 0x100003 != 0x100003 {
            return Err("unsupported exception context".into());
        }
        if word(&context[48..]) & 8 != 0 {
            let mut fx: [u8; 512] = context[256..768].try_into().unwrap();
            fx[24..28].copy_from_slice(&context[52..56]);
            if crate::arm::x87::fxrstor(self, &fx, false) != 0 {
                return Err("invalid exception MXCSR".into());
            }
        }
        self.set_flags(flags);
        for (reg, data) in self
            .gpr
            .iter_mut()
            .zip(context[120..248].as_chunks::<8>().0)
        {
            *reg = u64::from_le_bytes(*data);
        }
        Ok(u64::from_le_bytes(context[248..256].try_into().unwrap()))
    }
}

impl System {
    fn unwind_limit(&self, image: &Image, base: u64) -> u64 {
        if base == image.base {
            return image.gs;
        }
        self.libraries.by_base(base).map_or_else(
            || base.saturating_add(1 << 32),
            |lib| base + lib.module.size as u64,
        )
    }

    pub(super) fn resolve_record(&self, image: &Image, base: u64, mut record: u64) -> Option<u64> {
        for _ in 0..32 {
            let rva = word(&data(image, record, FUNCTION_SIZE)?[8..]);
            if rva & 1 == 0 {
                return Some(record);
            }
            record = base.checked_add((rva & !1) as u64)?;
            if record.checked_add(FUNCTION_SIZE as u64)? > self.unwind_limit(image, base) {
                return None;
            }
        }
        None
    }

    pub(in crate::win) fn capture_context(
        &self,
        cpu: &Cpu,
        image: &mut Image,
        ret: u64,
    ) -> Result<u64> {
        let addr = cpu.gpr[1];
        if !addr.is_multiple_of(16) {
            return Err("unaligned RtlCaptureContext".into());
        }
        let mut regs = cpu.gpr;
        stack_top(image, image.teb, regs[4], 8).ok_or("RtlCaptureContext stack")?;
        regs[4] += 8;
        let p = image.writable(addr, CONTEXT_SIZE)?;
        let context = &mut image.mem[p..p + CONTEXT_SIZE];
        write_context(context, cpu, &regs, ret);
        Ok(ret)
    }

    pub(in crate::win) fn virtual_unwind(&self, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        let kind = cpu.gpr[1] as u32;
        let [base, pc, entry] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        if kind > 3 {
            return Err(format!("unsupported RtlVirtualUnwind flags {kind:#x}"));
        }
        let [ctx, data_ptr, frame_ptr, pointers] = outputs(image, cpu.gpr[4])?;
        let context = image.writable(ctx, CONTEXT_SIZE)?;
        let frame = image.writable(frame_ptr, 8)?;
        let ptrs = (pointers != 0)
            .then(|| image.writable(pointers, 32 * 8))
            .transpose()?;
        let regs = image.mem[context + 120..context + 248].as_chunks::<8>().0;
        let regs = std::array::from_fn(|r| u64::from_le_bytes(regs[r]));
        let sp = regs[4];
        let top = stack_top(image, image.teb, sp, 8)
            .or_else(|| self.tls.tebs().find_map(|teb| stack_top(image, teb, sp, 8)))
            .ok_or("RtlVirtualUnwind context outside guest stacks")?;
        let mut stack = Stack { sp, top, regs };
        let mut xmm = [[0; 4]; 16];
        let mut out = Details::new(self, image, base, sp, kind as u8);
        out.data = (entry == 0 && kind != 0).then_some(0);
        let function = (entry != 0).then_some((base, entry));
        let ip = stack
            .walk(image, pc, function, Some(&mut xmm), Some(&mut out))
            .ok_or_else(|| {
                format!("invalid or unsupported RtlVirtualUnwind frame at {pc:#x} entry={entry:#x}")
            })?;
        let handler_data = out
            .data
            .map(|value| image.writable(data_ptr, 8).map(|p| (p, value)))
            .transpose()?;

        // Publish only after validating every output and all guest frame reads.
        let dst = &mut image.mem[context..context + CONTEXT_SIZE];
        stack.regs[4] = stack.sp;
        write_registers(dst, &stack.regs, ip);
        for (r, reg) in xmm.iter().enumerate() {
            if out.saved[r] != 0 {
                let start = 416 + r * 16;
                dst[start..start + 8].copy_from_slice(&reg[0].to_le_bytes());
                dst[start + 8..start + 16].copy_from_slice(&reg[1].to_le_bytes());
            }
        }
        image.mem[frame..frame + 8].copy_from_slice(&out.frame.to_le_bytes());
        if let Some((p, value)) = handler_data {
            image.mem[p..p + 8].copy_from_slice(&value.to_le_bytes());
        }
        if let Some(p) = ptrs {
            for (dst, addr) in image.mem[p..p + 256]
                .as_chunks_mut::<8>()
                .0
                .iter_mut()
                .zip(out.saved)
            {
                if addr != 0 {
                    *dst = addr.to_le_bytes();
                }
            }
        }
        Ok(out.handler)
    }
}

pub(super) struct Details<'a> {
    system: &'a System,
    pub(super) limit: u64,
    pub(super) kind: u8,
    pub(super) frame: u64,
    pub(super) handler: u64,
    pub(super) data: Option<u64>,
    pub(super) saved: [u64; 32],
    pub(super) machine: bool,
}

#[derive(Default)]
pub(super) struct Epilog {
    adjust: Option<(usize, i64)>,
    pops: [u8; 16],
    count: usize,
    cleanup: u16,
}

impl<'a> Details<'a> {
    fn new(system: &'a System, image: &Image, base: u64, sp: u64, kind: u8) -> Self {
        Self {
            system,
            limit: system.unwind_limit(image, base),
            kind,
            frame: sp,
            handler: 0,
            data: None,
            saved: [0; 32],
            machine: false,
        }
    }

    pub(super) fn control_range(
        &self,
        image: &Image,
        pc: u64,
        base: u64,
        record: u64,
        range: Range<u64>,
    ) -> Option<Range<u64>> {
        if range.contains(&pc) {
            return Some(range);
        }
        // An indirect .pdata row can cover a disjoint fragment of the resolved function.
        let (owner, fragment) = self.system.lookup_function(image, pc)?;
        if owner != base || self.system.resolve_record(image, owner, fragment)? != record {
            return None;
        }
        let row = data(image, fragment, FUNCTION_SIZE)?;
        let end = base.checked_add(word(&row[4..]) as u64)?;
        (end <= self.limit).then_some(base.checked_add(word(row) as u64)?..end)
    }

    fn tail_jump(
        &self,
        image: &Image,
        target: u64,
        base: u64,
        record: u64,
        range: Range<u64>,
    ) -> Option<bool> {
        if range.contains(&target) {
            return Some(false);
        }
        let Some((target_base, target_record)) = self.system.lookup_function(image, target) else {
            return Some(true);
        };
        let start = |b: u64, r| {
            let (rva, _) = primary_function(image, b, r, self.system.unwind_limit(image, b))?;
            b.checked_add(rva as u64)
        };
        Some(start(target_base, target_record)? != start(base, record)?)
    }

    // Decode the entire suffix before applying any pops. A body may start with the same ADD.
    pub(super) fn epilog(
        &self,
        image: &Image,
        pc: u64,
        base: u64,
        record: u64,
        range: Range<u64>,
    ) -> Option<Option<Epilog>> {
        let code = image.code(pc).ok()?;
        let code = &code[..code.len().min((range.end - pc) as usize)];
        let mut epilog = Epilog::default();
        let mut i = 0;
        match code {
            [0x48, 0x81 | 0x83, 0xc4, ..] => {
                let (delta, end) = displacement(code, code[1] == 0x81)?;
                epilog.adjust = Some((4, delta));
                i = end;
            }
            [rex @ (0x48 | 0x49), 0x8d, mode, ..]
                if matches!(mode & 0xf8, 0x60 | 0xa0) && mode & 7 != 4 =>
            {
                let (delta, end) = displacement(code, mode & 0x80 != 0)?;
                let reg = (mode & 7) | ((rex & 1) << 3);
                epilog.adjust = Some((reg as usize, delta));
                i = end;
            }
            _ => {}
        }
        loop {
            let rex = match *code.get(i)? {
                byte @ 0x40..=0x4f => {
                    i += 1;
                    byte & 15
                }
                _ => 0,
            };
            match *code.get(i)? {
                op @ 0x58..=0x5f => {
                    let reg = (op & 7) | ((rex & 1) << 3);
                    *epilog.pops.get_mut(epilog.count)? = reg;
                    epilog.count += 1;
                    i += 1;
                }
                0xc3 => break,
                0xf3 if *code.get(i + 1)? == 0xc3 => break,
                0xc2 => {
                    epilog.cleanup = u16::from_le_bytes(code.get(i + 1..i + 3)?.try_into().ok()?);
                    break;
                }
                op @ (0xe9 | 0xeb) => {
                    let (delta, len) = if op == 0xe9 {
                        (word(code.get(i + 1..i + 5)?) as i32 as i64, 5)
                    } else {
                        (*code.get(i + 1)? as i8 as i64, 2)
                    };
                    let target = pc
                        .checked_add((i + len) as u64)?
                        .checked_add_signed(delta)?;
                    if !self.tail_jump(image, target, base, record, range)? {
                        return Some(None);
                    }
                    break;
                }
                0xff if matches!(rex, 0 | 8) => {
                    let mode = *code.get(i + 1)?;
                    if mode != 0x25 && (rex == 0 || mode & 0x38 != 0x20) {
                        return Some(None);
                    }
                    if iced_x86::Decoder::new(64, &code[i..], 0)
                        .decode()
                        .is_invalid()
                    {
                        return None;
                    }
                    break;
                }
                _ => return Some(None),
            }
        }
        Some(Some(epilog))
    }
}

fn displacement(code: &[u8], wide: bool) -> Option<(i64, usize)> {
    if wide {
        Some((word(code.get(3..7)?) as i32 as i64, 7))
    } else {
        Some((*code.get(3)? as i8 as i64, 4))
    }
}

impl Epilog {
    pub(super) fn apply(
        &self,
        image: &Image,
        stack: &mut Stack,
        out: &mut Details<'_>,
        has_frame: bool,
    ) -> Option<u64> {
        if let Some((reg, delta)) = self.adjust {
            let new_sp = stack.regs[reg].checked_add_signed(delta)?;
            if new_sp < stack.sp {
                return None;
            }
            stack.sp = new_sp;
        }
        for &reg in &self.pops[..self.count] {
            if reg == 4 {
                return None;
            }
            out.saved[16 + reg as usize] = stack.sp;
            stack.regs[reg as usize] = stack.pop(image)?;
        }
        let ip = stack.pop(image)?;
        stack.sp = stack.sp.checked_add(u64::from(self.cleanup))?;
        if stack.sp > stack.top {
            return None;
        }
        if has_frame {
            out.frame = stack.sp - 8;
        }
        Some(ip)
    }
}
