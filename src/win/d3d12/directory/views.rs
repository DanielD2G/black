//! Descriptors that the device has already checked. Many guest threads write
//! the same views of the same resources in every frame, and only one of them
//! can own the device. The others repeat its answer, until the resource dies.
use super::*;
use std::collections::BTreeMap;

pub(in crate::win::d3d12) type Encoded = [u8; crate::win::DESCRIPTOR_BYTES12 as usize];

const SHARDS: usize = 32;
/// More views than this of one resource mean that few of them repeat.
const VIEWS: usize = 512;
const NULL_CBV: [u32; 3] = [0; 3];

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::win::d3d12) enum Use {
    Read,
    Write,
    Color,
    Depth,
}

/// A view description, or none for the default view of the resource, with the
/// resource that holds its counter.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::win::d3d12) struct Key {
    target: Use,
    counter: u64,
    desc: Option<[u32; 10]>,
}

impl Key {
    pub(in crate::win::d3d12) fn new(target: Use, desc: Option<[u32; 10]>) -> Self {
        let desc = desc.map(|mut desc| {
            // Programs leave whatever the stack held in the words that the
            // dimension of the view does not use.
            let used = target.words(desc[1]);
            desc[used..].fill(0);
            if target == Use::Read {
                desc[3] = 0;
            }
            desc
        });
        Self {
            target,
            counter: 0,
            desc,
        }
    }

    pub(in crate::win::d3d12) fn counted(mut self, counter: u64) -> Self {
        self.counter = counter;
        self
    }
}

impl Use {
    /// How many words of a description mean something for a dimension.
    fn words(self, dimension: u32) -> usize {
        match (self, dimension) {
            (Self::Read, 1 | 3 | 10) => 9,
            (Self::Read, 2 | 8 | 9) => 7,
            (Self::Read, 4) => 8,
            (Self::Read, 6) => 4,
            (Self::Read, 7) => 6,
            (Self::Write, 1) => 9,
            (Self::Write | Self::Color, 2) => 3,
            (Self::Write | Self::Color, 3 | 8) => 5,
            (Self::Write | Self::Color, 4) => 4,
            (Self::Write | Self::Color, 5) => 6,
            (Self::Color, 1) => 5,
            (Self::Color, 6) => 2,
            (Self::Color, 7) => 4,
            (Self::Depth, 1 | 3) => 4,
            (Self::Depth, 2 | 4) => 6,
            (Self::Depth, 5) => 3,
            (Self::Depth, 6) => 5,
            (Self::Read | Self::Write, _) => 10,
            _ => 6,
        }
    }
}

/// The views of each resource.
type Shard = RwLock<Numbers<u64, Numbers<Key, Encoded>>>;

/// A live buffer has one base address. Placed buffers can share it, in which
/// case only the longest one answers for constant views. Keep its handle in
/// the reverse index so replacing any other object need not walk all buffers.
#[derive(Default)]
struct Buffers {
    by_base: BTreeMap<u64, (u64, u64)>,
    by_handle: Numbers<u64, u64>,
}

#[derive(Default)]
pub(in crate::win::d3d12) struct Views {
    resources: [Shard; SHARDS],
    buffers: RwLock<Buffers>,
    heaps: RwLock<Numbers<u64, [u64; 2]>>,
    addresses: RwLock<Numbers<u64, u64>>,
    /// The resources that have views with a counter in another one.
    counters: RwLock<Numbers<u64, Vec<u64>>>,
}

impl Views {
    fn shard(&self, handle: u64) -> &Shard {
        &self.resources[(handle >> 4) as usize % SHARDS]
    }

    pub(super) fn forget(&self, handle: u64) {
        self.shard(handle).write().unwrap().remove(&handle);
        self.heaps.write().unwrap().remove(&handle);
        self.addresses.write().unwrap().remove(&handle);
        let counted = self.counters.write().unwrap().remove(&handle);
        for owner in counted.into_iter().flatten() {
            if let Some(views) = self.shard(owner).write().unwrap().get_mut(&owner) {
                views.retain(|key, _| key.counter != handle);
            }
        }
        let mut buffers = self.buffers.write().unwrap();
        if let Some(base) = buffers.by_handle.remove(&handle) {
            buffers.by_base.remove(&base);
        }
    }

