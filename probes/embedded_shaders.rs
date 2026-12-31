#[allow(dead_code)]
#[path = "../src/win/d3d11/dxbc.rs"]
mod dxbc;
#[cfg(black_tessellation)]
#[allow(dead_code)]
#[path = "../src/dxil.rs"]
mod dxil;
#[cfg(black_tessellation)]
#[path = "../src/dxil_spirv.rs"]
#[allow(dead_code)]
mod dxil_spirv;
#[cfg(black_tessellation)]
use dxbc::{BUFFER_BASE, Binding, SAMPLER_BASE, STAGE_SLOTS};
#[cfg(black_tessellation)]
type Result<T> = std::result::Result<T, String>;
#[cfg(black_tessellation)]
#[allow(dead_code)]
#[path = "../src/win/d3d11/patch.rs"]
mod patch;

use dxbc::{Shader, Stage};
use std::ffi::OsStr;
use std::io::{self, Write};
use std::path::Path;
use std::process::{Command, Stdio};

fn word(data: &[u8], pos: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(pos..pos + 4)?.try_into().ok()?))
}

fn container(data: &[u8]) -> Option<(&[u8], u32)> {
    if word(data, 20)? != 1 {
        return None;
    }
    let size = word(data, 24)? as usize;
    let count = word(data, 28)? as usize;
    if count > 64 || size > 1 << 20 || size < 32 + 4 * count {
        return None;
    }
    let blob = data.get(..size)?;
    for i in 0..count {
        let start = word(blob, 32 + i * 4)? as usize;
        let len = word(blob, start + 4)? as usize;
        if start < 32 + 4 * count || start + 8 + len > size {
            return None;
        }
        if matches!(&blob[start..start + 4], b"SHDR" | b"SHEX" | b"DXIL") && len >= 8 {
            return Some((blob, word(blob, start + 8)?));
        }
    }
    None
}

fn validate(validator: &OsStr, words: &[u32]) -> io::Result<()> {
    validate_target(validator, words, &["vulkan1.0"])
}

// The device has uniformBufferStandardLayout for these.
#[cfg(black_tessellation)]
fn validate_dxil(validator: &OsStr, words: &[u32]) -> io::Result<()> {
    let target = ["vulkan1.1", "--uniform-buffer-standard-layout"];
    validate_target(validator, words, &target)
}

fn validate_target(validator: &OsStr, words: &[u32], target: &[&str]) -> io::Result<()> {
    let mut child = Command::new(validator)
        .arg("--target-env")
        .args(target)
        .arg("-")
        .stdin(Stdio::piped())
        .spawn()?;
    let bytes: Vec<_> = words.iter().copied().flat_map(u32::to_le_bytes).collect();
    child.stdin.take().unwrap().write_all(&bytes)?;
    if !child.wait()?.success() {
        return Err(io::Error::other("invalid generated SPIR-V"));
    }
    Ok(())
}

fn reference(v: &Shader, p: &Shader, d3d11: bool) -> Option<u64> {
    if !v.bindings.is_empty()
        || v.inputs.len() != 2
        || !["POSITION", "TEXCOORD"]
            .iter()
            .all(|name| v.inputs.iter().any(|a| a.name == *name && a.index == 0))
    {
        return None;
    }
    let slot = |number| {
        p.bindings
            .iter()
            .find(|b| b.number == dxbc::STAGE_SLOTS + number)
    };
    let texture = slot(0).map(|b| b.layers);
    let sampler = slot(dxbc::SAMPLER_BASE).is_some();
    if p.bindings.len() == 2 && sampler {
        return match texture? {
            1 => Some(0),
            u32::MAX if d3d11 => Some(1),
            _ => None,
        };
    }
    if slot(dxbc::BUFFER_BASE)?.vectors != 1 {
        return None;
    }
    let mut math = Vec::new();
    let mut words = &p.words[5..];
    while let Some(&op) = words.first() {
        if op & 0xffff == 12 {
            math.push(words[4]);
        }
        words = &words[(op >> 16) as usize..];
    }
    match (p.bindings.len(), math.as_slice()) {
        (1, []) if p.inputs.is_empty() => Some(2),
        (1, [80, 79, 4, 80]) => Some(3),
        (3, ops) if texture == Some(1) && sampler && ops.windows(2).any(|w| w == [30, 29]) => {
            Some(4)
        }
        _ => None,
    }
}

