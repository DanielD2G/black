use super::inspect::{import_name, reachable};
use super::*;
use std::collections::HashMap;

fn word(bytes: &[u8], offset: usize) -> usize {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize
}

#[test]
fn focused_coverage_follows_both_paths_and_skips_inline_data() {
    let bytes = [
        0x75, 5, 0xeb, 5, 0x0f, 0xff, 0xff, 0xf9, 0xc3, 0xd3, 0xf2, 0xeb, 0xf3,
    ];
    let mut out = Vec::new();
    assert_eq!(
        reachable::<8192>(&bytes, 0x100, &[0xff, 0x100, 0x109, 0x110], &mut out),
        (vec![], false)
    );
    let mut ips: Vec<_> = out.iter().map(Instruction::ip).collect();
    ips.sort_unstable();
    assert_eq!(ips, [0x100, 0x102, 0x107, 0x108, 0x109, 0x10b]);
    assert!(out.iter().any(|i| i.mnemonic() == M::Sal));
}

#[test]
fn focused_coverage_bounds_calls_invalid_paths_and_large_functions() {
    let mut out = Vec::new();
    let bytes = [0xe8, 1, 0, 0, 0, 0xc3, 0xf9, 0xc3, 0x0f];
    assert_eq!(
        reachable::<8192>(&bytes, 0, &[0, 8], &mut out),
        (vec![8], false)
    );
    assert_eq!(out.iter().map(Instruction::ip).collect::<Vec<_>>(), [0, 5]);
    out.clear();
    assert_eq!(
        reachable::<8192>(&[0x90; 8200], 0, &[0], &mut out),
        (vec![], true)
    );
}

#[test]
#[ignore = "requires a local PE file"]
fn measure() {
    let mut e = Emit::default();
    let tier2 = std::env::var("BLACK_TIER2").as_deref() == Ok("eager");
    let sites: Vec<u64> = std::env::var("BLACK_COVERAGE_AT")
        .unwrap_or_default()
        .split_whitespace()
        .map(|ip| u64::from_str_radix(ip, 16).unwrap())
        .collect();
    for path in std::env::split_paths(&std::env::var_os("BLACK_COVERAGE").expect("input paths")) {
        let file = std::fs::read(&path).unwrap();
        let image = crate::pe::Image::parse(&file).unwrap();
        let directory = word(&file, 0x3c) + 24 + 112 + 8 * 3;
        let offset = word(&file, directory);
        let size = word(&file, directory + 4);
        let (mut total, mut ok, mut all, mut functions, mut invalid) =
            (0u64, 0u64, 0u64, 0u64, 0u64);
        let mut misses = HashMap::<M, usize>::new();
        let mut found = vec![false; sites.len()];
        let mut details = Vec::new();
        let mut last = 0;
        let mut decoded = Vec::new();
        for entry in image.mem[..image.main_len]
            .get(offset..offset + size)
            .unwrap()
            .as_chunks::<12>()
            .0
        {
            let (a, b) = (word(entry, 0), word(entry, 4));
            let ip = image.base + a as u64;
            if a < last
                || b <= a
                || !image
                    .exec
                    .iter()
                    .any(|r| r.contains(&ip) && image.base + b as u64 <= r.end)
            {
                continue;
            }
            last = b;
            let end = image.base + b as u64;
            if !sites.is_empty() && !sites.iter().any(|&site| (ip..end).contains(&site)) {
                continue;
            }
            let (n, prior) = (total, ok);
            decoded.clear();
            let mut partial = false;
            if sites.is_empty() {
                let mut d = Decoder::with_ip(64, &image.mem[a..b], ip, DecoderOptions::NONE);
                while d.can_decode() {
                    let i = d.decode();
                    if i.is_invalid() {
                        invalid += 1;
                        decoded.clear();
                        break;
                    }
                    if !matches!(i.mnemonic(), M::Nop | M::Int3) {
                        decoded.push(i);
                    }
                }
            } else {
                let (errors, capped) =
                    reachable::<8192>(&image.mem[a..b], ip, &sites, &mut decoded);
                invalid += errors.len() as u64;
                partial = capped || !errors.is_empty();
                details.push(format!(
                    "range={ip:#x}..{end:#x} invalid={} capped={capped}",
                    errors.len()
                ));
                for addr in errors.iter().take(8) {
                    details.push(format!("invalid_ip={addr:#x}"));
                }
            }
            let mut kinds = std::collections::HashSet::new();
            let mut calls = std::collections::HashSet::new();
            for i in &decoded {
                e.ip = i.ip();
                e.count = 0;
                e.dispatch = false;
                e.wrote = false;
                e.words.clear();
                e.faults.clear();
                e.flag_words = None;
                e.nzcv = None;
                e.forwarded = None;
                total += 1;
                let result = if tier2 {
                    crate::jit2::supports(i)
                        .then_some(false)
                        .ok_or_else(|| "tier 1".into())
                } else if string_store(i) || crate::vm::strings::compare(i) {
                    Err("string dispatcher".into())
                } else {
                    let start = (i.ip() - image.base) as usize;
                    e.instruction(i, &image.mem[start..start + i.len()])
                };
                if result.is_ok() {
                    ok += 1
                } else {
                    *misses.entry(i.mnemonic()).or_default() += 1;
                }
                if !sites.is_empty() {
                    if calls.len() < 32
                        && let Some(name) = import_name(&image, i, None)
                        && calls.insert(name)
                    {
                        details.push(format!("import_at={:#x} symbol={name}", i.ip()));
                    }
                    let mut selected = false;
                    for (index, &site) in sites.iter().enumerate() {
                        if site == i.ip() {
                            selected = true;
                            found[index] = true;
                        }
                    }
                    if selected || (result.is_err() && kinds.len() < 32 && kinds.insert(i.code())) {
                        let kind = if selected { "site" } else { "gap" };
                        let status = result.err().unwrap_or_else(|| "emitted".into());
                        details.push(format!(
                            "{kind}={:#x} code={:?} status={status}",
                            i.ip(),
                            i.code()
                        ));
                    }
                }
            }
            if total > n {
                functions += 1;
                all += u64::from(!partial && total - n == ok - prior);
            }
        }
        let mut gaps: Vec<_> = misses.into_iter().collect();
        gaps.sort_by_key(|(k, n)| (std::cmp::Reverse(*n), *k as u32));
        println!(
            "file={} emit={ok}/{total} ranges={all}/{functions} invalid={invalid} gaps={:?}",
            path.display(),
            &gaps[..gaps.len().min(if tier2 { 20 } else { 10 })]
        );
        for line in details {
            println!("{line}");
        }
        for (site, hit) in sites.iter().zip(found) {
            if !hit {
                println!("unmatched={site:#x}");
            }
        }
        for name in image.imports.values() {
            println!("import {name}");
        }
    }
}

