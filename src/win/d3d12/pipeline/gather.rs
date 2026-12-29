//! Games often stop drawing on an image to render an effect elsewhere, and then
//! come back to composite it. A tiler writes the first image out and reads it
//! back every time. When nothing drawn so far reads the effect's image, render
//! the effect first, and the draws around it share one pass.
use super::*;

/// What a command does, as far as its order matters here.
#[derive(Clone, Copy, PartialEq)]
enum Step<K> {
    /// A draw that changes nothing but one color image and maybe its depth.
    Draw(K, Option<Depth<K>>),
    Clear(K),
    Transition(K),
    /// A draw on this image whose place in the list is fixed.
    Fixed(K),
    /// Anything else whose place is fixed.
    Fence,
}

#[derive(Clone, Copy, PartialEq)]
struct Depth<K> {
    image: K,
    written: bool,
}

/// Consecutive commands on one color image and at most one depth.
#[derive(Clone, Copy)]
struct Span<K> {
    target: K,
    depth: Option<Depth<K>>,
    start: usize,
    end: usize,
    drawn: bool,
    /// Its draws start on an empty image, so they need a pass of their own.
    cleared: bool,
    /// The image changed state after it was drawn, so others may read it.
    open: bool,
    /// Draws that cannot move precede it in the same pass.
    joined: bool,
}

/// The second range has to run before the first.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Swap {
    start: usize,
    middle: usize,
    end: usize,
}

struct Planner<K> {
    spans: Vec<Span<K>>,
    fixed: Option<K>,
}

impl<K: Copy + PartialEq> Planner<K> {
    fn new() -> Self {
        Self {
            spans: Vec::new(),
            fixed: None,
        }
    }

    /// Takes the command at `at` and returns the exchange it completes, which
    /// must happen before the next one. `reads` tells if any draw in a range
    /// may read an image.
    fn push(
        &mut self,
        at: usize,
        step: Step<K>,
        reads: impl Fn(Range<usize>, K) -> bool,
    ) -> Option<Swap> {
        let (key, depth) = match step {
            Step::Draw(key, depth) => (key, depth),
            Step::Clear(key) | Step::Transition(key) => (key, None),
            Step::Fixed(_) | Step::Fence => {
                self.spans.clear();
                self.fixed = match step {
                    Step::Fixed(key) => Some(key),
                    _ => None,
                };
                return None;
            }
        };
        let other = |old: Option<Depth<K>>| {
            old.zip(depth)
                .is_some_and(|(old, new)| old.image != new.image)
        };
        if self
            .spans
            .last()
            .is_none_or(|span| span.target != key || other(span.depth))
        {
            self.spans.push(Span {
                target: key,
                depth: None,
                start: at,
                end: at,
                drawn: false,
                cleared: false,
                open: false,
                joined: self.fixed.take() == Some(key),
            });
        }
        let span = self.spans.last_mut().unwrap();
        span.end = at + 1;
        span.open |= span.drawn && matches!(step, Step::Transition(_));
        span.cleared |= !span.drawn && matches!(step, Step::Clear(_));
        if let Some(depth) = depth {
            span.depth.get_or_insert(depth).written |= depth.written;
        }
        if span.drawn || !matches!(step, Step::Draw(..)) {
            return None;
        }
        span.drawn = true;
        let &[.., a, b, c] = &*self.spans else {
            return None;
        };
        // The scene can go on after the effect, in one pass.
        let resumes = a.target == c.target && a.drawn && !a.joined && !c.cleared && !other(a.depth);
        if !resumes || a.open || !b.drawn || b.target == a.target {
            return None;
        }
        let conflict = match (a.depth, b.depth) {
            (Some(a), Some(b)) if a.image == b.image => a.written || b.written,
            _ => false,
        };
        let scene = || a.start..a.end;
        if conflict
            || reads(scene(), b.target)
            || b.depth
                .is_some_and(|d| d.written && reads(scene(), d.image))
        {
            return None;
        }
        // The spans touch each other. A fence would have dropped them.
        let first = a.start + (b.end - b.start);
        let depth = match (a.depth, c.depth) {
            (Some(a), Some(c)) => Some(Depth {
                written: a.written || c.written,
                ..a
            }),
            (a, c) => a.or(c),
        };
        self.spans.truncate(self.spans.len() - 3);
        self.spans.extend([
            Span {
                start: a.start,
                end: first,
                ..b
            },
            Span {
                start: first,
                end: c.end,
                depth,
                cleared: a.cleared,
                ..c
            },
        ]);
        Some(Swap {
            start: a.start,
            middle: a.end,
            end: b.end,
        })
    }
}

