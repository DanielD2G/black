#![allow(unused_imports, dead_code)]

#[path = "../src/win/d3d11/dxbc.rs"]
mod dxbc;

use std::path::Path;

fn reject(bytes: &[u8], expected: Option<&str>) {
    let mut slots = vec![];
    let mut heaps = vec![];
    let error = dxbc::compile_compute12(bytes, &mut slots, &mut heaps)
        .err()
        .expect("unexpected quad admission");
    assert!(slots.is_empty() && heaps.is_empty());
    if let Some(reason) = expected {
        assert_eq!(error, reason);
    }
}

fn main() {
    let root = std::env::args_os().nth(1).unwrap();
    let dir = Path::new(&root);
    let get = |name| std::fs::read(dir.join(format!("cs_{name}.dxil"))).unwrap();
    for (name, threads) in [
        ("quad", [8, 8, 1]),
        ("rectangle", [6, 4, 1]),
        ("linear", [8, 1, 1]),
        ("masked", [8, 8, 1]),
    ] {
        let mut slots = vec![];
        let mut heaps = vec![];
        let shader = dxbc::compile_compute12(&get(name), &mut slots, &mut heaps).unwrap();
        assert_eq!(shader.threads, threads);
        let masked = name == "masked";
        assert_eq!(shader.bindings.len(), if masked { 6 } else { 7 });
        assert_eq!(&slots[..2], &[(1, 1), (158, 0)]);
        let mut links = heaps
            .iter()
            .map(|h| {
                assert_eq!((h.raw, h.constant, h.word), (1, 144, 0));
                (h.number, h.offset)
            })
            .collect::<Vec<_>>();
        links.sort_unstable();
        if masked {
            assert_eq!(links, [(0, 0), (2, 4), (128, 12), (160, 8)]);
        } else {
            assert_eq!(links, [(0, 4), (2, 52), (3, 68), (128, 20), (160, 36)]);
        }
        let mut ops = &shader.words[5..];
        let mut barriers = 0;
        while let Some(op) = ops.first() {
            let size = op >> 16;
            assert_ne!(size, 0);
            barriers += usize::from(op & 0xffff == 224);
            ops = &ops[size as usize..];
        }
        assert_eq!(barriers, if masked { 5 } else { 4 });
        let bytes = shader
            .words
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>();
        std::fs::write(dir.join(format!("{name}.spv")), bytes).unwrap();
    }
    for (name, reason) in [
        ("excess", "DXIL quad shared memory budget"),
        ("exit_phi", "unsupported DXIL phi after masked exchange"),
        ("incomplete", "unsupported or divergent DXIL quad"),
        ("late", "unsupported or divergent DXIL quad"),
        ("gather_offset", "unsupported DXIL texture gather"),
        ("mixed", "expected isolated DXIL quad operations"),
        ("divergent", "unsupported or divergent DXIL quad"),
    ] {
        reject(&get(name), Some(reason));
    }
    for (from, to) in [(b"HASH", b"RTS0"), (b"SFI0", b"HIDE")] {
        let mut bytes = get("quad");
        let word = |i| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
        let start = (0..word(28))
            .map(|i| word(32 + 4 * i))
            .find(|&i| &bytes[i..i + 4] == from)
            .unwrap();
        bytes[start..start + 4].copy_from_slice(to);
        reject(&bytes, None);
    }
}
