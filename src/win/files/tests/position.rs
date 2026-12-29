use super::*;

const EOF: u64 = u32::MAX as u64;

fn mounted(g: &mut Guest) -> u64 {
    let path = g.text(0, r"..\Content\Data.bin", false);
    let mode = g.text(64, "rb", false);
    g.call("fopen", &[path, mode])
}

#[test]
fn fpos_is_signed_64_bit_and_failed_seeks_keep_the_position() {
    let mut g = Guest::new();
    let f = mounted(&mut g);
    let fd = g.call("_fileno", &[f]);
    let out = g.image.stack - 64;
    let big = 0x1_0000_0100;
    g.image.put64(out + 8, 123).unwrap();
    assert_eq!(g.call("_fseeki64_nolock", &[f, big, 0]), 0);
    assert_eq!(g.call("fgetpos", &[f, out]), 0);
    assert_eq!(g.image.read64(out), Ok(big));
    assert_eq!(g.image.read64(out + 8), Ok(123));
    assert_eq!(g.call("_telli64", &[fd]), big);
    assert_eq!(g.call("_tell", &[fd]), EOF);
    assert_eq!(g.call("_ftell_nolock", &[f]), EOF);
    assert_eq!(g.call("_filelengthi64", &[fd]), 10);
    assert_eq!(g.call("rewind", &[f]), 0);
    assert_eq!(g.call("fsetpos", &[f, out]), 0);
    g.image.put64(out, u64::MAX).unwrap();
    assert_eq!(g.call("fsetpos", &[f, out]), EOF);
    assert_eq!(g.call("fsetpos", &[f, 0]), EOF);
    assert_eq!(g.call("fgetpos", &[f, u64::MAX]), EOF);
    assert_eq!(g.call("_ftelli64_nolock", &[f]), big);
    assert_eq!(g.call("_fclose_nolock", &[f]), 0);
    assert_eq!(g.call("_telli64", &[fd]), u64::MAX);
    assert_eq!(g.call("_filelengthi64", &[fd]), u64::MAX);
}

#[test]
fn pushback_is_private_lifo_and_seek_restores_source_bytes() {
    let mut g = Guest::new();
    let f = mounted(&mut g);
    let fd = g.call("_fileno", &[f]);
    let out = g.image.stack - 128;
    assert_eq!(g.call("_fseek_nolock", &[f, 0, 2]), 0);
    assert_eq!(g.call("getc", &[f]), EOF);
    assert_eq!(g.call("_putc_nolock", &[65, f]), EOF);
    assert_eq!(g.call("ferror", &[f]), 1);
    assert_eq!(g.call("ungetc", &[EOF, f]), EOF);
    assert_eq!(g.call("feof", &[f]), 1);
    assert_eq!(g.call("_ungetc_nolock", &[88, f]), 88);
    assert_eq!(g.call("feof", &[f]), 0);
    assert_eq!(g.call("ferror", &[f]), 0);
    assert_eq!(g.call("ungetc", &[10, f]), 10);
    assert_eq!(g.call("_tell", &[fd]), 10);
    assert_eq!(g.call("_eof", &[fd]), 1);
    assert_eq!(g.call("ftell", &[f]), 8);
    assert_eq!(g.call("fgets", &[out, 8, f]), out);
    assert_eq!(string(&g.image, out, false).unwrap(), "\n");
    assert_eq!(g.call("_fread_nolock", &[out, 1, 2, f]), 1);
    assert_eq!(get32(&g.image, out).unwrap() as u8, 88);
    assert_eq!(g.call("feof", &[f]), 1);
    assert_eq!(g.call("ungetc", &[89, f]), 89);
    assert_eq!(g.call("fseek", &[f, 0, 1]), 0);
    assert_eq!(g.call("_getc_nolock", &[f]), b'9' as u64);
    assert_eq!(g.call("ungetc", &[90, f]), 90);
    assert_eq!(g.call("_fflush_nolock", &[f]), 0);
    assert_eq!(g.call("_fgetc_nolock", &[f]), EOF);
    assert_eq!(g.call("clearerr_s", &[f]), 0);
    assert_eq!(g.call("feof", &[f]), 0);
    assert_eq!(g.call("clearerr_s", &[0]), 22);
}

