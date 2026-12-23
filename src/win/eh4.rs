use crate::pe::{Image, Result};

const BAD: &str = "invalid MSVC EH4 metadata";
const MAX_STATES: usize = 16_384;
const MAX_CATCHES: usize = 1024;

#[derive(Clone, Debug, Default)]
pub(super) struct Plan {
    pub(super) cleanups: Vec<Cleanup>,
    pub(super) catches: Vec<Catch>,
    pub(super) noexcept: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum CleanupKind {
    Object(u32),
    Pointer(u32),
    Funclet,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Cleanup {
    pub(super) callback: u64,
    pub(super) kind: CleanupKind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Catch {
    pub(super) type_desc: u64,
    pub(super) adjectives: u32,
    pub(super) object: u32,
    pub(super) callback: u64,
    pub(super) continuations: [u64; 2],
    pub(super) cleanup_count: usize,
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8]> {
        self.0.split_off(..n).ok_or_else(|| BAD.into())
    }

    fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn word(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn var(&mut self) -> Result<u32> {
        // The number of trailing ones in the low nibble selects the integer width.
        let n = self.0.first().ok_or(BAD)?.trailing_ones() as usize + 1;
        if n >= 5 {
            self.byte()?;
            return self.word();
        }
        let mut b = [0; 4];
        b[..n].copy_from_slice(self.take(n)?);
        Ok(u32::from_le_bytes(b) >> n)
    }

    fn count(&mut self, limit: usize) -> Result<usize> {
        let n = self.var()? as usize;
        if n > limit {
            return Err(BAD.into());
        }
        Ok(n)
    }
}

struct Module<'a> {
    img: &'a Image,
    base: u64,
    data: &'a [u8],
}

impl<'a> Module<'a> {
    fn new(img: &'a Image, base: u64, end: u64) -> Result<Self> {
        // A library spans one region per page protection, so its size comes from the caller.
        let size = end.checked_sub(base).ok_or(BAD)?;
        let len = usize::try_from(size).map_err(|_| BAD)?;
        let start = img.offset(base, len).map_err(|_| BAD)?;
        let data = img.mem.get(start..).and_then(|b| b.get(..len)).ok_or(BAD)?;
        Ok(Self { img, base, data })
    }

    fn reader(&self, rva: u32) -> Result<Reader<'a>> {
        if rva == 0 {
            return Err(BAD.into());
        }
        Ok(Reader(self.data.get(rva as usize..).ok_or(BAD)?))
    }

    fn code(&self, rva: u32) -> Result<u64> {
        if rva == 0 || rva as usize >= self.data.len() {
            return Err(BAD.into());
        }
        let va = self.base + u64::from(rva);
        if !self.img.exec.iter().any(|r| r.contains(&va)) {
            return Err(BAD.into());
        }
        Ok(va)
    }

    fn state(&self, function: u32, pc: u32, map: u32, separated: bool) -> Result<Option<usize>> {
        let mut r = self.reader(map)?;
        if separated {
            let mut selected = None;
            for _ in 0..r.count(MAX_STATES)? {
                let start = r.word()?;
                let submap = r.word()?;
                if start == function && selected.replace(submap).is_some() {
                    return Err(BAD.into());
                }
            }
            r = self.reader(selected.ok_or(BAD)?)?;
        }
        let mut address = function;
        let mut encoded = 0;
        for _ in 0..r.count(MAX_STATES * 4)? {
            address = address.checked_add(r.var()?).ok_or(BAD)?;
            let next = r.count(MAX_STATES)?;
            if address > pc {
                break;
            }
            encoded = next;
        }
        // State -1 is encoded as zero in the IP map only.
        Ok(encoded.checked_sub(1))
    }

    fn cleanups(&self, map: u32, state: usize, plan: &mut Plan) -> Result<(usize, Vec<usize>)> {
        let mut r = self.reader(map)?;
        let count = r.count(MAX_STATES)?;
        if state >= count {
            return Err(BAD.into());
        }
        let start = r.0.len();
        let mut entries = Vec::with_capacity(state + 1);
        for _ in 0..=state {
            let offset = start - r.0.len();
            let entry = r.var()?;
            let backwards = (entry >> 2) as usize;
            if backwards == 0 || backwards > offset + 1 {
                return Err(BAD.into());
            }
            let cleanup = if entry & 3 == 0 {
                None
            } else {
                let callback = self.code(r.word()?)?;
                let kind = match entry & 3 {
                    1 => CleanupKind::Object(r.var()?),
                    2 => CleanupKind::Pointer(r.var()?),
                    _ => CleanupKind::Funclet,
                };
                Some(Cleanup { callback, kind })
            };
            entries.push((offset, backwards, cleanup));
        }
        let mut states = Vec::new();
        let mut i = state;
        loop {
            let (offset, backwards, cleanup) = entries[i];
            if let Some(cleanup) = cleanup {
                plan.cleanups.push(cleanup);
                states.push(i);
            }
            // Back-links are byte distances. One byte before the table means state -1.
            let Some(prev) = offset.checked_sub(backwards) else {
                break;
            };
            i = entries[..i]
                .binary_search_by_key(&prev, |e| e.0)
                .map_err(|_| BAD)?;
        }
        Ok((count, states))
    }

    fn handlers(
        &self,
        map: u32,
        function: u32,
        cleanup_count: usize,
        plan: &mut Plan,
    ) -> Result<()> {
        let mut r = self.reader(map)?;
        let count = r.count(MAX_CATCHES - plan.catches.len())?;
        if count == 0 {
            return Err(BAD.into());
        }
        for _ in 0..count {
            let flags = r.byte()?;
            let n = (flags >> 4) as usize;
            if n > 2 {
                return Err(BAD.into());
            }
            let adjectives = if flags & 1 != 0 { r.var()? } else { 0 };
            let type_desc = if flags & 2 != 0 {
                let rva = r.word()?;
                self.reader(rva)?.take(17)?;
                self.base + u64::from(rva)
            } else {
                0
            };
            let object = if flags & 4 != 0 { r.var()? } else { 0 };
            let callback = self.code(r.word()?)?;
            let mut continuations = [0; 2];
            for slot in &mut continuations[..n] {
                let rva = if flags & 8 != 0 {
                    r.word()?
                } else {
                    function.checked_add(r.var()?).ok_or(BAD)?
                };
                *slot = self.code(rva)?;
            }
            plan.catches.push(Catch {
                type_desc,
                adjectives,
                object,
                callback,
                continuations,
                cleanup_count,
            });
        }
        Ok(())
    }
}

pub(super) fn parse(
    img: &Image,
    module: std::ops::Range<u64>,
    function: u32,
    pc: u32,
    descriptor: u32,
) -> Result<Plan> {
    let module = Module::new(img, module.start, module.end)?;
    module.code(function)?;
    if pc < function || pc as usize >= module.data.len() {
        return Err(BAD.into());
    }
    let mut r = module.reader(descriptor)?;
    let flags = r.byte()?;
    if flags & 0x80 != 0 {
        return Err(BAD.into());
    }
    if flags & 1 != 0 {
        return Err("MSVC EH4 nested catch frame".into());
    }
    if flags & 4 != 0 {
        r.var()?;
    }
    let unwind = if flags & 8 != 0 {
        Some(r.word()?)
    } else {
        None
    };
    let tries = if flags & 16 != 0 {
        Some(r.word()?)
    } else {
        None
    };
    let ip_map = r.word()?;
    let mut plan = Plan {
        noexcept: flags & 64 != 0,
        ..Plan::default()
    };
    if ip_map == 0 && unwind.is_none() && tries.is_none() {
        return Ok(plan);
    }
    let Some(state) = module.state(function, pc, ip_map, flags & 2 != 0)? else {
        return Ok(plan);
    };
    let (count, states) = module.cleanups(unwind.ok_or(BAD)?, state, &mut plan)?;
    if let Some(map) = tries {
        let mut r = module.reader(map)?;
        for _ in 0..r.count(MAX_STATES)? {
            let low = r.count(MAX_STATES)?;
            let high = r.count(MAX_STATES)?;
            let catch_high = r.count(MAX_STATES)?;
            let handlers = r.word()?;
            if high < low || catch_high <= high || catch_high >= count {
                return Err(BAD.into());
            }
            if (low..=high).contains(&state) {
                let n = states.partition_point(|&s| s > low);
                module.handlers(handlers, function, n, &mut plan)?;
            }
        }
    }
    Ok(plan)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variable_width_and_truncated_integers() {
        for (value, encoded) in [
            (127, &[0xfe][..]),
            (128, &[1, 2]),
            (1 << 14, &[3, 0, 2]),
            (1 << 21, &[7, 0, 0, 2]),
            (u32::MAX, &[15, 255, 255, 255, 255]),
        ] {
            let mut r = Reader(encoded);
            assert_eq!(r.var(), Ok(value));
            assert!(r.0.is_empty());
            assert!(Reader(&encoded[..encoded.len() - 1]).var().is_err());
        }
    }

    fn fixture() -> Image {
        let mut img = Image::parse(&crate::tests::pe(&[0xc3])).unwrap();
        fill(&mut img, 0);
        img
    }

    fn main(img: &Image) -> std::ops::Range<u64> {
        img.base..img.gs
    }

    fn fill(img: &mut Image, start: usize) {
        let mut put = |addr: usize, bytes: &[u8]| {
            img.mem[start + addr..start + addr + bytes.len()].copy_from_slice(bytes);
        };
        put(
            0x1500,
            &[0x3c, 2, 0, 0x16, 0, 0, 0x40, 0x16, 0, 0, 0x80, 0x16, 0, 0],
        );
        // Object, outer try, pointer, inner try, funclet, two catch states.
        put(
            0x1600,
            &[
                14, 10, 0, 0x11, 0, 0, 32, 48, 12, 0x10, 0x11, 0, 0, 80, 48, 14, 0x20, 0x11, 0, 0,
                104, 112,
            ],
        );
        put(
            0x1640,
            &[4, 6, 8, 10, 0xc0, 0x16, 0, 0, 2, 10, 12, 0, 0x17, 0, 0],
        );
        put(0x1680, &[8, 0, 0, 16, 10, 24, 6, 40, 0]);
        put(
            0x16c0,
            &[2, 0x17, 16, 0x20, 0x17, 0, 0, 64, 0x40, 0x11, 0, 0, 0xc0],
        );
        put(
            0x1700,
            &[
                2, 0x28, 0x50, 0x11, 0, 0, 0x70, 0x11, 0, 0, 0x80, 0x11, 0, 0,
            ],
        );
        put(0x1730, b".?AVTest@@\0");
    }

    #[test]
    fn nested_try_scopes_and_cleanup_order() {
        let img = fixture();
        let b = img.base;
        let at = |pc| parse(&img, main(&img), 0x1000, pc, 0x1500).unwrap();
        assert!(at(0x1007).catches.is_empty());
        let p = at(0x1008);
        assert!(!p.noexcept);
        assert_eq!(
            p.cleanups,
            [
                Cleanup {
                    callback: b + 0x1120,
                    kind: CleanupKind::Funclet
                },
                Cleanup {
                    callback: b + 0x1110,
                    kind: CleanupKind::Pointer(40)
                },
                Cleanup {
                    callback: b + 0x1100,
                    kind: CleanupKind::Object(16)
                },
            ]
        );
        assert_eq!(p.catches.len(), 2);
        assert_eq!(
            p.catches[0],
            Catch {
                type_desc: b + 0x1720,
                adjectives: 8,
                object: 32,
                callback: b + 0x1140,
                continuations: [b + 0x1060, 0],
                cleanup_count: 1,
            }
        );
        assert_eq!(p.catches[1].cleanup_count, 2);
        assert_eq!(p.catches[1].type_desc, 0);
        assert_eq!(p.catches[1].continuations, [b + 0x1170, b + 0x1180]);
        let outer = at(0x1014);
        assert_eq!(outer.catches.len(), 1);
        assert_eq!(outer.catches[0].cleanup_count, 1);
        assert_eq!(outer.cleanups, p.cleanups[1..]);
        assert!(at(0x1028).cleanups.is_empty());
    }

    #[test]
    fn separated_code_selects_matching_map() {
        let mut img = fixture();
        img.mem[0x1500] |= 0x42;
        img.mem[0x150a] = 0xa0;
        img.mem[0x16a0..0x16b1].copy_from_slice(&[
            4, 0x10, 0x10, 0, 0, 0, 0, 0, 0, 0, 0x10, 0, 0, 0x80, 0x16, 0, 0,
        ]);
        let p = parse(&img, main(&img), 0x1000, 0x1008, 0x1500).unwrap();
        assert!(p.noexcept);
        assert_eq!(p.catches.len(), 2);
        assert!(parse(&img, main(&img), 0x1001, 0x1008, 0x1500).is_err());
    }

    #[test]
    fn dll_relative_addresses_and_nonconsecutive_unwind_states() {
        let mut img = fixture();
        let base = 0x2000_0000;
        let mut file = crate::tests::pe(&[0xc3]);
        file[0x97] |= 0x20;
        file[0x98 + 70] |= 0x40;
        let module = crate::pe::dll::Module::install(&mut img, &file, base, 1).unwrap();
        let start = img.offset(base, 1).unwrap();
        let end = base + module.size as u64;
        // The headers and the code live in regions with different protections.
        assert!(img.windows.iter().filter(|w| w.start >= base).count() > 1);
        img.protect_pages(base, end, 4);
        fill(&mut img, start);
        img.exec.push(base + 0x1000..base + 0x1200);
        // State 3 skips the pointer cleanup in state 2 and links to state 1.
        img.mem[start + 0x160e] = (7 << 2) << 1;
        let p = parse(&img, base..end, 0x1000, 0x1008, 0x1500).unwrap();
        assert_eq!(p.cleanups.len(), 2);
        assert_eq!(p.cleanups[1].callback, base + 0x1100);
        assert_eq!(p.catches[1].cleanup_count, 1);
        assert_eq!(p.catches[0].type_desc, base + 0x1720);
        assert_eq!(p.catches[0].continuations, [base + 0x1060, 0]);
    }

    #[test]
    fn malformed_tables_and_non_executable_callbacks_are_rejected() {
        let mut img = fixture();
        let check = |img: &Image| parse(img, main(img), 0x1000, 0x1008, 0x1500);
        for (at, bad) in [
            (0x1500, 0x39), // Catch frame requires a parent frame.
            (0x1503, 0x20), // Out-of-module unwind table.
            (0x160f, 6),    // Zero back-link.
            (0x160f, 22),   // Back-link into the middle of a record.
            (0x1643, 14),   // Catch outside the unwind map.
            (0x1684, 16),   // Invalid state.
            (0x16c1, 0x37), // Reserved continuation count.
            (0x16c9, 0x16), // Catch in non-executable memory.
            (0x1707, 0x16), // Continuation in non-executable memory.
        ] {
            let saved = std::mem::replace(&mut img.mem[at], bad);
            assert!(check(&img).is_err(), "bad field at {at:#x}");
            img.mem[at] = saved;
        }
        assert!(parse(&img, main(&img), 0x1000, 0x1008, 0x1fff).is_err());
        assert!(parse(&img, main(&img), 0x1000, 0xfff, 0x1500).is_err());
        assert!(parse(&img, u64::MAX - 1..u64::MAX, 0x1000, 0x1008, 0x1500).is_err());
    }
}
