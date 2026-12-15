use super::*;
use std::sync::LazyLock;

pub(super) fn count() -> u32 {
    static COUNT: LazyLock<u32> = LazyLock::new(|| {
        let available = std::thread::available_parallelism().map_or(1, |n| n.get().min(64) as u32);
        std::env::var("BLACK_PROCESSORS")
            .ok()
            .and_then(|s| s.parse::<u32>().ok())
            .map_or(available, |limit| limit.clamp(1, available))
    });
    *COUNT
}

pub(super) fn mask() -> u64 {
    u64::MAX >> (64 - count())
}

fn numa_write(img: &mut Image, out: u64, bytes: &[u8]) -> Result<u64> {
    let Ok(offset) = img.writable(out, bytes.len()) else {
        set_error(img, if out == 0 { 87 } else { 998 })?;
        return Ok(0);
    };
    img.mem[offset..offset + bytes.len()].copy_from_slice(bytes);
    Ok(1)
}

pub(super) fn highest_node(img: &mut Image, out: u64) -> Result<u64> {
    numa_write(img, out, &[0; 4])
}

pub(super) fn node_mask(img: &mut Image, node: u64, out: u64, extended: bool) -> Result<u64> {
    let number = if extended {
        node as u16
    } else {
        node as u8 as u16
    };
    if number != 0 {
        set_error(img, 87)?;
        return Ok(0);
    }
    let mut affinity = [0; 16];
    affinity[..8].copy_from_slice(&mask().to_le_bytes());
    numa_write(img, out, &affinity[..if extended { 16 } else { 8 }])
}

pub(super) fn processor_node(
    img: &mut Image,
    processor: u64,
    out: u64,
    extended: bool,
) -> Result<u64> {
    let valid = if extended {
        let Ok(p) = img.offset(processor, 4) else {
            set_error(img, if processor == 0 { 87 } else { 998 })?;
            return Ok(0);
        };
        matches!(img.mem[p..p+4], [0,0,number,0] if u32::from(number) < count())
    } else {
        u32::from(processor as u8) < count()
    };
    let bytes = if valid { [0; 2] } else { [0xff; 2] };
    let written = numa_write(img, out, &bytes[..if extended { 2 } else { 1 }])?;
    if written != 0 && !valid {
        set_error(img, 87)?;
        return Ok(0);
    }
    Ok(written)
}

#[test]
fn numa_consistent_with_advertised_topology_and_x64_widths() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let out = img.stack - 128;
    let input = out + 48;
    let topology = Topology::new(count(), true);
    img.put64(out + 8, u64::MAX).unwrap();
    assert_eq!(node_mask(&mut img, 256, out, false), Ok(1));
    assert_eq!(img.read64(out), Ok(mask()));
    assert_eq!(img.read64(out + 8), Ok(u64::MAX));
    assert_eq!(node_mask(&mut img, 256, out, true), Ok(0));
    assert_eq!(img.read64(out + 8), Ok(u64::MAX));
    assert_eq!(node_mask(&mut img, 0, out, true), Ok(1));
    let p = img.offset(out, 16).unwrap();
    assert_eq!(&img.mem[p..p + 16], &topology.records(1)[32..]);
    for cpu in 0..count() {
        img.put64(input, u64::from(cpu) << 16).unwrap();
        assert_eq!(processor_node(&mut img, input, out, true), Ok(1));
        assert_eq!(img.read64(out).unwrap() as u16, 0);
    }
    for invalid in [u64::from(count()) << 16, 1, 1 << 24] {
        img.put64(input, invalid).unwrap();
        assert_eq!(processor_node(&mut img, input, out, true), Ok(0));
        assert_eq!(img.read64(out).unwrap() as u16, 0xffff);
        assert_eq!(img.read64(img.teb + 0x68).unwrap() as u32, 87);
    }
    let base = img.base;
    assert_eq!(node_mask(&mut img, 0, base, false), Ok(0));
    assert_eq!(img.read64(img.teb + 0x68).unwrap() as u32, 998);
}

pub(crate) const CACHES: [(u8, u32, u32); 3] = [(1, 1, 32), (1, 2, 32), (2, 0, 512)];

struct Topology {
    data: Vec<u8>,
    offsets: [usize; 6],
}

impl Topology {
    fn new(cpus: u32, extended: bool) -> Self {
        let all = u64::MAX >> (64 - cpus);
        let cores = cpus as usize;
        // x64 records in relationship order: core, NUMA, cache, package, group.
        let sizes = if extended {
            [48, 48, 56, 48, 80]
        } else {
            [32; 5]
        };
        let counts = [cores, 1, 3 * cores, 1, usize::from(extended)];
        let mut offsets = [0; 6];
        for k in 0..5 {
            offsets[k + 1] = offsets[k] + sizes[k] * counts[k];
        }
        let mut data = vec![0; offsets[5]];
        for (kind, size) in sizes.into_iter().enumerate() {
            let records = &mut data[offsets[kind]..offsets[kind + 1]];
            for (i, record) in records.chunks_exact_mut(size).enumerate() {
                let affinity = match kind {
                    0 => 1u64 << i,
                    2 => 1u64 << (i / 3),
                    _ => all,
                };
                let base = if extended {
                    record[..4].copy_from_slice(&(kind as u32).to_le_bytes());
                    record[4..8].copy_from_slice(&(size as u32).to_le_bytes());
                    if kind == 4 {
                        record[8] = 1;
                        record[10] = 1;
                        record[32] = cpus as u8;
                        record[33] = cpus as u8;
                        record[72..80].copy_from_slice(&all.to_le_bytes());
                    } else {
                        // One GROUP_AFFINITY follows the 16-bit GroupCount.
                        record[size - 18] = 1;
                        record[size - 16..size - 8].copy_from_slice(&affinity.to_le_bytes());
                    }
                    8
                } else {
                    record[..8].copy_from_slice(&affinity.to_le_bytes());
                    record[8..12].copy_from_slice(&(kind as u32).to_le_bytes());
                    16
                };
                if kind == 2 {
                    let (level, ty, kib) = CACHES[i % CACHES.len()];
                    record[base..base + 4].copy_from_slice(&[level, 8, 64, 0]);
                    record[base + 4..base + 8].copy_from_slice(&(kib * 1024).to_le_bytes());
                    record[base + 8..base + 12].copy_from_slice(&ty.to_le_bytes());
                }
            }
        }
        Self { data, offsets }
    }

