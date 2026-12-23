use super::*;

impl Graphics {
    pub(super) fn command_error(&self, ptr: u64, method: &str) -> Option<String> {
        let kind = [Queue, Allocator, List, Fence, QueryHeap, Indirect]
            .into_iter()
            .find(|&kind| self.is(kind, ptr))?;
        let &(slot, _) = kind.methods().iter().find(|(_, name)| *name == method)?;
        Some(format!(
            "unsupported D3D12 {kind:?} slot={slot} method={method} or invalid arguments"
        ))
    }
}

#[test]
fn command_vtables_have_no_gaps_after_get_device() {
    for (kind, end) in [(Queue, 19), (List, 81), (Allocator, 9), (Fence, 12)] {
        assert!(kind.methods().iter().map(|entry| entry.0).eq(8..end));
    }
}

impl Kind {
    pub(super) fn validate_child(
        self,
        image: &mut Image,
        iid: u64,
        out: u64,
        valid: bool,
    ) -> Result<Option<u64>> {
        if out != 0 {
            image.put64(out, 0)?;
        }
        if !valid || iid == 0 {
            return Ok(Some(dxgi::INVALID_ARG));
        }
        let p = image.offset(iid, 16)?;
        if !self.supports(u128::from_le_bytes(
            image.mem[p..p + 16].try_into().unwrap(),
        )) {
            return Ok(Some(0x80004002));
        }
        Ok((out == 0).then_some(1))
    }
}

impl System {
    pub(super) fn command_child(
        &mut self,
        image: &mut Image,
        kind: Kind,
        iid: u64,
        out: u64,
    ) -> Result<u64> {
        let refs = self.gpu12.objects[Device as usize]
            .refs
            .checked_add(1)
            .ok_or("D3D12 device reference overflow")?;
        let handle = self.child12(image, kind, iid, out)?;
        self.gpu12.objects[Device as usize].refs = refs;
        Ok(handle)
    }

    pub(super) fn release_command_child(&mut self, handle: u64) -> Result<()> {
        let g = &mut self.gpu12;
        g.names.remove(&handle);
        g.memory.priorities.remove(&handle);
        let device = &mut g.objects[Device as usize];
        device.refs = device
            .refs
            .checked_sub(1)
            .ok_or("D3D12 device reference underflow")?;
        if device.refs == 0 {
            g.names.remove(&device.address);
        }
        self.free(handle);
        Ok(())
    }
}

const UNORDERED: u32 = 8;
const STREAM_OUT: u32 = 0x100;
const COPY_DEST: u32 = 0x400;

impl Command {
    /// Whether later shaders may depend on earlier ones. Without a barrier
    /// between them, D3D12 lets draws and dispatches run in any order.
    pub(super) fn orders(&self) -> bool {
        !matches!(
            self,
            Command::Draw(_)
                | Command::Dispatch(_)
                | Command::Indirect(_)
                | Command::Surface(surfaces::Operation {
                    action: surfaces::Action::Draw(_),
                    ..
                })
        )
    }

    /// Whether later commands may read what shaders wrote through a bound heap.
    pub(super) fn ends_writes(&self) -> bool {
        use surfaces::Action;
        match self {
            Command::GlobalUav | Command::Alias(_) => true,
            Command::Memory(memory::Operation::Transition(_, before, _)) => before & UNORDERED != 0,
            Command::Surface(op) => match op.action {
                Action::Transition(before, _) => before & UNORDERED != 0,
                Action::Uav | Action::Partial(_) => true,
                _ => false,
            },
            _ => false,
        }
    }

    /// Whether later commands may write what shaders read before.
    pub(super) fn ends_reads(&self) -> bool {
        match self {
            Command::GlobalUav | Command::Alias(_) => true,
            Command::Memory(memory::Operation::Transition(_, _, after)) => {
                after & (UNORDERED | STREAM_OUT | COPY_DEST) != 0
            }
            // Other writes to an image change its layout, which waits by itself.
            Command::Surface(op) => match op.action {
                surfaces::Action::Transition(_, after) | surfaces::Action::Partial(after) => {
                    after & UNORDERED != 0
                }
                _ => false,
            },
            _ => false,
        }
    }

    pub(super) fn suppressed(&self, skip: bool) -> bool {
        use surfaces::Action;
        skip && matches!(
            self,
            Command::Draw(_)
                | Command::Dispatch(_)
                | Command::Indirect(_)
                | Command::Region(_)
                | Command::Resolve(_)
                | Command::Tiles(_)
                | Command::Memory(
                    memory::Operation::Copy { .. } | memory::Operation::Texture { .. }
                )
                | Command::Surface(surfaces::Operation {
                    action: Action::Draw(_) | Action::Transfer(_) | Action::CopyImage { .. },
                    ..
                })
        )
    }
}

impl Graphics {
    pub(super) fn predicate(&mut self, buffer: u64, offset: u64, op: u32) -> Result<()> {
        let predicate = if buffer == 0 {
            None
        } else {
            if !offset.is_multiple_of(8) || op > 1 || self.lists[&self.current].kind == 3 {
                return Err("invalid D3D12 predication".into());
            }
            let slice = self.memory.argument_slice(buffer, offset, 8)?;
            if let Some(scope) = &self.lists[&self.current].occlusion
                && slice.local(&self.memory)
            {
                scope.split();
            }
            Some((slice, op == 1))
        };
        self.record(Command::Predicate(predicate))
    }
}
