use super::*;

// Execution reads uploads and shader-visible descriptors at submission time.
// JIT flights own a validated arena view and never borrow the dispatcher's Image.
pub(in crate::win) trait Guest {
    fn bytes(&self, address: u64, len: usize) -> Result<&[u8]>;

    fn read64(&self, address: u64) -> Result<u64> {
        Ok(u64::from_le_bytes(
            self.bytes(address, 8)?.try_into().unwrap(),
        ))
    }

    /// A narrow string without its end.
    fn string(&self, address: u64) -> Result<String> {
        let mut text = String::new();
        for at in 0..4096 {
            match self.bytes(address + at, 1)?[0] {
                0 => return Ok(text),
                byte => text.push(char::from(byte)),
            }
        }
        Err("missing string terminator".into())
    }

    #[cfg(feature = "lab")]
    fn image(&self) -> Result<&Image> {
        Err("remote D3D12 submission needs the dispatcher".into())
    }
}

impl Guest for Image {
    fn bytes(&self, address: u64, len: usize) -> Result<&[u8]> {
        let start = self.offset(address, len)?;
        Ok(&self.mem[start..start + len])
    }
    #[cfg(feature = "lab")]
    fn image(&self) -> Result<&Image> {
        Ok(self)
    }
}

impl Guest for crate::vm::fast::Context {
    fn bytes(&self, address: u64, len: usize) -> Result<&[u8]> {
        let p = self
            .read(address, len)
            .ok_or("unreadable D3D12 submission data")?;
        // Context pins the mapping and permission table for this invocation.
        Ok(unsafe { std::slice::from_raw_parts(p, len) })
    }
}
