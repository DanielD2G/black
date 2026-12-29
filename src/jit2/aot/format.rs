//! The wire representation ends before flow::link::publish. That pass creates
//! fresh branch displacements, veneers, fault registrations and import guards.
use super::{Digest, Emit, Exit, ExitKind, FaultSite, Hash, Image, Sha256, Source};
use crate::jit2::service;
use crate::wow::Decoder;
use iced_x86::{DecoderOptions, FlowControl, Mnemonic};

// Guest pages are 4 KiB even on hosts with 16 KiB pages. Validate all
// dependencies, including lookahead and instructions spanning a boundary.
// Keep exact source spans as an independent check against late writes.
pub(super) const PAGE: usize = 4096;

fn live_hash(image: &Image, page: u64) -> Option<Hash> {
    // A full page can contain unrelated mutable data. Serialize with
    // concurrent writers before borrowing it, as for a new code watch.
    if image.has_shared_alias(page) {
        return None;
    }
    // Most regions share their pages with many others.
    image.code_watch().digest(page, || {
        if image.mem.on_code_write.is_some()
            && !image.code_watch().protected(page)
            && image.host_protection(page) & libc::PROT_WRITE != 0
        {
            image.mem.stop_jit();
        }
        let offset = image.offset(page, PAGE).ok()?;
        Some(Sha256::digest(image.mem.get(offset..offset + PAGE)?).into())
    })
}

fn pages(source: &[(u64, Vec<u8>)]) -> Vec<u64> {
    let mut pages = Vec::new();
    for &(ip, ref bytes) in source {
        let first = ip & !(PAGE as u64 - 1);
        let end = ip + bytes.len() as u64;
        for page in (first..end).step_by(PAGE) {
            if !pages.contains(&page) {
                pages.push(page);
            }
        }
    }
    pages
}

pub(super) fn encode(
    image: &Image,
    base: u64,
    len: usize,
    e: &Emit,
    source: &[(u64, Vec<u8>)],
) -> Option<Vec<u8>> {
    encode_with(base, len, e, source, |page| live_hash(image, page))
}

pub(super) fn encode_with(
    base: u64,
    len: usize,
    e: &Emit,
    source: &[(u64, Vec<u8>)],
    hash: impl Fn(u64) -> Option<Hash>,
) -> Option<Vec<u8>> {
    let mut data = Vec::with_capacity(e.words.len() * 4 + e.sites.len() * 16 + 512);
    macro_rules! put {
        ($($v:expr),+) => { $(data.extend_from_slice(&($v).to_le_bytes());)+ };
    }
    let rva = |p: u64| p.wrapping_sub(base);
    put!(
        base,
        (e.startup as u8)
            | (e.host_stack as u8) << 1
            | (e.unbounded as u8) << 2
            | crate::tso::mode() << 3
            | (e.x87_only as u8) << 7,
        rva(e.ip),
        e.count as u32,
        e.stable_stack as u32,
        e.return_literal.map_or(0, |n| n as u32 + 1),
        e.tail as u32,
        e.held.len() as u32,
        e.words.len() as u32,
        e.sites.len() as u32,
        e.exits.len() as u32,
        source.len() as u32
    );
    for &(p, ref bytes) in source {
        let off = rva(p);
        if bytes.is_empty()
            || bytes.len() > 1024
            || off >= len as u64
            || off as usize + bytes.len() > len
        {
            return None;
        }
        put!(off as u32, bytes.len() as u32);
        data.extend_from_slice(bytes);
    }
    for page in pages(source) {
        data.extend_from_slice(&hash(page)?);
    }
    for &op in &e.words {
        put!(op);
    }
    for f in &e.sites {
        put!(f.word as u32, f.completed as u32, rva(f.ip), f.stack);
    }
    // Only code that never moves to another base holds anything.
    for &(word, [a, b, c]) in &e.held {
        put!(word as u32, a, b, c);
    }
    for x in &e.exits {
        put!(x.word as u32, x.completed as u32, rva(x.ip));
        match x.kind {
            ExitKind::Direct(ip) => {
                put!(0u8, rva(ip));
            }
            ExitKind::Bail(ip) => {
                put!(1u8, rva(ip));
            }
            ExitKind::Call {
                target: Some(ip),
                ret,
            } => {
                put!(2u8, rva(ip), rva(ret));
            }
            ExitKind::Call { target: None, ret } => {
                put!(3u8, rva(ret));
            }
            ExitKind::Return => data.push(4),
            ExitKind::Indirect => data.push(5),
        }
    }
    Some(data)
}

struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }
    fn num(&mut self) -> Option<usize> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?) as usize)
    }
    fn va(&mut self, base: u64) -> Option<u64> {
        Some(base.wrapping_add(u64::from_le_bytes(self.take(8)?.try_into().ok()?)))
    }
}

