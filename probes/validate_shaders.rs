// The parts that only the runtime reaches count as dead here.
#[allow(dead_code)]
#[path = "../src/win/d3d11/dxbc.rs"]
mod dxbc;

use dxbc::{Stage, compile, compile_known, compile12, inputs};
use std::fs;

fn write(name: &str, words: &[u32]) {
    let bytes: Vec<_> = words.iter().copied().flat_map(u32::to_le_bytes).collect();
    fs::write(name, bytes).unwrap();
    if let Some(validator) = std::env::args_os().nth(1) {
        let status = std::process::Command::new(validator)
            .args(["--target-env", "vulkan1.0", name])
            .status()
            .expect("start spirv-val");
        assert!(status.success(), "SPIR-V validation failed for {name}");
        println!("Validated {name} for Vulkan 1.0");
    }
}

fn check_uniform_loads(shader: &dxbc::Shader, expected: &[(u32, u32, u32)]) {
    let mut slots = std::collections::HashMap::new();
    let mut constants = std::collections::HashMap::new();
    let mut pointers = std::collections::HashMap::new();
    let mut loads = Vec::new();
    let mut words = &shader.words[5..];
    while let Some(&word) = words.first() {
        let (op, rest) = words.split_at((word >> 16) as usize);
        match (word & 65535, &op[1..]) {
            (71, &[id, 33, number]) => {
                slots.insert(id, number);
            }
            (43, &[_, id, value]) => {
                constants.insert(id, value);
            }
            (65, &[_, id, buffer, member, index]) => {
                assert_eq!(constants[&member], 0);
                pointers.insert(id, (slots[&buffer], constants[&index]));
            }
            (61, &[_, _, ptr]) => {
                if let Some(&load) = pointers.get(&ptr) {
                    loads.push(load);
                }
            }
            _ => {}
        }
        words = rest;
    }
    assert_eq!(shader.bindings.len(), expected.len());
    assert_eq!(loads.len(), expected.len());
    for &(number, vectors, index) in expected {
        assert!(
            shader
                .bindings
                .iter()
                .any(|b| (b.number, b.vectors, b.layers) == (number, vectors, 0))
        );
        assert!(loads.contains(&(number, index)));
    }
}

fn check_dxil_half() {
    let vs = compile12(&fs::read("dxil/half_vs.dxil").unwrap(), Stage::Vertex).unwrap();
    let mut ps = compile12(&fs::read("dxil/half_ps.dxil").unwrap(), Stage::Pixel).unwrap();
    ps.link(&vs).unwrap();
    assert!(vs.inputs[0].accepts_vertex_format(2));
    assert!(!vs.inputs[0].accepts_vertex_format(17));
    assert!(vs.inputs[1].accepts_vertex_format(17));
    assert!(vs.inputs[2].accepts_vertex_format(42));
    assert!(!vs.inputs[2].accepts_vertex_format(41));
    assert_eq!(opcode_counts(&vs)[12], 3);
    assert_eq!(opcode_counts(&vs)[65], 5);
    assert_eq!(opcode_counts(&ps)[12], 3);
    write("half_vs.spv", &vs.words);
    write("half_ps.spv", &ps.words);
}

fn check_dxil_rows() {
    let vertex = fs::read("dxil/rows_vs.dxil").unwrap();
    let pixel = fs::read("dxil/rows_ps.dxil").unwrap();
    let vs = compile12(&vertex, Stage::Vertex).unwrap();
    let mut ps = compile12(&pixel, Stage::Pixel).unwrap();
    ps.link(&vs).unwrap();
    assert_eq!(opcode_counts(&vs)[112], 2); // uint2 converted to float
    assert_eq!(ps.inputs.len(), 6);
    let counts = opcode_counts(&ps);
    assert_eq!(counts[28], 1);
    assert_eq!(counts[65], 1); // One OpAccessChain for both dynamic components.
    assert_eq!((counts[176], counts[169]), (1, 1));
    write("rows_vs.spv", &vs.words);
    write("rows_ps.spv", &ps.words);

    for (stage, blob, record, offset, old, bad) in [
        (Stage::Vertex, &vertex, 1, 16, 1, 3), // uint2 advertised as float2
        (Stage::Pixel, &pixel, 2, 24, 4, 2),   // overlap with TEXCOORD0
        (Stage::Pixel, &pixel, 5, 8, 2, 7),    // wrong index within the array
        (Stage::Pixel, &pixel, 6, 20, 4, 5),   // non-contiguous register
    ] {
        let chunk = blob.windows(4).position(|s| s == b"ISG1").unwrap();
        let at = chunk + 16 + 32 * record + offset;
        assert_eq!(blob[at], old);
        let mut malformed = blob.clone();
        malformed[at] = bad;
        assert!(compile12(&malformed, stage).is_err());
    }
}

fn check_dxil_sampling() {
    let mut reference = None;
    for suffix in ["", "60"] {
        let vs_name = format!("sample_vs{suffix}");
        let ps_name = format!("sample_ps{suffix}");
        let load = |name: &str| fs::read(format!("dxil/{name}.dxil")).unwrap();
        let vs = compile12(&load(&vs_name), Stage::Vertex).unwrap();
        let mut ps = compile12(&load(&ps_name), Stage::Pixel).unwrap();
        ps.link(&vs).unwrap();
        let cb = dxbc::BUFFER_BASE;
        assert_eq!(vs.registers, [(cb, 0), (cb, 1)]);
        check_uniform_loads(&vs, &[(cb, 1, 0), (cb + 1, 8, 7)]);
        let pixel = dxbc::STAGE_SLOTS;
        assert_eq!(ps.registers, [(pixel, 1), (pixel + dxbc::SAMPLER_BASE, 1)]);
        assert_eq!(ps.bindings.len(), 2);
        assert_eq!(ps.bindings[0].number, pixel);
        assert_eq!(ps.bindings[1].number, pixel + dxbc::SAMPLER_BASE);
        assert!(ps.words.contains(&0x00050057));
        write(&format!("{vs_name}.spv"), &vs.words);
        write(&format!("{ps_name}.spv"), &ps.words);
        if suffix.is_empty() {
            let mut typed = compile12(&load("typed_ps"), Stage::Pixel).unwrap();
            typed.link(&vs).unwrap();
            let ops = opcode_counts(&typed);
            assert_eq!([ops[87], ops[88]], [3, 1]);
            assert_eq!(typed.bindings.len(), 5);
            write("typed_ps.spv", &typed.words);
        }
        let programs = (vs.words, ps.words);
        if let Some(pair) = &reference {
            assert_eq!(pair, &programs);
        } else {
            reference = Some(programs);
        }
    }
}

fn check_dxil_conditions() {
    let vs = compile12(&fs::read("dxil/choose_vs.dxil").unwrap(), Stage::Vertex).unwrap();
    let mut ps = compile12(&fs::read("dxil/choose_ps.dxil").unwrap(), Stage::Pixel).unwrap();
    ps.link(&vs).unwrap();
    for (name, shader, expected) in [
        ("choose_vs", &vs, [1, 0, 0, 0, 0, 0]),
        ("choose_ps", &ps, [3, 1, 1, 1, 1, 2]),
    ] {
        let mut boolean = None;
        let mut float = None;
        let mut counts = [0; 6];
        let mut words = &shader.words[5..];
        while let Some(&word) = words.first() {
            let (op, rest) = words.split_at((word >> 16) as usize);
            match (word & 65535, &op[1..]) {
                (20, &[id]) => assert!(boolean.replace(id).is_none()),
                (22, &[id, 32]) => float = Some(id),
                (169, &[ty, _, _, _, _]) if Some(ty) == float => counts[0] += 1,
                (169, &[ty, _, _, _, _]) if Some(ty) == boolean => counts[1] += 1,
                (41, &[ty, _]) if Some(ty) == boolean => counts[2] += 1,
                (167, &[ty, _, _, _]) if Some(ty) == boolean => counts[3] += 1,
                (166, &[ty, _, _, _]) if Some(ty) == boolean => counts[4] += 1,
                (165, &[ty, _, _, _]) if Some(ty) == boolean => counts[5] += 1,
                _ => {}
            }
            words = rest;
        }
        assert!(boolean.is_some());
        assert_eq!(counts, expected, "{name}");
        write(&format!("{name}.spv"), &shader.words);
    }
}

fn opcode_counts(shader: &dxbc::Shader) -> [u32; 256] {
    let mut words = &shader.words[5..];
    let mut counts = [0; 256];
    while let Some(&word) = words.first() {
        let (op, rest) = words.split_at((word >> 16) as usize);
        counts[(op[0] & 65535) as usize] += 1;
        words = rest;
    }
    counts
}

fn check_dxil_casts() {
    let vertex = fs::read("dxil/cast_vs.dxil").unwrap();
    assert_eq!(dxbc::shader_stage(&vertex), Some(1));
    assert_eq!(dxbc::shader_stage11(&vertex), None);
    assert_eq!(dxbc::shader_stage(&vertex[..vertex.len() - 1]), None);
    let vs = compile12(&vertex, Stage::Vertex).unwrap();
    let counts = opcode_counts(&vs);
    for code in [109, 110, 111, 112, 124, 194, 198, 199] {
        assert!(counts[code] != 0, "missing cast or bit operation {code}");
    }
    write("cast_vs.spv", &vs.words);
    for (name, phis, selections) in [
        ("branch_ps", 3, 1),
        ("branch_kill", 1, 2),
        ("branch_int", 1, 1),
    ] {
        let pixel = fs::read(format!("dxil/{name}.dxil")).unwrap();
        assert_eq!(dxbc::shader_stage(&pixel), Some(0));
        let mut ps = compile12(&pixel, Stage::Pixel).unwrap();
        ps.link(&vs).unwrap();
        let counts = opcode_counts(&ps);
        assert_eq!(counts[245], phis);
        assert_eq!(counts[247], selections);
        assert_eq!(counts[250], selections);
        assert_eq!(counts[252], u32::from(name == "branch_kill"));
        if name == "branch_int" {
            assert!(counts[176] > 0 && counts[196] > 0 && counts[128] > 0);
        }
        write(&format!("{name}.spv"), &ps.words);
    }
}

fn check_depth_output(ps: &dxbc::Shader, outputs: usize) {
    let mut depth = None;
    let mut variables = 0;
    let mut replaces = 0;
    let mut stores = 0;
    let mut words = &ps.words[5..];
    while let Some(&word) = words.first() {
        let (op, rest) = words.split_at((word >> 16) as usize);
        match (word & 65535, &op[1..]) {
            (16, &[_, 12]) => replaces += 1, // DepthReplacing
            (59, &[_, _, 3]) => variables += 1,
            (71, &[id, 11, 22]) => assert!(depth.replace(id).is_none()), // BuiltIn FragDepth
            (62, &[ptr, _]) if Some(ptr) == depth => stores += 1,
            _ => {}
        }
        words = rest;
    }
    assert_eq!((replaces, stores, variables), (1, 1, outputs));
}

