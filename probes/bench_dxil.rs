//! In-process translation timing. Only compare byte-identical inputs accepted by both compilers.
#[allow(dead_code, unused_imports)]
#[path = "../src/win/d3d11/dxbc.rs"]
mod dxbc;
#[allow(dead_code)]
#[path = "../src/dxil.rs"]
mod dxil;
#[path = "../src/dxil_spirv.rs"]
#[allow(dead_code)]
mod dxil_spirv;

use std::{collections::BTreeSet, hint::black_box, time::Instant};

fn original(code: &[u8], stage: u32) -> Result<Vec<u32>, String> {
    match stage {
        0 | 1 => dxbc::compile12_with_heap(
            code,
            if stage == 1 {
                dxbc::Stage::Vertex
            } else {
                dxbc::Stage::Pixel
            },
            &mut vec![],
        )
        .map(|s| s.words),
        5 => dxbc::compile_compute12(code, &mut vec![], &mut vec![]).map(|s| s.words),
        _ => Err("no native translator for this stage".into()),
    }
}

fn main() {
    let mut shaders = BTreeSet::new();
    for path in std::env::args_os().skip(1) {
        let data = std::fs::read(path).unwrap();
        let mut bytes = data.as_slice();
        while !bytes.is_empty() {
            let len = u32::from_le_bytes(bytes[24..28].try_into().unwrap()) as usize;
            assert!((32..=1 << 20).contains(&len));
            let (code, rest) = bytes.split_at(len);
            if dxil::stage(code).is_some() {
                shaders.insert(code.to_vec());
            }
            bytes = rest;
        }
    }
    let mut times = [vec![], vec![]];
    for code in &shaders {
        let stage = dxil::stage(code).unwrap();
        let Ok(a) = original(code, stage) else {
            continue;
        };
        let b = dxil::compile(code, stage).unwrap().words;
        let mut samples = [vec![], vec![]];
        for i in 0..23 {
            for j in [i % 2, 1 - i % 2] {
                let start = Instant::now();
                let words = if j == 0 {
                    original(black_box(code), stage).unwrap()
                } else {
                    dxil::compile(black_box(code), stage).unwrap().words
                };
                let ns = start.elapsed().as_nanos();
                assert_eq!(&words, if j == 0 { &a } else { &b });
                if i >= 2 {
                    samples[j].push(ns);
                }
            }
        }
        for (t, s) in times.iter_mut().zip(&mut samples) {
            s.sort_unstable();
            t.push(s[s.len() / 2]);
        }
    }
    assert!(!times[0].is_empty());
    println!(
        "unique={} common={} warmup=2 runs=21",
        shaders.len(),
        times[0].len()
    );
    for (name, t) in ["black", "dxil-spirv"].into_iter().zip(&mut times) {
        t.sort_unstable();
        let mid = t.len() / 2;
        println!(
            "{name} median_us={:.3} max_us={:.3}",
            (t[mid] + t[(t.len() - 1) / 2]) as f64 / 2000.,
            *t.last().unwrap() as f64 / 1000.
        );
    }
}
