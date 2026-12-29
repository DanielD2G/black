use super::*;
use crate::win::dll::{AfterAttach, Request};

#[cfg(test)]
mod forward;
#[cfg(test)]
mod limits;
#[cfg(test)]
mod loader;

impl Vm<'_> {
    /// `fixed` is what a library learns about whether it stays until the end.
    fn library_callbacks(&mut self, index: usize, reason: u64, fixed: bool) -> Result<bool> {
        if self.depth >= 16 {
            return Err("DLL callback nesting limit".into());
        }
        let module = &self.sys.libraries.entries[index].module;
        let base = module.base;
        let entry = module.entry;
        let callbacks = module.tls.clone();
        let registers = self.cpu.gpr;
        let vectors = self.cpu.ymm;
        let flags = (self.cpu.nzcv, self.cpu.parity, self.cpu.user_flags);
        let ip = self.ip;
        let frame = (registers[4].checked_sub(48).ok_or("DLL callback stack")? & !15) + 8;
        self.sys.loader_lock(&mut self.image, true)?;
        let mut ok = true;
        let attach = matches!(reason, 1 | 2);
        for (callback, main) in entry
            .filter(|_| !attach)
            .map(|p| (p, true))
            .into_iter()
            .chain(callbacks.into_iter().map(|p| (p, false)))
            .chain(entry.filter(|_| attach).map(|p| (p, true)))
        {
            self.image.put64(frame, RETURN)?;
            self.cpu.gpr[4] = frame;
            self.cpu.gpr[1] = base;
            self.cpu.gpr[2] = reason;
            self.cpu.gpr[8] = fixed.into();
            self.ip = callback;
            self.depth += 1;
            let result = self.dispatch();
            self.depth -= 1;
            let status = result?;
            if main && reason == 1 && status as u32 == 0 {
                ok = false;
            }
        }
        self.sys.loader_lock(&mut self.image, false)?;
        self.cpu.gpr = registers;
        self.cpu.ymm = vectors;
        (self.cpu.nzcv, self.cpu.parity, self.cpu.user_flags) = flags;
        self.ip = ip;
        Ok(ok)
    }

    fn detach_libraries(&mut self, mut detach: Vec<usize>) -> Result<()> {
        while let Some(index) = detach.pop() {
            self.library_callbacks(index, 0, false)?;
            self.sys.retire_library(&mut self.image, index, false)?;
            self.sys.libraries.release_dependencies(index, &mut detach);
        }
        self.clear_unloaded_links();
        Ok(())
    }

    /// Before the program and its own callbacks, the libraries that it cannot wait for.
    pub(super) fn start_libraries(&mut self) -> Result<()> {
        self.cpu.gpr[4] = self.image.stack;
        for index in self.sys.static_libraries(&mut self.image, self.api_trace)? {
            let name = &self.sys.libraries.entries[index].name;
            self.phase = format!("library {name}");
            if !self.attach_library(index, true)? {
                const CODE: u32 = 0xc0000142;
                let name = &self.sys.libraries.entries[index].name;
                eprintln!("compat static library {name} refused to start code={CODE:#x}");
                self.sys.termination = Some(CODE);
                return Err("a static library refused to start".into());
            }
            self.sys.activate_library(&mut self.image, index)?;
        }
        Ok(())
    }

    fn attach_library(&mut self, index: usize, fixed: bool) -> Result<bool> {
        let gs = self.image.teb;
        self.sys.library_tls(&mut self.image, index, gs)?;
        for gs in self.scheduler.tebs() {
            self.sys.library_tls(&mut self.image, index, gs)?;
        }
        self.table.sync(&self.image);
        self.library_callbacks(index, 1, fixed)
    }

    pub(super) fn finish_library(&mut self, request: Request) -> Result<bool> {
        match request {
            Request::Jump(target) => {
                self.ip = target;
                return Ok(true);
            }
            Request::Attach(indices, after) => {
                for index in indices.clone().rev() {
                    if !self.attach_library(index, false)? {
                        let mut detach = vec![];
                        for pending in indices.start..=index {
                            self.sys.retire_library(&mut self.image, pending, true)?;
                            self.sys
                                .libraries
                                .release_dependencies(pending, &mut detach);
                        }
                        for attached in (index + 1..indices.end).rev() {
                            if self.sys.libraries.entries[attached].release() {
                                detach.push(attached);
                            }
                        }
                        self.detach_libraries(detach)?;
                        if matches!(after, AfterAttach::Jump(_)) {
                            return Err("DLL process attach rejected".into());
                        }
                        self.cpu.gpr[0] = 0;
                        return Ok(false);
                    }
                    self.sys.activate_library(&mut self.image, index)?;
                }
                match after {
                    AfterAttach::Return => (),
                    AfterAttach::Lookup {
                        owner,
                        dependencies,
                    } => self
                        .sys
                        .libraries
                        .retain_forward(owner, dependencies, indices.start),
                    AfterAttach::Jump(address) => {
                        self.ip = address;
                        return Ok(true);
                    }
                }
            }
            Request::Detach(index) => {
                self.detach_libraries(vec![index])?;
            }
        }
        Ok(false)
    }

    pub(super) fn notify_libraries(&mut self, reason: u64) -> Result<()> {
        let n = self.sys.libraries.entries.len();
        for offset in 0..n {
            let index = if reason == 3 { n - 1 - offset } else { offset };
            let entry = &self.sys.libraries.entries[index];
            if entry.initialized && entry.notify_threads {
                self.library_callbacks(index, reason, false)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pe::dll::Module;

    fn with_dll(code: &[u8]) -> Vm<'static> {
        let high = 0x6_4000_0000_u64;
        let mut image = Image::parse(&crate::tests::pe(code)).unwrap();
        let mut dll = crate::tests::pe(&[0xb8, 17, 0, 0, 0, 0xc3]);
        dll[0x97] |= 0x20;
        dll[0xb0..0xb8].copy_from_slice(&high.to_le_bytes());
        let library = Module::install(&mut image, &dll, high, 1).unwrap();
        let mut vm = Vm::new(image);
        vm.cpu.gpr[3] = library.entry.unwrap();
        vm.limit = 2000;
        vm
    }

    #[test]
    fn high_dll_keeps_stack_and_data_stores_linked() {
        for sparse in [false, true] {
            let mut vm = with_dll(&[
                0xb9, 128, 0, 0, 0, 0x51, 0x58, 0x89, 0x0b, 0xff, 0xc9, 0x75, 0xf8, 0xc3,
            ]);
            let address = if sparse {
                vm.sys
                    .virtual_alloc(&mut vm.image, 0, 4096, 0x3000, 4)
                    .unwrap()
            } else {
                vm.image.gs + 0x8000
            };
            vm.cpu.gpr[3] = address;
            assert_eq!(vm.run(), Ok(1));
            assert_eq!(vm.steps, 642);
            assert!(vm.returns < 10);
            assert_eq!(vm.image.read64(address), Ok(1));
        }
    }

    #[test]
    fn overwriting_mapped_dll_code_invalidates_the_old_link() {
        for split in [false, true] {
            let mut vm = with_dll(&[0xff, 0xd3, 0xc6, 0x43, 1, 23, 0xff, 0xd3, 0xc3]);
            vm.split_stores = split;
            assert_eq!(vm.run(), Ok(23));
            assert_eq!(vm.steps, 8);
        }
    }

    #[test]
    fn string_stores_invalidate_only_executable_destinations() {
        for baseline in [true, false] {
            for op in [0xa4, 0xaa] {
                for code in [false, true] {
                    let mut vm = with_dll(&[
                        0xff, 0xd3, 0xb0, 23, 0xb9, 1, 0, 0, 0, 0xf3, op, 0xff, 0xd3, 0xc3,
                    ]);
                    if baseline {
                        vm.tier2 = None;
                    }
                    let data = vm.image.gs + 0x8000;
                    vm.cpu.gpr[6] = data;
                    vm.cpu.gpr[7] = if code { vm.cpu.gpr[3] + 1 } else { data + 8 };
                    vm.image.put64(data, 23).unwrap();
                    assert_eq!(vm.run(), Ok(if code { 23 } else { 17 }));
                    if baseline {
                        assert_eq!(vm.returns, if code { 7 } else { 4 });
                    }
                    assert_eq!(vm.cpu.gpr[1], 0);
                    if !code {
                        assert_eq!(vm.image.read64(data + 8), Ok(23));
                    }
                }
            }
        }
    }
}
