//! `ID3D12RootSignatureDeserializer` and its versioned form: the descriptions
//! that a serialized root signature came from.

use super::*;

const PLAIN: u128 = 0x46c0455696c01b8446ac3cc834ab647b;
const VERSIONED: u128 = 0xa01de3f28fed8eb74bb7090c7f91ce67;
const DESC: usize = 40;
const PARAMETER: usize = 32;
const SAMPLER: usize = 13 * 4;
// Ranges and data that version 1.0 does not describe may change at any time.
const DESCRIPTORS_VOLATILE: u32 = 1;
const DATA_VOLATILE: u32 = 2;

/// The guest memory of a deserializer: one versioned description for each
/// version, and the lists that they point to.
pub(super) struct Unpacked {
    pub versioned: bool,
    pub base: u64,
    own: u32,
}

impl Unpacked {
    pub fn supports(&self, id: u128) -> bool {
        id == if self.versioned { VERSIONED } else { PLAIN }
    }

    fn versioned(&self, version: u32) -> u64 {
        self.base + u64::from(version - 1) * (DESC as u64 + 8)
    }
}

fn put(out: &mut [u8], at: usize, words: &[u32]) {
    for (i, word) in words.iter().enumerate() {
        out[at + 4 * i..at + 4 * i + 4].copy_from_slice(&word.to_le_bytes());
    }
}

/// Appends the lists of one version to `out`, which will live at `base`, and
/// returns its `D3D12_ROOT_SIGNATURE_DESC`.
fn describe(words: &[u32], version: u32, base: u64, out: &mut Vec<u8>) -> [u8; DESC] {
    let &[own, count, table, samplers, sampler_table, flags, ..] = words else {
        unreachable!("validated root signature")
    };
    let slice = |offset: u32, len: usize| &words[offset as usize / 4..][..len];
    let params = out.len();
    out.resize(params + count as usize * PARAMETER, 0);
    for (i, entry) in slice(table, count as usize * 3)
        .as_chunks::<3>()
        .0
        .iter()
        .enumerate()
    {
        let &[kind, visibility, at] = entry;
        let param = params + i * PARAMETER;
        put(out, param, &[kind]);
        put(out, param + 24, &[visibility]);
        match kind {
            0 => {
                let &[ranges, first] = slice(at, 2) else {
                    unreachable!()
                };
                let list = out.len();
                put(out, param + 8, &[ranges]);
                out[param + 16..param + 24].copy_from_slice(&(base + list as u64).to_le_bytes());
                let stride = 4 + own as usize;
                for range in slice(first, ranges as usize * stride).chunks_exact(stride) {
                    let volatile = if range[0] == 3 {
                        DESCRIPTORS_VOLATILE
                    } else {
                        DESCRIPTORS_VOLATILE | DATA_VOLATILE
                    };
                    let known = if own == 2 { range[4] } else { volatile };
                    let place = range[stride - 1];
                    let at = out.len();
                    out.resize(at + 16, 0);
                    put(out, at, &range[..4]);
                    if version == 2 {
                        out.extend(known.to_le_bytes());
                    }
                    out.extend(place.to_le_bytes());
                }
                out.resize(out.len().next_multiple_of(8), 0);
            }
            1 => put(out, param + 8, slice(at, 3)),
            _ => {
                put(out, param + 8, slice(at, 2));
                if version == 2 {
                    let flags = if own == 2 {
                        slice(at, 3)[2]
                    } else {
                        DATA_VOLATILE
                    };
                    put(out, param + 16, &[flags]);
                }
            }
        }
    }
    let list = out.len();
    out.resize(list + samplers as usize * SAMPLER, 0);
    put(out, list, slice(sampler_table, samplers as usize * 13));
    out.resize(out.len().next_multiple_of(8), 0);
    let pointer = |count: u32, at: usize| {
        let address = if count == 0 { 0 } else { base + at as u64 };
        [address as u32, (address >> 32) as u32]
    };
    let [p, p_high] = pointer(count, params);
    let [s, s_high] = pointer(samplers, list);
    let mut desc = [0; DESC];
    put(
        &mut desc,
        0,
        &[count, 0, p, p_high, samplers, 0, s, s_high, flags],
    );
    desc
}

