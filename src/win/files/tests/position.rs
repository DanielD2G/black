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