fn check_dxbc_depth(vs: &dxbc::Shader) {
    let blob = fs::read("depth_only11.dxbc").unwrap();
    let mut ps = compile(&blob, Stage::Pixel).unwrap();
    assert_eq!(ps.inputs.len(), 1);
    assert_eq!(ps.inputs[0].name, "TEXCOORD");
    let material = compile(&fs::read("material_vs.dxbc").unwrap(), Stage::Vertex).unwrap();
    ps.link(&material).unwrap();
    check_depth_output(&ps, 1);
    write("depth_only11.spv", &ps.words);
    let record = blob.windows(4).position(|s| s == b"OSGN").unwrap() + 16;
    for (offset, invalid) in [
        (4, 1u32),
        (8, 64),
        (12, 1),
        (16, 0),
        (20, 0xe03),
        (20, 0xf01),
    ] {
        let mut bad = blob.clone();
        bad[record + offset..record + offset + 4].copy_from_slice(&invalid.to_le_bytes());
        assert!(compile(&bad, Stage::Pixel).is_err());
    }
    let mut bad = blob;
    bad[record + 24] = b'X';
    assert!(compile(&bad, Stage::Pixel).is_err());

    let mut ps = compile(&fs::read("depth_color11.dxbc").unwrap(), Stage::Pixel).unwrap();
    ps.link(vs).unwrap();
    check_depth_output(&ps, 2);
    assert_eq!(opcode_counts(&ps)[245], 1);
    write("depth_color11.spv", &ps.words);
}

fn check_dxil_depth(vs: &dxbc::Shader) {
    let blob = fs::read("dxil/empty_ps.dxil").unwrap();
    let mut ps = compile12(&blob, Stage::Pixel).unwrap();
    ps.link(vs).unwrap();
    assert!(ps.inputs.is_empty() && ps.bindings.is_empty() && !ps.writes_color());
    let ops = opcode_counts(&ps);
    assert_eq!((ops[59], ops[62], ops[252], ops[253]), (0, 0, 0, 1));
    write("empty_ps.spv", &ps.words);

    let blob = fs::read("dxil/depth_ps.dxil").unwrap();
    assert!(compile12(&blob, Stage::Vertex).is_err());
    let mut ps = compile12(&blob, Stage::Pixel).unwrap();
    ps.link(vs).unwrap();
    assert!(ps.bindings.is_empty());
    check_depth_output(&ps, 2);
    write("depth_ps.spv", &ps.words);

    let chunk = blob.windows(4).position(|s| s == b"OSG1").unwrap();
    let record = chunk + 16 + 32; // SV_Depth follows SV_Target0 in this fixture.
    for (field, offset, expected, invalid) in [
        ("semantic index", 8, 0, 1),
        ("component type", 16, 3, 1),
        ("register", 20, u32::MAX, 1),
        ("component mask", 24, 0x0e01, 0x0e03),
    ] {
        let at = record + offset;
        assert_eq!(&blob[at..at + 4], &expected.to_le_bytes());
        let mut malformed = blob.clone();
        malformed[at..at + 4].copy_from_slice(&u32::to_le_bytes(invalid));
        assert!(
            compile12(&malformed, Stage::Pixel).is_err(),
            "accepted invalid SV_Depth {field}"
        );
    }
}

fn check_dxil() {
    let vertex = compile12(&fs::read("dxil/raw_vs.dxil").unwrap(), Stage::Vertex).unwrap();
    let mut pixel = compile12(&fs::read("dxil/raw_ps.dxil").unwrap(), Stage::Pixel).unwrap();
    assert!(vertex.vertex_id && vertex.inputs.is_empty());
    assert!(!pixel.vertex_id);
    assert_eq!(pixel.registers, [(161, 1), (318, 0)]);
    assert_eq!(pixel.bindings[0].layers, dxbc::Binding::RAW);
    assert_eq!(pixel.bindings[1].vectors, 1);
    pixel.link(&vertex).unwrap();
    write("raw_vs.spv", &vertex.words);
    write("raw_ps.spv", &pixel.words);

    let lod = fs::read("dxil/raw_lod.dxil").unwrap();
    assert!(compile12(&lod, Stage::Pixel).is_err());
    let mut heaps = Vec::new();
    let mut explicit = dxbc::compile12_with_heap(&lod, Stage::Pixel, &mut heaps).unwrap();
    explicit.link(&vertex).unwrap();
    let ops = opcode_counts(&explicit);
    assert_eq!((ops[87], ops[88]), (0, 1));
    assert_eq!(explicit.bindings.len(), 4);
    heaps.sort_by_key(|binding| binding.number);
    assert_eq!(heaps.len(), 2);
    assert_eq!((heaps[0].number, heaps[0].offset), (160, 0));
    assert_eq!((heaps[1].number, heaps[1].offset), (288, 32));
    assert!(
        heaps
            .iter()
            .all(|h| (h.raw, h.constant, h.word) == (161, 304, 0))
    );
    write("raw_lod.spv", &explicit.words);
    let folded = fs::read("dxil/raw_fold.dxil").unwrap();
    let mut bindings = Vec::new();
    let mut ps = dxbc::compile12_with_heap(&folded, Stage::Pixel, &mut bindings).unwrap();
    ps.link(&vertex).unwrap();
    let ops = opcode_counts(&ps);
    assert_eq!((ops[87], ops[245], ops[250]), (1, 2, 1));
    bindings.sort_by_key(|binding| binding.number);
    assert_eq!(bindings, heaps);
    write("raw_fold.spv", &ps.words);
    let conditional = fs::read("dxil/raw_conditional.dxil").unwrap();
    assert!(matches!(
        dxbc::compile12_with_heap(&conditional, Stage::Pixel, &mut Vec::new()),
        Err(reason) if reason == "conditional DXIL pixel heap resource"
    ));

    let instance = compile12(&fs::read("dxil/raw_instance.dxil").unwrap(), Stage::Vertex).unwrap();
    assert!(instance.vertex_id && instance.inputs.is_empty());
    let mut structured =
        compile12(&fs::read("dxil/raw_struct.dxil").unwrap(), Stage::Pixel).unwrap();
    structured.link(&instance).unwrap();
    assert_eq!(structured.registers, [(161, 1), (318, 0)]);
    assert_eq!(structured.bindings[0].layers, dxbc::Binding::RAW);
    assert_eq!(structured.bindings[0].vectors, 8);
    let ops = opcode_counts(&structured);
    assert_eq!((ops[68], ops[134], ops[176]), (2, 2, 2));
    let mut empty = compile12(&fs::read("dxil/raw_void.dxil").unwrap(), Stage::Pixel).unwrap();
    empty.link(&instance).unwrap();
    assert_eq!(opcode_counts(&empty)[62], 0);
    assert!(!empty.writes_color() && structured.writes_color());
    write("raw_instance.spv", &instance.words);
    write("raw_struct.spv", &structured.words);
    write("raw_void.spv", &empty.words);

    let indexed = compile12(&fs::read("dxil/indexed_vs.dxil").unwrap(), Stage::Vertex).unwrap();
    let counts = opcode_counts(&indexed);
    for op in [156, 157, 173, 177, 176] {
        assert_ne!(counts[op], 0, "missing indexed operation {op}");
    }
    assert_eq!(counts[245], 2);
    assert_eq!(counts[247], 2);
    let mut sampled = compile12(&fs::read("dxil/sample_ps.dxil").unwrap(), Stage::Pixel).unwrap();
    sampled.link(&indexed).unwrap();
    write("indexed_vs.spv", &indexed.words);
    check_dxil_casts();
    check_dxil_conditions();
    check_dxil_rows();
    check_dxil_half();
    check_dxil_sampling();
    let solid = compile12(&fs::read("dxil/solid.dxil").unwrap(), Stage::Pixel).unwrap();
    write("solid.spv", &solid.words);
    let vertex = fs::read("dxil/vertex.dxil").unwrap();
    let vs = compile12(&vertex, Stage::Vertex).unwrap();
    let legacy = compile(&fs::read("vs12.dxbc").unwrap(), Stage::Vertex).unwrap();
    assert_eq!(vs.words, legacy.words);
    assert!(inputs(&vertex).is_err());
    assert!(compile(&vertex, Stage::Vertex).is_err());
    assert!(compile12(&vertex, Stage::Pixel).is_err());
    write("vertex.spv", &vs.words);
    check_dxil_depth(&vs);
    let shifted = fs::read("dxil/shifted.dxil").unwrap();
    let shifted = compile12(&shifted, Stage::Vertex).unwrap();
    check_uniform_loads(
        &shifted,
        &[(dxbc::BUFFER_BASE + 3, 4, 2), (dxbc::BUFFER_BASE + 1, 1, 0)],
    );
    write("shifted.spv", &shifted.words);
    let project = compile12(&fs::read("dxil/project.dxil").unwrap(), Stage::Vertex).unwrap();
    assert_eq!(project.bindings.len(), 1);
    assert_eq!(project.bindings[0].vectors, 4);
    write("project.spv", &project.words);
    let mut screen = compile12(&fs::read("dxil/screen.dxil").unwrap(), Stage::Pixel).unwrap();
    screen.link(&project).unwrap();
    assert_eq!(screen.inputs.len(), 1);
    assert_eq!(screen.inputs[0].name, "COLOR");
    assert!(screen.words.windows(2).any(|op| op == [11, 15]));
    write("screen.spv", &screen.words);
    let mut gradients = compile12(&fs::read("dxil/gradients.dxil").unwrap(), Stage::Pixel).unwrap();
    gradients.link(&project).unwrap();
    let ops = opcode_counts(&gradients);
    assert_eq!([ops[210], ops[211], ops[213], ops[214]], [1; 4]);
    write("gradients.spv", &gradients.words);
    let mut table = compile12(&fs::read("dxil/table_ps.dxil").unwrap(), Stage::Pixel).unwrap();
    table.link(&vs).unwrap();
    assert!(table.bindings.is_empty());
    let ops = opcode_counts(&table);
    assert_eq!([ops[28], ops[65], ops[176], ops[171]], [2, 3, 3, 1]);
    write("table_ps.spv", &table.words);
    let translated = compile12(&fs::read("dxil/translated.dxil").unwrap(), Stage::Vertex).unwrap();
    assert_eq!(translated.bindings.len(), 1);
    assert_eq!(translated.bindings[0].vectors, 2);
    assert_eq!(translated.bindings[0].number, dxbc::BUFFER_BASE + 2);
    write("translated.spv", &translated.words);
    let mut cutout = compile12(&fs::read("dxil/cutout.dxil").unwrap(), Stage::Pixel).unwrap();
    cutout.link(&translated).unwrap();
    assert!(cutout.words.contains(&0x000100fc));
    write("cutout.spv", &cutout.words);
    for name in [
        "scaled",
        "passthrough",
        "swizzle",
        "trig",
        "angles_ps",
        "math_ps",
        "precise_color",
        "tinted",
    ] {
        let blob = fs::read(format!("dxil/{name}.dxil")).unwrap();
        assert!(compile12(&blob, Stage::Vertex).is_err());
        let mut ps = compile12(&blob, Stage::Pixel).unwrap();
        ps.link(&vs).unwrap();
        let mut reference = compile(&fs::read("linear12.dxbc").unwrap(), Stage::Pixel).unwrap();
        reference.link(&legacy).unwrap();
        assert_eq!(ps.words == reference.words, name == "passthrough");
        let mut ops = Vec::new();
        let mut strict = Vec::new();
        let mut arithmetic = Vec::new();
        let mut extended = Vec::new();
        let mut words = &ps.words[5..];
        while let Some(&word) = words.first() {
            assert!(word >> 16 > 0);
            ops.push(word & 65535);
            match word & 65535 {
                71 if word >> 16 == 3 && words[2] == 42 => strict.push(words[1]),
                12 => extended.push(words[4]),
                129 | 133 => arithmetic.push(words[2]),
                _ => {}
            }
            words = &words[(word >> 16) as usize..];
        }
        if name == "trig" {
            assert_eq!(extended, [13; 4]);
        }
        if name == "angles_ps" {
            extended.sort_unstable();
            assert_eq!(extended, [15, 16, 17, 19, 20, 21]);
        }
        if name == "math_ps" {
            extended.sort_unstable();
            assert_eq!(extended, [4, 10, 13, 79, 80, 81]);
            assert!(ops.contains(&148));
        }
        if name == "precise_color" {
            assert!(!arithmetic.is_empty());
            assert_eq!(strict, arithmetic);
        }
        if name == "scaled" {
            assert!(ops.contains(&129) && ops.contains(&133));
        }
        if name == "swizzle" {
            assert!(ops.contains(&131) && ops.contains(&136));
        }
        if name == "tinted" {
            ps.link(&shifted).unwrap();
            check_uniform_loads(&ps, &[(dxbc::STAGE_SLOTS + dxbc::BUFFER_BASE, 1, 0)]);
            assert_eq!(ops.iter().filter(|&&op| op == 133).count(), 4);
        } else {
            assert!(ps.bindings.is_empty());
        }
        write(&format!("{name}.spv"), &ps.words);
    }
    for name in ["count_ps", "early_ps"] {
        let mut ps = compile12(
            &fs::read(format!("dxil/{name}.dxil")).unwrap(),
            Stage::Pixel,
        )
        .unwrap();
        ps.link(&compile12(&vertex, Stage::Vertex).unwrap())
            .unwrap();
        let ops = opcode_counts(&ps);
        assert_eq!(ops[246], 1);
        assert!(ops[245] >= 1);
        write(&format!("{name}.spv"), &ps.words);
    }
    let loop_ps = fs::read("dxil/loop_ps.dxil").unwrap();
    let Err(reason) = compile12(&loop_ps, Stage::Pixel) else {
        panic!("DXIL loop unexpectedly accepted");
    };
    assert!(
        reason.contains("DXIL") && reason.contains("blocks="),
        "{reason}"
    );
    let flat = fs::read("dxil/flat.dxil").unwrap();
    let mut ps = compile12(&flat, Stage::Pixel).unwrap();
    ps.link(&compile12(&vertex, Stage::Vertex).unwrap())
        .unwrap();
    let annotations: Vec<_> = ps
        .words
        .windows(3)
        .filter(|op| op[0] == 0x30047 && op[2] == 14)
        .collect();
    assert_eq!(annotations.len(), 1);
    let id = annotations[0][1];
    assert!(ps.words.windows(4).any(|op| op == [0x4003b, op[1], id, 1]));
    write("flat.spv", &ps.words);
    let find = |needle: &[u8]| {
        vertex
            .windows(needle.len())
            .position(|s| s == needle)
            .unwrap()
    };
    let feature_mask = find(b"SFI0") + 8;
    let mut flagged = vertex.clone();
    flagged[feature_mask..feature_mask + 8].copy_from_slice(&(1u64 << 42).to_le_bytes());
    assert_eq!(dxbc::diagnostic_mask12(&vertex, 1), None);
    assert_eq!(dxbc::diagnostic_mask12(&flagged, 1), Some(1 << 42));
    assert_eq!(dxbc::diagnostic_mask12(&flagged, 0), None);
    assert!(compile12(&flagged, Stage::Vertex).is_err());
    let input = find(b"ISG1");
    let code = find(b"DXIL") + 8;
    let bc = find(b"BC\xc0\xde");
    for (offset, replacement) in [
        (find(b"SFI0") + 8, 1u32.to_le_bytes()),
        (input, *b"ISGN"),
        (input + 16, 1u32.to_le_bytes()),
        (input + 36, 32u32.to_le_bytes()),
        (find(b"COLOR"), *b"FAIL"),
        (code, 0x10067u32.to_le_bytes()),
        (code + 12, 0x105u32.to_le_bytes()),
        (code + 16, u32::MAX.to_le_bytes()),
        (code + 20, 4u32.to_le_bytes()),
        (bc, [0; 4]),
        (bc + 4, [255; 4]),
        (bc + 8, [255; 4]),
        (bc + 12, [0; 4]),
    ] {
        let mut malformed = vertex.clone();
        malformed[offset..offset + 4].copy_from_slice(&replacement);
        assert!(
            compile12(&malformed, Stage::Vertex).is_err(),
            "offset {offset}"
        );
    }
    for end in (bc + 4..vertex.len()).step_by(4) {
        let mut short = vertex[..end].to_vec();
        for (offset, n) in [
            (24, end),
            (code - 4, end - code),
            (code + 4, (end - code) / 4),
            (code + 20, end - bc),
        ] {
            short[offset..offset + 4].copy_from_slice(&(n as u32).to_le_bytes());
        }
        assert!(compile12(&short, Stage::Vertex).is_err());
    }
    println!("DXIL 6.0/6.6 interfaces, constant buffers, operations and rejection checks passed");
}

