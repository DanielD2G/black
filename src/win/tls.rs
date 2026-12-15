use super::*;

const INLINE: u32 = 64;
const LIMIT: u32 = INLINE + 1024;
const SLOTS: u64 = 0x1480;
const EXPANSION: u64 = 0x1780;

#[derive(Default)]
pub(crate) struct CrtHandlers {
    pub(crate) invalid: u64,
    pub(crate) terminate: u64,
}

#[derive(Default)]
struct Local {
    crt: CrtHandlers,
    expanded: u64,
    error_mode: u32,
    execution: power::Execution,
    token: [u64; 2],
}

#[derive(Default)]
pub(super) struct Slots {
    allocated: [u64; 17],
    activity: power::Activity,
    threads: BTreeMap<u64, Local>,
}

impl Slots {
    pub(super) fn new(teb: u64) -> Self {
        let mut slots = Self::default();
        slots.allocated[0] = 1;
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
        (1..LIMIT).contains(&id) && self.allocated[id as usize / 64] & (1 << (id % 64)) != 0
    }

    fn reserve(&mut self) -> Option<u32> {
        let (i, bits) = self
            .allocated
            .iter_mut()
            .enumerate()
            .find(|(_, word)| **word != u64::MAX)?;
        let bit = bits.trailing_ones();
        *bits |= 1 << bit;
        Some(i as u32 * 64 + bit)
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
            if let Some(slot) = self.tls.reserve() {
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
                    image.put64(slot, 0)?;
                }
            }
            self.tls.allocated[id as usize / 64] &= !(1 << (id % 64));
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
