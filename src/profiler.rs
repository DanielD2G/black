//! Command-line entry to the recorder. Only the host needs Python for analysis.
use std::io;
use std::path::PathBuf;

pub fn start(force: bool) -> io::Result<Option<PathBuf>> {
    let mode = std::env::var("BLACK_PROFILER").unwrap_or_default();
    let flight = match mode.as_str() {
        "" | "0" if !force => return Ok(None),
        "" | "0" | "1" => false,
        "flight" => true,
        _ => return Err(io::Error::other("BLACK_PROFILER must be 0, 1 or flight")),
    };
    let threshold = std::env::var("BLACK_PROFILER_MS")
        .unwrap_or_else(|_| "45".into())
        .parse()
        .map_err(|_| io::Error::other("invalid BLACK_PROFILER_MS"))?;
    let dir = std::env::var_os("BLACK_PERF_DIR").map_or_else(
        || {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis();
            PathBuf::from(".local/prof").join(format!("{stamp}-{}", std::process::id()))
        },
        PathBuf::from,
    );
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    if dir.join("black.perf").exists() {
        return Err(io::Error::other(
            "BLACK_PERF_DIR already contains black.perf, use a new directory",
        ));
    }
    // SAFETY: called from main before either sampler or any guest threads start.
    unsafe {
        std::env::set_var("BLACK_PERF_DIR", &dir);
        for name in [
            "BLACK_PERF",
            "BLACK_PRESENT_STATS",
            "BLACK_GPU_STATS",
            "BLACK_LOAD_STATS",
        ] {
            std::env::set_var(name, "1");
        }
        // Per-operation Vulkan timestamps serialize GPU work. Enable them
        // explicitly when investigating a specific pass.
        for name in ["BLACK_GPU_OPS", "BLACK_GPU_PASSES"] {
            if std::env::var_os(name).is_none() {
                std::env::set_var(name, "0");
            }
        }
    }
    black::start_profiler(&dir.join("black.trace"), flight, threshold)?;
    eprintln!("black-profiler: {}", dir.display());
    Ok(Some(dir))
}

#[cfg(not(target_os = "android"))]
pub fn view(dir: &std::path::Path) -> io::Result<()> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    // The host binary carries the same reader, analyzer and offline viewer as
    // tools/prof. No checkout, browser service, pip modules or temporary code.
    let mut child = Command::new("python3")
        .args(["-I", "-", "view"])
        .arg(dir)
        .stdin(Stdio::piped())
        .spawn()?;
    let result = (|| -> io::Result<()> {
        let mut pipe = child.stdin.take().unwrap();
        writeln!(pipe, "import sys, types\n__file__ = 'tools/prof'")?;
        for (name, src) in [
            ("black_frames", include_str!("../tools/black_frames.py")),
            ("black_trace", include_str!("../tools/black_trace.py")),
        ] {
            writeln!(
                pipe,
                "m = sys.modules['{name}'] = types.ModuleType('{name}')\nm.__file__ = 'tools/{name}.py'"
            )?;
            writeln!(pipe, "exec({src:?}, m.__dict__)")?;
        }
        let html = include_str!("../tools/profiler.html");
        writeln!(pipe, "m.TEMPLATE = {html:?}")?;
        pipe.write_all(include_bytes!("../tools/prof"))
    })();
    let status = child.wait()?;
    result?;
    if !status.success() {
        return Err(io::Error::other("session analysis failed"));
    }
    Ok(())
}
