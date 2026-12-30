use super::*;
use crate::win::files::concurrent::Transfer;
use std::sync::Barrier;

fn moved(count: usize, pos: usize) -> Option<Transfer> {
    Some(Transfer {
        count,
        disk: false,
        pos: Some(pos),
    })
}

#[test]
fn mounted_cursor_is_shared_and_independent_opens_start_at_zero() {
    let mut g = Guest::new();
    let mut files = NativeFiles::default();
    g.sys.prepare_files(&mut files);
    let path = "../content/data.bin";
    let open = || files.open(path, READ as u32, 1, 3, 0).unwrap().0;
    let a = open();
    let b = open();
    assert_ne!(a, b);
    assert_eq!(files.open(path, READ as u32, 0, 3, 0), None);
    let gate = Barrier::new(5);
    let mut output = [0; 10];
    std::thread::scope(|scope| {
        for chunk in output.chunks_mut(2) {
            let files = &files;
            let gate = &gate;
            scope.spawn(move || {
                gate.wait();
                let read =
                    unsafe { files.transfer(a, false, 2, None, |_| Some(chunk.as_mut_ptr())) };
                assert!(read.is_some_and(|t| t.count == 2 && t.disk));
            });
        }
    });
    output.sort_unstable();
    assert_eq!(&output, b"0123456789");
    assert_eq!(files.position(a, Some((0, 1, true))), Some(10));
    assert_eq!(files.position(b, Some((0, 1, true))), Some(0));
    assert_eq!(files.close(a), Some(1));
    assert_eq!(open(), a);
    assert_eq!(g.call("SetFilePointer", &[a, 0, 0, 1]), 0);
    assert_eq!(files.position(a, None), None);
    assert_eq!(g.call("LockFile", &[b, 0, 0, 3, 0]), 1);
    g.sys.prepare_files(&mut files);
    assert_eq!(files.position(a, None), None);
    assert_eq!(g.call("UnlockFile", &[b, 0, 0, 3, 0]), 1);
    g.sys.prepare_files(&mut files);
    assert_eq!(files.position(a, None), Some(10));
}

#[test]
fn overlapping_temporary_handles_keep_contents_quota_and_cursors_across_dispatch() {
    let mut g = Guest::new();
    let mut files = NativeFiles::default();
    g.sys.prepare_files(&mut files);
    let path = "test.bin";
    let a = files.open(path, (READ | WRITE) as u32, 3, 2, 0).unwrap().0;
    let b = files.open(path, READ as u32, 3, 3, 0).unwrap().0;
    assert_eq!(files.position(a, Some((3, 0, true))), Some(3));
    let bytes = *b"hello";
    assert_eq!(
        unsafe { files.transfer(a, true, 5, None, |_| Some(bytes.as_ptr().cast_mut())) },
        moved(5, 8)
    );
    assert_eq!(files.position(b, None), Some(8));
    let mut buf = [0; 8];
    assert_eq!(
        unsafe {
            files.transfer(b, false, 12, None, |n| {
                assert_eq!(n, buf.len());
                Some(buf.as_mut_ptr())
            })
        },
        moved(8, 8)
    );
    assert_eq!(&buf, b"\0\0\0hello");
    assert_eq!(
        files.position(a, Some((MAX_TEMP as i64, 0, true))),
        Some(MAX_TEMP)
    );
    assert_eq!(
        unsafe { files.transfer(a, true, 5, None, |_| Some(bytes.as_ptr().cast_mut())) },
        None
    );
    assert_eq!(g.sys.files.bytes, 8);
    assert_eq!(g.call("SetFilePointer", &[a, 0, 0, 1]), MAX_TEMP as u64);
    assert_eq!(g.call("SetFilePointer", &[b, 0, 0, 1]), 8);
    assert_eq!(g.call("SetFilePointer", &[a, 4, 0, 0]), 4);
    assert_eq!(g.call("SetEndOfFile", &[a]), 1);
    g.sys.prepare_files(&mut files);
    assert_eq!(files.position(b, None), Some(4));
    assert_eq!(files.close(b), Some(1));
    assert_eq!(files.close(a), Some(1));
    assert_eq!(g.sys.files.bytes, 4);
    assert_eq!(g.sys.files.files[r"c:\ship\test.bin"], b"\0\0\0h");
}

fn request(g: &mut Guest, file: u64, ov: u64) -> Cpu {
    let mut cpu = Cpu::default();
    cpu.gpr[1] = file;
    cpu.gpr[2] = ov + 64;
    cpu.gpr[4] = g.image.stack;
    cpu.gpr[8] = 5;
    cpu.gpr[9] = ov + 80;
    let offset = if crate::wow::enabled() { 8 } else { 16 };
    g.image.put64(ov + offset, 3).unwrap();
    g.image.put64(cpu.gpr[4] + 40, ov).unwrap();
    cpu
}

