use super::*;
use crate::vm::fast::{Threads, resolve};

const WORDS: [&str; 4] = [
    "GetWindowLongA",
    "GetWindowLongW",
    "GetWindowLongPtrA",
    "GetWindowLongPtrW",
];

/// What a thread says by itself, if it does, after the dispatcher.
fn both(sys: &mut System, img: &mut Image, op: &str, args: [u64; 2]) -> (u64, Option<u64>) {
    let mut cpu = Cpu::default();
    cpu.gpr[4] = img.stack;
    [cpu.gpr[1], cpu.gpr[2]] = args;
    let slow = sys.window(op, &cpu, img).unwrap();
    let mut threads = Threads::default();
    threads.prepare(&mut cpu, sys, img);
    let handler = resolve(&format!("user32.dll!{op}")).unwrap();
    (slow, (handler(&mut cpu) == 0).then_some(cpu.gpr[0]))
}

#[test]
fn a_thread_reads_the_style_and_the_data_of_a_window() {
    let (mut sys, mut img, hwnd) = mouse_window();
    let index = |n: i32| u64::from(n as u32);
    for round in 0..3 {
        match round {
            1 => {
                for (n, value) in [(-16, 0x5000_0003), (-20, 0x8000_0009), (-21, u64::MAX - 5)] {
                    let mut cpu = Cpu::default();
                    [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]] = [hwnd, index(n), value];
                    sys.window("SetWindowLongPtrW", &cpu, &mut img).unwrap();
                }
            }
            2 => assert_eq!(mouse_call(&mut sys, &mut img, "ShowWindow", hwnd, 0), 1),
            _ => {}
        }
        for op in WORDS {
            for n in [-16, -20, -21] {
                let (slow, fast) = both(&mut sys, &mut img, op, [hwnd, index(n)]);
                assert_eq!(fast, Some(slow), "{round} {op} {n}");
            }
            // What is an address, or not there, is for the dispatcher.
            for n in [-4, -6, -8, -12, 0, 4096] {
                let (_, fast) = both(&mut sys, &mut img, op, [hwnd, index(n)]);
                assert_eq!(fast, None, "{round} {op} {n}");
            }
            assert_eq!(both(&mut sys, &mut img, op, [hwnd + 1, index(-21)]).1, None);
        }
    }
    let (slow, _) = both(&mut sys, &mut img, "GetWindowLongPtrW", [hwnd, index(-21)]);
    assert_eq!(slow, u64::MAX - 5);
}
