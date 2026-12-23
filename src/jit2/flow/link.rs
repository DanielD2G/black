//! The only persistent scratch register is x30 (the VM slice). The predictor
//! is private to a guest thread. Its base is stable during an invocation and
//! reloaded from the host stack on each transfer that needs it.
pub(super) mod bridge;
mod descent;
mod layout;
mod leaf;
mod switch;
mod unwind;

use super::{Cpu, Emit, ExitKind, LEAVE, Pages, Publication, branch, immediate, memory};
use crate::pe::{Image, Result};
use std::mem::offset_of;

// A frame has its place by the 16 bytes of guest stack which hold its return
// address. Two frames 16 KiB apart share one.
pub(super) const RING: usize = 1024;
const AOT: usize = RING + 1;
const TIER: usize = AOT + 1;
const TABLE: usize = TIER + 1;
const WAYS: usize = 4;
// Two entries per bucket. A region which loses its place falls back to the
// baseline until the flight finds it again, so collisions must stay rare with
// tens of thousands of regions.
const BUCKETS: usize = 8192;
const SLOTS: usize = TABLE + 2 * BUCKETS;
const B: u32 = 0x14000000;
const BL: u32 = 0x94000000;
// BL and BLR need x30, which holds the counter. Carry it in x17 up to the
// call entry of the callee, one word before the polled one.
const SAVE: u32 = 0xaa1e03f1; // mov x17,x30
const NOP: u32 = 0xd503201f;
const RESTORE: u32 = 0xaa1103fe; // mov x30,x17
const STATE: u32 = 0xf94003f0; // ldr x16,[sp]
pub(super) const BAIL: u32 = (RING as u32 * 2) << 10;
pub(in crate::jit2) const EXECUTED: u32 = BAIL + (1 << 10);
// ubfx x2,x12,#4,#log2(RING), or from x2
const FRAME: u32 = 0xd344_0182 | (RING.trailing_zeros() + 3) << 10;
const FRAME_X2: u32 = FRAME ^ (12 ^ 2) << 5;

fn slot(ip: u64) -> usize {
    TABLE + 2 * ((ip ^ (ip >> 12)) as usize & (BUCKETS - 1))
}

/// Make `ip` reachable, displacing the older of two entries if needed.
fn place(bucket: &mut [[u64; 2]; 2], ip: u64, pc: usize) {
    if bucket[0][0] != ip || bucket[0][1] == 0 {
        if bucket[1][0] != ip && bucket[0][1] != 0 {
            bucket[1] = bucket[0];
        } else if bucket[1][0] == ip {
            bucket.swap(0, 1);
        }
    }
    bucket[0] = [ip, pc as u64];
}

// [return stack | bail, executed | AOT, baseline steps | unused, exit tier |
// targets | four pairs per site].
// `forget` takes out every pointer into a region before its code goes.
#[derive(Default)]
pub(super) struct Thread(Vec<[u64; 2]>);

impl Thread {
    pub fn prepare(&mut self, sites: usize, ip: u64, pc: usize) -> *mut () {
        // Seed even unused frames with one valid, polled translation. The
        // full tag check also covers underflow and guest PC zero. This lets
        // an ordinary RET dispatch with just EOR, CBNZ, BR after the pop.
        let fresh = self.0.is_empty();
        if fresh {
            self.0.resize(SLOTS, [0; 2]);
            self.0[..RING].fill([ip, pc as u64]);
        }
        // Seed each new IC with a valid polled entry as well. This saves
        // a zero-tag branch on every hit, including a real guest PC of 0.
        self.0.resize(SLOTS + WAYS * sites, [ip, pc as u64]);
        self.seed(ip, pc);
        self.0[RING][0] = 0;
        self.0.as_mut_ptr().cast()
    }