fn step(command: &Command) -> Step<surfaces::Reference> {
    use surfaces::Action;
    let Command::Surface(op) = command else {
        return Step::Fence;
    };
    match &op.action {
        Action::Draw(call) if call.movable(op.key) => {
            let written = call.state.graphics().is_none_or(|p| p.writes_depth());
            let depth = call.state.depth.map(|view| Depth {
                image: view.key,
                written,
            });
            Step::Draw(op.key, depth)
        }
        Action::Draw(_) => Step::Fixed(op.key),
        Action::Clear(..) => Step::Clear(op.key),
        Action::Transition(..) | Action::Settle(..) => Step::Transition(op.key),
        _ => Step::Fence,
    }
}

impl Call {
    // Only its own color image and its depth depend on this draw.
    fn movable(&self, key: surfaces::Reference) -> bool {
        let state = &self.state;
        matches!(state.target, Some(Output::Surface(target, _, _, 1)) if target == key)
            && self.instances.is_none()
            && matches!(self.args, Draws::Direct(_))
            && state.extras.is_empty()
            && state.pass.is_none()
            && state.depth.is_none_or(|view| view.layers == 1)
            && state
                .graphics()
                .and_then(|program| program.native.as_ref())
                .is_some_and(|native| {
                    let mut slots = native.pipeline.slots().iter();
                    slots.all(|b| !matches!(b.kind, 1 | 4) && b.count != u32::MAX)
                })
    }

    fn reads(&self, image: u64, roots: &roots::Roots, guest: &dyn guest::Guest) -> bool {
        let native = self.state.graphics().and_then(|p| p.native.as_ref());
        let Some(slots) = native.map(|native| native.pipeline.slots()) else {
            return true;
        };
        let Some(tables) = &self.tables else {
            return !slots.is_empty();
        };
        let mut found = false;
        let walked = tables.spirv_bindings(roots, guest, slots, false, None, |_, _, source| {
            if let roots::SpirvResource::Descriptor(d) = source
                && matches!(d[0], 1 | 2)
            {
                found |= u64::from(d[2]) | u64::from(d[3]) << 32 == image;
            }
            Ok(false)
        });
        found || walked.is_err()
    }
}

/// What a list needs to go back to the order that the guest recorded.
#[derive(Default)]
pub(in crate::win::d3d12) struct Moves(Vec<Swap>);

impl Moves {
    /// The guest may submit the list again with other descriptors, so the next
    /// time has to start from its own order.
    pub(in crate::win::d3d12) fn undo(self, commands: &mut [Command]) {
        for Swap { start, middle, end } in self.0.into_iter().rev() {
            commands[start..end].rotate_right(middle - start);
            for command in &mut commands[middle..end] {
                if let Command::Surface(surfaces::Operation { action, .. }) = command
                    && let surfaces::Action::Settle(before, after) = *action
                {
                    *action = surfaces::Action::Transition(before, after);
                }
            }
        }
    }
}

/// Reorders a closed list. Every image keeps the order of its own commands, and
/// no draw reads an image in another state than before.
pub(in crate::win::d3d12) fn gather(
    commands: &mut [Command],
    surfaces: &surfaces::Surfaces,
    roots: &roots::Roots,
    guest: &dyn guest::Guest,
) -> Moves {
    let mut moves = Moves::default();
    static ENABLED: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        std::env::var_os("BLACK_GATHER_PASSES12").is_none_or(|v| v != "0")
    });
    if !*ENABLED {
        return moves;
    }
    let mut planner = Planner::new();
    for at in 0..commands.len() {
        let list = &*commands;
        let swap = planner.push(at, step(&list[at]), |range, image| {
            // Views of an array may name its slices by another handle.
            if surfaces
                .get(&image.handle)
                .is_none_or(|s| s.desc[7] != 1 | 1 << 16)
            {
                return true;
            }
            let mut last = std::ptr::null();
            list[range].iter().filter_map(pass::draw).any(|call| {
                let tables = call.tables.as_ref().map_or(std::ptr::null(), Arc::as_ptr);
                if !tables.is_null() && std::mem::replace(&mut last, tables) == tables {
                    return false;
                }
                call.reads(image.handle, roots, guest)
            })
        });
        let Some(Swap { start, middle, end }) = swap else {
            continue;
        };
        // The draws that follow read the image inside a pass, where its layout
        // cannot change any more.
        let effect = commands[middle..end].iter_mut().rev();
        for command in effect.take_while(|command| pass::draw(command).is_none()) {
            if let Command::Surface(surfaces::Operation { action, .. }) = command
                && let surfaces::Action::Transition(before, after) = *action
            {
                *action = surfaces::Action::Settle(before, after);
            }
        }
        commands[start..end].rotate_left(middle - start);
        moves.0.push(Swap { start, middle, end });
    }
    moves
}

#[cfg(test)]
mod tests {
    use super::{Depth, Planner, Step::*};

