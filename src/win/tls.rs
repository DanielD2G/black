use super::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::*};

const INLINE: u32 = 64;
const TLS_WORDS: usize = (INLINE as usize + 1024) / 64;
const FLS_LIMIT: usize = 4080;
pub(crate) const SLOTS: u64 = 0x1480;
const EXPANSION: u64 = 0x1780;

#[derive(Default)]
pub(crate) struct CrtHandlers {
    pub(crate) invalid: u64,
    pub(crate) terminate: u64,
    sigill: u64,
    sigfpe: u64,
    sigsegv: u64,
}

#[derive(Default)]
struct Local {
    crt: CrtHandlers,
    expanded: u64,
    fibers: Arc<Fibers>,
    error_mode: u32,
    execution: power::Execution,
    token: [u64; 2],
}

#[derive(Default)]
pub(super) struct Slots {
    allocated: Arc<Bitmap>,
    fls: Arc<Bitmap<64>>,
    activity: power::Activity,
    threads: BTreeMap<u64, Local>,
}

impl Fibers {
    pub(super) fn take(&self, id: u32) -> u64 {
        self.0[id as usize].swap(0, AcqRel)
    }
    pub(super) fn get(&self, id: u32) -> u64 {
        self.0[id as usize].load(Relaxed)
    }
    pub(super) fn set(&self, id: u32, data: u64) {
        self.0[id as usize].store(data, Relaxed)
    }
}

impl Slots {
    pub(super) fn alloc_fls(&self) -> Option<u32> {
        self.fls.reserve()
    }
    pub(super) fn free_fls(&self, id: u32) {
        self.fls.free(id)
    }
    pub(super) fn all_fls(&self) -> impl Iterator<Item = &Fibers> {
        self.threads.values().map(|t| &*t.fibers)
    }
    pub(super) fn current_fls(&self, teb: u64) -> Option<&Fibers> {
        self.threads.get(&teb).map(|t| &*t.fibers)
    }
    pub(super) fn switch_fls(&mut self, teb: u64, next: Arc<Fibers>) -> Result<Arc<Fibers>> {
        let local = self.threads.get_mut(&teb).ok_or("unknown FLS thread")?;
        Ok(std::mem::replace(&mut local.fibers, next))
    }

    pub(super) fn new(teb: u64) -> Self {
        let mut slots = Self::default();
        slots.allocated.0[0].store(1, Relaxed);
        slots.fls.0[0].store(1, Relaxed);
        // The last 16 bits do not correspond to addressable FLS slots.
        slots.fls.0[63].store(u64::MAX << (FLS_LIMIT % 64), Relaxed);
        slots.threads.insert(teb, Local::default());
        slots
    }

    pub(super) fn tebs(&self) -> impl Iterator<Item = u64> + '_ {
        self.threads.keys().copied()
    }

    pub(super) fn has_teb(&self, addr: u64) -> bool {
        self.threads.contains_key(&addr)
    }

    fn active(&self, id: u32) -> bool {
        self.allocated.active(id)
    }
}

struct Bitmap<const N: usize = TLS_WORDS>([AtomicU64; N]);

impl<const N: usize> Default for Bitmap<N> {
    fn default() -> Self {
        Self([const { AtomicU64::new(0) }; N])
    }
}

impl<const N: usize> Bitmap<N> {
    fn active(&self, id: u32) -> bool {
        (1..(N as u32 * 64)).contains(&id)
            && self.0[id as usize / 64].load(Acquire) & (1 << (id % 64)) != 0
    }

    // Allocation and free run under the dispatcher, readers run in native code.
    fn reserve(&self) -> Option<u32> {
        for (i, word) in self.0.iter().enumerate() {
            let bit = word.load(Relaxed).trailing_ones();
            if bit < 64 {
                word.fetch_or(1 << bit, Release);
                return Some(i as u32 * 64 + bit);
            }
        }
        None
    }

    fn free(&self, id: u32) {
        self.0[id as usize / 64].fetch_and(!(1 << (id % 64)), Release);
    }
}

pub(super) struct Fibers([AtomicU64; FLS_LIMIT]);

impl Default for Fibers {
    fn default() -> Self {
        Self([const { AtomicU64::new(0) }; FLS_LIMIT])
    }
}

// Pinned references for one thread. Neither the map nor System is borrowed
// while executing native imports. Expansion allocation returns to dispatch.
pub(crate) struct View {
    tls: Arc<Bitmap>,
    fls: Arc<Bitmap<64>>,
    fibers: Arc<Fibers>,
    teb: u64,
    expanded: u64,
}

