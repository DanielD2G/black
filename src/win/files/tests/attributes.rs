use super::*;

/// The answer of the dispatcher, in the form of the native one.
fn ask(g: &mut Guest, name: &str) -> std::result::Result<[u8; 36], u32> {
    let out = g.image.stack - 4096;
    let ptr = g.text(0, name, true);
    if g.call("GetFileAttributesExW", &[ptr, 0, out]) == 0 {
        return Err(get32(&g.image, g.image.teb + 0x68).unwrap());
    }
    let at = g.image.offset(out, 36).unwrap();
    Ok(g.image.mem[at..at + 36].try_into().unwrap())
}

const NAMES: [&str; 32] = [
    "",
    ".",
    "one.tmp",
    r"C:\",
    r"C:\game.exe",
    r"C:\Ship\title.exe",
    r"C:\Ship\one.tmp",
    r"C:\Content",
    r"C:\Content\Data.bin",
    r"c:/CONTENT/./data.BIN",
    r"\\?\C:\Content\Data.bin",
    r"C:\Content\Data.bin\more",
    r"C:\Content\other",
    r"C:\Content\link",
    r"C:\Content\broken",
    r"C:\Content\pipe",
    r"C:\Content\Data.bin.",
    r"C:\Content\Data.bin\",
    r"C:\Content\ ",
    r"C:\Folder\",
    r"C:\Content\*",
    r"C:\Folder",
    r"C:\Folder\one",
    r"C:\Folder\two",
    r"C:\missing\missing",
    r"C:\Users\Player\Music",
    r"C:\Users\Player\Documents",
    r"C:\Users\Player\Saved Games\Hades II",
    r"C:\Users\Player\Saved Games\Hades II\Profile1.sav",
    r"C:\Program Files (x86)\Steam\steamclient64.dll",
    r"\\server\share",
    r"D:\Content",
];

/// Does what programs do to files, and after each step asks for all the names
/// from the table and from the dispatcher.
fn follow(g: &mut Guest, seed: u64) -> [usize; 2] {
    let content = g.dir.join("Game/Content");
    symlink("Data.bin", content.join("link")).unwrap();
    symlink("nothing", content.join("broken")).unwrap();
    let pipe = std::ffi::CString::new(content.join("pipe").to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o644) }, 0);
    let mut files = NativeFiles::default();
    // Asking for it at every step would take the table away.
    let link = g.sys.files.save_link();
    let mut seed = seed;
    let mut below = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 20) as usize % n
    };
    let mut answered = [0; 2];
    let mut handles = vec![];
    let mut streams = vec![];
    for step in 0..500 {
        // The program ran since the last call, with a table of its own.
        g.sys.prepare_files(&mut files);
        let (from, to) = (NAMES[below(NAMES.len())], NAMES[below(NAMES.len())]);
        let a = g.text(0, from, true);
        let b = g.text(256, to, true);
        let out = g.image.stack - 4096;
        let flags = [0x80, 1, 2, 0x20, 0x21][below(5)];
        let what = match below(20) {
            0 | 1 => g.call("CreateDirectoryW", &[a, 0]),
            2 => g.call("RemoveDirectoryW", &[a]),
            3 | 4 => {
                let access = [READ, WRITE, READ | WRITE][below(3)];
                let how = 1 + below(5) as u64;
                // Some go away when they are closed.
                let flags = flags | [0, 0, 0, FILE_FLAG_DELETE_ON_CLOSE as u64][below(4)];
                let h = g.call("CreateFileW", &[a, access, 7, 0, how, flags, 0]);
                if h != u64::MAX {
                    handles.push(h);
                }
                h
            }
            5 | 6 if !handles.is_empty() => {
                let h = handles[below(handles.len())];
                g.call("WriteFile", &[h, a, below(20) as u64, out, 0])
            }
            7 if !handles.is_empty() => {
                let h = handles[below(handles.len())];
                g.image.put64(out, 132_444_736_001_234_567).unwrap();
                g.call("SetFileTime", &[h, 0, 0, out])
            }
            8 if handles.len() > 3 => {
                let h = handles.swap_remove(below(handles.len()));
                g.call("CloseHandle", &[h])
            }
            9 => g.call("DeleteFileW", &[a]),
            10 => g.call("SetFileAttributesW", &[a, flags]),
            11 if below(2) == 0 => g.call("CopyFileW", &[a, b, 0]),
            11 => g.call("MoveFileExW", &[a, b, 1]),
            12 if below(4) == 0 => g.call("SetCurrentDirectoryW", &[a]),
            12 => {
                // It makes the folder that it names.
                let mut cpu = Cpu::default();
                cpu.gpr[4] = g.image.stack - 8192;
                cpu.gpr[2] = [0xd, 0xe, 5, 0x27][below(4)];
                g.image.put64(cpu.gpr[4] + 40, out).unwrap();
                let name = "shell32.dll!SHGetFolderPathW";
                let (sys, image) = (&mut g.sys, &mut g.image);
                sys.call(name, &mut cpu, image, false, b"MZ").unwrap();
                cpu.gpr[0]
            }
            13 | 14 => {
                let mode = g.text(512, ["wb", "ab", "r+b", "rb"][below(4)], true);
                let f = g.call("_wfopen", &[a, mode]);
                if f != 0 {
                    streams.push(f);
                }
                f
            }
            15 | 16 if !streams.is_empty() => {
                let f = streams[below(streams.len())];
                let n = g.call("fwrite", &[a, 1, below(9000) as u64, f]);
                n + g.call("fflush", &[f])
            }
            17 if streams.len() > 3 => {
                let f = streams.swap_remove(below(streams.len()));
                g.call("fclose", &[f])
            }
            18 if below(2) == 0 => g.call("_wrename", &[a, b]),
            18 => g.call("_wremove", &[a]),
            19 => g.call("ReplaceFileW", &[a, b, 0, 0, 0, 0]),
            _ => 0,
        };
        // Another thread writes what is saved, also in the folder of the game.
        if let Some(link) = &link {
            assert!(link.flush());
        }
        g.sys.prepare_files(&mut files);
        let native = NAMES.map(|name| files.attributes(name));
        for (name, native) in NAMES.into_iter().zip(native) {
            if let Some(native) = native {
                answered[usize::from(native.is_err())] += 1;
                assert_eq!(native, ask(g, name), "{step} {from} {to} {what:x}: {name}");
            }
        }
    }
    answered
}

#[test]
fn native_attributes_follow_what_the_dispatcher_does() {
    let [found, missing] = follow(&mut Guest::new(), 0x1357_9bdf_2468_ace1);
    assert!(found > 1500 && missing > 1500, "{found} {missing}");
    for shared in [false, true] {
        let player = saves::Player::new(shared);
        let mut g = player.play();
        let [found, missing] = follow(&mut g, 0x2468_ace1_1357_9bdf);
        assert!(found > 1500 && missing > 1500, "{found} {missing}");
        // The files that are still open are saved now, after the folder is gone.
        let dir = g.dir.clone();
        drop(g);
        let _ = fs::remove_dir_all(dir);
    }
}
