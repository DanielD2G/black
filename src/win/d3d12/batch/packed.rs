// This writer is owned by a single command list. An unchanged draw following
// the same root slot contributes one byte straight to the GPU selector block.
// Keep short or heterogeneous sequences in their original form.
use super::*;

#[derive(Default)]
pub(crate) struct Writer {
    pub(in crate::win::d3d12) instances: u32,
    pub(in crate::win::d3d12) ops: Vec<Packet>,
    pub(in crate::win::d3d12) bundle: bool,
    pub(crate) queries: query::Open,
}

#[derive(Clone, Copy, PartialEq)]
pub(in crate::win::d3d12) struct Geometry(pub [u32; 3], pub bool, pub i32);

#[derive(Clone)]
pub(crate) struct Run {
    pub(in crate::win::d3d12) geometry: Geometry,
    pub(in crate::win::d3d12) slot: u64,
    pub(in crate::win::d3d12) handles: [u64; 4],
    pub(in crate::win::d3d12) used: usize,
    pub(in crate::win::d3d12) indices: Vec<u8>,
}

impl Run {
    #[inline]
    fn add(&mut self, handle: u64) -> bool {
        if self.indices.len() == pipeline::BATCH {
            return false;
        }
        let lane = match self.handles[..self.used].iter().position(|&h| h == handle) {
            Some(i) => i,
            None if self.used == self.handles.len() => return false,
            None => {
                self.handles[self.used] = handle;
                self.used += 1;
                self.used - 1
            }
        };
        self.indices.push(lane as u8);
        true
    }
}

impl Writer {
    #[inline]
    pub(crate) fn push(&mut self, packet: Packet) {
        if !self.bundle
            && let Packet::Draw(args @ [_, 1, _], indexed, base, 0) = packet
            && args[0] != 0
            && self.extend_run(Geometry(args, indexed, base))
        {
            return;
        }
        self.ops.push(packet);
    }

    #[inline]
    fn extend_run(&mut self, geometry: Geometry) -> bool {
        use Method::SetGraphicsRootDescriptorTable as Table;
        let Some((Packet::Root(Table, [slot, handle, _]), previous)) = self.ops.split_last_mut()
        else {
            return false;
        };
        if let Some(Packet::Instances(run)) = previous.last_mut() {
            if run.slot == *slot && run.geometry == geometry && run.add(*handle) {
                self.instances = run.indices.len() as u32;
                self.ops.pop();
                return true;
            }
            return false;
        }
        let [
            ..,
            Packet::Root(Table, [s, a, _]),
            Packet::Draw(args, indexed, base, 0),
            Packet::Root(Table, [t, b, _]),
            Packet::Draw(args2, indexed2, base2, 0),
        ] = previous
        else {
            return false;
        };
        if s != slot
            || t != slot
            || geometry != Geometry(*args, *indexed, *base)
            || geometry != Geometry(*args2, *indexed2, *base2)
        {
            return false;
        }
        let mut run = Box::new(Run {
            slot: *slot,
            handles: [0; 4],
            used: 0,
            geometry,
            indices: Vec::with_capacity(64),
        });
        for table in [*a, *b, *handle] {
            run.add(table);
        }
        self.ops.truncate(self.ops.len() - 5);
        self.ops.push(Packet::Instances(run));
        true
    }

    #[cfg(test)]
    pub(crate) fn as_slice(&self) -> &[Packet] {
        &self.ops
    }

    #[cfg(test)]
    pub(crate) fn as_ptr(&self) -> *const Packet {
        self.ops.as_ptr()
    }

    pub(crate) fn bundles(&self) -> bool {
        self.bundle
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    /// Takes the packets out of a recording that goes on.
    pub(in crate::win::d3d12) fn take(&mut self) -> Vec<Packet> {
        self.instances = 0;
        std::mem::take(&mut self.ops)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_order_and_geometry_changes_split_instance_blocks() {
        let mut writer = Writer::default();
        let mut expected = Vec::new();
        for (i, handle) in [2, 1, 2, 3, 1, 4, 2, 5, 5, 5, 6, 2, 3, 2, 1, 0]
            .into_iter()
            .enumerate()
        {
            let base = if i < 11 { -1 } else { 2 };
            let slot = if i < 14 { 9 } else { 5 };
            expected.push((slot, handle, base));
            writer.push(Packet::Root(
                Method::SetGraphicsRootDescriptorTable,
                [slot, handle, 0],
            ));
            writer.push(Packet::Draw([12, 1, 2], true, base, 0));
        }
        let mut actual = Vec::new();
        let mut packets = writer.ops.into_iter();
        while let Some(packet) = packets.next() {
            match packet {
                Packet::Instances(run) => {
                    actual.extend(
                        run.indices
                            .iter()
                            .map(|&i| (run.slot, run.handles[i as usize], run.geometry.2)),
                    );
                }
                Packet::Root(_, [slot, handle, _]) => {
                    let Some(Packet::Draw(_, _, base, _)) = packets.next() else {
                        panic!()
                    };
                    actual.push((slot, handle, base));
                }
                _ => panic!(),
            }
        }
        assert_eq!(actual, expected);
    }
}
