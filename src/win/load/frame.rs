use super::{Duration, Instant, thread_cpu};

#[derive(Clone, Copy)]
pub(crate) struct Stamp {
    wall: Instant,
    cpu: Option<Duration>,
}

impl Stamp {
    pub(crate) fn now() -> Self {
        Self {
            wall: Instant::now(),
            cpu: thread_cpu(),
        }
    }
}

#[derive(Default)]
pub(in crate::win) struct Cost {
    wall: Duration,
    cpu: Duration,
    missing_cpu: bool,
}

impl Cost {
    pub(in crate::win) fn add(&mut self, start: Stamp, end: Stamp) -> Duration {
        let elapsed = end.wall.duration_since(start.wall);
        self.wall += elapsed;
        match end.cpu.zip(start.cpu).and_then(|(e, s)| e.checked_sub(s)) {
            Some(span) => self.cpu += span,
            None => self.missing_cpu = true,
        }
        elapsed
    }

    pub(in crate::win) fn cpu_us(&self) -> i128 {
        if self.missing_cpu {
            -1
        } else {
            self.cpu.as_micros() as i128
        }
    }
}

#[derive(Default)]
struct Period {
    frames: u64,
    lists: u64,
    draws: u64,
    commands: u64,
    record: Duration,
    execute: Cost,
    publish: Cost,
    jit: Duration,
}

#[derive(Default)]
pub(crate) struct Frames<const API: u8> {
    first: Option<Stamp>,
    intervals: Vec<u64>,
    elapsed_us: u64,
    counters: [u64; 5],
    count: u64,
    period: Period,
    pub(crate) pending: bool,
}

impl<const API: u8> Frames<API> {
    pub(super) fn boundary_cpu(&self) -> Option<Duration> {
        self.first.and_then(|stamp| stamp.cpu)
    }

    pub(crate) fn record(&mut self, elapsed: Duration) {
        self.period.record += elapsed;
    }

    pub(crate) fn translate(&mut self, elapsed: Duration) {
        self.period.jit += elapsed;
    }

    pub(crate) fn execute(&mut self, start: Stamp, commands: usize, draws: usize) {
        self.period.execute.add(start, Stamp::now());
        self.period.commands += commands as u64;
        self.period.lists += 1;
        self.period.draws += draws as u64;
    }

    pub(crate) fn publish(&mut self, start: Stamp) -> Duration {
        self.pending = true;
        self.period.publish.add(start, Stamp::now())
    }

    pub(crate) fn finish(&mut self, counters: [u64; 5], cached: usize, mappings: usize) -> u64 {
        self.close(Stamp::now(), counters, cached, mappings);
        if self.period.frames == 0 {
            self.count
        } else {
            0
        }
    }

    fn interval(&mut self, elapsed: Duration) {
        let us = elapsed.as_micros() as u64;
        self.intervals.push(us.saturating_sub(self.elapsed_us));
        self.elapsed_us = us;
    }

