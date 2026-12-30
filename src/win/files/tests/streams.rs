use super::*;

const FAILED: u64 = u32::MAX as u64;

#[test]
fn direct_fmode_writes_affect_new_files_unless_the_mode_is_explicit() {
    let mut g = Guest::new();
    let path = g.text(0, r"..\Content\Data.bin", false);
    let read = g.text(64, "r", false);
    let text = g.text(80, "rt", false);
    let slot = g.call("__p__fmode", &[]);
    g.image.put32(slot, 0x8000).unwrap();
    let fd = g.call("_open", &[path, 0]);
    let stream = g.call("fopen", &[path, read]);
    let explicit = g.call("fopen", &[path, text]);
    assert_eq!(g.call("_set_fmode", &[0x4000]), 0);
    let next = g.call("_open", &[path, 0]);
    let inherited = g.call("_fileno", &[stream]);
    let overridden = g.call("_fileno", &[explicit]);
    for (file, mode) in [
        (fd, 0x8000),
        (inherited, 0x8000),
        (overridden, 0x4000),
        (next, 0x4000),
    ] {
        assert_eq!(g.call("_setmode", &[file, 0x4000]), mode);
        assert_eq!(g.call("_close", &[file]), 0);
    }
}

#[test]
fn imported_handles_keep_access_position_and_lock_ownership() {
    let mut g = Guest::new();
    let name = g.text(0, r"..\Content\Data.bin", true);
    let mode = g.text(128, "r+b", true);
    let out = g.image.stack - 256;
    let h = g.call("CreateFileW", &[name, READ, 1, 0, 3, 0]);
    assert_ne!(h, u64::MAX);
    assert_eq!(g.call("SetFilePointer", &[h, 2, 0, 0]), 2);
    assert_eq!(g.call("LockFile", &[h, 2, 0, 2, 0]), 1);
    let fd = g.call("_open_osfhandle", &[h, 2]);
    assert_eq!(g.call("_get_osfhandle", &[fd]), h);
    let f = g.call("_wfdopen", &[fd, mode]);
    assert_ne!(f, 0);
    assert_eq!(g.call("_fileno", &[f]), fd);
    assert_eq!(g.call("fgetc", &[f]), b'2' as u64);
    assert_eq!(g.call("ReadFile", &[h, out, 1, out + 64, 0]), 1);
    assert_eq!(get32(&g.image, out).unwrap() as u8, b'3');
    assert_eq!(g.call("ftell", &[f]), 4);
    assert_eq!(g.call("fputc", &[65, f]), FAILED);
    assert_eq!(g.call("ferror", &[f]), 1);
    assert_eq!(g.call("fclose", &[f]), 0);
    assert_eq!(g.call("CloseHandle", &[h]), 0);
    assert_eq!(g.call("_close", &[fd]), FAILED);
    assert_eq!(g.call("_get_osfhandle", &[fd]), u64::MAX);
    assert_eq!(g.call("_wfdopen", &[fd, mode]), 0);
    assert_eq!(get32(&g.image, g.image.teb + 0x6050), Ok(9));
    let h = g.call("CreateFileW", &[name, READ, 1, 0, 3, 0]);
    assert_eq!(g.call("LockFile", &[h, 2, 0, 2, 0]), 1);
}

#[test]
fn fdopen_does_not_truncate_or_replace_descriptor_translation() {
    let mut g = Guest::new();
    let name = g.text(0, "tmp", false);
    let write = g.text(16, "wt", false);
    let bad = g.text(32, "?", false);
    let text = g.text(64, "a\n", false);
    let h = g.call("CreateFileA", &[name, READ | WRITE, 0, 0, 1, 0]);
    assert_eq!(g.call("_open_osfhandle", &[h, 0xc000]), FAILED);
    assert_eq!(g.call("_open_osfhandle", &[u64::MAX, 0]), FAILED);
    let fd = g.call("_open_osfhandle", &[h, 0]);
    assert_eq!(g.call("_open_osfhandle", &[h, 0]), FAILED);
    assert_eq!(g.call("_write", &[fd, text, 2]), 2);
    assert_eq!(g.call("_fdopen", &[fd, bad]), 0);
    let f = g.call("_fdopen", &[fd, write]);
    assert_eq!(g.call("ftell", &[f]), 2);
    assert_eq!(g.call("fwrite", &[text, 1, 2, f]), 2);
    assert_eq!(g.call("rewind", &[f]), 0);
    assert_eq!(g.call("fgetc", &[f]), FAILED);
    let out = g.image.stack - 256;
    assert_eq!(g.call("_read", &[fd, out, 4]), 4);
    assert_eq!(get32(&g.image, out), Ok(u32::from_le_bytes(*b"a\na\n")));
    assert_eq!(g.call("CloseHandle", &[h]), 1);
    let replacement = g.call("CreateFileA", &[name, READ, 0, 0, 3, 0]);
    assert_eq!(replacement, h);
    assert_eq!(g.call("fclose", &[f]), FAILED);
    assert_eq!(g.call("_close", &[fd]), FAILED);
    assert_eq!(g.call("CloseHandle", &[replacement]), 1);
}

