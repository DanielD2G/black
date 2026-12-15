use super::{Duration, SLOTS};

pub(super) struct Threads {
    last: Option<Duration>,
    ns: [u64; SLOTS],
    valid: bool,
}

impl Threads {
    pub(super) fn new() -> Self {
        Self {
            last: None,
            ns: [0; SLOTS],
            valid: false,
        }
    }

    pub(super) fn charge(&mut self, tid: u32, now: Option<Duration>) {
        let before = std::mem::replace(&mut self.last, now);
        let Some(delta) = now
            .zip(before)
            .and_then(|(end, start)| end.checked_sub(start))
        else {
            self.valid = false;
            return;
        };
        let index = if tid < SLOTS as u32 { tid as usize } else { 0 };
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
                .skip(1)
                .filter(|&(_, ns)| *ns != 0)
                .collect();
            top.sort_unstable_by_key(|&(tid, n)| (std::cmp::Reverse(*n), tid));
            let mut line = format!("compat cpu{api} count={count} ns={total}");
            for (id, ns) in top.into_iter().take(8) {
                use std::fmt::Write;
                write!(line, " t{id}={ns}").unwrap();
            }
            eprintln!("{line}");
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
        assert_eq!(threads.ns, [0; SLOTS]);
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
        assert_eq!((threads.ns[0], threads.ns[5], threads.ns[64]), (5, 20, 45));
        threads.close(11, 2, 5, at(190));
        assert!(threads.valid);
        assert_eq!(threads.ns, [0; SLOTS]);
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
