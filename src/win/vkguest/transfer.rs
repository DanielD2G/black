use super::{
    commands::{Command, range, stack, submit_command},
    runtime::Ids,
    *,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
    rc::Rc,
};

struct Mapping {
    base: u64,
    address: u64,
    range: Range<usize>,
}

#[derive(Debug, PartialEq, Eq)]
struct MappedCopy {
    memory: u64,
    range: Range<usize>,
    guest: usize,
}

impl Mapping {
    fn copy(&self, img: &Image, memory: u64, range: Range<usize>) -> Vk<MappedCopy> {
        if range.start < self.range.start || range.end > self.range.end {
            return Err(INVALID);
        }
        let address = self
            .address
            .checked_add((range.start - self.range.start) as u64)
            .ok_or(INVALID)?;
        let guest = img.writable(address, range.len()).map_err(|_| INVALID)?;
        Ok(MappedCopy {
            memory,
            range,
            guest,
        })
    }

    fn written(&self, binding: u64, [_, dst, len]: [u64; 3]) -> Option<Range<usize>> {
        // Recording checked the buffer bounds and binding checked the allocation.
        let start = (binding + dst) as usize;
        let end = start + len as usize;
        let overlap = start.max(self.range.start)..end.min(self.range.end);
        (!overlap.is_empty()).then_some(overlap)
    }
}

// Only combine ranges in the same allocation with the same guest translation.
// Each piece has already passed the guest permission checks.
fn coalesce(copies: &mut Vec<MappedCopy>) {
    copies.sort_unstable_by_key(|c| (c.memory, c.range.start));
    copies.dedup_by(|next, prev| {
        if next.memory != prev.memory
            || next.range.start > prev.range.end
            || next.guest != prev.guest + (next.range.start - prev.range.start)
        {
            return false;
        }
        prev.range.end = prev.range.end.max(next.range.end);
        true
    });
}

struct Allocation {
    host: backend::Memory,
    mapping: Option<Mapping>,
}

impl Allocation {
    fn sync(&mut self, img: &mut Image, upload: bool) -> Vk {
        if let Some(map) = &self.mapping {
            let guest = output(img, map.address, map.range.len())?;
            let host = &mut self.host.bytes()[map.range.clone()];
            if upload {
                host.copy_from_slice(guest);
            } else {
                guest.copy_from_slice(host);
            }
        }
        Ok(())
    }
}

struct Buffer {
    host: backend::Buffer,
    binding: Option<Binding>,
}

#[derive(Clone, Copy)]
struct Binding {
    memory: u64,
    offset: u64,
}

pub(super) struct Device {
    pub instance: u64,
    pub queue: u64,
    pub host: Rc<backend::Device>,
    available: u64,
    buffers: BTreeMap<u64, Buffer>,
    memory: BTreeMap<u64, Allocation>,
    pools: BTreeMap<u64, bool>,
    commands: BTreeMap<u64, Command>,
}

impl Device {
    pub fn new(instance: u64, queue: u64, host: Rc<backend::Device>, available: u64) -> Self {
        Self {
            instance,
            queue,
            host,
            available,
            buffers: BTreeMap::new(),
            memory: BTreeMap::new(),
            pools: BTreeMap::new(),
            commands: BTreeMap::new(),
        }
    }

    pub fn reject_command(&mut self, id: u64) -> bool {
        if let Some(command) = self.commands.get_mut(&id) {
            command.reject();
            return true;
        }
        false
    }

    fn mapped_ranges(&mut self, img: &mut Image, count: u32, addr: u64, upload: bool) -> Vk {
        if !(1..=4096).contains(&count) {
            return Err(INVALID);
        }
        let mut copies = Vec::with_capacity(count as usize);
        for r in read(img, addr, count as usize * 40)?.as_chunks::<40>().0 {
            if word(r, 0) != 6 || quad(r, 8) != 0 {
                return Err(INVALID);
            }
            let id = quad(r, 16);
            let mem = self.memory.get(&id).ok_or(INVALID)?;
            let map = mem.mapping.as_ref().ok_or(INVALID)?;
            let start = quad(r, 24);
            let len = match quad(r, 32) {
                u64::MAX => mem.host.size().checked_sub(start).ok_or(INVALID)?,
                n => n,
            };
            let range = range(start, len, mem.host.size())?;
            copies.push(map.copy(img, id, range)?);
        }
        self.sync_ranges(img, copies, upload);
        Ok(())
    }

