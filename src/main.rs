mod profiler;
use black::{pe, run, vm};

fn compare(file: &[u8], mode: &str) -> pe::Result<()> {
    let variant = |optimized: bool, tape: vm::ClockTrace| {
        run(
            file,
            mode != "--compare" || optimized,
            mode == "--compare-stores" && !optimized,
            mode != "--compare-pages" || optimized,
            Some(tape),
        )
    };
    let (mut control, stop) = variant(false, vm::ClockTrace::default())?;
    let tape = control.benchmark.take().unwrap().values;
    control.cpu.remaining = 0;
    for optimized in [true, true, false, false, true, true, false] {
        let replay = vm::ClockTrace {
            values: tape.clone(),
            replay: true,
            pos: 0,
        };
        let (mut vm, result) = variant(optimized, replay)?;
        vm.cpu.remaining = 0;
        if vm.cpu != control.cpu
            || vm.image.mem != control.image.mem
            || vm.image.windows.as_slice() != control.image.windows.as_slice()
            || vm.ip != control.ip
            || vm.calls != control.calls
            || result != stop
            || vm.benchmark.unwrap().pos != tape.len()
        {
            return Err("divergent guest state".into());
        }
    }
    println!(
        "matched 8 runs with {} translated instructions, {} replayed clock inputs, stop={stop:?}",
        control.steps,
        tape.len()
    );
    Ok(())
}
// Keep the original file for reads through the program's own handle.
// Replacing its path cannot change the mapped inode. As for the AOT cache,
// the backing file must not be rewritten or truncated in place during use.
enum Program {
    Mapped(*mut libc::c_void, usize),
    Bytes(Vec<u8>),
}

impl Program {
    fn open(path: &str) -> pe::Result<Self> {
        use std::io::Read;
        use std::os::fd::AsRawFd;
        let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
        let size = file.metadata().map_err(|e| e.to_string())?.len() as usize;
        if size > 512 << 20 {
            return Err("PE file exceeds 512 MiB".into());
        }
        if size != 0 {
            let ptr = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    size,
                    libc::PROT_READ,
                    libc::MAP_PRIVATE,
                    file.as_raw_fd(),
                    0,
                )
            };
            if ptr != libc::MAP_FAILED {
                return Ok(Self::Mapped(ptr, size));
            }
        }
        let mut bytes = Vec::with_capacity(size);
        file.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        Ok(Self::Bytes(bytes))
    }
}

impl std::ops::Deref for Program {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            Self::Mapped(ptr, size) => unsafe { std::slice::from_raw_parts(ptr.cast(), *size) },
            Self::Bytes(bytes) => bytes,
        }
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        if let Self::Mapped(ptr, size) = self {
            unsafe {
                libc::munmap(*ptr, *size);
            }
        }
    }
}

fn test(path: &str, mode: Option<&str>) -> pe::Result<bool> {
    let file = Program::open(path)?;
    if let Some(mode) = mode {
        compare(&file, mode)?;
        return Ok(true);
    }
    let (vm, result) = run(&file, true, false, true, None)?;
    match result {
        Ok(v) => {
            println!("returned {v:#x}");
            Ok(true)
        }
        Err(e) => {
            println!("stopped: {e}");
            if vm.api_trace {
                let addresses: Vec<_> = (0..96)
                    .filter_map(|i| vm.image.read64(vm.cpu.gpr[4].checked_add(8 * i)?).ok())
                    .filter(|&ip| vm.image.code(ip).is_ok())
                    .take(6)
                    .collect();
                eprintln!("guest stack {addresses:x?}");
            }
            Ok(false)
        }
    }
}
fn main() -> std::process::ExitCode {
    if std::env::var_os("BLACK_START_READ").is_some_and(|v| v == "1") {
        return black::read_ahead().map_or_else(
            |e| {
                eprintln!("{e}");
                1.into()
            },
            |()| 0.into(),
        );
    }
    if !std::env::var_os("BLACK_LOCAL_GPU").is_some_and(|v| v == "0")
        && std::env::var_os("BLACK_LAB_DIR").is_some()
    {
        eprintln!("BLACK_LAB_DIR requires BLACK_LOCAL_GPU=0");
        return 2.into();
    }
    let mut status = 0;
    let mut paths = std::env::args().skip(1).peekable();
    #[cfg(all(black_mac_vulkan, feature = "lab", feature = "apk"))]
    if paths.next_if(|s| s == "--lab-receiver").is_some() {
        let (Some(path), None) = (paths.next(), paths.next()) else {
            eprintln!("usage: black --lab-receiver <private directory>");
            return 2.into();
        };
        if let Err(e) = black::mac_lab_receiver(std::path::Path::new(&path)) {
            eprintln!("Black display receiver: {e}");
            return 1.into();
        }
        return 0.into();
    }
    let profile = paths.next_if(|s| s == "--profiler").is_some();
    #[cfg(not(target_os = "android"))]
    if profile && paths.next_if(|s| s == "view").is_some() {
        let (Some(path), None) = (paths.next(), paths.next()) else {
            eprintln!("usage: black --profiler view <session>");
            return 2.into();
        };
        return profiler::view(std::path::Path::new(&path)).map_or_else(
            |e| {
                eprintln!("black-profiler: {e}");
                1.into()
            },
            |()| 0.into(),
        );
    }
    let bench = paths.next_if(|s| {
        matches!(
            s.as_str(),
            "--compare" | "--compare-stores" | "--compare-pages"
        )
    });
    if paths.peek().is_none() {
        eprintln!(
            "usage: black [--profiler] [--compare|--compare-stores|--compare-pages] <exe> ..."
        );
        return 2.into();
    }
    let session = match profiler::start(profile) {
        Ok(session) => session,
        Err(e) => {
            eprintln!("black-profiler: {e}");
            return 2.into();
        }
    };
    black::perf::init();
    for path in paths {
        println!("{path}");
        match test(&path, bench.as_deref()) {
            Ok(true) => {}
            Ok(false) => status = status.max(1),
            Err(e) => {
                eprintln!("{path}: {e}");
                status = 2
            }
        }
    }
    black::perf::finish();
    if let Some(dir) = session {
        if let Err(e) = black::finish_profiler() {
            eprintln!("black-profiler: {}: {e}", dir.display());
            status = 2;
        }
        #[cfg(not(target_os = "android"))]
        if profile && let Err(e) = profiler::view(&dir) {
            eprintln!("black-profiler: {e}, raw capture at {}", dir.display());
            status = 2;
        }
    }
    status.into()
}

#[test]
fn executable_source_survives_a_path_replacement() {
    let root = std::env::temp_dir().join(format!("black-image-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("program");
    std::fs::write(&path, [17; 1024]).unwrap();
    let source = Program::open(path.to_str().unwrap()).unwrap();
    assert!(matches!(source, Program::Mapped(..)));
    std::fs::write(root.join("other"), [42; 1024]).unwrap();
    std::fs::rename(root.join("other"), &path).unwrap();
    assert_eq!(&source[..], &[17; 1024]);
    std::fs::remove_dir_all(root).unwrap();
}