// A 32-bit file has no table of functions, so this reads its code in a row.
// Data between functions shows up as instructions that no compiler writes.
#[test]
#[ignore = "requires a local PE file"]
fn measure_narrow() {
    crate::wow::enable(true);
    let mut gaps = HashMap::<iced_x86::Code, (usize, u64, String)>::new();
    for path in std::env::split_paths(&std::env::var_os("BLACK_COVERAGE").expect("input paths")) {
        let image = crate::pe::Image::parse(&std::fs::read(&path).unwrap()).unwrap();
        let (mut total, mut ok) = (0, 0);
        for range in image.exec.iter() {
            let (a, b) = (range.start - image.base, range.end - image.base);
            let code = &image.mem[a as usize..b as usize];
            let mut d = Decoder::with_ip(64, code, range.start, DecoderOptions::NONE);
            while d.can_decode() {
                let i = d.decode();
                if i.is_invalid() || matches!(i.mnemonic(), M::Nop | M::Int3) {
                    continue;
                }
                let mut e = Emit {
                    ip: i.ip(),
                    ..Emit::default()
                };
                total += 1;
                let start = (i.ip() - image.base) as usize;
                let handled = string_store(&i)
                    || crate::vm::strings::compare(&i)
                    || crate::wow::legacy::supports(i.mnemonic());
                match if handled {
                    Ok(())
                } else {
                    e.instruction(&i, &image.mem[start..start + i.len()])
                        .map(|_| ())
                } {
                    Ok(()) => ok += 1,
                    Err(why) => {
                        let gap = gaps.entry(i.code()).or_insert((
                            0,
                            i.ip(),
                            format!("{} {why}", path.file_name().unwrap().display()),
                        ));
                        gap.0 += 1;
                    }
                }
            }
        }
        println!("file={} emit={ok}/{total}", path.display());
    }
    let mut gaps: Vec<_> = gaps.into_iter().collect();
    gaps.sort_by_key(|(_, gap)| std::cmp::Reverse(gap.0));
    for (code, (count, ip, place)) in gaps {
        println!("gap {code:?} count={count} first={ip:#x} {place}");
    }
}

#[cfg(black_inventory)]
mod inventory;
