//! What the app that opens a game still has to do when it starts Black.
//!
//! Signing in to Steam and asking the cloud for newer saves take seconds, and the game
//! needs neither to load. `BLACK_START_BEFORE` names what is not done yet, `steam`,
//! `saves` or both, and the app writes a line on the standard input when it is:
//! `steam PID` and `saves`. Black waits for Steam where it connects to it, and nothing
//! that belongs to the player changes before the saves are the last ones. An app that finds
//! newer ones ends Black, which has not written anything, and opens the game again.
use std::io::{BufRead, BufReader};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Condvar, LazyLock, Mutex};

/// The same as `State::saves`, for the handlers of fatal signals.
static HELD: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
struct State {
    steam: bool,
    saves: bool,
    /// The process of the Steam client, when the app told.
    pid: Option<i32>,
}

#[derive(Default)]
struct Waits {
    left: Mutex<State>,
    done: Condvar,
}

impl Waits {
    fn new(list: &str) -> Self {
        let waits = Self::default();
        let mut left = waits.left.lock().unwrap();
        for name in list.split(',') {
            match name.trim() {
                "steam" => left.steam = true,
                "saves" => left.saves = true,
                _ => {}
            }
        }
        drop(left);
        waits
    }

    fn hear(&self, line: &str) {
        let mut left = self.left.lock().unwrap();
        match line.trim().split_once(' ').unwrap_or((line.trim(), "")) {
            ("steam", pid) => {
                left.steam = false;
                left.pid = pid.parse().ok();
            }
            ("saves", "") => left.saves = false,
            _ => return,
        }
        self.done.notify_all();
    }

    fn listen(&self, input: impl BufRead) {
        for line in input.lines().map_while(Result::ok) {
            self.hear(&line);
            HELD.store(self.left.lock().unwrap().saves, SeqCst);
        }
        // Whoever opened the game is gone. What the player does from here on is
        // worth more than an answer that will not come.
        let mut left = self.left.lock().unwrap();
        (left.steam, left.saves) = (false, false);
        HELD.store(false, SeqCst);
        self.done.notify_all();
    }

    fn until(&self, missing: impl Fn(&State) -> bool) -> Option<i32> {
        let mut left = self.left.lock().unwrap();
        while missing(&left) {
            left = self.done.wait(left).unwrap();
        }
        left.pid
    }
}

static WAITS: LazyLock<Option<&'static Waits>> = LazyLock::new(|| {
    let list = std::env::var("BLACK_START_BEFORE").ok()?;
    let waits: &Waits = Box::leak(Box::new(Waits::new(&list)));
    HELD.store(waits.left.lock().unwrap().saves, SeqCst);
    let thread = std::thread::Builder::new().name("black-waits".into());
    let listen = || waits.listen(BufReader::new(std::io::stdin()));
    thread.spawn(listen).ok()?;
    Some(waits)
});

/// Returns once Steam has signed in, with its process if the app named it.
#[cfg(black_steam)]
pub(super) fn steam() -> Option<i32> {
    WAITS.as_ref()?.until(|left| left.steam)
}

/// Returns once the files on disk are the last saves of the player.
pub(super) fn saves() {
    if let Some(waits) = *WAITS {
        waits.until(|left| left.saves);
    }
}

/// Whether what the game writes still has to wait. Safe in a signal handler.
pub(super) fn held() -> bool {
    HELD.load(SeqCst)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn each_part_waits_for_its_own_line() {
        let waits = Waits::new("steam, saves");
        let saved = AtomicBool::new(false);
        std::thread::scope(|s| {
            let steam = s.spawn(|| waits.until(|left| left.steam));
            s.spawn(|| {
                waits.until(|left| left.saves);
                saved.store(true, SeqCst);
            });
            waits.hear("something else");
            waits.hear("steam 4321");
            assert_eq!(steam.join().unwrap(), Some(4321));
            std::thread::sleep(Duration::from_millis(20));
            assert!(!saved.load(SeqCst));
            waits.hear("saves");
        });
        assert!(saved.load(SeqCst));
        assert_eq!(waits.until(|left| left.steam || left.saves), Some(4321));
    }

    #[test]
    fn only_what_was_named_is_waited_for() {
        assert_eq!(Waits::new("saves").until(|left| left.steam), None);
        assert_eq!(Waits::new("steam").until(|left| left.saves), None);
        assert_eq!(Waits::new("").until(|left| left.steam || left.saves), None);
    }

    #[test]
    fn an_app_that_goes_away_holds_nothing_back() {
        let waits = Waits::new("steam,saves");
        waits.listen(&b"steam 7\n"[..]);
        assert_eq!(waits.until(|left| left.steam || left.saves), Some(7));
        let waits = Waits::new("steam,saves");
        waits.listen(&b""[..]);
        assert_eq!(waits.until(|left| left.steam || left.saves), None);
    }
}
