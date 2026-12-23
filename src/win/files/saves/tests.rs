use super::*;
use std::sync::atomic::AtomicUsize;

struct Disk(PathBuf);

impl Drop for Disk {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Disk {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let id = NEXT.fetch_add(1, SeqCst);
        let dir = std::env::temp_dir().join(format!("black-saves-{}-{id}", std::process::id()));
        fs::create_dir_all(dir.join("home")).unwrap();
        Self(dir)
    }

    fn home(&self, name: &str) -> PathBuf {
        self.0.join("home").join(name)
    }

    fn writer(&self) -> Writer {
        let roots = [Some(self.0.join("home")), None, None, None];
        Writer::new(&self.0.join("own"), roots, Arc::default()).unwrap()
    }

    /// Every copy of a file under `backups`, by the end of its name.
    fn copies(&self, name: &str, kind: &str) -> Vec<Vec<u8>> {
        let mut found: Vec<_> = fs::read_dir(self.0.join("own/backups/home").join(name))
            .into_iter()
            .flatten()
            .map(|i| i.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == kind))
            .collect();
        found.sort();
        found.iter().map(|p| fs::read(p).unwrap()).collect()
    }
}

fn change(relative: &str, state: State) -> Change {
    Change {
        place: Place::Home,
        relative: relative.into(),
        state,
    }
}

fn file(bytes: &[u8]) -> State {
    State::File {
        bytes: Arc::new(bytes.to_vec()),
        modified: now(),
        readonly: false,
        open: false,
    }
}

fn save(writer: &mut Writer, relative: &str, bytes: &[u8]) {
    writer.add(change(relative, file(bytes)));
    writer.commit().unwrap();
}

/// The files of the home folder with their contents.
fn listing(disk: &Disk) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut pending = vec![disk.home("")];
    while let Some(dir) = pending.pop() {
        for item in fs::read_dir(&dir).unwrap() {
            let path = item.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let name = path.strip_prefix(disk.home("")).unwrap();
                out.insert(name.to_str().unwrap().to_owned(), fs::read(&path).unwrap());
            }
        }
    }
    out
}

#[test]
fn a_death_at_any_step_leaves_the_old_group_or_the_new_one() {
    let mut finished = false;
    for steps in 0..200 {
        let disk = Disk::new();
        fs::create_dir(disk.home("Game")).unwrap();
        fs::write(disk.home("Game/Slot.sav"), b"old slot").unwrap();
        fs::write(disk.home("Game/Index.sav"), b"old index").unwrap();
        fs::write(disk.home("Game/Other.sav"), b"other").unwrap();
        let before = listing(&disk);
        let mut after = before.clone();
        after.insert("Game/Slot.sav".into(), b"new slot".to_vec());
        after.insert("Game/Index.sav".into(), b"new index".to_vec());
        after.insert("Game/Extra/New.sav".into(), b"extra".to_vec());
        after.remove("Game/Other.sav");

        let mut writer = disk.writer();
        writer.fuse = Some(steps);
        writer.add(change("Game/Slot.sav", file(b"new slot")));
        writer.add(change("Game/Index.sav", file(b"new index")));
        writer.add(change("Game/Extra/New.sav", file(b"extra")));
        writer.add(change("Game/Other.sav", State::Absent));
        let result = writer.commit();
        writer.taken = 0;
        drop(writer);
        let journal = disk.0.join("own/journal").exists();

        // The next start finishes the group or drops it.
        disk.writer().recover().unwrap();
        let now = listing(&disk);
        if result.is_ok() || journal {
            assert_eq!(now, after, "after {steps} steps");
        } else {
            assert!(now == before || now == after, "after {steps} steps {now:?}");
        }
        if now != before {
            assert_eq!(disk.copies("Game/Slot.sav", "first"), [b"old slot"]);
            assert_eq!(disk.copies("Game/Other.sav", "first"), [b"other"]);
        }
        assert!(!disk.0.join("own/journal").exists());
        assert_eq!(fs::read_dir(disk.0.join("own/staged")).unwrap().count(), 0);
        if result.is_ok() {
            finished = true;
            break;
        }
    }
    assert!(finished);
}

#[test]
fn a_second_death_during_the_recovery_is_harmless() {
    for first in 0..40 {
        for second in 0..8 {
            let disk = Disk::new();
            fs::write(disk.home("a"), b"old a").unwrap();
            fs::write(disk.home("b"), b"old b").unwrap();
            let mut writer = disk.writer();
            writer.fuse = Some(first);
            writer.add(change("a", file(b"new a")));
            writer.add(change("b", file(b"new b")));
            let done = writer.commit().is_ok();
            let mut writer = disk.writer();
            writer.fuse = Some(second);
            let _ = writer.recover();
            disk.writer().recover().unwrap();
            let now = listing(&disk);
            assert!(
                (now["a"] == b"old a" && now["b"] == b"old b")
                    || (now["a"] == b"new a" && now["b"] == b"new b"),
                "{first} {second} {now:?}"
            );
            if done {
                return;
            }
        }
    }
    panic!("never finished");
}

#[test]
fn recovery_does_not_replace_what_others_saved_meanwhile() {
    let disk = Disk::new();
    fs::write(disk.home("slot"), b"old").unwrap();
    let mut writer = disk.writer();
    writer.add(change("slot", file(b"black")));
    let batch = std::mem::take(&mut writer.batch);
    writer.prepare(&batch).unwrap();
    // The process dies here, and another program goes on with the game.
    fs::write(disk.home("slot"), b"droiddeck").unwrap();
    disk.writer().recover().unwrap();
    assert_eq!(fs::read(disk.home("slot")).unwrap(), b"droiddeck");
    assert_eq!(disk.copies("slot", "unsaved"), [b"black"]);
    assert_eq!(disk.copies("slot", "first"), [b"old"]);
}

