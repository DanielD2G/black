use super::{Duration, Instant, thread_cpu};

#[derive(Clone, Copy)]
pub(crate) struct Stamp {
    wall: Instant,
    host: std::thread::ThreadId,
    cpu: Option<Duration>,
}

impl Stamp {
    pub(crate) fn now() -> Self {
        Self {
            host: std::thread::current().id(),
            wall: Instant::now(),
            cpu: thread_cpu(),
        }
    }

    // Deferred graphics work can finish on another host thread. The two
    // CLOCK_THREAD_CPUTIME_ID readings then have unrelated origins.
    fn current_cpu(self) -> Option<Duration> {
        (self.host == std::thread::current().id())
            .then_some(self.cpu)
            .flatten()
    }

    pub(crate) fn cpu_elapsed_ns(self) -> Option<u64> {
        thread_cpu()?
            .checked_sub(self.current_cpu()?)?
            .as_nanos()
            .try_into()
            .ok()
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
        if start.host != end.host {
            self.missing_cpu = true;
            return elapsed;
        }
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
struct Display {
    samples: u64,
    graphics_cpu_ns: Option<u64>,
    gpu_wait_ns: Option<u64>,
    dropped: Option<u64>,
}

impl Display {
    fn add(&mut self, cpu: Option<u64>, wait: Option<u64>, dropped: Option<u64>) {
        // One missing measurement makes only that counter unavailable.
        let sum = |total: Option<u64>, delta: Option<u64>| {
            if self.samples == 0 {
                delta
            } else {
                total?.checked_add(delta?)
            }
        };
        self.graphics_cpu_ns = sum(self.graphics_cpu_ns, cpu);
        self.gpu_wait_ns = sum(self.gpu_wait_ns, wait);
        self.dropped = sum(self.dropped, dropped);
        self.samples += 1;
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
    display: Display,
}

#[derive(Default)]
pub(crate) struct Frames<const API: u8> {
    first: Option<Stamp>,
    intervals: Vec<u64>,
    last_display_us: Option<u64>,
    display_intervals: Vec<u64>,
    elapsed_us: u64,
    counters: [u64; 5],
    count: u64,
    period: Period,
    pub(crate) pending: bool,
    pub(crate) force_close: bool,
    deferred: Option<Stamp>,
}

impl<const API: u8> Frames<API> {
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    pub(crate) fn next_count(&self) -> u64 {
        self.count + 1
    }

    pub(super) fn boundary_cpu(&self) -> Option<Duration> {
        self.first.and_then(Stamp::current_cpu)
    }

    pub(crate) fn record(&mut self, elapsed: Duration) {
        self.period.record += elapsed;
    }

    pub(crate) fn translate(&mut self, elapsed: Duration) {
        self.period.jit += elapsed;
    }

    pub(crate) fn execute(&mut self, start: Stamp, commands: usize, draws: usize) {
        self.execute_at(start, Stamp::now(), commands, draws);
    }

    pub(crate) fn execute_at(&mut self, start: Stamp, end: Stamp, commands: usize, draws: usize) {
        self.period.execute.add(start, end);
        self.period.commands += commands as u64;
        self.period.lists += 1;
        self.period.draws += draws as u64;
    }

    pub(crate) fn publish(&mut self, start: Stamp) -> Duration {
        self.publish_at(start, Stamp::now())
    }

    pub(crate) fn publish_at(&mut self, start: Stamp, end: Stamp) -> Duration {
        self.pending = true;
        let elapsed = self.period.publish.add(start, end);
        // Several successful Presents can precede one dispatcher return.
        // Preserve each interval, but close the sampling window only when
        // the corresponding CPU and instruction counters are available.
        if let Some(previous) = self.deferred.replace(end) {
            self.count += 1;
            if let Some(first) = self.first {
                self.period.frames += 1;
                self.interval(previous.wall.duration_since(first.wall));
            } else {
                self.first = Some(previous);
            }
        }
        elapsed
    }

    /// Once per successful guest Present. Feedback may arrive in batches.
    /// Use absolute monotonic presentation times, never queue/ack times.
    pub(crate) fn display(
        &mut self,
        graphics_cpu_ns: Option<u64>,
        gpu_wait_ns: Option<u64>,
        dropped: Option<u64>,
        presented_ns: &[u64],
    ) {
        self.period
            .display
            .add(graphics_cpu_ns, gpu_wait_ns, dropped);
        for &ns in presented_ns {
            let us = ns / 1000;
            if us == 0 || self.last_display_us.is_some_and(|last| us <= last) {
                continue;
            }
            if let Some(last) = self.last_display_us.replace(us) {
                self.display_intervals.push(us - last);
            }
        }
    }

    pub(crate) fn finish(&mut self, counters: [u64; 5], cached: usize, mappings: usize) -> u64 {
        self.close(
            self.deferred.unwrap_or_else(Stamp::now),
            counters,
            cached,
            mappings,
        );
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
        self.deferred = None;
        self.count += 1;
        let force = std::mem::take(&mut self.force_close);
        // Loading before the first successful Present is not part of any frame.
        if let Some(first) = self.first {
            self.period.frames += 1;
            let elapsed = now.wall.duration_since(first.wall);
            self.interval(elapsed);
            if !force
                && self.count - self.period.frames != 1
                && self.period.frames < 120
                && elapsed < Duration::from_secs(2)
            {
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
            let display = &p.display;
            if display.samples == p.frames {
                let us = |ns: Option<u64>| ns.map_or(-1, |n| i128::from(n / 1000));
                eprintln!(
                    "compat display{API} count={} n={} graphics_cpu_us={} gpu_wait_us={} dropped={} us={:?}",
                    self.count,
                    p.frames,
                    us(display.graphics_cpu_ns),
                    us(display.gpu_wait_ns),
                    display.dropped.map_or(-1, i128::from),
                    self.display_intervals
                );
            }
            self.intervals.clear();
            self.elapsed_us = 0;
        }
        self.display_intervals.clear();
        self.first = Some(now);
        self.counters = counters;
        self.period = Period::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_handoff_keeps_wall_time_but_cannot_subtract_thread_clocks() {
        let start = Stamp {
            cpu: Some(Duration::ZERO),
            ..Stamp::now()
        };
        let end = Stamp {
            host: std::thread::spawn(|| std::thread::current().id())
                .join()
                .unwrap(),
            wall: start.wall + Duration::from_millis(1),
            cpu: Some(Duration::from_secs(17)),
        };
        let mut cost = Cost::default();
        assert_eq!(cost.add(start, end), Duration::from_millis(1));
        assert_eq!(cost.wall, Duration::from_millis(1));
        assert_eq!(cost.cpu_us(), -1);
        assert_eq!(end.current_cpu(), None);
    }

    #[test]
    fn a_single_flight_keeps_each_present_interval() {
        let mut frames = Frames::<12>::default();
        let stamp = Stamp::now();
        let end = |ms| Stamp {
            wall: stamp.wall + Duration::from_millis(ms),
            cpu: None,
            ..stamp
        };
        frames.publish_at(stamp, end(1));
        frames.finish([0; 5], 0, 0);
        frames.publish_at(end(2), end(4));
        frames.finish([1; 5], 0, 0);
        for ms in [7, 17, 20] {
            frames.publish_at(end(ms - 1), end(ms));
        }
        frames.finish([2; 5], 0, 0);
        assert_eq!(frames.count, 5);
        assert_eq!(frames.period.frames, 3);
        assert_eq!(frames.intervals, [3000, 10000, 3000]);
        assert_eq!(frames.period.publish.wall, Duration::from_millis(3));
    }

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
                ..begin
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

    #[test]
    fn display_feedback_uses_presentation_time_across_guest_windows() {
        let mut f = Frames::<12>::default();
        let now = Stamp::now();
        f.display(Some(100), Some(200), Some(1), &[1_000_000, 2_000_000]);
        f.close(now, [0; 5], 0, 0);
        assert!(f.display_intervals.is_empty());
        assert_eq!(f.period.display.samples, 0);
        f.display(Some(300), Some(0), Some(0), &[10_333_900]);
        assert_eq!(f.display_intervals, [8333]);
        f.close(now, [0; 5], 0, 0);
        f.display(Some(600), None, Some(1), &[]);
        f.close(now, [0; 5], 0, 0);
        f.display(
            Some(600),
            Some(0),
            Some(0),
            &[0, 10_333_900, 1_000_000, 18_667_100, 35_333_700],
        );
        assert_eq!(f.display_intervals, [8334, 16666]);
        assert_eq!(f.period.display.samples, 2);
        assert_eq!(f.period.display.graphics_cpu_ns, Some(1200));
        assert_eq!(f.period.display.gpu_wait_ns, None);
        assert_eq!(f.period.display.dropped, Some(1));
        assert_eq!(Stamp { cpu: None, ..now }.cpu_elapsed_ns(), None);
    }
}
