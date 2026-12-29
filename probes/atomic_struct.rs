#![allow(dead_code, unused_imports)]
#[path = "../src/win/d3d11/dxbc.rs"]
mod dxbc;
use std::io::Write;
use std::path::Path;
use std::process::Command;

fn validate(validator: &str, words: &[u32], target: &str) {
    let mut child = Command::new(validator)
        .args(["--target-env", target, "-"])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let data = words
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect::<Vec<_>>();
    child.stdin.take().unwrap().write_all(&data).unwrap();
    assert!(child.wait().unwrap().success());
}

fn main() {
    let mut args = std::env::args().skip(1);
    let val = args.next().unwrap();
    for (n, name) in args.enumerate() {
        let bytes = std::fs::read(&name).unwrap();
        let mut slots = vec![(7, 4)];
        let base = dxbc::compile_storage12(&bytes);
        let wave = dxbc::compile_maximal12(&bytes, &mut slots);
        if wave.is_err() {
            assert_eq!(slots, [(7, 4)]);
        }
        let kernel = match n {
            0 => {
                assert!(wave.is_err());
                base.unwrap()
            }
            1 => {
                assert!(base.is_err());
                wave.unwrap()
            }
            _ => {
                let Ok(extra) = wave else { continue };
                assert!(base.is_err());
                extra
            }
        };
        if n < 2 {
            assert_eq!(kernel.bindings.len(), 1);
            let b = kernel.bindings[0];
            assert_eq!(
                (b.number, b.layers, b.vectors),
                (162, dxbc::Binding::RAW, 24)
            );
        }
        if n > 0 {
            assert!(slots.is_empty());
            assert!(
                kernel
                    .words
                    .windows(3)
                    .any(|a| a[0] == 0x30010 && a[2] == 6023)
            );
        }
        for target in [if n == 0 { "vulkan1.0" } else { "vulkan1.1" }, "vulkan1.3"] {
            validate(&val, &kernel.words, target);
        }
        println!(
            "{} validated {}",
            Path::new(&name).file_name().unwrap().to_string_lossy(),
            kernel.words.len()
        );
    }
}