    // A letter draws on its image, in lowercase it clears it, and after `!` the
    // image changes state. `+` and `*` make a draw test or write depth Z, and
    // `-` and `/` depth W. `#` fixes a draw, and `|` is anything else.
    fn order(list: &str, reads: &[(usize, char)]) -> String {
        let mut steps = Vec::new();
        let mut text = list.chars();
        while let Some(c) = text.next() {
            let mut next = |step: fn(char) -> super::Step<char>| {
                let key = text.next().unwrap();
                (format!("{c}{key}"), step(key), steps.len())
            };
            steps.push(match c {
                '|' => ("|".to_string(), Fence, usize::MAX),
                '!' => next(Transition),
                '#' => next(Fixed),
                '+' => next(|key| Draw(key, depth('Z', false))),
                '*' => next(|key| Draw(key, depth('Z', true))),
                '-' => next(|key| Draw(key, depth('W', false))),
                '/' => next(|key| Draw(key, depth('W', true))),
                c if c.is_lowercase() => (c.into(), Clear(c.to_ascii_uppercase()), usize::MAX),
                c => (c.into(), Draw(c, None), steps.len()),
            });
        }
        let mut planner = Planner::new();
        for at in 0..steps.len() {
            let list = &steps;
            let swap = planner.push(at, list[at].1, |range, image| {
                list[range]
                    .iter()
                    .any(|step| reads.contains(&(step.2, image)))
            });
            if let Some(swap) = swap {
                steps[swap.start..swap.end].rotate_left(swap.middle - swap.start);
            }
        }
        steps.into_iter().map(|step| step.0).collect()
    }

    fn depth(image: char, written: bool) -> Option<Depth<char>> {
        Some(Depth { image, written })
    }

    #[test]
    fn a_list_goes_back_to_the_order_of_the_guest() {
        use super::*;
        let key = |handle| surfaces::Reference { handle, serial: 0 };
        let effect = |handle, action| {
            Command::Surface(surfaces::Operation {
                key: key(handle),
                action,
            })
        };
        // The order after moving 3 and 4 before 1 and 2, then 4 before 3.
        let mut commands = vec![
            effect(4, surfaces::Action::Settle(4, 0x80)),
            effect(3, surfaces::Action::Uav),
            effect(1, surfaces::Action::Uav),
            effect(2, surfaces::Action::Transition(4, 0x80)),
        ];
        let swap = |start, middle, end| Swap { start, middle, end };
        Moves(vec![swap(0, 2, 4), swap(0, 1, 2)]).undo(&mut commands);
        let mut handles = Vec::new();
        for command in &commands {
            let Command::Surface(op) = command else {
                unreachable!()
            };
            assert!(!matches!(op.action, surfaces::Action::Settle(..)));
            handles.push(op.key.handle);
        }
        assert_eq!(handles, [1, 2, 3, 4]);
    }

    #[test]
    fn effects_move_before_the_draws_they_interrupt() {
        assert_eq!(order("aAA!XxX!XA", &[]), "!XxX!XaAAA");
        // A second effect moves too, unless the draws so far read its image.
        assert_eq!(order("AXAYA", &[]), "XYAAA");
        assert_eq!(order("AXAXA", &[]), "XXAAA");
        assert_eq!(order("AX!XA!XXA", &[]), "X!X!XXAAA");
        assert_eq!(order("AX!XA!XXA", &[(3, 'X')]), "X!XAA!XXA");
        assert_eq!(order("AXA", &[(0, 'X')]), "AXA");
        // One at a time, the nearest first.
        assert_eq!(order("ABXBA", &[]), "AXBBA");
    }

    #[test]
    fn order_stays_when_it_could_matter() {
        // Nobody comes back, or only to clear or transition.
        for list in ["AXB", "AXa", "AXaA", "AX!A", "xAX"] {
            assert_eq!(order(list, &[]), list);
        }
        // The effect may read what was drawn once that changes state.
        assert_eq!(order("A!AX!AA", &[]), "A!AX!AA");
        // Anything else keeps its place, and what is around it.
        for list in ["A|XA", "AX|A", "A|X|A"] {
            assert_eq!(order(list, &[]), list);
        }
        // Clears alone are not worth it.
        assert_eq!(order("AxA", &[]), "AxA");
        // Before the middle of a pass, it would split it all the same.
        assert_eq!(order("#AAXA", &[]), "#AAXA");
        assert_eq!(order("#BAXA", &[]), "#BXAA");
    }

    #[test]
    fn effects_share_a_depth_only_while_nobody_writes_it() {
        assert_eq!(order("+A+XA+A", &[]), "+X+AA+A");
        assert_eq!(order("*A+X+A", &[]), "*A+X+A");
        assert_eq!(order("+A*X+A", &[]), "+A*X+A");
        assert_eq!(order("+A*A+X+A", &[]), "+A*A+X+A");
        // Writing its own is fine, unless somebody reads it.
        assert_eq!(order("*AX*A", &[]), "X*A*A");
        assert_eq!(order("*A/X+A", &[]), "/X*A+A");
        assert_eq!(order("*A/X+A", &[(0, 'W')]), "*A/X+A");
        // What was joined before still counts.
        assert_eq!(order("*AXA+YA", &[]), "X*AA+YA");
        // Another depth means another pass.
        assert_eq!(order("+AX-A", &[]), "+AX-A");
    }
}
