use super::*;
use crate::jit2::service::*;

impl Vm<'_> {
    pub(super) fn read_clock(&mut self, aux: bool) -> Result<()> {
        let mut cycles = self.sys.counter().wrapping_mul(3);
        if let Some(tape) = &mut self.benchmark {
            cycles = tape.sample(self.ip, cycles)?;
        }
        self.cpu.gpr[0] = cycles as u32 as u64;
        self.cpu.gpr[2] = cycles >> 32;
        if aux {
            self.cpu.gpr[1] = self.processor_id();
        }
        Ok(())
    }

    pub(super) fn service(&mut self) -> Result<()> {
        let tag = std::mem::take(&mut self.cpu.trap);
        let kind = tag >> 8 & 255;
        let pc = self.ip.wrapping_add_signed((tag >> 24) as i8 as i64);
        match kind {
            CLOCK | CLOCK_AUX => {
                self.read_clock(kind == CLOCK_AUX)?;
                self.ip = pc;
                return Ok(());
            }
            DEBUG if matches!(self.cpu.gpr[0], 1 | 3..=5) => {
                self.ip = pc;
                return Ok(());
            }
            FAR => {
                let (_, i) = fetch::complete(&self.image, self.ip, self.image.code(self.ip)?)
                    .map_err(|_| "incomplete far transfer")?;
                return self.far_branch(&i);
            }
            _ => {}
        }
        let status = (tag >> 32) as u32;
        if status == 0xc0000409 {
            self.sys.termination = Some(status);
            return Err("guest fast fail".into());
        }
        if self.vectored_exception(status, pc)? {
            return Ok(());
        }
        let i =
            Decoder::with_ip(64, self.image.code(self.ip)?, self.ip, DecoderOptions::NONE).decode();
        Err(format!("unhandled guest exception {status:#x}: {i}"))
    }
}