#[test]
fn text_pushback_tracks_physical_crlf_and_control_z() {
    let mut g = Guest::new();
    fs::write(g.dir.join("Game/Content/Data.bin"), b"A\r\nB\x1aC").unwrap();
    let f = mounted(&mut g);
    let fd = g.call("_fileno", &[f]);
    assert_eq!(g.call("_setmode", &[fd, 0x4000]), 0x8000);
    assert_eq!(g.call("getc", &[f]), 65);
    assert_eq!(g.call("getc", &[f]), 10);
    assert_eq!(g.call("ungetc", &[88, f]), 88);
    assert_eq!(g.call("_tell", &[fd]), 3);
    assert_eq!(g.call("_ftelli64", &[f]), 1);
    assert_eq!(g.call("fseek", &[f, 0, 1]), 0);
    assert_eq!(g.call("fgetc", &[f]), 10);
    assert_eq!(g.call("fgetc", &[f]), 66);
    assert_eq!(g.call("fgetc", &[f]), EOF);
    assert_eq!(g.call("_eof", &[fd]), 1);
    assert_eq!(g.call("_setmode", &[fd, 0x8000]), 0x4000);
    assert_eq!(g.call("_eof", &[fd]), 0);
    assert_eq!(g.call("clearerr_s", &[f]), 0);
    assert_eq!(g.call("getc", &[f]), 26);
}

#[test]
fn secure_reads_validate_actual_count_and_preserve_adjacent_bytes() {
    let mut g = Guest::new();
    let f = mounted(&mut g);
    let out = g.image.stack - 128;
    g.image.put64(out, u64::MAX).unwrap();
    assert_eq!(g.call("_fread_nolock_s", &[out, 3, 2, 2, f]), 0);
    assert_eq!(get32(&g.image, g.image.teb + 0x6050), Ok(34));
    assert_eq!(get32(&g.image, out), Ok(0xff000000));
    assert_eq!(g.call("fseek", &[f, 8, 0]), 0);
    assert_eq!(g.call("fread_s", &[out, 2, 1, 4, f]), 2);
    assert_eq!(get32(&g.image, out), Ok(0xff003938));
    assert_eq!(g.call("_fread_nolock_s", &[out, 2, 1, 2, 0]), 0);
    assert_eq!(get32(&g.image, out), Ok(0xff000000));
    assert_eq!(g.call("fread_s", &[out, 8, u64::MAX, 2, f]), 0);
    assert_eq!(get32(&g.image, g.image.teb + 0x6050), Ok(22));
}

#[test]
fn descriptor_resize_honors_access_quota_and_saved_position() {
    let mut g = Guest::new();
    let ro = mounted(&mut g);
    let fd = g.call("_fileno", &[ro]);
    assert_eq!(g.call("_commit", &[fd]), EOF);
    assert_eq!(g.call("_chsize_s", &[fd, 20]), 13);
    let path = g.text(128, "slot.tmp", false);
    let mode = g.text(160, "w+b", false);
    let f = g.call("fopen", &[path, mode]);
    let fd = g.call("_fileno", &[f]);
    assert_eq!(g.call("_fputc_nolock", &[65, f]), 65);
    assert_eq!(g.call("ungetc", &[66, f]), EOF);
    assert_eq!(g.call("_commit", &[fd]), 0);
    assert_eq!(g.call("_chsize_s", &[fd, 5]), 0);
    assert_eq!(g.call("_filelength", &[fd]), 5);
    assert_eq!(g.call("_chsize_s", &[fd, 1 << 34]), 28);
    assert_eq!(g.call("_chsize_s", &[fd, u64::MAX]), 22);
    assert_eq!(g.call("_tell", &[fd]), 1);
    assert_eq!(g.call("fseek", &[f, 0, 1]), 0);
    assert_eq!(g.call("fgetc", &[f]), 0);
    assert_eq!(g.call("_chsize", &[fd, 1]), 0);
    assert_eq!(g.call("_tell", &[fd]), 2);
    assert_eq!(g.sys.files.bytes, 1);
}

