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
fn test(path: &str, mode: Option<&str>) -> pe::Result<bool> {
    if std::fs::metadata(path).map_err(|e| e.to_string())?.len() > 512 << 20 {
        return Err("PE file exceeds 512 MiB".into());
    }
    let file = std::fs::read(path).map_err(|e| e.to_string())?;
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
    black::perf::init();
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
    let bench = paths.next_if(|s| {
        matches!(
            s.as_str(),
            "--compare" | "--compare-stores" | "--compare-pages"
        )
    });
    if paths.peek().is_none() {
        eprintln!("usage: black [--compare|--compare-stores|--compare-pages] <exe> ...");
        return 2.into();
    }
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
    status.into()
}
