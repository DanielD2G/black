// AMD64 C scope tables. The frame walker owns the context and the unwind,
// while the language handler selects filters and calls termination funclets.
use super::*;

impl Vm<'_> {
    pub(in crate::vm) fn specific_handler(&mut self, ret: u64) -> Result<()> {
        let [record, frame, sp, context, dc] = [1, 2, 4, 8, 9].map(|r| self.cpu.gpr[r]);
        self.image.offset(dc, 76)?;
        self.image.offset(record, 8)?;
        let flags = self.image.read32(record + 4)?;
        let base = self.image.read64(dc + 8)?;
        let pc = self.image.read64(dc)?;
        let target = self.image.read64(dc + 32)?;
        let table = self.image.read64(dc + 56)?;
        let index = self.image.read32(dc + 72)?;
        let count = self.image.read32(table)?;
        if count > 65536 || index > count {
            return Err("invalid C scope table".into());
        }
        self.image.offset(table, 4 + count as usize * 16)?;
        let address = |rva: u32| {
            base.checked_add(u64::from(rva))
                .ok_or("C scope address overflow")
        };
        let unwinding = flags & 0x66 != 0;
        let mut disposition = 1; // ExceptionContinueSearch
        for i in index..count {
            let at = table + 4 + 16 * u64::from(i);
            let range = address(self.image.read32(at)?)?..address(self.image.read32(at + 4)?)?;
            if !range.contains(&pc) {
                continue;
            }
            let handler = self.image.read32(at + 8)?;
            let landing = self.image.read32(at + 12)?;
            if self.depth >= 16 {
                return Err("C handler depth".into());
            }
            let stack = (sp & !15).checked_sub(56).ok_or("C handler stack")?;
            self.image.writable(stack, 56)?;
            if unwinding {
                if flags & 0x20 != 0 && range.contains(&target) {
                    break;
                }
                if landing != 0 {
                    if address(landing)? == target {
                        break;
                    }
                    continue;
                }
                // A collided unwind must not run the same finally twice.
                self.image.put32(dc + 72, i + 1)?;
                self.call_funclet(stack, address(handler)?, 1, frame)?;
            } else if landing != 0 {
                let decision = if handler == 1 {
                    1 // EXCEPTION_EXECUTE_HANDLER
                } else {
                    let pointers = stack + 40;
                    self.image.put64(pointers, record)?;
                    self.image.put64(pointers + 8, context)?;
                    self.call_funclet(stack, address(handler)?, pointers, frame)? as i32
                };
                if decision < 0 {
                    disposition = 0; // ExceptionContinueExecution with the edited context.
                    break;
                }
                if decision > 0 {
                    let ip = address(landing)?;
                    self.image.code(ip)?;
                    self.cpu.gpr[4] = sp;
                    self.cpu.gpr[1] = frame;
                    self.cpu.gpr[2] = ip;
                    self.cpu.gpr[8] = record;
                    self.cpu.gpr[9] = u64::from(self.image.read32(record)?);
                    return self.unwind_seh(ret, false);
                }
            }
        }
        self.cpu.gpr[4] = sp + 8;
        self.cpu.gpr[0] = disposition;
        self.ip = ret;
        Ok(())
    }
}

#[test]
fn scope_range_filter_and_finally_follow_the_dispatcher() {
    // mov eax,-1; ret. The next funclet records abnormal termination via RDX.
    let mut vm = crate::tests::vm(&[0xb8, 255, 255, 255, 255, 0xc3, 0x89, 0x0a, 0xc3]);
    let base = vm.image.entry - 0x1000;
    let dc = vm.image.stack - 768;
    let table = dc + 80;
    let record = dc + 128;
    let frame = dc + 320;
    let sp = dc - 128;
    vm.image.put64(dc, base + 0x1001).unwrap();
    vm.image.put64(dc + 8, base).unwrap();
    vm.image.put64(dc + 56, table).unwrap();
    vm.image.put32(dc + 72, 0).unwrap();
    vm.image.put64(record, 0xc0000005).unwrap();
    for (i, word) in [2, 0x1000, 0x1002, 0x1000, 0x1006, 0x1000, 0x1002, 0x1006, 0]
        .into_iter()
        .enumerate()
    {
        vm.image.put32(table + i as u64 * 4, word).unwrap();
    }
    let call = |vm: &mut Vm<'_>| {
        vm.cpu.gpr[1] = record;
        vm.cpu.gpr[2] = frame;
        vm.cpu.gpr[4] = sp;
        vm.cpu.gpr[9] = dc;
        vm.specific_handler(base + 0x1005)?;
        assert_eq!(vm.cpu.gpr[4], sp + 8);
        Ok::<_, String>(vm.cpu.gpr[0])
    };
    assert_eq!(call(&mut vm), Ok(0));
    vm.image.put64(dc, base + 0x1002).unwrap();
    assert_eq!(call(&mut vm), Ok(1));
    vm.image.put64(dc, base + 0x1001).unwrap();
    vm.image.put32(record + 4, 0x22).unwrap();
    vm.image.put64(dc + 32, base + 0x1000).unwrap();
    vm.image.put32(frame, 0).unwrap();
    assert_eq!(call(&mut vm), Ok(1));
    assert_eq!(vm.image.read32(frame).unwrap(), 0);
    vm.image.put32(record + 4, 2).unwrap();
    assert_eq!(call(&mut vm), Ok(1));
    assert_eq!(vm.image.read32(frame).unwrap(), 1);
    assert_eq!(vm.image.read32(dc + 72).unwrap(), 2);
    vm.image.put32(frame, 0).unwrap();
    assert_eq!(call(&mut vm), Ok(1));
    assert_eq!(vm.image.read32(frame).unwrap(), 0);
    vm.image.put32(table, u32::MAX).unwrap();
    assert!(call(&mut vm).is_err());
}