    /// Drop every way into `dead`. Generated code tests only the tag of a
    /// return or a call site, so those get another valid entry instead.
    pub fn forget(&mut self, dead: &Block, ip: u64, pc: usize) {
        if self.0.is_empty() {
            return;
        }
        let [a, b] = dead.code.spans();
        let inside = |pc: u64| a.contains(&(pc as usize)) || b.contains(&(pc as usize));
        let (frames, rest) = self.0.split_at_mut(RING);
        let (targets, sites) = rest[TABLE - RING..].split_at_mut(SLOTS - TABLE);
        for entry in frames.iter_mut().chain(sites) {
            if inside(entry[1]) {
                *entry = [ip, pc as u64];
            }
        }
        for entry in targets {
            if inside(entry[1]) {
                *entry = [0; 2];
            }
        }
    }

    #[cfg(test)]
    pub fn ways(&self) -> impl Iterator<Item = usize> + '_ {
        let control = RING..TABLE;
        let entries = self.0.iter().enumerate();
        entries.filter_map(move |(i, e)| (!control.contains(&i)).then_some(e[1] as usize))
    }

    #[cfg(test)]
    pub fn reaches(&self, ip: u64) -> Option<usize> {
        let at = slot(ip);
        let found = self.0[at..at + 2].iter().find(|e| e[0] == ip && e[1] != 0);
        found.map(|e| e[1] as usize)
    }

    pub fn executed(&mut self) -> u64 {
        std::mem::take(&mut self.0[RING][1])
    }

    pub fn cached(&mut self) -> u64 {
        std::mem::take(&mut self.0[AOT][0])
    }

    pub fn bailout(&self) -> Option<u64> {
        self.0[RING][0].checked_sub(1)
    }
}

pub(super) struct Block {
    watch: Option<Box<switch::Watch>>,
    _sites: [memory::Registration; 2],
    code: Publication,
    leave: usize,
    poll: usize,
    // Words a forward edge skips at the entry.
    skip: usize,
    edges: Vec<Edge>,
}

#[derive(Clone, Copy, PartialEq)]
enum Entry {
    Skip,
    Poll,
    Call,
}

struct Edge {
    target: u64,
    entry: Entry,
    word: usize,
    cold: u32,
    // A conditional branch can reach a local b even when its peer is >1 MiB away.
    veneer: usize,
}

impl Edge {
    // Reuse the cold exit itself for an absolute jump between distant RX
    // mappings. Never run the register remapper over a 64-bit literal.
    fn stub(&self, pc: Option<usize>, leave: usize) -> Vec<u32> {
        let call = self.entry == Entry::Call;
        let mut words = Vec::with_capacity(5);
        let value = match pc {
            Some(pc) => {
                words.extend([0x58000050 | u32::from(call) << 5, 0xd61f0200]); // ldr x16,value; br x16
                pc as u64
            }
            None => {
                if call {
                    words.push(RESTORE);
                }
                words.push(0x58000040); // ldr x0,value
                words.push(branch(B, (self.veneer + words.len()) * 4, leave * 4).unwrap());
                self.target
            }
        };
        words.resize(2 + usize::from(call), NOP);
        words.extend([value as u32, (value >> 32) as u32]);
        words
    }
}

impl Block {
    pub fn table_valid(&self, image: &Image) -> bool {
        self.watch.as_ref().is_none_or(|t| t.valid(image))
    }

    #[cfg(test)]
    pub fn spans(&self) -> [std::ops::Range<usize>; 2] {
        self.code.spans()
    }

