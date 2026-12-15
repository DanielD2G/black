use super::*;

impl Vm<'_> {
    pub(super) fn drive_wave(&mut self) -> Result<()> {
        if self.sys.poll_wave(&mut self.image)? {
            self.clear_links(profile::Flush::Resume);
        }
        if self.sys.wave_playing() {
            self.scheduler.until = self
                .scheduler
                .until
                .min(self.blocks.saturating_add(threads::SLICE));
        }
        while let Some([proc, handle, message, instance, header]) =
            self.sys.next_wave(&mut self.image)?
        {
            self.wave_callback(proc, [handle, message, instance, header])?;
        }
        Ok(())
    }

    fn wave_callback(&mut self, proc: u64, args: [u64; 4]) -> Result<()> {
        if self.depth >= 16 {
            return Err("wave callback depth".into());
        }
        let frame = (self.cpu.gpr[4] & !15)
            .checked_sub(56)
            .ok_or("wave callback stack")?;
        let teb = self.image.teb + 0x68;
        let at = self.image.writable(teb, 4)?;
        let last_error: [u8; 4] = self.image.mem[at..at + 4].try_into().unwrap();
        if self.image.touches_code(frame, 48, u64::MAX) || self.image.touches_code(teb, 4, u64::MAX)
        {
            self.clear_links(profile::Flush::Resume);
        }
        self.image.put64(frame, RETURN)?;
        self.image.put64(frame + 40, 0)?;
        let mut callback = Cpu {
            gs: self.cpu.gs,
            fs: self.cpu.fs,
            teb: self.cpu.teb,
            selectors: self.cpu.selectors,
            processor: self.cpu.processor,
            mxcsr: 0x1f80,
            x87_control: 0x27f,
            nzcv: 1 << 29,
            parity: 1,
            watch_end: self.cpu.watch_end,
            ..Cpu::default()
        };
        callback.gpr[4] = frame;
        for (r, v) in [1, 2, 8, 9].into_iter().zip(args) {
            callback.gpr[r] = v;
        }
        let interrupted = std::mem::replace(&mut *self.cpu, callback);
        let ip = std::mem::replace(&mut self.ip, proc);
        self.table.sync(&self.image);
        self.depth += 1;
        let result = self.dispatch();
        self.depth -= 1;
        *self.cpu = interrupted;
        self.ip = ip;
        result?;
        let at = self.image.writable(teb, 4)?;
        self.image.mem[at..at + 4].copy_from_slice(&last_error);
        Ok(())
    }
}

#[test]
fn wave_callback_preserves_the_interrupted_context_and_fifth_argument() {
    let mut v = crate::tests::vm(&[
        0x48, 0x8b, 0x44, 0x24, 0x28, 0x48, 0x89, 0x01, 0x48, 0x89, 0x51, 0x08, 0x4c, 0x89, 0x41,
        0x10, 0x4c, 0x89, 0x49, 0x18, 0xc3,
    ]);
    v.cpu.gpr[4] = v.image.stack - 512;
    v.cpu.gpr[0] = 0xabcdef;
    v.cpu.nzcv = 123;
    v.cpu.ymm[2] = [9, 8, 7, 6];
    let saved = v.cpu.gpr;
    let ip = v.ip;
    let out = v.image.stack - 256;
    v.image.put64(out, 999).unwrap();
    v.wave_callback(v.image.entry, [out, 42, 0x8765432123456789, 77])
        .unwrap();
    for (i, expected) in [0, 42, 0x8765432123456789, 77].into_iter().enumerate() {
        assert_eq!(v.image.read64(out + 8 * i as u64), Ok(expected));
    }
    assert_eq!(v.ip, ip);
    assert_eq!(v.cpu.gpr, saved);
    assert_eq!(v.cpu.nzcv, 123);
    assert_eq!(v.cpu.ymm[2], [9, 8, 7, 6]);
    assert_eq!(v.depth, 0);
}
