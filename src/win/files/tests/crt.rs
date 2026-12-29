use super::*;

const FAILED: u64 = u32::MAX as u64;

#[test]
fn crt_file_mutations_are_virtual_and_preserve_errno_on_success() {
    let mut g = Guest::new();
    let errno = g.call("_errno", &[]);
    let dir = g.text(0, "Save", false);
    let alias = g.text(64, r".\SAVE", true);
    let source = g.text(128, r"Save\雪.tmp", true);
    let target = g.text(192, r"Save\雪.dat", true);
    let dest = g.text(256, r"Save\slot", true);
    let slot = g.text(320, "save/slot", false);
    let backup = g.text(384, "save/backup", false);
    let out = g.image.stack - 128;

    assert_eq!(g.call("_mkdir", &[dir]), 0);
    assert_eq!(g.call("_wmkdir", &[alias]), FAILED);
    assert_eq!(get32(&g.image, errno), Ok(17));
    let h = g.call("CreateFileW", &[source, WRITE, 0, 0, 1, 0]);
    assert_ne!(h, u64::MAX);
    assert_eq!(g.call("WriteFile", &[h, dir, 4, out, 0]), 1);
    assert_eq!(g.call("_wunlink", &[source]), FAILED);
    assert_eq!(get32(&g.image, errno), Ok(13));
    assert_eq!(g.call("CloseHandle", &[h]), 1);
    assert_eq!(g.call("_wrmdir", &[alias]), FAILED);
    assert_eq!(get32(&g.image, errno), Ok(41));
    assert_eq!(g.call("_wrename", &[source, target]), 0);
    assert_eq!(get32(&g.image, errno), Ok(41));
    assert_eq!(g.call("_wunlink", &[source]), FAILED);
    assert_eq!(get32(&g.image, errno), Ok(2));
    assert_eq!(g.call("_wrename", &[target, dest]), 0);
    assert_eq!(g.call("rename", &[slot, backup]), 0);
    assert_eq!(g.sys.files.files[r"c:\ship\save\backup"], b"Save");
    assert!(!g.dir.join("Game/Ship/Save").exists());
    assert_eq!(g.call("remove", &[backup]), 0);
    assert_eq!(g.call("_rmdir", &[dir]), 0);
    assert_eq!(g.sys.files.bytes, 0);
}

#[test]
fn crt_rejects_overwrite_bad_paths_and_changes_to_mounted_files() {
    let mut g = Guest::new();
    let errno = g.call("_errno", &[]);
    let mounted = g.text(0, r"..\Content\Data.bin", true);
    let file = g.text(64, "temp", true);
    let other = g.text(128, "other", true);
    let invalid = g.text(192, r"\\host\shared\file", true);
    let missing = g.text(256, "absent/child", true);
    let ascii = g.text(320, "temp", false);
    for name in [file, other] {
        let h = g.call("CreateFileW", &[name, WRITE, 0, 0, 1, 0]);
        assert_ne!(h, u64::MAX);
        assert_eq!(g.call("CloseHandle", &[h]), 1);
    }
    for (op, a, b, code) in [
        ("_wrename", file, other, 17),
        ("_wrename", file, mounted, 17),
        ("_wrename", mounted, file, 13),
        ("_wremove", mounted, 0, 13),
        ("_wmkdir", missing, 0, 2),
        ("_wmkdir", invalid, 0, 22),
        ("_wrename", file, invalid, 22),
        ("_wrename", file, 0, 22),
        ("_wunlink", u64::MAX, 0, 22),
        ("_wrmdir", 0, 0, 22),
    ] {
        assert_eq!(g.call(op, &[a, b]), FAILED);
        assert_eq!(get32(&g.image, errno), Ok(code), "{op}");
    }
    assert_eq!(g.call("SetFileAttributesW", &[file, 1]), 1);
    assert_eq!(g.call("_unlink", &[ascii]), FAILED);
    assert_eq!(get32(&g.image, errno), Ok(13));
    assert_eq!(g.call("SetFileAttributesW", &[file, 0x80]), 1);
    assert_eq!(g.call("_unlink", &[ascii]), 0);
    assert_eq!(g.call("_wremove", &[other]), 0);
    assert_eq!(
        fs::read(g.dir.join("Game/Content/Data.bin")).unwrap(),
        b"0123456789"
    );
}

#[test]
fn crt_directories_respect_the_current_directory_and_quota() {
    let mut g = Guest::new();
    let errno = g.call("_errno", &[]);
    let dir = g.text(0, "folder", true);
    let dot = g.text(64, ".", true);
    let next = g.text(128, "next", true);
    assert_eq!(g.call("_wmkdir", &[dir]), 0);
    assert_eq!(g.call("SetCurrentDirectoryW", &[dir]), 1);
    assert_eq!(g.call("_wrmdir", &[dot]), FAILED);
    assert_eq!(get32(&g.image, errno), Ok(13));
    for i in g.sys.directories.len()..1024 {
        std::sync::Arc::make_mut(&mut g.sys.directories).insert(format!(r"c:\d{i}"));
    }
    assert_eq!(g.call("_wmkdir", &[next]), FAILED);
    assert_eq!(get32(&g.image, errno), Ok(28));
    assert_eq!(g.call("_waccess", &[next, 0]), FAILED);
    assert_eq!(get32(&g.image, errno), Ok(2));
}

#[test]
fn legacy_splitpath_uses_optional_outputs_and_fixed_character_limits() {
    let mut g = Guest::new();
    let errno = g.call("_errno", &[]);
    let drive = g.image.stack - 2048;
    let dir = drive + 64;
    let stem = dir + 512;
    let ext = stem + 512;
    let name = g.text(0, r"Z:\folder.x/ñ.雪.cfg", true);
    g.call("_wsplitpath", &[name, drive, dir, stem, ext]);
    for (p, expected) in [
        (drive, "Z:"),
        (dir, r"\folder.x/"),
        (stem, "ñ.雪"),
        (ext, ".cfg"),
    ] {
        assert_eq!(string(&g.image, p, true).unwrap(), expected);
    }
    let max = "a".repeat(255);
    let name = g.text(0, &max, false);
    g.call("_splitpath", &[name, 0, 0, stem, 0]);
    assert_eq!(string(&g.image, stem, false).unwrap(), max);
    let name = g.text(0, &format!("C:/dir/{max}b.txt"), false);
    g.call("_splitpath", &[name, drive, dir, stem, ext]);
    assert_eq!(get32(&g.image, errno), Ok(34));
    for p in [drive, dir, stem, ext] {
        assert_eq!(string(&g.image, p, false).unwrap(), "");
    }
    g.call("_splitpath", &[name, 0, 0, 0, ext]);
    assert_eq!(string(&g.image, ext, false).unwrap(), ".txt");
    g.call("_splitpath", &[0, 0, 0, 0, ext]);
    assert_eq!(get32(&g.image, errno), Ok(22));
    assert_eq!(string(&g.image, ext, false).unwrap(), ".txt");
}