    pub fn dependencies(&self) -> impl Iterator<Item = std::ops::Range<u64>> + '_ {
        self.watch.iter().flat_map(|t| t.ranges())
    }

    pub fn pc(&self, poll: bool) -> usize {
        self.code
            .address(self.poll + if poll { 0 } else { self.skip })
    }

    /// Indexed by `Entry`.
    pub fn entries(&self) -> [usize; 3] {
        [
            self.pc(false),
            self.pc(true),
            self.code.address(self.poll - 1),
        ]
    }

    pub fn targets(&self) -> impl Iterator<Item = (usize, u64)> + '_ {
        self.edges.iter().enumerate().map(|(i, e)| (i, e.target))
    }

    pub fn patch(&mut self, index: usize, target: Option<[usize; 3]>) -> Result<()> {
        let e = &self.edges[index];
        let from = self.code.address(e.word);
        if let Some(pair) = target {
            let to = pair[e.entry as usize];
            if let Some(op) = branch(e.cold, from, to) {
                return self.code.patch(e.word, op);
            }
            if let Some(op) = branch(B, self.code.address(e.veneer), to) {
                return self.code.patch(e.veneer, op);
            }
            self.code
                .patch_words(e.veneer, &e.stub(Some(to), self.leave))
        } else {
            self.code.patch(e.word, e.cold)?;
            self.code.patch_words(e.veneer, &e.stub(None, self.leave))
        }
    }
}

struct CallSite {
    first: u32,
    miss: usize,
}

struct Builder {
    unbounded: bool,
    coarse: bool,
    literals: Vec<(usize, u64)>,
    reentry: Option<(u64, usize)>,
    words: Vec<u32>,
    // What seldom runs, besides the veneers of the edges.
    cold: Vec<std::ops::Range<usize>>,
    edges: Vec<Edge>,
}

impl Builder {
    fn literal(&mut self, reg: u32, value: u64) {
        self.literals.push((self.words.len(), value));
        self.words.push(0x58000000 | reg);
    }

    fn poll(&mut self, stop: usize, retry: Option<usize>) {
        self.words
            .push(0xb9400381 | (offset_of!(Cpu, interrupt) as u32 / 4) << 10);
        self.cb(1, true, stop);
        if !self.unbounded {
            self.cb(30, false, stop);
            self.words.push(0xd10007de); // sub x30,x30,#1
            if let Some(retry) = retry {
                self.cb(30, false, retry);
            }
        }
    }

    fn jump(&mut self, to: usize) {
        self.words
            .push(branch(B, self.words.len() * 4, to * 4).unwrap());
    }

    fn direct(&mut self, word: usize, target: u64, poll: bool) {
        self.edge(word, target, if poll { Entry::Poll } else { Entry::Skip });
    }

    fn edge(&mut self, word: usize, target: u64, entry: Entry) {
        if let Some((ip, local)) = self.reentry
            && ip == target
            && entry != Entry::Call
        {
            self.words[word] = branch(self.words[word], word * 4, local * 4).unwrap();
            return;
        }
        let veneer = self.words.len();
        let cold = branch(self.words[word], word * 4, veneer * 4).unwrap();
        self.words[word] = cold;
        self.edges.push(Edge {
            target,
            entry,
            word,
            cold,
            veneer,
        });
        let size = 4 + usize::from(entry == Entry::Call);
        self.words.extend([0; 5][..size].iter());
    }

    fn stub(&mut self, word: usize) {
        if word + 1 == self.words.len() && self.words[word] == B {
            self.words.pop(); // Fall through to an inline terminal transfer.
        } else {
            self.words[word] = branch(self.words[word], word * 4, self.words.len() * 4).unwrap();
        }
    }

    // The baseline completes this dispatch slot. Keep the completed prefix
    // on the cold path so a second fault can describe the whole operation.
    fn retry(&mut self, completed: u64) {
        if !self.unbounded {
            self.words.push(0x910007de); // add x30,x30,#1
        }
        self.words.extend([
            STATE,
            0xd2800001 | ((completed + 1) as u32) << 5, // mov x1,#completed+1
            0xf9000201 | BAIL,                          // str x1,[x16,#bail]
        ]);
    }

    fn cb(&mut self, reg: u32, nonzero: bool, to: usize) {
        let offset = (to as i64 - self.words.len() as i64) as u32 & 0x7ffff;
        self.words
            .push(0xb4000000 | ((nonzero as u32) << 24) | offset << 5 | reg);
    }

