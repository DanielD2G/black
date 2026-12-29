use super::*;
use crate::win::windows::{Call, Callback};

impl Vm<'_> {
    fn window_callback(&mut self, call: Call) -> Result<u64> {
        if self.depth >= 16 {
            return Err("window callback depth".into());
        }
        let sp = self.cpu.gpr[4];
        let ip = self.ip;
        // Keep the original arguments and CREATESTRUCT above the 32-byte shadow store.
        let frame = sp
            .checked_sub(160)
            .and_then(|n| (n & !15).checked_sub(40))
            .ok_or("window callback stack")?;
        self.image.put64(frame, RETURN)?;
        self.cpu.gpr[4] = frame;
        for (k, arg) in [1, 2, 8, 9].into_iter().zip(call.args) {
            self.cpu.gpr[k] = arg;
        }
        self.ip = call.proc;
        if self.api_trace {
            eprintln!("window callback {:#x} {:x?}", call.proc, call.args);
        }
        self.depth += 1;
        let result = self.dispatch();
        self.depth -= 1;
        if result.is_ok() {
            self.ip = ip;
            self.cpu.gpr[4] = sp;
        }
        result
    }

    fn window_message(&mut self, args: [u64; 4]) -> Result<u64> {
        if let Some(call) = self.sys.windows.call_for(args) {
            self.window_callback(call)
        } else {
            Ok(0)
        }
    }

    pub(super) fn deliver_window(&mut self, request: Callback) -> Result<()> {
        self.table.sync(&self.image);
        let mut result = self.cpu.gpr[0];
        match request {
            Callback::Dispatch { call, out } => {
                let value = self.window_callback(call)?;
                if let Some(ptr) = out {
                    if ptr != 0 {
                        self.image.put64(ptr, value)?;
                    }
                    result = 1;
                } else {
                    result = value;
                }
            }
            Callback::Create { hwnd, info } => {
                let accepted = self.window_message([hwnd, 0x81, 0, info])? != 0;
                if !accepted || self.window_message([hwnd, 1, 0, info])? as i32 == -1 {
                    if accepted {
                        self.window_message([hwnd, 2, 0, 0])?;
                    }
                    self.window_message([hwnd, 0x82, 0, 0])?;
                    self.sys.windows.remove(hwnd);
                    result = 0;
                } else {
                    for args in self.sys.windows.created(hwnd) {
                        self.window_message(args)?;
                    }
                    if !self.sys.windows.is_window(hwnd) {
                        result = 0;
                    }
                }
            }
            Callback::Destroy(hwnd) => {
                self.window_message([hwnd, 2, 0, 0])?;
                self.window_message([hwnd, 0x82, 0, 0])?;
                self.sys.windows.remove(hwnd);
            }
            Callback::Reference(call) => {
                self.window_callback(call)?;
            }
            Callback::Notify(batch) => {
                for args in batch {
                    self.window_message(args)?;
                }
            }
            Callback::Locales(batch) => {
                for call in batch {
                    if self.window_callback(call)? as u32 == 0 {
                        break;
                    }
                }
            }
            Callback::Enumerate(batch) => {
                for call in batch {
                    if self.window_callback(call)? as u32 == 0 {
                        result = 0;
                        break;
                    }
                }
            }
        }
        self.cpu.gpr[0] = result;
        Ok(())
    }
}