fn verify_capture(job: &Path, case: u64, mode: &str) -> io::Result<()> {
    let path = job.join("frame-1.rgba");
    let frame = std::fs::read(&path)?;
    std::fs::remove_file(path)?;
    if frame.len() != 64 * 64 * 4 {
        return Err(io::Error::other("expected one 64 × 64 RGBA8 frame"));
    }
    let texels: [[u32; 4]; 2] = [
        [0x2100af00, 0xff179155, 0xaaf0a021, 0x0c10bbef],
        [0x9178dacf, 0x4511f5a0, 0x00322ea3, 0xffc2ef01],
    ];
    let d3d11 = mode.ends_with("11");
    let switch = mode == "lab-switch11";
    let pattern = [0xff00af00, 0xff179155, 0xfff0a021, 0xff10bbef];
    for (i, bytes) in frame.as_chunks::<4>().0.iter().enumerate() {
        let (x, y) = (i % 64, i / 64);
        let side = if d3d11 { 0 } else { x / 32 };
        let sample = if d3d11 {
            let width = if switch { 16 } else { 64 };
            pattern[y / 32 * 2 + (x % width) / (width / 2)]
        } else {
            texels[side][y / 32 * 2 + (x / 16) % 2]
        };
        let mut color = [0xffbf8040u32, 0xbf8040ff][side].to_le_bytes();
        let overlay = switch && (16..48).contains(&x);
        let mut expected = match case {
            _ if overlay && x < 32 => [255, 255, 0, 255],
            _ if overlay && x < 40 => [0, 0, 255, 255],
            _ if overlay => [255, 0, 0, 255],
            0 | 1 => sample.to_le_bytes(),
            2 => color,
            3 => {
                color[3] = if y == 0 || y == 63 || (!switch && (x == 0 || x == 63)) {
                    56
                } else {
                    0
                };
                color
            }
            4 => {
                let mut rgb = sample.to_le_bytes();
                for channel in &mut rgb[..3] {
                    let v = u32::from(*channel);
                    *channel = ((v * v * (3 - side as u32) + 510) / 1020) as u8;
                }
                rgb[3] = 255;
                rgb
            }
            _ => return Err(io::Error::other("unsupported lab capture case")),
        };
        if mode == "lab-filter12" {
            expected.swap(0, 2);
        }
        let tolerance = u8::from(case == 4 && !overlay);
        if bytes[3] != expected[3] || (0..3).any(|c| bytes[c].abs_diff(expected[c]) > tolerance) {
            return Err(io::Error::other(format!(
                "incorrect lab pixel ({x},{y}) expected={expected:?} actual={bytes:?}"
            )));
        }
    }
    Ok(())
}

fn blit(
    job: &Path,
    file: &OsStr,
    data: &[u8],
    vs: usize,
    ps: usize,
    case: u64,
    lab: Option<&str>,
) -> io::Result<()> {
    let root = job.parent().unwrap();
    let input = std::fs::canonicalize(file)?;
    let relative = input
        .strip_prefix(root)
        .map_err(|_| io::Error::other("put test files under .local/"))?;
    let path = format!("C:\\{}", relative.to_string_lossy().replace('/', "\\"));
    let mut desc = Vec::with_capacity(1056);
    for start in [vs, ps] {
        desc.extend_from_slice(&(start as u64).to_le_bytes());
    }
    for start in [vs, ps] {
        desc.extend_from_slice(&data[start + 24..start + 28]);
    }
    desc.extend_from_slice(&case.to_le_bytes());
    for c in path.encode_utf16() {
        desc.extend_from_slice(&c.to_le_bytes());
    }
    if desc.len() > 1054 {
        return Err(io::Error::other("overlong input path"));
    }
    desc.resize(1056, 0);
    std::fs::write(job.join("draw.bin"), desc)?;
    let probe = job.join("draw.exe");
    let repo = root.parent().unwrap();
    let (output, expected) = if let Some(mode) = lab {
        let output = Command::new(repo.join("tools/mac-lab"))
            .args(["--no-build", "--game-root"])
            .arg(root)
            .arg(&probe)
            .env("BLACK_LAB_CAPTURE", job)
            .output()?;
        let expected = if mode.ends_with("11") {
            "returned 0xe0000001"
        } else {
            "returned 0xd1400001"
        };
        (output, expected)
    } else {
        let output = Command::new(repo.join("target/mac/release/black"))
            .env_clear()
            .env("BLACK_GAME_ROOT", root)
            .env("BLACK_GAME_EXE", probe.strip_prefix(root).unwrap())
            .arg(probe)
            .output()?;
        (output, "returned 0xe0001000")
    };
    if !output.status.success()
        || !String::from_utf8_lossy(&output.stdout)
            .lines()
            .any(|line| line == expected)
    {
        io::stderr().write_all(&output.stderr)?;
        io::stderr().write_all(&output.stdout)?;
        return Err(io::Error::other(format!(
            "blit failed VS={vs:#x} PS={ps:#x}"
        )));
    }
    if let Some(mode) = lab {
        verify_capture(job, case, mode).map_err(|e| {
            io::Error::other(format!("{mode} VS={vs:#x} PS={ps:#x} case={case} {e}"))
        })?;
    }
    let label = lab.unwrap_or("blit");
    println!("{label} VS={vs:#x} PS={ps:#x} case={case} verified_pixels=4096");
    Ok(())
}