    fn call(
        &mut self,
        ret: u64,
        target: Option<u64>,
        sites: &mut usize,
        table: Option<switch::Table>,
    ) {
        if table.as_ref().is_some_and(switch::Table::inline) {
            return table.unwrap().emit(self, None);
        }
        // x1 is the return address just stored on the guest stack. Remember
        // its translation in the place of this frame. There is no count to
        // keep, and any unwinding or change of stacks finds its own frames.
        let adr = self.words.len();
        self.words.extend([
            0x10000003, // adr x3,continuation
            STATE, FRAME, 0x8b021202, // add x2,x16,x2,lsl #4
            0xa9000c41, // stp x1,x3,[x2]
        ]);
        // The continuation follows a real BL or BLR, so the processor can
        // predict the RET from its own return stack.
        let (mut call, mut cases, mut cold) = (None, None, None);
        if let Some(ip) = target {
            self.words.extend([SAVE, BL]);
            call = Some((self.words.len() - 1, ip));
        } else if let Some(t) = table {
            cases = Some(t.call(self));
        } else {
            cold = Some(self.indirect_call(sites));
        }
        // Point into our own publication. Relinking the continuation, even
        // while this prediction is pending, does not change its address.
        let continuation = self.words.len();
        self.words[adr] |= ((continuation - adr) as u32) << 5;
        self.words.push(B);
        // A RET can match this continuation after a pivot or LIFO wrap. An
        // unmetered path only repeats through a jump or a call that polls.
        self.direct(continuation, ret, !self.coarse);
        if let Some((at, ip)) = call {
            self.edge(at, ip, Entry::Call);
        }
        if let Some(cases) = cases {
            cases.emit(self);
        }
        if let Some(site) = cold {
            let first = self.words.len();
            self.indirect_miss(site);
            self.cold.push(first..self.words.len());
        }
    }

    fn ret(&mut self) {
        // The epilogue ends with ADD RSP. Look at the frame ahead of it.
        match self.words.pop().unwrap() {
            pop if pop & 0xffc0_03ff == 0x9100_018c => self.words.extend([FRAME, pop]),
            other => self.words.extend([other, 0xd1002182, FRAME_X2]), // sub x2,x12,#8
        }
        self.words.extend([
            STATE, 0x8b021202, // add x2,x16,x2,lsl #4
            0xa9400c42, // ldp x2,x3,[x2]
            0xca000042, // eor x2,x2,x0
            0xb5000042, // cbnz x2,table
            0xd65f0060, // ret x3
        ]);
        let miss = self.words.len();
        self.lookup(false);
        self.words.push(0xd61f0060);
        self.cold.push(miss..self.words.len());
    }

    fn lanes(&self) -> bool {
        !self.unbounded && crate::jit2::parallel()
    }

    fn indirect(&mut self, sites: &mut usize) {
        // A jump through a register is a switch or an interpreter far more
        // often than a stable call. Any site cache would only be shuffled.
        if self.lanes() {
            self.lookup(true);
            self.words.push(0xd61f0060);
            return;
        }
        let site = self.site(sites);
        self.words.push(0xb5000042); // cbnz x2,next
        self.words.push(0xd61f0060);
        self.lookup(false);
        self.words.extend([0xa9000e20 | site, 0xd61f0060]); // stp x0,x3,[x17]; br x3
    }

    // The way in after a miss is placed behind the continuation, since both
    // paths must share the BLR in front of it.
    fn indirect_call(&mut self, sites: &mut usize) -> CallSite {
        let first = self.site(sites);
        let miss = self.words.len();
        self.words.extend([
            0xb5000002, // cbnz x2,miss
            0xd1001063, // sub x3,x3,#4 (call entry)
            SAVE, 0xd63f0060, // blr x3
        ]);
        CallSite { first, miss }
    }