    fn close(&mut self, now: Stamp, counters: [u64; 5], cached: usize, mappings: usize) {
        self.pending = false;
        self.count += 1;
        // Loading before the first successful Present is not part of any frame.
        if let Some(first) = self.first {
            self.period.frames += 1;
            let elapsed = now.wall.duration_since(first.wall);
            self.interval(elapsed);
            if self.count != 2 && self.period.frames < 120 && elapsed < Duration::from_secs(2) {
                return;
            }
            let mut total = Cost::default();
            total.add(first, now);
            let [steps, blocks, host, imports, compiled] =
                std::array::from_fn(|i| counters[i].saturating_sub(self.counters[i]));
            let p = &self.period;
            if API == 11 {
                eprintln!(
                    "compat frame11 count={} n={} wall_us={} cpu_us={} steps={steps} blocks={blocks} host={host} imports={imports} compiled={compiled} cached={cached} mappings={mappings} jit_us={} publish_us={} publish_cpu_us={}",
                    self.count,
                    p.frames,
                    total.wall.as_micros(),
                    total.cpu_us(),
                    p.jit.as_micros(),
                    p.publish.wall.as_micros(),
                    p.publish.cpu_us()
                );
            } else {
                eprintln!(
                    "compat frame12 count={} n={} wall_us={} cpu_us={} steps={steps} blocks={blocks} host={host} imports={imports} compiled={compiled} cached={cached} mappings={mappings} jit_us={} lists={} commands={} draws={} record_us={} execute_us={} execute_cpu_us={} publish_us={} publish_cpu_us={}",
                    self.count,
                    p.frames,
                    total.wall.as_micros(),
                    total.cpu_us(),
                    p.jit.as_micros(),
                    p.lists,
                    p.commands,
                    p.draws,
                    p.record.as_micros(),
                    p.execute.wall.as_micros(),
                    p.execute.cpu_us(),
                    p.publish.wall.as_micros(),
                    p.publish.cpu_us()
                );
            }
            eprintln!(
                "compat pacing{API} count={} us={:?}",
                self.count, self.intervals
            );
            self.intervals.clear();
            self.elapsed_us = 0;
        }
        self.first = Some(now);
        self.counters = counters;
        self.period = Period::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pacing_preserves_fractional_frame_cost_across_a_window() {
        let mut f = Frames::<11>::default();
        for ns in [16_666_900, 33_333_800, 56_000_500] {
            f.interval(Duration::from_nanos(ns));
        }
        assert_eq!(f.intervals, [16666, 16667, 22667]);
        assert_eq!(f.intervals.iter().sum::<u64>(), 56000);
    }

    #[test]
    fn d3d11_reports_complete_periods_separately_from_d3d12() {
        let mut load = super::super::Load::new();
        let f = &mut load.frame11;
        let stamp = Stamp::now();
        f.publish(stamp);
        assert_eq!(f.finish([1; 5], 1, 1), 1);
        assert_eq!(f.finish([2; 5], 1, 1), 2);
        for frame in 3..122 {
            f.close(stamp, [frame; 5], 1, 1);
        }
        assert_eq!(f.period.frames, 119);
        assert_eq!(f.intervals.len(), 119);
        assert_eq!(f.counters, [2; 5]);
        f.close(stamp, [122; 5], 1, 1);
        assert_eq!(f.period.frames, 0);
        assert!(f.intervals.is_empty());
        assert_eq!(f.elapsed_us, 0);
        assert_eq!(f.counters, [122; 5]);
        assert_eq!(load.frame12.count, 0);
    }

    #[test]
    fn first_present_and_window_boundaries_reset_frame_costs() {
        let mut load = super::super::Load::new();
        let f = &mut load.frame12;
        let now = Stamp::now();
        f.record(Duration::from_millis(80));
        f.execute(now, 8, 1);
        f.publish(now);
        assert!(f.pending);
        assert_eq!(f.finish([10; 5], 1, 1), 1);
        assert!(!f.pending);
        assert_eq!(f.period.commands, 0);
        assert_eq!(f.period.record, Duration::ZERO);
        let begin = f.first.unwrap();
        f.close(begin, [20; 5], 2, 2);
        f.execute(begin, 5, 2);
        f.translate(Duration::from_millis(3));
        f.publish(begin);
        f.close(begin, [30; 5], 3, 3);
        assert_eq!(f.period.jit, Duration::from_millis(3));
        assert_eq!((f.period.frames, f.period.lists, f.period.draws), (1, 1, 2));
        assert_eq!(f.counters, [20; 5]);
        f.close(
            Stamp {
                wall: begin.wall + Duration::from_secs(2),
                cpu: None,
            },
            [80; 5],
            1,
            4,
        );
        assert_eq!(f.period.frames, 0);
        assert_eq!(f.counters, [80; 5]);
        let mut missing = Cost::default();
        missing.add(Stamp { cpu: None, ..begin }, begin);
        assert_eq!(missing.cpu_us(), -1);
    }
}