    fn records(&self, filter: u32) -> &[u8] {
        if filter == 0xffff {
            return &self.data;
        }
        let k = filter as usize;
        &self.data[self.offsets[k]..self.offsets[k + 1]]
    }
}

pub(super) fn query(
    img: &mut Image,
    filter: u32,
    out: u64,
    len: u64,
    extended: bool,
) -> Result<u64> {
    if len == 0 || !matches!(filter, 0..=4 | 0xffff) {
        set_error(img, 87)?;
        return Ok(0);
    }
    static BASIC: LazyLock<Topology> = LazyLock::new(|| Topology::new(count(), false));
    static EXTENDED: LazyLock<Topology> = LazyLock::new(|| Topology::new(count(), true));
    let Ok(p) = img.writable(len, 4) else {
        set_error(img, 998)?;
        return Ok(0);
    };
    let cap = u32::from_le_bytes(img.mem[p..p + 4].try_into().unwrap()) as usize;
    let result = if extended {
        EXTENDED.records(filter)
    } else {
        &BASIC.data
    };
    let used = result.len();
    img.mem[p..p + 4].copy_from_slice(&(used as u32).to_le_bytes());
    if cap < used || out == 0 {
        set_error(img, 122)?;
        return Ok(0);
    }
    let Ok(offset) = img.writable(out, used) else {
        set_error(img, 998)?;
        return Ok(0);
    };
    img.mem[offset..offset + used].copy_from_slice(result);
    Ok(1)
}

#[test]
fn filter_buffers_and_permissions() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let len = img.stack - 16384;
    let out = len + 16;
    let n = u64::from(count());
    assert_eq!(mask().count_ones(), count());
    for (relation, bytes) in [
        (0, 48 * n),
        (1, 48),
        (2, 168 * n),
        (3, 48),
        (4, 80),
        (0xffff, 216 * n + 176),
    ] {
        img.put64(out, 0x1234).unwrap();
        img.put64(len, bytes - 1).unwrap();
        assert_eq!(query(&mut img, relation, out, len, true), Ok(0));
        assert_eq!(img.read64(img.teb + 0x68).unwrap() as u32, 122);
        assert_eq!(img.read64(len), Ok(bytes));
        assert_eq!(img.read64(out), Ok(0x1234));
        img.put64(out + bytes, u64::MAX).unwrap();
        assert_eq!(query(&mut img, relation, out, len, true), Ok(1));
        assert_eq!(img.read64(out + bytes), Ok(u64::MAX));
        assert_eq!(
            img.read64(out).unwrap() as u32,
            if relation == 0xffff { 0 } else { relation }
        );
    }
    let base = img.base;
    assert_eq!(query(&mut img, 0, base, len, true), Ok(0));
    assert_eq!(img.read64(img.teb + 0x68).unwrap() as u32, 998);
    assert_eq!(query(&mut img, 0, out, base, true), Ok(0));
    assert_eq!(img.read64(img.teb + 0x68).unwrap() as u32, 998);
    assert_eq!(query(&mut img, 5, out, len, true), Ok(0));
    assert_eq!(img.read64(img.teb + 0x68).unwrap() as u32, 87);
    assert_eq!(query(&mut img, 0xffff, 0, len, false), Ok(0));
    assert_eq!(img.read64(len), Ok(32 * (4 * n + 2)));
    assert_eq!(query(&mut img, 0xffff, out, len, false), Ok(1));
}

#[test]
fn group_core_and_cache_affinities_use_all_64_bits() {
    let word = |bytes: &[u8]| u64::from_le_bytes(bytes[..8].try_into().unwrap());
    for n in [1, 2, 9, 32, 47, 64] {
        let all = ((1u128 << n) - 1) as u64;
        let basic = Topology::new(n, false);
        let extended = Topology::new(n, true);
        for kind in 0..4 {
            let size = if kind == 2 { 56 } else { 48 };
            let records = extended.records(kind);
            let simple = basic.records(kind);
            let count = match kind {
                0 => n,
                2 => 3 * n,
                _ => 1,
            } as usize;
            assert_eq!(records.len(), size * count);
            assert_eq!(simple.len(), 32 * count);
            for i in 0..count {
                let full = &records[i * size..][..size];
                let short = &simple[i * 32..][..32];
                let expected = match kind {
                    0 => 1 << i,
                    2 => 1 << (i / 3),
                    _ => all,
                };
                assert_eq!(word(full), u64::from(kind) | ((size as u64) << 32));
                assert_eq!(word(&short[8..]), u64::from(kind));
                assert_eq!(word(short), expected);
                assert_eq!(word(&full[size - 16..]), expected);
                assert_eq!(&full[size - 18..size - 16], &[1, 0]);
                if kind == 2 {
                    assert_eq!(&full[8..20], &short[16..28]);
                }
            }
        }
        let group = extended.records(4);
        assert_eq!(group.len(), 80);
        assert_eq!(&group[32..34], &[n as u8; 2]);
        assert_eq!(word(&group[72..]), all);
    }
}