    fn sync_ranges(&mut self, img: &mut Image, mut copies: Vec<MappedCopy>, upload: bool) {
        coalesce(&mut copies);
        for MappedCopy {
            memory,
            range,
            guest,
        } in copies
        {
            let guest = &mut img.mem[guest..guest + range.len()];
            let host = &mut self.memory.get_mut(&memory).unwrap().host.bytes()[range];
            if upload {
                host.copy_from_slice(guest);
            } else {
                guest.copy_from_slice(host);
            }
        }
    }

    pub fn has_command(&self, id: u64) -> bool {
        self.commands.contains_key(&id)
    }

    pub fn release_mappings(&self, system: &mut System) {
        for map in self.memory.values().filter_map(|m| m.mapping.as_ref()) {
            let _ = system.aligned_free(map.base);
        }
    }

    pub fn unmap(&mut self, img: &mut Image, id: u64, free: bool) -> Vk<Option<u64>> {
        if free {
            let Some(mem) = self.memory.remove(&id) else {
                return Ok(None);
            };
            self.available += mem.host.size();
            return Ok(mem.mapping.map(|m| m.base));
        }
        let mem = self.memory.get_mut(&id).ok_or(INVALID)?;
        mem.sync(img, true)?;
        Ok(mem.mapping.take().map(|m| m.base))
    }