fn check_packed_varyings() {
    let vertex = fs::read("packed_vs.dxbc").unwrap();
    let pixel = fs::read("packed_ps.dxbc").unwrap();
    let vs = compile(&vertex, Stage::Vertex).unwrap();
    let mut ps = compile(&pixel, Stage::Pixel).unwrap();
    assert_eq!(ps.inputs.len(), 3);
    assert_eq!(opcode_counts(&vs)[62], 2); // Position and one packed output
    assert_eq!(opcode_counts(&vs)[12], 4); // Sin, cos and both
    assert_eq!(opcode_counts(&ps)[61], 1);
    let split_vs = compile(&fs::read("split_vs.dxbc").unwrap(), Stage::Vertex).unwrap();
    let mut split_ps = compile(&fs::read("split_ps.dxbc").unwrap(), Stage::Pixel).unwrap();
    assert!(ps.link(&split_vs).is_err());
    assert!(split_ps.link(&vs).is_err());
    ps.link(&vs).unwrap();
    split_ps.link(&split_vs).unwrap();
    write("packed_vs.spv", &vs.words);
    write("packed_ps.spv", &ps.words);
    write("split_vs.spv", &split_vs.words);
    write("split_ps.spv", &split_ps.words);

    // A full register is not enough. Neighbouring semantics own y and w
    // in the narrow producer, while the wide consumer needs all of yzw.
    let wide_vs = compile(&fs::read("wide_vs.dxbc").unwrap(), Stage::Vertex).unwrap();
    let mut wide_ps = compile(&fs::read("wide_ps.dxbc").unwrap(), Stage::Pixel).unwrap();
    let reason = wide_ps.link(&vs).unwrap_err();
    assert!(reason.contains("unmatched DXBC varying BLUE0:t3.e"));
    assert!(reason.contains("BLUE0:t3.4"));
    let mut packed = compile(&vertex, Stage::Vertex).unwrap();
    assert!(wide_ps.link11(&mut packed).is_err());
    wide_ps.link(&wide_vs).unwrap();
    write("wide_vs.spv", &wide_vs.words);
    write("wide_ps.spv", &wide_ps.words);

    let mut direct = compile(&fs::read("direct_vs.dxbc").unwrap(), Stage::Vertex).unwrap();
    let mut consumer = compile(&fs::read("direct_ps.dxbc").unwrap(), Stage::Pixel).unwrap();
    let original = consumer.words.clone();
    assert!(consumer.link(&direct).is_err());
    consumer.link11(&mut direct).unwrap();
    assert_eq!(consumer.words, original);
    write("direct_vs.spv", &direct.words);
    write("direct_ps.spv", &consumer.words);

    let second_input = pixel.windows(4).position(|w| w == b"ISGN").unwrap() + 16 + 24;
    for (field, bad) in [(20, 2), (20, 5), (12, 1)] {
        let mut invalid = pixel.clone();
        invalid[second_input + field] = bad;
        assert!(compile(&invalid, Stage::Pixel).is_err());
    }
    let mut invalid = vertex.clone();
    let both = invalid
        .windows(4)
        .position(|w| w == 0x0a00004du32.to_le_bytes())
        .unwrap();
    invalid[both + 16..both + 20].copy_from_slice(&0u32.to_le_bytes());
    assert_eq!(
        compile(&invalid, Stage::Vertex).err().as_deref(),
        Some("invalid DXBC paired destinations")
    );
}

