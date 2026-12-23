//! Sample only at dispatcher boundaries. Linked jumps don't pay for counters.
//! A flight may traverse several regions, so a match is a layout hint only.
//! Even a stale or misleading hint must preserve every architectural exit.
use super::{Emit, ExitKind};
use std::collections::HashMap;

const SAMPLES: u16 = 32;

#[cfg(test)]
thread_local! {
    /// Replaces every prediction by a coin toss, so tests reach the layouts
    /// which otherwise need a particular run of samples.
    #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
    pub(in crate::jit2) static SHUFFLE: std::cell::Cell<Option<u64>> =
        const { std::cell::Cell::new(None) };
}

#[cfg(test)]
fn toss(pc: u64) -> Option<bool> {
    let seed = SHUFFLE.get()?;
    Some((pc ^ seed).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 63 != 0)
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Prediction {
    promoted: bool,
    edge: Option<(u64, u64)>,
}

impl Prediction {
    pub(crate) fn taken(&self, pc: u64, target: u64) -> bool {
        #[cfg(test)]
        if let Some(taken) = toss(pc) {
            return taken;
        }
        if let Some((branch, successor)) = self.edge
            && branch == pc
        {
            return successor == target;
        }
        target <= pc
    }

    pub(crate) fn edge(&self) -> Option<(u64, u64)> {
        self.edge
    }

    pub(crate) fn hot(&self) -> bool {
        #[cfg(test)]
        if let Some(hot) = toss(0) {
            return hot;
        }
        self.promoted
    }
}

#[derive(Default)]
struct Sample {
    visits: u16,
    // (branch IP, destination of the side exit, observations)
    edges: Vec<(u64, u64, u16)>,
    prediction: Prediction,
}

#[derive(Default)]
pub(in crate::jit2) struct Profile {
    samples: HashMap<u64, Sample>,
    entry: Option<u64>,
}

impl Profile {
    pub(in crate::jit2) fn snapshot(&self, ip: u64) -> Prediction {
        self.samples
            .get(&ip)
            .map(|s| s.prediction)
            .unwrap_or_default()
    }

    pub(in crate::jit2) fn record(&mut self, ip: u64, e: &Emit) {
        if self.snapshot(ip).hot() || self.samples.len() >= 65536 {
            return;
        }
        // A linked self-call can reach the base case after many frames.
        // Sampling that exit as the first branch would split the recursive
        // path and discard the linker's page-local descent loop.
        if e.unbounded
            && matches!(
                e.exits.last().map(|x| x.kind),
                Some(ExitKind::Call { target: Some(to), .. }) if to == ip
            )
        {
            return;
        }
        let mut sample = Sample::default();
        // Preserve complete loops, including register diamonds lowered to CSEL.
        let closed = e
            .exits
            .last()
            .is_some_and(|x| x.kind == ExitKind::Direct(ip));
        if !closed {
            for exit in &e.exits {
                if let ExitKind::Direct(to) = exit.kind
                    && e.words[exit.word] & 0xff000010 == 0x54000000
                    && e.exits.iter().filter(|x| x.kind == exit.kind).count() == 1
                {
                    sample.edges.push((exit.ip, to, 0));
                }
            }
        }
        if !sample.edges.is_empty()
            || matches!(
                e.exits.last().map(|x| x.kind),
                Some(ExitKind::Call {
                    target: Some(_),
                    ..
                })
            )
        {
            self.samples.insert(ip, sample);
        }
    }

    pub(in crate::jit2) fn enter(&mut self, ip: u64) -> bool {
        self.entry = None;
        let Some(s) = self.samples.get_mut(&ip) else {
            return false;
        };
        if s.prediction.hot() {
            return false;
        }
        if s.visits < SAMPLES {
            self.entry = Some(ip);
            return false;
        }
        s.prediction.promoted = true;
        s.prediction.edge = s
            .edges
            .iter()
            .find(|(_, _, n)| *n >= 3 * SAMPLES / 4)
            .map(|&(pc, to, _)| (pc, to));
        s.edges = Vec::new();
        true
    }

    pub(in crate::jit2) fn leave(&mut self, next: u64, ok: bool) {
        if let Some(ip) = self.entry.take()
            && ok
            && let Some(s) = self.samples.get_mut(&ip)
        {
            s.visits += 1;
            if let Some(edge) = s.edges.iter_mut().find(|e| e.1 == next) {
                edge.2 += 1;
            }
        }
    }
}