#[test]
fn cached_single_byte_reads_still_observe_locks_acquired_after_refill() {
    let mut g = Guest::new();
    let f = mounted(&mut g);
    assert_eq!(g.call("_getc_nolock", &[f]), b'0' as u64);
    let path = g.text(128, r"..\Content\Data.bin", false);
    let other = g.call("CreateFileA", &[path, READ, 1, 0, 3, 0]);
    assert_eq!(g.call("LockFile", &[other, 1, 0, 1, 0]), 1);
    assert_eq!(g.call("fgetc", &[f]), EOF);
    assert_eq!(g.call("ftell", &[f]), 1);
    assert_eq!(g.call("ferror", &[f]), 1);
    assert_eq!(g.call("feof", &[f]), 0);
    assert_eq!(g.call("CloseHandle", &[other]), 1);
    assert_eq!(g.call("clearerr_s", &[f]), 0);
    assert_eq!(g.call("getc", &[f]), b'1' as u64);
}

#[test]
fn native_stdio_serializes_the_stream_and_restores_the_legacy_descriptor() {
    let mut g = Guest::new();
    let f = mounted(&mut g);
    let fd = g.call("_fileno", &[f]);
    let mut files = NativeFiles::default();
    g.sys.prepare_files(&mut files);
    if !*FAST_STDIO {
        assert!(files.stream_position(f, None, false).is_none());
        return;
    }
    let mut out = [0; 10];
    std::thread::scope(|scope| {
        for part in out.chunks_mut(2) {
            let files = &files;
            scope.spawn(move || {
                let mut errno = [0; 4];
                let got = unsafe {
                    files.read_stream(f, part.as_mut_ptr(), 2, false, errno.as_mut_ptr())
                };
                assert_eq!(got, Some(Ok(2)));
                assert_eq!(errno, [0; 4]);
            });
        }
    });
    out.sort_unstable();
    assert_eq!(&out, b"0123456789");
    assert_eq!(files.stream_position(f, Some((-2, 1)), false), Some(0));
    let mut line = [99; 5];
    let mut errno = [0; 4];
    let got = unsafe { files.read_stream(f, line.as_mut_ptr(), 4, true, errno.as_mut_ptr()) };
    assert_eq!(got, Some(Ok(2)));
    assert_eq!(line, [b'8', b'9', 0, 99, 99]);
    assert_eq!(files.stream_status(f, false), Some(1));
    assert_eq!(files.stream_status(f, true), Some(0));
    assert_eq!(g.call("feof", &[f]), 1);
    assert_eq!(g.call("_tell", &[fd]), 10);
    assert!(files.stream_position(f, None, false).is_none());
    assert_eq!(g.call("ungetc", &[b'X' as u64, f]), b'X' as u64);
    g.sys.prepare_files(&mut files);
    assert_eq!(files.stream_position(f, None, true), Some(9));
    assert_eq!(
        unsafe { files.read_stream(f, line.as_mut_ptr(), 1, false, errno.as_mut_ptr()) },
        Some(Ok(1))
    );
    assert_eq!(line[0], b'X');
    assert_eq!(g.call("fclose", &[f]), 0);
    assert!(files.stream_position(f, None, true).is_none());
}