fn check_arithmetic(vs: &dxbc::Shader) {
    for name in ["loop_ps", "loop_immediate"] {
        let mut ps = compile(&fs::read(format!("{name}.dxbc")).unwrap(), Stage::Pixel).unwrap();
        ps.link(vs).unwrap();
        let ops = opcode_counts(&ps);
        assert_eq!((ops[175], ops[245], ops[246]), (1, 2, 1));
        assert_eq!(ps.bindings.len(), usize::from(name == "loop_ps"));
        write(&format!("{name}.spv"), &ps.words);
    }
    for name in [
        "dot_ps",
        "float_ps",
        "mask_ps",
        "indexed_ps",
        "indexed_branch_ps",
        "uint_target_ps",
    ] {
        let blob = fs::read(format!("{name}.dxbc")).unwrap();
        let mut ps = compile(&blob, Stage::Pixel).unwrap();
        assert!(ps.bindings.is_empty());
        ps.link(vs).unwrap();
        write(&format!("{name}.spv"), &ps.words);
    }
    let reject = |name: &str, old: &[u32], new: &[u32], expected: &str| {
        let mut blob = fs::read(format!("{name}.dxbc")).unwrap();
        let pattern: Vec<_> = old.iter().copied().flat_map(u32::to_le_bytes).collect();
        let offset = blob
            .windows(pattern.len())
            .position(|x| x == pattern)
            .unwrap();
        let replacement: Vec<_> = new.iter().copied().flat_map(u32::to_le_bytes).collect();
        blob[offset..offset + pattern.len()].copy_from_slice(&replacement);
        let error = compile_known(&blob, Stage::Pixel)
            .err()
            .expect("invalid DXBC accepted");
        assert!(
            error.contains(expected),
            "{name} error {error:?}, expected {expected:?}"
        );
    };
    for (old, new, reason) in [
        (0x04000863, 0x04001063, "declaration mismatch"),
        (0x04000863, 0x04000862, "declaration mismatch"),
        (0x04000863, 0x04002064, "declaration mismatch"),
        (0x101012, 0x101022, "undeclared DXBC interface"),
        (0x10100a, 0x10101a, "uninitialized DXBC source component"),
    ] {
        reject("front_face_ps", &[old], &[new], reason);
    }
    reject(
        "front_face_ps",
        &[0x101012, 6, 9],
        &[0x101012, 6, 1],
        "declaration mismatch",
    );
    for (old, new) in [
        (0x40e00000u32, 0x43000000u32),
        (0x40e00000, 0x7f800000),
        (0x40e00000, 0x40e00001),
        (0xbf800000, 0x7fc00000),
        (0xbf800000, 0xcb800001),
        (0x100246, 0x100146),
        (0x03000003, 0x03040003),
        (0x0b000048, 0x0b000045),
        (0x0b000048, 0x0b00000b),
        (0x100082, 0x100042),
    ] {
        reject("search_ps", &[old], &[new], "unproven DXBC float search");
    }
    for (old, new) in [
        ([0x100082, 0], [0x100042, 1]),
        ([0x10001a, 2], [0x10000a, 2]),
        ([0x100022, 2], [0x100012, 2]),
        ([0x100012, 2], [0x100042, 0]),
        ([0x3f800000, 0], [0x3f000000, 0]),
        ([0x100246, 0], [0x100146, 0]),
    ] {
        reject("search_ps", &old, &new, "unproven DXBC float search");
    }
    for (old, new) in [
        (0xc0000000, 0x40000000),
        (0xc0000000, 0xff800000),
        (0xc0000000, 0),
        (0x03000003, 0x03040003),
        (0x0b000048, 0x0b000045),
        (0x208046, 0x208006),
        (0x3f000000, 0x7fc00000),
    ] {
        reject("edge_walk_ps", &[old], &[new], "unproven DXBC float search");
    }
    for (old, new) in [
        ([0xc0000000, 0], [0xc0000000, 0x3f800000]),
        ([0x10000a, 1], [0x10000a, 0]),
        ([0x10001a, 1], [0x10002a, 1]),
        ([0x100012, 2], [0x100012, 0]),
        ([0x1000f2, 1], [0x1000f2, 0]),
        ([0x100022, 2], [0x100012, 2]),
    ] {
        reject("edge_walk_ps", &old, &new, "unproven DXBC float search");
    }
    for name in ["scan_bits", "scan_empty", "scan_wrap", "scan_cycle"] {
        let blob = fs::read(format!("{name}.dxbc")).unwrap();
        let mut ps = compile(&blob, Stage::Pixel).unwrap();
        ps.link(vs).unwrap();
        let ops = opcode_counts(&ps);
        assert_eq!((ops[126], ops[195], ops[246], ops[252]), (2, 2, 2, 0));
        assert_eq!(ops[127], 0);
        assert!(compile12(&blob, Stage::Pixel).is_err());
        write(&format!("{name}.spv"), &ps.words);
    }
    for (old, new) in [
        (32u32, 0u32),
        (65535, 65536),
        (2047, 4095),
        (0xffffffe0, 0),
        (0xffffff81, 0xffffff82),
        (23, 22),
    ] {
        reject("scan_bits", &[0x4001, old], &[0x4001, new], "mask scan");
    }
    reject("scan_bits", &[0x03000003], &[0x03040003], "mask scan");
    // A stale word, raw cursor bits or mutable packed bound invalidates the cycle proof.
    for (old, new) in [
        ([0x100012, 1, 0x10001a, 2], [0x100012, 1, 0x10000a, 1]),
        ([0x100012, 1, 0x10001a, 2], [0x100012, 1, 0x10001a, 1]),
        (
            [0x0800001e, 0x100082, 0, 0x10003a],
            [0x0800001e, 0x100012, 0, 0x10003a],
        ),
    ] {
        reject("scan_bits", &old, &new, "mask scan");
    }
    reject(
        "switch11_first",
        &[0x4001, 0xffffffff],
        &[0x4001, 0x80000000],
        "switch label",
    );
    reject(
        "switch11_last",
        &[0x0100000a],
        &[0x01000017],
        "return switch",
    );
    reject(
        "switch11_default",
        &[0x0100003e],
        &[0x01000002],
        "switch return",
    );
    reject("gather_ps", &[0x10602a], &[0x10604a], "sampler selector");
    reject(
        "gather_cube_xy",
        &[0x10600a],
        &[0x10601a],
        "sampler selector",
    );
    reject(
        "gather_cube_xy",
        &[0x0300085a],
        &[0x0300005a],
        "comparison sampler",
    );
    for samples in [2, 4, 8] {
        let name = format!("depth{samples}x_ps");
        let blob = fs::read(format!("{name}.dxbc")).unwrap();
        assert!(compile12(&blob, Stage::Pixel).is_err());
        let mut ps = compile(&blob, Stage::Pixel).unwrap();
        ps.link(vs).unwrap();
        let ops = opcode_counts(&ps);
        assert_eq!([ops[95], ops[104], ops[107]], [samples + 2; 3]);
        assert_eq!(ps.bindings[0].layers, dxbc::Binding::MSAA_BASE + samples);
        write(&format!("{name}.spv"), &ps.words);
    }
    reject(
        "depth4x_ps",
        &[0x04042058],
        &[0x04032058],
        "resource declaration",
    );
    reject(
        "depth4x_ps",
        &[0x04042058],
        &[0x04001858],
        "multisample load",
    );
    reject("depth4x_ps", &[0x4001, 4], &[0x4002, 4], "multisample load");
    reject("loop_ps", &[0x4001, 1], &[0x4001, 0], "loop increment");
    reject(
        "loop_ps",
        &[0x10003a, 0],
        &[0x10002a, 0],
        "conditional break",
    );
    reject(
        "loop_ps",
        &[0x01000016],
        &[0x01000030],
        "expected DXBC loop comparison",
    );
    reject("loop_ps", &[0x01000016], &[0x0100003e], "loop opcode");
    reject(
        "loop_ps",
        &[0x208006, 1, 0],
        &[0x208006, 1, 1],
        "out of range",
    );
    let gradient = compile(&fs::read("derivative_ps.dxbc").unwrap(), Stage::Pixel).unwrap();
    write("derivative_ps.spv", &gradient.words);
    reject("derivative_ps", &[0x0500000b], &[0x0500080b], "opcode 11");
    reject("derivative_ps", &[0x0500000c], &[0x0500080c], "opcode 12");
    let query = compile(&fs::read("resinfo_ps.dxbc").unwrap(), Stage::Pixel).unwrap();
    assert_eq!(query.bindings.len(), 2);
    assert!(query.words.contains(&0x50067)); // OpImageQuerySizeLod
    assert!(query.words.contains(&0x4006a)); // OpImageQueryLevels
    write("resinfo_ps.spv", &query.words);
    reject("resinfo_ps", &[0x107b46, 3], &[0x107b46, 4], "undeclared");
    reject("resinfo_ps", &[0x20800a], &[0x208e46], "scalar");
    reject("resinfo_ps", &[0x0800103d], &[0x0800183d], "opcode 61");
    let repeated = compile(&fs::read("fetch_loop_ps.dxbc").unwrap(), Stage::Pixel).unwrap();
    let counts = opcode_counts(&repeated);
    assert_eq!(counts[95], 2); // OpImageFetch
    assert_eq!(counts[103], 1); // One size query, even across the back edge
    assert_eq!(counts[106], 0); // Both reads use mip zero
    assert_eq!(counts[49], 1); // One optional specialization, off by default
    assert!(repeated.words.windows(2).any(|w| w == [1, 0x100 + 3]));
    write("fetch_loop_ps.spv", &repeated.words);
    let fetch = compile(&fs::read("fetch_ps.dxbc").unwrap(), Stage::Pixel).unwrap();
    assert_eq!(fetch.bindings.len(), 2);
    assert_eq!(fetch.bindings[1].number, dxbc::STAGE_SLOTS + 3);
    assert!(fetch.words.contains(&0x7005f)); // OpImageFetch with Lod
    write("fetch_ps.spv", &fetch.words);
    reject("fetch_ps", &[0x107e46, 3], &[0x107e46, 4], "undeclared");
    reject("fetch_ps", &[0x100082, 0], &[0x100042, 0], "uninitialized");
    reject(
        "bias_ps",
        &[0x20800a, 1, 0],
        &[0x20800a, 1, 2],
        "out of range",
    );
    reject(
        "gradient_ps",
        &[0x208e46, 1, 0, 0x208e46, 1, 1],
        &[0x208e46, 1, 0, 0x208e46, 1, 2],
        "out of range",
    );
    reject(
        "varying_ps",
        &[0x04000859],
        &[0x04000059],
        "dynamic indexing",
    );
    reject(
        "varying_ps",
        &[0x03000862],
        &[0x03001062],
        "declaration mismatch",
    );
    reject(
        "varying_ps",
        &[0x4208e46, 1, 0x10000a, 1],
        &[0x4208e46, 1, 0x10001a, 1],
        "uninitialized",
    );
    reject(
        "indexed_ps",
        &[0x203012, 3, 1],
        &[0x203012, 3, 2],
        "out of range",
    );
    reject(
        "indexed_ps",
        &[0x203012, 3, 1],
        &[0x203012, 3, 0],
        "uninitialized",
    );
    reject("indexed_ps", &[0x420300a, 3], &[0x420300a, 4], "undeclared");
    reject(
        "indexed_ps",
        &[0x4000069, 3, 2],
        &[0x4000069, 3, 4097],
        "declaration",
    );
    reject("dot_ps", &[0x100032, 0], &[0x100012, 0], "uninitialized");
    reject("dot_ps", &[0x102012, 0], &[0x102022, 0], "unwritten");
    reject(
        "float_ps",
        &[0x80101e46, 0xc1],
        &[0x80101e46, 0x101],
        "modifier",
    );
    reject("mask_ps", &[0x0a000018], &[0x0a002018], "mask saturation");
    reject(
        "extended_ps",
        &[0x800000c2],
        &[0x80000182],
        "dimension mismatch",
    );
    reject("extended_ps", &[0x155543], &[0x111103], "sample extension");
    reject("extended_ps", &[0x100886a], &[0x100106a], "opcode 106");
    reject(
        "extended_ps",
        &[0x101e46, 1],
        &[0x101e46, 0],
        "uninitialized",
    );
    println!("DXBC arithmetic, masks and rejection checks passed");
}

