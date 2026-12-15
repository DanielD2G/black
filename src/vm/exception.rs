use super::*;

mod vectored;
pub(crate) use vectored::instruction_exception;

impl Vm<'_> {
    #[cold]
    pub(super) fn top_exception_filter(&mut self) -> Result<()> {
        let pointers = self.cpu.gpr[1];
        self.image.offset(pointers, 16)?;
        let record = self.image.read64(pointers)?;
        let header = self.image.read64(record)?;
        if header as u32 == 0xc000_013a {
            self.sys.termination = Some(1);
            return Err("guest process terminated".into());
        }
        let sp = self.cpu.gpr[4];
        let nested = header & (0x10 << 32) != 0;
        let callback = self.sys.exception_filter;
        let result = if nested {
            0
        } else if callback == 0 {
            1
        } else {
            if self.depth >= 16 {
                return Err("guest exception filter depth".into());
            }
            let frame = (sp & !15).checked_sub(40).ok_or("exception filter stack")?;
            self.image.writable(frame, 40)?;
            let result = self.call_funclet(frame, callback, pointers, 0)? as u32;
            // Black has no guest debugger to handle EXCEPTION_CONTINUE_SEARCH.
            if result == 0 { 1 } else { result }
        };
        self.cpu.gpr[4] = sp + 8;
        self.cpu.gpr[0] = u64::from(result);
        Ok(())
    }

    fn unwind_write(&mut self, address: u64, size: u64) {
        if self.image.touches_code(address, size, self.cpu.watch_end) {
            self.clear_links(profile::Flush::Store);
        }
    }

    fn call_funclet(&mut self, stack: u64, addr: u64, object: u64, parent: u64) -> Result<u64> {
        self.image.code(addr)?;
        self.unwind_write(stack, 8);
        self.image.put64(stack, RETURN)?;
        self.cpu.gpr[4] = stack;
        self.cpu.gpr[1] = object;
        self.cpu.gpr[2] = parent;
        self.ip = addr;
        self.depth += 1;
        let result = self.dispatch();
        self.depth -= 1;
        result
    }

    pub(super) fn run_cleanups(
        &mut self,
        stack: u64,
        cleanups: Vec<crate::win::UnwindAction>,
    ) -> Result<()> {
        let record = self.cpu.gpr[8];
        for cleanup in cleanups {
            match cleanup {
                crate::win::UnwindAction::Cleanup {
                    callback,
                    object,
                    indirect,
                    frame,
                } => {
                    let addr = if indirect {
                        self.image.read64(object)?
                    } else {
                        object
                    };
                    self.call_funclet(stack, callback, addr, frame)?;
                }
                crate::win::UnwindAction::Handler(mut handler) => {
                    let sp = handler.prepare(&mut self.image, &mut self.cpu, stack)?;
                    self.unwind_write(sp, stack - sp);
                    let original = self.image.read64(record)?;
                    let flags = if handler.target_frame { 0x22u64 } else { 2 };
                    self.unwind_write(record, 8);
                    self.image.put64(record, original | (flags << 32))?;
                    let result =
                        self.call_funclet(sp, handler.dispatch[6], record, handler.dispatch[3]);
                    // A guest handler can change page protection and publish fresh links.
                    self.unwind_write(record, 8);
                    self.image.put64(record, original)?;
                    if result? as u32 != 1 {
                        return Err("unsupported termination handler disposition".into());
                    }
                }
            }
        }
        Ok(())
    }

    #[cold]
    pub(super) fn catch_cpp(&mut self, ret: u64) -> Result<bool> {
        let Some(plan) = self.sys.exception_plan(&self.image, &self.cpu, ret) else {
            return Ok(false);
        };
        if self.depth >= 16 {
            return Err("C++ handler depth".into());
        }
        // Keep the throwing frame and its exception object live until the catch returns.
        let stack = (self.cpu.gpr[4].checked_sub(56).ok_or("C++ handler stack")? & !15) + 8;
        self.image.writable(stack, 40)?;
        let debug = self.sys.report_catch(&self.image, &self.cpu, ret);
        if debug {
            eprintln!(
                "compat C++ catch cleanups={} handler={}",
                plan.cleanups.len(),
                self.sys
                    .fault_site(&self.image, plan.callback)
                    .unwrap_or_default()
            );
        }
        self.run_cleanups(stack, plan.cleanups)?;
        if let Some(dst) = plan.slot {
            self.image.put64(dst, plan.object)?
        }
        self.cpu.gpr = plan.regs;
        self.cpu.ymm = plan.ymm;
        let result = self.call_funclet(stack, plan.callback, 0, plan.frame)?;
        let continuation = if plan.continuations[0] == 0 {
            result
        } else {
            *plan
                .continuations
                .get(result as usize)
                .filter(|&&pc| pc != 0)
                .ok_or("invalid C++ continuation")?
        };
        self.image.code(continuation)?;
        if plan.destructor != 0 {
            self.call_funclet(stack, plan.destructor, plan.object, 0)?;
        }
        self.cpu.gpr = plan.regs;
        self.cpu.ymm = plan.ymm;
        self.ip = continuation;
        if debug {
            eprintln!(
                "compat C++ resume site={}",
                self.sys
                    .fault_site(&self.image, self.ip)
                    .unwrap_or_default()
            );
        }
        Ok(true)
    }
}