#[test]
fn backups_keep_the_first_version_and_the_last_ones() {
    let disk = Disk::new();
    fs::write(disk.home("slot"), b"original").unwrap();
    // Saving the same bytes needs no backup, but the next change does.
    let mut writer = disk.writer();
    save(&mut writer, "slot", b"original");
    assert!(disk.copies("slot", "first").is_empty());
    save(&mut writer, "slot", b"0");
    assert_eq!(disk.copies("slot", "first"), [b"original"]);
    // Within a session, Black only replaces what it wrote itself.
    save(&mut writer, "slot", b"1");
    assert!(disk.copies("slot", "copy").is_empty());
    // Another program changed it.
    fs::write(disk.home("slot"), b"visitor").unwrap();
    save(&mut writer, "slot", b"2");
    assert_eq!(disk.copies("slot", "copy"), [b"visitor"]);
    for i in 3..12 {
        save(&mut disk.writer(), "slot", format!("{i}").as_bytes());
    }
    assert_eq!(disk.copies("slot", "first"), [b"original"]);
    let last: Vec<_> = (6..11).map(|i| format!("{i}").into_bytes()).collect();
    assert_eq!(disk.copies("slot", "copy"), last);
}

#[test]
fn an_unfinished_file_never_replaces_a_finished_one_without_a_copy() {
    let disk = Disk::new();
    let mut writer = disk.writer();
    save(&mut writer, "slot", b"whole");
    let half = State::File {
        bytes: Arc::new(b"ha".to_vec()),
        modified: now(),
        readonly: false,
        open: true,
    };
    writer.add(change("slot", half));
    writer.commit().unwrap();
    assert_eq!(fs::read(disk.home("slot")).unwrap(), b"ha");
    assert_eq!(disk.copies("slot", "first"), [b"whole"]);
}

#[test]
fn links_are_never_followed_nor_do_they_stop_other_saves() {
    let disk = Disk::new();
    let outside = disk.0.join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("target"), b"safe").unwrap();
    std::os::unix::fs::symlink(&outside, disk.home("link")).unwrap();
    std::os::unix::fs::symlink(outside.join("target"), disk.home("file")).unwrap();
    let mut writer = disk.writer();
    for name in ["link/target", "file", "../outside/target", "good"] {
        writer.add(change(name, file(b"guest")));
    }
    writer.add(change("link/gone", State::Absent));
    writer.commit().unwrap();
    assert_eq!(fs::read(outside.join("target")).unwrap(), b"safe");
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 1);
    assert_eq!(fs::read(disk.home("good")).unwrap(), b"guest");
    assert_eq!(disk.copies("link/target", "unsaved"), [b"guest"]);
}

#[test]
fn names_keep_their_case_and_match_without_it() {
    let disk = Disk::new();
    fs::create_dir_all(disk.home("My Games/Título")).unwrap();
    fs::write(disk.home("My Games/Título/Slot1.SAV"), b"old").unwrap();
    let mut writer = disk.writer();
    save(&mut writer, "my games/Título/slot1.sav", b"new");
    save(&mut writer, "my games/New Folder/Other.Sav", b"other");
    let names: Vec<_> = listing(&disk).into_keys().collect();
    assert_eq!(
        names,
        ["My Games/New Folder/Other.Sav", "My Games/Título/Slot1.SAV"]
    );
    assert_eq!(
        fs::read(disk.home("My Games/Título/Slot1.SAV")).unwrap(),
        b"new"
    );
}

#[test]
fn a_file_may_become_a_folder_and_back_within_a_group() {
    let disk = Disk::new();
    fs::write(disk.home("x"), b"file").unwrap();
    let mut writer = disk.writer();
    writer.add(change("x", State::Absent));
    writer.add(change("x", State::Folder));
    writer.add(change("x/y", file(b"inside")));
    writer.commit().unwrap();
    assert_eq!(fs::read(disk.home("x/y")).unwrap(), b"inside");
    writer.add(change("x/y", State::Absent));
    writer.add(change("x", State::NoFolder));
    writer.commit().unwrap();
    assert!(!disk.home("x").exists());
    assert_eq!(disk.copies("x", "first"), [b"file"]);
}

#[test]
fn a_failed_group_waits_and_joins_the_next_one() {
    let disk = Disk::new();
    fs::write(disk.home("slot"), b"old").unwrap();
    let mut writer = disk.writer();
    writer.fuse = Some(1);
    writer.add(change("slot", file(b"first")));
    writer.add(change("index", file(b"first")));
    assert!(writer.commit().is_err());
    assert_eq!(fs::read(disk.home("slot")).unwrap(), b"old");
    writer.fuse = None;
    save(&mut writer, "slot", b"second");
    assert_eq!(fs::read(disk.home("slot")).unwrap(), b"second");
    assert_eq!(fs::read(disk.home("index")).unwrap(), b"first");
}

#[test]
fn a_damaged_journal_is_kept_aside() {
    let disk = Disk::new();
    fs::write(disk.home("slot"), b"old").unwrap();
    let mut writer = disk.writer();
    fs::write(disk.0.join("own/journal"), b"put 0\thome\nend 00\n").unwrap();
    fs::write(disk.0.join("own/staged/0"), b"new").unwrap();
    writer.recover().unwrap();
    assert_eq!(fs::read(disk.home("slot")).unwrap(), b"old");
    save(&mut writer, "slot", b"next");
    assert_eq!(fs::read(disk.home("slot")).unwrap(), b"next");
}

#[test]
fn only_one_process_uses_the_folder() {
    let disk = Disk::new();
    let held = lock(&disk.0).unwrap();
    assert!(lock(&disk.0).is_err());
    drop(held);
    lock(&disk.0).unwrap();
}