fn submit(g: &mut Guest, file: u64, ov: u64) {
    let cpu = request(g, file, ov);
    let job = g.sys.submit_read(&mut g.image, &cpu).unwrap().unwrap();
    assert_eq!(job()(&mut g.sys, &mut g.image, &cpu), Ok(Some(0)));
    assert!(g.sys.pending_file_io());
    assert_eq!(g.image.read64(ov), Ok(STATUS_PENDING));
    assert_eq!(g.call("GetLastError", &[]), 997);
}

#[test]
fn pooled_read_publishes_one_packet_and_completes_waiting_result() {
    let mut g = Guest::new();
    let (file, port, ov) = mounted_port(&mut g);
    let n = ov + 96;
    let mut files = NativeFiles::default();
    g.sys.prepare_files(&mut files);
    let other = files.open("other.bin", WRITE as u32, 3, 2, 0).unwrap().0;
    submit(&mut g, file, ov);
    assert_eq!(files.position(other, None), Some(0));
    assert_eq!(g.call(GET, &[port, n, n + 8, n + 16, 0]), 0);
    assert_eq!(files.close(other), Some(1));
    g.call("GetOverlappedResult", &[file, ov, n, 1]);
    let wait = g.sys.sync.pending.take().unwrap();
    g.sys.poll_file_io(&mut g.image).unwrap();
    assert!(g.sys.pending_file_io() && !g.sys.sync.wake);
    assert_eq!(g.sys.poll_wait(&mut g.image, 1, &wait), Ok(None));
    assert!(g.sys.unserved_reads().unwrap().work());
    g.sys.poll_file_io(&mut g.image).unwrap();
    assert!(!g.sys.pending_file_io() && std::mem::take(&mut g.sys.sync.wake));
    assert_eq!(g.sys.poll_wait(&mut g.image, 1, &wait), Ok(Some(1)));
    assert_eq!(get32(&g.image, n), Ok(5));
    assert_eq!(g.image.read64(ov), Ok(0));
    assert_eq!(&g.image.mem[320..325], b"34567");
    assert_eq!(g.call(GET, &[port, n, n + 8, n + 16, 0]), 1);
    assert_eq!(get32(&g.image, n), Ok(5));
    assert_eq!(g.image.read64(n + 8), Ok(KEY));
    assert_eq!(g.image.read64(n + 16), Ok(ov));
    assert_eq!(g.call(GET, &[port, n, n + 8, n + 16, 0]), 0);
}

/// On a device the system answers this for itself.
#[cfg(not(target_os = "android"))]
#[test]
fn cached_read_leaves_later_pages_armed() {
    use crate::win::files::host_io::cached::IN_MEMORY;
    let mut g = Guest::new();
    let (file, port, ov) = mounted_port(&mut g);
    let mut cpu = request(&mut g, file, ov);
    let size = crate::pe::arena::page_size() as u64;
    let page = (g.image.stack & !(size - 1)) - size;
    cpu.gpr[2] = page - 2;
    let mut table = crate::native::Dispatch::new();
    assert!(table.track(&g.image, page..page + 1));
    IN_MEMORY.set(Some(true));
    cpu.gpr[8] = 0;
    assert!(g.sys.submit_read(&mut g.image, &cpu).unwrap().is_none());
    // Only two bytes remain before EOF, even though five were requested.
    cpu.gpr[8] = 5;
    g.image.put64(ov + 16, 8).unwrap();
    let job = g.sys.submit_read(&mut g.image, &cpu).unwrap().unwrap();
    assert!(g.image.code_watch().protected(page));
    assert_eq!(job()(&mut g.sys, &mut g.image, &cpu), Ok(Some(0)));
    IN_MEMORY.set(None);
    assert!(g.image.code_watch().protected(page));
    let at = g.image.offset(page - 2, 2).unwrap();
    assert_eq!(&g.image.mem[at..at + 2], b"89");
    let n = ov + 96;
    assert_eq!(g.call(GET, &[port, n, n + 8, n + 16, 0]), 1);
    assert_eq!(get32(&g.image, n), Ok(2));
    assert_eq!(g.image.read64(n + 16), Ok(ov));
}