fn check_pixel_atomics() {
    let blob = fs::read("atomic_ps.dxbc").unwrap();
    let ps = compile(&blob, Stage::Pixel).unwrap();
    assert!(compile12(&blob, Stage::Pixel).is_err());
    let ops = opcode_counts(&ps);
    assert_eq!([ops[68], ops[234], ops[245], ops[250]], [6, 3, 2, 6]);
    assert_eq!(ps.bindings.len(), 3);
    for (b, (number, stride)) in ps.bindings.iter().zip([(321, 4), (322, 1), (324, 4)]) {
        assert_eq!(
            (b.number, b.vectors, b.layers),
            (number, stride, dxbc::Binding::RAW)
        );
    }
    for (token, delta, value) in [
        (0x11e000u32, 4, 0u32),
        (0x11e000, 4, 2),
        (0x11e000, 4, 8),
        (0x11e000, 8, 6),
        (0x11e000, 8, 4),
        (0x11ee46, 4, 7),
        (0x11e0f2, 0, 0x11e052),
        (0x11e0f2, 4, 7),
        (0x11e0f2, 20, 4),
        (0x100012, 0, 0x100032),
    ] {
        let mut invalid = blob.clone();
        let i = invalid
            .windows(4)
            .position(|x| x == token.to_le_bytes())
            .unwrap()
            + delta;
        invalid[i..i + 4].copy_from_slice(&value.to_le_bytes());
        assert!(compile(&invalid, Stage::Pixel).is_err());
    }
    write("atomic_ps.spv", &ps.words);
}

fn check_pixel_store() {
    let blob = fs::read("pixelstore_ps.dxbc").unwrap();
    let vs = compile(&fs::read("vertexid_vs.dxbc").unwrap(), Stage::Vertex).unwrap();
    let mut ps = compile(&blob, Stage::Pixel).unwrap();
    ps.link(&vs).unwrap();
    assert!(compile12(&blob, Stage::Pixel).is_err());
    let ops = opcode_counts(&ps);
    assert_eq!([ops[99], ops[104], ops[176], ops[250]], [1, 1, 2, 1]);
    let [binding] = ps.bindings.as_slice() else {
        panic!()
    };
    assert_eq!(
        (binding.number, binding.layers, binding.vectors),
        (321, 1, 0)
    );
    for (token, delta, value) in [
        (0x11e000u32, 0, 0x107000u32),
        (0x11e000, 4, 0),
        (0x11e000, 4, 8),
        (0x11e000, 8, 0x4444),
        (0x11e0f2, 0, 0x11e032),
        (0x11e0f2, 4, 2),
    ] {
        let mut invalid = blob.clone();
        let i = invalid
            .windows(4)
            .position(|x| x == token.to_le_bytes())
            .unwrap()
            + delta;
        invalid[i..i + 4].copy_from_slice(&value.to_le_bytes());
        assert!(compile(&invalid, Stage::Pixel).is_err());
    }
    write("pixelstore_ps.spv", &ps.words);
}

fn check_structured_vertex() {
    let blob = fs::read("structured_vs.dxbc").unwrap();
    let vs = compile(&blob, Stage::Vertex).unwrap();
    let mut ps = compile(&fs::read("structured_ps.dxbc").unwrap(), Stage::Pixel).unwrap();
    ps.link(&vs).unwrap();
    assert!(compile12(&blob, Stage::Vertex).is_err());
    let ops = opcode_counts(&vs);
    assert_eq!([ops[68], ops[134], ops[137]], [5, 7, 1]);
    assert_eq!(vs.bindings.len(), 2);
    for (slot, b) in vs.bindings.iter().enumerate() {
        assert_eq!(
            (b.number, b.layers, b.vectors),
            (slot as u32, dxbc::Binding::RAW, [5, 1][slot])
        );
    }
    for (from, to) in [
        ([0x107000u32, 0, 20], [0x107000, 0, 0]),
        ([0x107000, 0, 20], [0x107000, 0, 21]),
        ([0x107000, 0, 20], [0x107000, 0, 2052]),
        ([0x107000, 1, 4], [0x107000, 0, 4]),
        ([0x4001, 16, 0x107006], [0x4001, 18, 0x107006]),
        ([0x4001, 16, 0x107006], [0x4001, 20, 0x107006]),
        ([0x4001, 16, 0x107006], [0x4001, 16, 0x107e46]),
        (
            [0x8000a302, 0x199983, 0x1020f2],
            [0x80008302, 0x199983, 0x1020f2],
        ),
    ] {
        let mut invalid = blob.clone();
        let pattern: Vec<_> = from.into_iter().flat_map(u32::to_le_bytes).collect();
        let replacement: Vec<_> = to.into_iter().flat_map(u32::to_le_bytes).collect();
        let offset = invalid
            .windows(pattern.len())
            .position(|x| x == pattern)
            .unwrap();
        invalid[offset..offset + pattern.len()].copy_from_slice(&replacement);
        assert!(compile(&invalid, Stage::Vertex).is_err());
    }
    write("structured_vs.spv", &vs.words);
    write("structured_ps.spv", &ps.words);
}

fn check_uint_vertex() {
    let vertex = fs::read("uint11_vs.dxbc").unwrap();
    let vs = compile(&vertex, Stage::Vertex).unwrap();
    assert!(vs.inputs == inputs(&vertex).unwrap());
    assert!(vs.inputs[1].accepts_vertex_format(17));
    assert!(vs.inputs[2].accepts_vertex_format(42));
    assert!(!vs.inputs[0].accepts_vertex_format(42));
    assert!(!vs.inputs[2].accepts_vertex_format(41));
    assert!(compile12(&vertex, Stage::Vertex).is_err());
    write("uint11_vs.spv", &vs.words);
    for name in ["switch11_first", "switch11_last", "switch11_default"] {
        let blob = fs::read(format!("{name}.dxbc")).unwrap();
        let mut ps = compile(&blob, Stage::Pixel).unwrap();
        ps.link(&vs).unwrap();
        let ops = opcode_counts(&ps);
        assert_eq!((ops[251], ops[245]), (1, 1));
        write(&format!("{name}.spv"), &ps.words);
    }
    let isgn = u32::from_le_bytes(vertex[32..36].try_into().unwrap()) as usize;
    let mut signed = vertex;
    signed[isgn + 8 + 8 + 24 + 12] = 2;
    assert!(inputs(&signed).is_err());
    assert!(compile(&signed, Stage::Vertex).is_err());
}

fn check_integer_varyings() {
    let vertex = fs::read("varying_vs.dxbc").unwrap();
    let mut pixel = fs::read("varying_ps.dxbc").unwrap();
    let vs = compile(&vertex, Stage::Vertex).unwrap();
    let mut ps = compile(&pixel, Stage::Pixel).unwrap();
    assert!(inputs(&vertex).unwrap() == vs.inputs);
    assert_eq!(vs.inputs.len(), 2);
    assert_eq!(ps.inputs.len(), 3);
    ps.link(&vs).unwrap();
    for (name, shader) in [("varying_vs.spv", &vs), ("varying_ps.spv", &ps)] {
        let flat = shader
            .words
            .windows(3)
            .filter(|op| op[0] == 0x30047 && op[2] == 14)
            .count();
        assert_eq!(flat, 2);
        write(name, &shader.words);
    }
    let isgn = u32::from_le_bytes(pixel[32..36].try_into().unwrap()) as usize;
    pixel[isgn + 8 + 8 + 12] = 2; // A signed input cannot consume an unsigned varying.
    let mut mismatch = compile(&pixel, Stage::Pixel).unwrap();
    assert!(mismatch.link(&vs).is_err());
    let isgn = u32::from_le_bytes(vertex[32..36].try_into().unwrap()) as usize;
    let mut invalid = vertex;
    invalid[isgn + 8 + 8 + 12] = 1;
    assert!(inputs(&invalid).is_err());
    assert!(compile(&invalid, Stage::Vertex).is_err());
}

fn benchmark() {
    use std::{hint::black_box, time::Instant};
    for (label, vs, ps) in [
        ("DXBC", "vs12.dxbc", "ps12.dxbc"),
        ("DXBC math", "vs12.dxbc", "float_ps.dxbc"),
        ("DXBC mask", "vs12.dxbc", "mask_ps.dxbc"),
        ("DXIL", "dxil/vertex.dxil", "dxil/scaled.dxil"),
    ] {
        let vertex = fs::read(vs).unwrap();
        let pixel = fs::read(ps).unwrap();
        let mut samples = [0; 11];
        for sample in &mut samples {
            let start = Instant::now();
            for _ in 0..2000 {
                let vs = dxbc::compile12(black_box(&vertex), Stage::Vertex).unwrap();
                let mut ps = dxbc::compile12(black_box(&pixel), Stage::Pixel).unwrap();
                ps.link(&vs).unwrap();
                black_box((&vs.words, &ps.words));
            }
            *sample = start.elapsed().as_nanos() / 2000;
        }
        samples.sort_unstable();
        println!("{label} VS+PS translate and link median_ns={}", samples[5]);
    }
}

fn check_line_sampling() {
    let vs = compile12(&fs::read("blit_vs.dxbc").unwrap(), Stage::Vertex).unwrap();
    for name in ["line_ps", "line_gradient_ps", "line_bias_ps", "line_lod_ps"] {
        let mut blob = fs::read(format!("{name}.dxbc")).unwrap();
        assert!(compile(&blob, Stage::Pixel).is_err());
        let mut ps = compile12(&blob, Stage::Pixel).unwrap();
        ps.link(&vs).unwrap();
        assert_eq!(ps.bindings[1].number, dxbc::STAGE_SLOTS);
        assert_eq!(ps.bindings[1].layers, dxbc::Binding::TEXTURE1D);
        write(&format!("{name}.spv"), &ps.words);
        let ext = blob
            .windows(4)
            .rposition(|v| v == 0x82u32.to_le_bytes())
            .unwrap();
        blob[ext] = 0xc2;
        assert!(compile12(&blob, Stage::Pixel).is_err());
    }
}

fn check_volume_sampling() {
    let vs = compile12(&fs::read("blit_vs.dxbc").unwrap(), Stage::Vertex).unwrap();
    let blob = fs::read("volume_ps.dxbc").unwrap();
    let mut ps = compile12(&blob, Stage::Pixel).unwrap();
    assert_eq!(ps.words, compile(&blob, Stage::Pixel).unwrap().words);
    ps.link(&vs).unwrap();
    assert_eq!(ps.bindings.len(), 2);
    assert_eq!(
        ps.bindings[0].number,
        dxbc::STAGE_SLOTS + dxbc::SAMPLER_BASE
    );
    assert_eq!(ps.bindings[1].number, dxbc::STAGE_SLOTS);
    assert_eq!(ps.bindings[1].layers, u32::MAX - 1);
    let mut uvw = None;
    let mut sampled = false;
    let mut volume = false;
    let mut words = &ps.words[5..];
    while let Some(&token) = words.first() {
        let (op, rest) = words.split_at((token >> 16) as usize);
        match (token & 65535, &op[1..]) {
            (25, &[_, _, 2, 0, 0, 0, 1, 0]) => volume = true,
            (79, &[_, id, _, _, 0, 1, 2]) => uvw = Some(id),
            (87, &[_, _, _, uv]) => sampled = uvw == Some(uv),
            _ => {}
        }
        words = rest;
    }
    assert!(volume && sampled);
    write("volume_ps.spv", &ps.words);
    for (token, bad) in [
        (0x142u32, 0xc2u32),  // SAMPLE declares 2D.
        (0x101046, 0x101e46), // TEXCOORD.z is not initialized.
        (0x5555, 0x4444),
        (0x04002858, 0x04003058), // Cube declaration.
    ] {
        let mut invalid = blob.clone();
        let p = invalid
            .windows(4)
            .rposition(|v| v == token.to_le_bytes())
            .unwrap();
        invalid[p..p + 4].copy_from_slice(&bad.to_le_bytes());
        assert!(compile12(&invalid, Stage::Pixel).is_err());
    }
    let cs = dxbc::compile_compute(&fs::read("volume_sample_cs.dxbc").unwrap()).unwrap();
    assert_eq!(cs.bindings[1].layers, u32::MAX - 1);
    assert_eq!(cs.bindings[1].number, 0);
    assert_eq!(cs.bindings[2].layers, 1);
    assert_eq!(cs.bindings[2].number, dxbc::STAGE_SLOTS);
    write("volume_sample_cs.spv", &cs.words);
    let cs = dxbc::compile_compute(&fs::read("depth_compare_cs.dxbc").unwrap()).unwrap();
    assert_eq!(cs.bindings.len(), 3);
    write("depth_compare_cs.spv", &cs.words);
    let cs = dxbc::compile_compute(&fs::read("resinfo_cs.dxbc").unwrap()).unwrap();
    assert_eq!(cs.bindings.len(), 2);
    write("resinfo_cs.spv", &cs.words);
}

