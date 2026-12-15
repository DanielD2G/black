#[cfg(test)]
mod tests;
use super::*;
use crate::native::parallel::{Batch, Lane};
use std::sync::OnceLock;

const QUANTUM: u64 = 512 * SLICE;

#[derive(Default)]
pub(super) struct Parallel {
    disabled: bool,
    retry: u64,
    batch: Batch,
}

fn capacity() -> usize {
    static N: OnceLock<usize> = OnceLock::new();
    *N.get_or_init(|| std::thread::available_parallelism().map_or(1, |n| n.get().min(8)))
}

impl Vm<'_> {
    pub(crate) fn disable_parallel(&mut self) {
        self.scheduler.parallel.disabled = true;
    }

    pub(crate) fn report_parallel(&self) {
        let p = &self.scheduler.parallel.batch;
        if p.committed + p.rejected != 0 {
            println!(
                "parallel_batches={} parallel_blocks={} parallel_peak={} parallel_rejected={} parallel_cpu_ns={} parallel_wall_ns={}",
                p.committed, p.blocks, p.peak, p.rejected, p.cpu_ns, p.wall_ns
            );
        }
    }

    pub(in crate::vm) fn parallel_slices(&mut self, limit: u64) {
        let s = &mut self.scheduler;
        if s.queue.len() <= s.blocked
            || s.parallel.disabled
            || self.blocks < s.parallel.retry
            || !self.chain
            || self.split_stores
            || self.trace
            || self.api_trace
            || self.profile.is_some()
            || self.recent.is_some()
            || self.benchmark.is_some()
            || !s.pools.armed.is_empty()
            || self.sys.wave_playing()
            || self.sys.waiting_audio()
            || self.sys.load.is_some()
        {
            return;
        }
        #[cfg(any(target_os = "android", black_mac_vulkan, test))]
        if self.samples.next != u64::MAX || self.samples.next_exit != u64::MAX {
            return;
        }
        let Some(block) = self.cache.get(&self.ip) else {
            return;
        };
        let mut lanes = vec![Lane {
            ip: self.ip,
            cpu: &mut self.cpu,
            block,
        }];
        for ctx in &mut s.queue {
            if ctx.suspended != 0 {
                continue;
            }
            if let Some(wait) = &ctx.wait {
                if !wait.passive() {
                    return;
                }
                continue;
            }
            if ctx.new || lanes.len() >= capacity() {
                return;
            }
            let Some(block) = self.cache.get(&ctx.ip) else {
                return;
            };
            lanes.push(Lane {
                ip: ctx.ip,
                cpu: &mut ctx.cpu,
                block,
            });
        }
        let count = lanes.len() as u64;
        let ceiling = QUANTUM.min(limit.saturating_sub(self.blocks) / count);
        if count < 2 || ceiling < SLICE {
            return;
        }
        // Commit only complete round-robin cycles. Early exits and faults replay
        // in original order, before any guest write or wait can become observable.
        let rejected = s.parallel.batch.rejected;
        let Some(budget) = s
            .parallel
            .batch
            .run(&self.image, &mut lanes, SLICE, ceiling)
        else {
            if s.parallel.batch.rejected != rejected {
                s.parallel.retry = self.blocks.saturating_add(count * ceiling);
            }
            return;
        };
        self.blocks += count * budget;
        self.returns += count;
        self.steps += lanes.iter().map(|l| l.cpu.steps).sum::<u64>();
        self.cpu.steps = self.steps;
    }
}
