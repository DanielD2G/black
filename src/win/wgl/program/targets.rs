use super::*;

unsafe extern "C" {
    #[cfg_attr(target_os = "macos", link_name = "glGenFramebuffersEXT")]
    fn glGenFramebuffers(n: i32, p: *mut u32);
    #[cfg_attr(target_os = "macos", link_name = "glGenRenderbuffersEXT")]
    fn glGenRenderbuffers(n: i32, p: *mut u32);
    #[cfg_attr(target_os = "macos", link_name = "glDeleteFramebuffersEXT")]
    fn glDeleteFramebuffers(n: i32, p: *const u32);
    #[cfg_attr(target_os = "macos", link_name = "glDeleteRenderbuffersEXT")]
    fn glDeleteRenderbuffers(n: i32, p: *const u32);
    #[cfg_attr(target_os = "macos", link_name = "glBindFramebufferEXT")]
    fn glBindFramebuffer(target: u32, id: u32);
    #[cfg_attr(target_os = "macos", link_name = "glBindRenderbufferEXT")]
    fn glBindRenderbuffer(target: u32, id: u32);
    #[cfg_attr(target_os = "macos", link_name = "glCheckFramebufferStatusEXT")]
    fn glCheckFramebufferStatus(target: u32) -> u32;
    #[cfg_attr(target_os = "macos", link_name = "glFramebufferTexture2DEXT")]
    fn glFramebufferTexture2D(target: u32, attach: u32, tex: u32, id: u32, level: i32);
    #[cfg_attr(target_os = "macos", link_name = "glFramebufferRenderbufferEXT")]
    fn glFramebufferRenderbuffer(target: u32, attach: u32, rb: u32, id: u32);
    #[cfg_attr(target_os = "macos", link_name = "glRenderbufferStorageEXT")]
    fn glRenderbufferStorage(target: u32, format: u32, w: i32, h: i32);
    #[cfg_attr(target_os = "macos", link_name = "glGenerateMipmapEXT")]
    fn glGenerateMipmap(target: u32);
}

pub(super) fn extension(op: &str) -> bool {
    matches!(
        op,
        "glGenFramebuffers"
            | "glDeleteFramebuffers"
            | "glBindFramebuffer"
            | "glGenRenderbuffers"
            | "glDeleteRenderbuffers"
            | "glBindRenderbuffer"
            | "glRenderbufferStorage"
            | "glFramebufferRenderbuffer"
            | "glFramebufferTexture2D"
            | "glCheckFramebufferStatus"
            | "glGenerateMipmap"
    )
}

pub(super) fn call(op: &str, cpu: &Cpu, img: &mut Image, default_fb: u32) -> Gl<u64> {
    let [a, b, c, d] = [
        cpu.gpr[1] as u32,
        cpu.gpr[2] as u32,
        cpu.gpr[8] as u32,
        cpu.gpr[9] as u32,
    ];
    unsafe {
        match op {
            "glBindFramebuffer" => glBindFramebuffer(a, if b == 0 { default_fb } else { b }),
            "glBindRenderbuffer" => glBindRenderbuffer(a, b),
            "glCheckFramebufferStatus" => return Ok(glCheckFramebufferStatus(a).into()),
            "glGenerateMipmap" => glGenerateMipmap(a),
            "glFramebufferTexture2D" => {
                glFramebufferTexture2D(a, b, c, d, stack(cpu, img, 5)? as i32)
            }
            "glFramebufferRenderbuffer" => glFramebufferRenderbuffer(a, b, c, d),
            "glRenderbufferStorage" => {
                if c > 16384 || d > 16384 || c * d > MAX_READ as u32 / 4 {
                    return Err(INVALID_VALUE);
                }
                glRenderbufferStorage(a, b, c as i32, d as i32);
            }
            "glGenFramebuffers"
            | "glGenRenderbuffers"
            | "glDeleteFramebuffers"
            | "glDeleteRenderbuffers" => {
                if a > 65536 {
                    return Err(INVALID_VALUE);
                }
                if a == 0 {
                    return Ok(0);
                }
                let ptr = cpu.gpr[2];
                let len = a as usize * 4;
                let mut ids = vec![0; a as usize];
                if op.starts_with("glGen") {
                    let p = img.writable(ptr, len).map_err(|_| INVALID_OPERATION)?;
                    if op == "glGenFramebuffers" {
                        glGenFramebuffers(a as i32, ids.as_mut_ptr());
                    } else {
                        glGenRenderbuffers(a as i32, ids.as_mut_ptr());
                    }
                    for (dst, id) in img.mem[p..p + len]
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip(ids)
                    {
                        *dst = id.to_le_bytes();
                    }
                } else {
                    let p = img.offset(ptr, len).map_err(|_| INVALID_OPERATION)?;
                    for (id, src) in ids.iter_mut().zip(img.mem[p..p + len].as_chunks::<4>().0) {
                        *id = u32::from_le_bytes(*src);
                    }
                    if op == "glDeleteFramebuffers" {
                        ids.retain(|&id| id != default_fb);
                        glDeleteFramebuffers(ids.len() as i32, ids.as_ptr());
                    } else {
                        glDeleteRenderbuffers(a as i32, ids.as_ptr());
                    }
                }
            }
            _ => return Err(INVALID_OPERATION),
        }
    }
    Ok(0)
}
