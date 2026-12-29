use super::*;

// A fixed draw without descriptors or DEFAULT input buffers can only
// read UPLOAD buffers (never copy destinations) and write attachments.
// A buffer copy and its buffer transitions may move across those draws.
fn independent_draw(cmd: &Command) -> bool {
    let call = match cmd {
        Command::Draw(call)
        | Command::Surface(surfaces::Operation {
            action: surfaces::Action::Draw(call),
            ..
        }) => call,
        _ => return false,
    };
    let state = &call.state;
    let program = state.graphics().unwrap();
    state.pass.is_none()
        && matches!(call.args, Draws::Direct(_))
        && state.local_slots == 0
        && state.index.id != LOCAL
        && program.native.is_none()
        && program.shaders.bindings.is_empty()
}

impl Graphics {
    pub(in crate::win::d3d12) fn schedule_buffer_copies(&mut self, list: u64) {
        use memory::Operation::{Copy, Transition};
        static ENABLED: std::sync::LazyLock<bool> =
            std::sync::LazyLock::new(|| std::env::var("BLACK_TILE_COPY12").as_deref() == Ok("1"));
        // Lifetime hints use command indices. Leave those lists unchanged.
        if !*ENABLED || !self.lists[&list].discards.is_empty() {
            return;
        }
        let commands = &mut self.commands;
        let mut i = 1;
        while i < commands.len() {
            if !matches!(commands[i], Command::Memory(Copy { .. } | Transition(..))) {
                i += 1;
                continue;
            }
            let first = i;
            let mut copy = false;
            while let Some(Command::Memory(op @ (Copy { .. } | Transition(..)))) = commands.get(i) {
                copy |= matches!(op, Copy { .. });
                i += 1;
            }
            if !copy || !commands.get(i).is_some_and(independent_draw) {
                continue;
            }
            // Keep copies in order and bound the work for alternating
            // draws and transfers. No crossing a query, predicate or alias.
            let mut start = first;
            while start > 0 && first - start < 64 && independent_draw(&commands[start - 1]) {
                start -= 1;
            }
            if start < first && (start == 0 || !independent_draw(&commands[start - 1])) {
                commands[start..i].rotate_right(i - first);
            }
        }
    }

    // A recorded call holds a strong reference. Every mutation of the list's
    // pipeline state uses Arc::make_mut, so identity proves the IA, raster and
    // attachment checks have already passed. Root tables are independent.
    #[inline]
    pub(super) fn repeat_draw(&mut self, args: Args) -> CallResult<bool> {
        let (last, surface) = match self.commands.last() {
            Some(Command::Draw(call)) => (call, None),
            Some(Command::Surface(surfaces::Operation {
                action: surfaces::Action::Draw(call),
                key,
            })) => (call, Some(*key)),
            _ => return Ok(false),
        };
        let state = &self.pipeline.state;
        if !Arc::ptr_eq(&last.state, state) || self.commands.len() >= LIST_LIMIT {
            return Ok(false);
        }
        if let Some(Output::Primary(handle)) = state.target
            && (!self.is(Target, handle) || self.recorded_target != handle)
        {
            return Ok(false);
        }
        let Args {
            count,
            instances,
            first,
            indexed,
            ..
        } = args;
        if count == 0 || instances == 0 {
            return Ok(false);
        }
        // Reuse a previously requested index span only when the upload is
        // unchanged. DEFAULT memory has additional per-command validation.
        if indexed
            && (state.index.id == LOCAL
                || !matches!(&last.args,
            Draws::Direct(a) if a.indexed && a.first == first && a.count == count))
        {
            return Ok(false);
        }
        let program = state.graphics().unwrap();
        if !self.roots.adopt(&program.signature, false) {
            return Ok(false);
        }
        args.validate(state)?;
        let call = Call {
            instances: None,
            discard: 0,
            end_discard: false,
            tables: self.roots.tables(&program.plan)?,
            state: Arc::clone(state),
            args: Draws::Direct(args),
        };
        match surface {
            Some(key) => self.commands.push(key.draw(call)),
            None => self.commands.push(Command::Draw(call)),
        }
        Ok(true)
    }
}
