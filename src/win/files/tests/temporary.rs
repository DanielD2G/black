use super::*;

#[test]
fn temp_names_use_low_word_and_reserve_only_automatic_names() {
    let mut g = Guest::new();
    let dir = g.text(0, r"C:\Users\Player\AppData\Local\Temp", true);
    let prefix = g.text(96, "A😀z", true);
    let out = g.image.stack - 1024;
    assert_eq!(
        g.call("GetTempFileNameW", &[dir, prefix, 0x100ab, out]),
        0xab
    );
    assert_eq!(
        string(&g.image, out, true).unwrap(),
        r"C:\Users\Player\AppData\Local\Temp\A😀ab.tmp"
    );
    assert!(g.sys.files.files.is_empty());
    let dir = g.text(0, r"C:\Ship\", false);
    let prefix = g.text(96, "Test", false);
    let existing = g.text(128, "TES1.tmp", false);
    let h = g.call("CreateFileA", &[existing, WRITE, 0, 0, 1, 0]);
    assert_ne!(h, u64::MAX);
    g.sys.files.last_temp = u16::MAX;
    assert_eq!(g.call("GetTempFileNameA", &[dir, prefix, 0x10000, out]), 2);
    assert_eq!(string(&g.image, out, false).unwrap(), r"C:\Ship\Tes2.tmp");
    assert_eq!(g.call("GetFileAttributesA", &[out]), 0x80);
    assert_eq!(g.call("CreateFileA", &[out, WRITE, 0, 0, 1, 0]), u64::MAX);
    assert_eq!(g.call("GetLastError", &[]), 80);
    assert_eq!(g.call("DeleteFileA", &[out]), 1);
    assert_eq!(g.call("CloseHandle", &[h]), 1);
    assert_eq!(g.call("GetTempFileNameA", &[dir, 0, 0, dir]), 3);
    assert_eq!(string(&g.image, dir, false).unwrap(), r"C:\Ship\3.tmp");
    assert!(!g.dir.join("Game/Ship/3.tmp").exists());
}

#[test]
fn invalid_temp_requests_leave_no_files_or_partial_output() {
    let mut g = Guest::new();
    let dir = g.text(0, ".", false);
    let missing = g.text(32, "unknown", false);
    let file = g.text(64, "Title.exe", false);
    let bad = g.text(96, r"..\", false);
    let out = g.image.stack - 1024;
    g.image.put64(out, 42).unwrap();
    for (args, code) in [
        ([0, 0, 0, out], 87),
        ([dir, 0, 0, 0], 87),
        ([dir, u64::MAX, 0, out], 998),
        ([dir, bad, 0, out], 123),
        ([missing, 0, 0, out], 267),
        ([file, 0, 1, out], 267),
        ([dir, 0, 0, u64::MAX], 998),
    ] {
        assert_eq!(g.call("GetTempFileNameA", &args), 0);
        assert_eq!(g.call("GetLastError", &[]), code);
    }
    let long = g.text(256, &r".\".repeat(128), false);
    assert_eq!(g.call("GetTempFileNameA", &[long, 0, 0, out]), 0);
    assert_eq!(g.call("GetLastError", &[]), 206);
    assert!(g.sys.files.files.is_empty());
    for i in 0..MAX_TEMP_FILES {
        g.sys
            .files
            .files
            .insert(format!(r"c:\ship\{i}"), Vec::new().into());
    }
    assert_eq!(g.call("GetTempFileNameA", &[dir, 0, 0, out]), 0);
    assert_eq!(g.call("GetLastError", &[]), 4);
    assert_eq!(g.image.read64(out), Ok(42));
    assert_eq!(g.sys.files.last_temp, 0);
}

#[test]
fn disk_space_tracks_guest_quota_through_pending_deletion() {
    let mut g = Guest::new();
    let p = g.image.stack - 128;
    let dir = g.text(0, r"\\?\C:\Ship", true);
    let file = g.text(64, "space", false);
    let h = g.call("CreateFileA", &[file, WRITE, 7, 0, 1, 0]);
    assert_ne!(h, u64::MAX);
    assert_eq!(g.call("WriteFile", &[h, file, 5, p, 0]), 1);
    assert_eq!(g.call("DeleteFileA", &[file]), 1);
    assert_eq!(g.call("GetDiskFreeSpaceExW", &[dir, p, p + 8, p + 16]), 1);
    assert_eq!(g.image.read64(p), Ok(MAX_TEMP as u64 - 5));
    assert_eq!(g.image.read64(p + 8), Ok(MAX_TEMP as u64));
    assert_eq!(g.image.read64(p + 16), g.image.read64(p));
    assert_eq!(g.call("CloseHandle", &[h]), 1);
    assert_eq!(g.call("GetDiskFreeSpaceExA", &[0, 0, 0, p]), 1);
    assert_eq!(g.image.read64(p), Ok(MAX_TEMP as u64));
    assert_eq!(g.call("GetDiskFreeSpaceExW", &[dir, 0, 0, 0]), 1);
    g.image.put64(p, 123).unwrap();
    assert_eq!(g.call("GetDiskFreeSpaceExW", &[dir, u64::MAX, p, p]), 0);
    assert_eq!(g.call("GetLastError", &[]), 998);
    for (text, err) in [("absent", 3), (r"Z:\", 15), ("Title.exe", 267), ("", 3)] {
        let name = g.text(0, text, false);
        assert_eq!(g.call("GetDiskFreeSpaceExA", &[name, p, 0, 0]), 0);
        assert_eq!(g.call("GetLastError", &[]), err);
    }
    assert_eq!(g.image.read64(p), Ok(123));
}

#[test]
fn remove_directory_checks_children_mounts_handles_and_metadata() {
    let mut g = Guest::new();
    let dir = g.text(0, "Cache", false);
    let alias = g.text(64, r".\CACHE\", true);
    let child = g.text(128, "Cache/sub", false);
    let sibling = g.text(160, "Cache-more", false);
    let parent = g.text(192, r"C:\Ship", false);
    let out = g.image.stack - 128;
    for name in [dir, child, sibling] {
        assert_eq!(g.call("CreateDirectoryA", &[name, 0]), 1);
    }
    assert_eq!(g.call("RemoveDirectoryW", &[alias]), 0);
    assert_eq!(g.call("GetLastError", &[]), 145);
    assert_eq!(g.call("RemoveDirectoryA", &[child]), 1);
    let file = g.call("CreateFileA", &[child, WRITE, 7, 0, 1, 0]);
    assert_ne!(file, u64::MAX);
    assert_eq!(g.call("DeleteFileA", &[child]), 1);
    assert_eq!(g.call("RemoveDirectoryA", &[dir]), 0);
    assert_eq!(g.call("GetLastError", &[]), 145);
    assert_eq!(g.call("CloseHandle", &[file]), 1);
    let h = g.call(
        "CreateFileA",
        &[
            dir,
            FILE_WRITE_ATTRIBUTES as u64,
            0,
            0,
            3,
            FILE_FLAG_BACKUP_SEMANTICS as u64,
        ],
    );
    assert_ne!(h, u64::MAX);
    g.image.put64(out, 123).unwrap();
    assert_eq!(g.call("SetFileTime", &[h, 0, 0, out]), 1);
    assert_eq!(g.call("GetFileInformationByHandle", &[h, out]), 1);
    assert_eq!(g.image.read64(out + 20), Ok(123));
    assert_eq!(g.call("RemoveDirectoryA", &[dir]), 0);
    assert_eq!(g.call("GetLastError", &[]), 32);
    assert_eq!(g.call("CloseHandle", &[h]), 1);
    assert_eq!(g.call("SetCurrentDirectoryA", &[dir]), 1);
    let dot = g.text(224, ".", false);
    assert_eq!(g.call("RemoveDirectoryA", &[dot]), 0);
    assert_eq!(g.call("GetLastError", &[]), 16);
    assert_eq!(g.call("SetCurrentDirectoryA", &[parent]), 1);
    assert_eq!(g.call("SetFileAttributesA", &[dir, 2]), 1);
    assert_eq!(g.call("RemoveDirectoryW", &[alias]), 1);
    assert!(g.sys.files.indices.is_empty());
    assert!(g.sys.files.attributes.is_empty());
    assert!(g.sys.files.times.is_empty());
    assert_eq!(g.call("GetFileAttributesA", &[sibling]), 0x10);
    for (path, code) in [
        (r"C:\", 5),
        (r"..\Content", 5),
        ("Title.exe", 267),
        ("Cache", 2),
        ("Cache/sub", 3),
    ] {
        let name = g.text(0, path, false);
        assert_eq!(g.call("RemoveDirectoryA", &[name]), 0);
        assert_eq!(g.call("GetLastError", &[]), code);
    }
    assert!(g.dir.join("Game/Content").is_dir());
}

#[test]
fn file_times_are_shared_atomic_and_follow_the_file() {
    let mut g = Guest::new();
    let file = g.text(0, "save", false);
    let copy = g.text(32, "copy", false);
    let moved = g.text(64, "save.old", false);
    let p = g.image.stack - 1024;
    let out = p + 64;
    let h = g.call(
        "CreateFileA",
        &[file, FILE_WRITE_ATTRIBUTES as u64, 7, 0, 1, 0],
    );
    let reader = g.call("CreateFileA", &[file, READ, 7, 0, 3, 0]);
    assert_ne!(h, u64::MAX);
    assert_ne!(reader, u64::MAX);
    let stamps = [1, 2, 3].map(|t| (11_644_473_600 + t) * 10_000_000 + 7);
    for (i, time) in stamps.into_iter().enumerate() {
        g.image.put64(p + i as u64 * 8, time).unwrap();
    }
    assert_eq!(g.call("SetFileTime", &[h, p, p + 8, p + 16]), 1);
    assert_eq!(g.call("WriteFile", &[h, file, 1, out, 0]), 0);
    assert_eq!(g.call("GetLastError", &[]), 5);
    g.image.put64(p, u64::MAX).unwrap();
    g.image.put64(p + 8, 0).unwrap();
    assert_eq!(g.call("SetFileTime", &[h, 0, p, p + 8]), 1);
    for (id, ptr, code) in [(reader, p, 5), (h, u64::MAX, 998), (42, p, 6)] {
        assert_eq!(g.call("SetFileTime", &[id, p + 16, 0, ptr]), 0);
        assert_eq!(g.call("GetLastError", &[]), code);
    }
    let check = |g: &Guest, base| {
        assert_eq!(
            [0, 8, 16].map(|i| g.image.read64(base + i).unwrap()),
            stamps
        );
    };
    assert_eq!(g.call("GetFileTime", &[reader, out, out + 8, out + 16]), 1);
    check(&g, out);
    assert_eq!(g.call("GetFileInformationByHandleEx", &[h, 0, out, 40]), 1);
    check(&g, out);
    assert_eq!(g.call("CloseHandle", &[h]), 1);
    assert_eq!(g.call("CloseHandle", &[reader]), 1);
    assert_eq!(g.call("CopyFileA", &[file, copy, 1]), 1);
    assert_eq!(g.call("MoveFileA", &[copy, moved]), 1);
    assert_eq!(g.call("GetFileAttributesExA", &[moved, 0, out]), 1);
    check(&g, out + 4);
    let search = g.call("FindFirstFileA", &[moved, out]);
    assert_ne!(search, u64::MAX);
    check(&g, out + 4);
    assert_eq!(g.call("FindClose", &[search]), 1);
    assert_eq!(g.call("_stat64", &[file, out]), 0);
    assert_eq!(
        [32, 40, 48].map(|off| g.image.read64(out + off).unwrap()),
        [2, 3, 1]
    );
    assert_eq!(g.call("DeleteFileA", &[file]), 1);
    assert_eq!(g.call("DeleteFileA", &[moved]), 1);
    assert!(g.sys.files.times.is_empty());
}

#[test]
fn replace_checks_every_path_before_transferring_bytes_identity_and_attributes() {
    let mut g = Guest::new();
    let old = g.text(0, "Old", false);
    let new = g.text(32, "New", false);
    let backup = g.text(64, "Bak", false);
    let alias = g.text(96, r".\oLd", false);
    let missing = g.text(128, r"absent\backup", false);
    let installed = g.text(192, r"..\Content\Data.bin", false);
    let out = g.image.stack - 128;
    let mut ids = vec![];
    for (file, n) in [(old, 1), (new, 2), (backup, 3)] {
        let h = g.call("CreateFileA", &[file, WRITE, 7, 0, 1, 0]);
        assert_ne!(h, u64::MAX);
        assert_eq!(g.call("WriteFile", &[h, file, n, out, 0]), 1);
        g.image.put64(out, n).unwrap();
        assert_eq!(g.call("SetFileTime", &[h, 0, 0, out]), 1);
        assert_eq!(g.call("GetFileInformationByHandle", &[h, out]), 1);
        ids.push(get32(&g.image, out + 48).unwrap() as u64);
        assert_eq!(g.call("CloseHandle", &[h]), 1);
    }
    let originals = g.sys.files.files.clone();
    for (a, b, c, error) in [
        (old, new, alias, 87),
        (old, alias, 0, 87),
        (old, new, new, 87),
        (old, new, missing, 3),
        (old, new, installed, 5),
        (installed, new, backup, 5),
        (old, installed, backup, 5),
        (old, 0, backup, 87),
        (old, new, u64::MAX, 998),
    ] {
        assert_eq!(g.call("ReplaceFileA", &[a, b, c, 0, 0, 0]), 0);
        assert_eq!(g.call("GetLastError", &[]), error);
    }
    for file in [old, new, backup] {
        assert_eq!(g.call("SetFileAttributesA", &[file, 1]), 1);
        assert_eq!(g.call("ReplaceFileA", &[old, new, backup, 0, 0, 0]), 0);
        assert_eq!(g.call("GetLastError", &[]), 5);
        assert_eq!(g.call("SetFileAttributesA", &[file, 0x80]), 1);
        let h = g.call("CreateFileA", &[file, READ, 0, 0, 3, 0]);
        assert_eq!(g.call("ReplaceFileA", &[old, new, backup, 0, 0, 0]), 0);
        assert_eq!(g.call("GetLastError", &[]), 32);
        assert_eq!(g.call("CloseHandle", &[h]), 1);
    }
    assert_eq!(g.sys.files.files, originals);
    assert_eq!(g.sys.files.bytes, 6);
    assert_eq!(
        fs::read(g.dir.join("Game/Content/Data.bin")).unwrap(),
        b"0123456789"
    );
    assert_eq!(g.call("SetFileAttributesA", &[new, 2]), 1);
    assert_eq!(g.call("ReplaceFileA", &[old, new, backup, 0, 0, 0]), 1);
    assert_eq!(g.sys.files.bytes, 3);
    assert_eq!(g.call("GetFileAttributesA", &[old]), 2);
    assert_eq!(g.call("GetFileAttributesA", &[new]), u32::MAX as u64);
    for (path, data, i) in [
        (r"c:\ship\bak", b"O".as_slice(), 0),
        (r"c:\ship\old", b"Ne".as_slice(), 1),
    ] {
        assert_eq!(g.sys.files.files[path], data);
        assert_eq!(g.sys.files.indices[path], ids[i]);
        assert_eq!(g.sys.files.times[path][2], i as u64 + 1);
    }
    let old = g.text(0, "old", true);
    let backup = g.text(64, "bak", true);
    assert_eq!(g.call("ReplaceFileW", &[old, backup, 0, 0, 0, 0]), 1);
    assert_eq!(g.sys.files.bytes, 1);
    assert_eq!(g.call("DeleteFileW", &[old]), 1);
    assert_eq!(g.sys.files.bytes, 0);
    assert!(g.sys.files.times.is_empty() && g.sys.files.indices.is_empty());
}

#[test]
fn set_file_time_never_modifies_mounted_files() {
    let mut g = Guest::new();
    let name = g.text(0, r"..\Content\Data.bin", true);
    let file = g.dir.join("Game/Content/Data.bin");
    let before = fs::metadata(&file).unwrap().modified().unwrap();
    let ptr = g.image.stack - 128;
    g.image.put64(ptr, 1234).unwrap();
    assert_eq!(
        g.call(
            "CreateFileW",
            &[name, FILE_WRITE_ATTRIBUTES as u64, 7, 0, 3, 0]
        ),
        u64::MAX
    );
    assert_eq!(g.call("GetLastError", &[]), 5);
    let h = g.call("CreateFileW", &[name, READ, 7, 0, 3, 0]);
    assert_ne!(h, u64::MAX);
    assert_eq!(g.call("SetFileTime", &[h, 0, 0, ptr]), 0);
    assert_eq!(g.call("GetLastError", &[]), 5);
    assert_eq!(g.call("CloseHandle", &[h]), 1);
    assert!(g.sys.files.times.is_empty());
    assert_eq!(fs::metadata(&file).unwrap().modified().unwrap(), before);
}
