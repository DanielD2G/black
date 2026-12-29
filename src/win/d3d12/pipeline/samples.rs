//! What the samples of an image are worth once it has been resolved.
//!
//! An Adreno keeps them in its own memory while it draws, and writing them out can
//! cost more than the rest of the pass. The list often proves that nobody needs
//! them: a clear comes before any other use. When the list ends first only the next
//! ones can tell. A game that has always cleared them is trusted to do it again. If
//! one day it does not, every sample takes the average that the resolve left, and
//! from then on that image keeps them.

use super::*;
use surfaces::{Action, DENY_SRV, Reference, Resolve, SIMULTANEOUS, Surfaces};

// The native side has the same bits, see surfaces12.h.
const AGAIN: u32 = 1;
const SPENT: u32 = 2;

/// How many times in a row a clear has to come first.
const TRUST: u32 = 16;

unsafe extern "C" {
    fn black_fill_samples12(
        gpu: *mut c_void,
        samples: *mut c_void,
        average: *mut c_void,
        format: u32,
    ) -> i32;
    fn black_surface_release12(gpu: *mut c_void, surface: *mut c_void);
}

/// Images that have been resolved, and what the game did next with their samples.
#[derive(Default)]
pub(in crate::win::d3d12) struct Resolved(Vec<Watch>);

struct Watch {
    key: Reference,
    /// The times in a row that a clear came before any other use.
    cleared: u32,
    /// Its samples were needed after they had gone.
    betrayed: bool,
    /// The last list that resolved it did nothing else with it.
    idle: bool,
    /// Where their average is, when the samples are gone.
    average: Option<Average>,
}

struct Average {
    key: Reference,
    raw: *mut c_void,
    format: u32,
    /// The game has released it, so only this keeps it.
    orphan: bool,
}

/// What the list and the past tell the resolve that ends a pass.
pub(in crate::win::d3d12) struct Hints {
    pub(in crate::win::d3d12) bits: u32,
    /// The depth that nobody needs after the pass, if this is the one that it has.
    pub(in crate::win::d3d12) spent: *const c_void,
    idle: bool,
}

/// What a command does with what an image holds.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Use {
    Nothing,
    /// A clear replaces all of it.
    Clear,
    Other,
    /// Clears may not happen until the predicate ends.
    Predicate(bool),
}

/// Whether the first command that uses an image clears it, if any uses it.
fn cleared_first(uses: impl Iterator<Item = Use>) -> Option<bool> {
    let mut certain = true;
    for found in uses {
        match found {
            Use::Nothing => {}
            Use::Predicate(on) => certain = !on,
            Use::Clear => return Some(certain),
            Use::Other => return Some(false),
        }
    }
    None
}

/// 0 stores the samples always, and 1 drops them only when the list proves it.
fn mode() -> u32 {
    static MODE: std::sync::LazyLock<u32> = std::sync::LazyLock::new(|| {
        std::env::var("BLACK_TILE_SAMPLES12").map_or(2, |v| v.parse().unwrap_or(2))
    });
    *MODE
}

impl Resolved {
    /// The next list starts. Returns whether it had to give any image its samples back.
    pub(in crate::win::d3d12) fn settle(
        &mut self,
        gpu: *mut c_void,
        commands: &[Command],
        surfaces: &Surfaces,
    ) -> Result<bool> {
        let mut filled = false;
        for watch in self.0.iter_mut().filter(|watch| watch.idle) {
            let average = watch.average.as_ref();
            let average = average.filter(|a| !a.orphan).map(|a| a.key);
            let uses = commands.iter().map(|command| {
                match usage(command, watch.key, false, false) {
                    // Its last chance to read the average.
                    Use::Nothing if average.is_some_and(|key| writes(command, key)) => Use::Other,
                    found => found,
                }
            });
            let Some(cleared) = cleared_first(uses) else {
                continue;
            };
            watch.idle = false;
            if cleared {
                watch.cleared = watch.cleared.saturating_add(1);
            } else {
                watch.cleared = 0;
                filled |= watch.fill(gpu, surfaces)?;
            }
            watch.forget(gpu);
        }
        Ok(filled)
    }

    pub(in crate::win::d3d12) fn hints(
        &self,
        commands: &[Command],
        at: usize,
        surfaces: &Surfaces,
    ) -> Hints {
        let mut hints = Hints {
            bits: 0,
            spent: std::ptr::null(),
            idle: false,
        };
        let Command::Resolve(op) = &commands[at] else {
            return hints;
        };
        if mode() == 0 {
            return hints;
        }
        hints.bits = AGAIN;
        if !whole(surfaces, op.src) {
            return hints;
        }
        let after = &commands[at + 1..];
        let next = |key: Reference, stencil| {
            let placed = surfaces.get(&key.handle).is_none_or(|s| !s.committed());
            cleared_first(after.iter().map(|c| usage(c, key, stencil, placed)))
        };
        let next_use = next(op.src, false);
        hints.idle = next_use.is_none();
        if next_use == Some(true) || hints.idle && self.trusts(op, after, surfaces) {
            hints.bits |= SPENT;
        }
        // That draw may not have run, so the native side compares its depth with
        // the one that the pass has.
        let last = commands[..at].iter().rev().find_map(pass::draw);
        if let Some(view) = last.and_then(|call| call.state.depth)
            && whole(surfaces, view.key)
            && next(view.key, view.format != 40) == Some(true)
        {
            hints.spent = surfaces[&view.key.handle].raw;
        }
        hints
    }

