use super::*;
use crate::win::files::concurrent::Transfer;
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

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

fn submit(g: &mut Guest, file: u64, ov: u64) {
    let mut cpu = Cpu::default();
    cpu.gpr[1] = file;
    cpu.gpr[2] = ov + 64;
    cpu.gpr[4] = g.image.stack;
    cpu.gpr[8] = 5;
    cpu.gpr[9] = ov + 80;
    g.image.put64(ov + 16, 3).unwrap();
    g.image.put64(cpu.gpr[4] + 40, ov).unwrap();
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
    let parker = Arc::<sync::Parker>::default();
    g.sys.file_waiter(&parker);
    g.sys.poll_file_io(&mut g.image).unwrap();
    if g.sys.pending_file_io() {
        parker.park(Some(Instant::now() + Duration::from_secs(2)));
        g.sys.poll_file_io(&mut g.image).unwrap();
    }
    assert!(!g.sys.pending_file_io());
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

#[test]
fn cancelled_reads_never_write_to_a_reused_handle_or_post_twice() {
    for close in [true, false] {
        let mut g = Guest::new();
        let (file, port, ov) = mounted_port(&mut g);
        submit(&mut g, file, ov);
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
        g.sys.poll_file_io(&mut g.image).unwrap();
        assert_eq!(g.image.read64(ov), Ok(STATUS_CANCELLED));
        assert_eq!(g.image.read64(ov + 64), Ok(0));
        assert_eq!(g.call(GET, &[port, n, n + 8, n + 16, 0]), 0);
        assert_eq!(g.call("GetLastError", &[]), 258);
    }
}
