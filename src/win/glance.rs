//! Answers that every guest thread can read by itself. Programs ask for them in
//! each frame, and the dispatcher would have to stop them to answer.
use super::*;
use crate::vm::fast::jit::uptime_ns;
use std::sync::{
    Mutex, PoisonError, RwLock,
    atomic::{AtomicBool, Ordering},
};

/// How long an answer about the world outside of the program holds. Neither a
/// controller nor the state of a network is worth asking for more often.
const LASTS: u64 = 100_000_000;
/// Of each question, one answer per set of arguments.
const KEPT: usize = 8;
/// Programs have few windows. With more than this nobody looks at them here.
const WINDOWS: usize = 16;

/// A question whose answer holds for a while.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ask {
    Current,
    Budget,
    Controllers,
    Relay,
    Identity,
    Messages,
    Awake,
}

const ASKS: usize = 7;

impl Ask {
    pub(crate) fn parse(name: &str) -> Option<Self> {
        let (dll, op) = name.split_once('!')?;
        Some(match op {
            "IsCurrent" if dll == "dxgi.dll" => Self::Current,
            "QueryVideoMemoryInfo" if dll == "dxgi.dll" => Self::Budget,
            "Valve.SteamController008.3" => Self::Controllers,
            "Valve.SteamNetworkingUtils004.1" => Self::Relay,
            "Valve.SteamNetworkingSockets012.23" => Self::Identity,
            "Valve.SteamNetworkingSockets012.27" => Self::Messages,
            "SetThreadExecutionState" if dll == "kernel32.dll" => Self::Awake,
            _ => return None,
        })
    }

    /// The call, before it changes the registers.
    pub(crate) fn about(self, cpu: &Cpu) -> Asked {
        Asked(self, self.key(cpu), [cpu.gpr[2], cpu.gpr[9]])
    }

    /// What the answer depends on.
    fn key(self, cpu: &Cpu) -> [u64; 3] {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let word = |v: u64| u64::from(v as u32);
        match self {
            Self::Current => [a, 0, 0],
            Self::Budget => [a, word(b), word(c)],
            Self::Controllers | Self::Relay | Self::Identity => [a, u64::from(b == 0), 0],
            Self::Messages => [a, word(b), word(d)],
            Self::Awake => [word(a), u64::from(cpu.fast.tid), 0],
        }
    }

    /// Where the rest of the answer goes and how long it is.
    fn output(self, cpu: &Cpu, value: u64) -> (u64, usize) {
        let [b, d] = [cpu.gpr[2], cpu.gpr[9]];
        match self {
            Self::Budget => (d, 32),
            Self::Controllers => (b, 8 * (value as u32).min(16) as usize),
            Self::Relay if b != 0 => (b, 4 * 4 + 256),
            Self::Identity if b != 0 => (b, 4 + 256),
            _ => (0, 0),
        }
    }

    /// Whether asking once more would give the same again.
    fn repeats(self, key: [u64; 3], value: u64) -> bool {
        const CONTINUOUS: u64 = 1 << 31;
        match self {
            Self::Budget | Self::Messages => value == 0,
            Self::Awake => key[0] & CONTINUOUS != 0 && value == key[0],
            _ => true,
        }
    }
}

struct Answer {
    key: [u64; 3],
    value: u64,
    out: Vec<u8>,
    until: u64,
}

/// A call as it began, to remember what it answered.
pub(crate) struct Asked(Ask, [u64; 3], [u64; 2]);

/// What a thread can say about a window by itself.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Pane {
    pub(super) hwnd: u64,
    pub(crate) outline: [i32; 4],
    /// The size of what it shows.
    pub(crate) size: Option<[i32; 2]>,
    pub(super) style: u32,
    pub(super) extended: u32,
    pub(super) data: u64,
}

impl Pane {
    /// The words of GetWindowLong that are the same number for everybody.
    pub(crate) fn word(&self, index: i32) -> Option<u64> {
        Some(match index {
            -16 => self.style.into(),
            -20 => self.extended.into(),
            -21 => self.data,
            _ => return None,
        })
    }
}

/// The windows and the pointer, as they were when a thread last left the
/// dispatcher. Only the dispatcher changes them.
#[derive(Clone, Default, PartialEq)]
pub(super) struct Desk {
    pub(super) windows: Vec<Pane>,
    pub(super) point: [i32; 2],
}

#[derive(Default)]
pub(crate) struct Glance {
    answers: [Mutex<Vec<Answer>>; ASKS],
    desk: RwLock<Option<Desk>>,
    steam: AtomicBool,
}

impl Glance {
    /// Remembers what the dispatcher has just answered.
    pub(crate) fn learn(&self, Asked(ask, key, [b, d]): Asked, value: u64, image: &Image) {
        let mut call = Cpu::default();
        (call.gpr[2], call.gpr[9]) = (b, d);
        let (at, len) = ask.output(&call, value);
        let out = if len == 0 {
            Some(Vec::new())
        } else {
            image
                .offset(at, len)
                .ok()
                .map(|p| image.mem[p..p + len].to_vec())
        };
        let mut known = self.answers(ask);
        let now = uptime_ns();
        known.retain(|a| a.key != key && a.until > now);
        if let Some(out) = out.filter(|_| ask.repeats(key, value) && known.len() < KEPT) {
            known.push(Answer {
                key,
                value,
                out,
                until: now + LASTS,
            });
        }
    }

    pub(super) fn forget(&self, ask: Ask) {
        self.answers(ask).clear();
    }