    /// Whether the game has earned that the samples go before anyone knows what is
    /// next, and the average would be there if they had to come back.
    fn trusts(&self, op: &Resolve, after: &[Command], surfaces: &Surfaces) -> bool {
        let proven =
            |watch: &Watch| watch.key == op.src && watch.cleared >= TRUST && !watch.betrayed;
        // Others may share the memory of a placed image without naming it.
        let own = |key: Reference| surfaces.get(&key.handle).is_some_and(|s| s.committed());
        let Some(dst) = op.dst else { return false };
        // Shaders cannot read the first of these, and no barrier has to tell that
        // they write the second.
        let unfit = DENY_SRV | SIMULTANEOUS;
        mode() > 1
            && self.0.iter().any(proven)
            && own(op.src)
            && own(dst)
            && whole(surfaces, dst)
            && surfaces[&dst.handle].desc[12] & unfit == 0
            && !after.iter().any(|command| writes(command, dst))
    }

    /// The resolve has run. `dropped` tells that it did not store the samples.
    pub(in crate::win::d3d12) fn ran(
        &mut self,
        gpu: *mut c_void,
        op: &Resolve,
        hints: &Hints,
        dropped: bool,
        surfaces: &Surfaces,
    ) {
        if !self.0.iter().any(|watch| watch.key == op.src) {
            if !hints.idle {
                return;
            }
            self.0.push(Watch {
                key: op.src,
                cleared: 0,
                betrayed: false,
                idle: true,
                average: None,
            });
        }
        let mut watched = self.0.iter_mut();
        let watch = watched.find(|watch| watch.key == op.src).unwrap();
        watch.forget(gpu);
        watch.idle = hints.idle;
        if watch.idle && dropped {
            watch.average = op.dst.map(|key| Average {
                key,
                raw: surfaces[&key.handle].raw,
                format: op.format,
                orphan: false,
            });
        }
    }

    /// The game lets go of an image. Returns whether it has to outlive that.
    pub(in crate::win::d3d12) fn release(&mut self, gpu: *mut c_void, key: Reference) -> bool {
        self.0.retain_mut(|watch| {
            let stays = watch.key != key;
            if !stays {
                watch.forget(gpu);
            }
            stays
        });
        let mut averages = self.0.iter_mut().filter_map(|w| w.average.as_mut());
        // A resolve writes its destination, which ends what any other left there.
        let average = averages.find(|average| average.key == key);
        average.is_some_and(|average| !std::mem::replace(&mut average.orphan, true))
    }
}

impl Watch {
    /// Gives the image its samples back, if they had gone.
    fn fill(&mut self, gpu: *mut c_void, surfaces: &Surfaces) -> Result<bool> {
        let Some(average) = &self.average else {
            return Ok(false);
        };
        self.betrayed = true;
        let Some(image) = surfaces.get(&self.key.handle).filter(|s| s.key == self.key) else {
            return Ok(false);
        };
        vk(
            unsafe { black_fill_samples12(gpu, image.raw, average.raw, average.format) },
            "sample fill",
        )?;
        Ok(true)
    }

    fn forget(&mut self, gpu: *mut c_void) {
        if let Some(average) = self.average.take()
            && average.orphan
        {
            unsafe { black_surface_release12(gpu, average.raw) };
        }
    }
}

/// Whether an image is all that its name stands for. The slices of an array have
/// names of their own, and all of them go when the game lets go of the first.
fn whole(surfaces: &Surfaces, key: Reference) -> bool {
    let surface = surfaces.get(&key.handle);
    surface.is_some_and(|s| {
        s.key == key && s.layers == 1 && !key.is_sibling() && s.desc[7] == 1 | 1 << 16
    })
}

fn draws_on(call: &Call, image: Reference) -> bool {
    let state = &call.state;
    let named = |view: &Output| matches!(view, Output::Surface(key, _, _, layers) if *key == image || *layers != 1);
    state.target.as_ref().is_some_and(named)
        || state.extras.iter().any(|&(key, _)| key == image)
        || state.depth.is_some_and(|d| d.key == image || d.layers != 1)
}

