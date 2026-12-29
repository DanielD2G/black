use super::*;
use crate::vm::{fast::Context, gate::Gate};
use std::os::unix::fs::FileExt;
use std::sync::Arc;

const SIZE: u64 = 200 << 20;
const STEP: u64 = 8 << 20;

/// Makes the file of the game large and says at the end of every step how far that
/// is. Everything in between is a hole, which takes no room on the disk.
fn enlarge(g: &Guest) {
    let path = g.dir.join("Game/Content/Data.bin");
    let file = fs::File::create(path).unwrap();
    for end in (STEP..=SIZE).step_by(STEP as usize) {
        file.write_all_at(&end.to_le_bytes(), end - 8).unwrap();
    }
}

/// Whether the marks from `start` on are in memory, with nothing after them.
fn arrived(g: &Guest, out: u64, start: u64) -> bool {
    (start + STEP..=SIZE)
        .step_by(STEP as usize)
        .all(|end| g.image.read64(out + end - start - 8) == Ok(end))
        && g.image.read64(out + SIZE - start) == Ok(0)
}

fn clear(g: &mut Guest, out: u64) {
    assert_eq!(g.call("VirtualFree", &[out, SIZE, 0x4000]), 1);
    assert_eq!(g.call("VirtualAlloc", &[out, SIZE, 0x1000, 4]), out);
}

#[test]
fn one_read_of_an_installed_file_has_no_maximum() {
    let mut g = Guest::new();
    enlarge(&g);
    let path = g.text(0, "../content/data.bin", false);
    let mode = g.text(64, "rb", false);
    let errno = g.image.teb + 0x6050;
    let out = g.call("VirtualAlloc", &[0, SIZE + 4096, 0x3000, 4]);
    assert_ne!(out, 0);
    let ov = g.image.base + 256;
    let n = ov + 64;
    let event = g.call("CreateEventA", &[0, 0, 0, 0]);
    let port = g.call(CREATE_PORT, &[u64::MAX, 0, 0, 1]);
    let mut said = Vec::new();
    for way in ["plain", "event", "port"] {
        let flags = if way == "plain" {
            0
        } else {
            FILE_FLAG_OVERLAPPED
        };
        let file = g.call("CreateFileA", &[path, READ, 1, 0, 3, flags as u64]);
        g.image.mem[256..512].fill(0);
        let (count, block) = match way {
            "plain" => (n, 0),
            _ => (0, ov),
        };
        if way == "event" {
            g.image.put64(ov + 24, event).unwrap();
        }
        if way == "port" {
            assert_eq!(g.call(CREATE_PORT, &[file, port, KEY, 0]), port);
        }
        g.call("SetLastError", &[0]);
        let done = g.call("ReadFile", &[file, out, SIZE, count, block]);
        let mut error = g.call("GetLastError", &[]);
        if way != "plain" && (done != 0 || error == 997) {
            error = 0;
            let ended = match way {
                "event" => g.call("WaitForSingleObject", &[event, 0]) == 0,
                _ => {
                    g.call(GET, &[port, n, n + 8, n + 16, 0]) == 1
                        && get32(&g.image, n) == Ok(SIZE as u32)
                        && g.image.read64(n + 8) == Ok(KEY)
                        && g.image.read64(n + 16) == Ok(ov)
                }
            };
            assert!(ended, "{way}");
            assert_eq!(g.image.read64(ov), Ok(0), "{way}");
            assert_eq!(g.call("GetOverlappedResult", &[file, ov, n, 0]), 1);
        }
        said.push((way, get32(&g.image, n).unwrap() as u64, error));
        if error == 0 {
            assert!(arrived(&g, out, 0), "{way}");
        }
        if way == "plain" && error == 0 {
            assert_eq!(g.call("SetFilePointer", &[file, 0, 0, 1]), SIZE);
            // As much as there is left, which is still a lot.
            clear(&mut g, out);
            assert_eq!(g.call("SetFilePointer", &[file, STEP, 0, 0]), STEP);
            let all = u32::MAX.into();
            assert_eq!(g.call("ReadFile", &[file, out, all, n, 0]), 1);
            assert_eq!(get32(&g.image, n), Ok((SIZE - STEP) as u32));
            assert!(arrived(&g, out, STEP));
        }
        assert_eq!(g.call("CloseHandle", &[file]), 1);
        clear(&mut g, out);
    }
    for way in ["fread", "fread_s", "_read"] {
        let f = g.call("fopen", &[path, mode]);
        put32(&mut g.image, errno, 0).unwrap();
        let count = match way {
            "fread" => g.call(way, &[out, SIZE / 2, 2, f]) * (SIZE / 2),
            "fread_s" => g.call(way, &[out, SIZE, 1, SIZE, f]),
            _ => {
                let fd = g.call("_fileno", &[f]);
                g.call(way, &[fd, out, SIZE])
            }
        };
        said.push((way, count, get32(&g.image, errno).unwrap().into()));
        if count == SIZE {
            assert!(arrived(&g, out, 0), "{way}");
            assert_eq!(g.call("feof", &[f]), 0);
            assert_eq!(g.call("fread", &[out, 1, 8, f]), 0);
            assert_eq!(g.call("feof", &[f]), 1);
        }
        assert_eq!(g.call("fclose", &[f]), 0);
        clear(&mut g, out);
    }
    let ways = ["plain", "event", "port", "fread", "fread_s", "_read"];
    assert_eq!(said, ways.map(|way| (way, SIZE, 0)));
    let file = g.call("CreateFileA", &[path, READ, 1, 0, 3, 0]);
    let section = g.call("CreateFileMappingA", &[file, 0, 2, 0, 0, 0]);
    let view = g.call("MapViewOfFile", &[section, 4, 0, 0, 0]);
    let marks = (STEP..=SIZE).step_by(STEP as usize);
    assert!((marks.clone()).all(|end| g.image.read64(view + end - 8) == Ok(end)));
}

