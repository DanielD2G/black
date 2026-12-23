use super::*;

const DISCARD: u32 = 0;
const PRESERVE: u32 = 1;
const CLEAR: u32 = 2;
const NONE: u32 = 3;

#[derive(Clone, Copy)]
pub(super) struct Pass {
    first: usize,
    discard: u32,
}

impl Graphics {
    pub(in crate::win::d3d12) fn in_pass(&self) -> bool {
        self.pipeline.state.pass.is_some()
    }

    pub(in crate::win::d3d12) fn begin_render_pass(
        &mut self,
        img: &Image,
        cpu: &Cpu,
    ) -> Result<()> {
        let count = cpu.gpr[2] as u32;
        let rtv = cpu.gpr[8];
        let dsv = cpu.gpr[9];
        let flags = img.read64(cpu.gpr[4] + 40)? as u32;
        if self.in_pass() || count > 1 || self.lists[&self.current].kind != 0 || flags & !9 != 0 {
            return Err(format!(
                "unsupported D3D12 render pass colors={count} flags={flags:#x}"
            ));
        }
        if count == 1 {
            img.offset(rtv, 88)?;
        }
        if dsv != 0 {
            img.offset(dsv, 168)?;
        }
        let (target, depth) = self.outputs(img, count, rtv, dsv)?;
        let mut discard = 0;
        let color_clear = if let Some(view) = target {
            let [begin, format] = words(img, rtv + 8)?;
            let [end] = words(img, rtv + 32)?;
            if !matches!(begin, DISCARD | PRESERVE | CLEAR) || !matches!(end, DISCARD | PRESERVE) {
                return Err(format!("unsupported D3D12 color pass access {begin}/{end}"));
            }
            discard |= u32::from(begin == DISCARD) | (u32::from(end == DISCARD) << 1);
            if begin == CLEAR {
                let color = words::<4>(img, rtv + 16)?.map(f32::from_bits);
                Some(match view {
                    Output::Surface(key, fmt, _, _) if fmt == format => {
                        self.surfaces[&key.handle].operation(surfaces::Action::Clear(fmt, color))
                    }
                    Output::Primary(_) if format == self.swap.format() => Command::Clear(color),
                    _ => return Err("D3D12 render pass clear format mismatch".into()),
                })
            } else {
                None
            }
        } else {
            None
        };
        let depth_clear = if let Some(view) = depth {
            let [begin, format, value] = words(img, dsv + 8)?;
            let [stencil] = words(img, dsv + 32)?;
            let [end] = words(img, dsv + 56)?;
            let [stencil_end] = words(img, dsv + 112)?;
            if !matches!(begin, DISCARD | PRESERVE | CLEAR)
                || !matches!(end, DISCARD | PRESERVE)
                || stencil != NONE
                || stencil_end != NONE
                || (flags & 8 != 0 && !view.read_only)
                || (view.read_only && (begin != PRESERVE || end != PRESERVE))
            {
                return Err("unsupported D3D12 depth pass access".into());
            }
            // Stencil may still need to be loaded and stored independently.
            if view.format == 40 {
                discard |= (u32::from(begin == DISCARD) << 2) | (u32::from(end == DISCARD) << 3);
            }
            if begin == CLEAR {
                let value = f32::from_bits(value);
                if format != view.format || !(0.0..=1.0).contains(&value) {
                    return Err("invalid D3D12 render pass depth clear".into());
                }
                Some(self.surfaces[&view.key.handle].operation(view.clear(1, value, 0)?))
            } else {
                None
            }
        } else {
            None
        };
        if let Some(clear) = color_clear {
            self.record(clear)?;
            if let Some(Output::Surface(key, fmt, _, layers)) = target {
                let color = words::<4>(img, rtv + 16)?.map(f32::from_bits);
                for i in 1..layers {
                    self.record(
                        self.surfaces[&key.relative(i).handle]
                            .operation(surfaces::Action::Clear(fmt, color)),
                    )?;
                }
            }
        }
        if let Some(clear) = depth_clear {
            self.record(clear)?;
            if let Some(view) = depth {
                let [bits] = words(img, dsv + 16)?;
                for i in 1..view.layers {
                    self.record(
                        self.surfaces[&view.key.relative(i).handle].operation(view.clear(
                            1,
                            f32::from_bits(bits),
                            0,
                        )?),
                    )?;
                }
            }
        }
        let state = Arc::make_mut(&mut self.pipeline.state);
        state.pass = Some(Pass {
            first: self.commands.len(),
            discard,
        });
        state.target = target;
        state.extras.clear();
        state.depth = depth;
        Ok(())
    }

