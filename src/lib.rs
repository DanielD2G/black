#[cfg(not(target_arch = "aarch64"))]
compile_error!("Black emits AArch64. Build on ARM64 or cross-compile for aarch64-linux-android.");
mod arm;
#[cfg(any(target_os = "android", black_mac_vulkan))]
mod dxil;
#[cfg(any(target_os = "android", black_mac_vulkan))]
mod dxil_spirv;
mod hash;
mod jit2;
pub use jit2::aot::{AotProgress, set_aot_progress};
mod native;
pub use native::perf;
pub mod pe;
mod recorder;
pub use recorder::{finish_profiler, start_profiler};
mod timeline;
mod trial;
mod tso;
pub mod vm;
mod win;
mod wow;
#[cfg(feature = "import-audit")]
pub use win::dll::audit::Inspector;

#[cfg(all(black_mac_vulkan, feature = "lab", feature = "apk"))]
pub use win::mac_lab_receiver;

/// For whoever knows which game comes next, see `BLACK_START_READ`.
pub fn read_ahead() -> pe::Result<()> {
    win::read_ahead()
}

pub fn run(
    file: &[u8],
    linked: bool,
    split: bool,
    pack: bool,
    clocks: Option<vm::ClockTrace>,
) -> pe::Result<(vm::Vm<'_>, pe::Result<u64>)> {
    let bench = clocks.is_some();
    let img = pe::Image::parse(file)?;
    if !bench {
        println!(
            "entry={:#x} tls={} imports={}",
            img.entry,
            img.tls.len(),
            img.imports.len()
        )
    }
    let mut vm = vm::Vm::new(img);
    vm.source = Some(file);
    if !bench {
        if std::env::var_os("BLACK_PROFILE").is_some_and(|v| v == "1") {
            vm.enable_profile();
        }
        vm.limit = match std::env::var("BLACK_MAX_BLOCKS") {
            Ok(value) => value
                .parse::<u64>()
                .ok()
                .filter(|&n| n > 0)
                .ok_or("invalid BLACK_MAX_BLOCKS")?,
            Err(_) if vm.tier2.is_some() && linked => u64::MAX,
            Err(_) => 500_000_000,
        };
    }
    vm.split_stores = split;
    vm.pages.pack = pack;
    if !bench && let Some(mode) = std::env::var_os("BLACK_LOG") {
        if mode == "recent" {
            vm.recent = Some(Box::default());
        } else {
            vm.api_trace = true;
        }
    }
    vm.avx = std::env::var("BLACK_EXPERIMENTAL_AVX").as_deref() == Ok("1");
    vm.benchmark = clocks;
    vm.trace = !bench && std::env::var_os("BLACK_TRACE").is_some();
    vm.chain = linked && !vm.trace;
    if std::env::var_os("BLACK_PARALLEL").is_some_and(|v| v == "0") {
        vm.disable_parallel();
    }
    let t = std::time::Instant::now();
    let result = jit2::aot::measure_guest(|| vm.run());
    println!(
        "elapsed_us={} host_dispatches={} compiled_blocks={} linked={} split_stores={} mappings={}",
        t.elapsed().as_micros(),
        vm.returns,
        vm.compiled,
        vm.chain,
        vm.split_stores,
        vm.pages.mappings
    );
    if !bench {
        native::blocks::report();
        vm.finish_load_stats();
        let (threads, switches) = vm.thread_counts();
        println!(
            "threads={threads} switches={switches} active_tid={}",
            vm.image.tid
        );
        vm.report_parallel();
        println!(
            "phase={} ip={:#x} translated_instructions={} compiled_blocks={} dispatches={} imports_called={}",
            vm.phase, vm.ip, vm.steps, vm.compiled, vm.blocks, vm.calls
        );
        if result.is_err()
            && let Some(name) = vm.image.imports.get(&vm.ip)
        {
            println!("stopped in {name}");
        }
    }
    vm.perf_symbols();
    if let Some(report) = vm.profile_report() {
        print!("{report}");
    }
    if result.is_err() && vm.recent.is_some() {
        vm.report_calls();
        vm.api_trace = true;
    }
    Ok((vm, result))
}

#[cfg(test)]
mod tests;

#[cfg(all(
    test,
    feature = "lab",
    not(any(target_os = "android", black_mac_vulkan))
))]
#[path = "win/d3d11/lab/wire.rs"]
mod wire;

#[cfg(all(
    test,
    feature = "lab",
    not(any(target_os = "android", black_mac_vulkan))
))]
#[path = "win/d3d12/pipeline/lab/validate.rs"]
mod lab12;
