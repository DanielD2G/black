use super::*;

pub(super) struct Folder(pub(super) PathBuf);

impl Folder {
    pub(super) fn new(name: &str) -> Self {
        let path = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("black-start-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(path.join("Data")).unwrap();
        std::fs::write(path.join("game.exe"), b"MZ").unwrap();
        for (name, size) in [("one.pak", 300 << 10), ("Two.pak", 70 << 10), ("three", 9)] {
            std::fs::write(path.join("Data").join(name), vec![name.len() as u8; size]).unwrap();
        }
        Self(path)
    }

    pub(super) fn mount(&self, plan: Plan, recording: bool) -> Mount {
        let mut mount = Mount::new(&self.0, "game.exe").unwrap();
        mount.start = Arc::new(Start::new(plan, 1 << 30, recording));
        mount
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const ONE: &str = r"c:\data\one.pak";
const TWO: &str = r"c:\data\two.pak";
const THREE: &str = r"c:\data\three";

pub(super) fn plan(files: &[(&str, u8)], stretches: &[(u32, u64, u64)]) -> Plan {
    let known = |&(name, misses): &(&str, u8)| Known {
        name: name.to_owned(),
        library: false,
        misses,
    };
    Plan {
        files: files.iter().map(known).collect(),
        stretches: stretches.to_vec(),
    }
}

#[test]
fn a_list_survives_being_written_and_a_damaged_one_is_refused() {
    let files = [(ONE, 0), (r"c:\data\with space", 2), (TWO, 1)];
    let mut plan = plan(&files, &[(1, 0, 65536), (0, 5, 9)]);
    plan.files[1].library = true;
    let text = plan.text();
    assert_eq!(Plan::parse(&text), Some(plan));
    assert_eq!(Plan::parse(&Plan::default().text()), Some(Plan::default()));
    for bad in [
        "",
        "black-start 1 0 0\n",
        "black-start 2 1 0\n",
        "black-start 2 0 0\n0 c:\\x\n",
        "black-start 2 1 1\n0 c:\\x\n1 0 9\n",
        "black-start 2 1 1\n0 c:\\x\n0 9 9\n",
        "black-start 2 1 1\n0 c:\\x\n0 0 9 9\n",
        "black-start 2 1 1\n0 c:\\x\n0 0\n",
        "black-start 2 1 0\nL0 c:\\x\n",
        "black-start 2 99999 0\n",
        &text[..text.len() - 6],
    ] {
        assert_eq!(Plan::parse(bad), None, "{bad:?}");
    }
}

#[test]
fn parts_of_a_file_join_when_they_touch() {
    let mut parts = BTreeMap::new();
    assert!(cover(&mut parts, 10, 20));
    assert!(!cover(&mut parts, 12, 20));
    assert!(cover(&mut parts, 40, 50));
    assert!(cover(&mut parts, 60, 70));
    assert!(cover(&mut parts, 20, 45));
    assert_eq!(parts, BTreeMap::from([(10, 50), (60, 70)]));
    assert!(cover(&mut parts, 0, 100));
    assert_eq!(parts, BTreeMap::from([(0, 100)]));
}

#[test]
fn a_start_is_written_down_in_the_order_of_the_game() {
    let folder = Folder::new("order");
    let mut mount = folder.mount(Plan::default(), true);
    let mut bytes = vec![0; 100 << 10];
    let two = mount.open(TWO).unwrap();
    let one = mount.open(ONE).unwrap();
    assert!(mount.open(r"c:\data\missing").is_err());
    assert!(mount.open(r"c:\data").unwrap().directory);
    one.read(0, &mut bytes).unwrap();
    two.read(0, &mut bytes[..10]).unwrap();
    // Goes on where it was, also through another handle.
    one.read(100 << 10, &mut bytes).unwrap();
    mount
        .open(ONE)
        .unwrap()
        .read(200 << 10, &mut bytes)
        .unwrap();
    mount.open(THREE).unwrap();
    let start = &mount.start;
    let expected = plan(
        &[(TWO, 0), (ONE, 0), (THREE, 0)],
        &[(1, 0, 320 << 10), (0, 0, 64 << 10)],
    );
    assert_eq!(start.list(false), expected);
    assert_eq!(start.list(true), expected);
    // Nothing more once the start is over.
    start.notes.recording.store(false, Relaxed);
    two.read(66 << 10, &mut bytes[..10]).unwrap();
    assert_eq!(start.list(true), expected);
}

#[test]
fn scattered_reads_keep_their_order_across_saves() {
    let old = plan(&[(TWO, 0), (ONE, 0)], &[(1, 0, BLOCK), (0, 0, BLOCK)]);
    let start = Start::new(old, 0, true);
    let one = start.trace(ONE).unwrap();
    let two = start.trace(TWO).unwrap();
    let mut expected = plan(&[(ONE, 0), (TWO, 0)], &[]);
    for i in 0..1024 {
        let at = i << 20;
        let trace = if i % 2 == 0 { &one } else { &two };
        trace.note(at, 1);
        expected
            .stretches
            .push((trace.file, at as u64, at as u64 + BLOCK));
    }
    // This range has left the active set. Record it again without duplicating it in the list.
    one.note(0, 1);
    let mut first = plan(&[(ONE, 0), (TWO, 0)], &expected.stretches);
    first.stretches.push((1, 0, BLOCK));
    let saved = start.list(false);
    two.note((1023 << 20) + BLOCK as usize, 1);
    expected.stretches.last_mut().unwrap().2 += BLOCK;
    assert_eq!(start.list(true), expected);
    assert_eq!(saved, first);
}

#[test]
fn what_an_earlier_start_did_stays_until_it_is_missed_too_often() {
    let folder = Folder::new("older");
    let old = [(THREE, 3), (ONE, 1), (TWO, 0)];
    let stretches = [
        (1, 0, 65536),
        (2, 0, 65536),
        (0, 0, 65536),
        (2, 65536, 131072),
    ];
    let mut mount = folder.mount(plan(&old, &stretches), true);
    let mut bytes = [0; 10];
    mount.open(TWO).unwrap().read(0, &mut bytes).unwrap();
    // The game can still get to all of them.
    assert_eq!(
        mount.start.list(false),
        plan(
            &[(TWO, 0), (THREE, 3), (ONE, 1)],
            &[
                (0, 0, 65536),
                (2, 0, 65536),
                (1, 0, 65536),
                (0, 65536, 131072)
            ]
        )
    );
    // It did not. Of the file that it opened only what it read stays.
    assert_eq!(
        mount.start.list(true),
        plan(&[(TWO, 0), (ONE, 2)], &[(0, 0, 65536), (1, 0, 65536)])
    );
}

#[test]
fn files_are_open_before_the_game_asks() {
    let folder = Folder::new("ahead");
    let list = plan(
        &[(ONE, 0), (r"c:\data\gone", 0), (TWO, 0), (r"c:\..\x", 0)],
        &[(0, 0, 300 << 10), (1, 0, 9), (2, 0, 1 << 40)],
    );
    let mut mount = folder.mount(list, true);
    mount.start.open_ahead(&mount);
    mount.start.read_ahead(&mount);
    assert_eq!(mount.start.kept.count(), 2);
    assert_eq!(mount.start.notes.opened.load(Relaxed), 0);
    // The game gets the file that is open already, with a descriptor of its own.
    let (a, b) = (mount.open(ONE).unwrap(), mount.open(ONE).unwrap());
    assert!(!Arc::ptr_eq(&a.reader(), &b.reader()));
    assert_eq!((a.size, a.modified), (b.size, b.modified));
    let mut bytes = [0; 4];
    b.read(299 << 10, &mut bytes).unwrap();
    assert_eq!(bytes, [7; 4]);
    assert_eq!(mount.start.kept.count(), 2);
}

#[test]
fn a_list_is_read_without_the_game_as_far_as_there_is_room() {
    let folder = Folder::new("alone");
    let each: Vec<_> = (0..10).map(|n| (0, n * 100, (n + 1) * 100)).collect();
    let mut mount = folder.mount(plan(&[(ONE, 0)], &each), false);
    let next = |mount: &Mount| mount.start.read.lock().unwrap().stretch;
    Arc::get_mut(&mut mount.start).unwrap().budget = 450;
    mount.start.read_ahead(&mount);
    // The one after the last finds that there is no more room.
    assert_eq!((next(&mount), mount.start.kept.count()), (6, 1));
    assert!(mount.start.laid.lock().unwrap().is_empty());
    // A game that never ran has no list.
    Start::only_read(&mut mount, &folder.0);
    assert_eq!((next(&mount), mount.start.kept.count()), (0, 0));
}

#[test]
fn those_that_go_ahead_wait_for_the_game() {
    let folder = Folder::new("wait");
    let list = plan(&[(ONE, 0), (TWO, 0)], &[(0, 0, 200), (1, 0, 9), (1, 9, 18)]);
    let mut mount = folder.mount(list, true);
    let start = Arc::get_mut(&mut mount.start).unwrap();
    start.budget = 100;
    std::thread::scope(|s| {
        let ahead = s.spawn(|| mount.start.read_ahead(&mount));
        while mount.start.kept.count() == 0 {
            std::thread::yield_now();
        }
        std::thread::sleep(Duration::from_millis(30));
        assert!(!ahead.is_finished());
        assert_eq!(mount.start.kept.count(), 1);
        mount.start.notes.read.store(100, Relaxed);
        while mount.start.kept.count() == 1 {
            std::thread::yield_now();
        }
        // It ends with the start, wherever it is.
        std::thread::sleep(Duration::from_millis(30));
        assert!(!ahead.is_finished());
        mount.start.notes.recording.store(false, Relaxed);
        ahead.join().unwrap();
    });
}

#[test]
fn libraries_are_whole_in_memory_before_the_game_loads_them() {
    let folder = Folder::new("library");
    let mut list = plan(&[(ONE, 0), (THREE, 0), (r"c:\gone", 0), (TWO, 0)], &[]);
    for file in &mut list.files[1..] {
        file.library = true;
    }
    let mut mount = folder.mount(list, true);
    let digest = |bytes: &[u8]| Some(Sha256::digest(bytes).into());
    // One that the game got to first is not read again.
    let three = mount.open(THREE).unwrap();
    let whole = mount.library(THREE, &three).unwrap();
    assert_eq!((&whole[..], whole.digest), (&[5; 9][..], None));
    mount.start.load_ahead(&mount);
    let start = mount.start.clone();
    let waiting = || start.libraries.waiting.load(Relaxed);
    assert_eq!(waiting(), 70 << 10);
    let two = mount.open(TWO).unwrap();
    let whole = mount.library(TWO, &two).unwrap();
    assert_eq!(whole.digest, digest(&vec![7; 70 << 10]));
    assert_eq!((whole.len(), waiting()), (70 << 10, 0));
    // From the second time on it is read when it is needed.
    assert_eq!(mount.library(TWO, &two).unwrap().digest, None);
    // Only those that ran are read ahead the next time.
    mount.open(ONE).unwrap();
    let next = mount.start.list(true).files;
    let libraries = next.iter().map(|f| (f.name.as_str(), f.library));
    let expected = [(THREE, true), (TWO, true), (ONE, false), (r"c:\gone", true)];
    assert!(libraries.eq(expected), "{next:?}");
}

#[test]
fn a_library_that_changed_in_the_meantime_is_read_again() {
    let folder = Folder::new("changed");
    let mut list = plan(&[(THREE, 0)], &[]);
    list.files[0].library = true;
    let mut mount = folder.mount(list, true);
    mount.start.load_ahead(&mount);
    std::fs::write(folder.0.join("new"), b"different").unwrap();
    std::fs::rename(folder.0.join("new"), folder.0.join("Data/three")).unwrap();
    let three = mount.open(THREE).unwrap();
    let whole = mount.library(THREE, &three).unwrap();
    assert_eq!((&whole[..], whole.digest), (&b"different"[..], None));
}

#[test]
fn the_game_waits_for_a_library_that_is_being_read() {
    let folder = Folder::new("under-way");
    let mut mount = folder.mount(Plan::default(), true);
    let three = mount.open(THREE).unwrap();
    let libraries = &mount.start.libraries;
    let set = |fetch| {
        let mut fetched = libraries.fetched.lock().unwrap();
        fetched.insert(THREE.to_owned(), fetch);
        libraries.done.notify_all();
    };
    set(Fetch::UnderWay);
    std::thread::scope(|s| {
        let game = s.spawn(|| mount.library(THREE, &three).unwrap().to_vec());
        std::thread::sleep(Duration::from_millis(30));
        assert!(!game.is_finished());
        set(Fetch::Ready(three.identity().unwrap(), vec![1; 9].into()));
        assert_eq!(game.join().unwrap(), [1; 9]);
    });
}

#[test]
fn a_kept_file_gives_way_to_the_one_that_replaces_it() {
    let folder = Folder::new("replaced");
    let mut mount = folder.mount(Plan::default(), false);
    let path = folder.0.join("Data/three");
    let mut bytes = [0; 3];
    let old = mount.open(THREE).unwrap();
    std::fs::write(folder.0.join("new"), b"new").unwrap();
    std::fs::rename(folder.0.join("new"), &path).unwrap();
    let new = mount.open(THREE).unwrap();
    assert_eq!((old.size, new.size), (9, 3));
    new.read(0, &mut bytes).unwrap();
    assert_eq!(&bytes, b"new");
    std::fs::remove_file(&path).unwrap();
    let gone = mount.open(THREE).err().unwrap();
    assert_eq!(gone.kind(), io::ErrorKind::NotFound);
    // Another link to the file could change it from elsewhere.
    let one = folder.0.join("Data/one.pak");
    mount.open(ONE).unwrap();
    std::fs::hard_link(&one, folder.0.join("link")).unwrap();
    assert!(mount.open(ONE).is_err());
}

#[test]
fn the_files_used_last_stay_open() {
    let folder = Folder::new("room");
    for n in 0..12 {
        std::fs::write(folder.0.join(format!("{n}")), [n]).unwrap();
    }
    let mut mount = folder.mount(Plan::default(), false);
    Arc::get_mut(&mut mount.start).unwrap().kept = Kept::with_room(8);
    let mut open = |n: u8| {
        let mut byte = [99];
        let file = mount.open(&format!(r"c:\{n}")).unwrap();
        file.read(0, &mut byte).unwrap();
        assert_eq!(byte, [n]);
        mount.start.kept.count()
    };
    for n in 0..8 {
        assert_eq!(open(n), n as usize + 1);
    }
    assert_eq!(open(0), 8);
    // The oldest quarter leaves, which no longer has the first one.
    assert_eq!(open(8), 6);
    assert_eq!(open(0), 6);
    assert_eq!(open(4), 6);
    assert_eq!(open(1), 7);
}

#[test]
fn reopens_share_read_advice_but_keep_positional_reads_and_short_counts() {
    use std::os::unix::fs::FileExt;
    let folder = Folder::new("read-pattern");
    let file = File::create(folder.0.join("large.pak")).unwrap();
    let size = 64 << 20;
    file.set_len(size).unwrap();
    for i in 0..16 {
        file.write_all_at(&[i as u8], i << 20).unwrap();
    }
    file.write_all_at(&[17], size - 1).unwrap();
    drop(file);
    let mut mount = folder.mount(Plan::default(), false);
    Arc::get_mut(&mut mount.start).unwrap().kept = Kept::with_room(4);
    let a = mount.open(r"c:\large.pak").unwrap();
    let b = mount.open(r"c:\large.pak").unwrap();
    for i in 0..16 {
        let input = if i % 2 == 0 { &a } else { &b };
        let mut byte = [99];
        input.read(i << 20, &mut byte).unwrap();
        assert_eq!(byte, [i as u8]);
    }
    assert!(a.advice.random() && b.advice.random());
    let mut tail = [99; 2];
    let n = unsafe { b.most(size as usize - 1, tail.as_mut_ptr(), tail.len()) };
    assert_eq!(n.unwrap(), 1);
    assert_eq!(tail, [17, 99]);
    assert!(!a.advice.reading(&a.file, 0, 256 << 10, false));
    assert!(a.advice.reading(&a.file, 0, 512 << 10, false));
    assert!(!a.advice.reading(&a.file, 0, 512 << 10, true));
    let mut bytes = vec![1; 512 << 10];
    a.read(0, &mut bytes).unwrap();
    assert!(bytes.iter().all(|&x| x == 0));
    assert!(b.advice.random());
    a.read(0, &mut vec![0; (8 << 20) + 1]).unwrap();
    assert!(!b.advice.random());
}