    pub(in crate::win::d3d12) fn end_render_pass(&mut self) -> Result<()> {
        let pass = self
            .pipeline
            .state
            .pass
            .ok_or("D3D12 EndRenderPass without BeginRenderPass")?;
        if pass.discard != 0 {
            // An intervening barrier may split a D3D pass. Only mark a run
            // that is guaranteed to stay in one native pass.
            let commands = &mut self.commands[pass.first..];
            if commands.iter().all(|cmd| {
                let call = match cmd {
                    Command::Draw(call)
                    | Command::Surface(surfaces::Operation {
                        action: surfaces::Action::Draw(call),
                        ..
                    }) => call,
                    _ => return false,
                };
                let program = call.state.graphics().unwrap();
                matches!(call.args, Draws::Direct(_))
                    && (commands.len() == 1
                        || (program.native.is_none()
                            && program.shaders.bindings.is_empty()
                            && call.state.local_slots == 0))
            }) {
                let last = commands.len().saturating_sub(1);
                for (i, cmd) in commands.iter_mut().enumerate() {
                    if let Command::Draw(call)
                    | Command::Surface(surfaces::Operation {
                        action: surfaces::Action::Draw(call),
                        ..
                    }) = cmd
                    {
                        if i == 0 {
                            call.discard = pass.discard;
                        }
                        call.end_discard = i == last;
                    }
                }
            }
        }
        let state = Arc::make_mut(&mut self.pipeline.state);
        state.pass = None;
        state.target = None;
        state.depth = None;
        Ok(())
    }
}

/// What the native side should know before a pass opens. The first two are only
/// promises about cost: a wrong one splits a pass or loads an image for nothing.
#[derive(Clone, Copy, PartialEq)]
struct Ahead {
    /// The depth that the draws of the pass will need.
    depth: *mut c_void,
    /// None of them writes it.
    unwritten: bool,
    /// Nobody will see this color image as the pass leaves it.
    dead: *mut c_void,
}

const NOTHING: Ahead = Ahead {
    depth: std::ptr::null_mut(),
    unwritten: false,
    dead: std::ptr::null_mut(),
};

pub(in crate::win::d3d12) struct PassAhead {
    raw: *mut c_void,
    until: usize,
    last: Ahead,
    dead: Vec<Dead>,
    /// Where what was said of `touched` ends.
    settled: usize,
    touched: u32,
}

impl PassAhead {
    pub(in crate::win::d3d12) fn new(raw: *mut c_void, commands: &[Command]) -> Self {
        static ENABLED: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
            std::env::var_os("BLACK_DROP_COLOR12").is_none_or(|v| v != "0")
        });
        Self {
            raw,
            until: 0,
            last: NOTHING,
            dead: if *ENABLED {
                dead_colors(commands.iter().map(touch))
            } else {
                Vec::new()
            },
            settled: 0,
            touched: u32::MAX,
        }
    }

    pub(in crate::win::d3d12) fn before(
        &mut self,
        commands: &[Command],
        at: usize,
        surfaces: &surfaces::Surfaces,
    ) {
        if at >= self.settled {
            let mut last = None;
            let uses = commands[at..].iter().map(|c| target_use(c, &mut last));
            let (count, touched) = touched_run(uses);
            self.settled = at + count;
            self.touch(touched);
        }
        if at < self.until {
            return;
        }
        // What was said of the last draws does not hold for an indirect one.
        if draw(&commands[at]).is_none() {
            return self.tell(NOTHING);
        }
        let run = depth_run(&commands[at..]);
        self.until = at + run.count;
        let depth = run
            .joined
            .and_then(|view| view.resolve(surfaces, 0).ok())
            .unwrap_or(std::ptr::null_mut());
        let mut dead = std::ptr::null_mut();
        if let Some(range) = self.dead_target(&commands[at], at)
            && let Some(surface) = surfaces.get(&range.key.handle)
            // Slices and mips have names of their own.
            && surface.desc[7] == 1 | 1 << 16
            // A clear alone goes on in the same pass, which then needs a store.
            && let Some(ends) = commands[at..range.end]
                .iter()
                .position(|c| leaves(c, range.key))
        {
            self.until = self.until.min(at + ends);
            dead = surface.raw;
        }
        self.tell(Ahead {
            depth,
            unwritten: run.unwritten,
            dead,
        });
    }

    fn dead_target(&self, command: &Command, at: usize) -> Option<Dead> {
        let Some(Output::Surface(key, _, _, 1)) = draw(command)?.state.target else {
            return None;
        };
        let mut ranges = self.dead.iter();
        ranges
            .find(|r| r.key == key && (r.start..r.end).contains(&at))
            .copied()
    }

    fn touch(&mut self, touched: u32) {
        if std::mem::replace(&mut self.touched, touched) != touched {
            unsafe { black_gpu_pass_colors12(self.raw, touched) };
        }
    }

    fn tell(&mut self, next: Ahead) {
        if std::mem::replace(&mut self.last, next) != next {
            let unwritten = u32::from(next.unwritten);
            unsafe { black_gpu_pass_ahead12(self.raw, next.depth, unwritten, next.dead) };
        }
    }
}

