use black::{run, vm::ClockTrace};
use sha2::{Digest, Sha256};
use std::{env, fs, os::unix::process::CommandExt, process::Command};

fn memory_digest(memory: &[u8]) -> [u8; 32] {
    static ZERO: [u8; 16384] = [0; 16384];
    let mut hash = Sha256::new();
    hash.update(memory.len().to_le_bytes());
    for (index, page) in memory.chunks(ZERO.len()).enumerate() {
        if page != &ZERO[..page.len()] {
            hash.update(index.to_le_bytes());
            hash.update(page);
        }
    }
    hash.finalize().into()
}

#[test]
fn preserves_offsets_lengths_and_partial_pages() {
    let mut data = vec![0; 32771];
    let zeros = memory_digest(&data);
    assert_ne!(zeros, memory_digest(&data[..32770]));
    let mut results = std::collections::HashSet::from([zeros]);
    for i in [0, 16383, 16384, 32767, 32768, 32770] {
        data[i] = 1;
        assert!(results.insert(memory_digest(&data)));
        data[i] = 0;
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().collect();
    let [_, exe, expected, path, mode, other] = args.as_slice() else {
        return Err("use tools/compare-startup".into());
    };
    let mut trace = ClockTrace::default();
    if mode == "replay" {
        let bytes = fs::read(path)?;
        if bytes.len() % 16 != 0 || bytes.len() > 16 << 20 {
            return Err("invalid clock trace".into());
        }
        trace.replay = true;
        trace.values = bytes
            .chunks_exact(16)
            .map(|pair| {
                (
                    u64::from_le_bytes(pair[..8].try_into().unwrap()),
                    u64::from_le_bytes(pair[8..].try_into().unwrap()),
                )
            })
            .collect();
    } else if mode != "record" {
        return Err("unknown comparison mode".into());
    }
    let file = fs::read(exe)?;
    let (mut vm, stop) = run(&file, true, false, true, Some(trace))?;
    let trace = vm.benchmark.take().unwrap();
    if trace.pos != trace.values.len() {
        return Err("clock inputs left over".into());
    }
    let Err(stop) = stop else {
        return Err("expected a guest stop".into());
    };
    if expected.is_empty() || !stop.contains(expected) {
        return Err(format!("unexpected stop: {stop}").into());
    }
    vm.cpu.remaining = 0;
    let mut state = Sha256::new();
    state.update(Sha256::digest(&file));
    state.update(memory_digest(&vm.image.mem));
    state.update(format!(
        "{:?} {:?} {} {} {} {stop:?}",
        vm.cpu,
        vm.image.windows.as_slice(),
        vm.ip,
        vm.calls,
        vm.steps
    ));
    let digest = format!("{:x}", state.finalize());
    if trace.replay {
        if &digest != other {
            return Err("different guest state with identical clock inputs".into());
        }
        println!(
            "matched {exe} clocks={} instructions={} imports={}",
            trace.pos, vm.steps, vm.calls
        );
        return Ok(());
    }
    let mut bytes = Vec::with_capacity(trace.pos * 16);
    for (site, value) in trace.values {
        bytes.extend(site.to_le_bytes());
        bytes.extend(value.to_le_bytes());
    }
    fs::write(path, bytes)?;
    // Windows exposes the process ID in the TEB, on the stack and through GetCurrentProcessId.
    Err(Command::new(other)
        .args([exe, expected, path, "replay", &digest])
        .exec()
        .into())
}