    pub(in crate::win::d3d12) fn learn(&self, handle: u64, key: Key, encoded: Encoded) {
        if key.counter != 0 {
            let mut counters = self.counters.write().unwrap();
            let owners = counters.entry(key.counter).or_default();
            if !owners.contains(&handle) {
                owners.push(handle);
            }
        }
        let mut shard = self.shard(handle).write().unwrap();
        let views = shard.entry(handle).or_default();
        if views.len() >= VIEWS {
            views.clear();
        }
        views.insert(key, encoded);
    }

    pub(in crate::win::d3d12) fn learn_buffer(&self, base: u64, len: u64, handle: u64) {
        let end = base + len;
        let known = |b: &Buffers| b.by_base.get(&base).is_some_and(|v| v.0 >= end);
        if known(&self.buffers.read().unwrap()) {
            return;
        }
        let mut buffers = self.buffers.write().unwrap();
        if known(&buffers) {
            return;
        }
        if let Some((_, previous)) = buffers.by_base.insert(base, (end, handle)) {
            buffers.by_handle.remove(&previous);
        }
        buffers.by_handle.insert(handle, base);
    }

    pub(in crate::win::d3d12) fn learn_heap(&self, handle: u64, starts: [u64; 2]) {
        self.heaps.write().unwrap().insert(handle, starts);
    }

    pub(in crate::win::d3d12) fn heap_start(&self, handle: u64, gpu: bool) -> Option<u64> {
        Some(self.heaps.read().ok()?.get(&handle)?[usize::from(gpu)])
    }

    pub(in crate::win::d3d12) fn learn_address(&self, handle: u64, address: u64) {
        self.addresses.write().unwrap().insert(handle, address);
    }

    pub(in crate::win::d3d12) fn address(&self, handle: u64) -> Option<u64> {
        self.addresses.read().ok()?.get(&handle).copied()
    }

    /// The destination, its heap type and the contents of a descriptor.
    pub(in crate::win::d3d12) fn encode(
        &self,
        cpu: &Cpu,
        method: &str,
    ) -> Option<(u32, u64, Encoded)> {
        let [b, c, d] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let desc = |addr| -> Option<Option<[u32; 10]>> {
            Some(if addr == 0 {
                None
            } else {
                Some(read(cpu, addr)?)
            })
        };
        let output = |addr| -> Option<Option<[u32; 10]>> {
            Some(if addr == 0 {
                None
            } else {
                Some(padded(read(cpu, addr)?))
            })
        };
        let view = |key: Key| -> Option<Encoded> {
            self.shard(b).read().ok()?.get(&b)?.get(&key).copied()
        };
        Some(match method {
            "CreateShaderResourceView" => (0, d, view(Key::new(Use::Read, desc(c)?))?),
            "CreateRenderTargetView" => (2, d, view(Key::new(Use::Color, output(c)?))?),
            "CreateDepthStencilView" => (3, d, view(Key::new(Use::Depth, output(c)?))?),
            "CreateUnorderedAccessView" => {
                let [lo, hi] = read(cpu, cpu.gpr[4].checked_add(40)?)?;
                let dst = u64::from(lo) | u64::from(hi) << 32;
                (0, dst, view(Key::new(Use::Write, desc(d)?).counted(c))?)
            }
            "CreateConstantBufferView" => {
                let words = if b == 0 { NULL_CBV } else { read(cpu, b)? };
                (0, c, self.constants(words, b != 0)?)
            }
            "CreateSampler" => {
                let data = read::<13>(cpu, b)?;
                roots::check_sampler(&data).ok()?;
                (1, c, sampler(&data))
            }
            _ => return None,
        })
    }

    fn constants(&self, [lo, hi, len]: [u32; 3], given: bool) -> Option<Encoded> {
        let va = u64::from(lo) | u64::from(hi) << 32;
        if (va, len) != (0, 0) {
            if !(256..=65536).contains(&len) || len % 256 != 0 || !va.is_multiple_of(256) {
                return None;
            }
            // An alias inside this buffer may be another resource, but any one
            // that covers the range makes the view valid.
            let buffers = self.buffers.read().ok()?;
            let (_, &(end, _)) = buffers.by_base.range(..=va).next_back()?;
            if va.checked_add(len.into())? > end {
                return None;
            }
        }
        Some(constants(given.then_some((va, len))))
    }
}