/// Both versioned descriptions, followed by their lists.
fn unpack(words: &[u32], base: u64) -> Vec<u8> {
    let mut out = vec![0; 2 * (DESC + 8)];
    for version in [1, 2] {
        let desc = describe(words, version, base, &mut out);
        let at = (version as usize - 1) * (DESC + 8);
        put(&mut out, at, &[version]);
        out[at + 8..at + 8 + DESC].copy_from_slice(&desc);
    }
    out
}

impl System {
    pub(super) fn create_unpacked(
        &mut self,
        img: &mut Image,
        cpu: &Cpu,
        versioned: bool,
    ) -> Result<u64> {
        let [data, len, id, out] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        if out != 0 {
            img.put64(out, 0)?;
        }
        if data == 0 || id == 0 || out == 0 || !(44..=16 << 20).contains(&len) {
            return Ok(ARG);
        }
        let start = img.offset(data, len as usize)?;
        let Ok(layout) = Layout::parse(&img.mem[start..start + len as usize]) else {
            return Ok(ARG);
        };
        let mut unpacked = Unpacked {
            versioned,
            base: 0,
            own: layout.words[0],
        };
        if !unpacked.supports(iid(img, id)?) {
            return Ok(NO_INTERFACE);
        }
        // The size does not depend on the address.
        let len = unpack(&layout.words, 0).len();
        unpacked.base = self.alloc(img, len as u64)?;
        let bytes = unpack(&layout.words, unpacked.base);
        let p = img.writable(unpacked.base, len)?;
        img.mem[p..p + len].copy_from_slice(&bytes);
        self.root_object(img, Contents::Unpacked(unpacked), out)?;
        Ok(0)
    }
}

impl Unpacked {
    pub fn call(&self, img: &mut Image, method: &str, version: u32, out: u64) -> Result<u64> {
        Ok(match method {
            // The plain form always describes version 1.0.
            "GetRootSignatureDesc" => self.versioned(1) + 8,
            "GetUnconvertedRootSignatureDesc" => self.versioned(self.own),
            _ if !matches!(version, 1 | 2) || out == 0 => ARG,
            _ => {
                img.put64(out, self.versioned(version))?;
                0
            }
        })
    }
}

#[test]
fn both_versions_describe_the_same_signature() -> Result<()> {
    // One table with an SRV range, one root CBV and one static sampler.
    let sampler = [0x15, 1, 1, 1, 0, 1, 4, 0, 0, 0x7f7f_ffff, 3, 0, 5];
    let mut words = vec![
        1, 2, 24, 1, 84, 1, 0, 0, 48, 2, 5, 76, 1, 56, 0, 4, 7, 2, 9, 3, 1,
    ];
    words.extend(sampler);
    let layout = Layout::from_words(words)?;
    let base = 0x1_0000_1000;
    let bytes = unpack(&layout.words, base);
    let word = |at: u64| {
        let at = at as usize;
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    };
    let pointer = |at: u64| (u64::from(word(at + 4)) << 32 | u64::from(word(at))) - base;
    for version in [1, 2] {
        let desc = u64::from(version - 1) * 48;
        assert_eq!(word(desc), version);
        assert_eq!(
            [word(desc + 8), word(desc + 24), word(desc + 40)],
            [2, 1, 1]
        );
        let params = pointer(desc + 16);
        assert_eq!(
            [word(params), word(params + 8), word(params + 24)],
            [0, 1, 0]
        );
        let range = pointer(params + 16);
        assert_eq!([0, 4, 8, 12].map(|at| word(range + at)), [0, 4, 7, 2]);
        let tail = [word(range + 16), word(range + 20)];
        assert_eq!(tail[version as usize - 1], 9);
        assert!(version == 1 || tail[0] == DESCRIPTORS_VOLATILE | DATA_VOLATILE);
        let cbv = params + 32;
        assert_eq!([0, 8, 12, 24].map(|at| word(cbv + at)), [2, 3, 1, 5]);
        assert_eq!(word(cbv + 16), if version == 2 { DATA_VOLATILE } else { 0 });
        let list = pointer(desc + 32);
        for (i, &expected) in sampler.iter().enumerate() {
            assert_eq!(word(list + 4 * i as u64), expected);
        }
    }
    Ok(())
}