// A relocated DLL may reuse PC-independent native code. Absolute literals
// for RIP/EIP operands need a fresh selection pass. The linker relocates
// the continuation of a terminal call from its exit record.
// Conservatively reject non-linear traces instead of guessing their path.
fn movable(image: &Image, mut ip: u64, count: usize) -> bool {
    for i in 0..count {
        let Ok(bytes) = image.code(ip) else {
            return false;
        };
        let inst = Decoder::with_ip(64, bytes, ip, DecoderOptions::NONE).decode();
        if inst.is_invalid()
            || inst.is_ip_rel_memory_operand()
            || matches!(inst.mnemonic(), Mnemonic::Pause | Mnemonic::Xgetbv)
            || service::terminal(&inst)
            || (iced_x86::Code::Fadd_m32fp..=iced_x86::Code::Fcomip_st0_sti).contains(&inst.code())
            || (i + 1 < count && inst.flow_control() != FlowControl::Next)
        {
            return false;
        }
        ip = inst.next_ip();
    }
    true
}

pub(super) fn decode(bytes: &[u8], image: &Image, base: u64, ip: u64) -> Option<(Emit, Source)> {
    decode_variant(bytes, image, base, ip, false)
}

pub(super) fn decode_variant(
    bytes: &[u8],
    image: &Image,
    base: u64,
    ip: u64,
    mixed: bool,
) -> Option<(Emit, Source)> {
    let mut r = Reader(bytes);
    let original = r.va(0)?;
    let flags = r.take(1)?[0];
    let mut e = Emit {
        startup: flags & 1 != 0,
        host_stack: flags & 2 != 0,
        unbounded: flags & 4 != 0,
        x87_only: flags & 128 != 0,
        coarse: !mixed && crate::jit2::coarse(),
        ip: r.va(base)?,
        count: r.num()?,
        stable_stack: r.num()?,
        return_literal: r.num()?.checked_sub(1),
        tail: r.num()?,
        ..Default::default()
    };
    let held = r.num()?;
    let (words, sites, exits, sources) = (r.num()?, r.num()?, r.num()?, r.num()?);
    if flags >> 3 & 15 != crate::tso::mode()
        || e.unbounded != (!mixed && crate::jit2::unbounded())
        || !(1..=128).contains(&e.count)
        || !(1..=65536).contains(&words)
        || sites > words
        || held > sites
        || e.tail > words
        || exits > words
        || !(1..=1024).contains(&sources)
        || e.stable_stack > words
    {
        return None;
    }
    let mut source = Vec::with_capacity(sources);
    for _ in 0..sources {
        let p = base.checked_add(r.num()? as u64)?;
        let n = r.num()?;
        let span = r.take(n)?;
        if n == 0 || !image.code(p).ok()?.starts_with(span) {
            return None;
        }
        source.push((p, span.to_vec()));
    }
    for page in pages(&source) {
        if r.take(32)? != live_hash(image, page)? {
            return None;
        }
    }
    if source.first()?.0 != ip || (original != base && !movable(image, ip, e.count)) {
        return None;
    }
    // A synchronous service spills directly with its original guest PC.
    // It may be the only exit and has no branch for the linker to patch.
    if exits == 0 {
        let bytes = image.code(e.ip).ok()?;
        let last = Decoder::with_ip(64, bytes, e.ip, DecoderOptions::NONE).decode();
        if !service::terminal(&last) {
            return None;
        }
    }
    e.words = r
        .take(words * 4)?
        .as_chunks::<4>()
        .0
        .iter()
        .copied()
        .map(u32::from_le_bytes)
        .collect();
    e.sites.reserve(sites);
    for _ in 0..sites {
        let word = r.num()?;
        let completed = r.num()? as u64;
        if word >= words || completed > e.count as u64 {
            return None;
        }
        e.sites.push(FaultSite {
            word,
            completed,
            ip: r.va(base)?,
            stack: r.num()? as i32,
        });
    }
    for _ in 0..held {
        let word = r.num()?;
        if e.held.last().is_some_and(|h| h.0 >= word) || !e.sites.iter().any(|s| s.word == word) {
            return None;
        }
        e.held.push((word, [r.va(0)?, r.va(0)?, r.va(0)?]));
    }
    e.exits.reserve(exits);
    for _ in 0..exits {
        let word = r.num()?;
        let completed = r.num()? as u64;
        let ip = r.va(base)?;
        if word >= words || completed > e.count as u64 {
            return None;
        }
        let kind = match r.take(1)?[0] {
            0 => ExitKind::Direct(r.va(base)?),
            1 => ExitKind::Bail(r.va(base)?),
            2 => ExitKind::Call {
                target: Some(r.va(base)?),
                ret: r.va(base)?,
            },
            3 => ExitKind::Call {
                target: None,
                ret: r.va(base)?,
            },
            4 => ExitKind::Return,
            5 => ExitKind::Indirect,
            _ => return None,
        };
        e.exits.push(Exit {
            word,
            completed,
            ip,
            kind,
        });
    }
    // The target of a call through a register does not move with the image.
    if original != base
        && let Some(x) = e.exits.last()
        && matches!(
            x.kind,
            ExitKind::Call {
                target: Some(_),
                ..
            }
        )
        && Decoder::with_ip(64, image.code(x.ip).ok()?, x.ip, DecoderOptions::NONE)
            .decode()
            .flow_control()
            == FlowControl::IndirectCall
    {
        return None;
    }
    if let Some(n) = e.return_literal
        && (e.words.get(n)? != &0x58000001
            || !matches!(e.exits.last()?.kind, ExitKind::Call { .. }))
    {
        return None;
    }
    r.0.is_empty().then_some((e, source))
}