fn check_heap_compute() {
    let cs = fs::read("dxil/cs_main.dxil").unwrap();
    let (mut slots, mut heaps) = (Vec::new(), Vec::new());
    let shader = dxbc::compile_compute12(&cs, &mut slots, &mut heaps).unwrap();
    assert_eq!(shader.threads, [8, 8, 1]);
    assert_eq!(shader.sum_pitch, None);
    assert!(!shader.partition);
    assert_eq!(shader.window, None);
    assert_eq!(shader.linear, None);
    assert_eq!(shader.scatter, None);
    assert_eq!(slots, [(1, 1), (158, 0), (0, 0), (160, 0)]);
    assert_eq!(
        shader
            .bindings
            .iter()
            .map(|b| (b.number, b.vectors, b.layers))
            .collect::<Vec<_>>(),
        [
            (1, 0, dxbc::Binding::RAW),
            (144, 1, 0),
            (0, 0, 1),
            (160, 0, 1)
        ]
    );
    assert_eq!(
        heaps
            .iter()
            .map(|b| (b.number, b.raw, b.constant, b.word, b.offset))
            .collect::<Vec<_>>(),
        [(0, 1, 144, 0, 4), (160, 1, 144, 0, 36)]
    );
    write("cs_main.spv", &shader.words);
    let grouped = fs::read("dxil/cs_group.dxil").unwrap();
    let group = dxbc::compile_compute12(&grouped, &mut slots, &mut heaps).unwrap();
    assert_eq!(group.threads, [8, 4, 2]);
    assert_eq!(slots, [(1, 1), (158, 0), (0, 0), (160, 0)]);
    let mut ids = Vec::new();
    let mut words = &group.words[5..];
    while let Some(word) = words.first() {
        let (op, next) = words.split_at((word >> 16) as usize);
        if op[0] & 65535 == 71 && op[2] == 11 {
            ids.push(op[3]);
        }
        words = next;
    }
    ids.sort_unstable();
    assert_eq!(ids, [26, 27, 28, 29]);
    write("cs_group.spv", &group.words);
    let scalar = fs::read("dxil/cs_scalar.dxil").unwrap();
    let scalar = dxbc::compile_compute12(&scalar, &mut slots, &mut heaps).unwrap();
    assert_eq!(scalar.bindings[3].number, dxbc::STAGE_SLOTS);
    assert_eq!(scalar.bindings[3].vectors, 1);
    write("cs_scalar.spv", &scalar.words);
    let pair = fs::read("dxil/cs_pair.dxil").unwrap();
    let pair = dxbc::compile_compute12(&pair, &mut slots, &mut heaps).unwrap();
    assert_eq!(pair.bindings[3].number, dxbc::STAGE_SLOTS);
    assert_eq!(pair.bindings[3].vectors, 2);
    assert!(pair.words.windows(2).any(|op| op == [2 << 16 | 17, 49]));
    write("cs_pair.spv", &pair.words);
    assert!(dxbc::compile_compute(&cs).is_err());
    let check = |data: &[u8]| {
        let mut slots = Vec::new();
        let mut heaps = Vec::new();
        assert!(dxbc::compile_compute12(data, &mut slots, &mut heaps).is_err());
        assert!(slots.is_empty() && heaps.is_empty());
    };
    for name in ["cs_static", "cs_static60", "cs_space", "cs_empty"] {
        let blob = fs::read(format!("dxil/{name}.dxil")).unwrap();
        let shader = dxbc::compile_compute12(&blob, &mut slots, &mut heaps).unwrap();
        assert!(heaps.is_empty());
        if name == "cs_empty" {
            assert_eq!(shader.threads, [64, 1, 1]);
            assert!(slots.is_empty() && shader.bindings.is_empty());
        } else {
            assert_eq!(shader.threads, [8, 8, 1]);
            if name == "cs_space" {
                assert_eq!(slots, [(0, 2), (163, 3), (144, 1)]);
                assert_eq!(shader.bindings[1].number, 163);
                assert_eq!(shader.bindings[1].vectors, 1);
            } else {
                assert!(slots.is_empty());
                assert_eq!(shader.bindings.len(), 2);
                assert_eq!(shader.bindings[0].number, 0);
                assert_eq!(shader.bindings[1].number, 160);
                assert_eq!(shader.bindings[1].vectors, 0);
            }
        }
        write(&format!("{name}.spv"), &shader.words);
        let header = blob.windows(4).position(|chunk| chunk == b"DXIL").unwrap() + 8;
        for version in [0x66u32, 0x50067, 0x5005f] {
            let mut invalid = blob.clone();
            invalid[header..header + 4].copy_from_slice(&version.to_le_bytes());
            check(&invalid);
        }
    }
    let sampled = fs::read("dxil/cs_sample.dxil").unwrap();
    let shader = dxbc::compile_compute12(&sampled, &mut slots, &mut heaps).unwrap();
    assert_eq!(shader.threads, [8, 8, 1]);
    assert_eq!(slots, [(1, 1), (158, 0), (0, 0), (128, 0), (160, 0)]);
    assert_eq!(
        heaps
            .iter()
            .map(|b| (b.number, b.raw, b.constant, b.word, b.offset))
            .collect::<Vec<_>>(),
        [
            (0, 1, 144, 0, 4),
            (128, 1, 144, 0, 20),
            (160, 1, 144, 0, 36)
        ]
    );
    write("cs_sample.spv", &shader.words);
    let branch = fs::read("dxil/cs_branch.dxil").unwrap();
    let shader = dxbc::compile_compute12(&branch, &mut slots, &mut heaps).unwrap();
    assert_eq!(shader.threads, [8, 8, 1]);
    assert_eq!(slots, [(1, 1), (158, 0), (160, 0), (128, 0), (0, 0)]);
    write("cs_branch.spv", &shader.words);
    let extent = fs::read("dxil/cs_extent.dxil").unwrap();
    let shader = dxbc::compile_compute12(&extent, &mut slots, &mut heaps).unwrap();
    assert_eq!(shader.threads, [8, 8, 1]);
    assert_eq!(slots, [(1, 1), (158, 0), (160, 0), (0, 0), (128, 0)]);
    write("cs_extent.spv", &shader.words);
    let skip = fs::read("dxil/cs_skip.dxil").unwrap();
    assert_eq!(
        dxbc::compile_compute12(&skip, &mut Vec::new(), &mut Vec::new())
            .err()
            .as_deref(),
        Some("conditional DXIL heap descriptor")
    );
    let late = fs::read("dxil/cs_late.dxil").unwrap();
    check(&late);
    assert_eq!(
        dxbc::compile_compute12(&late, &mut Vec::new(), &mut Vec::new())
            .err()
            .as_deref(),
        Some("conditional DXIL heap descriptor")
    );
    let pos = sampled
        .windows(4)
        .position(|chunk| chunk == b"SFI0")
        .unwrap()
        + 8;
    for flags in [0u32, 0x2000000, 0x4000000, 0x6004000, 0x6000800] {
        let mut invalid = sampled.clone();
        invalid[pos..pos + 4].copy_from_slice(&flags.to_le_bytes());
        check(&invalid);
    }
    for end in 0..cs.len() {
        check(&cs[..end]);
    }
    for (tag, delta, values) in [
        (*b"SFI0", 8, [0u32, 0x6000000, 0x2004000, 0x2000800]),
        (*b"DXIL", 8, [0x66, 0x10066, 0x50065, 0x50067]),
    ] {
        let pos = cs.windows(4).position(|chunk| chunk == tag).unwrap() + delta;
        for value in values {
            let mut invalid = cs.clone();
            invalid[pos..pos + 4].copy_from_slice(&value.to_le_bytes());
            check(&invalid);
        }
    }
}

