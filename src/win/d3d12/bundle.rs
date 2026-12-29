use super::*;

impl Graphics {
    // Bundles inherit the caller's attachments and root bindings. Capture
    // stack-backed arguments now, then replay them against the direct list.
    pub(super) fn bundle_command(
        &mut self,
        method: Method,
        cpu: &Cpu,
        image: &Image,
    ) -> Result<bool> {
        let list = self.lists.get_mut(&self.current).unwrap();
        let packets = &mut list.bundle;
        let [b, c, d] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let stack = cpu.gpr[4].checked_add(40).ok_or("D3D12 bundle stack")?;
        if packets.len() >= 65536 {
            return Err("full D3D12 bundle".into());
        }
        match method {
            Method::SetPipelineState | Method::IASetPrimitiveTopology | Method::OMSetStencilRef => {
                packets.push(Packet::State(method, b))
            }
            Method::DrawInstanced | Method::DrawIndexedInstanced => {
                let indexed = method == Method::DrawIndexedInstanced;
                let (base, start) = if indexed {
                    let [base, _, start, _] = words(image, stack)?;
                    (base as i32, start)
                } else {
                    (0, image.read64(stack)? as u32)
                };
                packets.push(Packet::Draw(
                    [b as u32, c as u32, d as u32],
                    indexed,
                    base,
                    start,
                ));
            }
            Method::IASetVertexBuffers if d == 0 => {}
            Method::IASetVertexBuffers => {
                let first = b as u32 as usize;
                let Some(count) = kept_views(first, c as u32 as usize) else {
                    return Err("invalid bundle vertex buffers".into());
                };
                let at = image.offset(d, count * 16)?;
                Packet::vertices(
                    first,
                    count,
                    |i| {
                        std::array::from_fn(|j| {
                            let p = at + i * 16 + j * 4;
                            u32::from_le_bytes(image.mem[p..p + 4].try_into().unwrap())
                        })
                    },
                    |packet| packets.push(packet),
                );
            }
            Method::IASetIndexBuffer => {
                let (va, view) = if b == 0 {
                    (0, [0, 0])
                } else {
                    (image.read64(b)?, words(image, b + 8)?)
                };
                packets.push(Packet::Index(va, view));
            }
            Method::SetGraphicsRoot32BitConstants | Method::SetComputeRoot32BitConstants => {
                let start = image.read64(stack)? as u32;
                let count = c as u32;
                if start > 64 || count > 64 - start {
                    return Err("invalid D3D12 bundle constants".into());
                }
                let at = image.offset(d, count as usize * 4)?;
                Packet::constants(
                    method,
                    b as u32,
                    start,
                    count as usize,
                    |i| {
                        let p = at + i * 4;
                        u32::from_le_bytes(image.mem[p..p + 4].try_into().unwrap())
                    },
                    |packet| packets.push(packet),
                );
            }
            _ if method.root().is_some() => packets.push(Packet::Root(method, [b, c, d])),
            _ => return Ok(false),
        }
        Ok(true)
    }

    pub(super) fn execute_bundle(&mut self, ptr: u64) -> Result<()> {
        if self.lists[&self.current].kind != 0 {
            return Err("D3D12 bundle requires a direct list".into());
        }
        let list = self
            .lists
            .get_mut(&ptr)
            .filter(|l| {
                l.kind == 1
                    && !l.recording
                    && !l.invalid
                    && self
                        .allocators
                        .get(&l.allocator)
                        .is_some_and(|p| p.generation == l.generation)
            })
            .ok_or("stale or open D3D12 bundle")?;
        let packets = std::mem::take(&mut list.bundle);
        // The bundle has already passed Close, even when the dispatcher closed it.
        let parent = self.current;
        let late = std::mem::replace(&mut self.lists.get_mut(&parent).unwrap().late, true);
        let result = self.replay(parent, packets.iter().cloned());
        self.lists.get_mut(&parent).unwrap().late = late;
        self.lists.get_mut(&ptr).unwrap().bundle = packets;
        result
    }
}
