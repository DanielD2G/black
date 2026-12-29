use super::*;

impl Vm<'_> {
    pub(super) fn fls_callbacks(&mut self, exit: bool) -> Result<()> {
        let callbacks = self.sys.take_fls(exit.then_some(self.image.teb));
        if callbacks.is_empty() {
            return Ok(());
        }
        if self.depth >= 16 {
            return Err("FLS callback nesting limit".into());
        }
        let (ip, sp, value, arg) = (self.ip, self.cpu.gpr[4], self.cpu.gpr[0], self.cpu.gpr[1]);
        let frame = (sp.checked_sub(56).ok_or("FLS stack underflow")? & !15) + 8;
        self.table.sync(&self.image);
        for (callback, data) in callbacks {
            self.image.callable(callback)?;
            self.image.put64(frame, RETURN)?;
            self.cpu.gpr[4] = frame;
            self.cpu.gpr[1] = data;
            self.ip = callback;
            self.depth += 1;
            let result = self.dispatch();
            self.depth -= 1;
            result?;
        }
        self.ip = ip;
        self.cpu.gpr[4] = sp;
        self.cpu.gpr[0] = value;
        self.cpu.gpr[1] = arg;
        Ok(())
    }
}