    fn indirect_miss(&mut self, site: CallSite) {
        let delta = self.words.len() - site.miss;
        self.words[site.miss] |= (delta as u32) << 5;
        self.lookup(false);
        self.words.push(0xa9000e20 | site.first); // stp x0,x3,[x17]
        self.jump(site.miss + 1);
        if self.lanes() {
            // The last two tests of the lookup leave through the trampoline
            // instead. It accepts a call entry as well.
            let import = self.words.len();
            self.words.push(0xf94003e3 | (super::abi::LANE / 8) << 10); // ldr x3,[sp,#lane]
            self.jump(site.miss + 1);
            for back in [4, 3] {
                let at = import - back;
                self.words[at] = self.words[at] & !(0x7ffff << 5) | (back as u32) << 5;
            }
        }
    }

    // Load the site and leave the tag difference in x2 and the entry in x3.
    fn site(&mut self, sites: &mut usize) -> u32 {
        let offset = (SLOTS + WAYS * *sites) as u32 * 16;
        *sites += 1;
        self.words.push(0x91400211 | (offset >> 12) << 10); // add x17,x16,#hi,lsl #12
        // Fold the low part into LDP/STP when the whole site fits.
        let mut first = (offset & 4095) >> 4;
        if first + WAYS as u32 > 32 {
            self.words.push(0x91000231 | (offset & 4095) << 10);
            first = 0;
        }
        self.words.extend([
            0xa9400e22 | (first << 16), // ldp x2,x3,[x17,#16*first]
            0xca000042,                 // eor x2,x2,x0
        ]);
        first << 16
    }

    // Leave the polled entry for guest PC x0 in x3.
    fn lookup(&mut self, imports: bool) {
        self.words.extend([
            0xca403001,                                        // eor x1,x0,x0,lsr #12
            0xd3400021 | (BUCKETS.trailing_zeros() - 1) << 10, // ubfx x1,x1,#0,#13
            0x8b011601,                                        // add x1,x16,x1,lsl #5
            0x91400021 | (RING as u32 / 256) << 10,            // add x1,x1,#RING*16
            0xa9430c22, // ldp x2,x3,[x1,#48] (skip control fields)
            0xca000042, // eor x2,x2,x0
        ]);
        // Both ways share the final test of the host address.
        self.words.extend([
            0xb4000002 | 4 << 5, // cbz x2,hit
            0xa9440c22,          // ldp x2,x3,[x1,#64]
            0xca000042,          // eor x2,x2,x0
        ]);
        if !imports {
            self.cb(2, true, 0);
            self.cb(3, false, 0);
            return;
        }
        // No table ever holds an import token. The trampoline runs it, or
        // leaves with x0 if this is any other address.
        self.words.extend([
            0xb5000042,                                // cbnz x2,miss
            0xb5000063,                                // hit: cbnz x3,found
            0xf94003e2 | (super::abi::LANE / 8) << 10, // miss: ldr x2,[sp,#lane]
            0xd61f0040,                                // br x2
        ]);
    }
}

// A trace may split the recursive CALL into a separate block at a
// conditional. Recover the hint from the x64 continuation in either
// publication order. A false positive only costs a prediction miss: RET
// still compares the actual 64-bit stack word with its own guest IP.
fn recursive_call(image: &Image, ret: u64) -> Option<u64> {
    use iced_x86::{Decoder, DecoderOptions, FlowControl};
    let call = ret.checked_sub(5)?;
    let bytes = image.code(call).ok()?.get(..5)?;
    if bytes[0] != 0xe8 {
        return None;
    }
    let target =
        ret.checked_add_signed(i32::from_le_bytes(bytes[1..].try_into().unwrap()) as i64)?;
    let len = call.checked_sub(target)?;
    if len > 256 {
        return None;
    }
    let prefix = image.code(target).ok()?.get(..len as usize)?;
    let mut decoder = Decoder::new(64, prefix, DecoderOptions::NONE);
    while decoder.can_decode() {
        let inst = decoder.decode();
        if inst.is_invalid()
            || !matches!(
                inst.flow_control(),
                FlowControl::Next | FlowControl::ConditionalBranch
            )
        {
            return None;
        }
    }
    Some(target)
}