fn reading(g: &mut Guest, out: u64) -> (u64, Cpu) {
    let path = g.text(0, "../content/data.bin", false);
    let file = g.call("CreateFileA", &[path, READ, 1, 0, 3, 0]);
    let mut cpu = Cpu::default();
    cpu.gpr[1] = file;
    cpu.gpr[2] = out;
    cpu.gpr[4] = g.image.stack;
    cpu.gpr[8] = SIZE;
    cpu.gpr[9] = g.image.base + 256;
    g.image.put64(cpu.gpr[4] + 40, 0).unwrap();
    (file, cpu)
}

#[test]
fn a_long_read_needs_the_whole_narrow_overlapped_before_writing() {
    let mut g = Guest::new();
    enlarge(&g);
    let out = g.call("VirtualAlloc", &[0, SIZE + 4096, 0x3000, 4]);
    let (_, cpu) = reading(&mut g, out);
    let gate = Arc::new(Gate::default());
    gate.show(Context::view(&g.image));
    let end = out + SIZE + 4096;
    crate::wow::narrow(|| {
        for (bytes, valid) in [(20, true), (16, false)] {
            g.image.put64(cpu.gpr[4] + 40, end - bytes).unwrap();
            let job = g.sys.long_read("ReadFile", &g.image, &cpu, &gate);
            assert_eq!(job.is_some(), valid);
        }
    });
}

#[test]
fn the_memory_map_can_change_in_the_middle_of_a_long_read() {
    let mut g = Guest::new();
    enlarge(&g);
    let out = g.call("VirtualAlloc", &[0, SIZE + 4096, 0x3000, 4]);
    let (file, cpu) = reading(&mut g, out);
    let gate = Arc::new(Gate::default());
    gate.show(Context::view(&g.image));
    let mut between = 0;
    // The thread that reads could end before this one gets to do anything.
    for _ in 0..50 {
        let job = (g.sys.long_read("ReadFile", &g.image, &cpu, &gate)).unwrap();
        let read = std::thread::spawn(job);
        while !read.is_finished() {
            gate.close();
            let begun = g.image.read64(out + STEP - 8) == Ok(STEP);
            if begun && g.image.read64(out + SIZE - 8) == Ok(0) {
                between += 1;
                let other = g.call("VirtualAlloc", &[0, 65536, 0x3000, 4]);
                assert_eq!(g.call("VirtualFree", &[other, 0, 0x8000]), 1);
            }
            gate.open(|| Context::view(&g.image));
        }
        let done = read.join().unwrap();
        assert_eq!(done(&mut g.sys, &mut g.image, &cpu), Ok(Some(1)));
        assert_eq!(get32(&g.image, cpu.gpr[9]), Ok(SIZE as u32));
        assert!(arrived(&g, out, 0));
        assert_eq!(g.call("SetFilePointer", &[file, 0, 0, 0]), 0);
        clear(&mut g, out);
        if between > 1 {
            return;
        }
    }
    panic!("it never waited");
}

