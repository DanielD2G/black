use super::*;

impl Vm<'_> {
    fn exit_callback(&mut self, callback: u64) -> Result<()> {
        if self.depth >= 16 {
            return Err("CRT exit callback nesting limit".into());
        }
        let sp = self.cpu.gpr[4];
        let frame = (sp.checked_sub(48).ok_or("CRT exit stack underflow")? & !15) + 8;
        self.image.put64(frame, RETURN)?;
        self.cpu.gpr[4] = frame;
        self.cpu.gpr[1] = 0;
        self.cpu.gpr[2] = 0;
        self.cpu.gpr[8] = 0;
        self.ip = callback;
        self.depth += 1;
        let result = self.dispatch();
        self.depth -= 1;
        self.cpu.gpr[4] = sp;
        result.map(|_| ())
    }

    pub(super) fn crt_cleanup(&mut self, quick: bool) -> Result<()> {
        if quick {
            while let Some(callback) = self.sys.at_quick_exit.pop() {
                self.exit_callback(callback)?;
            }
        } else {
            if let Some(callback) = self.sys.tls_atexit.take() {
                self.exit_callback(callback)?;
            }
            // A handler may register a new one, or terminate the process itself.
            while let Some(callback) = self.sys.at_exit.pop() {
                self.exit_callback(callback)?;
            }
            self.sys.close_crt_streams(&mut self.image)?;
        }
        Ok(())
    }

    pub(super) fn crt_exit(&mut self, op: &str) -> Result<()> {
        let status = self.cpu.gpr[1] as u32;
        match op {
            "exit" | "_cexit" => self.crt_cleanup(false)?,
            "quick_exit" => self.crt_cleanup(true)?,
            "_Exit" | "_exit" | "_c_exit" => {}
            _ => unreachable!(),
        }
        if matches!(op, "_cexit" | "_c_exit") {
            self.cpu.gpr[4] += 8;
            Ok(())
        } else {
            self.sys.termination = Some(status);
            Err("guest process exited".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pe::IMPORTS;

    const STATUS: u64 = 0x1234_5678_fedc_ba98;

    fn guest(import: Option<&str>) -> Vm<'static> {
        let mut code = vec![0x48, 0xb9];
        code.extend(STATUS.to_le_bytes());
        if import.is_some() {
            code.extend([0x48, 0xb8]);
            code.extend(IMPORTS.to_le_bytes());
            code.extend([0xff, 0xd0, 0x0f, 0x0b]); // call rax; ud2
        } else {
            code.extend([0x48, 0x89, 0xc8, 0xc3]); // mov rax,rcx; ret
        }
        let start = code.len() as u64;
        for digit in 1..=4 {
            // Append a hex digit to [rbx] and clobber the return register.
            code.extend([0xc1, 0x23, 4, 0x83, 3, digit, 0x31, 0xc0, 0xc3]);
        }
        let mut vm = crate::tests::vm(&code);
        if let Some(import) = import {
            vm.image.imports.insert(IMPORTS, import.into());
        }
        vm.cpu.gpr[3] = vm.image.stack - 1024;
        vm.image.put64(vm.cpu.gpr[3], 0).unwrap();
        let tls = vm.image.entry + start;
        vm.sys.tls_atexit = Some(tls);
        vm.sys.at_exit.extend([tls + 9, tls + 18]);
        vm.sys.at_quick_exit.push(tls + 27);
        vm
    }

    #[test]
    fn crt_exits_select_handlers_and_truncate_only_process_status() {
        for (import, order) in [
            (Some("api-ms-win-crt-runtime-l1-1-0.dll!exit"), 0x132),
            (Some("ucrtbase.dll!quick_exit"), 4),
            (Some("msvcrt.dll!_exit"), 0),
            (Some("ucrtbase.dll!_Exit"), 0),
            (None, 0x132),
        ] {
            let mut vm = guest(import);
            let expected = if import.is_some() {
                STATUS as u32 as u64
            } else {
                STATUS
            };
            assert_eq!(vm.run(), Ok(expected), "{import:?}");
            assert_eq!(vm.ip, RETURN);
            assert_eq!(vm.cpu.gpr[0], expected);
            assert_eq!(vm.image.read64(vm.cpu.gpr[3]), Ok(order));
            assert_eq!(vm.depth, 0);
        }
    }

    #[test]
    fn invalid_exit_callback_does_not_report_success() {
        let mut vm = guest(Some("ucrtbase.dll!exit"));
        vm.sys.at_exit.push(1);
        assert!(vm.run().is_err());
        assert_eq!(vm.sys.termination, None);
        assert_eq!(vm.depth, 0);
        assert_eq!(vm.ip, 1);
        assert_eq!(vm.image.read64(vm.cpu.gpr[3]), Ok(1));
    }
}
