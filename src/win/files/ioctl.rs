use super::*;

const FSCTL_GET_COMPRESSION: u32 = 0x9003c;
const FSCTL_GET_REPARSE_POINT: u32 = 0x900a8;

impl System {
    pub(super) fn device_io_control(&mut self, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        let id = cpu.gpr[1];
        let code = cpu.gpr[2] as u32;
        let sp = cpu.gpr[4];
        let returned = image.read64(sp + 56)?;
        let ov = image.read64(sp + 64)?;
        if returned != 0 && put32(image, returned, 0).is_err() {
            return failure(image, 998, 0);
        }
        let Some(file) = self.files.handles.get(&id) else {
            return failure(image, 6, 0);
        };
        if returned == 0 && ov == 0 {
            return failure(image, 87, 0);
        }
        match code {
            FSCTL_GET_COMPRESSION => (),
            FSCTL_GET_REPARSE_POINT => return failure(image, 4390, 0),
            // This Windows 10 volume has no device pass-through or Windows 11 BypassIO.
            _ => return failure(image, 1, 0),
        }
        let out = image.read64(sp + 40)?;
        let len = image.read64(sp + 48)? as u32;
        if len < 2 {
            return failure(image, 122, 0);
        }
        let Ok(dest) = image.writable(out, 2) else {
            return failure(image, 998, 0);
        };
        let mut event = 0;
        let mut completion = None;
        if file.overlapped {
            if ov == 0 {
                return failure(image, 87, 0);
            }
            if image.writable(ov, completion::layout().size).is_err() {
                return failure(image, 998, 0);
            }
            event = image.read_word(ov + completion::layout().event)?;
            if event & !1 != 0 && !self.sync.is_event(event & !1) {
                return failure(image, 6, 0);
            }
            completion = file.completion(event);
            if completion.as_ref().is_some_and(|(port, _)| !port.reserve()) {
                return failure(image, 8, 0);
            }
        }
        image.mem[dest..dest + 2].fill(0); // COMPRESSION_FORMAT_NONE
        if returned != 0 {
            put32(image, returned, 2)?;
        }
        if file.overlapped {
            completion::progress(image, ov, 0, 2)?;
            if event != 0 {
                self.sync.signal(event & !1, true);
            }
            if let Some((port, key)) = completion {
                self.sync.wake |= port.post(2, key, ov);
            }
        }
        Ok(1)
    }
}
