use super::*;

/// How a pass begins or ends with each of its attachments.
const DISCARD: u32 = 0;
const PRESERVE: u32 = 1;
const CLEAR: u32 = 2;
const RESOLVE: u32 = 2;
const LOCAL_RENDER: u32 = 4;
const LOCAL_SRV: u32 = 5;
const LOCAL_UAV: u32 = 6;

/// What the program asks of the whole pass.
const SUSPENDS: u32 = 2;
const RESUMES: u32 = 4;
const READ_DEPTH: u32 = 8;
const READ_STENCIL: u32 = 16;

#[derive(Clone)]
pub(super) struct Pass {
    first: usize,
    discard: u32,
    resolves: Arc<[surfaces::Resolve]>,
}

/// The attachments that a pass only keeps are not bound for drawing, and the
/// others move to the slots before them.
fn bound(begin: u32) -> bool {
    matches!(begin, DISCARD | PRESERVE | CLEAR | LOCAL_RENDER)
}

impl Pipeline {
    fn pass_access(&mut self, flags: u32) {
        // A later PSO can reveal a DSV that is currently hidden.
        if flags & (READ_DEPTH | READ_STENCIL) != 0
            && let Some(view) = &mut self.bound.depth
        {
            view.read_only |= flags & READ_DEPTH != 0;
            view.stencil_read_only |= flags & READ_STENCIL != 0;
            self.project();
        }
    }
}

#[test]
fn hidden_depth_keeps_pass_access_across_projections() {
    let mut p = Pipeline::default();
    p.bound.depth = Some(surfaces::DepthView {
        key: Default::default(),
        format: 45,
        samples: 1,
        layers: 1,
        read_only: false,
        stencil_read_only: false,
    });
    p.pass_access(READ_DEPTH | READ_STENCIL);
    for _ in 0..2 {
        p.change().depth = None;
        p.project();
        let d = p.state.depth.unwrap();
        assert!(d.read_only && d.stencil_read_only);
    }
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
        if self.lists[&self.current].kind != 0 || count > 8 || flags & !31 != 0 {
            return Err(format!(
                "invalid D3D12 render pass colors={count} flags={flags:#x}"
            ));
        }
        if self.in_pass() {
            self.misuse("D3D12 render pass inside another");
            return Ok(());
        }
        let access = |begin: u32, end: u32| {
            if begin > LOCAL_UAV || end > LOCAL_UAV {
                return Err(format!("invalid D3D12 render pass access {begin}/{end}"));
            }
            Ok(())
        };
        let (resumes, suspends) = (flags & RESUMES != 0, flags & SUSPENDS != 0);
        let mut views = Outputs {
            colors: Vec::with_capacity(count as usize),
            depth: None,
            contiguous: false,
        };
        let mut clears = Vec::new();
        let mut resolves = Vec::new();
        let mut discard = 0;
        if count > 0 {
            img.offset(rtv, count as usize * 88)?;
        }
        for desc in (0..u64::from(count)).map(|n| rtv + 88 * n) {
            let [begin] = words(img, desc + 8)?;
            let [end] = words(img, desc + 32)?;
            access(begin, end)?;
            if end == RESOLVE && !suspends {
                self.pass_resolves(img, desc + 40, &mut resolves)?;
            }
            if !bound(begin) {
                continue;
            }
            let view = batch_args::View::load(img, img.read64(desc)?)?;
            views.colors.push(view);
            if view.resource != 0 && begin == CLEAR && !resumes {
                clears.push((view, words::<4>(img, desc + 16)?.map(f32::from_bits)));
            }
            discard |= u32::from(begin == DISCARD) | (u32::from(end == DISCARD) << 1);
        }
        // What the native side drops is the only color.
        if views.colors.len() != 1 {
            discard = 0;
        }
        let mut depth_clear = None;
        if dsv != 0 {
            img.offset(dsv, 168)?;
            let [begin, _, depth] = words(img, dsv + 8)?;
            let [stencil_begin, _, _, stencil] = words(img, dsv + 32)?;
            let [end] = words(img, dsv + 56)?;
            let [stencil_end] = words(img, dsv + 112)?;
            access(begin, end)?;
            access(stencil_begin, stencil_end)?;
            for (end, at) in [(end, 64), (stencil_end, 120)] {
                if end == RESOLVE && !suspends {
                    self.pass_resolves(img, dsv + at, &mut resolves)?;
                }
            }
            let reads = |begin, flag| begin == LOCAL_SRV && flags & flag != 0;
            let view = batch_args::View::load(img, img.read64(dsv)?)?;
            let used = bound(begin)
                || reads(begin, READ_DEPTH)
                || matches!(view.fields[0], 20 | 45)
                    && (bound(stencil_begin) || reads(stencil_begin, READ_STENCIL));
            if view.resource != 0 && used {
                views.depth = Some(view);
                let aspects = u32::from(begin == CLEAR) | u32::from(stencil_begin == CLEAR) << 1;
                if aspects != 0 && !resumes {
                    depth_clear = Some((view, aspects, f32::from_bits(depth), stencil as u8));
                }
                // Stencil may still need to be loaded and stored independently.
                if view.fields[0] == 40 {
                    discard |=
                        (u32::from(begin == DISCARD) << 2) | (u32::from(end == DISCARD) << 3);
                }
            }
        }
        // A pass in several parts begins once and ends once.
        if resumes {
            discard &= !5;
        }
        if suspends {
            discard &= !10;
        }
        self.bind_outputs(views)?;
        for (view, color) in clears {
            self.clear_color(view, color, Default::default())?;
        }
        if let Some((view, aspects, depth, stencil)) = depth_clear {
            let range = self.depth_descriptor(view)?;
            self.record_depth_clear(range, aspects, depth, stencil, Default::default())?;
        }
        self.pipeline.pass_access(flags);
        self.pipeline.change().pass = Some(Pass {
            first: self.commands.len(),
            discard,
            resolves: resolves.into(),
        });
        Ok(())
    }

    fn pass_resolves(&self, img: &Image, at: u64, out: &mut Vec<surfaces::Resolve>) -> Result<()> {
        let [src, dst] = [img.read64(at)?, img.read64(at + 8)?];
        let [count] = words(img, at + 16)?;
        let regions = img.read64(at + 24)?;
        let [format, mode] = words(img, at + 32)?;
        if src == 0 || dst == 0 {
            return Ok(());
        }
        img.offset(regions, count as usize * 32)?;
        for region in (0..u64::from(count)).map(|n| regions + 32 * n) {
            let [src_subresource, subresource, x, y, l, t, r, b] = words(img, region)?;
            let rect = [l, t, r, b];
            let region = surfaces::Region {
                src,
                src_subresource,
                dst,
                subresource,
                format,
                mode,
                rect: (l < r && t < b).then_some(rect),
                at: Some([x, y]),
            };
            out.push(self.resolve_region(region, true)?);
        }
        Ok(())
    }

    pub(in crate::win::d3d12) fn end_render_pass(&mut self) -> Result<()> {
        let state = self.pipeline.change();
        let Some(pass) = state.pass.take() else {
            self.misuse("D3D12 EndRenderPass without BeginRenderPass");
            return Ok(());
        };
        state.target = None;
        state.extras.clear();
        state.depth = None;
        self.pipeline.bound = BoundOutputs::default();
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
        for &resolve in pass.resolves.iter() {
            self.record(Command::Resolve(resolve))?;
        }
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
            .and_then(|view| view.resolve(surfaces).ok())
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
        Command::Dispatch(_) | Command::Resolve(_) | Command::Upscale(_) => return Use::Ends,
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