/// `stencil` tells that a clear has to reach both planes of a depth image, and
/// `placed` that others may share its memory.
fn usage(command: &Command, image: Reference, stencil: bool, placed: bool) -> Use {
    let drawn = |call: &Call| {
        if draws_on(call, image) {
            Use::Other
        } else {
            Use::Nothing
        }
    };
    let other = |other: bool| if other { Use::Other } else { Use::Nothing };
    match command {
        Command::Draw(call) => drawn(call),
        Command::Surface(op) if op.key != image => match &op.action {
            Action::Draw(call) => drawn(call),
            Action::CopyImage { src, .. } => other(*src == image),
            _ => Use::Nothing,
        },
        Command::Surface(op) => match op.action {
            Action::Clear(..) => Use::Clear,
            Action::ClearDepth(planes, ..) if planes == if stencil { 3 } else { 1 } => Use::Clear,
            // Neither shaders nor copies can read an image in these states.
            Action::Transition(before, after) | Action::Settle(before, after)
                if [before, after]
                    .iter()
                    .all(|state| matches!(*state, RENDER_TARGET | RESOLVE_SOURCE)) =>
            {
                Use::Nothing
            }
            _ => Use::Other,
        },
        Command::Resolve(op) => other(op.src == image || op.dst == Some(image)),
        Command::Upscale(op) => other(op.names(image)),
        Command::Rects(op) => other(op.target == Some(image)),
        Command::Region(op) => other(op.names(image)),
        Command::Alias(_) => other(placed),
        Command::Predicate(predicate) => Use::Predicate(predicate.is_some()),
        Command::Clear(_)
        | Command::Dispatch(_)
        | Command::GlobalUav
        | Command::Barrier { .. }
        | Command::Query(_)
        | Command::Memory(_) => Use::Nothing,
        Command::Indirect(_) | Command::Tiles(_) => Use::Other,
    }
}

/// Whether a command may change what an image without samples holds. Shaders and
/// copies need it in another state before they can.
fn writes(command: &Command, image: Reference) -> bool {
    match command {
        Command::Surface(op) if op.key == image => match &op.action {
            Action::Transition(_, after) | Action::Settle(_, after) => after & !GENERIC_READ != 0,
            Action::Transfer(memory::Operation::Texture { upload, .. }) => *upload,
            _ => true,
        },
        Command::Surface(surfaces::Operation {
            action: Action::CopyImage { .. },
            ..
        }) => false,
        Command::Region(op) => op.target() == Some(image),
        _ => usage(command, image, false, false) == Use::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::surfaces::{DENY_SRV, Reference, Resolve, SIMULTANEOUS, Surfaces, test_texture};
    use super::{RESOLVE_SOURCE, Resolved, TRUST, Use, Watch, cleared_first, whole};

    // `c` clears the image, `u` uses it in any other way, a space leaves it alone
    // and clears may not happen between `?` and `!`.
    fn first(list: &str) -> Option<bool> {
        cleared_first(list.chars().map(|c| match c {
            'c' => Use::Clear,
            'u' => Use::Other,
            '?' => Use::Predicate(true),
            '!' => Use::Predicate(false),
            _ => Use::Nothing,
        }))
    }

    #[test]
    fn samples_are_spent_only_when_a_certain_clear_comes_first() {
        assert_eq!(first("  c u"), Some(true));
        assert_eq!(first("  u c"), Some(false));
        assert_eq!(first(" ? c"), Some(false));
        assert_eq!(first(" ? ! c"), Some(true));
        assert_eq!(first(" ?  !  "), None);
        assert_eq!(first(""), None);
    }

    #[test]
    fn slices_of_an_array_are_not_whole_images() {
        let mut surfaces = Surfaces::default();
        let mut add = |key: Reference, layers| {
            let mut surface = test_texture(1, 4);
            (surface.key, surface.layers) = (key, layers);
            surfaces.insert(key.handle, surface);
            key
        };
        let named = |handle, serial| Reference { handle, serial };
        let image = add(named(0x1000, 1), 1);
        let first = add(named(0x2000, 2), 2);
        let second = add(first.relative(1), 1);
        assert!(whole(&surfaces, image));
        assert!(!whole(&surfaces, first));
        assert!(!whole(&surfaces, second));
        assert!(!whole(&surfaces, named(0x1000, 9)));
    }

    #[test]
    fn only_an_average_that_barriers_follow_is_trusted() {
        let [src, dst] = [1, 2].map(|serial| Reference {
            handle: serial << 12,
            serial,
        });
        let trusts = |cleared, flags| {
            let mut surfaces = Surfaces::default();
            for (key, flags) in [(src, 1), (dst, flags)] {
                let mut surface = test_texture(flags, 0);
                surface.key = key;
                surfaces.insert(key.handle, surface);
            }
            let watch = Watch {
                key: src,
                cleared,
                betrayed: false,
                idle: true,
                average: None,
            };
            let op = Resolve {
                src,
                dst: Some(dst),
                subresource: 0,
                area: [0; 6],
                format: 28,
                state: RESOLVE_SOURCE,
                mode: 3,
            };
            Resolved(vec![watch]).trusts(&op, &[], &surfaces)
        };
        assert!(trusts(TRUST, 1));
        assert!(!trusts(TRUST - 1, 1));
        assert!(!trusts(TRUST, 1 | DENY_SRV));
        assert!(!trusts(TRUST, 1 | SIMULTANEOUS));
    }
}
