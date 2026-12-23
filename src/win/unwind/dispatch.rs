use super::*;
use crate::win::{eh4, exception::Thrown};

pub(crate) enum Action {
    Cleanup {
        callback: u64,
        object: u64,
        indirect: bool,
        frame: u64,
    },
    Handler(Box<Handler>),
}

pub(crate) struct Handler {
    pub(crate) dispatch: [u64; 10],
    pub(crate) regs: [u64; 16],
    pub(crate) ymm: [[u64; 4]; 16],
    pub(crate) target_frame: bool,
}

impl Handler {
    pub(crate) fn prepare(&mut self, image: &mut Image, cpu: &mut Cpu, stack: u64) -> Result<u64> {
        // Keep the x64 CONTEXT and DISPATCHER_CONTEXT above the handler's home space.
        let context = stack
            .checked_sub(CONTEXT_SIZE as u64 + 80 + 40)
            .ok_or("unwind context stack")?
            & !15;
        let sp = context.checked_sub(40).ok_or("unwind handler stack")?;
        let low = image.read64(image.teb + 16)?;
        if sp < low {
            return Err("unwind handler outside guest stack".into());
        }
        let dispatcher = context + CONTEXT_SIZE as u64;
        let p = image.writable(context, CONTEXT_SIZE + 80)?;
        let (data, dispatch) = image.mem[p..p + CONTEXT_SIZE + 80].split_at_mut(CONTEXT_SIZE);
        data.fill(0);
        data[48..52].copy_from_slice(&0x10000bu32.to_le_bytes());
        data[56..58].copy_from_slice(&0x33u16.to_le_bytes());
        data[66..68].copy_from_slice(&0x2bu16.to_le_bytes());
        data[68..72].copy_from_slice(&(cpu.flags() as u32).to_le_bytes());
        write_registers(data, &self.regs, self.dispatch[0]);
        cpu.x87.save(data);
        data[256..258].copy_from_slice(&(cpu.x87_control as u16).to_le_bytes());
        for off in [52, 280] {
            data[off..off + 4].copy_from_slice(&(cpu.mxcsr as u32).to_le_bytes());
        }
        for (dst, reg) in data[416..672]
            .as_chunks_mut::<16>()
            .0
            .iter_mut()
            .zip(self.ymm)
        {
            dst[..8].copy_from_slice(&reg[0].to_le_bytes());
            dst[8..].copy_from_slice(&reg[1].to_le_bytes());
        }
        self.dispatch[5] = context;
        for (dst, value) in dispatch
            .as_chunks_mut::<8>()
            .0
            .iter_mut()
            .zip(self.dispatch)
        {
            *dst = value.to_le_bytes();
        }
        cpu.gpr[8] = context;
        cpu.gpr[9] = dispatcher;
        Ok(sp)
    }
}

pub(crate) struct Transfer {
    pub(crate) cleanups: Vec<Action>,
    pub(crate) callback: u64,
    pub(crate) continuations: [u64; 2],
    pub(crate) slot: Option<u64>,
    pub(crate) frame: u64,
    pub(crate) object: u64,
    pub(crate) destructor: u64,
    pub(crate) regs: [u64; 16],
    pub(crate) ymm: [[u64; 4]; 16],
}

fn primary(img: &Image, table: &Table, record: u64) -> Option<(u32, u64)> {
    if record < table.base || record.checked_add(FUNCTION_SIZE as u64)? > table.end {
        return None;
    }
    primary_function(img, table.base, record, table.end)
}

