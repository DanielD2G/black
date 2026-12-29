//! Private inputs stay outside the tree. Isolated pixel stages get a matching
//! pass-through vertex signature. This checks pipeline creation, never draws.
use super::*;
#[allow(dead_code)]
#[path = "../../../../tools/pipeline12.rs"]
mod trace;
use crate::dxil as compiler;
use std::{fs, path::Path, process::Command};

fn vertex(ps: &[u8], dir: &Path) -> Result<Vec<u8>> {
    use std::fmt::Write;
    let mut src = String::from("struct Output {\n");
    let mut position = false;
    for (i, input) in compiler::signature(ps, true)?.iter().enumerate() {
        if input.system == 1 {
            position = true;
            src.push_str("float4 pos: SV_Position;\n");
        } else if input.system == 0 {
            let ty = match input.component {
                1 => "uint",
                2 => "int",
                3 => "float",
                _ => return Err("unsupported DXIL varying type".into()),
            };
            let interp = if input.component == 3 {
                ""
            } else {
                "nointerpolation "
            };
            let width = input.mask.count_ones();
            if width == 0
                || !input
                    .name
                    .iter()
                    .all(|c| c.is_ascii_alphanumeric() || *c == b'_')
            {
                return Err("bad varying".into());
            }
            writeln!(
                src,
                "{interp}{ty}{width} v{i}: {}{};",
                String::from_utf8_lossy(input.name),
                input.index
            )
            .unwrap();
        }
    }
    if !position {
        src.push_str("float4 pos: SV_Position;\n");
    }
    src.push_str("}; Output main() { Output v=(Output)0; v.pos.w=1; return v; }");
    let source = dir.join("vs.hlsl");
    let out = dir.join("vs.dxil");
    fs::write(&source, src).unwrap();
    let result = Command::new(std::env::var_os("DXC").unwrap_or_else(|| "dxc".into()))
        .arg(source)
        .arg("-Fo")
        .arg(&out)
        .args([
            "-E",
            "main",
            "-T",
            "vs_6_0",
            "-Qstrip_debug",
            "-Qstrip_reflect",
            "-Vd",
        ])
        .output()
        .unwrap();
    if !result.status.success() {
        return Err(String::from_utf8_lossy(&result.stderr).into_owned());
    }
    Ok(fs::read(out).unwrap())
}

fn pipeline(raw: *mut c_void, code: &[u8], pair: bool, dir: &Path) -> Result<()> {
    let companion;
    let (vs, ps) = if pair {
        let n =
            u32::from_le_bytes(code.get(24..28).ok_or("short pair")?.try_into().unwrap()) as usize;
        code.split_at_checked(n).ok_or("short pair")?
    } else {
        match compiler::stage(code) {
            Some(5) => {
                let module = compiler::compile(code, 5)?;
                return spirv::create(raw, None, &[(5, &module)], None)?.wait();
            }
            Some(1) => (code, &[][..]),
            Some(0) => {
                companion = vertex(code, dir)?;
                (companion.as_slice(), code)
            }
            _ => return Err("unexpected stage".into()),
        }
    };
    let mut attrs = Vec::new();
    let mut offset = 0;
    for elem in compiler::signature(vs, true)? {
        if elem.system != 0 {
            continue;
        }
        let format = match (elem.component, elem.mask.count_ones()) {
            (3, 1) => 41,
            (3, 2) => 16,
            (3, 3) => 6,
            (3, 4) => 2,
            (1, 1) => 42,
            (1, 2) => 17,
            _ => return Err("unsupported replay attribute".into()),
        };
        attrs.push(Attribute::replay(elem.register, format, offset));
        offset += Attribute::width(format).unwrap();
    }
    let vertex = compiler::compile(vs, 1)?;
    let mut stages = vec![(1, &vertex)];
    let mut graphics = spirv::Graphics {
        attributes: &attrs,
        topology: 3,
        samples: 1,
        ..Default::default()
    };
    let mut pixel;
    if !ps.is_empty() {
        pixel = compiler::compile(ps, 0)?;
        compiler::link(vs, ps, &mut pixel.words)?;
        stages.push((0, &pixel));
        graphics.writes = compiler::targets(ps)?;
        graphics.count = graphics
            .writes
            .iter()
            .rposition(|&m| m != 0)
            .map_or(0, |i| i as u32 + 1);
        graphics.formats[..graphics.count as usize].fill(28);
    }
    if graphics.count == 0 {
        graphics.depth_format = 40;
        graphics.depth = 19;
    }
    spirv::create(raw, None, &stages, Some(&graphics))?.wait()
}

