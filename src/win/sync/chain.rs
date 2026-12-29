//! Waking a thread takes the kernel longer than a small job lasts, and the one
//! that signals pays for it. So while there are many signals, threads with small
//! jobs are left in a list, and whoever passes by rouses them: a thread that has
//! just been roused, the next one that signals, or one that is about to sleep.
//! Who is granted what, and in which order, is decided before and does not
//! depend on any of this.
use super::directed::Wake;
use std::collections::VecDeque;
use std::sync::{
    Arc, LazyLock, Mutex, MutexGuard, PoisonError,
    atomic::{AtomicU64, AtomicUsize, Ordering::*},
};
use std::time::{Duration, Instant};

/// BLACK_WAKE_CHAIN=0 has the one that signals rouse every thread by itself.
static SHARED: LazyLock<bool> =
    LazyLock::new(|| std::env::var_os("BLACK_WAKE_CHAIN").is_none_or(|v| v != "0"));

pub(super) fn shared() -> bool {
    *SHARED && crate::trial::on(crate::trial::CHAIN)
}

/// A thread that was awake for less than this between two waits has small jobs.
/// Others can do them in the time that it takes to start.
pub(super) const SMALL: Duration = Duration::from_micros(30);

/// The one that signals leaves nobody before this many threads were roused in
/// this time. A handful of jobs starts as early as it can, and yet waking never
/// takes more than about a fifth of the time.
const FEW: usize = 4;
const OFTEN: Duration = span(200);

/// Nobody counts on a thread that has not started by then.
const LATE: Duration = span(50);

/// The clock decides nothing in the tests.
const fn span(us: u64) -> Duration {
    Duration::from_micros(if cfg!(test) { us << 20 } else { us })
}

/// Threads that the one who signalled roused, and those that another roused
/// after its own wait. Then those that were awake already, and those that were
/// left for a moment.
static WOKEN: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

pub(crate) fn woken() -> [u64; 4] {
    std::array::from_fn(|i| WOKEN[i].load(Relaxed))
}

fn count(what: usize) {
    WOKEN[what].fetch_add(1, Relaxed);
}

#[derive(Default)]
struct List {
    asleep: VecDeque<Arc<Wake>>,
    /// Threads that look here once more before they go on: those that rouse
    /// others, and those that were roused. No thread may stay in the list
    /// without one of them.
    looking: usize,
    /// Those of them that are rousing somebody.
    rousing: usize,
    /// When the last ones were roused, the latest first.
    recent: [Option<Instant>; FEW],
}

#[derive(Default)]
pub(super) struct Crowd {
    left: AtomicUsize,
    list: Mutex<List>,
}

impl Crowd {
    fn list(&self) -> MutexGuard<'_, List> {
        self.list.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Brings back threads whose waits are decided, and says so for all of them first.
    pub(super) fn wake(&self, mut decided: VecDeque<Arc<Wake>>, all: bool) {
        decided.retain(|wake| wake.announce());
        if all || !shared() {
            for wake in decided {
                count(if wake.rouse() { 0 } else { 2 });
            }
            return;
        }
        if decided.is_empty() {
            return;
        }
        let mut list = self.list();
        let now = Instant::now();
        let before = |at: Option<Instant>, span| at.is_none_or(|at| now.duration_since(at) >= span);
        let [last, .., first] = list.recent;
        if list.looking == 0 || before(last, LATE) || before(first, OFTEN) {
            list.asleep.append(&mut decided);
            list.looking += 1;
            return self.empty(list, false);
        }
        // The others may be here and gone before this one is done.
        list.looking += 1;
        for wake in decided {
            // Another thread has just been roused. It may do the next small job
            // too, or rouse this one by then. The one that signals goes on.
            if wake.brief() {
                list.asleep.push_back(wake);
                self.left.store(list.asleep.len(), Release);
                count(3);
            } else {
                list = self.rouse(list, wake, false);
            }
        }
        if list.looking == 1 {
            return self.empty(list, false);
        }
        list.looking -= 1;
    }