#[test]
fn secure_sopen_checks_stack_arguments_and_writes_only_an_int() {
    let mut g = Guest::new();
    let path = g.text(0, "slot", false);
    let wide = g.text(32, "slot", true);
    let out = g.image.stack - 256;
    g.image.put64(out, u64::MAX).unwrap();
    assert_eq!(
        g.call("_sopen_s", &[u64::MAX, path, 0x102, 0x20, 0x180]),
        22
    );
    assert_eq!(
        g.call("_wsopen_dispatch", &[wide, 0x102, 0x20, 0x181, out, 1]),
        22
    );
    assert_eq!(g.call("_sopen_s", &[out, path, 0x102, 0x20, 1]), 22);
    assert_eq!(
        g.call("_sopen_dispatch", &[path, 0x102, 0, 0x180, out, 0]),
        22
    );
    assert!(g.sys.files.files.is_empty());
    assert_eq!(
        g.call("_sopen_dispatch", &[path, 0x102, 0x20, 0x181, out, 0]),
        0
    );
    assert_eq!(g.image.read64(out), Ok(0xffffffff00000003));
    assert_eq!(g.call("_wsopen_s", &[out, wide, 1, 0x40, 0]), 13);
    assert_eq!(g.image.read64(out), Ok(u64::MAX));
    assert_eq!(g.call("_sopen", &[path, 0, 0x40]), 4);
    assert_eq!(g.call("_wsopen", &[wide, 0, 0x10]), FAILED);
    assert_eq!(g.call("_close", &[4]), 0);
    assert_eq!(g.call("_close", &[3]), 0);
    assert_eq!(g.call("_wsopen_s", &[out, wide, 1, 0x40, 0]), 0);
    assert_eq!(get32(&g.image, out), Ok(3));
}

#[test]
fn reopen_reuses_the_stream_but_leaves_duplicate_on_previous_file() {
    let mut g = Guest::new();
    let first = g.text(0, "first", false);
    let second = g.text(32, "second", true);
    let missing = g.text(64, "absent", false);
    let write = g.text(96, "wb", false);
    let update = g.text(112, "w+b", true);
    let read = g.text(128, "rb", false);
    let out = g.image.stack - 256;
    let f = g.call("fopen", &[first, write]);
    let fd = g.call("_fileno", &[f]);
    let dup = g.call("_dup", &[fd]);
    let h = g.call("_get_osfhandle", &[dup]);
    assert_ne!(g.call("_get_osfhandle", &[fd]), h);
    assert_eq!(g.call("fputc", &[65, f]), 65);
    assert_eq!(g.call("_lseeki64", &[dup, 0, 1]), 1);
    assert_eq!(g.call("_wfreopen", &[second, update, f]), f);
    assert_eq!(g.call("ftell", &[f]), 0);
    assert_eq!(g.call("_write", &[dup, first, 2]), 2);
    assert_eq!(g.call("GetFileSize", &[h, 0]), 3);
    assert_eq!(g.call("ftell", &[f]), 0);
    assert_eq!(g.call("freopen_s", &[out, missing, read, f]), 2);
    assert_eq!(g.image.read64(out), Ok(0));
    assert_eq!(g.call("_get_osfhandle", &[fd]), u64::MAX);
    assert_eq!(g.call("_close", &[dup]), 0);
    assert!(g.sys.files.handles.is_empty());
}

#[test]
fn redirection_and_crt_exit_release_delete_on_close_files() {
    let mut g = Guest::new();
    let stdout = g.call("__acrt_iob_func", &[1]);
    let one = g.text(0, "one", false);
    let two = g.text(16, "two", false);
    let mode = g.text(32, "wbD", false);
    assert_eq!(g.call("freopen", &[one, mode, stdout]), stdout);
    let fd = g.call("_sopen", &[two, 0x141, 0x40, 0x180]);
    assert_eq!(g.call("_dup2", &[fd, 1]), 0);
    assert_eq!(g.call("__acrt_iob_func", &[1]), stdout);
    assert_eq!(g.call("GetFileAttributesA", &[one]), FAILED);
    assert_eq!(g.call("fputc", &[88, stdout]), 88);
    assert_eq!(g.call("_close", &[fd]), 0);
    assert_eq!(g.sys.files.bytes, 1);
    g.sys.close_crt_streams(&mut g.image).unwrap();
    assert!(g.sys.files.files.is_empty());
    assert!(g.sys.files.handles.is_empty());
    assert_eq!(g.sys.files.bytes, 0);
}

#[test]
fn failed_import_keeps_the_original_handle_until_a_slot_is_available() {
    let mut g = Guest::new();
    let path = g.text(0, "append.tmp", false);
    let text = g.text(32, "X\n", false);
    let h = g.call("CreateFileA", &[path, READ | WRITE, 0, 0, 1, 0]);
    for fd in 3..259 {
        assert_eq!(g.call("_dup", &[1]), fd);
    }
    assert_eq!(g.call("_open_osfhandle", &[h, 0x4008]), FAILED);
    assert_eq!(get32(&g.image, g.image.teb + 0x6050), Ok(24));
    assert_eq!(g.call("_close", &[13]), 0);
    let fd = g.call("_open_osfhandle", &[h, 0x4008]);
    assert_eq!(fd, 13);
    assert_eq!(g.call("_write", &[fd, text, 2]), 2);
    assert_eq!(g.call("_lseek", &[fd, 0, 0]), 0);
    assert_eq!(g.call("_write", &[fd, text, 1]), 1);
    assert_eq!(g.sys.files.files[r"c:\ship\append.tmp"], b"X\r\nX");
    assert_eq!(g.call("_get_osfhandle", &[fd]), h);
    g.sys.close_crt_streams(&mut g.image).unwrap();
    assert!(g.sys.files.handles.is_empty());
}
