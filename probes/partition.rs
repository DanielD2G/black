#![allow(unused_imports, dead_code)]
#[path = "../src/win/d3d11/dxbc.rs"]
mod dxbc;
fn main() {
    let mut args = std::env::args().skip(1);
    let mut slots = Vec::new();
    let mut heaps = Vec::new();
    let s = dxbc::compile_compute12(
        &std::fs::read(args.next().unwrap()).unwrap(),
        &mut slots,
        &mut heaps,
    )
    .unwrap();
    assert!(s.partition);
    assert_eq!(s.threads, [8, 8, 1]);
    assert_eq!(slots, [(1, 1), (158, 0), (160, 0), (161, 0)]);
    assert_eq!(heaps.iter().map(|h| h.offset).collect::<Vec<_>>(), [12, 20]);
    assert_eq!(s.words[1], 0x10000);
    std::fs::write(
        args.next().unwrap(),
        s.words
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<_>>(),
    )
    .unwrap();
    for file in args {
        let old = slots.clone();
        assert!(
            dxbc::compile_compute12(&std::fs::read(file).unwrap(), &mut slots, &mut heaps).is_err()
        );
        assert_eq!(slots, old);
        assert_eq!(heaps.len(), 2);
    }
}