    fn rouse<'a>(
        &'a self,
        mut list: MutexGuard<'a, List>,
        wake: Arc<Wake>,
        roused: bool,
    ) -> MutexGuard<'a, List> {
        list.looking += 1;
        list.recent.rotate_right(1);
        list.recent[0] = Some(Instant::now());
        wake.expect(true);
        drop(list);
        let asleep = wake.rouse();
        count(if asleep { roused.into() } else { 2 });
        list = self.list();
        // One that was awake may have looked here for the last time before.
        if !asleep && wake.expect(false) {
            list.looking -= 1;
        }
        list
    }

    /// Rouses whoever is left. A thread that was itself roused goes on with its
    /// job if somebody else is at it.
    fn empty<'a>(&'a self, mut list: MutexGuard<'a, List>, roused: bool) {
        list.rousing += 1;
        while !(roused && list.rousing > 1)
            && let Some(wake) = list.asleep.pop_front()
        {
            self.left.store(list.asleep.len(), Release);
            list = self.rouse(list, wake, roused);
        }
        list.rousing -= 1;
        list.looking -= 1;
    }

    /// For a thread whose wait is over.
    pub(super) fn arrive(&self, wake: &Wake) {
        if wake.expect(false) {
            self.empty(self.list(), true);
        }
    }

    /// What a thread does before it sleeps or leaves the flight. Whoever it
    /// counted on may take long to start.
    #[inline]
    pub(super) fn help(&self) {
        if self.left.load(Acquire) != 0 {
            let mut list = self.list();
            list.looking += 1;
            self.empty(list, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::directed::{Index, Registration, Subscription};
    use super::super::{atomic::interrupt, parker::PARKED};
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicU32};

    const CV: u64 = 0x1000;

    /// A thread that waits for the condition and has not gone to sleep yet.
    fn waiter<'a>(
        index: &Index,
        word: &'a AtomicU32,
        brief: bool,
    ) -> (Registration<'a>, Subscription) {
        let wait = Registration::new(word, false, None).brief(brief);
        let queue = Subscription::condition(index, CV, None, Some(&wait));
        (wait, queue)
    }

    fn sleeper<'a>(
        index: &Index,
        word: &'a AtomicU32,
        brief: bool,
    ) -> (Registration<'a>, Subscription) {
        let waiter = waiter(index, word, brief);
        assert!(waiter.0.arm());
        waiter
    }

    fn signal(index: &Index) {
        assert!(index.wake_condition(CV, false, true));
    }

    /// As if many threads had been roused until now.
    fn busy() -> Index {
        let index = Index::default();
        index.crowd().list().recent = [Some(Instant::now()); FEW];
        index
    }

    fn asleep<const N: usize>(words: &[AtomicU32; N]) -> [bool; N] {
        words.each_ref().map(|w| w.load(Acquire) == PARKED)
    }

    #[test]
    fn threads_are_left_to_another_that_is_on_its_way() {
        let index = busy();
        let words: [AtomicU32; 5] = Default::default();
        let waits = words.each_ref().map(|word| sleeper(&index, word, true));
        (0..3).for_each(|_| signal(&index));
        assert_eq!(asleep(&words), [false, true, true, true, true]);
        waits[0].0.arrive(&index);
        assert_eq!(asleep(&words), [false, false, false, true, true]);
        signal(&index);
        assert_eq!(asleep(&words), [false, false, false, true, true]);
        for wait in &waits[1..4] {
            wait.0.arrive(&index);
            assert_eq!(asleep(&words), [false, false, false, false, true]);
        }
        // Nobody is on its way any more.
        assert_eq!(index.crowd().list().looking, 0);
        signal(&index);
        assert_eq!(asleep(&words), [false; 5]);
    }

    #[test]
    fn the_first_few_are_roused_at_once() {
        let index = Index::default();
        let words: [AtomicU32; FEW + 3] = Default::default();
        let _waits = words.each_ref().map(|word| sleeper(&index, word, true));
        let left = |n: usize| std::array::from_fn(|i| i >= n);
        for n in 1..=FEW {
            signal(&index);
            assert_eq!(asleep(&words), left(n));
        }
        signal(&index);
        assert_eq!(asleep(&words), left(FEW));
        // And again after a while without so many.
        index.crowd().list().recent[FEW - 1] = Instant::now().checked_sub(OFTEN);
        signal(&index);
        assert_eq!(asleep(&words), left(FEW + 2));
    }

    #[test]
    fn whoever_sleeps_or_leaves_rouses_those_it_left() {
        let index = busy();
        let words: [AtomicU32; 4] = Default::default();
        let _waits = words.each_ref().map(|word| sleeper(&index, word, true));
        signal(&index);
        signal(&index);
        assert_eq!(asleep(&words), [false, true, true, true]);
        // The first may not run for long, and the producer waits for the second.
        let own = AtomicU32::new(0);
        let wait = Registration::new(&own, false, Some(Instant::now()));
        let active = AtomicUsize::new(9);
        assert_eq!(wait.condition(&index, &mut 0, &active, false), Some(false));
        assert_eq!(asleep(&words), [false, false, true, true]);
        signal(&index);
        assert_eq!(asleep(&words), [false, false, true, true]);
        index.help();
        assert_eq!(asleep(&words), [false, false, false, true]);
    }

    #[test]
    fn a_32_bit_thread_that_gives_up_its_turn_rouses_those_it_left() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut sys = crate::win::System::new(&image);
        sys.sync.index = busy();
        let mut cpu = crate::native::Cpu {
            concurrent: 1,
            ..Default::default()
        };
        let mut threads = crate::vm::fast::Threads::default();
        threads.prepare(&mut cpu, &mut sys, &mut image);
        let index = &sys.sync.index;
        let words: [AtomicU32; 2] = Default::default();
        let _waits = words.each_ref().map(|word| sleeper(index, word, true));
        signal(index);
        signal(index);
        assert_eq!(asleep(&words), [false, true]);
        assert_eq!(crate::wow::switch(&mut cpu), 0);
        assert_eq!(asleep(&words), [false; 2]);
    }

    #[test]
    fn a_thread_with_a_long_job_or_after_a_late_one_is_not_left() {
        let index = busy();
        let words: [AtomicU32; 5] = Default::default();
        let mut brief = [true, true, false, true, true].into_iter();
        let _waits = (words.each_ref()).map(|w| sleeper(&index, w, brief.next().unwrap()));
        (0..3).for_each(|_| signal(&index));
        assert_eq!(asleep(&words), [false, true, false, true, true]);
        let late = Instant::now().checked_sub(LATE).unwrap();
        index.crowd().list().recent = [Some(late); FEW];
        signal(&index);
        assert_eq!(asleep(&words), [false, false, false, false, true]);
    }

    #[test]
    fn a_roused_thread_goes_on_if_somebody_else_is_rousing() {
        let index = busy();
        let words: [AtomicU32; 3] = Default::default();
        let mut brief = [true, false, true].into_iter();
        let waits = (words.each_ref()).map(|w| sleeper(&index, w, brief.next().unwrap()));
        (0..3).for_each(|_| signal(&index));
        assert_eq!(asleep(&words), [false, false, true]);
        index.crowd().list().rousing += 1;
        waits[0].0.arrive(&index);
        assert_eq!(asleep(&words), [false, false, true]);
        index.crowd().list().rousing -= 1;
        waits[1].0.arrive(&index);
        assert_eq!(asleep(&words), [false; 3]);
    }

    #[test]
    fn a_broadcast_leaves_nobody() {
        let index = busy();
        let words: [AtomicU32; 5] = Default::default();
        let waits = words.each_ref().map(|word| sleeper(&index, word, true));
        signal(&index);
        assert!(index.wake_condition(CV, true, true));
        assert_eq!(asleep(&words), [false; 5]);
        waits.iter().for_each(|wait| wait.0.arrive(&index));
        assert_eq!(index.crowd().list().looking, 0);
    }

    #[test]
    fn nobody_is_left_to_a_thread_that_needed_no_rousing() {
        for expired in [false, true] {
            let index = busy();
            let words: [AtomicU32; 3] = Default::default();
            let first = sleeper(&index, &words[0], true);
            // This one still looks for its signal, or its limit is over.
            let until = expired.then(Instant::now);
            let awake = Registration::new(&words[1], false, until);
            let _queue = Subscription::condition(&index, CV, until, Some(&awake));
            let last = sleeper(&index, &words[2], true);
            signal(&index);
            std::thread::scope(|scope| {
                let held = awake.wake.hold();
                let other = scope.spawn(|| signal(&index));
                while index.crowd().list().looking < 2 {
                    std::thread::yield_now();
                }
                // While that one is roused, the first comes here and goes.
                first.0.arrive(&index);
                if !expired {
                    signal(&index);
                }
                drop(held);
                other.join().unwrap();
            });
            assert_eq!(asleep(&words), [false; 3], "expired: {expired}");
            last.0.arrive(&index);
            assert_eq!(index.crowd().list().looking, 0);
        }
    }

    #[test]
    fn a_later_sleep_is_not_taken_for_the_wait() {
        let index = busy();
        let words: [AtomicU32; 3] = Default::default();
        let first = sleeper(&index, &words[0], true);
        let second = waiter(&index, &words[1], true);
        let _third = sleeper(&index, &words[2], true);
        std::thread::scope(|scope| {
            // This one looks for so long that its signals find it awake.
            let active = AtomicUsize::new(9);
            let index = &index;
            let second = &second.0;
            let looks =
                scope.spawn(move || second.condition(index, &mut 1_000_000_000, &active, false));
            std::thread::sleep(Duration::from_millis(20));
            signal(index);
            signal(index);
            assert_eq!(looks.join().unwrap(), Some(true));
        });
        // Now it sleeps for something else, before its turn in the list.
        words[1].store(PARKED, Release);
        first.0.arrive(&index);
        assert_eq!(asleep(&words), [false, true, true]);
        assert_eq!(index.crowd().list().looking, 0);
        signal(&index);
        assert_eq!(asleep(&words), [false, true, false]);
    }

    #[test]
    fn no_wake_is_lost_among_signals_broadcasts_limits_and_stops() {
        let index = Index::default();
        let words: [AtomicU32; 6] = Default::default();
        let (stop, active) = (AtomicBool::new(false), AtomicUsize::new(100));
        let (returned, ended) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let next = |x: &mut u64| {
            *x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            *x >> 33
        };
        let end = Instant::now() + Duration::from_millis(400);
        let producer = |mut x: u64| {
            while Instant::now() < end {
                let n = next(&mut x);
                index.wake_condition(CV, n % 16 == 0, true);
                match n >> 8 & 63 {
                    0 => {
                        index.help();
                        std::thread::sleep(Duration::from_micros(200));
                    }
                    1 => interrupt(&words[n as usize >> 16 & 3]),
                    _ => (),
                }
            }
            index.help();
        };
        let ended = std::thread::scope(|scope| {
            for (word, seed) in words.iter().zip(1..) {
                let (index, stop, active) = (&index, &stop, &active);
                let (returned, ended) = (&returned, &ended);
                scope.spawn(move || {
                    let mut x = seed;
                    while !stop.load(Acquire) {
                        let limit = Duration::from_micros(20 + next(&mut x) % 300);
                        let until = (next(&mut x) % 3 == 0).then(|| Instant::now() + limit);
                        let brief = next(&mut x) % 4 != 0;
                        let wait = Registration::new(word, false, until).brief(brief);
                        let queue = Subscription::condition(index, CV, until, Some(&wait));
                        if wait.condition(index, &mut 0, active, false).is_none() {
                            word.store(0, Release);
                        }
                        drop((wait, queue));
                        returned.fetch_add(1, Relaxed);
                    }
                    ended.fetch_add(1, Release);
                });
            }
            let other = scope.spawn(|| producer(98));
            producer(99);
            other.join().unwrap();
            stop.store(true, Release);
            // Whoever still sleeps after this was forgotten.
            for _ in 0..500 {
                index.wake_condition(CV, true, true);
                std::thread::sleep(Duration::from_millis(1));
                if ended.load(Acquire) == words.len() {
                    break;
                }
            }
            let count = ended.load(Acquire);
            words.iter().for_each(interrupt);
            count
        });
        assert_eq!(ended, words.len());
        assert!(returned.load(Relaxed) > 100);
        let list = index.crowd().list();
        assert_eq!((list.asleep.len(), list.looking, list.rousing), (0, 0, 0));
    }
}