fn single_shader(validator: &OsStr, contents: &[u8], d3d11: bool) -> io::Result<()> {
    let (bytes, version) = container(contents)
        .filter(|(blob, _)| blob.len() == contents.len() && blob.starts_with(b"DXBC"))
        .ok_or_else(|| io::Error::other("expected a single DXBC shader"))?;
    // Use the runtime's control-point path. A control VS does not have
    // to write a position yet. Inter-stage linkage requires a whole patch.
    #[cfg(black_tessellation)]
    if d3d11 {
        let stage = version >> 16;
        let label = match stage {
            1 if patch::control_vertex(bytes) => Some("VS-control"),
            3 => Some("HS"),
            4 => Some("DS"),
            _ => None,
        };
        if let Some(label) = label {
            let reason = |error| {
                let name = if stage == 1 { "VS" } else { label };
                io::Error::other(format!("{name} {version:#x} {error}"))
            };
            let source = patch::Source::checked(bytes, stage).map_err(reason)?;
            let module = source.module(stage).map_err(reason)?;
            validate_target(validator, &module.words, &["vulkan1.1"])?;
            println!(
                "{label} {version:#x} validated words={}",
                module.words.len()
            );
            return Ok(());
        }
    }
    #[cfg(black_tessellation)]
    if !d3d11 && dxil::selected(bytes) {
        let shader = dxil::compile(bytes, version >> 16).map_err(io::Error::other)?;
        validate_dxil(validator, &shader.words)?;
        println!("DXIL {version:#x} validated words={}", shader.words.len());
        return Ok(());
    }
    let compile = |code: &[u8], stage| {
        if d3d11 {
            dxbc::compile(code, stage)
        } else {
            dxbc::compile12_with_heap(code, stage, &mut Vec::new())
        }
    };
    let (stage, words) = match version >> 16 {
        0 => ("PS", compile(bytes, Stage::Pixel).map(|s| s.words)),
        1 => ("VS", compile(bytes, Stage::Vertex).map(|s| s.words)),
        5 => {
            let cs = if d3d11 {
                dxbc::compile_compute(bytes)
            } else {
                let regular = dxbc::compile_compute12(bytes, &mut Vec::new(), &mut Vec::new());
                #[cfg(feature = "ssbo-dxil")]
                let regular =
                    regular.or_else(|reason| dxbc::compile_storage12(bytes).map_err(|_| reason));
                regular
            };
            ("CS", cs.map(|s| s.words))
        }
        _ => return Err(io::Error::other("unsupported shader stage")),
    };
    let words = words.map_err(|e| io::Error::other(format!("{stage} {version:#x} {e}")))?;
    validate(validator, &words)?;
    if !d3d11 {
        validate_target(validator, &words, &["vulkan1.3"])?;
    }
    println!("{stage} {version:#x} validated words={}", words.len());
    Ok(())
}

fn pair12(validator: &OsStr, contents: &[u8]) -> io::Result<()> {
    let invalid = || io::Error::other("expected a DXBC vertex and pixel pair");
    let read = |data: &[u8], stage: u32| -> Option<usize> {
        let (bytes, version) = container(data)?;
        (bytes.starts_with(b"DXBC") && version >> 16 == stage).then_some(bytes.len())
    };
    let n = read(contents, 1).ok_or_else(invalid)?;
    let (vs, ps) = contents.split_at(n);
    if read(ps, 0) != Some(ps.len()) {
        return Err(invalid());
    }
    #[cfg(black_tessellation)]
    if dxil::selected(vs) && dxil::selected(ps) {
        for (stage, code) in [(1, vs), (0, ps)] {
            let mut shader = dxil::compile(code, stage).map_err(io::Error::other)?;
            if stage == 0 {
                dxil::link(vs, ps, &mut shader.words).map_err(io::Error::other)?;
            }
            validate_dxil(validator, &shader.words)?;
            println!(
                "DXIL stage={stage} validated words={} bindings={}",
                shader.words.len(),
                shader.bindings.len()
            );
        }
        return Ok(());
    }
    let vertex = dxbc::compile12(vs, Stage::Vertex);
    let pixel = dxbc::compile12(ps, Stage::Pixel);
    for (name, shader) in [("VS", &vertex), ("PS", &pixel)] {
        match shader {
            Ok(shader) => {
                validate(validator, &shader.words)?;
                println!(
                    "{name} validated words={} bindings={}",
                    shader.words.len(),
                    shader.bindings.len()
                );
            }
            Err(err) => println!("{name} rejected {err}"),
        }
    }
    let (Ok(vertex), Ok(mut pixel)) = (vertex, pixel) else {
        return Err(io::Error::other("shader translation failed"));
    };
    pixel.link(&vertex).map_err(io::Error::other)?;
    validate(validator, &pixel.words)?;
    println!("D3D12 pair linked and validated");
    Ok(())
}