#[cfg(not(target_os = "android"))]
#[test]
fn what_is_in_memory_is_read_by_the_thread_that_asks() {
    use crate::win::files::host_io::cached::IN_MEMORY;
    IN_MEMORY.set(Some(true));
    let mut g = Guest::new();
    let (file, port, ov) = mounted_port(&mut g);
    let n = ov + 96;
    let cpu = request(&mut g, file, ov);
    let job = g.sys.submit_read(&mut g.image, &cpu).unwrap().unwrap();
    // Until the call ends nobody else can know about the read.
    assert!(!g.sys.pending_file_io());
    let done = job();
    assert_eq!(done(&mut g.sys, &mut g.image, &cpu), Ok(Some(0)));
    assert_eq!(g.call("GetLastError", &[]), 997);
    assert!(!g.sys.pending_file_io() && g.sys.unserved_reads().is_none());
    assert_eq!(g.image.read64(ov), Ok(0));
    assert_eq!(&g.image.mem[320..325], b"34567");
    assert_eq!(g.call("GetOverlappedResult", &[file, ov, n, 0]), 1);
    assert_eq!(get32(&g.image, n), Ok(5));
    assert_eq!(g.call(GET, &[port, n, n + 8, n + 16, 0]), 1);
    assert_eq!(get32(&g.image, n), Ok(5));
    assert_eq!(g.image.read64(n + 8), Ok(KEY));
    assert_eq!(g.image.read64(n + 16), Ok(ov));
    assert_eq!(g.call(GET, &[port, n, n + 8, n + 16, 0]), 0);

    // The disk has it, so others wait for it.
    IN_MEMORY.set(Some(false));
    submit(&mut g, file, ov);
    assert!(g.sys.unserved_reads().unwrap().work());
    g.sys.poll_file_io(&mut g.image).unwrap();
    assert_eq!(g.call(GET, &[port, n, n + 8, n + 16, 0]), 1);

    // Nothing is posted for a file that another thread closed during the call.
    for memory in [true, false] {
        IN_MEMORY.set(Some(memory));
        let cpu = request(&mut g, file, ov);
        let job = g.sys.submit_read(&mut g.image, &cpu).unwrap().unwrap();
        assert_eq!(g.call("CloseHandle", &[file]), 1);
        assert_eq!(job()(&mut g.sys, &mut g.image, &cpu), Ok(None));
        assert!(!g.sys.pending_file_io());
        assert_eq!(g.call(GET, &[port, n, n + 8, n + 16, 0]), 0);
        let path = g.image.base;
        let again = [path, READ, 1, 0, 3, FILE_FLAG_OVERLAPPED as u64];
        assert_eq!(g.call("CreateFileA", &again), file);
        assert_eq!(g.call(CREATE_PORT, &[file, port, KEY, 1]), port);
    }
}

#[test]
fn a_32_bit_program_sees_the_end_of_a_read_in_its_own_structure() {
    let mut g = Guest::new();
    let (file, _, ov) = mounted_port(&mut g);
    g.image.put32(ov + 20, 0xdeadbeef).unwrap();
    crate::wow::narrow(|| {
        submit(&mut g, file, ov);
        assert_eq!(g.image.read64(ov), Ok(STATUS_PENDING));
        assert!(g.sys.unserved_reads().unwrap().work());
        g.sys.poll_file_io(&mut g.image).unwrap();
        assert_eq!(g.image.read64(ov), Ok(5 << 32));
        assert_eq!(g.image.read64(ov + 8), Ok(3));
        submit(&mut g, file, ov);
        assert_eq!(g.call("CancelIoEx", &[file, ov]), 1);
        assert_eq!(g.image.read64(ov), Ok(STATUS_CANCELLED));
        assert_eq!(g.image.read32(ov + 20), Ok(0xdeadbeef));
    });
}

#[test]
fn cancelled_reads_never_write_to_a_reused_handle_or_post_twice() {
    for (close, done) in [(true, false), (true, true), (false, false), (false, true)] {
        let mut g = Guest::new();
        let (file, port, ov) = mounted_port(&mut g);
        submit(&mut g, file, ov);
        let reads = g.sys.unserved_reads().unwrap();
        // The data may have come already, and only its delivery is missing.
        assert!(!done || reads.work());
        if close {
            assert_eq!(g.call("CloseHandle", &[file]), 1);
            let path = g.image.base;
            assert_eq!(g.call("CreateFileA", &[path, READ, 1, 0, 3, 0]), file);
        } else {
            assert_eq!(g.call("CancelIoEx", &[file, ov]), 1);
        }
        assert!(!g.sys.pending_file_io());
        let n = ov + 96;
        assert_eq!(g.call(GET, &[port, n, n + 8, n + 16, 0]), 0);
        assert_eq!(g.call("GetLastError", &[]), 995);
        assert_eq!(g.image.read64(n + 16), Ok(ov));
        assert!(done || reads.work());
        g.sys.poll_file_io(&mut g.image).unwrap();
        assert_eq!(g.image.read64(ov), Ok(STATUS_CANCELLED));
        assert_eq!(g.image.read64(ov + 64), Ok(0));
        assert_eq!(g.call(GET, &[port, n, n + 8, n + 16, 0]), 0);
        assert_eq!(g.call("GetLastError", &[]), 258);
    }
}