fn frame_plan(
    img: &Image,
    table: &Table,
    stack: &Stack,
    record: u64,
    pc: u64,
) -> Option<Option<(u64, eh4::Plan)>> {
    let (function, info) = primary(img, table, record)?;
    let base = table.base;
    let header = data(img, info, 4)?;
    let flags = header[0] >> 3;
    if flags == 0 {
        return Some(None);
    }
    if !matches!(flags, 1..=3) || !matches!(header[0] & 7, 1 | 2) {
        return None;
    }
    let end = info.checked_add(4 + 2 * u64::from(header[2]).next_multiple_of(2))?;
    if end.checked_add(8)? > table.end {
        return None;
    }
    let entry = data(img, end, 8)?;
    let handler = base.checked_add(word(entry).into())?;
    let descriptor = word(&entry[4..]);
    let address = base.checked_add(descriptor.into())?;
    if handler >= table.end || address >= table.end || descriptor < 0x1000 {
        return None;
    }
    let code = img.code(handler).ok()?;
    if let [0xff, 0x25, a, b, c, d, ..] = code {
        let disp = i32::from_le_bytes([*a, *b, *c, *d]);
        let iat = handler.checked_add(6)?.checked_add_signed(disp as i64)?;
        let target = img.read64(iat).ok()?;
        if !img.imports.get(&target)?.ends_with("!__CxxFrameHandler4") {
            return None;
        }
    } else {
        // Static handlers carry no import name. Require a compressed C++ EH map.
        let bytes = data(img, address, 4)?;
        if bytes[0] & 0x38 == 0 || matches!(word(bytes), 0x19930520..=0x19930522) {
            return None;
        }
    }
    let reg = (header[3] & 15) as usize;
    let frame = if reg == 0 {
        stack.sp
    } else {
        stack.regs[reg].checked_sub((header[3] & 0xf0) as u64)?
    };
    if frame < stack.sp || frame >= stack.top {
        return None;
    }
    let plan = eh4::parse(
        img,
        base..table.end,
        function,
        (pc - base).try_into().ok()?,
        descriptor,
    )
    .ok()?;
    Some(Some((frame, plan)))
}

fn matches_type(img: &Image, thrown: &Thrown<'_>, catch: &eh4::Catch) -> Option<bool> {
    if catch.type_desc == 0 {
        return Some(true);
    }
    if thrown.qualifiers & !catch.adjectives != 0 {
        return Some(false);
    }
    if catch.type_desc == thrown.descriptor {
        return Some(true);
    }
    let name = data(img, catch.type_desc.checked_add(16)?, thrown.name.len() + 1)?;
    Some(name.strip_suffix(&[0]) == Some(thrown.name.as_bytes()))
}

fn push_cleanups(
    out: &mut Vec<Action>,
    items: &[eh4::Cleanup],
    frame: u64,
    top: u64,
) -> Option<()> {
    if out.len() + items.len() > 4096 {
        return None;
    }
    for cleanup in items {
        use eh4::CleanupKind::*;
        let object = match cleanup.kind {
            Object(off) | Pointer(off) => {
                let addr = frame.checked_add(off as u64)?;
                (addr.checked_add(8)? <= top).then_some(addr)?
            }
            Funclet => 0,
        };
        out.push(Action::Cleanup {
            callback: cleanup.callback,
            object,
            indirect: matches!(cleanup.kind, Pointer(_)),
            frame,
        });
    }
    Some(())
}

impl System {
    pub(crate) fn report_jump_failure(
        &self,
        img: &Image,
        cpu: &Cpu,
        ret: u64,
        target: u64,
        saved_sp: u64,
    ) {
        if self.guest_debug {
            let site = self.fault_site(img, target).unwrap_or_default();
            eprintln!(
                "compat RtlUnwind target={site} stack_delta={} frame_delta={}",
                saved_sp.abs_diff(cpu.gpr[4]),
                saved_sp.abs_diff(cpu.gpr[1])
            );
            self.report_exception(img, cpu, ret);
        }
    }