fn main() -> io::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let validator = args.next().expect("missing SPIR-V validator");
    let job = args.next().expect("missing test directory");
    let api = args.next().expect("missing Direct3D version");
    let api = api.to_str().expect("invalid Direct3D version");
    let lab = api.starts_with("lab").then_some(api);
    let d3d11 = api.ends_with("11");
    let compile = if d3d11 {
        dxbc::compile
    } else {
        dxbc::compile12
    };
    if matches!(api, "shader11" | "shader12" | "pair12") {
        let (label, unit, limit) = match api {
            "shader11" => ("D3D11", "shader", 1),
            "shader12" => ("D3D12", "shader", 1),
            _ => ("D3D12", "pair", 2),
        };
        let mut total = 0;
        let mut passed = 0;
        for file in args {
            total += 1;
            let metadata = std::fs::symlink_metadata(&file)?;
            if !metadata.is_file() || metadata.len() > limit << 20 {
                return Err(io::Error::other(format!(
                    "expected a regular {label} {unit} file up to {limit} MiB"
                )));
            }
            println!("{unit} {total}");
            let bytes = std::fs::read(&file)?;
            let check = if api == "pair12" {
                pair12(&validator, &bytes)
            } else {
                single_shader(&validator, &bytes, d3d11)
            };
            match check {
                Ok(()) => passed += 1,
                Err(error) => {
                    let name = std::path::Path::new(&file).file_name().unwrap_or_default();
                    eprintln!("{unit} {total} rejected: {error} {name:?}");
                }
            }
        }
        println!("{label} {unit}s validated={passed}/{total}");
        return if total != 0 && passed == total {
            Ok(())
        } else {
            Err(io::Error::other(format!(
                "incomplete {label} {unit} validation"
            )))
        };
    }
    for file in args {
        let contents = std::fs::read(&file)?;
        let (mut kernels, mut compute) = (0, 0);
        let (mut total, mut other) = (0, 0);
        let (mut vertices, mut pixels) = (Vec::new(), Vec::new());
        for (offset, _) in contents
            .windows(4)
            .enumerate()
            .filter(|(_, b)| *b == b"DXBC")
        {
            let Some((blob, version)) = container(&contents[offset..]) else {
                continue;
            };
            let (stage, shaders, label) = match version >> 16 {
                0 => (Stage::Pixel, &mut pixels, "PS"),
                1 => (Stage::Vertex, &mut vertices, "VS"),
                5 => {
                    compute += 1;
                    let shader = if d3d11 {
                        dxbc::compile_compute(blob)
                    } else {
                        dxbc::compile_compute12(blob, &mut Vec::new(), &mut Vec::new())
                    };
                    match shader {
                        Ok(dxbc::ComputeShader {
                            words,
                            bindings,
                            threads,
                            ..
                        }) => {
                            validate(&validator, &words)?;
                            kernels += 1;
                            println!(
                                "{offset:#x} CS group={threads:?} bindings={} words={}",
                                bindings.len(),
                                words.len()
                            );
                        }
                        Err(e) => println!("{offset:#x} CS {version:#x} {e}"),
                    }
                    continue;
                }
                _ => {
                    other += 1;
                    continue;
                }
            };
            total += 1;
            match compile(blob, stage) {
                Ok(shader) => {
                    validate(&validator, &shader.words)?;
                    shaders.push((offset, shader));
                }
                Err(e) => println!("{offset:#x} {label} {version:#x} {e}"),
            }
        }
        let mut linked = 0;
        let mut draws = 0;
        for (ps, pixel) in &mut pixels {
            for (vs, vertex) in &vertices {
                if pixel.link(vertex).is_ok() {
                    validate(&validator, &pixel.words)?;
                    linked += 1;
                    if !job.is_empty()
                        && let Some(case) = reference(vertex, pixel, d3d11)
                    {
                        blit(Path::new(&job), &file, &contents, *vs, *ps, case, lab)?;
                        draws += 1;
                    }
                }
            }
        }
        println!(
            "{} verified={}/{} vertex={} pixel={} compatible_pairs={} draws={draws} compute={kernels}/{compute} other_stages={}",
            file.to_string_lossy(),
            vertices.len() + pixels.len(),
            total,
            vertices.len(),
            pixels.len(),
            linked,
            other
        );
        if !job.is_empty() && draws == 0 {
            return Err(io::Error::other("no blit candidates"));
        }
    }
    Ok(())
}