#[test]
fn an_open_outlives_the_table_that_it_started_with() {
    let mut g = Guest::new();
    let mut files = NativeFiles::default();
    let name = "../content/data.bin";
    let path = r"c:\content\data.bin";
    let host = g.dir.join("Game/Content/Data.bin");
    let update = g.dir.join("update");
    let read = |mount: &Mount| {
        let entry = mount.clone().open(path).unwrap();
        let mut bytes = vec![0; entry.size];
        entry.read(0, &mut bytes).unwrap();
        String::from_utf8(bytes).unwrap()
    };
    // Opens the file while `change` runs with the lookup half way. Then the
    // file on disk changes, and the thread looks for it twice as the
    // dispatcher does. Returns the size of what was opened and both contents.
    let mut during = |g: &mut Guest, change: &dyn Fn(&mut Guest)| {
        fs::write(&host, "0123456789").unwrap();
        fs::write(&update, "another").unwrap();
        g.sys.prepare_files(&mut files);
        let mount = g.sys.files.resident().mount.clone().unwrap();
        let users = mount.users();
        let (opened, a, b) = std::thread::scope(|scope| {
            let names = mount.hold();
            let opening = scope.spawn(|| {
                let opened = files.open(name, READ as u32, 1, 3, 0);
                fs::rename(&update, &host).unwrap();
                (opened, read(&mount), read(&mount))
            });
            while mount.users() == users {
                std::thread::yield_now();
            }
            change(g);
            drop(names);
            opening.join().unwrap()
        });
        let size = opened.map(|(id, _)| {
            let size = files.position(id, None).unwrap();
            assert_eq!(files.close(id), Some(1));
            size
        });
        (size, a, b)
    };
    // Whoever enters the dispatcher takes the table away and leaves another.
    let publish = |g: &mut Guest| g.sys.prepare_files(&mut NativeFiles::default());
    let new = || "another".to_string();
    let old = || "0123456789".to_string();

    let done = during(&mut g, &|g| {
        assert_eq!(g.sys.files.handles.len(), 0);
        publish(g);
    });
    assert_eq!(done, (Some(10), new(), new()));
    // Written meanwhile, and so in memory.
    let done = during(&mut g, &|g| {
        let copy = b"written".to_vec().into();
        g.sys.files.files.insert(path.into(), copy);
        publish(g);
    });
    assert_eq!(done, (Some(7), new(), new()));
    g.sys.files.files.remove(path);
    // The dispatcher gets the file that was open, and only once.
    let done = during(&mut g, &|g| {
        let away = r"C:\Users\Player\Documents";
        g.sys.files.set_directory(away.into());
        publish(g);
    });
    assert_eq!(done, (None, old(), new()));
    g.sys.files.set_directory(r"C:\Ship".into());
    let done = during(&mut g, &|g| {
        g.sys.files.set_attrs(path, FILE_ATTRIBUTE_READONLY);
        publish(g);
    });
    assert_eq!(done, (None, old(), new()));
    g.sys.files.set_attrs(path, 0);
    let done = during(&mut g, &|g| assert_eq!(g.sys.files.handles.len(), 0));
    assert_eq!(done, (None, old(), new()));
}