#[test]
#[ignore = "requires local DXIL captures, DXC and MoltenVK"]
fn captured_pipelines() {
    let dir = std::env::var_os("BLACK_REPLAY_DIR").expect("run tools/check-vulkan12");
    spirv::with_gpu(|raw| {
        let mut errors = 0;
        for (folder, ext) in [("diagnostics12", "dxil"), ("shader-pairs", "pair")] {
            let mut paths = fs::read_dir(Path::new(".local").join(folder))
                .unwrap()
                .map(|p| p.unwrap().path())
                .filter(|p| p.extension().is_some_and(|e| e == ext))
                .collect::<Vec<_>>();
            paths.sort();
            assert!(!paths.is_empty());
            let mut passed = 0;
            for (i, path) in paths.iter().enumerate() {
                match pipeline(
                    raw,
                    &fs::read(path).unwrap(),
                    ext == "pair",
                    Path::new(&dir),
                ) {
                    Ok(()) => passed += 1,
                    Err(e) => {
                        eprintln!("{ext} {} failed: {e}", i + 1);
                        errors += 1;
                    }
                }
            }
            println!("Vulkan {ext} pipelines={passed}/{}", paths.len());
        }
        if let Some(log) = std::env::var_os("BLACK_REPLAY_PSO") {
            errors += states(raw, Path::new(&dir), Path::new(&log));
        }
        assert_eq!(errors, 0);
    });
}

// Fixed-state records contain no bytecode or identities. Supply our own stages,
// with the same topology, and exercise each *complete* state on Vulkan.
fn states(raw: *mut c_void, dir: &Path, log: &Path) -> usize {
    let mut records = std::collections::BTreeSet::new();
    for line in fs::read_to_string(log).unwrap().lines() {
        if let Some(record) = trace::parse(line).unwrap() {
            records.insert(record);
        }
    }
    assert!(!records.is_empty());
    let [vs, ps, hs, ds] = [
        ("vertex", "vs", 1),
        ("pixel", "ps", 0),
        ("hull", "hs", 3),
        ("domain", "ds", 4),
    ]
    .map(|(entry, profile, stage)| {
        let out = dir.join("vs.dxil");
        let result = Command::new(std::env::var_os("DXC").unwrap_or_else(|| "dxc".into()))
            .args(["probes/dxil/tessellation.hlsl", "-Fo"])
            .arg(&out)
            .args([
                "-E",
                entry,
                "-T",
                &format!("{profile}_6_0"),
                "-Qstrip_debug",
                "-Qstrip_reflect",
                "-Vd",
            ])
            .output()
            .unwrap();
        assert!(result.status.success());
        compiler::compile(&fs::read(out).unwrap(), stage).unwrap()
    });
    let attrs = [Attribute::replay(0, 2, 0)];
    let mut complete = 0;
    let mut failed = 0;
    let mut partial = 0;
    for record in &records {
        if record.missing().is_some() {
            if !records.iter().any(|r| r.corroborates(record)) {
                partial += 1;
            }
            continue;
        }
        complete += 1;
        let fixed = state::State(record.fixed.0);
        let (f, mrt) = fixed.validate_colors(&record.colors, true).unwrap();
        let mut graphics = spirv::Graphics {
            attributes: &attrs,
            topology: fixed.0[33],
            samples: f.samples,
            depth_format: fixed.depth_format(),
            depth: f.depth,
            stencil: f.stencil.ops,
            cull: f.cull - 1,
            ccw: f.ccw,
            depth_clamp: u32::from(f.depth_clamp),
            bias: f.bias,
            extra: f.extra,
            count: fixed.0[34],
            formats: mrt.formats,
            writes: mrt.writes,
            patch_points: if f.patches { 3 } else { 0 },
        };
        if graphics.count == 1 {
            graphics.formats[0] = f.format;
            graphics.writes[0] = f.color;
        }
        let mut stages = vec![(1, &vs)];
        if f.patches {
            stages.extend([(3, &hs), (4, &ds)]);
        }
        if graphics.count != 0 || graphics.depth_format == 0 {
            stages.push((0, &ps));
        }
        if let Err(reason) =
            spirv::create(raw, None, &stages, Some(&graphics)).and_then(|p| p.wait())
        {
            eprintln!(
                "state {complete} targets={} depth={} rejected {reason}",
                graphics.count, graphics.depth_format
            );
            failed += 1;
        }
    }
    println!(
        "Vulkan fixed states={}/{complete} incomplete={partial} variants={}",
        complete - failed,
        records.len() - complete - partial
    );
    failed
}