#[test]
fn a_long_read_with_a_callback_leaves_the_world_lock_alone() {
    let mut g = Guest::new();
    enlarge(&g);
    assert!(System::file_import("ReadFileEx"));
    let path = g.text(0, "../content/data.bin", false);
    let out = g.call("VirtualAlloc", &[0, SIZE, 0x3000, 4]);
    let flags = FILE_FLAG_OVERLAPPED as u64;
    let file = g.call("CreateFileA", &[path, READ, 1, 0, 3, flags]);
    let gate = Arc::new(Gate::default());
    gate.show(Context::view(&g.image));
    let ov = g.image.base + 256;
    g.image.mem[256..288].fill(0);
    let mut cpu = Cpu::default();
    [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]] = [file, out, SIZE, ov];
    cpu.gpr[4] = g.image.stack;
    g.image.put64(cpu.gpr[4] + 40, g.image.entry).unwrap();
    assert!(System::long("ReadFileEx", &cpu));
    let job = g
        .sys
        .long_read("ReadFileEx", &g.image, &cpu, &gate)
        .unwrap();
    let done = job();
    assert_eq!(g.image.read64(out + SIZE - 8), Ok(SIZE));
    assert_eq!(done(&mut g.sys, &mut g.image, &cpu), Ok(Some(1)));
    assert_eq!(g.image.read64(ov), Ok(0));
    assert_eq!(g.image.read64(ov + 8), Ok(SIZE));
    // One that nobody could call.
    g.image.put64(cpu.gpr[4] + 40, out).unwrap();
    assert!(
        g.sys
            .long_read("ReadFileEx", &g.image, &cpu, &gate)
            .is_none()
    );
}

#[test]
fn a_long_read_goes_back_to_the_dispatcher_when_something_changed() {
    let mut g = Guest::new();
    enlarge(&g);
    let out = g.call("VirtualAlloc", &[0, SIZE + 4096, 0x3000, 4]);
    let (file, cpu) = reading(&mut g, out);
    let n = cpu.gpr[9];
    let gate = Arc::new(Gate::default());
    gate.show(Context::view(&g.image));
    let prepare = |g: &Guest, op: &str, cpu: &Cpu| g.sys.long_read(op, &g.image, cpu, &gate);

    // Somebody moved the file pointer.
    let done = prepare(&g, "ReadFile", &cpu).unwrap()();
    assert_eq!(g.call("SetFilePointer", &[file, 5, 0, 0]), 5);
    assert_eq!(done(&mut g.sys, &mut g.image, &cpu), Ok(None));
    assert_eq!(get32(&g.image, n), Ok(0));
    assert_eq!(g.call("SetFilePointer", &[file, 0, 0, 0]), 0);

    // Memory with code in it is only written with the world lock held.
    let code = out + (100 << 20);
    let job = prepare(&g, "ReadFile", &cpu).unwrap();
    clear(&mut g, out);
    assert_eq!(g.call("VirtualProtect", &[code, 4096, 0x40, n]), 1);
    assert!(prepare(&g, "ReadFile", &cpu).is_none());
    let done = job();
    assert_eq!(g.image.read64(out + SIZE - 8), Ok(0));
    assert_eq!(done(&mut g.sys, &mut g.image, &cpu), Ok(Some(1)));
    assert_eq!(get32(&g.image, n), Ok(SIZE as u32));
    assert!(arrived(&g, out, 0));
    assert_eq!(g.call("VirtualProtect", &[code, 4096, 4, n]), 1);

    // The end of the thread that asked, and the end of the program.
    assert_eq!(g.call("SetFilePointer", &[file, 0, 0, 0]), 0);
    clear(&mut g, out);
    for all in [false, true] {
        let job = prepare(&g, "ReadFile", &cpu).unwrap();
        if all {
            gate.end();
        } else {
            gate.evict();
            gate.open(|| Context::view(&g.image));
        }
        let _ = job();
        assert_eq!(g.image.read64(out + STEP - 8), Ok(0));
    }
}

