use super::*;

impl Image {
    // Read the delay INT without patching the IAT or adding synthetic modules.
    // The guest's delay helper will use LoadLibrary and GetProcAddress.
    pub fn delay_imports(&self) -> Result<Vec<String>> {
        let img = &self.mem[..(self.gs - self.base) as usize];
        let opt = dword(img, 60)? + 24;
        if dword(img, opt + 108)? <= 13 {
            return Ok(Vec::new());
        }
        let directory = opt + 112 + 13 * 8;
        delay_names(img, dword(img, directory)?, dword(img, directory + 4)?)
    }
}

fn delay_names(img: &[u8], rva: usize, size: usize) -> Result<Vec<String>> {
    let mut names = Vec::new();
    if rva == 0 && size == 0 {
        return Ok(names);
    }
    for desc in bytes(img, rva, size)?.chunks_exact(32).take(1024) {
        if desc.iter().all(|&v| v == 0) {
            return Ok(names);
        }
        let dll = dword(desc, 4)?;
        let int = dword(desc, 16)?;
        // PE32+ delay descriptors use RVAs. The obsolete VA layout only
        // supports 32-bit pointers.
        if dword(desc, 0)? != 1 || dll == 0 || int == 0 {
            return Err("invalid PE64 delay descriptor".into());
        }
        let dll = name(img, dll)?.to_ascii_lowercase();
        for p in (int..).step_by(8) {
            let thunk = quad(img, p)?;
            if thunk == 0 {
                break;
            }
            if names.len() >= 65536 {
                return Err("too many delay imports".into());
            }
            names.push(format!("{dll}!{}", import_symbol(img, thunk)?));
        }
    }
    Err("unterminated delay imports".into())
}

#[test]
fn delay_names_use_the_int_and_require_a_terminator() {
    let mut img = [0u8; 160];
    img[32] = 1;
    img[36] = 96;
    img[44] = 104;
    img[48] = 112;
    img[96..101].copy_from_slice(b"X.DLL");
    img[112] = 136;
    img[120..128].copy_from_slice(&((1u64 << 63) | 7).to_le_bytes());
    img[138..143].copy_from_slice(b"Entry");
    assert_eq!(
        delay_names(&img, 32, 64).unwrap(),
        ["x.dll!Entry", "x.dll!#7"]
    );
    assert!(delay_names(&img, 32, 32).is_err());
    img[112] = 159;
    assert!(delay_names(&img, 32, 64).is_err());
}
