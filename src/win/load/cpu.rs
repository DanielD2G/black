use super::{Duration, SLOTS};
use std::{
    collections::HashMap,
    thread::{self, ThreadId},
};

pub(super) struct Threads {
    primary: ThreadId,
    last: Option<Duration>,
    workers: HashMap<ThreadId, Option<Duration>>,
    ns: Vec<u64>,
    valid: bool,
}

impl Threads {
    pub(super) fn new() -> Self {
        Self {
            primary: thread::current().id(),
            last: None,
            workers: HashMap::new(),
            ns: vec![0; SLOTS],
            valid: false,
        }
    }

    pub(super) fn charge(&mut self, tid: u32, now: Option<Duration>) {
        self.charge_host(thread::current().id(), tid, now);
    }

    fn charge_host(&mut self, host: ThreadId, tid: u32, now: Option<Duration>) {
        // In cooperative mode a single host clock follows the outgoing
        // guest. Parallel workers must never subtract another host's clock.
        let before = if host == self.primary {
            std::mem::replace(&mut self.last, now)
        } else if let Some(previous) = self.workers.insert(host, now) {
            previous
        } else {
            // No sample preceding this worker's first scheduling boundary.
            self.valid &= now.is_some();
            return;
        };
        let Some(delta) = now
            .zip(before)
            .and_then(|(end, start)| end.checked_sub(start))
        else {
            self.valid = false;
            return;
        };
        let index = tid as usize;
        if index >= self.ns.len() {
            self.ns.resize(index + 1, 0);
        }
        self.ns[index] += delta.as_nanos() as u64;
    }

    pub(super) fn close(&mut self, api: u8, count: u64, tid: u32, now: Option<Duration>) {
        self.charge(tid, now);
        if self.valid && count > 1 {
            let total = self.ns.iter().sum::<u64>();
            let mut top: Vec<_> = self
                .ns
                .iter()
                .enumerate()
                .filter(|&(_, ns)| *ns != 0)
                .collect();
            top.sort_unstable_by_key(|&(tid, n)| (std::cmp::Reverse(*n), tid));
            let mut line = format!("compat cpu{api} count={count} ns={total}");
            if !self.workers.is_empty() {
                use std::fmt::Write;
                write!(line, " hosts={}", self.workers.len() + 1).unwrap();
            }
            for (id, ns) in top.iter().take(8) {
                use std::fmt::Write;
                write!(line, " t{id}={ns}").unwrap();
            }
            eprintln!("{line}");
            // Keep individual lines bounded for logcat on many-thread workloads.
            for part in top.chunks(16) {
                use std::fmt::Write;
                let mut line = format!("compat cpu_ns{api} count={count}");
                for (id, ns) in part {
                    write!(line, " t{id}={ns}").unwrap();
                }
                eprintln!("{line}");
            }
        }
        self.ns.fill(0);
        self.valid = now.is_some();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_uses_only_the_selected_frame_boundary_for_cpu_slices() {
        let mut load = super::super::Load::new();
        load.threads = Some(Box::new(Threads::new()));
        let first = load.frame11.finish([0; 5], 0, 0);
        load.close_cpu(11, first, 1);
        assert_eq!(
            load.threads.as_ref().unwrap().last,
            load.frame11.boundary_cpu()
        );
        load.close_cpu(12, 1, 1);
        let threads = load.threads.as_ref().unwrap();
        assert_eq!(threads.last, None);
        assert!(!threads.valid);
        assert!(threads.ns.iter().all(|&v| v == 0));
    }

    #[test]
    fn parallel_workers_charge_only_their_own_clock_deltas() {
        let mut threads = Threads::new();
        let worker = thread::spawn(|| thread::current().id()).join().unwrap();
        let at = |n| Some(Duration::from_nanos(n));
        threads.close(12, 1, 1, at(1000));
        threads.charge_host(worker, 77, at(1));
        threads.charge(1, at(1020));
        threads.charge_host(worker, 77, at(61));
        assert!(threads.valid);
        assert_eq!((threads.ns[1], threads.ns[77]), (20, 60));
        threads.close(12, 2, 1, at(1030));
        threads.charge_host(worker, 77, at(78));
        assert_eq!(threads.ns[77], 17);
    }

    #[test]
    fn cpu_slices_split_at_frames_and_recover_after_clock_failure() {
        let mut threads = Threads::new();
        let at = |n| Some(Duration::from_nanos(n));
        threads.charge(5, at(100));
        threads.close(11, 1, 5, at(110));
        threads.charge(5, at(130));
        threads.charge(64, at(175));
        threads.charge(65, at(180));
        assert_eq!((threads.ns[65], threads.ns[5], threads.ns[64]), (5, 20, 45));
        threads.close(11, 2, 5, at(190));
        assert!(threads.valid);
        assert!(threads.ns.iter().all(|&v| v == 0));
        threads.charge(5, at(195));
        assert_eq!(threads.ns[5], 5);
        threads.charge(5, None);
        threads.charge(5, at(210));
        assert!(!threads.valid);
        threads.close(11, 3, 5, at(215));
        assert!(threads.valid);
        threads.charge(5, at(200));
        assert!(!threads.valid);
    }
}