#[derive(Default)]
struct Recursion {
    predicted: bool,
    descent: Option<descent::Descent>,
    unwind: Option<unwind::Unwind>,
}

pub(super) fn publish_for(
    pages: &mut Pages,
    ip: u64,
    e: &Emit,
    sites: &mut usize,
    image: &Image,
    cpu: &Cpu,
    dispatch: &mut crate::native::Dispatch,
) -> Result<Block> {
    let (table, watch) = e
        .exits
        .last()
        .filter(|x| {
            matches!(
                x.kind,
                ExitKind::Indirect | ExitKind::Call { target: None, .. }
            )
        })
        .and_then(|x| switch::Table::detect(image, cpu, x.ip, e, dispatch))
        .map_or((None, None), |(t, w)| (Some(t), w));
    let recursive = match e.exits.last().map(|x| x.kind) {
        Some(ExitKind::Call {
            target: Some(to),
            ret,
        }) => to == ip || recursive_call(image, ret) == Some(to),
        Some(ExitKind::Return) => e.recursive_return || recursive_call(image, ip).is_some(),
        _ => false,
    };
    let mut loops = Recursion {
        predicted: recursive,
        ..Default::default()
    };
    if recursive && crate::tso::mode() == 0 {
        match e.exits.last().unwrap().kind {
            ExitKind::Return => loops.unwind = unwind::Unwind::detect(image, ip, e),
            ExitKind::Call {
                target: Some(to), ..
            } if to == ip => loops.descent = descent::Descent::detect(image, ip, e),
            _ => {}
        }
    }
    let mut block = build(pages, ip, e, sites, table, loops)?;
    block.watch = watch;
    Ok(block)
}

#[cfg(test)]
pub(super) fn publish(pages: &mut Pages, ip: u64, e: &Emit, sites: &mut usize) -> Result<Block> {
    build(
        pages,
        ip,
        e,
        sites,
        None,
        Recursion {
            predicted: e.recursive_return,
            ..Default::default()
        },
    )
}

