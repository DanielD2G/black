use super::*;

/// A guest whose saves outlive it, next to the prefix they came from.
pub(super) struct Player {
    dir: PathBuf,
    shared: bool,
}

impl Player {
    pub(super) fn new(shared: bool) -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("black-player-{}-{id}", std::process::id()));
        let player = Self { dir, shared };
        fs::create_dir_all(player.prefix("Saved Games/Hades II")).unwrap();
        fs::write(
            player.prefix("Saved Games/Hades II/Profile1.sav"),
            b"night 1",
        )
        .unwrap();
        player
    }

    fn prefix(&self, name: &str) -> PathBuf {
        self.dir.join("drive_c/users/steamuser").join(name)
    }

    /// Where the files of the guest end up.
    fn home(&self, name: &str) -> PathBuf {
        if self.shared {
            self.prefix(name)
        } else {
            self.dir.join("black/files/users/steamuser").join(name)
        }
    }

    pub(super) fn play(&self) -> Guest {
        let mut g = Guest::new();
        self.open(&mut g);
        g
    }

    fn open(&self, g: &mut Guest) {
        let game = self.shared.then(|| Some(g.dir.join("Game")));
        let home = self.prefix("");
        g.sys
            .open_saves_at(&self.dir.join("black"), Some(&home), game)
            .unwrap();
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

const FOLDER: &str = r"C:\Users\Player\Saved Games\Hades II";
const MISSING: u64 = u32::MAX as u64;

fn write(g: &mut Guest, name: &str, bytes: &str) {
    let path = g.text(0, name, true);
    let data = g.text(1024, bytes, false);
    let out = g.image.stack - 128;
    let h = g.call("CreateFileW", &[path, WRITE, 0, 0, 2, 0x80, 0]);
    assert_ne!(h, u64::MAX, "{name}");
    assert_eq!(
        g.call("WriteFile", &[h, data, bytes.len() as u64, out, 0]),
        1
    );
    assert_eq!(g.call("CloseHandle", &[h]), 1);
}

fn read(g: &mut Guest, name: &str) -> Option<String> {
    let path = g.text(0, name, true);
    let buf = g.image.base + 1024;
    let out = g.image.stack - 128;
    let h = g.call("CreateFileW", &[path, READ, 1, 0, 3, 0, 0]);
    if h == u64::MAX {
        return None;
    }
    assert_eq!(g.call("ReadFile", &[h, buf, 512, out, 0]), 1);
    assert_eq!(g.call("CloseHandle", &[h]), 1);
    let n = get32(&g.image, out).unwrap() as usize;
    Some(String::from_utf8(g.image.mem[1024..1024 + n].to_vec()).unwrap())
}

fn list(g: &mut Guest, pattern: &str) -> Vec<String> {
    let path = g.text(0, pattern, false);
    let out = g.image.base + 1024;
    let search = g.call("FindFirstFileA", &[path, out]);
    let mut names = vec![];
    if search != u64::MAX {
        loop {
            names.push(string(&g.image, out + 44, false).unwrap());
            if g.call("FindNextFileA", &[search, out]) == 0 {
                break;
            }
        }
        g.call("FindClose", &[search]);
    }
    names.sort();
    names
}

#[test]
fn default_security_attributes_allow_a_private_profile_directory() {
    let player = Player::new(false);
    let folder = format!(r"{FOLDER}\Local");
    let file = format!(r"{folder}\progress");
    let mut g = player.play();
    let path = g.text(0, &folder, true);
    let attributes = g.image.stack - 128;
    g.image.put64(attributes, 24).unwrap();
    g.image.put64(attributes + 8, 0).unwrap();
    g.image.put64(attributes + 16, 1).unwrap();
    assert_eq!(g.call("CreateDirectoryW", &[path, attributes]), 1);
    assert_eq!(g.call("CreateDirectoryW", &[path, attributes]), 0);
    assert_eq!(g.call("GetLastError", &[]), 183);
    let other = g.text(0, &format!(r"{FOLDER}\Other"), false);
    g.image.put64(attributes + 8, attributes).unwrap();
    assert_eq!(g.call("CreateDirectoryA", &[other, attributes]), 0);
    assert_eq!(g.call("GetLastError", &[]), 87);
    g.image.put64(attributes + 8, 0).unwrap();
    assert_eq!(g.call("CreateDirectoryA", &[other, attributes]), 1);
    write(&mut g, &file, "saved");
    drop(g);
    assert_eq!(read(&mut player.play(), &file).unwrap(), "saved");
    assert!(!player.prefix("Saved Games/Hades II/Local").exists());
}

#[test]
fn saves_outlive_the_guest_with_their_names_and_times() {
    for shared in [false, true] {
        let player = Player::new(shared);
        let profile = format!(r"{FOLDER}\Profile1.sav");
        let fresh = format!(r"{FOLDER}\Backups\Auto Save.SAV");
        let mut g = player.play();
        assert_eq!(read(&mut g, &profile).unwrap(), "night 1");
        write(&mut g, &profile.to_uppercase(), "night 2");
        let dir = g.text(0, &format!(r"{FOLDER}\Backups"), true);
        assert_eq!(g.call("CreateDirectoryW", &[dir, 0]), 1);
        write(&mut g, &fresh, "auto");
        let path = g.text(0, &fresh, true);
        let info = g.image.base + 2048;
        assert_eq!(g.call("GetFileAttributesExW", &[path, 0, info]), 1);
        let written = g.image.read64(info + 20).unwrap();
        assert!(blob::now() - written < 600_000_000);
        drop(g);

        let on_disk = |name| fs::read(player.home(name)).unwrap();
        assert_eq!(on_disk("Saved Games/Hades II/Profile1.sav"), b"night 2");
        assert_eq!(
            on_disk("Saved Games/Hades II/Backups/Auto Save.SAV"),
            b"auto"
        );
        // The prefix only changes when it is shared.
        let original = fs::read(player.prefix("Saved Games/Hades II/Profile1.sav")).unwrap();
        assert_eq!(original, if shared { b"night 2" } else { b"night 1" });

        let mut g = player.play();
        assert_eq!(read(&mut g, &profile).unwrap(), "night 2");
        assert_eq!(list(&mut g, &format!(r"{FOLDER}\*.sav")), ["Profile1.sav"]);
        // How Cyberpunk 2077 looks for the folder of each save.
        assert_eq!(list(&mut g, &format!(r"{FOLDER}\*.")), ["Backups"]);
        assert_eq!(
            list(&mut g, &format!(r"{FOLDER}\backups\*")),
            ["Auto Save.SAV"]
        );
        let path = g.text(0, &fresh, true);
        assert_eq!(g.call("GetFileAttributesExW", &[path, 0, info]), 1);
        assert_eq!(g.image.read64(info + 20).unwrap(), written);
        assert_eq!(get32(&g.image, info + 32).unwrap(), 4);
    }
}

#[test]
fn replacing_moving_and_deleting_reach_the_disk() {
    let player = Player::new(false);
    let at = |name: &str| format!(r"{FOLDER}\{name}");
    let mut g = player.play();
    write(&mut g, &at("new.tmp"), "night 3");
    let old = g.text(0, &at("Profile1.sav"), true);
    let new = g.text(512, &at("new.tmp"), true);
    let backup = g.text(1024, &at("Profile1.bak"), true);
    assert_eq!(g.call("ReplaceFileW", &[old, new, backup, 0, 0, 0]), 1);
    write(&mut g, &at("a.tmp"), "moved");
    let from = g.text(0, &at("a.tmp"), true);
    let to = g.text(512, &at("Moved.sav"), true);
    assert_eq!(g.call("MoveFileExW", &[from, to, 1]), 1);
    write(&mut g, &at("old"), "x");
    let gone = g.text(0, &at("old"), true);
    assert_eq!(g.call("DeleteFileW", &[gone]), 1);
    let copy = g.text(0, &at("Moved.sav"), true);
    let to = g.text(512, &at("Copy.sav"), true);
    assert_eq!(g.call("CopyFileW", &[copy, to, 1]), 1);
    drop(g);
    let mut g = player.play();
    assert_eq!(
        list(&mut g, &at("*")),
        ["Copy.sav", "Moved.sav", "Profile1.bak", "Profile1.sav"]
    );
    for (name, text) in [
        ("Profile1.sav", "night 3"),
        ("Profile1.bak", "night 1"),
        ("Copy.sav", "moved"),
    ] {
        assert_eq!(read(&mut g, &at(name)).unwrap(), text);
    }
}

#[test]
fn what_the_guest_deletes_stays_away_while_the_disk_is_behind() {
    let player = Player::new(true);
    let mut g = player.play();
    let host = g.dir.join("Game/Slots");
    let slots = g.text(3072, r"C:\Slots", true);
    let [name, other] = [r"C:\Slots\one.sav", r"C:\Slots\two.sav"];
    assert_eq!(g.call("CreateDirectoryW", &[slots, 0]), 1);
    write(&mut g, name, "first");
    write(&mut g, other, "second");
    let path = g.text(0, name, true);
    assert_eq!(g.call("DeleteFileW", &[path]), 1);
    // The save thread writes what was saved before that.
    let late = |g: &mut Guest| {
        assert!(g.sys.files.save_link().unwrap().flush());
        fs::create_dir_all(&host).unwrap();
        fs::write(host.join("one.sav"), "first").unwrap();
    };
    late(&mut g);
    assert_eq!(read(&mut g, name), None);
    assert_eq!(list(&mut g, r"C:\Slots\*"), ["two.sav"]);
    let path = g.text(0, name, true);
    assert_eq!(g.call("GetFileAttributesW", &[path]), MISSING);
    assert_eq!(g.call("GetLastError", &[]), 2);
    // Moving a file there does not find another one, and it can be seen again.
    let from = g.text(512, other, true);
    assert_eq!(g.call("MoveFileW", &[from, path]), 1);
    assert_eq!(read(&mut g, name).unwrap(), "second");
    assert_eq!(list(&mut g, r"C:\Slots\*"), ["one.sav"]);
    let path = g.text(0, name, true);
    assert_eq!(g.call("DeleteFileW", &[path]), 1);
    assert_eq!(g.call("RemoveDirectoryW", &[slots]), 1);
    late(&mut g);
    assert_eq!(g.call("GetFileAttributesW", &[slots]), MISSING);
    assert_eq!(list(&mut g, r"C:\Slots"), [""; 0]);
    assert_eq!(list(&mut g, r"C:\Slots\*"), [""; 0]);
    assert_eq!(g.call("GetLastError", &[]), 3);
    let path = g.text(0, name, true);
    let create = [path, WRITE, 7, 0, 2, 0x80, 0];
    assert_eq!(g.call("CreateFileW", &create), u64::MAX);
    assert_eq!(g.call("GetLastError", &[]), 3);
    assert_eq!(g.call("CreateDirectoryW", &[slots, 0]), 1);
    assert_eq!(g.call("GetFileAttributesW", &[slots]), 0x10);
    assert_eq!(list(&mut g, r"C:\Slots\*"), [""; 0]);
    write(&mut g, name, "third");
    g.sys.files.finish();
    assert_eq!(fs::read(host.join("one.sav")).unwrap(), b"third");
    assert!(!host.join("two.sav").exists());
}

#[test]
fn a_folder_can_take_the_name_of_a_deleted_file() {
    for shared in [false, true] {
        let player = Player::new(shared);
        let mut g = player.play();
        let host = g.dir.join("Game/Content/Data.bin");
        let old = r"C:\Content\Data.bin";
        let [below, all] = ["new.sav", "*"].map(|name| format!(r"{old}\{name}"));
        let path = g.text(3072, old, true);
        assert_eq!(g.call("DeleteFileW", &[path]), 1);
        assert!(g.sys.files.save_link().unwrap().flush());
        if shared {
            // The disk can be behind.
            fs::write(&host, "0123456789").unwrap();
        }
        assert!(host.is_file());
        let name = g.text(0, &below, true);
        assert_eq!(g.call("GetFileAttributesW", &[name]), MISSING);
        assert_eq!(g.call("GetLastError", &[]), 2);
        assert_eq!(list(&mut g, &all), [""; 0]);
        assert_eq!(g.call("GetLastError", &[]), 3);
        let create = [name, WRITE, 7, 0, 2, 0x80, 0];
        assert_eq!(g.call("CreateFileW", &create), u64::MAX);
        assert_eq!(g.call("CreateDirectoryW", &[path, 0]), 1);
        write(&mut g, &below, "new");
        assert_eq!(read(&mut g, &below).unwrap(), "new");
        assert_eq!(list(&mut g, &all), ["new.sav"]);
        assert_eq!(list(&mut g, old), ["Data.bin"]);
        g.sys.files.finish();
        assert_eq!(host.join("new.sav").is_file(), shared);
    }
}

#[test]
fn the_disk_keeps_the_old_save_until_the_guest_closes_the_new_one() {
    let player = Player::new(true);
    let mut g = player.play();
    let path = g.text(0, &format!(r"{FOLDER}\Profile1.sav"), true);
    let data = g.text(1024, "half", false);
    let out = g.image.stack - 128;
    let h = g.call("CreateFileW", &[path, WRITE, 0, 0, 2, 0x80, 0]);
    assert_eq!(g.call("WriteFile", &[h, data, 4, out, 0]), 1);
    assert!(g.sys.files.save_link().unwrap().flush());
    let on_disk = || fs::read(player.prefix("Saved Games/Hades II/Profile1.sav")).unwrap();
    assert_eq!(on_disk(), b"night 1");
    // A file that stays open is saved once it rests, after keeping the old one.
    let blob = g.sys.files.files.values_mut().next().unwrap();
    blob.changed = Some((1, 1));
    g.sys.files.sweep();
    assert!(g.sys.files.save_link().unwrap().flush());
    assert_eq!(on_disk(), b"half");
    assert_eq!(g.call("CloseHandle", &[h]), 1);
}

#[test]
fn temporary_files_logs_and_other_folders_stay_in_memory() {
    let player = Player::new(false);
    let mut g = player.play();
    for name in [
        r"C:\Users\Player\AppData\Local\Temp\x.sav",
        r"C:\Users\Player\Documents\Player.log",
        r"C:\Windows\x.ini",
        r"C:\Users\Player\Documents\..\..\..\Windows\y.ini",
    ] {
        write(&mut g, name, "x");
    }
    drop(g);
    let mut g = player.play();
    for name in ["AppData/Local/Temp", "Documents/Player.log"] {
        assert!(!player.home(name).exists(), "{name}");
    }
    assert_eq!(read(&mut g, r"C:\Windows\x.ini"), None);
    assert!(!player.dir.join("black/files/game").exists());
}

#[test]
fn files_beside_the_game_are_saved_without_touching_the_installed_ones() {
    let player = Player::new(false);
    let mut g = player.play();
    write(&mut g, r"C:\Ship\Slot.dat", "slot");
    write(&mut g, r"C:\Content\Data.bin", "mine");
    let installed = g.dir.join("Game/Content/Data.bin");
    g.sys.files.finish();
    assert_eq!(fs::read(&installed).unwrap(), b"0123456789");
    let mut again = player_after(&player, g);
    assert_eq!(read(&mut again, r"C:\Content\Data.bin").unwrap(), "mine");
    assert_eq!(read(&mut again, r"C:\Ship\Slot.dat").unwrap(), "slot");
    assert_eq!(list(&mut again, r"C:\Content\*"), ["Data.bin"]);
    assert_eq!(list(&mut again, r"C:\Ship\*"), ["Slot.dat", "Title.EXE"]);
    let path = again.text(0, r"C:\Content\Data.bin", true);
    assert_eq!(again.call("DeleteFileW", &[path]), 1);
    assert_eq!(read(&mut again, r"C:\Content\Data.bin"), None);
    let mut last = player_after(&player, again);
    assert_eq!(read(&mut last, r"C:\Content\Data.bin"), None);
    assert!(list(&mut last, r"C:\Content\*").is_empty());
    assert!(last.dir.join("Game/Content/Data.bin").exists());
}

fn player_after(player: &Player, last: Guest) -> Guest {
    drop(last);
    player.play()
}

#[test]
fn opening_many_files_returns_the_idle_ones_to_disk() {
    let player = Player::new(true);
    let folder = player.prefix("Documents");
    fs::create_dir(&folder).unwrap();
    for i in 0..MAX_TEMP_FILES + 40 {
        fs::write(folder.join(format!("{i}.sav")), format!("{i}")).unwrap();
    }
    let mut g = player.play();
    assert!(g.sys.files.files.is_empty());
    for i in (0..MAX_TEMP_FILES + 40).chain([0, 7]) {
        let name = format!(r"C:\Users\Player\Documents\{i}.sav");
        assert_eq!(read(&mut g, &name).unwrap(), format!("{i}"));
    }
    write(&mut g, r"C:\Users\Player\Documents\more.sav", "more");
    assert!(g.sys.files.files.len() <= MAX_TEMP_FILES);
    let total: usize = g.sys.files.files.values().map(|b| b.len()).sum();
    assert_eq!(g.sys.files.bytes, total);
}

#[test]
fn saves_can_be_mapped_to_read() {
    let player = Player::new(false);
    let mut g = player.play();
    let path = g.text(0, &format!(r"{FOLDER}\Profile1.sav"), true);
    let h = g.call("CreateFileW", &[path, READ, 1, 0, 3, 0, 0]);
    let section = g.call("CreateFileMappingW", &[h, 0, 2, 0, 0, 0]);
    assert_ne!(section, 0);
    let view = g.call("MapViewOfFile", &[section, 4, 0, 0, 0]);
    let i = g.image.offset(view, 7).unwrap();
    assert_eq!(&g.image.mem[i..i + 7], b"night 1");
    assert_eq!(g.call("CreateFileMappingW", &[h, 0, 4, 0, 0, 0]), 0);
}

/// Games offer the newest save, so what comes from the prefix keeps its age and
/// what they write themselves is newer.
#[test]
fn files_that_only_live_in_memory_have_the_times_of_their_contents() {
    let player = Player::new(false);
    let old = player.prefix("Saved Games/Hades II/Profile1.sav");
    let when = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    fs::File::options()
        .write(true)
        .open(&old)
        .unwrap()
        .set_modified(when)
        .unwrap();
    let mut g = Guest::new();
    g.sys.import_user_files(&player.prefix("")).unwrap();
    let time = |g: &mut Guest, name: &str| {
        let path = g.text(0, &format!(r"{FOLDER}\{name}"), true);
        let info = g.image.base + 2048;
        assert_eq!(g.call("GetFileAttributesExW", &[path, 0, info]), 1);
        let time = g.image.read64(info + 20).unwrap();
        let path = g.text(0, &format!(r"{FOLDER}\{name}"), false);
        let search = g.call("FindFirstFileA", &[path, info]);
        assert_ne!(search, u64::MAX);
        assert_eq!(g.image.read64(info + 20).unwrap(), time);
        g.call("FindClose", &[search]);
        time
    };
    let imported = 116_444_736_000_000_000 + 1_700_000_000 * 10_000_000;
    assert_eq!(time(&mut g, "Profile1.sav"), imported);
    write(&mut g, &format!(r"{FOLDER}\Profile2.sav"), "night 2");
    let first = time(&mut g, "Profile2.sav");
    assert!(blob::now() - first < 600_000_000);
    write(&mut g, &format!(r"{FOLDER}\Profile1.sav"), "night 3");
    assert!(time(&mut g, "Profile1.sav") >= first);
}

/// The folder of saves has the files of the player and not their settings.
#[test]
fn settings_come_from_the_prefix_with_and_without_a_folder_of_saves() {
    let player = Player::new(false);
    fs::write(
        player.dir.join("user.reg"),
        "WINE REGISTRY Version 2\n\n[Software\\\\Studio\\\\Graphics] 1\n\"Quality\"=dword:0000010a\n",
    )
    .unwrap();
    for saved in [false, true] {
        let mut g = Guest::new();
        if saved {
            player.open(&mut g);
        }
        if !saved {
            g.sys.import_user_files(&player.prefix("")).unwrap();
        }
        g.sys.import_settings(Some(&player.prefix("")));
        let key = g.text(0, r"Software\Studio\Graphics", false);
        let value = g.text(64, "Quality", false);
        let (data, size) = (g.image.base + 128, g.image.base + 136);
        g.image.put64(size, 4).unwrap();
        let user = 0xffff_ffff_8000_0001;
        let args = [user, key, value, 0xffff, 0, data, size];
        assert_eq!(g.call("RegGetValueA", &args), 0, "saved: {saved}");
        assert_eq!(g.image.read64(data).unwrap() as u32, 0x10a);
        let profile = format!(r"{FOLDER}\Profile1.sav");
        assert_eq!(read(&mut g, &profile).as_deref(), Some("night 1"));
    }
}

const USER: u64 = 0xffff_ffff_8000_0001;

fn set(g: &mut Guest, key: &str, name: &str, number: u32) {
    let (key, name) = (g.text(0, key, false), g.text(256, name, false));
    let (data, out) = (g.image.base + 512, g.image.stack - 128);
    g.image.put64(data, number.into()).unwrap();
    assert_eq!(g.call("RegCreateKeyA", &[USER, key, out]), 0);
    let h = g.image.read64(out).unwrap();
    assert_eq!(g.call("RegSetValueExA", &[h, name, 0, 4, data, 4]), 0);
    assert_eq!(g.call("RegCloseKey", &[h]), 0);
}

fn get(g: &mut Guest, key: &str, name: &str) -> Option<u32> {
    let (key, name) = (g.text(0, key, false), g.text(256, name, false));
    let (data, size) = (g.image.base + 512, g.image.base + 520);
    g.image.put64(size, 4).unwrap();
    let args = [USER, key, name, 0xffff, 0, data, size];
    let found = g.call("RegGetValueA", &args) == 0;
    found.then(|| get32(&g.image, data).unwrap())
}

/// What a guest leaves in the registry is there the next time, on top of what
/// the prefix said when nobody else has written there since.
#[test]
fn settings_outlive_the_guest() {
    for shared in [false, true] {
        let player = Player::new(shared);
        let prefix = player.dir.join("user.reg");
        let ours = player.dir.join("black/user.reg");
        let hive = |quality: u32| {
            format!(
                "WINE REGISTRY Version 2\n\n[Software\\\\Studio] 1\n\
                 \"Quality\"=dword:{quality:08x}\n\"Old\"=dword:00000001\n"
            )
        };
        fs::write(&prefix, hive(1)).unwrap();
        let studio = r"Software\Studio";
        let open = || {
            let mut g = player.play();
            g.sys.import_settings(Some(&player.prefix("")));
            g
        };
        let mut g = open();
        assert_eq!(get(&mut g, studio, "Quality"), Some(1));
        drop(g);
        assert!(!ours.exists(), "nothing changed");

        let mut g = open();
        set(&mut g, studio, "Quality", 2);
        set(&mut g, r"Software\Microsoft\Game", "Mine", 3);
        let key = g.text(0, studio, false);
        let name = g.text(256, "Old", false);
        let out = g.image.stack - 128;
        assert_eq!(g.call("RegOpenKeyA", &[USER, key, out]), 0);
        let h = g.image.read64(out).unwrap();
        assert_eq!(g.call("RegDeleteValueA", &[h, name]), 0);
        drop(g);
        assert_eq!(fs::read_to_string(&prefix).unwrap(), hive(1));

        let written = fs::read(&ours).unwrap();
        let mut g = open();
        assert_eq!(get(&mut g, studio, "Quality"), Some(2));
        assert_eq!(get(&mut g, studio, "Old"), None);
        assert_eq!(get(&mut g, r"Software\Microsoft\Game", "Mine"), Some(3));
        // The same value again is no reason to write.
        fs::remove_file(&ours).unwrap();
        set(&mut g, studio, "Quality", 2);
        drop(g);
        assert!(!ours.exists());
        fs::write(&ours, written).unwrap();

        // Another program used the prefix after the guest.
        let late = SystemTime::now() + std::time::Duration::from_secs(60);
        fs::write(&prefix, hive(7)).unwrap();
        fs::File::options()
            .write(true)
            .open(&prefix)
            .and_then(|f| f.set_modified(late))
            .unwrap();
        let mut g = open();
        assert_eq!(get(&mut g, studio, "Quality"), Some(7));
        assert_eq!(get(&mut g, r"Software\Microsoft\Game", "Mine"), Some(3));
    }
}

/// A guest that dies keeps the settings that had been still for a while.
#[test]
fn settings_reach_the_disk_while_the_guest_runs() {
    let player = Player::new(true);
    let mut g = player.play();
    g.sys.import_settings(None);
    set(&mut g, r"Software\Studio", "Quality", 5);
    let ours = player.dir.join("black/user.reg");
    let start = std::time::Instant::now();
    while !ours.exists() {
        assert!(start.elapsed() < std::time::Duration::from_secs(20));
        std::thread::sleep(std::time::Duration::from_millis(100));
        g.sys.prepare_files(&mut Default::default());
    }
    let hive = fs::read_to_string(&ours).unwrap();
    assert!(
        hive.contains("[Software\\\\Studio]\n\"Quality\"=dword:00000005\n"),
        "{hive}"
    );
}