    fn bound_buffer<'a>(
        buffers: &'a BTreeMap<u64, Buffer>,
        memory: &BTreeMap<u64, Allocation>,
        id: u64,
        usage: u32,
    ) -> Vk<(&'a backend::Buffer, Binding)> {
        let buffer = buffers.get(&id).ok_or(INVALID)?;
        let binding = buffer.binding.ok_or(INVALID)?;
        if buffer.host.usage & usage == 0 || !memory.contains_key(&binding.memory) {
            return Err(INVALID);
        }
        Ok((&buffer.host, binding))
    }

    fn copy_limits(&self, src: u64, dst: u64) -> Vk<(u64, u64)> {
        let (src, a) = Self::bound_buffer(&self.buffers, &self.memory, src, 1)?;
        let (dst, b) = Self::bound_buffer(&self.buffers, &self.memory, dst, 2)?;
        if a.memory == b.memory && a.offset < b.offset + dst.size && b.offset < a.offset + src.size
        {
            return Err(INVALID);
        }
        Ok((src.size, dst.size))
    }

    fn submit(&mut self, img: &mut Image, id: u64) -> Vk {
        let command = self.commands.get(&id).ok_or(INVALID)?;
        let mut copies = Vec::new();
        let mut touched = BTreeSet::new();
        let mut writes = Vec::new();
        for copy in command.executable()? {
            let (src, a) = Self::bound_buffer(&self.buffers, &self.memory, copy.src, 1)?;
            let (dst, b) = Self::bound_buffer(&self.buffers, &self.memory, copy.dst, 2)?;
            touched.insert(a.memory);
            touched.insert(b.memory);
            if let Some(map) = &self.memory[&b.memory].mapping
                && let Some(range) = map.written(b.offset, copy.region)
            {
                writes.push(map.copy(img, b.memory, range)?);
            }
            copies.push((src, dst, copy.region));
        }
        // A subsequent invalidate can observe any byte of these coherent
        // mappings. Upload them in full, but only copy GPU writes back.
        for key in touched {
            self.memory.get_mut(&key).unwrap().sync(img, true)?;
        }
        self.host.submit(&copies)?;
        self.commands.get_mut(&id).unwrap().submitted();
        self.sync_ranges(img, writes, false);
        Ok(())
    }

    pub fn transfer(&mut self, op: &str, cpu: &Cpu, img: &mut Image, ids: &mut Ids) -> Vk {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        match op {
            "vkCreateBuffer" if c == 0 => {
                let data = info(img, b, 56, 12)?;
                let size = quad(data, 24);
                let usage = word(data, 32);
                if size == 0 || size > backend::HEAP_LIMIT || self.buffers.len() >= 1024 {
                    return Err(-2);
                }
                if word(data, 16) != 0 || !(1..=3).contains(&usage) || word(data, 36) != 0 {
                    return Err(FEATURE);
                }
                let out = output(img, d, 8)?;
                let host = self.host.buffer(size, usage)?;
                let id = ids.issue()?;
                self.buffers.insert(
                    id,
                    Buffer {
                        host,
                        binding: None,
                    },
                );
                out.copy_from_slice(&id.to_le_bytes());
            }
            "vkDestroyBuffer" if c == 0 => {
                self.buffers.remove(&b);
            }
            "vkGetBufferMemoryRequirements" => {
                let buffer = &self.buffers.get(&b).ok_or(INVALID)?.host;
                let out = output(img, c, 24)?;
                out[..8].copy_from_slice(&buffer.required.to_le_bytes());
                out[8..16].copy_from_slice(&buffer.alignment.to_le_bytes());
                out[16..24].copy_from_slice(&1u64.to_le_bytes());
            }
            "vkAllocateMemory" if c == 0 => {
                let data = info(img, b, 32, 5)?;
                let size = quad(data, 16);
                if word(data, 24) != 0 {
                    return Err(INVALID);
                }
                if size == 0 || size > self.available {
                    return Err(-2);
                }
                if self.memory.len() >= backend::MAX_ALLOCATIONS {
                    return Err(-10);
                }
                let out = output(img, d, 8)?;
                let host = self.host.allocate(size)?;
                let id = ids.issue()?;
                self.memory.insert(
                    id,
                    Allocation {
                        host,
                        mapping: None,
                    },
                );
                self.available -= size;
                out.copy_from_slice(&id.to_le_bytes());
            }
            "vkBindBufferMemory" => {
                let buffer = self.buffers.get_mut(&b).ok_or(INVALID)?;
                let memory = &self.memory.get(&c).ok_or(INVALID)?.host;
                if buffer.binding.is_some() || !d.is_multiple_of(buffer.host.alignment) {
                    return Err(INVALID);
                }
                range(d, buffer.host.required, memory.size())?;
                self.host.bind(&buffer.host, memory, d)?;
                buffer.binding = Some(Binding {
                    memory: c,
                    offset: d,
                });
            }
            "vkCreateCommandPool" if c == 0 => {
                let data = info(img, b, 24, 39)?;
                let flags = word(data, 16);
                if flags & !3 != 0 || word(data, 20) != 0 {
                    return Err(FEATURE);
                }
                if self.pools.len() >= 64 {
                    return Err(-10);
                }
                let out = output(img, d, 8)?;
                let id = ids.issue()?;
                self.pools.insert(id, flags & 2 != 0);
                out.copy_from_slice(&id.to_le_bytes());
            }
            "vkDestroyCommandPool" if c == 0 => {
                self.commands.retain(|_, cmd| cmd.pool != b);
                self.pools.remove(&b);
            }
            "vkResetCommandPool" if (c as u32) <= 1 => {
                self.pools.get(&b).ok_or(INVALID)?;
                for cmd in self.commands.values_mut().filter(|cmd| cmd.pool == b) {
                    cmd.reset();
                }
            }
            "vkAllocateCommandBuffers" => {
                let data = info(img, b, 32, 40)?;
                let pool = quad(data, 16);
                let count = word(data, 28) as usize;
                self.pools.get(&pool).ok_or(INVALID)?;
                if word(data, 24) != 0 {
                    return Err(FEATURE);
                }
                if count == 0 || count + self.commands.len() > 256 {
                    return Err(INVALID);
                }
                let out = output(img, c, 8 * count)?;
                for slot in out.as_chunks_mut::<8>().0 {
                    let id = ids.issue()?;
                    self.commands.insert(id, Command::new(pool));
                    slot.copy_from_slice(&id.to_le_bytes());
                }
            }
            "vkFreeCommandBuffers" => {
                let count = c as u32 as usize;
                if count == 0 || count > 256 {
                    return Err(INVALID);
                }
                for slot in read(img, d, 8 * count)?.as_chunks::<8>().0 {
                    let id = quad(slot, 0);
                    if self.commands.get(&id).is_some_and(|cmd| cmd.pool == b) {
                        self.commands.remove(&id);
                    }
                }
            }
            "vkBeginCommandBuffer" | "vkResetCommandBuffer" | "vkEndCommandBuffer" => {
                let command = self.commands.get_mut(&a).ok_or(INVALID)?;
                let can_reset = *self.pools.get(&command.pool).ok_or(INVALID)?;
                match op {
                    "vkBeginCommandBuffer" => command.begin(img, b, can_reset)?,
                    "vkEndCommandBuffer" => command.end()?,
                    _ if can_reset && b as u32 <= 1 => command.reset(),
                    _ => return Err(INVALID),
                }
            }
            "vkCmdCopyBuffer" => {
                let limits = self.copy_limits(b, c);
                self.commands
                    .get_mut(&a)
                    .ok_or(INVALID)?
                    .record(img, cpu, limits)?;
            }
            "vkFlushMappedMemoryRanges" | "vkInvalidateMappedMemoryRanges" => {
                self.mapped_ranges(img, b as u32, c, op == "vkFlushMappedMemoryRanges")?;
            }
            "vkQueueSubmit" => {
                let command = submit_command(img, b as u32, c, d)?;
                self.submit(img, command)?;
            }
            _ => return Err(FEATURE),
        }
        Ok(())
    }
}