impl View {
    pub(crate) fn slot(&self, id: u32) -> Option<u64> {
        if !self.tls.active(id) {
            return None;
        }
        address(self.teb, self.expanded, id)
    }

    /// The bitmap word with bit `id % 64` set while `id` is allocated. It must
    /// be an index that `slot` accepted.
    pub(crate) fn allocation(&self, id: u32) -> &AtomicU64 {
        &self.tls.0[id as usize / 64]
    }

    /// Host addresses for code that only takes the first 64 indices: the two
    /// words that say which of them are allocated, and the fiber's values.
    pub(crate) fn first(&self) -> [usize; 3] {
        [
            self.tls.0[0].as_ptr() as usize,
            self.fls.0[0].as_ptr() as usize,
            self.fibers.0[0].as_ptr() as usize,
        ]
    }

    pub(crate) fn fiber(&self, id: u32) -> Option<&AtomicU64> {
        ((id as usize) < FLS_LIMIT && self.fls.active(id)).then(|| &self.fibers.0[id as usize])
    }
}

fn address(teb: u64, block: u64, id: u32) -> Option<u64> {
    if id < INLINE {
        Some(teb + SLOTS + u64::from(id) * 8)
    } else if block != 0 {
        Some(block + u64::from(id - INLINE) * 8)
    } else {
        None
    }
}

impl System {
    pub(super) fn register_signal(
        &mut self,
        image: &mut Image,
        signal: u32,
        handler: u64,
    ) -> Result<u64> {
        // Exception handlers belong to the calling guest thread. Console
        // signals and abort have process-wide dispositions.
        let slot = match signal {
            2 => Some(&mut self.sigint),
            4 => Some(&mut self.crt_handlers(image.teb)?.sigill),
            6 | 22 => Some(&mut self.sigabrt),
            8 => Some(&mut self.crt_handlers(image.teb)?.sigfpe),
            11 => Some(&mut self.crt_handlers(image.teb)?.sigsegv),
            15 => Some(&mut self.sigterm),
            21 => Some(&mut self.sigbreak),
            _ => None,
        };
        if let Some(slot) = slot
            && handler != u64::MAX
        {
            return Ok(std::mem::replace(slot, handler));
        }
        convert::errno(image, 22)?;
        Ok(u64::MAX)
    }

    pub(crate) fn crt_handlers(&mut self, teb: u64) -> Result<&mut CrtHandlers> {
        Ok(&mut self
            .tls
            .threads
            .get_mut(&teb)
            .ok_or("unknown CRT thread")?
            .crt)
    }

    pub(super) fn tokenize<const N: usize>(
        &mut self,
        image: &mut Image,
        input: u64,
        delim: u64,
        context: u64,
    ) -> Result<u64> {
        let local = &mut self
            .tls
            .threads
            .get_mut(&image.teb)
            .ok_or("unknown TLS thread")?
            .token[N - 1];
        let ctx = if context == 0 {
            None
        } else {
            Some(image.writable(context, 8)?)
        };
        let input = if input != 0 {
            input
        } else if context == 0 {
            *local
        } else {
            image.read64(context)?
        };
        if input == 0 {
            convert::errno(image, 22)?;
            return Ok(0);
        }
        let separators = image.offset(delim, N)?;
        let set = image.mem[separators..].as_chunks::<N>().0;
        let len = set
            .iter()
            .take(1 << 20)
            .position(|c| *c == [0; N])
            .ok_or("unterminated delimiter")?;
        image.offset(delim, (len + 1) * N)?;
        let set = &set[..len];
        let index =
            |c: &[u8; N]| usize::from(c[0]) + if N == 2 { usize::from(c[1]) << 8 } else { 0 };
        let bits = (len > 8).then(|| {
            let mut bits = vec![0u64; if N == 1 { 4 } else { 1024 }];
            for c in set {
                let pos = index(c);
                bits[pos >> 6] |= 1 << (pos & 63);
            }
            bits
        });
        let separator = |c: &[u8; N]| match &bits {
            None => set.contains(c),
            Some(bits) => {
                let pos = index(c);
                bits[pos >> 6] & (1 << (pos & 63)) != 0
            }
        };
        let start = image.offset(input, N)?;
        let mut first = 0;
        for (i, c) in image.mem[start..]
            .as_chunks::<N>()
            .0
            .iter()
            .take(1 << 20)
            .enumerate()
        {
            let end = *c == [0; N];
            if !end && !separator(c) {
                if first == 0 {
                    first = input + (i * N) as u64;
                }
                continue;
            }
            if !end && first == 0 {
                continue;
            }
            image.offset(input, (i + 1) * N)?;
            let mut next = input + (i * N) as u64;
            if !end {
                let at = image.writable(next, N)?;
                image.mem[at..at + N].fill(0);
                next += N as u64;
            }
            if let Some(at) = ctx {
                image.mem[at..at + 8].copy_from_slice(&next.to_le_bytes());
            } else {
                *local = next;
            }
            return Ok(first);
        }
        Err("unterminated token string".into())
    }

