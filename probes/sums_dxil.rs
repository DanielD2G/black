#![allow(unused_imports, dead_code)]
#[path = "../src/win/d3d11/dxbc.rs"]
mod dxbc;
use dxbc::Binding;

fn main() {
    let folder = std::path::PathBuf::from(std::env::args_os().nth(1).unwrap());
    let read = |name: &str| std::fs::read(folder.join(format!("{name}.dxil"))).unwrap();
    let mut slots = Vec::new();
    let mut heaps = Vec::new();
    for (name, pitch, width, barriers) in [("list", 0, 32, 5), ("volume", 8, 64, 6)] {
        let cs = dxbc::compile_compute12(&read(name), &mut slots, &mut heaps).unwrap();
        assert_eq!(cs.threads, [width, 1, 1]);
        assert_eq!(cs.sum_pitch, Some(pitch));
        assert_eq!(slots[..2], [(1, 1), (158, 0)]);
        assert_eq!(cs.bindings.len(), heaps.len() + 2);
        let direct: Vec<_> = cs.bindings[2..]
            .iter()
            .zip(&heaps)
            .map(|(b, h)| {
                assert_eq!((h.number, h.raw, h.constant, h.word), (b.number, 1, 144, 0));
                (h.offset, b.number, b.vectors, b.layers)
            })
            .collect();
        if pitch == 0 {
            assert_eq!(
                direct,
                [
                    (16, 0, 2, Binding::RAW),
                    (36, 160, 16, Binding::RAW),
                    (44, 161, 16, Binding::RAW)
                ]
            );
        } else {
            assert_eq!(
                direct,
                [
                    (16, 0, 0, u32::MAX - 1),
                    (36, 160, 2, Binding::FLOAT_BUFFER)
                ]
            );
        }
        let mut ops = &cs.words[5..];
        let mut sync = 0;
        let mut sums = 0;
        while let Some(op) = ops.first() {
            let words = (op >> 16) as usize;
            assert!(words > 0);
            match op & 0xffff {
                17 => assert!(matches!(ops[1], 1 | 50)),
                129 => sums += 1,
                224 => sync += 1,
                246 | 333..=366 => panic!("unexpected loop or subgroup op"),
                _ => (),
            }
            ops = &ops[words..];
        }
        assert_eq!((sync, sums), (barriers, barriers));
        std::fs::write(
            folder.join(format!("{name}.spv")),
            cs.words
                .into_iter()
                .flat_map(u32::to_le_bytes)
                .collect::<Vec<_>>(),
        )
        .unwrap();
    }
    for name in std::env::args().skip(2) {
        let old = (slots.clone(), heaps.clone());
        assert!(
            dxbc::compile_compute12(&read(&name), &mut slots, &mut heaps).is_err(),
            "{name}"
        );
        assert_eq!((&slots, &heaps), (&old.0, &old.1));
    }
}