/// Output views have shorter descriptions than those of shaders.
pub(in crate::win::d3d12) fn padded(desc: [u32; 6]) -> [u32; 10] {
    let mut words = [0; 10];
    words[..6].copy_from_slice(&desc);
    words
}

fn read<const N: usize>(cpu: &Cpu, addr: u64) -> Option<[u32; N]> {
    batch_args::read(&cpu.fast, addr)
}

pub(in crate::win::d3d12) fn constants(view: Option<(u64, u32)>) -> Encoded {
    let mut encoded = [0; crate::win::DESCRIPTOR_BYTES12 as usize];
    encoded[0] = 3;
    if let Some((va, len)) = view {
        encoded[8..16].copy_from_slice(&va.to_le_bytes());
        encoded[16..20].copy_from_slice(&len.to_le_bytes());
    }
    encoded
}

pub(in crate::win::d3d12) fn sampler(data: &[u32; 13]) -> Encoded {
    let mut encoded = [0; crate::win::DESCRIPTOR_BYTES12 as usize];
    encoded[0] = 4;
    for (dst, w) in encoded[4..].as_chunks_mut::<4>().0.iter_mut().zip(data) {
        dst.copy_from_slice(&w.to_le_bytes());
    }
    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Guest words behind a context, as a recording thread sees them.
    fn cpu(mem: &mut [u32]) -> Cpu {
        let mut cpu = Cpu::default();
        cpu.fast.base = 4096;
        cpu.fast.mem = mem.as_mut_ptr() as usize;
        cpu.fast.len = std::mem::size_of_val(mem);
        cpu
    }

    #[test]
    fn a_view_answers_for_its_exact_description_until_the_resource_dies() {
        let mut mem = [0u32; 32];
        mem[..10].copy_from_slice(&[28, 4, 5768, 0, 0, 1, 0, 0, 0, 0]);
        let mut cpu = cpu(&mut mem);
        let views = Views::default();
        let op = "CreateShaderResourceView";
        let desc = [28, 4, 5768, 0, 0, 1, 0, 0, 0, 0];
        (cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]) = (0x70, 4096, 0x9000);
        assert_eq!(views.encode(&cpu, op), None);
        views.learn(0x70, Key::new(Use::Read, Some(desc)), [7; 64]);
        assert_eq!(views.encode(&cpu, op), Some((0, 0x9000, [7; 64])));
        // Another use, description or resource is another question.
        assert_eq!(views.encode(&cpu, "CreateUnorderedAccessView"), None);
        cpu.gpr[8] = 0;
        assert_eq!(views.encode(&cpu, op), None);
        cpu.gpr[8] = 4096;
        std::hint::black_box(&mut mem)[5] = 2;
        assert_eq!(views.encode(&cpu, op), None);
        std::hint::black_box(&mut mem)[5] = 1;
        cpu.gpr[2] = 0x80;
        assert_eq!(views.encode(&cpu, op), None);
        cpu.gpr[2] = 0x70;
        views.learn_heap(0x70, [1, 2]);
        assert_eq!(views.heap_start(0x70, true), Some(2));
        views.forget(0x70);
        assert_eq!(views.encode(&cpu, op), None);
        assert_eq!(views.heap_start(0x70, true), None);
    }

    #[test]
    fn unused_words_do_not_tell_views_apart_and_a_counter_ends_its_views() {
        let mut mem = [0u32; 32];
        let mut cpu = cpu(&mut mem);
        let views = Views::default();
        (cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]) = (0x70, 4096, 0x9000);
        views.learn(
            0x70,
            Key::new(Use::Color, Some(padded([28, 4, 1, 0, 9, 9]))),
            [1; 64],
        );
        let mut look = |op: &str, desc: [u32; 6]| {
            std::hint::black_box(&mut mem)[..6].copy_from_slice(&desc);
            views.encode(&cpu, op).map(|v| (v.0, v.2[0]))
        };
        let color = "CreateRenderTargetView";
        assert_eq!(look(color, [28, 4, 1, 0, 3, 7]), Some((2, 1)));
        assert_eq!(look(color, [28, 4, 2, 0, 9, 9]), None);
        assert_eq!(look(color, [28, 5, 1, 0, 9, 9]), None);
        assert_eq!(look("CreateDepthStencilView", [28, 4, 1, 0, 9, 9]), None);

        let desc = [0, 1, 0, 0, 4, 16, 0, 0, 0, 5];
        let key = Key::new(Use::Write, Some(desc));
        views.learn(0x70, key.counted(0x90), [2; 64]);
        views.learn(0x70, key, [3; 64]);
        let known = |key| views.shard(0x70).read().unwrap()[&0x70].contains_key(&key);
        assert!(known(key) && known(key.counted(0x90)));
        views.forget(0x90);
        assert!(known(key) && !known(key.counted(0x90)));
        views.learn_address(0x70, 0x1_0000);
        assert_eq!(views.address(0x70), Some(0x1_0000));
        views.forget(0x70);
        assert_eq!(views.address(0x70), None);
    }

    // The map takes the bucket from the low bits and the tag from the top seven.
    #[test]
    fn views_that_differ_in_one_word_spread_over_buckets_and_tags() {
        use std::hash::{BuildHasher, BuildHasherDefault};
        let state = BuildHasherDefault::<crate::hash::Number>::default();
        let ranges = |i| Some([41, 1, 5768, 0, i * 64, 0, 64, 0, 0, 0]);
        let slices = |i| Some([28, 5, i % 16, i / 16 % 64, 1, i / 1024, 0, 0, 0, 0]);
        let descs: [(Use, &dyn Fn(u32) -> _); 2] = [(Use::Read, &ranges), (Use::Write, &slices)];
        for (target, desc) in descs {
            let mut buckets = vec![0u32; 1024];
            let mut tags = [0u32; 128];
            for i in 0..4096 {
                let hash = state.hash_one(Key::new(target, desc(i)));
                buckets[(hash & 1023) as usize] += 1;
                tags[(hash >> 57) as usize] += 1;
            }
            assert!(*buckets.iter().max().unwrap() <= 20);
            assert!(*tags.iter().max().unwrap() <= 96);
        }
    }

    #[test]
    fn constant_views_need_a_living_buffer_that_covers_them() {
        let mut mem = [0u32; 32];
        let mut cpu = cpu(&mut mem);
        let views = Views::default();
        let op = "CreateConstantBufferView";
        cpu.gpr[8] = 0x9000;
        assert_eq!(views.encode(&cpu, op), Some((0, 0x9000, constants(None))));
        cpu.gpr[2] = 4096;
        let mut look = |va: u32, len: u32| {
            mem[..3].copy_from_slice(&[va, 0, len]);
            views.encode(&cpu, op).map(|v| v.2)
        };
        assert_eq!(look(0x2_0000, 256), None);
        views.learn_buffer(0x2_0000, 0x800, 5);
        views.learn_buffer(0x2_0000, 0x400, 6);
        assert_eq!(look(0x2_0700, 256), Some(constants(Some((0x2_0700, 256)))));
        for (va, len) in [
            (0x2_0700, 512),
            (0x2_0710, 256),
            (0x1_ff00, 256),
            (0x2_0000, 128),
            (0x2_0000, 0),
        ] {
            assert_eq!(look(va, len), None);
        }
        views.forget(5);
        assert_eq!(look(0x2_0700, 256), None);
    }

    #[test]
    fn forgetting_a_shorter_alias_preserves_the_longer_buffer() {
        let views = Views::default();
        let covers = |va| views.constants([va, 0, 256], true).is_some();
        views.learn_buffer(0x10000, 512, 5);
        views.learn_buffer(0x10000, 1024, 6);
        views.learn_buffer(0x10000, 256, 7);
        views.forget(5);
        views.forget(7);
        assert!(covers(0x10300));

        // The old handle can be reused at another address.
        views.learn_buffer(0x20000, 256, 5);
        views.forget(6);
        assert!(!covers(0x10000) && covers(0x20000));
        views.forget(5);
        assert!(!covers(0x20000));
    }
}
