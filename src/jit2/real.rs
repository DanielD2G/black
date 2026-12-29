//! Opt-in offline tests. Put one local PE path per line in .local/cycles/e34/corpus.
//! Run under the build semaphore with the iterate profile and --lib, selecting
//! jit2::real::coverage::compile_all or jit2::real::differential::fuzz with
//! --ignored --nocapture. Redirect stderr to a private log in the same directory.
//! Each cuts.tsv row is hash, RVA, opcode, bytes, disassembly. Each results.tsv
//! row is hash:RVA, state seed, stop reason, matched steps, PC, diagnostics.
//! No PE loader, imports, TLS initialization, relocations or guest entry point.
mod coverage;
mod differential;
mod sandbox;

use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    io::{BufWriter, Write},
    ops::Range,
    path::Path,
};

const DIR: &str = ".local/cycles/e34";

fn output(name: &str) -> BufWriter<fs::File> {
    BufWriter::new(fs::File::create(Path::new(DIR).join(name)).unwrap())
}

pub(super) struct Module {
    id: String,
    pub(super) base: u64,
    pub(super) bytes: Vec<u8>,
    pub(super) exec: Vec<Range<usize>>,
    records: usize,
    pub(super) roots: Vec<u64>,
    functions: Vec<u64>,
}

fn u32_at(b: &[u8], pos: usize) -> usize {
    u32::from_le_bytes(b[pos..pos + 4].try_into().unwrap()) as usize
}

impl Module {
    // Keep only an ordinary, non-executable copy of the section data.
    fn read(id: String, file: &[u8]) -> Self {
        let pe = u32_at(file, 60);
        assert_eq!(&file[pe..pe + 6], b"PE\0\0\x64\x86");
        let opt = pe + 24;
        assert_eq!(&file[opt..opt + 2], b"\x0b\x02");
        let base = u64::from_le_bytes(file[opt + 24..opt + 32].try_into().unwrap());
        let len = u32_at(file, opt + 56);
        assert!(len <= 384 << 20 && base.checked_add(len as u64).is_some());
        let mut bytes = vec![0; len];
        let mut exec = Vec::new();
        let table = opt + (u32_at(file, pe + 20) & 0xffff);
        for n in 0..u32_at(file, pe + 4) >> 16 {
            let p = table + n * 40;
            let rva = u32_at(file, p + 12);
            let size = u32_at(file, p + 16);
            let raw = u32_at(file, p + 20);
            if size == 0 {
                continue;
            }
            let virtual_size = u32_at(file, p + 8);
            let count = if virtual_size == 0 {
                size
            } else {
                size.min(virtual_size)
            };
            bytes[rva..rva + count].copy_from_slice(&file[raw..raw + count]);
            if u32_at(file, p + 36) & 0x20000000 != 0 {
                exec.push(rva..rva + count);
            }
        }
        assert!(u32_at(file, opt + 108) > 3);
        let dir = opt + 112 + 3 * 8;
        let start = u32_at(file, dir);
        let size = u32_at(file, dir + 4);
        assert_eq!(size % 12, 0);
        let mut roots = Vec::new();
        let mut functions = Vec::new();
        for entry in bytes[start..start + size].as_chunks::<12>().0 {
            let (lo, hi) = (u32_at(entry, 0), u32_at(entry, 4));
            if lo < hi && hi <= len && exec.iter().any(|s| s.contains(&lo)) {
                roots.push(base + lo as u64);
                // A chained RUNTIME_FUNCTION describes another extent of an
                // existing function. Retain it only for static discovery.
                let unwind = u32_at(entry, 8);
                if unwind != 0
                    && unwind & 3 == 0
                    && bytes
                        .get(unwind)
                        .is_some_and(|v| v & 0x20 == 0 && matches!(v & 7, 1 | 2))
                {
                    functions.push(base + lo as u64);
                }
            }
        }
        roots.sort_unstable();
        roots.dedup();
        functions.sort_unstable();
        functions.dedup();
        Self {
            id,
            base,
            bytes,
            exec,
            records: size / 12,
            roots,
            functions,
        }
    }
    fn code(&self, ip: u64) -> Option<&[u8]> {
        let rva = ip.checked_sub(self.base)? as usize;
        let section = self.exec.iter().find(|s| s.contains(&rva))?;
        Some(&self.bytes[rva..section.end])
    }
}

pub(super) fn corpus(mut visit: impl FnMut(&Module)) {
    let list = fs::read_to_string(Path::new(DIR).join("corpus")).unwrap();
    let mut seen = HashSet::new();
    for path in list.lines().filter(|s| !s.is_empty()) {
        let file = fs::read(path).unwrap();
        let hash = Sha256::digest(&file);
        if seen.insert(hash) {
            let m = Module::read(format!("{hash:x}"), &file);
            eprintln!(
                "module={} path={path} records={} roots={}",
                m.id,
                m.records,
                m.roots.len()
            );
            visit(&m);
        }
    }
    assert!(!seen.is_empty());
}
