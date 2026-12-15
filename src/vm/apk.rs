use std::ffi::{c_char, c_void};

#[unsafe(no_mangle)]
unsafe extern "C" fn black_run_apk(
    bytes: *const u8,
    size: usize,
    present: extern "C" fn(*mut c_void) -> i32,
    message: *mut c_char,
    capacity: usize,
) -> i32 {
    if bytes.is_null() || size == 0 || size > 512 << 20 || message.is_null() || capacity == 0 {
        return -1;
    }
    let file = unsafe { std::slice::from_raw_parts(bytes, size) };
    let report = std::panic::catch_unwind(|| -> crate::pe::Result<String> {
        let (mut vm, result) = crate::run(file, true, false, true, None)?;
        let value = result?;
        let gpu = vm.sys.d3d12_target();
        let summary = format!(
            "PE x64 · retorno {value:#x}\n{} instrucciones · {} llamadas",
            vm.steps, vm.calls
        );
        if let Some(report) = vm.sys.frame_report12()? {
            return Ok(format!("{summary}\n{report}"));
        }
        if let Some(report) = vm.sys.frame_report()? {
            return Ok(format!("{summary}\n{report}"));
        }
        if gpu.is_null() {
            return Err(format!("{summary}\nSin dispositivo Direct3D 12"));
        }
        let rc = present(gpu);
        if rc != 0 {
            return Err(format!("{summary}\nError de presentación {rc}"));
        }
        Ok(format!("{summary}\nTextura Direct3D 12 presentada"))
    })
    .unwrap_or_else(|_| Err("Fallo interno de Black".into()));
    let (status, text) = match report {
        Ok(text) => (0, text),
        Err(error) => (1, error),
    };
    let len = text.floor_char_boundary((capacity - 1).min(text.len()));
    unsafe {
        std::ptr::copy_nonoverlapping(text.as_ptr(), message.cast(), len);
        *message.add(len) = 0;
    }
    status
}