fn check_compute() {
    check_heap_compute();
    use dxbc::{ComputeShader, compile_compute};
    let clear = ComputeShader::clear_rect().unwrap();
    assert_eq!(clear.threads, [8, 8, 1]);
    assert_eq!(clear.bindings.len(), 2);
    assert_eq!(clear.bindings[0].number, dxbc::BUFFER_BASE);
    assert_eq!(clear.bindings[1].number, dxbc::STAGE_SLOTS);
    write("clear_rect.spv", &clear.words);
    let filter = compile_compute(&fs::read("filter_cs.dxbc").unwrap()).unwrap();
    assert_eq!(filter.threads, [8, 8, 1]);
    assert_eq!(filter.bindings.len(), 4);
    write("filter_cs.spv", &filter.words);
    for (name, group, layers) in [
        ("tile_cs", [8, 8, 1], 1),
        ("volume_cs", [4, 4, 4], u32::MAX - 1),
    ] {
        let blob = fs::read(format!("{name}.dxbc")).unwrap();
        let shader: ComputeShader = compile_compute(&blob).unwrap();
        assert_eq!(shader.threads, group);
        assert_eq!(shader.bindings.len(), 1);
        assert_eq!(shader.bindings[0].number, dxbc::STAGE_SLOTS);
        assert_eq!(shader.bindings[0].layers, layers);
        assert!(compile(&blob, Stage::Pixel).is_err());
        write(&format!("{name}.spv"), &shader.words);
        let position = |word: u32| {
            blob.as_chunks::<4>()
                .0
                .iter()
                .position(|b| *b == word.to_le_bytes())
                .unwrap()
                * 4
        };
        let at = position(0x11e000) - 4;
        let mut coherent = blob.clone();
        coherent[at + 2] |= 1; // D3D11_SB_GLOBALLY_COHERENT_ACCESS
        let global = compile_compute(&coherent).unwrap();
        assert_eq!(global.bindings[0].layers, layers);
        let decorated = |words: &[u32]| words.windows(3).any(|w| w[0] == 0x30047 && w[2] == 23);
        assert!(!decorated(&shader.words));
        assert!(decorated(&global.words));
        write(&format!("{name}_coherent.spv"), &global.words);
        coherent[at + 2] |= 2;
        assert!(compile_compute(&coherent).is_err());
        let mut divergent = blob.clone();
        let at = position(0x0304001f);
        for (i, token) in [0x0204001fu32, 0x2400a, 0x0100003a].iter().enumerate() {
            divergent[at + i * 4..at + i * 4 + 4].copy_from_slice(&token.to_le_bytes());
        }
        assert!(
            matches!(compile_compute(&divergent),Err(message) if message.contains("opcode 190"))
        );
        let mut small = blob.clone();
        let at = position(0x11f000) + 12;
        small[at..at + 4].copy_from_slice(&32u32.to_le_bytes());
        let checked = compile_compute(&small).unwrap();
        assert!(checked.words.len() > shader.words.len());
        write(&format!("{name}_guarded.spv"), &checked.words);
        for (word, delta, replacement) in [
            (0x0400009bu32, 1, 0u32),
            (0x0400009b, 3, 65),
            (0x0400009b, 2, 1024),
            (0x11f000, 2, 6),
            (0x11f000, 3, 8193),
            (0x11e000, 1, 64),
            (0x11e0f2, 1, 1),
            (0x11f006, 1, 1),
            (0x010018be, 0, 0x010008be),
            (0x0304001f, 1, 0x10000a),
            (0x03000006, 2, 2),
            (0x01000017, 0, 0x01000015),
            (0x01000015, 0, 0x0100003e),
        ] {
            let mut invalid = blob.clone();
            let offset = position(word) + delta * 4;
            invalid[offset..offset + 4].copy_from_slice(&replacement.to_le_bytes());
            assert!(
                compile_compute(&invalid).is_err(),
                "token {word:#x} delta={delta}"
            );
        }
        for n in 0..blob.len() {
            assert!(compile_compute(&blob[..n]).is_err());
        }
    }
    let kernel = |name: &str| {
        let shader = compile_compute(&fs::read(format!("{name}.dxbc")).unwrap()).unwrap();
        write(&format!("{name}.spv"), &shader.words);
        shader
    };
    for name in [
        "field_cs",
        "group_cs",
        "image_cs",
        "array_cs",
        "atomic_cs",
        "indexed_cs",
        "raw_group_cs",
        "arg_word_cs",
    ] {
        kernel(name);
    }
    // Integer views keep their type, and only the one that is loaded from can be read.
    let integers = kernel("integer_cs");
    let kinds: Vec<_> = integers
        .bindings
        .iter()
        .map(|b| (b.number, b.vectors))
        .collect();
    let base = dxbc::STAGE_SLOTS;
    assert_eq!(kinds, [(0, 4), (base, 4), (base + 1, 4)]);
    let images = |words: &[u32]| {
        let mut words = &words[5..];
        let mut formats = Vec::new();
        while let Some(&word) = words.first() {
            let (op, rest) = words.split_at((word >> 16) as usize);
            if op[0] & 65535 == 25 && op[7] == 2 {
                formats.push(op[8]);
            }
            words = rest;
        }
        formats
    };
    for name in ["unorm_cs", "snorm_cs"] {
        let normalized = kernel(name);
        assert_eq!(images(&normalized.words), [0]);
        assert!(
            normalized
                .bindings
                .iter()
                .all(|b| b.number < base || b.vectors == 0)
        );
    }
    let high = kernel("high_cs");
    assert!(high.bindings.iter().any(|b| b.number == base + 63));
    let atomic = kernel("image_atomic_cs");
    assert_eq!(images(&atomic.words), [33]);
    assert_eq!(atomic.bindings[0].vectors, dxbc::Binding::ATOMIC_R32_UINT);
    assert_eq!(images(&integers.words), [0, 0]);
    assert_eq!(images(&kernel("tile_cs").words), [4, 4]);
    assert!(compile_compute(&fs::read("vs12.dxbc").unwrap()).is_err());
    println!("DXBC compute inputs, thread groups, memory and control flow checks passed");
}

