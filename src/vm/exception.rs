use super::*;

mod frames;
mod specific;
mod vectored;
pub(super) use frames::SEH_RETURN;
pub(crate) use vectored::instruction_exception;

pub(crate) const CPP: u32 = 0xe06d7363;

/// What the log has to know of the exceptions of a program.
#[derive(Default)]
pub(super) struct Exceptions {
    // The thread and the words of each C++ exception whose handler runs.
    handled: Vec<(u32, u64)>,
    faults: vectored::Faults,
    raised: u64,
    handlers: u64,
    unwound: u64,
    force_plan: Option<bool>,
}

impl Vm<'_> {
    pub(super) fn report_exceptions(&self) {
        let e = &self.exceptions;
        eprintln!(
            "exceptions raised={} handlers={} unwound={}",
            e.raised, e.handlers, e.unwound
        );
    }

    /// Say all that is left to say of an exception that nobody took, or of a
    /// program that gives up. Returns the short form of it for the last line.
    #[cold]
    pub(crate) fn uncaught(&self, pc: u64, sp: u64, what: &str, thrown: Option<u64>) -> String {
        let site = |pc| {
            self.sys
                .fault_site(&self.image, pc)
                .unwrap_or_else(|| format!("{pc:#x}"))
        };
        let mut place = site(pc);
        eprintln!(
            "compat uncaught site={place} tid={} depth={} {what}",
            self.image.tid, self.depth
        );
        if let Some((name, says)) = thrown.and_then(|args| self.sys.thrown(&self.image, args)) {
            eprintln!("compat C++ exception type={name}");
            if let Some(says) = says {
                eprintln!("compat C++ exception what=\"{says}\"");
            }
            place.push_str(&format!(", {name}"));
        }
        if crate::wow::enabled() {
            // 32-bit functions have no tables to walk their frames with.
            let stack: Vec<_> = self.return_addresses(sp).take(16).map(site).collect();
            eprintln!("compat unwind candidates={}", stack.join(","));
        } else {
            self.sys
                .report_frames(&self.image, &self.cpu, pc, sp, self.depth != 0);
        }
        place
    }

    /// Whatever looks like one on the stack of a 32-bit program.
    fn return_addresses(&self, sp: u64) -> impl Iterator<Item = u64> {
        (0..256)
            .map_while(move |i| self.image.read32(sp + 4 * i).ok())
            .map(u64::from)
            .filter(|&pc| self.image.code(pc).is_ok())
    }

    /// The program ends itself through this import.
    #[cold]
    pub(super) fn gives_up(&mut self, what: &str) {
        let pc = self.caller();
        let args = if crate::wow::enabled() {
            self.handled()
        } else {
            self.active_throw(pc).or_else(|| self.handled())
        };
        self.uncaught(pc, self.cpu.gpr[4] + 8, what, args);
    }

    /// Where the program called the function of Windows that is running.
    fn caller(&self) -> u64 {
        let sp = self.cpu.gpr[4];
        let pc = match &self.bridge {
            Some(bridge) => bridge
                .called(self.image.tid, sp)
                .or_else(|| self.return_addresses(sp).next()),
            None => self.image.read64(sp).ok(),
        };
        pc.unwrap_or_default()
    }

    /// The C++ exception whose handler this thread runs.
    fn handled(&self) -> Option<u64> {
        let tid = self.image.tid;
        let handled = self.exceptions.handled.iter().rfind(|(t, _)| *t == tid);
        handled.map(|&(_, args)| args)
    }

    #[cold]
    pub(super) fn fast_fail<T>(&mut self) -> Result<T> {
        const CODE: u32 = 0xc0000409;
        let what = format!("code={CODE:#x} fast_fail={}", self.cpu.gpr[1] as u32);
        self.uncaught(self.ip, self.cpu.gpr[4], &what, None);
        self.sys.termination = Some(CODE);
        Err("guest fast fail".into())
    }

    /// `RaiseFailFastException`: the exception of a program that asks none of its handlers.
    #[cold]
    pub(super) fn raise_fail_fast<T>(&mut self) -> Result<T> {
        let (record, ret) = (self.cpu.gpr[1], self.caller());
        let word = |i: u64| self.image.read64(record.checked_add(8 * i)?).ok();
        let code = word(0).map_or(0xc0000602, |word| word as u32);
        let mut what = format!("code={code:#x} fail_fast");
        // Whoever gives up after an exception of its own says where that one was.
        if let Some(first) = word(2).filter(|&at| at != 0 && at != ret) {
            let site = self.sys.fault_site(&self.image, first);
            what.push_str(&format!(" of={}", site.unwrap_or(format!("{first:#x}"))));
        }
        let thrown = (code == CPP && !crate::wow::enabled()).then(|| record + 32);
        self.uncaught(ret, self.cpu.gpr[4] + 8, &what, thrown);
        self.sys.termination = Some(code);
        Err("guest fast fail".into())
    }

    /// False leaves it to the import: an exception that only names a thread.
    #[cold]
    pub(super) fn raise_exception(&mut self, ret: u64) -> Result<bool> {
        let [code, count, args] = [1, 8, 9].map(|r| self.cpu.gpr[r]);
        let (code, count) = (code as u32, u64::from(count as u32));
        if code == 0x406d1388 {
            return Ok(false);
        }
        self.exceptions.raised += 1;
        if crate::wow::enabled()
            || ret >= crate::pe::IMPORTS
                && self.sys.vectored.is_empty()
                && self.sys.exception_filter == 0
        {
            return self.unhandled_raise(ret, self.cpu.gpr[4] + 8, code, count, args);
        }
        self.raise_seh(ret, code, count, args)?;
        Ok(true)
    }

    fn use_cpp_plan(&mut self) -> bool {
        *self
            .exceptions
            .force_plan
            .get_or_insert_with(|| std::env::var("BLACK_EXCEPTIONS").as_deref() == Ok("plan"))
            || self.sys.missing_frame_handler(&self.image)
    }

    fn unhandled_raise<T>(&self, ret: u64, sp: u64, code: u32, count: u64, args: u64) -> Result<T> {
        let word = |i: u64| self.image.read64(args.checked_add(8 * i)?).ok();
        let mut what = format!("code={code:#x}");
        let mut thrown = None;
        if code == CPP {
            // One without a type throws again what is being handled.
            thrown = match word(2) {
                Some(0) => self.handled(),
                _ => Some(args),
            };
        } else if count != 0 && args != 0 {
            let words: Vec<_> = (0..count.min(4)).map_while(word).collect();
            what.push_str(&format!(" words={words:x?}"));
        }
        let place = self.uncaught(ret, sp, &what, thrown);
        Err(format!(
            "guest exception {code:#010x} at {ret:#x} ({place})"
        ))
    }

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

    fn call_funclet(&mut self, stack: u64, addr: u64, object: u64, parent: u64) -> Result<u64> {
        self.image.code(addr)?;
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
                    let original = self.image.read64(record)?;
                    let flags = if handler.target_frame { 0x22u64 } else { 2 };
                    self.image.put64(record, original | (flags << 32))?;
                    let result =
                        self.call_funclet(sp, handler.dispatch[6], record, handler.dispatch[3]);
                    // A guest handler can change page protection and publish fresh links.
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
        let handled = (self.image.tid, self.cpu.gpr[9]);
        self.exceptions.handled.push(handled);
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
        let last = self.exceptions.handled.iter().rposition(|h| *h == handled);
        self.exceptions.handled.remove(last.unwrap());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_throw_without_a_type_is_the_one_that_its_thread_handles() {
        let mut v = crate::tests::vm(&[0xc3]);
        let import = crate::pe::IMPORTS;
        v.image
            .imports
            .insert(import, "kernel32.dll!RaiseException".into());
        let args = crate::win::test_throw(&mut v.image, b".?AVError@@\0");
        let raise = |v: &mut Vm, code: u32, args| {
            for (r, value) in [(1, code.into()), (2, 1), (8, 4), (9, args)] {
                v.cpu.gpr[r] = value;
            }
            v.invoke(import).unwrap_err()
        };
        let named = ", .?AVError@@)";
        assert!(raise(&mut v, CPP, args).ends_with(named));
        assert!(raise(&mut v, 0xe0000001, args).ends_with("ff00)"));
        let again = args - 64;
        for i in 0..4 {
            v.image.put64(again + 8 * i, 0).unwrap();
        }
        let tid = v.image.tid;
        assert!(!raise(&mut v, CPP, again).ends_with(named));
        v.exceptions.handled.push((tid + 1, args));
        assert!(!raise(&mut v, CPP, again).ends_with(named));
        v.exceptions.handled.push((tid, args));
        assert!(raise(&mut v, CPP, again).ends_with(named));
        assert!(!raise(&mut v, CPP, 8).ends_with(named));
    }
}