fn build(
    pages: &mut Pages,
    ip: u64,
    e: &Emit,
    sites: &mut usize,
    table: Option<switch::Table>,
    loops: Recursion,
) -> Result<Block> {
    let mut b = Builder {
        unbounded: e.unbounded,
        coarse: e.coarse,
        literals: Vec::new(),
        reentry: None,
        words: LEAVE.to_vec(),
        cold: Vec::new(),
        edges: Vec::new(),
    };
    let stop = b.words.len();
    immediate(&mut b.words, 0, ip);
    b.jump(0);
    // A conditional inside a trace may continue into another basic
    // block. Give the final dispatch slot to the baseline in this case,
    // including when a linked predecessor consumed the rest of the slice.
    let interior = !e.unbounded
        && !e.coarse
        && e.exits
            .iter()
            .any(|exit| matches!(exit.kind, ExitKind::Direct(_)) && exit.ip != e.ip);
    let retry = b.words.len();
    if interior {
        b.retry(0);
        b.jump(stop);
    }
    let load = crate::jit2::import::load_vectors(&mut b.words, e);
    b.cold.push(0..b.words.len());
    b.words.push(RESTORE);
    let poll = b.words.len();
    b.poll(stop, interior.then_some(retry));
    // A forward edge still spends a slot, except in coarse code.
    let skip = if e.coarse { b.words.len() - poll } else { 2 };
    match load {
        Some(load) => crate::jit2::import::test_vectors(&mut b.words, load),
        None => crate::jit2::import::ensure_vectors(&mut b.words, e),
    }
    let body = b.words.len();
    b.words.extend(&e.words);
    let mut exits = &e.exits[..];
    // Emit a terminal transfer before cold stubs so a call or return can
    // replace its placeholder without an extra jump.
    if let Some((last, rest)) = exits.split_last()
        && last.word + 1 == e.words.len()
    {
        let word = body + last.word;
        match last.kind {
            ExitKind::Call { target, ret } => {
                b.stub(word);
                if target.is_none() && crate::jit2::import::emit(&mut b.words, last.ip, ret) {
                    // A rejected handler skips precisely one B. Defer its
                    // cold veneer until the ordinary call has terminated.
                    let success = b.words.len();
                    b.words.push(B);
                    b.call(ret, target, sites, None);
                    b.direct(success, ret, true);
                } else if let Some(descent) = loops.descent {
                    descent.emit(&mut b, poll);
                } else if let Some(callee) = target
                    && loops.predicted
                {
                    // Repeated self calls have the same continuation. Its
                    // epilogue checks this tag before consuming a LIFO slot.
                    let at = b.words.len();
                    b.words.push(B);
                    b.direct(at, callee, true);
                } else {
                    b.call(ret, target, sites, table);
                }
                exits = rest;
            }
            ExitKind::Indirect => {
                b.stub(word);
                if let Some(t) = table {
                    t.emit(&mut b, Some(ip.max(last.ip)));
                } else {
                    b.words.push(STATE);
                    b.indirect(sites);
                }
                exits = rest;
            }
            ExitKind::Return => {
                b.stub(word);
                if loops.predicted {
                    // One literal load, full-width tag check and direct CBZ.
                    // No change to NZCV. A mismatch consumes the outer frame.
                    b.literal(1, ip);
                    b.words.push(0xca010001); // eor x1,x0,x1
                    if let Some(loop_body) = loops.unwind {
                        let hit = b.words.len();
                        b.words.push(0xb4000001);
                        b.ret();
                        let delta = b.words.len() - hit;
                        b.words[hit] |= (delta as u32) << 5;
                        loop_body.emit(&mut b, poll);
                    } else {
                        b.cb(1, false, poll);
                        b.ret();
                    }
                } else {
                    b.ret();
                }
                exits = rest;
            }
            _ => {}
        }
    }
    // A local loop with invariant RSP can bypass the stack range proof,
    // but must still observe the interrupt and the dispatch budget.
    if e.stable_stack != 0 && exits.iter().any(|x| x.kind == ExitKind::Direct(ip)) {
        // Put the poll straight after the terminating condition. An
        // untaken exit falls through to the poll and branches just once.
        if let Some((tail, rest)) = exits.split_last()
            && tail.kind == ExitKind::Direct(ip)
            && body + tail.word + 1 == b.words.len()
            && b.words.last() == Some(&B)
        {
            b.words.pop();
            exits = rest;
        }
        b.reentry = Some((ip, b.words.len()));
        b.poll(stop, interior.then_some(retry));
        // The probes set x7 before entering the loop. A later scratch
        // definition makes that value unavailable on the *next* iteration.
        if !e.host_stack {
            b.words.push(0x8b0c0367); // add x7,x27,x12
        }
        b.jump(body + e.stable_stack);
    }
    // When a trace follows a taken loop, put the backward branch directly
    // on the condition. A hot iteration then skips the second jump entirely.
    // Without a test of the budget in between, the next exit can be another
    // condition. Only an unconditional jump is the complement of this one.
    let mut exits = exits.iter().copied().peekable();
    while let Some(mut exit) = exits.next() {
        if let ExitKind::Direct(forward) = exit.kind
            && forward > exit.ip
            && b.words[body + exit.word] & 0xff000010 == 0x54000000
            && let Some(next) = exits.peek()
            && next.word == exit.word + 1
            && b.words[body + next.word] == B
            && let ExitKind::Direct(back) = next.kind
            && back <= exit.ip
        {
            b.words[body + exit.word] ^= 1;
            b.direct(body + exit.word, back, true);
            exit.word = exits.next().unwrap().word;
        }
        let word = body + exit.word;
        match exit.kind {
            ExitKind::Direct(target) => b.direct(word, target, target <= ip.max(exit.ip)),
            ExitKind::Call { .. } | ExitKind::Indirect | ExitKind::Return => {
                return Err("non-terminal call, jump or return".into());
            }
            ExitKind::Bail(target) => {
                b.stub(word);
                let first = b.words.len();
                b.retry(exit.completed);
                immediate(&mut b.words, 0, target);
                b.jump(0);
                if first != word {
                    b.cold.push(first..b.words.len());
                }
            }
        }
    }
    // The linker and the body both use logical registers. Append all
    // data after the final register pass, including the CALL literal.
    crate::jit2::physical::remap(&mut b.words);
    let mut data = Vec::with_capacity(b.edges.len() + 1);
    for edge in &b.edges {
        let stub = edge.stub(None, 0);
        let end = edge.veneer + stub.len();
        b.words[edge.veneer..end].copy_from_slice(&stub);
        b.cold.push(edge.veneer..end);
        data.push(end - 2..end);
    }
    let pool = b.words.len();
    for (load, value) in b.literals {
        let delta = b.words.len() - load;
        assert!(delta < 1 << 18);
        b.words[load] |= (delta as u32) << 5;
        b.words.extend([value as u32, (value >> 32) as u32]);
    }
    super::continuation(&mut b.words, body, e);
    data.push(pool..b.words.len());
    let plan = layout::Layout::new(b.words.len(), &b.cold);
    let cold = b.words.len() - plan.split;
    let mut words = Vec::new();
    let code = pages.publish_split(plan.split, cold, layout::REACH, |gap| {
        words = plan.apply(&b.words, &data, gap);
        words.clone()
    })?;
    for edge in &mut b.edges {
        edge.word = plan.word(edge.word);
        edge.veneer = plan.word(edge.veneer);
        edge.cold = words[edge.word];
    }
    let (leave, poll, body) = (plan.word(0), plan.word(poll), plan.word(body));
    crate::jit2::stats::map(ip, code.address(0), body, &words[..plan.split]);
    let exit = code.address(leave);
    let register = crate::native::faults::register_region;
    let [hot, rare] = code.spans();
    let _sites = [
        register(code.address(body), exit, hot, ip, &e.sites),
        register(rare.start, exit, rare, ip, &[]),
    ];
    Ok(Block {
        watch: None,
        _sites,
        code,
        leave,
        poll,
        skip,
        edges: b.edges,
    })
}