fn main() {
    for name in ["registers", "sparse", "dxil/registers"] {
        let ext = if name.starts_with("dxil/") {
            "dxil"
        } else {
            "dxbc"
        };
        let read = |stage| fs::read(format!("{name}_{stage}.{ext}")).unwrap();
        let mut vs = compile12(&read("vs"), Stage::Vertex).unwrap();
        let mut ps = compile12(&read("ps"), Stage::Pixel).unwrap();
        ps.link_graphics(&mut vs).unwrap();
        let original = (vs.words.clone(), ps.words.clone());
        ps.link_graphics(&mut vs).unwrap();
        assert_eq!((&vs.words, &ps.words), (&original.0, &original.1));
        write(&format!("{name}_vs.spv"), &vs.words);
        write(&format!("{name}_ps.spv"), &ps.words);
    }
    check_compute();
    if std::env::var_os("BLACK_BENCHMARK_SHADERS").is_some() {
        benchmark();
    }
    check_dxil();
    let vertex = fs::read("vs.dxbc").unwrap();
    let mut coords = fs::read("position_ps.dxbc").unwrap();
    let mut position = compile(&coords, Stage::Pixel).unwrap();
    assert_eq!(position.inputs.len(), 1);
    position
        .link(&compile(&vertex, Stage::Vertex).unwrap())
        .unwrap();
    write("position_ps.spv", &position.words);
    let pos = coords
        .windows(4)
        .position(|w| w == 0x04002064u32.to_le_bytes())
        .unwrap();
    coords[pos + 12..pos + 16].copy_from_slice(&8u32.to_le_bytes());
    assert!(compile(&coords, Stage::Pixel).is_err());
    let mut unused = fs::read("unused_vs.dxbc").unwrap();
    let sparse = compile(&unused, Stage::Vertex).unwrap();
    assert!(sparse.inputs == inputs(&unused).unwrap());
    assert_eq!(sparse.inputs.len(), 2);
    assert_eq!(opcode_counts(&sparse)[61], 2);
    assert_eq!(compile12(&unused, Stage::Vertex).unwrap().inputs.len(), 3);
    write("unused_vs.spv", &sparse.words);
    let last_source = unused.len() - 8;
    unused[last_source..last_source + 4].copy_from_slice(&2u32.to_le_bytes());
    assert_eq!(
        compile(&unused, Stage::Vertex).err().as_deref(),
        Some("uninitialized DXBC source")
    );
    let pixel = fs::read("ps.dxbc").unwrap();
    let vs = compile(&vertex, Stage::Vertex).unwrap();
    let mut ps = compile(&pixel, Stage::Pixel).unwrap();
    check_arithmetic(&vs);
    check_dxbc_depth(&vs);
    let gather = compile(&fs::read("gather_ps.dxbc").unwrap(), Stage::Pixel).unwrap();
    assert_eq!(opcode_counts(&gather)[96], 1);
    write("gather_ps.spv", &gather.words);
    for name in [
        "cube_shadow_xy",
        "cube_shadow_zx",
        "gather_cube_xy",
        "gather_cube_zx",
    ] {
        let mut ps = compile(&fs::read(format!("{name}.dxbc")).unwrap(), Stage::Pixel).unwrap();
        ps.link(&vs).unwrap();
        assert_eq!(
            opcode_counts(&ps)[if name.starts_with("gather") { 97 } else { 90 }],
            4
        );
        assert_eq!(ps.bindings[1].layers, dxbc::Binding::CUBE_COMPARISON);
        write(&format!("{name}.spv"), &ps.words);
    }
    let blob = fs::read("mrt11_ps.dxbc").unwrap();
    let mut mrt = compile(&blob, Stage::Pixel).unwrap();
    mrt.link(&vs).unwrap();
    assert_eq!(mrt.color_masks12(), [15, 15, 15, 15, 0, 0, 0, 0]);
    write("mrt11_ps.spv", &mrt.words);
    let mut mrt12 = compile12(&fs::read("mrt12_ps.dxbc").unwrap(), Stage::Pixel).unwrap();
    mrt12.link(&vs).unwrap();
    assert_eq!(mrt12.color_masks12(), [15, 15, 15, 15, 0, 0, 0, 0]);
    write("mrt12_ps.spv", &mrt12.words);
    let last = blob.windows(4).position(|s| s == b"OSGN").unwrap() + 16 + 3 * 24;
    for (offset, invalid) in [(4, 2u32), (4, 4), (16, 0), (16, 4)] {
        let mut bad = blob.clone();
        bad[last + offset..last + offset + 4].copy_from_slice(&invalid.to_le_bytes());
        assert!(compile(&bad, Stage::Pixel).is_err());
        assert!(compile12(&bad, Stage::Pixel).is_err());
    }
    let red = compile(&fs::read("red11_ps.dxbc").unwrap(), Stage::Pixel).unwrap();
    assert_eq!(red.color_masks12(), [1, 0, 0, 0, 0, 0, 0, 0]);
    write("red11_ps.spv", &red.words);
    check_packed_varyings();
    let layout = fs::read("layout_only.dxbc").unwrap();
    assert!(inputs(&layout).unwrap() == vs.inputs);
    assert!(inputs(&layout[..layout.len() - 1]).is_err());
    assert_eq!(
        compile(&layout, Stage::Vertex).err().as_deref(),
        Some("missing DXBC OSGN")
    );
    assert_eq!(dxbc::shader_stage11(&layout), None);
    check_structured_vertex();
    check_pixel_store();
    check_pixel_atomics();
    let read = compile(&fs::read("buffer_read_ps.dxbc").unwrap(), Stage::Pixel).unwrap();
    assert_eq!(opcode_counts(&read)[68], 2);
    assert_eq!(read.bindings.len(), 2);
    for (i, binding) in read.bindings.iter().enumerate() {
        assert_eq!(
            (binding.number, binding.layers, binding.vectors),
            (160 + i as u32, dxbc::Binding::RAW, [1, 4][i])
        );
    }
    write("buffer_read_ps.spv", &read.words);
    check_uint_vertex();
    check_integer_varyings();
    assert!(inputs(&vertex).unwrap() == vs.inputs);
    assert!(compile(&vertex, Stage::Pixel).is_err());
    assert!(compile(&pixel, Stage::Vertex).is_err());
    let mut mismatch = compile(&pixel, Stage::Pixel).unwrap();
    mismatch.inputs[0].index += 1;
    assert!(mismatch.link(&vs).is_err());
    let unlinked = ps.words.clone();
    ps.link(&vs).unwrap();
    assert_ne!(unlinked, ps.words);
    write("vs.spv", &vs.words);
    write("ps.spv", &ps.words);
    let vs12 = compile(&fs::read("vs12.dxbc").unwrap(), Stage::Vertex).unwrap();
    assert_eq!(vs.words, vs12.words);
    write("vs12.spv", &vs12.words);
    for name in ["ps12", "linear12", "constant12_ps"] {
        let mut shader = compile(&fs::read(format!("{name}.dxbc")).unwrap(), Stage::Pixel).unwrap();
        shader.link(&vs12).unwrap();
        assert_eq!(shader.words == ps.words, name == "ps12");
        write(&format!("{name}.spv"), &shader.words);
    }
    let mut sample = compile12(&fs::read("sample12_ps.dxbc").unwrap(), Stage::Pixel).unwrap();
    sample
        .link(&compile12(&fs::read("blit_vs.dxbc").unwrap(), Stage::Vertex).unwrap())
        .unwrap();
    assert_eq!(sample.bindings.len(), 3);
    write("sample12_ps.spv", &sample.words);
    let textured = fs::read("material_vs.dxbc").unwrap();
    let instance = compile(&fs::read("instance_vs.dxbc").unwrap(), Stage::Vertex).unwrap();
    let mut colors = compile(&fs::read("instance_ps.dxbc").unwrap(), Stage::Pixel).unwrap();
    assert_eq!(instance.inputs.len(), 2);
    colors.link(&instance).unwrap();
    let grid = compile(&fs::read("grid_vs.dxbc").unwrap(), Stage::Vertex).unwrap();
    colors.link(&grid).unwrap();
    write("grid_vs.spv", &grid.words);
    write("instance_vs.spv", &instance.words);
    write("instance_ps.spv", &colors.words);
    let mut layer_blob = fs::read("layer_vs.dxbc").unwrap();
    let layered = compile(&layer_blob, Stage::Vertex).unwrap();
    assert!(layered.writes_layer() && !vs.writes_layer());
    assert!(layered.inputs.len() == 2 && inputs(&layer_blob).unwrap() == layered.inputs);
    write("layer_vs.spv", &layered.words);
    let instance_decl = layer_blob
        .windows(4)
        .position(|w| w == 0x04000060u32.to_le_bytes())
        .unwrap();
    layer_blob[instance_decl + 12] = 4;
    assert!(compile(&layer_blob, Stage::Vertex).is_err());
    let mut extended = compile(&fs::read("extended_ps.dxbc").unwrap(), Stage::Pixel).unwrap();
    assert_eq!(extended.inputs.len(), 1);
    extended
        .link(&compile(&textured, Stage::Vertex).unwrap())
        .unwrap();
    write("extended_ps.spv", &extended.words);
    let sampled = fs::read("material_ps.dxbc").unwrap();
    // The pixel signature reserves xyzw but the sampler only consumes xy.
    let mut wide = sampled.clone();
    let isgn = u32::from_le_bytes(wide[32..36].try_into().unwrap()) as usize;
    let mask = isgn + 8 + 8 + 20;
    assert_eq!(&wide[mask..mask + 2], &[3, 3]);
    wide[mask] = 15;
    let material = compile(&textured, Stage::Vertex).unwrap();
    let mut partial = compile(&wide, Stage::Pixel).unwrap();
    partial.link(&material).unwrap();
    let mut narrow = compile(&sampled, Stage::Pixel).unwrap();
    narrow.link(&material).unwrap();
    assert_eq!(partial.words, narrow.words);
    wide[mask + 1] = 7;
    let mut missing = compile(&wide, Stage::Pixel).unwrap();
    assert!(missing.link(&material).is_err());
    let blob = fs::read("uniform_loop_ps.dxbc").unwrap();
    let mut loop_ps = compile(&blob, Stage::Pixel).unwrap();
    loop_ps
        .link(&compile(&textured, Stage::Vertex).unwrap())
        .unwrap();
    let counts = opcode_counts(&loop_ps);
    assert_eq!((counts[87], counts[246]), (1, 1));
    write("uniform_loop_ps.spv", &loop_ps.words);

    let face = fs::read("front_face_ps.dxbc").unwrap();
    for (compiler, name) in [
        (compile as fn(_, _) -> _, "front_face_ps.spv"),
        (compile12, "front_face12_ps.spv"),
    ] {
        let mut ps = compiler(&face, Stage::Pixel).unwrap();
        assert_eq!(ps.inputs.len(), 1);
        assert_eq!(ps.inputs[0].name, "TEXCOORD");
        ps.link(&compiler(&textured, Stage::Vertex).unwrap())
            .unwrap();
        assert!(
            ps.words
                .windows(4)
                .any(|w| w[0] == 0x40047 && w[2..] == [11, 17])
        );
        write(name, &ps.words);
    }
    let search = fs::read("search_ps.dxbc").unwrap();
    for (start, end) in [(-1.0f32, -1.0f32), (-1.0, 127.0), (16777215.0, 16777216.0)] {
        let mut bounded = search.clone();
        for (old, new) in [(-1.0f32, start), (7.0f32, end)] {
            let offset = bounded
                .windows(4)
                .position(|w| w == old.to_le_bytes())
                .unwrap();
            bounded[offset..offset + 4].copy_from_slice(&new.to_le_bytes());
        }
        assert!(compile(&bounded, Stage::Pixel).is_ok());
    }
    let mut ps = compile(&search, Stage::Pixel).unwrap();
    assert!(compile12(&search, Stage::Pixel).is_err());
    ps.link(&compile(&textured, Stage::Vertex).unwrap())
        .unwrap();
    let counts = opcode_counts(&ps);
    assert_eq!((counts[87], counts[88], counts[246]), (0, 1, 1));
    write("search_ps.spv", &ps.words);
    let walk = fs::read("edge_walk_ps.dxbc").unwrap();
    assert!(compile12(&walk, Stage::Pixel).is_err());
    let mut ps = compile(&walk, Stage::Pixel).unwrap();
    ps.link(&compile(&textured, Stage::Vertex).unwrap())
        .unwrap();
    let counts = opcode_counts(&ps);
    assert_eq!((counts[87], counts[88], counts[246]), (0, 4, 4));
    assert_eq!((counts[42], counts[166]), (4, 4));
    write("edge_walk_ps.spv", &ps.words);

    check_line_sampling();
    check_volume_sampling();
    assert_eq!(dxbc::shader_stage11(&sampled), Some(0));
    assert_eq!(dxbc::shader_stage11(&textured), Some(1));
    let bias = fs::read("bias_ps.dxbc").unwrap();
    let gradient = fs::read("gradient_ps.dxbc").unwrap();
    let cube_gradient = fs::read("cube_gradient.dxbc").unwrap();
    let volume_gradient = fs::read("volume_gradient.dxbc").unwrap();
    let array_gradient = fs::read("array_gradient.dxbc").unwrap();
    let explicit = fs::read("lod_ps.dxbc").unwrap();
    let cube = fs::read("cube_ps.dxbc").unwrap();
    let cube_lod = fs::read("cube_lod.dxbc").unwrap();
    let array = fs::read("array_ps.dxbc").unwrap();
    let array_lod = fs::read("array_lod.dxbc").unwrap();
    let fetch = compile(&fs::read("array_load_ps.dxbc").unwrap(), Stage::Pixel).unwrap();
    assert_eq!(fetch.bindings.len(), 2);
    write("array_load_ps.spv", &fetch.words);
    let material = compile(&textured, Stage::Vertex).unwrap();
    assert_eq!(material.bindings.len(), 1);
    assert_eq!(material.bindings[0].number, dxbc::BUFFER_BASE + 1);
    write("material_vs.spv", &material.words);
    for (blob, filename) in [
        (&sampled, "material_ps.spv"),
        (&bias, "bias_ps.spv"),
        (&gradient, "gradient_ps.spv"),
        (&cube_gradient, "cube_gradient.spv"),
        (&volume_gradient, "volume_gradient.spv"),
        (&array_gradient, "array_gradient.spv"),
        (&explicit, "lod_ps.spv"),
        (&cube, "cube_ps.spv"),
        (&cube_lod, "cube_lod.spv"),
        (&array, "array_ps.spv"),
        (&array_lod, "array_lod.spv"),
    ] {
        let mut ps = compile(blob, Stage::Pixel).unwrap();
        assert_eq!(ps.bindings.len(), 3);
        if filename == "bias_ps.spv" {
            assert!(ps.words.windows(7).any(|op| op[0] == 0x70057 && op[5] == 1));
        } else if filename.contains("gradient") {
            assert!(ps.words.windows(8).any(|op| op[0] == 0x80058 && op[5] == 4));
        }
        assert_eq!(ps.bindings[0].vectors, 2);
        assert_eq!(
            ps.bindings[0].number,
            dxbc::STAGE_SLOTS + dxbc::BUFFER_BASE + 1
        );
        assert_eq!(
            ps.bindings[1].number,
            dxbc::STAGE_SLOTS + dxbc::SAMPLER_BASE + 2
        );
        assert_eq!(ps.bindings[2].number, dxbc::STAGE_SLOTS + 3);
        assert_eq!(
            ps.bindings[2].layers,
            if filename.starts_with("array") {
                u32::MAX
            } else if filename.starts_with("volume") {
                u32::MAX - 1
            } else if filename.starts_with("cube") {
                6
            } else {
                1
            }
        );
        ps.link(&material).unwrap();
        write(filename, &ps.words);
    }
    for (token, invalid) in [(0x202u32, 0xc2u32), (0x100042, 0x100082)] {
        let mut malformed = array.clone();
        let index = malformed
            .windows(4)
            .rposition(|bytes| bytes == token.to_le_bytes())
            .unwrap();
        malformed[index..index + 4].copy_from_slice(&invalid.to_le_bytes());
        assert!(compile(&malformed, Stage::Pixel).is_err());
    }
    for (token, bad_reg) in [(0x107e46u32, 4u32), (0x106000, 99), (0x208e46, 14)] {
        let mut invalid = sampled.clone();
        let pos = invalid
            .windows(4)
            .rposition(|bytes| bytes == token.to_le_bytes())
            .unwrap();
        invalid[pos + 4..pos + 8].copy_from_slice(&bad_reg.to_le_bytes());
        assert!(compile(&invalid, Stage::Pixel).is_err());
    }
    let mut overflow = sampled.clone();
    let pos = overflow
        .windows(4)
        .rposition(|b| b == 0x208e46u32.to_le_bytes())
        .unwrap();
    overflow[pos + 8..pos + 12].copy_from_slice(&2u32.to_le_bytes());
    assert!(compile(&overflow, Stage::Pixel).is_err());
    for (blob, stage) in [
        (&vertex, Stage::Vertex),
        (&pixel, Stage::Pixel),
        (&textured, Stage::Vertex),
        (&sampled, Stage::Pixel),
    ] {
        for len in 0..blob.len() {
            let mut truncated = blob[..len].to_vec();
            if len >= 28 {
                truncated[24..28].copy_from_slice(&(len as u32).to_le_bytes());
            }
            assert!(compile(&truncated, stage).is_err());
        }
        let mut malformed = blob.clone();
        let offset = u32::from_le_bytes(blob[40..44].try_into().unwrap()) as usize;
        malformed[offset + 16..offset + 20].copy_from_slice(&0u32.to_le_bytes());
        assert!(compile(&malformed, stage).is_err());
        let mut duplicate = blob.clone();
        duplicate.copy_within(32..36, 36);
        assert!(compile(&duplicate, stage).is_err());
        let mut overrun = blob.clone();
        overrun[32..36].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(compile(&overrun, stage).is_err());
    }
    println!("DXBC shader interfaces and rejection checks passed");
}
