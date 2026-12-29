// Store the unlinked module and the reflection data that would otherwise
// require translating the token stream. Input/output signatures are read
// from the DXBC container on both hits and misses.
use super::{Binding, ComputeShader, Parameter};
use crate::dxil_spirv::cache::Entry;

const LIMIT: usize = 32 << 20;

pub(super) struct Cached {
    pub words: Vec<u32>,
    pub bindings: Vec<Binding>,
    pub locations: Vec<usize>,
}

pub(super) fn write(entry: &Entry, bindings: &[Binding], locations: &[usize], words: &[u32]) {
    let len = 4 * (2 + 3 * bindings.len() + locations.len() + words.len());
    if len > LIMIT {
        return;
    }
    let mut bytes = Vec::with_capacity(len);
    for word in [bindings.len() as u32, locations.len() as u32]
        .into_iter()
        .chain(
            bindings
                .iter()
                .flat_map(|b| [b.number, b.vectors, b.layers]),
        )
        .chain(locations.iter().map(|&v| v as u32))
        .chain(words.iter().copied())
    {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    let _ = entry.write(&bytes);
}

pub(super) fn load(entry: &Entry, inputs: &[Parameter]) -> Option<Cached> {
    let bytes = entry.read(LIMIT)?;
    let (raw, rest) = bytes.as_chunks::<4>();
    let mut data = raw.iter().copied().map(u32::from_le_bytes);
    let count = data.next()? as usize;
    let patches = data.next()? as usize;
    if !rest.is_empty() || count > 512 || patches != inputs.iter().filter(|p| p.system == 0).count()
    {
        return None;
    }
    let mut bindings = Vec::with_capacity(count);
    for _ in 0..count {
        bindings.push(Binding {
            number: data.next()?,
            vectors: data.next()?,
            layers: data.next()?,
        });
    }
    let locations: Vec<_> = data.by_ref().take(patches).map(|v| v as usize).collect();
    let words: Vec<_> = data.collect();
    if words.len() < 5 || words[0] != 0x07230203 || locations.len() != patches {
        return None;
    }
    for (&at, param) in locations
        .iter()
        .zip(inputs.iter().filter(|p| p.system == 0))
    {
        if at < 3
            || *words.get(at)? != param.register
            || words[at - 1] != 30
            || words[at - 3] != (4 << 16 | 71)
        {
            return None;
        }
    }
    Some(Cached {
        words,
        bindings,
        locations,
    })
}

pub(super) fn compute(entry: &Entry) -> Option<ComputeShader> {
    let Cached {
        words, bindings, ..
    } = load(entry, &[])?;
    let mut ops = &words[5..];
    let threads = loop {
        let header = *ops.first()?;
        let n = (header >> 16) as usize;
        if n == 0 || n > ops.len() {
            return None;
        }
        if header == (6 << 16 | 16) && ops[2] == 17 {
            break [ops[3], ops[4], ops[5]];
        }
        ops = &ops[n..];
    };
    Some(ComputeShader {
        words,
        bindings,
        threads,
        partition: false,
        sum_pitch: None,
        scatter: None,
        linear: None,
        window: None,
    })
}

#[test]
fn cached_dxbc_preserves_linkage_and_compute_layout() {
    use crate::dxil_spirv::cache::dxbc_entry;
    let dir = std::env::temp_dir().join(format!("black-dxbc-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let entry = dxbc_entry(&dir, b"first", 1, true);
    let inputs = [Parameter {
        name: "COLOR".into(),
        index: 0,
        register: 3,
        system: 0,
        component: 3,
        mask: 15,
        used: 15,
    }];
    let bindings = [Binding {
        number: 4,
        vectors: 5,
        layers: 1,
    }];
    let mut words = vec![0x07230203, 0x10000, 0, 9, 0, 4 << 16 | 71, 2, 30, 3];
    write(&entry, &bindings, &[8], &words);
    let hit = load(&entry, &inputs).unwrap();
    assert_eq!(hit.words, words);
    assert!(hit.bindings == bindings);
    assert_eq!(hit.locations, [8]);
    for (code, stage, device) in [
        (b"first", 0, true),
        (b"first", 1, false),
        (b"other", 1, true),
    ] {
        assert!(load(&dxbc_entry(&dir, code, stage, device), &inputs).is_none());
    }
    write(&entry, &bindings, &[9], &words);
    assert!(load(&entry, &inputs).is_none());
    let cs = dxbc_entry(&dir, b"compute", 5, false);
    words.extend([6 << 16 | 16, 1, 17, 32, 4, 2]);
    write(&cs, &bindings, &[], &words);
    assert_eq!(compute(&cs).unwrap().threads, [32, 4, 2]);
    words.pop();
    write(&cs, &bindings, &[], &words);
    assert!(compute(&cs).is_none());
    std::fs::remove_dir_all(dir).unwrap();
}