    pub(crate) fn prepare_tls(&self, teb: u64, view: &mut Option<View>) {
        let Some(local) = self.tls.threads.get(&teb) else {
            *view = None;
            return;
        };
        if let Some(old) = view
            && old.teb == teb
            && Arc::ptr_eq(&old.fibers, &local.fibers)
        {
            old.expanded = local.expanded;
            return;
        }
        *view = Some(View {
            teb,
            expanded: local.expanded,
            tls: self.tls.allocated.clone(),
            fls: self.tls.fls.clone(),
            fibers: local.fibers.clone(),
        });
    }

    pub(crate) fn enter_tls(&mut self, teb: u64) {
        self.tls.threads.insert(teb, Local::default());
    }

    pub(crate) fn exit_tls(&mut self, teb: u64) {
        self.windows.clipboard.exit_thread(teb);
        self.windows.exit_ime(teb);
        if let Some(Local {
            expanded: block, ..
        }) = self.tls.threads.remove(&teb)
            && block != 0
        {
            self.free(block);
        }
    }

    pub(super) fn thread_execution_state(&mut self, image: &mut Image, flags: u32) -> Result<u64> {
        let now = self.counter();
        let local = self
            .tls
            .threads
            .get_mut(&image.teb)
            .ok_or("unknown TLS thread")?;
        if let Some(previous) = local.execution.request(flags, now, &mut self.tls.activity) {
            Ok(u64::from(previous))
        } else {
            set_error(image, 87)?;
            Ok(0)
        }
    }

    pub(super) fn thread_error_mode(
        &mut self,
        image: &mut Image,
        new: Option<u32>,
        old: u64,
    ) -> Result<u64> {
        let local = self
            .tls
            .threads
            .get_mut(&image.teb)
            .ok_or("unknown TLS thread")?;
        let Some(mode) = new else {
            return Ok(local.error_mode as u64);
        };
        if mode & !0x8003 != 0 {
            set_error(image, 87)?;
            return Ok(0);
        }
        if old != 0 {
            let Ok(p) = image.writable(old, 4) else {
                set_error(image, 998)?;
                return Ok(0);
            };
            image.mem[p..p + 4].copy_from_slice(&local.error_mode.to_le_bytes());
        }
        local.error_mode = mode;
        Ok(1)
    }

    pub(crate) fn inline_slot(&self, teb: u64, id: u32) -> Option<u64> {
        if id < INLINE && self.tls.active(id) {
            address(teb, 0, id)
        } else {
            None
        }
    }

    pub(crate) fn tls_call(
        &mut self,
        op: &str,
        image: &mut Image,
        id: u32,
        value: u64,
    ) -> Result<u64> {
        if op == "TlsAlloc" {
            if let Some(slot) = self.tls.allocated.reserve() {
                return Ok(slot.into());
            }
            set_error(image, 8)?;
            return Ok(u32::MAX.into());
        }
        if !self.tls.active(id) {
            if op != "TlsGetValue2" {
                set_error(image, 87)?;
            }
            return Ok(0);
        }
        if op == "TlsFree" {
            for (&teb, local) in &self.tls.threads {
                if let Some(slot) = address(teb, local.expanded, id) {
                    sync::atomic::word(image, slot)?.store(0, Relaxed);
                }
            }
            self.tls.allocated.free(id);
            return Ok(1);
        }
        let teb = image.teb;
        let mut block = if id < INLINE {
            0
        } else {
            self.tls
                .threads
                .get(&teb)
                .ok_or("unknown TLS thread")?
                .expanded
        };
        if op == "TlsSetValue" {
            if id >= INLINE && block == 0 {
                block = self.alloc(image, 8192)?;
                image.put64(teb + EXPANSION, block)?;
                self.tls.threads.get_mut(&teb).unwrap().expanded = block;
            }
            image.put64(address(teb, block, id).unwrap(), value)?;
            return Ok(1);
        }
        if op == "TlsGetValue" {
            set_error(image, 0)?;
        }
        address(teb, block, id).map_or(Ok(0), |slot| image.read64(slot))
    }
}