impl System {
    pub(super) fn vk_map(&mut self, cpu: &Cpu, img: &mut Image) -> Vk {
        let [device, id, offset, size] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        if stack(img, cpu, 40)? as u32 != 0 {
            return Err(FEATURE);
        }
        let out = stack(img, cpu, 48)?;
        output(img, out, 8)?;
        let mem = self
            .vkguest
            .devices
            .get(&device)
            .and_then(|d| d.memory.get(&id))
            .ok_or(INVALID)?;
        if mem.mapping.is_some() {
            return Err(-5);
        }
        let size = if size == u64::MAX {
            mem.host.size().checked_sub(offset).ok_or(-5)?
        } else {
            size
        };
        let range = range(offset, size, mem.host.size()).map_err(|_| -5)?;
        let bias = offset % backend::MAP_ALIGNMENT;
        let base = self
            .aligned_alloc(img, size + bias, backend::MAP_ALIGNMENT)
            .map_err(|_| -1)?;
        let address = base + bias;
        let mem = self
            .vkguest
            .devices
            .get_mut(&device)
            .unwrap()
            .memory
            .get_mut(&id)
            .unwrap();
        mem.mapping = Some(Mapping {
            base,
            address,
            range,
        });
        if let Err(error) = mem.sync(img, false) {
            mem.mapping = None;
            let _ = self.aligned_free(base);
            return Err(error);
        }
        output(img, out, 8)?.copy_from_slice(&address.to_le_bytes());
        Ok(())
    }
}

#[test]
fn writes_intersect_the_mapping_after_the_buffer_binding_offset() {
    let map = Mapping {
        base: 0,
        address: 0,
        range: 80..144,
    };
    assert_eq!(map.written(64, [0, 0, 16]), None);
    assert_eq!(map.written(64, [0, 0, 32]), Some(80..96));
    assert_eq!(map.written(64, [4, 32, 16]), Some(96..112));
    assert_eq!(map.written(64, [0, 64, 32]), Some(128..144));
    assert_eq!(map.written(64, [0, 80, 16]), None);
}

#[test]
fn mapped_copies_keep_gaps_and_distinct_mappings() {
    let part = |memory, range, guest| MappedCopy {
        memory,
        range,
        guest,
    };
    let mut copies = vec![
        part(2, 0..8, 128),
        part(1, 16..32, 80),
        part(1, 0..8, 64),
        part(1, 4..16, 68),
        part(1, 4..16, 68),
        part(1, 8..12, 72),
        part(1, 36..40, 100),
        part(1, 40..44, 256),
    ];
    coalesce(&mut copies);
    assert_eq!(
        copies,
        [
            part(1, 0..32, 64),
            part(1, 36..40, 100),
            part(1, 40..44, 256),
            part(2, 0..8, 128),
        ]
    );
}
