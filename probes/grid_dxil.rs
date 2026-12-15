#![allow(unused_imports, dead_code)]

#[path = "../src/win/d3d11/dxbc.rs"]
mod dxbc;

use std::path::Path;

fn main() {
    let root = std::env::args_os().nth(1).unwrap();
    let dir = Path::new(&root);
    let get = |name| std::fs::read(dir.join(format!("cs_{name}.dxil"))).unwrap();
    let mut slots = vec![];
    let mut heaps = vec![];
    let shader = dxbc::compile_compute12(&get("grid"), &mut slots, &mut heaps).unwrap();
    assert_eq!(shader.threads, [8, 8, 1]);
    assert_eq!(shader.bindings.len(), 6);
    assert_eq!(
        slots,
        [(1, 1), (158, 0), (0, 0), (160, 0), (2, 0), (128, 0)]
    );
    assert_eq!(
        heaps
            .iter()
            .map(|h| (h.number, h.raw, h.constant, h.word, h.offset))
            .collect::<Vec<_>>(),
        [
            (0, 1, 144, 0, 0),
            (160, 1, 144, 0, 8),
            (2, 1, 144, 0, 4),
            (128, 1, 144, 0, 12)
        ]
    );
    validate(&shader.words, (4, 1, 2), &dir.join("grid.spv"));
    let mut slots = vec![];
    let mut heaps = vec![];
    let shader = dxbc::compile_compute12(&get("reduce"), &mut slots, &mut heaps).unwrap();
    assert_eq!(shader.threads, [8, 8, 1]);
    assert_eq!(shader.bindings.len(), 7);
    let mut links: Vec<_> = heaps.iter().map(|h| (h.offset, h.number)).collect();
    links.sort_unstable();
    assert_eq!(links, [(0, 0), (4, 2), (8, 128), (48, 160), (52, 161)]);
    validate(&shader.words, (4, 2, 4), &dir.join("reduce.spv"));
    slots.clear();
    heaps.clear();
    let shader = dxbc::compile_compute12(&get("window"), &mut slots, &mut heaps).unwrap();
    assert_eq!(shader.threads, [8, 8, 1]);
    assert_eq!(shader.window, Some([16, 8]));
    assert_eq!(slots, [(1, 1), (158, 0), (0, 0), (160, 0)]);
    assert_eq!(heaps.len(), 2);
    validate(&shader.words, (0, 0, 1), &dir.join("window.spv"));
    slots.clear();
    heaps.clear();
    let shader = dxbc::compile_compute12(&get("linear"), &mut slots, &mut heaps).unwrap();
    assert_eq!(shader.threads, [8, 4, 1]);
    assert_eq!(shader.linear, Some(16));
    let mut links: Vec<_> = heaps.iter().map(|h| (h.offset, h.number)).collect();
    links.sort_unstable();
    assert_eq!(links, [(0, 0), (4, 128), (8, 160)]);
    assert!(
        shader
            .bindings
            .iter()
            .any(|b| b.number == 160 && b.vectors == 1 && b.layers == dxbc::Binding::FLOAT_BUFFER)
    );
    validate(&shader.words, (0, 0, 0), &dir.join("linear.spv"));
    for name in [
        "limit", "stride", "coords", "bound", "width", "pitch", "depth", "second",
    ] {
        slots.clear();
        heaps.clear();
        assert!(
            dxbc::compile_compute12(&get(name), &mut slots, &mut heaps).is_err(),
            "{name}"
        );
        assert!(slots.is_empty() && heaps.is_empty());
    }
    for (name, expected) in [
        ("step", "unsupported DXIL compute back edge"),
        ("extent", "unsupported DXIL compute back edge"),
        ("dynamic", "DXIL integer operand"),
        ("alias", "conflicting typed DXIL heap views"),
        ("axis", "unsupported DXIL compute back edge"),
        ("mask", "unsupported DXIL compute back edge"),
        ("dest", "unsupported DXIL compute back edge"),
    ] {
        let mut slots = vec![];
        let mut heaps = vec![];
        let error = dxbc::compile_compute12(&get(name), &mut slots, &mut heaps)
            .err()
            .expect("unexpected grid admission");
        assert!(slots.is_empty() && heaps.is_empty());
        assert_eq!(error, expected, "unexpected rejection of {name}");
    }
}

fn validate(words: &[u32], expected: (usize, usize, usize), output: &Path) {
    let mut ops = &words[5..];
    let (mut gathers, mut barriers, mut stores) = (0, 0, 0);
    let (mut samples, mut writes, mut lengths) = (0, 0, 0);
    let (mut loops, mut fetches, mut maxima) = (0, 0, 0);
    while let Some(op) = ops.first() {
        let size = (op >> 16) as usize;
        assert_ne!(size, 0);
        match op & 0xffff {
            17 => assert!(matches!(ops[1], 1 | 50)),
            96 => {
                assert_eq!(size, 8);
                assert_eq!(ops[6], 8);
                gathers += 1;
            }
            62 => writes += 1,
            68 => lengths += 1,
            88 => samples += 1,
            99 => stores += 1,
            224 => barriers += 1,
            246 => loops += 1,
            95 => fetches += 1,
            12 if ops[4] == 80 => maxima += 1,
            134 | 137 if loops != 0 => panic!("unexpected division in texel loop"),
            _ => (),
        }
        ops = &ops[size..];
    }
    assert_eq!((gathers, barriers, stores), expected);
    if expected == (0, 0, 0) {
        assert_eq!((loops, samples, writes, lengths), (0, 1, 1, 3));
    } else if expected.0 == 0 {
        assert_eq!((loops, fetches, maxima), (1, 1, 1));
    } else {
        assert_eq!(loops, 0);
    }
    std::fs::write(
        output,
        words
            .iter()
            .copied()
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>(),
    )
    .unwrap();
}