    pub(crate) fn jump_plan(
        &self,
        img: &Image,
        cpu: &Cpu,
        mut pc: u64,
        saved_sp: u64,
        target: u64,
    ) -> Option<Vec<Action>> {
        let top = img.read64(img.teb + 8).ok()?;
        let low = img.read64(img.teb + 16).ok()?;
        let sp = cpu.gpr[4].checked_add(8)?;
        if sp < low.checked_add(56)?
            || !(sp..top).contains(&saved_sp)
            || !sp.is_multiple_of(8)
            || !saved_sp.is_multiple_of(8)
        {
            return None;
        }
        let mut stack = Stack {
            sp,
            top,
            regs: cpu.gpr,
        };
        let mut table = None;
        let mut ymm = cpu.ymm;
        let mut cleanups = Vec::new();
        for _ in 0..256 {
            if pc == crate::pe::RETURN || stack.sp > saved_sp {
                return None;
            }
            img.code(pc).ok()?;
            let entry = self.lookup_cached(img, pc, &mut table);
            if let Some((base, record)) = entry {
                let table = table.as_ref()?;
                if base != table.base
                    || record < table.records
                    || record >= table.records + table.count as u64 * FUNCTION_SIZE as u64
                {
                    return None;
                }
                let main = primary(img, table, record)?;
                if stack.sp == saved_sp && main != primary(img, table, table.lookup(img, target)?)?
                {
                    return None;
                }
                let header = data(img, main.1, 4)?;
                let flags = header[0] >> 3;
                if flags > 3 {
                    return None;
                }
                if flags & 2 != 0 {
                    if let Some(Some((frame, plan))) = frame_plan(img, table, &stack, record, pc) {
                        let mut count = plan.cleanups.len();
                        if stack.sp == saved_sp {
                            // Objects already live at setjmp must survive the return to its continuation.
                            let (_, live) = frame_plan(
                                img,
                                table,
                                &stack,
                                table.lookup(img, target)?,
                                target,
                            )??;
                            if !plan.cleanups.ends_with(&live.cleanups) {
                                return None;
                            }
                            count -= live.cleanups.len();
                        }
                        push_cleanups(&mut cleanups, &plan.cleanups[..count], frame, top)?;
                    } else {
                        let at = main
                            .1
                            .checked_add(4 + 2 * u64::from(header[2]).next_multiple_of(2))?;
                        let handler = base.checked_add(word(data(img, at, 4)?).into())?;
                        if at.checked_add(4)? > table.end
                            || handler >= table.end
                            || cleanups.len() == 4096
                        {
                            return None;
                        }
                        img.code(handler).ok()?;
                        let reg = (header[3] & 15) as usize;
                        let frame = if reg == 0 {
                            stack.sp
                        } else {
                            stack.regs[reg].checked_sub((header[3] & 0xf0) as u64)?
                        };
                        if !(stack.sp..top).contains(&frame) {
                            return None;
                        }
                        let mut regs = stack.regs;
                        regs[4] = stack.sp;
                        cleanups.push(Action::Handler(Box::new(Handler {
                            dispatch: [pc, base, record, frame, target, 0, handler, at + 4, 0, 0],
                            regs,
                            ymm,
                            target_frame: stack.sp == saved_sp,
                        })));
                    }
                }
            }
            if stack.sp == saved_sp {
                if self.guest_debug {
                    eprintln!("compat RtlUnwind longjmp cleanups={}", cleanups.len());
                }
                return Some(cleanups);
            }
            pc = stack.caller(img, pc, entry, Some(&mut ymm))?;
        }
        None
    }

    pub(crate) fn exception_plan(&self, img: &Image, cpu: &Cpu, pc: u64) -> Option<Transfer> {
        match self.plan_catch(img, cpu, pc) {
            Ok(plan) => Some(plan),
            Err((reason, pc)) => {
                if self.guest_debug {
                    let site = self.fault_site(img, pc).unwrap_or_default();
                    eprintln!("compat C++ no plan reason={reason:?} site={site}");
                }
                None
            }
        }
    }

