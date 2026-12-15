#![allow(dead_code, unused_imports)]

#[path = "../src/win/d3d11/dxbc.rs"]
mod dxbc;

#[test]
fn translate_fixture() {
    let dir = std::path::Path::new(env!("BLACK_SSBO_DIR"));
    let bytes = std::fs::read(dir.join("cs_ssbo.dxil")).unwrap();
    let bad = std::fs::read(dir.join("cs_ssbo_bad.dxil")).unwrap();
    for code in [&bytes, &bad] {
        assert!(dxbc::compile_compute12(code, &mut vec![], &mut vec![]).is_err());
    }
    let kernel = dxbc::compile_ssbo_probe(&bytes, false).unwrap();
    assert_eq!(kernel.threads, [64, 1, 1]);
    assert_eq!(
        kernel
            .bindings
            .iter()
            .map(|b| {
                assert_eq!(b.layers, dxbc::Binding::RAW);
                (b.number, b.vectors)
            })
            .collect::<Vec<_>>(),
        [(160, 0), (161, 0), (162, 24), (163, 2), (171, 0)]
    );
    assert!(
        matches!(dxbc::compile_ssbo_probe(&bad, false), Err(e) if e == "unsupported DXIL SSBO atomic")
    );
    let words = kernel
        .words
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect::<Vec<_>>();
    std::fs::write(dir.join("ssbo.spv"), words).unwrap();
}

#[cfg(feature = "wave-dxil")]
#[test]
fn translate_maximal() {
    let dir = std::path::Path::new(env!("BLACK_SSBO_DIR"));
    let bytes = std::fs::read(dir.join("cs_maximal.dxil")).unwrap();
    let plain = std::fs::read(dir.join("cs_ssbo.dxil")).unwrap();
    assert!(dxbc::compile_compute12(&bytes, &mut vec![], &mut vec![]).is_err());
    assert!(dxbc::compile_ssbo_probe(&bytes, false).is_err());
    assert!(dxbc::compile_ssbo_probe(&plain, true).is_err());
    let kernel = dxbc::compile_ssbo_probe(&bytes, true).unwrap();
    assert_eq!(kernel.threads, [64, 1, 1]);
    let mut bindings = kernel
        .bindings
        .iter()
        .map(|b| (b.number, b.vectors, b.layers))
        .collect::<Vec<_>>();
    bindings.sort_unstable();
    let raw = dxbc::Binding::RAW;
    assert_eq!(
        bindings,
        [
            (145, 1, 0),
            (146, 1, 0),
            (152, 1, 0),
            (160, 0, raw),
            (161, 0, raw),
            (162, 24, raw),
            (163, 2, raw),
            (171, 0, raw)
        ]
    );
    assert!(
        kernel
            .words
            .windows(3)
            .any(|op| op[0] == 0x30010 && op[2] == 6023)
    );
    let words = kernel
        .words
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect::<Vec<_>>();
    std::fs::write(dir.join("maximal.spv"), words).unwrap();
}

#[cfg(feature = "ssbo-dxil")]
#[test]
fn translate_group() {
    let dir = std::path::Path::new(env!("BLACK_SSBO_DIR"));
    let get = |name| std::fs::read(dir.join(format!("cs_{name}.dxil"))).unwrap();
    for (case, reason) in [
        ("divergent", "unsupported or divergent DXIL group barrier"),
        ("device", "unsupported or divergent DXIL group barrier"),
        ("large", "DXIL shared array size or scalar"),
    ] {
        assert_eq!(
            dxbc::compile_ssbo_probe(&get(case), false).err().as_deref(),
            Some(reason)
        );
    }
    let kernel = dxbc::compile_ssbo_probe(&get("group"), false).unwrap();
    assert_eq!(kernel.threads, [64, 1, 1]);
    assert_eq!(kernel.bindings.len(), 1);
    assert_eq!(kernel.bindings[0].number, 161);
    assert_eq!(kernel.bindings[0].layers, dxbc::Binding::RAW);
    let mut instructions = &kernel.words[5..];
    let mut barriers = [0; 2];
    while let Some(&instruction) = instructions.first() {
        let size = instruction >> 16;
        assert_ne!(size, 0);
        match instruction & 0xffff {
            224 => barriers[0] += 1,
            225 => barriers[1] += 1,
            _ => (),
        }
        instructions = &instructions[size as usize..];
    }
    assert_eq!(barriers, [4, 1]);
    let words = kernel
        .words
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect::<Vec<_>>();
    std::fs::write(dir.join("group.spv"), words).unwrap();
}