/// Reads the first stream natively and the second in the dispatcher. Both are of
/// the same file and at the same place, and always have to say the same.
fn read_twice(g: &mut Guest, [a, b]: [u64; 2], n: usize, line: bool) -> Option<usize> {
    let errno = g.image.teb + 0x6050;
    let out = g.call("VirtualAlloc", &[0, n as u64 + 1, 0x3000, 4]);
    let at = g.image.offset(out, n + 1).unwrap();
    g.image.mem[at..at + n + 1].fill(b'#');
    let mut native = vec![b'#'; n + 1];
    let mut code = [0; 4];
    let mut files = NativeFiles::default();
    g.sys.prepare_files(&mut files);
    let done =
        unsafe { files.read_stream(a, native.as_mut_ptr(), n, line, code.as_mut_ptr()) }.unwrap();
    put32(&mut g.image, errno, 0).unwrap();
    let count = if !line {
        g.call("fread", &[out, 1, n as u64, b]) as usize
    } else if g.call("fgets", &[out, n as u64 + 1, b]) == out {
        done.unwrap()
    } else {
        0
    };
    assert_eq!(done.unwrap_or(0), count, "{n} {line}");
    assert_eq!(get32(&g.image, errno), Ok(u32::from_le_bytes(code)));
    let end = count + usize::from(line && count != 0);
    assert!(native[..end] == g.image.mem[at..at + end], "{n} {line}");
    if done.is_ok() {
        assert!(native[end..].iter().all(|&b| b == b'#'), "{n} {line}");
    }
    assert_eq!(g.call("VirtualFree", &[out, 0, 0x8000]), 1);
    for op in ["ftell", "feof", "ferror"] {
        assert_eq!(g.call(op, &[a]), g.call(op, &[b]), "{n} {line} {op}");
    }
    done.ok()
}

#[test]
fn native_reads_of_any_size_leave_what_the_dispatcher_does() {
    use std::os::unix::fs::FileExt;
    if !*FAST_STDIO {
        return;
    }
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut random = |n: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 20) as usize % n
    };
    let mut g = Guest::new();
    let host = g.dir.join("Game/Content/Data.bin");
    let mut bytes: Vec<u8> = (0..250_000).map(|_| b"\r\nabcdef"[random(8)]).collect();
    bytes[170_000] = 0x1a;
    fs::write(&host, &bytes).unwrap();
    let file = fs::File::options().write(true).open(&host).unwrap();
    let path = g.text(0, r"..\Content\Data.bin", false);
    let mode = g.text(64, "rb", false);
    let streams = [(); 2].map(|_| g.call("fopen", &[path, mode]));
    let fds = streams.map(|f| g.call("_fileno", &[f]));
    let both = |g: &mut Guest, op: &str, args: [u64; 2]| {
        let of = if op == "_setmode" { fds } else { streams };
        let [a, b] = of.map(|f| match op {
            "ungetc" => g.call(op, &[args[0], f]),
            _ => g.call(op, &[f, args[0], args[1]]),
        });
        assert_eq!(a, b, "{op} {args:?}");
    };
    let mut large = [0; 2];
    for _ in 0..4000 {
        let n = match random(4) {
            0 => 1 + random(100),
            1 => [8191, 8192, 8193, 65535, 65536, 65537, 73727, 73728, 73729][random(9)],
            _ => 1 + random(300_000),
        };
        match random(16) {
            0..7 => {
                let most = [90_000, 260_000][random(2)];
                both(&mut g, "fseek", [random(most) as u64, 0]);
            }
            7 => both(&mut g, "ungetc", [b'A' as u64, 0]),
            8 => both(&mut g, "_setmode", [[0x8000, 0x4000][random(4) / 3], 0]),
            op => {
                let at = g.call("ftell", &[streams[0]]) as usize;
                if random(4) == 0 {
                    // It fails to read what is not there any more.
                    let end = at + [n, n / 2][random(2)];
                    file.set_len(end.min(bytes.len()) as u64).unwrap();
                }
                let done = read_twice(&mut g, streams, n, op == 9);
                if n > 1 << 17 && done.is_none_or(|count| count > 1 << 17) {
                    large[usize::from(done.is_none())] += 1;
                }
                file.write_all_at(&bytes, 0).unwrap();
                both(&mut g, "clearerr", [0; 2]);
            }
        }
    }
    assert!(large[0] > 100 && large[1] > 20, "{large:?}");
    // A text that has ended stays so if it cannot be read on as bytes.
    both(&mut g, "fseek", [169_000, 0]);
    both(&mut g, "_setmode", [0x4000, 0]);
    assert!(read_twice(&mut g, streams, 5000, false).is_some_and(|count| count < 1000));
    both(&mut g, "_setmode", [0x8000, 0]);
    file.set_len(240_000).unwrap();
    assert_eq!(read_twice(&mut g, streams, 80_000, false), None);
    assert_eq!(g.call("feof", &[streams[0]]), 1);
}