// The image may be gone before the next list.
impl Drop for PassAhead {
    fn drop(&mut self) {
        self.tell(NOTHING);
        self.touch(u32::MAX);
    }
}

/// What a command means for the attachments of the open pass.
enum Use<T> {
    /// The targets of a draw, and those that it touches.
    Draw(T, u32),
    /// The same as the draw before, or nothing that is known to end the pass.
    Nothing,
    Ends,
}

type Targets<'a> = (Option<Output>, &'a [(surfaces::Reference, u32)]);

fn target_use<'a>(command: &'a Command, last: &mut Option<&'a State>) -> Use<Targets<'a>> {
    if let Some(call) = draw(command) {
        let state = &*call.state;
        if last
            .replace(state)
            .is_some_and(|last| std::ptr::eq(last, state))
        {
            return Use::Nothing;
        }
        let touched = state.graphics().map_or(u32::MAX, |p| p.touches());
        return Use::Draw((state.target, &state.extras), touched);
    }
    let Some(state) = last else {
        return Use::Ends;
    };
    // A clear of what is bound goes into the open pass, and one of any other
    // image may wait for its own.
    let cleared = match command {
        Command::Clear(_) => matches!(state.target, Some(Output::Primary(_))),
        Command::Surface(op) => match op.action {
            surfaces::Action::Clear(..) => {
                matches!(state.target, Some(Output::Surface(key, ..)) if key == op.key)
                    || state.extras.iter().any(|&(key, _)| key == op.key)
            }
            surfaces::Action::ClearDepth(..) => state.depth.is_some_and(|d| d.key == op.key),
            surfaces::Action::ClearUav(..) | surfaces::Action::CopyImage { .. } => {
                return Use::Ends;
            }
            _ => false,
        },
        Command::Dispatch(_) | Command::Resolve(_) => return Use::Ends,
        _ => false,
    };
    if cleared {
        Use::Draw((state.target, &state.extras), u32::MAX)
    } else {
        Use::Nothing
    }
}

/// How many commands draw on the targets of the first one, and which of those
/// targets they touch. Going on past the end of the pass only makes it safer.
fn touched_run<T: PartialEq>(uses: impl Iterator<Item = Use<T>>) -> (usize, u32) {
    let (mut count, mut first, mut touched) = (0, None, 0);
    for command in uses {
        match command {
            Use::Draw(targets, mask) => {
                if first.as_ref().is_some_and(|first| *first != targets) {
                    break;
                }
                first = Some(targets);
                touched |= mask;
            }
            Use::Nothing if first.is_some() => {}
            Use::Ends if first.is_some() => break,
            _ => return (1, u32::MAX),
        }
        count += 1;
    }
    (count.max(1), touched)
}

/// Commands where what a color image holds is lost: later a clear replaces all
/// of it, and in between the image never leaves the state for drawing on it, the
/// only one it has when nobody reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Dead<K = surfaces::Reference> {
    key: K,
    start: usize,
    end: usize,
}

