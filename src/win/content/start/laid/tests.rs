use super::super::tests::{Folder, plan};
use super::*;

const LONG: &str = r"c:\data\long.pak";
const SIZE: usize = 2 * PART + 70_001;

/// A file whose bytes tell where they are.
fn bytes(seed: u32) -> Vec<u8> {
    let words = (0..SIZE as u32).step_by(4);
    let mut all: Vec<u8> = words
        .flat_map(|at| (at ^ seed).wrapping_mul(0x9e37_79b1).to_le_bytes())
        .collect();
    all.truncate(SIZE);
    all
}

/// A game folder with that file, and what its list has of it.
fn game(name: &str, stretches: &[(u32, u64, u64)]) -> (Folder, Mount, Vec<u8>) {
    let folder = Folder::new(&format!("laid-{name}"));
    let all = bytes(1);
    std::fs::write(folder.0.join("Data/long.pak"), &all).unwrap();
    let mount = folder.mount(plan(&[(LONG, 0)], stretches), true);
    (folder, mount, all)
}

fn count(entry: &Entry) -> usize {
    entry.laid.as_ref().unwrap().count.load(Relaxed)
}

fn read(entry: &Entry, from: usize, len: usize) -> Vec<u8> {
    let mut out = vec![0; len];
    entry.read(from, &mut out).unwrap();
    out
}

#[test]
fn a_game_finds_what_it_reads_in_place() {
    let whole = SIZE.next_multiple_of(64 << 10) as u64;
    let (_folder, mut mount, all) = game("laid", &[(0, 0, whole)]);
    // Open before anything lies ready, as when the game is first.
    let early = mount.open(LONG).unwrap();
    assert_eq!(count(&early), 0);
    mount.start.read_ahead(&mount);
    let sizes = || mount.start.pile.sizes();
    // The end is too small to be worth it.
    assert_eq!((sizes(), count(&early)), (vec![PART; 2], 2));
    for (n, at) in (0..SIZE).step_by(100_000).enumerate() {
        let len = 100_000.min(SIZE - at);
        assert!(read(&early, at, len) == all[at..at + len], "{at}");
        let left = 2 - (at + len) / PART;
        assert_eq!(count(&early), left, "after {n} reads");
    }
    // Both wait for a thread that has the time to give them back.
    assert_eq!(sizes().len(), 2);
    mount.start.pile.clear();
    assert_eq!(sizes().len(), 0);
    assert!(read(&early, 5, 9) == all[5..14]);
}

#[test]
fn a_read_that_only_begins_in_place_is_whole_all_the_same() {
    let from = PART as u64 / 2;
    let (_folder, mut mount, all) = game("part", &[(0, from, from + (1 << 20))]);
    mount.start.read_ahead(&mount);
    let long = mount.open(LONG).unwrap();
    assert_eq!(count(&long), 1);
    let from = from as usize;
    let end = from + (1 << 20);
    for (at, len) in [(from - 10, 20), (end - 10, 20), (end, 5), (SIZE - 3, 3)] {
        assert!(read(&long, at, len) == all[at..at + len], "{at}");
    }
    let mut out = [9; 20];
    let got = unsafe { long.most(SIZE - 7, out.as_mut_ptr(), 20) }.unwrap();
    assert_eq!(
        (got, &out[..7], &out[7..]),
        (7, &all[SIZE - 7..], &[9; 13][..])
    );
    assert!(long.read(SIZE - 7, &mut out).is_err());
    // Those who want no copy get all of it or nothing.
    let laid = long.laid().unwrap();
    assert!(laid.whole(from - 1, 9).is_none() && laid.whole(end - 1, 2).is_none());
    assert!(laid.whole(from + 7, 0).is_none());
    let ready = laid.whole(from + 7, 9).unwrap();
    // It outlives its place in the pile.
    mount.start.pile.clear();
    assert_eq!((&ready[..], count(&long)), (&all[from + 7..from + 16], 0));
}

#[test]
fn a_file_that_replaces_another_shows_its_own_bytes() {
    let (folder, mut mount, all) = game("swapped", &[(0, 0, 1 << 20)]);
    let old = mount.open(LONG).unwrap();
    mount.start.read_ahead(&mount);
    let new = bytes(2);
    std::fs::write(folder.0.join("new"), &new).unwrap();
    std::fs::rename(folder.0.join("new"), folder.0.join("Data/long.pak")).unwrap();
    let now = mount.open(LONG).unwrap();
    assert_eq!((count(&old), count(&now)), (1, 0));
    assert!(read(&old, 9, 99) == all[9..108]);
    assert!(read(&now, 9, 99) == new[9..108]);
}

#[test]
fn old_parts_make_room_and_a_game_that_is_past_them_gets_none() {
    let size = 512 << 10;
    let each: Vec<_> = (0..8).map(|n| (0, n * size, (n + 1) * size)).collect();
    let (_folder, mut mount, all) = game("room", &each);
    let start = Arc::get_mut(&mut mount.start).unwrap();
    // The first two are behind the game already.
    start.notes.read.store(2 * size, Relaxed);
    start.budget = 2 * size;
    let long = mount.open(LONG).unwrap();
    std::thread::scope(|s| {
        let ahead = s.spawn(|| mount.start.read_ahead(&mount));
        while mount.start.read.lock().unwrap().bytes < 5 * size {
            std::thread::yield_now();
        }
        mount.start.notes.read.store(8 * size, Relaxed);
        ahead.join().unwrap();
    });
    let sizes = mount.start.pile.sizes();
    assert!(sizes.len() <= 3 && sizes.iter().all(|&s| s == size as usize));
    assert_eq!(count(&long), sizes.len());
    assert!(read(&long, 0, 5 << 20) == all[..5 << 20]);
}

#[test]
fn threads_read_the_right_bytes_while_parts_come_and_go() {
    let (_folder, mut mount, all) = game("busy", &[]);
    let laid = Arc::new(Laid::new(mount.open(LONG).unwrap().identity().unwrap()));
    let mut long = mount.open(LONG).unwrap();
    long.laid = Some(laid.clone());
    let pile = Pile::default();
    let over = AtomicBool::new(false);
    std::thread::scope(|s| {
        for seed in 1..4usize {
            let (long, all, over) = (&long, &all, &over);
            s.spawn(move || {
                let mut n = seed;
                while !over.load(Relaxed) {
                    n = n.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(seed);
                    let (at, len) = ((n >> 20) % SIZE, (n >> 50) % 9000);
                    let len = len.min(SIZE - at);
                    assert!(read(long, at, len) == all[at..at + len], "{at} {len}");
                }
            });
        }
        for n in 0..600usize {
            let from = n * 7 % 32 * (1 << 20);
            let part = Part::lay(&long.file, from, 1 << 20).unwrap();
            pile.add(&laid, part, (n % 9) << 20);
        }
        pile.clear();
        over.store(true, Relaxed);
    });
    assert_eq!(laid.count.load(Relaxed), 0);
}