    fn plan_catch(
        &self,
        img: &Image,
        cpu: &Cpu,
        mut pc: u64,
    ) -> std::result::Result<Transfer, (&'static str, u64)> {
        let thrown = self
            .throw_record(img, cpu.gpr[9], true)
            .ok_or(("throw record", pc))?;
        let limits = || {
            let top = img.read64(img.teb + 8).ok()?;
            let low = img.read64(img.teb + 16).ok()?;
            let sp = cpu.gpr[4].checked_add(8)?;
            ((low.checked_add(56)?..top).contains(&sp) && sp.is_multiple_of(8)).then_some((sp, top))
        };
        let (sp, top) = limits().ok_or(("stack limits", pc))?;
        let mut stack = Stack {
            sp,
            top,
            regs: cpu.gpr,
        };
        let mut ymm = cpu.ymm;
        let mut cleanups = Vec::new();
        let mut table = None;
        for _ in 0..128 {
            if pc == crate::pe::RETURN {
                return Err(("host boundary", pc));
            }
            let fail = |reason| move || (reason, pc);
            img.code(pc).map_err(|_| ("code address", pc))?;
            let entry = self.lookup_cached(img, pc, &mut table);
            if let Some((base, record)) = entry {
                let table = table.as_ref().ok_or_else(fail("dynamic function"))?;
                if base != table.base
                    || record < table.records
                    || record >= table.records + table.count as u64 * FUNCTION_SIZE as u64
                {
                    return Err(("function record", pc));
                }
                if let Some((frame, plan)) =
                    frame_plan(img, table, &stack, record, pc).ok_or_else(fail("frame handler"))?
                {
                    let mut selected = None;
                    for catch in &plan.catches {
                        if matches_type(img, &thrown, catch).ok_or_else(fail("catch type"))? {
                            if catch.object != 0 && catch.adjectives & 8 == 0 {
                                return Err(("catch by value", pc));
                            }
                            selected = Some(catch);
                            break;
                        }
                    }
                    if selected.is_none() && plan.noexcept {
                        return Err(("noexcept frame", pc));
                    }
                    let count = selected.map_or(plan.cleanups.len(), |c| c.cleanup_count);
                    plan.cleanups
                        .get(..count)
                        .and_then(|items| push_cleanups(&mut cleanups, items, frame, top))
                        .ok_or_else(fail("cleanup object"))?;
                    if let Some(catch) = selected {
                        let dst = if catch.object == 0 {
                            None
                        } else {
                            let addr = frame
                                .checked_add(catch.object as u64)
                                .filter(|addr| addr.checked_add(8).is_some_and(|end| end <= top))
                                .ok_or_else(fail("catch object"))?;
                            img.writable(addr, 8).map_err(|_| ("catch object", pc))?;
                            Some(addr)
                        };
                        stack.regs[4] = stack.sp;
                        return Ok(Transfer {
                            cleanups,
                            callback: catch.callback,
                            continuations: catch.continuations,
                            slot: dst,
                            frame,
                            object: thrown.object,
                            destructor: thrown.destructor,
                            regs: stack.regs,
                            ymm,
                        });
                    }
                }
            }
            pc = stack
                .caller(img, pc, entry, Some(&mut ymm))
                .ok_or_else(fail("caller frame"))?;
        }
        Err(("depth", pc))
    }
}

#[cfg(test)]
#[test]
fn primary_follows_fragment_chain_and_rejects_loops() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let b = img.base;
    let table = Table {
        base: b,
        end: b + 0x2000,
        records: b + 0x1100,
        count: 1,
        capacity: 1,
    };
    for (i, (start, record, info)) in [
        (0x1050u32, 0x1100u64, 0x1120u32),
        (0x1030, 0x1128, 0x1140),
        (0x1000, 0x1144, 0x1160),
    ]
    .into_iter()
    .enumerate()
    {
        let p = img.offset(b + record, 12).unwrap();
        for (dst, v) in
            img.mem[p..p + 12]
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip([start, start + 8, info])
        {
            dst.copy_from_slice(&v.to_le_bytes());
        }
        let p = img.offset(b + info as u64, 4).unwrap();
        img.mem[p..p + 4].copy_from_slice(&[[0x21, 0, 1, 0], [0x21, 0, 0, 0], [0x19, 0, 0, 0]][i]);
    }
    assert_eq!(
        primary(&img, &table, table.records),
        Some((0x1000, b + 0x1160))
    );
    let p = img.offset(b + 0x114c, 4).unwrap();
    img.mem[p..p + 4].copy_from_slice(&0x1120u32.to_le_bytes());
    assert!(primary(&img, &table, table.records).is_none());
}