/// What a command may do to what color images hold.
enum Touch<K> {
    Nothing,
    Clear(K),
    Use(K),
    Anything,
    /// Clears may not happen.
    Unknown,
}

/// Whether a draw on another color image ends every pass on this one.
fn leaves(command: &Command, key: surfaces::Reference) -> bool {
    let target = draw(command).and_then(|call| call.state.target);
    matches!(target, Some(Output::Surface(other, ..)) if other != key)
}

fn touch(command: &Command) -> Touch<surfaces::Reference> {
    match command {
        Command::Draw(_) | Command::Memory(_) | Command::Dispatch(_) => Touch::Nothing,
        Command::Surface(op) => match op.action {
            surfaces::Action::Draw(_) | surfaces::Action::ClearDepth(..) => Touch::Nothing,
            surfaces::Action::Clear(..) => Touch::Clear(op.key),
            surfaces::Action::CopyImage { .. } => Touch::Anything,
            _ => Touch::Use(op.key),
        },
        Command::Predicate(_) => Touch::Unknown,
        _ => Touch::Anything,
    }
}

fn dead_colors<K: Copy + PartialEq>(
    commands: impl DoubleEndedIterator<Item = Touch<K>> + ExactSizeIterator,
) -> Vec<Dead<K>> {
    let mut found = Vec::new();
    let mut open: Vec<Dead<K>> = Vec::new();
    let mut close = |open: &mut Vec<Dead<K>>, key: Option<K>, start| {
        open.retain(|&dead| {
            let closes = key.is_none_or(|key| key == dead.key);
            if closes && start < dead.end {
                found.push(Dead { start, ..dead });
            }
            !closes
        });
    };
    for (at, touch) in commands.enumerate().rev() {
        match touch {
            Touch::Nothing => {}
            Touch::Clear(key) => {
                close(&mut open, Some(key), at + 1);
                open.push(Dead {
                    key,
                    start: 0,
                    end: at,
                });
            }
            Touch::Use(key) => close(&mut open, Some(key), at + 1),
            Touch::Anything => close(&mut open, None, at + 1),
            Touch::Unknown => return Vec::new(),
        }
    }
    close(&mut open, None, 0);
    found
}

pub(super) fn draw(command: &Command) -> Option<&Call> {
    match command {
        Command::Draw(call)
        | Command::Surface(surfaces::Operation {
            action: surfaces::Action::Draw(call),
            ..
        }) => Some(call),
        _ => None,
    }
}

struct DepthRun {
    /// Commands that share the color targets and the depth of the first draw,
    /// up to the first one that may write that depth.
    count: usize,
    /// The depth that a run starting without one gets to.
    joined: Option<surfaces::DepthView>,
    unwritten: bool,
}

fn depth_run(commands: &[Command]) -> DepthRun {
    let mut run = DepthRun {
        count: 1,
        joined: None,
        unwritten: false,
    };
    let Some(first) = draw(&commands[0]).map(|call| &call.state) else {
        return run;
    };
    let mut depth = first.depth;
    let mut last = None;
    for (i, command) in commands.iter().enumerate() {
        run.count = i;
        let Some(state) = draw(command).map(|call| &call.state) else {
            let ends = match command {
                Command::Indirect(_) => true,
                Command::Surface(surfaces::Operation {
                    key,
                    action: surfaces::Action::ClearDepth(..),
                }) => depth.is_none_or(|d| d.key == *key),
                Command::Surface(surfaces::Operation {
                    action: surfaces::Action::Transition(..) | surfaces::Action::Settle(..),
                    ..
                }) => false,
                // Anything else ends the pass before the depth is needed.
                _ => depth.is_none(),
            };
            if ends {
                return run;
            }
            continue;
        };
        if last.is_some_and(|last| Arc::ptr_eq(last, state)) {
            continue;
        }
        last = Some(state);
        if state.target != first.target || state.extras != first.extras {
            run.unwritten = depth.is_some();
            return run;
        }
        let Some(view) = state.depth else { continue };
        match depth {
            Some(d) if d.key != view.key => {
                run.unwritten = true;
                return run;
            }
            Some(_) => {}
            None => {
                let moved = |command: &Command| {
                    matches!(command, Command::Surface(surfaces::Operation {
                        key,
                        action: surfaces::Action::Transition(..) | surfaces::Action::Settle(..),
                    }) if *key == view.key)
                };
                if view.read_only || first.pass.is_some() || commands[..i].iter().any(moved) {
                    return run;
                }
                depth = Some(view);
                run.joined = depth;
            }
        }
        if state.graphics().is_none_or(|p| p.writes_depth()) {
            run.count = i + 1;
            return run;
        }
    }
    run.count = commands.len();
    run.unwritten = depth.is_some();
    run
}