#[test]
fn native_getc_keeps_the_last_cached_byte_and_distinguishes_pushback_from_eof() {
    if !*FAST_STDIO {
        return;
    }
    let mut g = Guest::new();
    let path = g.dir.join("Game/Content/Data.bin");
    let mut data = vec![42; stdio::CACHE + 1];
    data[stdio::CACHE - 1] = 255;
    std::fs::write(&path, data).unwrap();
    let f = mounted(&mut g);
    let mut files = NativeFiles::default();
    assert_eq!(g.call("ungetc", &[254, f]), 254);
    g.sys.prepare_files(&mut files);
    assert_eq!(files.read_character(f), Some(Ok((254, false))));
    let mut out = vec![0; stdio::CACHE - 1];
    let mut errno = [0; 4];
    assert_eq!(
        unsafe { files.read_stream(f, out.as_mut_ptr(), out.len(), false, errno.as_mut_ptr()) },
        Some(Ok(out.len()))
    );
    assert!(out.iter().all(|&byte| byte == 42));
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_len(stdio::CACHE as u64)
        .unwrap();
    assert_eq!(files.read_character(f), Some(Ok((255, true))));
    assert_eq!(files.stream_status(f, true), Some(0));
    assert_eq!(files.read_character(f), Some(Err(5)));
    assert_eq!(files.stream_status(f, true), Some(1));
}

#[test]
fn dispatcher_getc_keeps_published_readers_and_reports_eof() {
    if !*FAST_STDIO {
        return;
    }
    let mut g = Guest::new();
    let f = mounted(&mut g);
    let other = mounted(&mut g);
    let mut files = NativeFiles::default();
    g.sys.prepare_files(&mut files);
    for ch in b'0'..=b'9' {
        assert_eq!(g.call("getc", &[f]), u64::from(ch));
        assert_eq!(
            files.stream_position(f, None, false),
            Some(u64::from(ch - b'0' + 1))
        );
    }
    assert_eq!(files.stream_status(f, false), Some(0));
    assert_eq!(g.call("fgetc", &[f]), EOF);
    assert_eq!(files.stream_status(f, false), Some(1));
    assert_eq!(files.stream_status(f, true), Some(0));
    assert_eq!(files.read_character(other), Some(Ok((48, true))));
    assert_eq!(g.call("ftell", &[other]), 1);
}

#[test]
fn wide_character_withdraws_the_published_reader_for_both_bytes() {
    let mut g = Guest::new();
    let f = mounted(&mut g);
    let mut files = NativeFiles::default();
    g.sys.prepare_files(&mut files);
    assert_eq!(g.call("fgetwc", &[f]), 0x3130);
    assert_eq!(files.read_character(f), None);
    assert_eq!(g.call("getc", &[f]), u64::from(b'2'));
    assert_eq!(g.call("fseek", &[f, 0, 2]), 0);
    g.sys.prepare_files(&mut files);
    assert_eq!(g.call("fgetwc", &[f]), 0xffff);
    assert_eq!(files.stream_status(f, false), None);
    assert_eq!(g.call("feof", &[f]), 1);
    assert_eq!(g.call("fgetwc", &[0]), 0xffff);
}
