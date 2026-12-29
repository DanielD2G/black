use super::*;

const INVALID: u64 = (-100i64) as u64;
const ARGUMENT: u32 = 0x01000003;
const LIBRARY: u32 = 0x06000000;
const SYMBOL: u32 = 0x06000001;

// The C ABI passes the single-pointer library handle in a register. The
// 64-bit ErrorState has a 24-byte source location and two u64 metadata fields.
pub(super) fn operation(symbol: &str) -> Option<&str> {
    let op = symbol
        .strip_prefix('?')
        .and_then(|s| s.split_once("@il2cpp_baselib@@"))
        .map_or(symbol, |(op, _)| op);
    matches!(
        op,
        "Baselib_DynamicLibrary_OpenUtf16"
            | "Baselib_DynamicLibrary_OpenUtf8"
            | "Baselib_DynamicLibrary_FromNativeHandle"
            | "Baselib_DynamicLibrary_GetFunction"
            | "Baselib_DynamicLibrary_Close"
            | "Baselib_ErrorState_Explain"
    )
    .then_some(op)
}

impl System {
    pub(super) fn baselib_loader(
        &mut self,
        img: &mut Image,
        op: &str,
        cpu: &Cpu,
        trace: bool,
    ) -> Result<u64> {
        let [a, b, c] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
        if op == "Baselib_DynamicLibrary_Close" {
            if a != INVALID {
                self.free_library(img, a)?;
            }
            return Ok(0);
        }
        let opening = op.ends_with("OpenUtf16") || op.ends_with("OpenUtf8");
        let explain = op == "Baselib_ErrorState_Explain";
        let invalid = if op.ends_with("GetFunction") || explain {
            0
        } else {
            INVALID
        };
        let state = if explain {
            a
        } else if opening {
            b
        } else {
            c
        };
        if state == 0 {
            return Ok(invalid);
        }
        let p = img.offset(state, 48)? + 40;
        let code = u32::from_le_bytes(img.mem[p..p + 4].try_into().unwrap());
        if explain {
            let msg = match code {
                0 => "Success",
                ARGUMENT => "Invalid argument",
                LIBRARY => "Failed to open dynamic library",
                SYMBOL => "Function not found",
                _ => "Unknown error",
            };
            if b != 0 && c as u32 != 0 {
                paths::write(img, b, msg, false, msg.len().min(c as u32 as usize - 1))?;
            }
            return Ok(msg.len() as u64 + 1);
        }
        if code != 0 {
            return Ok(invalid);
        }
        let error = if opening && a != 0 {
            let name = string(img, a, op.ends_with("Utf16"))?;
            let handle = self.load_library(img, &name, 0, trace)?;
            if handle != 0 {
                return Ok(handle);
            }
            LIBRARY
        } else if op.ends_with("FromNativeHandle") {
            if b as u32 == 1 && a != 0 && a != INVALID {
                return Ok(a);
            }
            ARGUMENT
        } else if op.ends_with("GetFunction") && a != INVALID && b != 0 {
            let name = string(img, b, false)?;
            let addr = if a == img.base {
                let export = img.export_target(&name)?;
                self.pe_proc_address(img, a, export, trace)?
            } else if let Some(lib) = self.libraries.by_base(a) {
                let export = lib.module.export(img, &name)?;
                self.pe_proc_address(img, a, export, trace)?
            } else {
                self.public_proc(img, a, name)?
            };
            if addr != 0 {
                return Ok(addr);
            }
            SYMBOL
        } else {
            ARGUMENT
        };
        let p = img.writable(state + 40, 4)?;
        img.mem[p..p + 4].copy_from_slice(&error.to_le_bytes());
        Ok(invalid)
    }
}
