//! In-process translation timing. Only compare byte-identical inputs accepted by both compilers.
//! What only the general converter accepts is the cost of the fallback, and is reported apart.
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

fn stage(code: &[u8]) -> Option<u32> {
    let word = |at| Some(u32::from_le_bytes(code.get(at..at + 4)?.try_into().ok()?));
    dxil::stage(code).or_else(|| {
        (0..word(28)? as usize).find_map(|i| {
            let at = word(32 + 4 * i)? as usize;
            matches!(code.get(at..at + 4)?, b"SHEX" | b"SHDR").then(|| Some(word(at + 8)? >> 16))?
        })
    })
}

fn print(name: &str, times: &mut [u128]) {
    if times.is_empty() {
        return;
    }
    times.sort_unstable();
    let mid = times.len() / 2;
    println!(
        "{name} count={} median_us={:.3} max_us={:.3}",
        times.len(),
        (times[mid] + times[(times.len() - 1) / 2]) as f64 / 2000.,
        *times.last().unwrap() as f64 / 1000.
    );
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
            if stage(code).is_some() {
                shaders.insert(code.to_vec());
            }
            bytes = rest;
        }
    }
    let mut times = [vec![], vec![]];
    let mut fallback = vec![];
    let mut rejected = 0;
    for code in &shaders {
        let stage = stage(code).unwrap();
        let expected = [
            original(code, stage).ok(),
            dxil::compile(code, stage).ok().map(|s| s.words),
        ];
        if expected[1].is_none() {
            rejected += 1;
            continue;
        }
        let mut samples = [vec![], vec![]];
        for i in 0..23 {
            for j in [i % 2, 1 - i % 2] {
                let Some(expected) = &expected[j] else {
                    continue;
                };
                let start = Instant::now();
                let words = if j == 0 {
                    original(black_box(code), stage).unwrap()
                } else {
                    dxil::compile(black_box(code), stage).unwrap().words
                };
                let ns = start.elapsed().as_nanos();
                assert_eq!(&words, expected);
                if i >= 2 {
                    samples[j].push(ns);
                }
            }
        }
        let [own, general] = samples.map(|mut s| {
            s.sort_unstable();
            s.get(s.len() / 2).copied()
        });
        match (own, general) {
            (Some(own), Some(general)) => {
                times[0].push(own);
                times[1].push(general);
            }
            (_, general) => fallback.extend(general),
        }
    }
    assert!(!times[0].is_empty() || !fallback.is_empty());
    println!(
        "unique={} common={} fallback={} rejected={rejected} warmup=2 runs=21",
        shaders.len(),
        times[0].len(),
        fallback.len()
    );
    for (name, t) in ["black", "dxil-spirv"].into_iter().zip(&mut times) {
        print(name, t);
    }
    print("dxil-spirv fallback", &mut fallback);
}
