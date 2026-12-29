use super::*;
use crate::win::unwind::frames::{Frame, Walk};

pub(in crate::vm) const SEH_RETURN: u64 = RETURN + 88;
const SEARCH: u64 = 0;
const UNWIND: u64 = 1;
const CONSOLIDATE: u64 = 2;
const MACHINE: [u64; 3] = [0xc00, 0x630, 0x500];

// The guest may switch threads or start another dispatch in any handler.
const POINTERS: u64 = 0x20;
const DC: u64 = 0x30;
const PHASE: u64 = 0x80;
const LAST: u64 = 0x88;
const NESTED: u64 = 0x90;
const TARGET: u64 = 0x98;
const IP: u64 = 0xa0;
const VALUE: u64 = 0xa8;
const RECORD: u64 = 0xb0;
const CONTEXT: u64 = 0xb8;
const LOCAL_RECORD: u64 = 0xc0;
const LOCAL_CONTEXT: u64 = 0x160;
const WALK: u64 = 0x630;
const HIGH: u64 = 0xb00;
const SIZE: usize = 1232;

const VECTOR: u32 = 0;
const LANGUAGE: u32 = 1;
const TOP: u32 = 2;

impl Vm<'_> {
    // A terminate handler can run during search, cleanup or the catch itself.
    pub(super) fn active_throw(&mut self, pc: u64) -> Option<u64> {
        let mut walk = Walk::at(&self.cpu, pc, self.cpu.gpr[4] + 8);
        for _ in 0..128 {
            if walk.pc >= crate::pe::IMPORTS {
                break;
            }
            let function = self.sys.frame_function(&self.image, walk.pc);
            let frame = self.sys.step(&self.image, &mut walk, 0, function)?;
            let record = if frame.control == self.sys.seh_stub(SEARCH) + 2 {
                frame.establisher + LOCAL_RECORD
            } else if frame.control == self.sys.seh_stub(CONSOLIDATE) + 2
                || frame.control == self.sys.seh_stub(UNWIND) + 2
            {
                self.image.read64(frame.establisher + POINTERS + 8).ok()?
            } else {
                continue;
            };
            if record != 0 && self.image.read32(record).ok()? == CPP {
                return record.checked_add(32);
            }
        }
        None
    }

    // Guest callbacks can change or delete the table. Never cache their answers.
    fn lookup_frame(&mut self, pc: u64, ceiling: u64) -> Result<Option<(u64, u64)>> {
        if let Some(function) = self.sys.frame_function(&self.image, pc) {
            return Ok(Some(function));
        }
        let Some(table) = self.sys.function_callback(pc) else {
            return Ok(None);
        };
        let sp = (ceiling & !15)
            .checked_sub(40)
            .ok_or("function callback stack")?;
        if self.depth >= 16 || sp < self.image.read64(self.image.teb + 16)? {
            return Err("function callback stack".into());
        }
        self.image.writable(sp, 40)?;
        let ip = self.ip;
        let saved = self.cpu.clone();
        let entry = self.call_funclet(sp, table.function, pc, table.context)?;
        self.ip = ip;
        self.cpu.gpr = saved.gpr;
        self.cpu.ymm = saved.ymm;
        self.cpu.mxcsr = saved.mxcsr;
        self.cpu.x87_control = saved.x87_control;
        self.cpu.set_flags(saved.flags());
        self.cpu.x87 = saved.x87;
        Ok((entry != 0).then_some((table.base, entry)))
    }

    pub(in crate::vm) fn lookup_function_entry(&mut self) -> Result<()> {
        let [pc, out, sp] = [1, 2, 4].map(|r| self.cpu.gpr[r]);
        let function = self.lookup_frame(pc, sp)?;
        self.cpu.gpr[0] = self.sys.publish_function(&mut self.image, out, function)?;
        self.cpu.gpr[4] = sp + 8;
        Ok(())
    }

    fn check_seh_frame(&self, f: u64, stub: u64) -> Result<usize> {
        let size = MACHINE.get(stub as usize).ok_or("invalid SEH stub")? + 40;
        if !f.is_multiple_of(16)
            || f < self.image.read64(self.image.teb + 16)?
            || f.saturating_add(size) > self.image.read64(self.image.teb + 8)?
        {
            return Err("no stack for the exception (0xc00000fd)".into());
        }
        self.image.writable(f, size as usize)
    }

    fn seh_frame(&mut self, stub: u64, pc: u64, sp: u64, flags: u64) -> Result<u64> {
        let size = MACHINE[stub as usize] + 40;
        let f = self.cpu.gpr[4].saturating_sub(size) & !15;
        let p = self.check_seh_frame(f, stub)?;
        self.image.mem[p..p + size as usize].fill(0);
        self.words(f + size - 40, &[pc, 0x33, flags, sp, 0x2b])?;
        Ok(f)
    }

    fn words(&mut self, addr: u64, values: &[u64]) -> Result<()> {
        let len = std::mem::size_of_val(values);
        let p = self.image.writable(addr, len)?;
        for (dst, value) in self.image.mem[p..p + len]
            .as_chunks_mut::<8>()
            .0
            .iter_mut()
            .zip(values)
        {
            *dst = value.to_le_bytes();
        }
        Ok(())
    }

    fn enter_seh(&mut self, stub: u64, f: u64, function: u64, args: [u64; 4]) -> Result<()> {
        self.image.code(function)?;
        self.exceptions.handlers += 1;
        self.cpu.gpr[0] = function;
        self.cpu.gpr[4] = f;
        for (reg, value) in [1, 2, 8, 9].into_iter().zip(args) {
            self.cpu.gpr[reg] = value;
        }
        self.cpu.user_flags &= !Cpu::DF;
        self.ip = self.sys.seh_stub(stub);
        Ok(())
    }

    fn capture_seh(&mut self, address: u64, pc: u64, sp: u64) -> Result<()> {
        let p = self.image.writable(address, SIZE)?;
        self.cpu
            .exception_context(&mut self.image.mem[p..p + SIZE], pc);
        self.image.put64(address + 152, sp)
    }

    fn restore_seh(&mut self, address: u64) -> Result<()> {
        let p = self.image.offset(address, SIZE)?;
        self.ip = self.cpu.resume_context(&self.image.mem[p..p + SIZE])?;
        Ok(())
    }

    pub(super) fn raise_seh(&mut self, pc: u64, code: u32, count: u64, args: u64) -> Result<()> {
        let sp = self.cpu.gpr[4] + 8;
        let f = self.seh_frame(SEARCH, pc, sp, self.cpu.flags())?;
        let record = f + LOCAL_RECORD;
        let count = if args == 0 { 0 } else { count.min(15) };
        self.words(
            record,
            &[
                u64::from(code) | ((self.cpu.gpr[2] & 1) << 32),
                0,
                pc,
                count,
            ],
        )?;
        if count != 0 {
            let len = count as usize * 8;
            let src = self.image.offset(args, len)?;
            let dst = self.image.writable(record + 32, len)?;
            self.image.mem.copy_within(src..src + len, dst);
        }
        self.prepare_search(f, pc, sp)?;
        self.continue_search(f)
    }

    // Do not touch the stack of an unhandled fault. RSP itself may be invalid.
    fn fault_handler(&mut self, pc: u64) -> bool {
        if !self.sys.vectored.is_empty() || self.sys.exception_filter != 0 {
            return true;
        }
        let mut walk = Walk::at(&self.cpu, pc, self.cpu.gpr[4]);
        while walk.pc < crate::pe::IMPORTS {
            if self.sys.function_callback(walk.pc).is_some() {
                return true;
            }
            let function = self.sys.frame_function(&self.image, walk.pc);
            let Some(frame) = self.sys.step(&self.image, &mut walk, 1, function) else {
                break;
            };
            if frame.handler != 0 || frame.control == self.sys.seh_stub(UNWIND) + 2 {
                return true;
            }
            if walk.pc == 0 {
                break;
            }
        }
        false
    }

    pub(super) fn fault_seh(&mut self, pc: u64, code: u32, args: &[u64]) -> Result<bool> {
        if !self.fault_handler(pc) {
            return Ok(false);
        }
        let sp = self.cpu.gpr[4];
        let f = self.seh_frame(SEARCH, pc, sp, self.cpu.flags())?;
        let record = f + LOCAL_RECORD;
        self.words(record, &[u64::from(code), 0, pc, args.len() as u64])?;
        self.words(record + 32, args)?;
        self.prepare_search(f, pc, sp)?;
        // If nobody ran, the trap site can still report its original diagnostic.
        self.search(f)
    }

    fn prepare_search(&mut self, f: u64, pc: u64, sp: u64) -> Result<()> {
        let ctx = f + LOCAL_CONTEXT;
        self.words(f + POINTERS, &[f + LOCAL_RECORD, ctx])?;
        self.capture_seh(ctx, pc, sp)?;
        let src = self.image.offset(ctx, SIZE)?;
        self.image.mem.copy_within(src..src + SIZE, src + SIZE);
        for i in 0..16 {
            let reg = self.cpu.ymm[i];
            self.words(f + HIGH + 16 * i as u64, &reg[2..])?;
        }
        Ok(())
    }

    fn language(&mut self, f: u64, stub: u64, frame: &Frame, scope: u32) -> Result<()> {
        let (record, ctx, walk, target) = if stub == SEARCH {
            (f + LOCAL_RECORD, f + LOCAL_CONTEXT, f + WALK, 0)
        } else {
            let ctx = self.image.read64(f + CONTEXT)?;
            (
                self.image.read64(f + RECORD)?,
                ctx,
                ctx,
                self.image.read64(f + IP)?,
            )
        };
        self.words(
            f + DC,
            &[
                frame.control,
                frame.base,
                frame.entry,
                frame.establisher,
                target,
                walk,
                frame.handler,
                frame.data,
                0,
                u64::from(scope),
            ],
        )?;
        self.enter_seh(
            stub,
            f,
            frame.handler,
            [record, frame.establisher, ctx, f + DC],
        )
    }

    fn continue_search(&mut self, f: u64) -> Result<()> {
        if self.search(f)? {
            Ok(())
        } else {
            self.end_search(f)
        }
    }

    fn search(&mut self, f: u64) -> Result<bool> {
        let phase = self.image.read64(f + PHASE)?;
        if phase as u32 == VECTOR {
            let last = self.image.read64(f + LAST)?;
            let index = self
                .sys
                .vectored
                .iter()
                .position(|v| v.0 == last)
                .map_or((phase >> 32) as usize, |i| i + 1);
            if let Some(&(token, handler)) = self.sys.vectored.get(index) {
                self.words(f + PHASE, &[(index as u64) << 32, token])?;
                self.enter_seh(SEARCH, f, handler, [f + POINTERS, 0, 0, 0])?;
                return Ok(true);
            }
            self.image.put64(f + PHASE, LANGUAGE.into())?;
            if self.image.read32(f + LOCAL_RECORD)? == CPP
                && self.image.read32(f + LOCAL_RECORD + 24)? == 4
                && self.use_cpp_plan()
            {
                // The walker still has the original RaiseException arguments and caller.
                self.restore_seh(f + WALK)?;
                self.cpu.gpr[4] -= 8;
                if self.catch_cpp(self.ip)? {
                    return Ok(true);
                }
            }
        }
        let mut scope = 0;
        let mut walk = Walk::read(&self.image, f + WALK)?;
        // A call through a null pointer left its return address at the faulting RSP.
        let mut leaf = walk.pc == 0 && phase as u32 == VECTOR;
        while (leaf || walk.pc != 0) && walk.pc < crate::pe::IMPORTS {
            leaf = false;
            let function = self.lookup_frame(walk.pc, f)?;
            let Some(frame) = self.sys.step(&self.image, &mut walk, 1, function) else {
                let flags = self.image.read32(f + LOCAL_RECORD + 4)?;
                self.image.put32(f + LOCAL_RECORD + 4, flags | 8)?;
                break;
            };
            if frame.control == self.sys.seh_stub(SEARCH) + 2 {
                self.check_seh_frame(frame.establisher, SEARCH)?;
                let parent = self.image.read64(frame.establisher + DC + 24)?;
                if parent != 0 {
                    self.image.put64(f + NESTED, parent)?;
                    let flags = self.image.read32(f + LOCAL_RECORD + 4)?;
                    self.image.put32(f + LOCAL_RECORD + 4, flags | 16)?;
                }
            }
            if frame.control == self.sys.seh_stub(UNWIND) + 2 {
                (walk, scope) = self.interrupted_unwind(frame.establisher)?;
                continue;
            }
            if frame.handler != 0 {
                walk.write(&mut self.image, f + WALK)?;
                self.language(f, SEARCH, &frame, scope)?;
                return Ok(true);
            }
        }
        if self.sys.exception_filter != 0 {
            self.image.put64(f + PHASE, TOP.into())?;
            self.enter_seh(
                SEARCH,
                f,
                self.sys.exception_filter,
                [f + POINTERS, 0, 0, 0],
            )?;
            return Ok(true);
        }
        Ok(false)
    }

    fn end_search(&mut self, f: u64) -> Result<()> {
        let record = f + LOCAL_RECORD;
        self.restore_seh(f + LOCAL_CONTEXT)?;
        let code = self.image.read32(record)?;
        let count = u64::from(self.image.read32(record + 24)?);
        if code == 0xc0000005 && count == 2 && self.image.read64(record + 32)? == 8 {
            let address = self.image.read64(record + 40)?;
            self.uncaught(
                self.ip,
                self.cpu.gpr[4],
                &format!("code={code:#x} execute={address:#x}"),
                None,
            );
            return self.bad_fetch(address);
        }
        self.unhandled_raise(self.ip, self.cpu.gpr[4], code, count, record + 32)
    }

    fn searched(&mut self, f: u64, result: u32) -> Result<()> {
        let phase = self.image.read32(f + PHASE)?;
        let flags = self.image.read32(f + LOCAL_RECORD + 4)?;
        match (phase, result) {
            (LANGUAGE, 0) | (VECTOR | TOP, u32::MAX) => {
                if flags & 1 != 0 {
                    return self.secondary(f, 0xc0000025);
                }
                for i in 0..16 {
                    let addr = f + HIGH + 16 * i as u64;
                    self.cpu.ymm[i][2] = self.image.read64(addr)?;
                    self.cpu.ymm[i][3] = self.image.read64(addr + 8)?;
                }
                self.restore_seh(f + LOCAL_CONTEXT)
            }
            (TOP, _) => self.end_search(f),
            (VECTOR, _) => self.continue_search(f),
            (LANGUAGE, 1 | 2) => {
                let frame = self.image.read64(f + DC + 24)?;
                if result == 2 {
                    self.image.put64(f + NESTED, frame)?;
                    self.image.put32(f + LOCAL_RECORD + 4, flags | 16)?;
                } else if frame == self.image.read64(f + NESTED)? {
                    self.image.put32(f + LOCAL_RECORD + 4, flags & !16)?;
                }
                self.continue_search(f)
            }
            _ => self.secondary(f, 0xc0000026),
        }
    }

    fn secondary(&mut self, f: u64, code: u32) -> Result<()> {
        let ctx = f + LOCAL_CONTEXT;
        let pc = self.image.read64(ctx + 248)?;
        let sp = self.image.read64(ctx + 152)?;
        let flags = self.image.read32(ctx + 68)?;
        let next = self.seh_frame(SEARCH, pc, sp, flags.into())?;
        let record = next + LOCAL_RECORD;
        self.words(next + POINTERS, &[record, next + LOCAL_CONTEXT])?;
        self.words(
            record,
            &[u64::from(code) | 1 << 32, f + LOCAL_RECORD, pc, 0],
        )?;
        let src = self.image.offset(ctx, SIZE)?;
        let dst = self.image.writable(next + LOCAL_CONTEXT, 2 * SIZE)?;
        self.image.mem.copy_within(src..src + SIZE, dst);
        self.image.mem.copy_within(src..src + SIZE, dst + SIZE);
        self.continue_search(next)
    }

    pub(crate) fn unwind_seh(&mut self, ret: u64, extended: bool) -> Result<()> {
        let [target, ip, record, value] = [1, 2, 8, 9].map(|r| self.cpu.gpr[r]);
        if !extended && record != 0 && self.image.read32(record)? == 0x80000026 {
            return self.unwind_jump(ret);
        }
        let sp = self.cpu.gpr[4];
        let f = self.seh_frame(UNWIND, ret, sp + 8, self.cpu.flags())?;
        let ctx = if extended {
            self.image.read64(sp + 40)?
        } else {
            f + LOCAL_CONTEXT
        };
        if !ctx.is_multiple_of(16) {
            return Err("unaligned RtlUnwindEx context".into());
        }
        let record = if record == 0 {
            self.words(f + LOCAL_RECORD, &[0xc0000027, 0, ret, 0])?;
            f + LOCAL_RECORD
        } else {
            self.image.offset(record, 32)?;
            record
        };
        let dst = self.image.writable(ctx, SIZE)?;
        let src = self.image.offset(record, 32)?;
        let len = 32 + 8 * self.image.read32(record + 24)?.min(15) as usize;
        if dst < src + len && src < dst + SIZE {
            return Err("aliased RtlUnwindEx exception record".into());
        }
        let flags = self.image.read32(record + 4)? & 1 | 2 | if target == 0 { 4 } else { 0 };
        self.image.put32(record + 4, flags)?;
        self.capture_seh(ctx, ret, sp + 8)?;
        self.words(f + TARGET, &[target, ip, value, record, ctx])?;
        self.unwind_frames(f, None)
    }

    // A cleanup can raise another exception to reach its own landing pad.
    // Resume at the interrupted frame, skipping the dispatcher's callers.
    fn interrupted_unwind(&self, frame: u64) -> Result<(Walk, u32)> {
        self.check_seh_frame(frame, UNWIND)?;
        let ctx = self.image.read64(frame + DC + 40)?;
        let walk = Walk::read(&self.image, ctx)?;
        if walk.sp() <= frame || walk.pc != self.image.read64(frame + DC)? {
            return Err("invalid collided unwind".into());
        }
        Ok((walk, self.image.read32(frame + DC + 72)?))
    }

    fn unwind_frames(&mut self, f: u64, disposition: Option<u32>) -> Result<()> {
        let target = self.image.read64(f + TARGET)?;
        let ctx = self.image.read64(f + CONTEXT)?;
        let record = self.image.read64(f + RECORD)?;
        self.image.offset(record, 32)?;
        self.image.writable(ctx, SIZE)?;
        let value = self.image.read64(f + VALUE)?;
        let flags = self.image.read32(record + 4)? & 7;
        self.image.put32(record + 4, flags)?;
        self.image.put64(ctx + 120, value)?;
        let mut returning = disposition == Some(1);
        let mut collision = None;
        let mut walk = if disposition == Some(3) {
            let (interrupted, scope) = self.interrupted_unwind(f)?;
            collision = Some(scope);
            interrupted.write(&mut self.image, ctx)?;
            self.image.put64(ctx + 120, value)?;
            interrupted
        } else {
            Walk::read(&self.image, ctx)?
        };
        let mut leaf = false;
        while (leaf || walk.pc != 0) && walk.pc < crate::pe::IMPORTS {
            leaf = false;
            let function = self.lookup_frame(walk.pc, f)?;
            let frame = self
                .sys
                .step(&self.image, &mut walk, 2, function)
                .ok_or_else(|| format!("invalid unwind frame at {:#x}", walk.pc))?;
            if target != 0 && frame.establisher > target {
                break;
            }
            if frame.control == self.sys.seh_stub(SEARCH) + 2 {
                leaf = walk.pc == 0;
                self.image
                    .put64(f + POINTERS + 8, frame.establisher + LOCAL_RECORD)?;
            }
            if frame.control == self.sys.seh_stub(UNWIND) + 2 {
                let (interrupted, scope) = self.interrupted_unwind(frame.establisher)?;
                collision = Some(scope);
                walk = interrupted;
                walk.write(&mut self.image, ctx)?;
                self.image.put64(ctx + 120, value)?;
                continue;
            }
            let reached = target == frame.establisher;
            if !returning && frame.handler != 0 {
                let target_flag = if reached { 0x20 } else { 0 };
                let collided = if collision.is_some() { 0x40 } else { 0 };
                self.image
                    .put32(record + 4, flags | target_flag | collided)?;
                return self.language(f, UNWIND, &frame, collision.unwrap_or(0));
            }
            if reached {
                let ip = self.image.read64(f + IP)?;
                self.image.put64(ctx + 248, ip)?;
                if self.image.read32(record)? == 0x80000026 {
                    self.cpu
                        .restore_unwind_jump(&mut self.image, ctx, record, target, ip)?;
                    self.ip = ip;
                    return Ok(());
                }
                if self.image.read32(record)? == 0x80000029 {
                    return self.consolidate(f, ctx, record);
                }
                return self.restore_seh(ctx);
            }
            collision = None;
            self.exceptions.unwound += 1;
            returning = false;
            walk.write(&mut self.image, ctx)?;
        }
        Err("unreachable RtlUnwindEx target frame (0xc0000029)".into())
    }

    fn consolidate(&mut self, unwind: u64, ctx: u64, record: u64) -> Result<()> {
        self.image.offset(record, 40)?;
        let callback = self.image.read64(record + 32)?;
        let pc = self.image.read64(ctx + 248)?;
        let sp = self.image.read64(ctx + 152)?;
        let flags = self.image.read32(ctx + 68)?;
        self.cpu.gpr[4] = unwind;
        let f = self.seh_frame(CONSOLIDATE, pc, sp, flags.into())?;
        let src = self.image.offset(ctx, SIZE)?;
        let dst = self.image.writable(f + DC, SIZE)?;
        self.image.mem.copy_within(src..src + SIZE, dst);
        let original = self.image.read64(unwind + POINTERS + 8)?;
        self.words(f + POINTERS, &[record, original])?;
        self.enter_seh(CONSOLIDATE, f, callback, [record, 0, 0, 0])
    }

    pub(in crate::vm) fn seh_return(&mut self) -> Result<()> {
        self.blocks += 1;
        let f = self.cpu.gpr[4];
        let stub = self.cpu.gpr[1];
        let result = self.cpu.gpr[0];
        self.check_seh_frame(f, stub)?;
        match stub {
            SEARCH => self.searched(f, result as u32),
            UNWIND if matches!(result as u32, 1 | 3) => self.unwind_frames(f, Some(result as u32)),
            UNWIND => Err(format!("invalid unwind disposition {result:#x}")),
            CONSOLIDATE => {
                self.image.put64(f + DC + 248, result)?;
                self.restore_seh(f + DC)
            }
            _ => Err("invalid SEH return".into()),
        }
    }
}