// Limit hints to an uninterrupted run of direct draws with identical targets.
// Barriers, reads, indirect draws and explicit render passes end the proof.
fn direct_draw(command: &mut Command) -> Option<&mut Call> {
    let call = match command {
        Command::Draw(call)
        | Command::Surface(surfaces::Operation {
            action: surfaces::Action::Draw(call),
            ..
        }) => call,
        _ => return None,
    };
    (call.state.pass.is_none() && matches!(call.args, Draws::Direct(_))).then_some(call)
}

fn discard_run(commands: &mut [Command], hints: &[(usize, u64)], before: bool) {
    static WHOLE_DEPTH: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        std::env::var_os("BLACK_TILE_DEPTH12").is_none_or(|v| v != "0")
    });
    let mut iter = commands.iter_mut();
    let mut next = || {
        if before {
            iter.next()
        } else {
            iter.next_back()
        }
        .and_then(direct_draw)
    };
    let Some(first) = next() else { return };
    let state = &first.state;
    let mut mask = 0;
    for &(_, handle) in hints {
        if state.extras.is_empty()
            && match state.target {
                Some(Output::Primary(h)) => h == handle,
                Some(Output::Surface(key, _, _, _)) => key.handle == handle,
                None => false,
            }
        {
            mask |= 1;
        }
        // Only DiscardResource with a null region reaches this path.
        // Both planes of a packed DSV must be writable and discarded.
        if state.depth.is_some_and(|d| {
            d.key.handle == handle
                && !d.read_only
                && (d.format == 40
                    || (*WHOLE_DEPTH
                        && d.layers == 1
                        && !d.stencil_read_only
                        && matches!(d.format, 20 | 45 | 55)))
        }) {
            mask |= 4;
        }
    }
    if mask == 0 {
        return;
    }
    let program = state.graphics().unwrap();
    let mut last = None;
    if program.native.is_none() && program.shaders.bindings.is_empty() && state.local_slots == 0 {
        while let Some(call) = next() {
            // Dynamic state changes (including stencil ref and scissor)
            // need not force a new pass. Exclude joins, GPU input buffers
            // and descriptors which can insert transfers between draws.
            let next = &call.state;
            let compatible = || {
                let program = next.graphics().unwrap();
                state.depth.is_some_and(|d| d.layers == 1)
                    && state.index.id != LOCAL
                    && next.index.id != LOCAL
                    && next.local_slots == 0
                    && program.native.is_none()
                    && program.shaders.bindings.is_empty()
                    && state.depth == next.depth
                    && state.extras == next.extras
                    && match (state.target, next.target) {
                        (None, None) => true,
                        (Some(Output::Primary(a)), Some(Output::Primary(b))) => a == b,
                        (Some(Output::Surface(a, f, _, 1)), Some(Output::Surface(b, g, _, 1))) => {
                            a == b && f == g
                        }
                        _ => false,
                    }
            };
            if !Arc::ptr_eq(state, next) && !(*WHOLE_DEPTH && mask & 4 != 0 && compatible()) {
                break;
            }
            last = Some(call);
        }
    }
    match (before, last) {
        (true, Some(end)) => {
            first.discard |= mask;
            end.end_discard = true;
        }
        (false, Some(start)) => {
            start.discard |= mask << 1;
            first.end_discard = true;
        }
        (_, None) => {
            first.discard |= if before { mask } else { mask << 1 };
            first.end_discard = true;
        }
    }
}

