//! Sample only at dispatcher boundaries. Linked jumps don't pay for counters.
//! A flight may traverse several regions, so a match is a layout hint only.
//! Even a stale or misleading hint must preserve every architectural exit.
use super::{Emit, ExitKind};
use crate::hash::Numbers;

const SAMPLES: u16 = 32;
/// As many as fit 65536 buckets. One more would double the table.
const BLOCKS: usize = 65536 / 8 * 7;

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
        // Tier one saw every turn of a loop. A flight only shows where it left.
        if let Some(taken) = crate::arm::branches::taken(pc) {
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

enum Sample {
    Watching {
        visits: u16,
        // (branch IP, destination of the side exit, observations)
        edges: Box<[(u64, u64, u16)]>,
    },
    Promoted(Option<(u64, u64)>),
}

#[derive(Default)]
pub(in crate::jit2) struct Profile {
    samples: Numbers<u64, Sample>,
    entry: Option<u64>,
}

impl Profile {
    pub(in crate::jit2) fn snapshot(&self, ip: u64) -> Prediction {
        match self.samples.get(&ip) {
            Some(Sample::Promoted(edge)) => Prediction {
                promoted: true,
                edge: *edge,
            },
            _ => Prediction::default(),
        }
    }

    pub(in crate::jit2) fn record(&mut self, ip: u64, e: &Emit) {
        if self.snapshot(ip).hot() || self.samples.len() >= BLOCKS {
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
        let mut edges = Vec::new();
        // Preserve complete loops, including register diamonds lowered to CSEL.
        let closed = e
            .exits
            .last()
            .is_some_and(|x| x.kind == ExitKind::Direct(ip));
        if !closed {
            // The exit of a Jcc is a branch on it, or behind the last one.
            let side = |x: &super::super::Exit| {
                e.tail != 0 && x.word >= e.tail || e.words[x.word] & 0x7c000000 != 0x14000000
            };
            for exit in &e.exits {
                if let ExitKind::Direct(to) = exit.kind
                    && side(exit)
                    && e.exits.iter().filter(|x| x.kind == exit.kind).count() == 1
                {
                    edges.push((exit.ip, to, 0));
                }
            }
        }
        if !edges.is_empty()
            || matches!(
                e.exits.last().map(|x| x.kind),
                Some(ExitKind::Call {
                    target: Some(_),
                    ..
                })
            )
        {
            self.samples.insert(
                ip,
                Sample::Watching {
                    visits: 0,
                    edges: edges.into_boxed_slice(),
                },
            );
        }
    }

    pub(in crate::jit2) fn enter(&mut self, ip: u64) -> bool {
        self.entry = None;
        let Some(s) = self.samples.get_mut(&ip) else {
            return false;
        };
        let Sample::Watching { visits, edges } = s else {
            return false;
        };
        if *visits < SAMPLES {
            self.entry = Some(ip);
            return false;
        }
        let edge = edges
            .iter()
            .find(|(_, _, n)| *n >= 3 * SAMPLES / 4)
            .map(|&(pc, to, _)| (pc, to));
        *s = Sample::Promoted(edge);
        true
    }

    pub(in crate::jit2) fn leave(&mut self, next: u64, ok: bool) {
        if let Some(ip) = self.entry.take()
            && ok
            && let Some(Sample::Watching { visits, edges }) = self.samples.get_mut(&ip)
        {
            *visits += 1;
            if let Some(edge) = edges.iter_mut().find(|e| e.1 == next) {
                edge.2 += 1;
            }
        }
    }
}

#[test]
fn retained_branch_sample_size() {
    use super::super::ExitKind;
    let mut profile = Profile::default();
    let mut e = Emit {
        words: vec![0x54000000],
        ..Emit::default()
    };
    e.exits.push(super::super::Exit {
        word: 0,
        kind: ExitKind::Direct(3),
        completed: 1,
        ip: 2,
    });
    profile.record(1, &e);
    for _ in 0..SAMPLES {
        assert!(!profile.enter(1));
        profile.leave(3, true);
    }
    assert!(profile.enter(1));
    assert_eq!(profile.snapshot(1).edge(), Some((2, 3)));
    assert!(!profile.enter(1));
    assert!(size_of::<Sample>() <= 32, "{}", size_of::<Sample>());
}

#[test]
fn watching_keeps_only_the_recorded_exits() {
    let mut profile = Profile::default();
    let mut e = Emit {
        words: vec![0x54000000],
        ..Emit::default()
    };
    e.exits.push(super::super::Exit {
        word: 0,
        kind: ExitKind::Direct(3),
        completed: 1,
        ip: 2,
    });
    profile.record(1, &e);
    let Sample::Watching { edges, .. } = &profile.samples[&1] else {
        panic!()
    };
    assert_eq!(std::mem::size_of_val(edges), 16);
    assert_eq!(edges.len(), 1);
}

#[test]
fn the_samples_fill_their_table_and_stop() {
    let mut profile = Profile::default();
    let mut e = Emit::default();
    e.exit(
        ExitKind::Call {
            target: Some(1),
            ret: 2,
        },
        None,
    );
    for ip in 8..70_000 {
        profile.record(ip, &e);
    }
    assert_eq!(profile.samples.len(), BLOCKS);
    assert_eq!(profile.samples.capacity(), BLOCKS);
}
