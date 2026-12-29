#![allow(dead_code, unused_imports)]

#[path = "../src/win/d3d11/dxbc.rs"]
mod dxbc;

use std::{env, fs, path::Path, process::Command};

const SOURCE: &str = r#"
struct Record { float3 color; uint tag; };
StructuredBuffer<Record> source : register(t1);
ByteAddressBuffer indices : register(t1, space1);
ByteAddressBuffer raw : register(t127);
RWStructuredBuffer<Record> target : register(u0);
RWByteAddressBuffer tags : register(u1);
AppendStructuredBuffer<uint> append : register(u2);
Texture2D<float4> image : register(t0);
cbuffer Bounds : register(b14) { uint offset; uint count; };

[numthreads(32,1,1)]
void remap(uint3 tid : SV_DispatchThreadID) {
    if (tid.x < count) {
        Record value = source[indices.Load(offset + 4 * tid.x)];
        target[tid.x] = value;
        tags.Store(4 * tid.x, value.tag);
    }
}

[numthreads(32,1,1)]
void identity(uint3 tid : SV_DispatchThreadID) {
    tags.Store(4 * tid.x, raw.Load(4 * tid.x));
}

[numthreads(32,1,1)]
void counter(uint3 tid : SV_DispatchThreadID) {
    append.Append(raw.Load(4 * tid.x));
}

[numthreads(32,1,1)]
void texture(uint3 tid : SV_DispatchThreadID) {
    tags.Store(4 * tid.x, raw.Load(4 * tid.x) + asuint(image.Load(int3(tid.x,0,0)).x));
}

[numthreads(32,1,1)]
void heap(uint3 tid : SV_DispatchThreadID) {
    RWByteAddressBuffer item=ResourceDescriptorHeap[raw.Load(0)];
    item.Store(4 * tid.x, tid.x);
}
"#;

fn main() {
    let root = env::args_os()
        .nth(1)
        .expect("provide a new scratch directory");
    let dir = Path::new(&root);
    fs::create_dir(dir).unwrap();
    let source = dir.join("probe.hlsl");
    fs::write(&source, SOURCE).unwrap();
    for case in ["remap", "identity", "counter", "texture", "heap"] {
        let binary = dir.join(format!("{case}.dxil"));
        assert!(
            Command::new(env::var_os("DXC").unwrap_or_else(|| "dxc".into()))
                .arg(&source)
                .arg("-Fo")
                .arg(&binary)
                .args([
                    "-E",
                    case,
                    "-T",
                    "cs_6_6",
                    "-HV",
                    "2021",
                    "-O3",
                    "-Qstrip_debug",
                    "-Qstrip_reflect"
                ])
                .status()
                .unwrap()
                .success()
        );
        let bytes = fs::read(binary).unwrap();
        let mut slots = vec![(17, 19)];
        let result = dxbc::compile_storage12_slots(&bytes, &mut slots);
        if !matches!(case, "remap" | "identity") {
            assert!(result.is_err(), "unexpected admission {case}");
            assert_eq!(slots, [(17, 19)]);
            continue;
        }
        let shader = result.unwrap();
        assert_eq!(shader.threads, [32, 1, 1]);
        let bindings = shader
            .bindings
            .iter()
            .map(|b| (b.number, b.vectors, b.layers))
            .collect::<Vec<_>>();
        let raw = dxbc::Binding::RAW;
        let mut code = &shader.words[5..];
        let (mut readonly, mut stores, mut lengths) = (0, 0, 0);
        while let Some(&inst) = code.first() {
            let size = (inst >> 16) as usize;
            assert!(size != 0);
            match inst & 0xffff {
                62 => stores += 1,
                68 => lengths += 1,
                72 if code[3] == 24 => readonly += 1,
                _ => (),
            }
            code = &code[size..];
        }
        if case == "identity" {
            assert!(slots.is_empty());
            assert_eq!(bindings, [(127, 0, raw), (161, 0, raw)]);
            assert_eq!((readonly, stores), (1, 1));
        } else {
            assert_eq!(slots, [(1, 0), (1, 1), (160, 0), (161, 0), (158, 0)]);
            assert_eq!(
                bindings,
                [
                    (1, 4, raw),
                    (0, 0, raw),
                    (160, 4, raw),
                    (161, 0, raw),
                    (144, 1, 0)
                ]
            );
            assert_eq!((readonly, stores), (2, 5));
        }
        assert!(lengths >= bindings.iter().filter(|b| b.2 == raw).count());
        let path = dir.join(format!("{case}.spv"));
        fs::write(
            &path,
            shader
                .words
                .into_iter()
                .flat_map(u32::to_le_bytes)
                .collect::<Vec<_>>(),
        )
        .unwrap();
        assert!(
            Command::new(env::var_os("SPIRV_VAL").unwrap_or_else(|| "spirv-val".into()))
                .args(["--target-env", "vulkan1.0"])
                .arg(path)
                .status()
                .unwrap()
                .success()
        );
    }
    println!("Static SSBO maps verified with two positive and three negative inputs");
}