    fn answers(&self, ask: Ask) -> std::sync::MutexGuard<'_, Vec<Answer>> {
        (self.answers[ask as usize].lock()).unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn recall(&self, ask: Ask, cpu: &mut Cpu) -> Option<()> {
        let key = ask.key(cpu);
        let known = self.answers[ask as usize].try_lock().ok()?;
        let answer = (known.iter()).find(|a| a.key == key && a.until > uptime_ns())?;
        if !answer.out.is_empty() {
            let (at, _) = ask.output(cpu, answer.value);
            let to = cpu.fast.write(at, answer.out.len())?;
            // The span was checked against the pinned guest mapping.
            unsafe { std::ptr::copy_nonoverlapping(answer.out.as_ptr(), to, answer.out.len()) };
        }
        cpu.gpr[0] = answer.value;
        Some(())
    }

    pub(crate) fn steam(&self) -> bool {
        self.steam.load(Ordering::Relaxed)
    }

    pub(crate) fn window(&self, hwnd: u64) -> Option<Pane> {
        let desk = self.desk.read().ok()?;
        (desk.as_ref()?.windows.iter())
            .find(|w| w.hwnd == hwnd)
            .copied()
    }

    pub(crate) fn point(&self) -> Option<[i32; 2]> {
        Some(self.desk.read().ok()?.as_ref()?.point)
    }

    fn show(&self, windows: &windows::Windows) {
        let seen = self.desk.read().unwrap_or_else(PoisonError::into_inner);
        if windows.shown_in(seen.as_ref()) {
            return;
        }
        drop(seen);
        let desk = windows.desk(WINDOWS);
        *self.desk.write().unwrap_or_else(PoisonError::into_inner) = desk;
    }
}

impl System {
    /// Lets the threads see what the dispatcher left behind.
    pub(crate) fn show_glance(&self) {
        self.glance.show(&self.windows);
        #[cfg(target_os = "android")]
        self.glance
            .steam
            .store(self.steam_ready(), Ordering::Relaxed);
    }
}

/// The date of a file time, of Windows' own clock in UTC.
pub(crate) fn date(ticks: u64) -> Option<[u16; 8]> {
    time::system_time(ticks)
}

pub(crate) fn ticks(date: &[u8; 16]) -> Option<u64> {
    file_time(date)
}

/// The same moment on the clock on the wall.
pub(crate) fn local(date: &[u8; 16]) -> Option<[u16; 8]> {
    let ticks = file_time(date)?;
    time::local(
        (ticks / 10_000_000) as i64 - 11_644_473_600,
        (ticks / 10_000 % 1000) as u16,
    )
}

pub(crate) fn metric(index: u32) -> u64 {
    windows::metric(index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm::fast::Context;

    fn ready(image: &Image) -> Cpu {
        Cpu {
            fast: Context::view(image),
            ..Cpu::default()
        }
    }

    #[test]
    fn an_answer_serves_the_same_question_for_a_while() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let glance = Glance::default();
        let [from, to] = [image.stack - 256, image.stack - 128];
        let mut cpu = ready(&image);
        (cpu.gpr[1], cpu.gpr[8], cpu.gpr[9]) = (7, 0xffff_ffff_0000_0001, from);
        for i in 0..4 {
            image.put64(from + 8 * i, 10 + i).unwrap();
        }
        assert_eq!(glance.recall(Ask::Budget, &mut cpu), None);
        let asked = Ask::Budget.about(&cpu);
        glance.learn(asked, 0, &image);
        (cpu.gpr[0], cpu.gpr[8], cpu.gpr[9]) = (5, 1, to);
        assert_eq!(glance.recall(Ask::Budget, &mut cpu), Some(()));
        assert_eq!((cpu.gpr[0], image.read64(to + 24)), (0, Ok(13)));
        // Neither another adapter nor an unwritable place has an answer.
        cpu.gpr[9] = 8;
        assert_eq!(glance.recall(Ask::Budget, &mut cpu), None);
        (cpu.gpr[1], cpu.gpr[9]) = (8, to);
        assert_eq!(glance.recall(Ask::Budget, &mut cpu), None);
        cpu.gpr[1] = 7;
        glance.forget(Ask::Budget);
        assert_eq!(glance.recall(Ask::Budget, &mut cpu), None);
    }

    #[test]
    fn an_answer_that_would_change_is_not_kept() {
        let image = crate::tests::vm(&[0xc3]).image;
        let glance = Glance::default();
        let mut cpu = ready(&image);
        let mut ask = |name: &str, first: u64, value: u64| {
            cpu.gpr[1] = first;
            let asked = Ask::parse(name).unwrap().about(&cpu);
            glance.learn(asked, value, &image);
            glance.recall(Ask::parse(name).unwrap(), &mut cpu)
        };
        let awake = "kernel32.dll!SetThreadExecutionState";
        assert_eq!(ask(awake, 0x8000_0003, 0x8000_0000), None);
        assert_eq!(ask(awake, 0x8000_0003, 0x8000_0003), Some(()));
        assert_eq!(ask(awake, 3, 0x8000_0003), None);
        assert_eq!(ask("dxgi.dll!QueryVideoMemoryInfo", 1, 0x8007_0057), None);
        assert_eq!(ask("dxgi.dll!IsCurrent", 1, 1), Some(()));
    }

    #[test]
    fn the_windows_show_again_once_they_changed() {
        let mut sys = System::new(&crate::tests::vm(&[0xc3]).image);
        sys.show_glance();
        assert_eq!(sys.glance.point(), Some([0, 0]));
        assert!(sys.glance.window(1).is_none());
        sys.windows.move_cursor([5, 6]);
        sys.show_glance();
        assert_eq!(sys.glance.point(), Some([5, 6]));
    }
}