impl Graphics {
    pub(in crate::win::d3d12) fn apply_discards(&mut self, list: u64) {
        static SCOPE: std::sync::LazyLock<bool> =
            std::sync::LazyLock::new(|| std::env::var("BLACK_TILE_SCOPE12").as_deref() == Ok("1"));
        if *SCOPE && self.lists[&list].discards.is_empty() {
            discard_overwritten_depth(&mut self.commands);
        }
        let mut hints = self.lists[&list].discards.as_slice();
        let mut start = 0;
        while let Some(&(at, _)) = hints.first() {
            let (same, rest) = hints.split_at(hints.partition_point(|&(index, _)| index == at));
            let end = rest
                .first()
                .map_or(self.commands.len(), |&(index, _)| index);
            discard_run(&mut self.commands[start..at], same, false);
            discard_run(&mut self.commands[at..end], same, true);
            hints = rest;
            start = at;
        }
    }
}

// A buffer transfer forces a pass boundary. A full clear of the same
// single-plane DSV before the next image access makes the store dead.
// Never infer that a resource is dead simply because the list ends.
fn discard_overwritten_depth(commands: &mut [Command]) {
    for i in 2..commands.len() {
        let Command::Surface(surfaces::Operation {
            key,
            action: surfaces::Action::ClearDepth(1, ..),
        }) = &commands[i]
        else {
            continue;
        };
        let key = *key;
        let mut end = i;
        while end > 0
            && matches!(
                commands[end - 1],
                Command::Memory(memory::Operation::Copy { .. })
            )
        {
            end -= 1;
        }
        if end == i || end == 0 {
            continue;
        }
        let Some(last) = direct_draw(&mut commands[end - 1]) else {
            continue;
        };
        if last.state.depth.is_some_and(|d| {
            d.key == key && d.format == 40 && d.layers == 1 && d.samples == 1 && !d.read_only
        }) && !last.end_discard
        {
            discard_run(&mut commands[..end], &[(end, key.handle)], false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Touch, Use, dead_colors, touched_run};

    // A letter is a draw on that target that touches it in lowercase and only
    // the depth in uppercase, a space changes nothing and `|` ends the pass.
    fn touched(list: &str) -> (usize, u32) {
        touched_run(list.chars().map(|c| match c {
            ' ' => Use::Nothing,
            '|' => Use::Ends,
            c => Use::Draw(
                c.to_ascii_lowercase(),
                if c.is_lowercase() { 1 } else { 256 },
            ),
        }))
    }

    #[test]
    fn a_pass_loads_what_any_of_its_draws_touches() {
        assert_eq!(touched("aaa"), (3, 1));
        assert_eq!(touched("AAA"), (3, 256));
        assert_eq!(touched("A Aa|A"), (4, 257));
        assert_eq!(touched("A Ab"), (3, 256));
        // A command that opens a pass by itself promises nothing.
        assert_eq!(touched(" A"), (1, u32::MAX));
        assert_eq!(touched("|A"), (1, u32::MAX));
        assert_eq!(touched(""), (1, 0));
    }

    // `!` changes the state of an image, in lowercase it is cleared, a space
    // touches none, `|` may touch all, and `?` makes clears conditional.
    fn dead(list: &str) -> Vec<(char, usize, usize)> {
        let mut touches = Vec::new();
        for c in list.chars() {
            touches.push(match c {
                ' ' => Touch::Nothing,
                '|' => Touch::Anything,
                '?' => Touch::Unknown,
                c if c.is_lowercase() => Touch::Clear(c.to_ascii_uppercase()),
                c => Touch::Use(c),
            });
        }
        let mut found: Vec<_> = dead_colors(touches.into_iter())
            .into_iter()
            .map(|d| (d.key, d.start, d.end))
            .collect();
        found.sort();
        found
    }

    #[test]
    fn colors_are_dead_only_between_their_last_use_and_a_full_clear() {
        assert_eq!(dead("a  a  "), [('A', 1, 3)]);
        assert_eq!(dead("  a  "), [('A', 0, 2)]);
        assert_eq!(dead("a A a"), [('A', 3, 4)]);
        assert_eq!(dead("a bB  a "), [('A', 1, 6), ('B', 0, 2)]);
        assert_eq!(dead("a | a b"), [('A', 3, 4), ('B', 3, 6)]);
        assert_eq!(dead("a A   "), []);
        assert_eq!(dead("? a  a"), []);
        assert_eq!(dead("a  a ?"), []);
    }
}
