#![allow(unused_imports, dead_code)]
#[path = "../src/win/d3d11/dxbc.rs"]
mod dxbc;

fn main() {
    let folder = std::path::PathBuf::from(std::env::args_os().nth(1).unwrap());
    let read = |name| std::fs::read(folder.join(format!("{name}.dxil"))).unwrap();
    let mut slots = Vec::new();
    let mut heaps = Vec::new();
    let cs = dxbc::compile_compute12(&read("scatter"), &mut slots, &mut heaps).unwrap();
    assert_eq!(cs.scatter, Some([16, 12, 4]));
    assert_eq!(cs.threads, [32, 1, 1]);
    assert_eq!(slots[..2], [(1, 1), (158, 0)]);
    assert_eq!(cs.bindings.len(), 6);
    let mut mapped: Vec<_> = cs.bindings[2..]
        .iter()
        .zip(&heaps)
        .map(|(b, h)| {
            assert_eq!((h.number, h.raw, h.constant, h.word), (b.number, 1, 144, 0));
            (h.offset, b.vectors, b.layers)
        })
        .collect();
    mapped.sort_unstable();
    assert_eq!(
        mapped,
        [
            (0, 0, 1),
            (4, 2, dxbc::Binding::RAW),
            (8, 8, dxbc::Binding::SCATTER),
            (20, 0, 0)
        ]
    );
    let mut ops = &cs.words[5..];
    let (mut reads, mut writes, mut bounds) = (0, 0, 0);
    while let Some(op) = ops.first() {
        let size = (op >> 16) as usize;
        assert!(size > 0);
        match op & 0xffff {
            17 => assert!(matches!(ops[1], 1 | 50)),
            62 => writes += 1,
            68 => bounds += 1,
            88 => reads += 1,
            99 | 224 | 246 => panic!("unexpected image write, barrier or loop"),
            _ => (),
        }
        ops = &ops[size..];
    }
    assert_eq!((reads, writes), (1, 8));
    assert!(bounds >= 9);
    std::fs::write(
        folder.join("scatter.spv"),
        cs.words
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>(),
    )
    .unwrap();
    for name in ["depth", "bound", "skip", "index"] {
        slots.clear();
        heaps.clear();
        assert!(
            dxbc::compile_compute12(&read(name), &mut slots, &mut heaps).is_err(),
            "{name}"
        );
        assert!(slots.is_empty() && heaps.is_empty());
    }
}
