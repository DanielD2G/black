use super::*;
use d3d11::{Binding, ComputeShader, HeapBinding, Registers12};
use std::cell::Cell;

struct Case {
    name: &'static str,
    dxil: &'static [u8],
    spirv: &'static [u8],
    metadata: &'static [u8],
    executable: &'static [u8],
}

thread_local! {
    static ACTIVE: Cell<Option<&'static Case>> = const { Cell::new(None) };
    static MATCHED: Cell<bool> = const { Cell::new(false) };
}

fn words(data: &[u8]) -> Vec<u32> {
    let (words, remainder) = data.as_chunks::<4>();
    assert!(remainder.is_empty());
    words.iter().copied().map(u32::from_le_bytes).collect()
}

pub(super) fn compile(bytes: &[u8], registers: &mut Registers12) -> Result<ComputeShader> {
    let Some(case) = ACTIVE.get() else {
        return d3d11::compile_compute12(bytes, registers);
    };
    if bytes != case.dxil {
        return Err("unexpected DXIL in fixed compute test".into());
    }
    let meta = words(case.metadata);
    let &[format, x, y, z, ref links @ ..] = meta.as_slice() else {
        return Err("missing fixture metadata".into());
    };
    let mut bindings = vec![
        Binding {
            number: 1,
            vectors: 0,
            layers: Binding::RAW,
        },
        Binding {
            number: 144,
            vectors: 1,
            layers: 0,
        },
    ];
    registers.slots.extend([(1, 1), (158, 0)]);
    let (links, tail) = links.as_chunks::<3>();
    if !tail.is_empty() {
        return Err("truncated fixture metadata".into());
    }
    for &[number, word, offset] in links {
        let (vectors, layers) = match (number, format) {
            (0, _) => (0, 1),
            (128, _) => (0, 0),
            (160, RGBA8) => (0, 1),
            (160, R32_FLOAT) => (1, 1),
            (160, RG32_FLOAT) => (2, 1),
            _ => return Err("unsupported fixture descriptor".into()),
        };
        bindings.push(Binding {
            number,
            vectors,
            layers,
        });
        registers.slots.push((number, 0));
        registers.heaps.push(HeapBinding {
            number,
            raw: 1,
            constant: 144,
            word,
            offset,
        });
    }
    MATCHED.set(true);
    Ok(ComputeShader {
        partition: false,
        sum_pitch: None,
        scatter: None,
        linear: None,
        window: None,
        words: words(case.spirv),
        bindings,
        threads: [x, y, z],
    })
}

macro_rules! data {
    ($name:literal,$suffix:literal) => {
        include_bytes!(concat!(
            env!("BLACK_FIXED_COMPUTE_DIR"),
            "/",
            $name,
            $suffix
        ))
    };
}
macro_rules! case {
    ($shader:literal,$pe:literal) => {
        &Case {
            name: $pe,
            dxil: data!($shader, ".dxil"),
            spirv: data!($shader, ".spv"),
            metadata: data!($shader, ".bin"),
            executable: data!($pe, ".exe"),
        }
    };
}

fn run(case: &'static Case, expected: Result<u64>) {
    for specialized in [false, true] {
        run_variant(case, &expected, specialized);
    }
}

fn run_variant(case: &'static Case, expected: &Result<u64>, specialized: bool) {
    MATCHED.set(false);
    ACTIVE.set(specialized.then_some(case));
    let (_, result) = crate::run(case.executable, true, false, true, None).unwrap();
    ACTIVE.set(None);
    assert_eq!(MATCHED.get(), specialized, "{}", case.name);
    println!("case={} fixed={specialized} result={result:x?}", case.name);
    assert_eq!(&result, expected, "{}", case.name);
}

#[cfg(feature = "guarded-dxil")]
fn check_native_layout(case: &Case) {
    let mut registers = Registers12::default();
    let shader = d3d11::compile_compute12(case.dxil, &mut registers).unwrap();
    let meta = words(case.metadata);
    assert_eq!(shader.threads, meta[1..4]);
    let target = shader.bindings.iter().find(|b| b.number == 160).unwrap();
    check_uav_format(target, meta[0]).unwrap();
    assert_eq!(&registers.slots[..2], &[(1, 1), (158, 0)]);
    registers.heaps.sort_by_key(|link| link.number);
    let links: Vec<_> = registers
        .heaps
        .iter()
        .flat_map(|link| [link.number, link.word, link.offset])
        .collect();
    assert_eq!(links, meta[4..]);

    // A root signature carried by the shader is outside this profile.
    let mut embedded = words(case.dxil);
    let hash = embedded[8..8 + embedded[7] as usize]
        .iter()
        .map(|offset| *offset as usize / 4)
        .find(|&i| embedded[i] == u32::from_le_bytes(*b"HASH"))
        .unwrap();
    embedded[hash] = u32::from_le_bytes(*b"RTS0");
    let bytes: Vec<_> = embedded.into_iter().flat_map(u32::to_le_bytes).collect();
    let mut empty = Registers12::default();
    assert!(d3d11::compile_compute12(&bytes, &mut empty).is_err());
    assert!(empty.slots.is_empty() && empty.heaps.is_empty());
}