#[test]
fn a_long_read_leaves_the_stream_like_any_other() {
    let mut g = Guest::new();
    enlarge(&g);
    let path = g.text(0, "../content/data.bin", false);
    let mode = g.text(64, "rb", false);
    let errno = g.image.teb + 0x6050;
    let out = g.call("VirtualAlloc", &[0, SIZE + 4096, 0x3000, 4]);
    let f = g.call("fopen", &[path, mode]);
    let fd = g.call("_fileno", &[f]);
    let gate = Arc::new(Gate::default());
    gate.show(Context::view(&g.image));
    let mut cpu = Cpu::default();
    cpu.gpr[4] = g.image.stack;
    let mut set = |g: &mut Guest, args: [u64; 5]| {
        [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]] = args[..4].try_into().unwrap();
        g.image.put64(cpu.gpr[4] + 40, args[4]).unwrap();
        cpu.clone()
    };
    let part = 12 * STEP;
    for (op, start, args, count) in [
        ("fread", 0, [out, SIZE, 1, f, 0], 1),
        // It asks for more than there is.
        (
            "_fread_nolock",
            part,
            [out, 16, SIZE, f, 0],
            (SIZE - part) / 16,
        ),
        ("fread_s", 0, [out, SIZE, 1, SIZE, f], SIZE),
        ("_read", 0, [fd, out, SIZE, 0, 0], SIZE),
    ] {
        assert_eq!(g.call("fseek", &[f, start, 0]), 0);
        let cpu = set(&mut g, args);
        let job = g.sys.long_read(op, &g.image, &cpu, &gate).unwrap();
        assert_eq!(job()(&mut g.sys, &mut g.image, &cpu), Ok(Some(count)));
        assert!(arrived(&g, out, start), "{op}");
        assert_eq!(g.call("_ftelli64", &[f]), SIZE, "{op}");
        assert_eq!(g.call("feof", &[f]), u64::from(start != 0), "{op}");
        clear(&mut g, out);
    }
    assert_eq!(g.call("rewind", &[f]), 0);

    // A character that went back comes first, and text has no fixed length.
    let cpu = set(&mut g, [out, 1, SIZE, f, 0]);
    assert_eq!(g.call("ungetc", &[b'A' as u64, f]), b'A' as u64);
    assert!(g.sys.long_read("fread", &g.image, &cpu, &gate).is_none());
    assert_eq!(g.call("fread", &[out, 1, SIZE, f]), SIZE);
    assert_eq!(g.image.read64(out).unwrap() as u8, b'A');
    assert_eq!(g.image.read64(out + SIZE - 7), Ok(SIZE));
    assert_eq!(g.call("rewind", &[f]), 0);
    assert_eq!(g.call("_setmode", &[fd, 0x4000]), 0x8000);
    assert!(g.sys.long_read("fread", &g.image, &cpu, &gate).is_none());
    assert_eq!(g.call("_setmode", &[fd, 0x8000]), 0x4000);

    // The memory only has to hold what there is.
    let short = g.call("VirtualAlloc", &[0, 4096, 0x3000, 4]);
    let end = short + 4096;
    for binary in [0x8000, 0x4000] {
        g.call("_setmode", &[fd, binary]);
        for (op, size) in [("fread", 1 << 20), ("fread", 100 << 20), ("_read", 1 << 20)] {
            assert_eq!(g.call("fseek", &[f, SIZE - 8, 0]), 0);
            put32(&mut g.image, errno, 0).unwrap();
            let read = match op {
                "fread" => {
                    assert_eq!(g.call("ungetc", &[b'A' as u64, f]), b'A' as u64);
                    g.call(op, &[end - 9, 1, size, f]) - 1
                }
                _ => g.call(op, &[fd, end - 8, size]),
            };
            assert_eq!((read, get32(&g.image, errno)), (8, Ok(0)), "{op} {size}");
            assert_eq!(g.image.read64(end - 8), Ok(SIZE));
            assert_eq!(g.call("feof", &[f]), u64::from(op == "fread"));
            assert_eq!(g.call("fread", &[end, 1, size, f]), 0);
            assert_eq!(get32(&g.image, errno), Ok(0));
        }
    }
    g.call("_setmode", &[fd, 0x8000]);
    assert_eq!(g.call("rewind", &[f]), 0);

    // Somebody read from it in the meantime.
    let done = g.sys.long_read("fread", &g.image, &cpu, &gate).unwrap()();
    assert_eq!(g.call("fseek", &[f, 5, 0]), 0);
    assert_eq!(done(&mut g.sys, &mut g.image, &cpu), Ok(None));
    assert_eq!(g.call("ftell", &[f]), 5);
    let most = i32::MAX as u64;
    assert_eq!(g.call("_read", &[fd, out, most + 1]), u32::MAX.into());
    assert_eq!(get32(&g.image, g.image.teb + 0x6050), Ok(22));
    assert_eq!(g.call("fclose", &[f]), 0);
}

#[test]
fn the_log_names_the_file_that_was_one_too_many() {
    let mut g = Guest::new();
    let path = g.text(0, "../content/data.bin", false);
    let lines = g.sys.private.listen();
    for id in 0x1000..0x1400 {
        assert_eq!(g.call("CreateFileA", &[path, READ, 1, 0, 3, 0]), id);
    }
    assert_eq!(g.call("CreateFileA", &[path, READ, 1, 0, 3, 0]), u64::MAX);
    assert_eq!(g.image.read64(g.image.teb + 0x68).unwrap() as u32, 4);
    let said = lines.take().join("\n").to_lowercase();
    assert!(said.starts_with("compat file refused path="), "{said}");
    let end = r"\data.bin open=1024 error=4 count=1";
    assert!(said.ends_with(end), "{said}");
}