#[cfg(test)]
#[test]
fn absolute_veneer_round_trips_guest_and_host_addresses() {
    let mut pages = Pages::new();
    let mut src = Emit::default();
    let guest = 0x8abc_7654_fedc_3210;
    src.exit(ExitKind::Direct(guest), None);
    let mut block = publish(&mut pages, 0, &src, &mut 0).unwrap();
    let mut dst = Emit::default();
    dst.exit(ExitKind::Direct(42), None);
    let other = publish(&mut pages, guest, &dst, &mut 0).unwrap();
    let mut state = Thread::default();
    let mut cpu = Cpu {
        remaining: 4,
        ..Default::default()
    };
    let entry = block.pc(true);
    let ptr = state.prepare(0, 0, entry);
    let mut enter =
        || unsafe { super::abi::enter(&mut cpu, std::ptr::null_mut(), entry, ptr, false) };
    assert_eq!(enter(), guest);
    // Force the absolute form independently of the host's mapping layout.
    let edge = &block.edges[0];
    block
        .code
        .patch_words(edge.veneer, &edge.stub(Some(other.pc(true)), block.leave))
        .unwrap();
    assert_eq!(enter(), 42);
    block.patch(0, None).unwrap();
    assert_eq!(enter(), guest);
    assert_eq!(cpu.remaining, 0);
}