#[cfg(feature = "wave-dxil")]
fn wave_pixels() {
    for (input, flags) in [
        (data!("cs_wave", ".dxil").as_slice(), 0),
        (data!("cs_wave", ".dxil"), 0x02004000),
        (data!("cs_wave_heap", ".dxil").as_slice(), 0x02000000),
        (data!("cs_main", ".dxil").as_slice(), 0x02004000),
    ] {
        let mut blob = words(input);
        let feature = blob[8..8 + blob[7] as usize]
            .iter()
            .map(|offset| *offset as usize / 4)
            .find(|&i| blob[i] == u32::from_le_bytes(*b"SFI0"))
            .unwrap();
        blob[feature + 2] = flags;
        let mutated: Vec<_> = blob.into_iter().flat_map(u32::to_le_bytes).collect();
        assert!(d3d11::compile_compute12(&mutated, &mut Registers12::default()).is_err());
    }
    for rejected in [
        data!("cs_wave_late", ".dxil").as_slice(),
        data!("cs_wave_width", ".dxil"),
        data!("cs_wave_quad", ".dxil"),
    ] {
        let mut registers = Registers12::default();
        assert!(d3d11::compile_compute12(rejected, &mut registers).is_err());
        assert!(registers.slots.is_empty() && registers.heaps.is_empty());
    }
    for (name, pe, expected) in [
        ("wave", data!("wave", ".exe").as_slice(), Ok(0xc5662800)),
        ("wave_heap", data!("wave_heap", ".exe"), Ok(0xc5662800)),
        (
            "wave_index",
            data!("wave_index", ".exe"),
            Err("D3D12 direct descriptor index out of range".into()),
        ),
    ] {
        let (_, result) = crate::run(pe, true, false, true, None).unwrap();
        println!("case={name} fixed=false result={result:x?}");
        assert_eq!(result, expected, "{name}");
    }
}

#[test]
#[ignore = "requires Vulkan 1.1 and locally generated fixtures"]
fn fixed_compute_pixels() {
    #[cfg(feature = "typed-dxil")]
    {
        let mut registers = Registers12::default();
        let program = d3d11::compile_compute12(data!("cs_typed", ".dxil"), &mut registers).unwrap();
        let mut layout: Vec<_> = registers
            .heaps
            .iter()
            .map(|entry| (entry.number, entry.offset))
            .collect();
        layout.sort_unstable();
        assert_eq!(layout, [(0, 4), (160, 36)]);
        assert_eq!(program.bindings.len(), 4);
        let mut blob = words(data!("cs_typed", ".dxil"));
        let feature = blob[8..8 + blob[7] as usize]
            .iter()
            .map(|offset| *offset as usize / 4)
            .find(|&i| blob[i] == u32::from_le_bytes(*b"SFI0"))
            .unwrap();
        assert_eq!(blob[feature + 2], 0x02000800);
        blob[feature + 2] = 0x02000000;
        let missing: Vec<_> = blob.into_iter().flat_map(u32::to_le_bytes).collect();
        for shader in [
            missing.as_slice(),
            data!("cs_typed_wide", ".dxil").as_slice(),
            data!("cs_typed_conflict", ".dxil"),
        ] {
            let mut registers = Registers12::default();
            assert!(d3d11::compile_compute12(shader, &mut registers).is_err());
            assert!(registers.slots.is_empty() && registers.heaps.is_empty());
        }
        for (name, pe, expected) in [
            ("typed", data!("typed", ".exe").as_slice(), Ok(0xc5412800)),
            (
                "typed_format",
                data!("typed_format", ".exe"),
                Err("D3D12 compute UAV format mismatch".into()),
            ),
            (
                "typed_index",
                data!("typed_index", ".exe"),
                Err("D3D12 direct descriptor index out of range".into()),
            ),
        ] {
            let (_, result) = crate::run(pe, true, false, true, None).unwrap();
            println!("case={name} fixed=false result={result:x?}");
            assert_eq!(result, expected, "{name}");
        }
    }
    #[cfg(feature = "wave-dxil")]
    wave_pixels();
    for case in [
        case!("cs_guarded", "guarded"),
        case!("cs_conditional", "conditional"),
    ] {
        #[cfg(feature = "guarded-dxil")]
        check_native_layout(case);
        if cfg!(feature = "guarded-dxil") {
            run(case, Ok(0xc5662800));
        } else {
            run_variant(case, &Ok(0xc5662800), true);
        }
    }
    #[cfg(feature = "guarded-dxil")]
    {
        run(
            case!("cs_conditional", "conditional-index"),
            Err("D3D12 direct descriptor index out of range".into()),
        );
        run(
            case!("cs_conditional", "conditional-format"),
            Err("D3D12 compute UAV format mismatch".into()),
        );
        run(case!("cs_conditional", "conditional-root"), Ok(4));
    }
    for case in [
        case!("cs_main", "main"),
        case!("cs_sample", "sample"),
        case!("cs_extent", "extent"),
        case!("cs_group", "group"),
        case!("cs_branch", "branch"),
    ] {
        run(case, Ok(0xc5662800));
    }
    for case in [case!("cs_scalar", "scalar"), case!("cs_pair", "pair")] {
        run(case, Ok(0xc5412800));
    }
    run(
        case!("cs_main", "alignment"),
        Err("invalid D3D12 heap index offset".into()),
    );
    run(
        case!("cs_main", "offset"),
        Err("D3D12 heap index outside RAW view".into()),
    );
    run(
        case!("cs_main", "index"),
        Err("D3D12 direct descriptor index out of range".into()),
    );
    run(
        case!("cs_sample", "sampler-index"),
        Err("D3D12 direct descriptor index out of range".into()),
    );
    run(
        case!("cs_scalar", "mismatch"),
        Err("D3D12 compute UAV format mismatch".into()),
    );
}