/// One thread is in and out of the dispatcher, which takes the table away and
/// leaves another one each time. What the others hear without it always holds,
/// and two that share a stream read each part of it once.
#[test]
fn threads_ask_and_read_while_the_table_comes_and_goes() {
    const WORDS: u32 = 50_000;
    const NAME: &str = r"C:\Content\Data.bin";
    let mut g = Guest::new();
    let bytes: Vec<u8> = (0..WORDS).flat_map(u32::to_le_bytes).collect();
    for name in ["Data.bin", "stream.bin"] {
        fs::write(g.dir.join("Game/Content").join(name), &bytes).unwrap();
    }
    // Only the dispatcher opens a file that a stream has.
    let path = g.text(0, r"C:\Content\stream.bin", false);
    let mode = g.text(64, "rb", false);
    let stream = g.call("fopen", &[path, mode]);
    let mut files = NativeFiles::default();
    g.sys.prepare_files(&mut files);
    let facts = files.attributes(NAME).unwrap().unwrap();
    // The dispatcher would answer when there is no table.
    fn insist<T>(mut ask: impl FnMut() -> Option<T>) -> T {
        let start = Instant::now();
        loop {
            if let Some(answer) = ask() {
                return answer;
            }
            assert!(start.elapsed().as_secs() < 20);
            std::thread::yield_now();
        }
    }
    let whole = |words: &[u32]| words.windows(2).all(|w| w[1] == w[0] + 1);
    let ask = |turn: u32| {
        let mut buf = vec![0u32; 5000];
        for turn in turn * 100..turn * 100 + 10 {
            assert_eq!(insist(|| files.attributes(NAME)), Ok(facts));
            assert_eq!(insist(|| files.attributes(r"C:\Content\none")), Err(2));
            let folder = insist(|| files.attributes(r"C:\Content")).unwrap();
            assert_eq!(folder[0], FILE_ATTRIBUTE_DIRECTORY as u8);
            let (id, _) = insist(|| files.open(NAME, READ as u32, 7, 3, 0));
            let at = turn * 7919 % WORDS;
            let seek = Some((i64::from(at) * 4, 0, true));
            assert_eq!(insist(|| files.position(id, seek)), at as usize * 4);
            let to = buf.as_mut_ptr().cast();
            let read = insist(|| unsafe { files.transfer(id, false, 20_000, None, |_| Some(to)) });
            let count = 5000.min((WORDS - at) as usize);
            assert_eq!((read.count, buf[0]), (count * 4, at));
            assert!(whole(&buf[..count]));
            assert_eq!(insist(|| files.close(id)), 1);
        }
        vec![]
    };
    let share = |turn: u32| {
        const SIZES: [usize; 6] = [1, 700, 2048, 2049, 5000, 40_000];
        let mut buf = vec![0u32; SIZES[5]];
        let mut parts = vec![];
        for size in SIZES.into_iter().cycle().skip(turn as usize % 6) {
            let to = buf.as_mut_ptr().cast();
            let errno = std::ptr::null_mut();
            let read = insist(|| unsafe { files.read_stream(stream, to, size * 4, false, errno) });
            let count = read.unwrap() / 4;
            assert!(whole(&buf[..count]));
            parts.push((buf[0], count as u32));
            if count < size {
                break;
            }
        }
        parts
    };
    let (ask, share) = (&ask, &share);
    let mut times = vec![0u32; WORDS as usize];
    for round in 0..60 {
        let parts = std::thread::scope(|scope| {
            let lanes = [0, 1, 2, 3].map(|lane| {
                let turn = round * 5 + lane;
                scope.spawn(move || if lane < 2 { ask(turn) } else { share(turn) })
            });
            while lanes.iter().any(|lane| !lane.is_finished()) {
                for name in ["CreateDirectoryW", "RemoveDirectoryW"] {
                    let folder = g.text(128, r"C:\Folder", true);
                    assert_eq!(g.call(name, &[folder, 0]), 1);
                    g.sys.prepare_files(&mut NativeFiles::default());
                }
            }
            lanes.map(|lane| lane.join().unwrap()).concat()
        });
        for (at, count) in parts {
            for word in at..at + count {
                times[word as usize] += 1;
            }
        }
        assert!(times.iter().all(|&n| n == round + 1));
        assert_eq!(files.stream_position(stream, Some((0, 0)), true), Some(0));
    }
}

#[test]
fn metadata_handles_do_not_participate_in_file_data_sharing() {
    let mut g = Guest::new();
    let path = "../content/data.bin";
    let name = g.text(0, path, true);
    for access in [0, 0x80] {
        let metadata = g.call("CreateFileW", &[name, access, 0, 0, 3, 0x02000000]);
        assert_ne!(metadata, u64::MAX);
        let reader = g.call("CreateFileW", &[name, READ, 1, 0, 3, 0x80]);
        assert_ne!(reader, u64::MAX);
        assert_eq!(g.call("CreateFileW", &[name, READ, 0, 0, 3, 0]), u64::MAX);
        assert_eq!(g.call("GetLastError", &[]), 32);
        assert_eq!(g.call("CloseHandle", &[metadata]), 1);
        let mut files = NativeFiles::default();
        g.sys.prepare_files(&mut files);
        let m = files.open(path, access as u32, 0, 3, 0x02000000).unwrap().0;
        assert_ne!(m, reader);
        let second = files.open(path, READ as u32, 1, 3, 0x80).unwrap().0;
        assert_eq!(files.open(path, READ as u32, 0, 3, 0), None);
        for handle in [m, second, reader] {
            assert_eq!(g.call("CloseHandle", &[handle]), 1);
        }
    }
}
