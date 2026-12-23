use super::*;

const CHILDREN: u32 = 1;
const DEFAULT: u32 = 16;
const IGNORE_NONE: u32 = 32;
const MAX_BYTES: usize = 65536;
const SET_STRING: u32 = 9;
const NOTIFY_COMPOSITION: u32 = 0x15;
const COMPLETE: u32 = 1;
const CANCEL: u32 = 4;
const WM_IME_STARTCOMPOSITION: u64 = 0x10d;
const WM_IME_ENDCOMPOSITION: u64 = 0x10e;
const WM_IME_COMPOSITION: u64 = 0x10f;
const WM_IME_SETCONTEXT: u64 = 0x281;

#[derive(Default)]
struct Context {
    teb: u64,
    default: bool,
    view: u64,
    locks: [u32; 3],
    text: Vec<u8>,
    result: Vec<u8>,
    form: Option<[u8; 28]>,
    candidates: [Option<[u8; 32]>; 4],
}

#[derive(Default)]
pub(super) struct Contexts {
    next: u32,
    spare: Vec<u64>,
    items: BTreeMap<u64, Context>,
}

impl Contexts {
    fn create(&mut self, teb: u64, default: bool) -> u64 {
        if self.items.len() >= MAX_WINDOWS || self.next >= 0x00ff_ffff {
            return 0;
        }
        self.next += 1;
        let handle = u64::from(0x4900_0000 | self.next);
        self.items.insert(
            handle,
            Context {
                teb,
                default,
                ..Context::default()
            },
        );
        handle
    }

    pub(super) fn default_for(&mut self, img: &Image) -> u64 {
        for (&id, ctx) in &self.items {
            if ctx.default && ctx.teb == img.teb {
                return id;
            }
        }
        self.create(img.teb, true)
    }
}

fn copy(img: &mut Image, dst: u64, bytes: &[u8]) -> Result<u64> {
    let Ok(p) = img.writable(dst, bytes.len()) else {
        return bad(img, 998);
    };
    img.mem[p..p + bytes.len()].copy_from_slice(bytes);
    Ok(1)
}

impl Context {
    fn composition(&self, img: &mut Image, kind: u32, dst: u64, cap: u32) -> Result<u64> {
        let data = match kind {
            8 | 16 | 32 => &self.text,
            0x800 | 0x1000 => &self.result,
            0x80 => return Ok((self.text.len() / 2) as u64),
            1 | 2 | 4 | 0x100 | 0x200 | 0x400 => return Ok(0),
            _ => return bad(img, 87),
        };
        if data.is_empty() {
            return Ok(0);
        }
        let units = data.len() / 2;
        let len = match kind {
            16 => units,
            32 | 0x1000 => 8,
            _ => data.len(),
        };
        if cap == 0 {
            return Ok(len as u64);
        }
        let n = len.min(cap as usize);
        let Ok(p) = img.writable(dst, n) else {
            return bad(img, 998);
        };
        let out = &mut img.mem[p..p + n];
        match kind {
            16 => out.fill(0),
            32 | 0x1000 => out.copy_from_slice(&((units as u64) << 32).to_le_bytes()[..n]),
            _ => out.copy_from_slice(&data[..n]),
        }
        Ok(n as u64)
    }

    fn changed(&self, hwnd: u64, started: bool, batch: &mut Vec<[u64; 4]>) {
        if started == self.text.is_empty() {
            let msg = if started {
                WM_IME_ENDCOMPOSITION
            } else {
                WM_IME_STARTCOMPOSITION
            };
            batch.push([hwnd, msg, 0, 0]);
        }
        let first = self
            .text
            .first_chunk()
            .copied()
            .map_or(0, u16::from_le_bytes);
        batch.push([hwnd, WM_IME_COMPOSITION, u64::from(first), 0x1b8]);
    }

    fn finish(&mut self, hwnd: Option<u64>, complete: bool, batch: &mut Vec<[u64; 4]>) {
        if self.text.is_empty() {
            return;
        }
        if complete {
            self.result = std::mem::take(&mut self.text);
            if let Some(hwnd) = hwnd {
                let first = u16::from_le_bytes(self.result[..2].try_into().unwrap());
                batch.push([hwnd, WM_IME_COMPOSITION, u64::from(first), 0x1800]);
            }
        } else {
            self.text.clear();
        }
        if let Some(hwnd) = hwnd {
            batch.push([hwnd, WM_IME_ENDCOMPOSITION, 0, 0]);
        }
    }

    fn set_text(&mut self, img: &mut Image, cpu: &Cpu) -> Result<u64> {
        if cpu.gpr[2] as u32 != SET_STRING
            || (stack(img, cpu, 5)? != 0 && stack(img, cpu, 6)? as u32 != 0)
        {
            return bad(img, 50);
        }
        let src = cpu.gpr[8];
        let mut len = if src == 0 {
            0
        } else {
            cpu.gpr[9] as u32 as usize
        };
        if len > MAX_BYTES || !len.is_multiple_of(2) {
            return bad(img, 87);
        }
        if len > 0 {
            let Ok(p) = img.offset(src, len) else {
                return bad(img, 998);
            };
            if img.mem[p + len - 2..p + len] == [0, 0] {
                len -= 2;
            }
            self.text = img.mem[p..p + len].to_vec();
        } else {
            self.text.clear();
        }
        self.result.clear();
        Ok(1)
    }
}

impl Windows {
    pub(in crate::win) fn exit_ime(&mut self, teb: u64) {
        self.thread_dpi.remove(&teb);
        self.get_message_hooks.remove(&teb);
        let count = self.ime.items.len();
        self.ime.items.retain(|_, ctx| {
            if ctx.teb == teb && ctx.view != 0 {
                self.ime.spare.push(ctx.view)
            }
            ctx.teb != teb
        });
        if count == self.ime.items.len() {
            return;
        }
        for w in self.items.values_mut() {
            if !self.ime.items.contains_key(&w.imc) {
                w.imc = 0;
            }
        }
    }

    pub(super) fn child_of(&self, mut hwnd: u64, root: u64) -> bool {
        for _ in 0..self.items.len() {
            let Some(w) = self.items.get(&hwnd) else {
                break;
            };
            if w.style & WS_CHILD == 0 {
                break;
            }
            hwnd = w.parent;
            if hwnd == root {
                return true;
            }
        }
        false
    }

    fn associate(
        &mut self,
        img: &mut Image,
        hwnd: u64,
        mut id: u64,
        flags: Option<u32>,
    ) -> Result<u64> {
        let Some(item) = self.items.get(&hwnd) else {
            return bad(img, 1400);
        };
        if item.tid != img.tid {
            return bad(img, 5);
        }
        let old = item.imc;
        match flags.unwrap_or(0) {
            DEFAULT => {
                id = self.ime.default_for(img);
                if id == 0 {
                    return bad(img, 8);
                }
            }
            0 | CHILDREN | IGNORE_NONE => (),
            _ => return bad(img, 87),
        }
        if id != 0
            && !self
                .ime
                .items
                .get(&id)
                .is_some_and(|ctx| ctx.teb == img.teb)
        {
            return bad(img, 6);
        }
        let focus = self.focus;
        let focused = self.items.get(&focus).map(|w| w.imc);
        if flags == Some(CHILDREN) {
            let children: Vec<_> = self
                .items
                .iter()
                .filter_map(|(&child, w)| {
                    (w.tid == img.tid && self.child_of(child, hwnd)).then_some(child)
                })
                .collect();
            for child in children {
                self.items.get_mut(&child).unwrap().imc = id;
            }
        } else if old != 0 || flags != Some(IGNORE_NONE) {
            self.items.get_mut(&hwnd).unwrap().imc = id;
        }
        if focused != self.items.get(&focus).map(|w| w.imc) {
            self.notify(vec![
                [focus, WM_IME_SETCONTEXT, 0, 0xc000000f],
                [focus, WM_IME_SETCONTEXT, 1, 0xc000000f],
            ]);
        }
        Ok(if flags.is_some() { 1 } else { old })
    }

    pub(in crate::win) fn imm(
        &mut self,
        op: &str,
        cpu: &Cpu,
        img: &mut Image,
    ) -> Result<Option<u64>> {
        let (a, b, c, d) = (cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]);
        Ok(Some(match op {
            "ImmGetContext" => match self.items.get(&a) {
                Some(w) => w.imc,
                None => bad(img, 1400)?,
            },
            // Window lookups borrow the HIMC and never take ownership.
            "ImmReleaseContext" => 1,
            "ImmCreateContext" => match self.ime.create(img.teb, false) {
                0 => bad(img, 8)?,
                id => id,
            },
            "ImmAssociateContext" | "ImmAssociateContextEx" => {
                self.associate(img, a, b, op.ends_with("Ex").then_some(c as u32))?
            }
            "ImmGetIMEFileNameA" | "ImmGetIMEFileNameW" | "ImmIsIME" | "ImmGetDefaultIMEWnd" => 0,
            "ImmDestroyContext"
            | "ImmNotifyIME"
            | "ImmGetCompositionStringW"
            | "ImmSetCompositionStringW"
            | "ImmGetConversionStatus"
            | "ImmSetCompositionWindow"
            | "ImmGetCompositionWindow"
            | "ImmGetCandidateWindow"
            | "ImmSetCandidateWindow"
            | "ImmGetCandidateListW"
            | "ImmGetOpenStatus" => {
                let Some(ctx) = self.ime.items.get_mut(&a) else {
                    return bad(img, if a == 0 && op == "ImmNotifyIME" { 0 } else { 6 }).map(Some);
                };
                if ctx.teb != img.teb {
                    return bad(img, 5).map(Some);
                }
                match op {
                    "ImmDestroyContext" => {
                        if ctx.default
                            || ctx.locks != [0; 3]
                            || self.items.values().any(|w| w.imc == a)
                        {
                            bad(img, 170)?
                        } else {
                            if ctx.view != 0 {
                                self.ime.spare.push(ctx.view)
                            }
                            self.ime.items.remove(&a);
                            1
                        }
                    }
                    "ImmGetCandidateListW" | "ImmGetOpenStatus" => 0,
                    "ImmGetConversionStatus" => {
                        if [b, c]
                            .into_iter()
                            .any(|ptr| ptr != 0 && img.writable(ptr, 4).is_err())
                        {
                            bad(img, 998)?
                        } else {
                            for ptr in [b, c] {
                                if ptr != 0 {
                                    write32(img, ptr, 0)?;
                                }
                            }
                            1
                        }
                    }
                    "ImmSetCompositionWindow" => {
                        let Ok(p) = img.offset(b, 28) else {
                            return bad(img, 998).map(Some);
                        };
                        ctx.form = Some(img.mem[p..p + 28].try_into().unwrap());
                        1
                    }
                    "ImmGetCompositionWindow" => match &ctx.form {
                        Some(form) => copy(img, b, form)?,
                        None => 0,
                    },
                    "ImmSetCandidateWindow" => {
                        let Ok(p) = img.offset(b, 32) else {
                            return bad(img, 998).map(Some);
                        };
                        let index = read32(img, b)? as usize;
                        let Some(form) = ctx.candidates.get_mut(index) else {
                            return bad(img, 87).map(Some);
                        };
                        *form = Some(img.mem[p..p + 32].try_into().unwrap());
                        1
                    }
                    "ImmGetCandidateWindow" => match ctx.candidates.get(b as u32 as usize) {
                        Some(Some(form)) => copy(img, c, form)?,
                        Some(None) => 0,
                        None => bad(img, 87)?,
                    },
                    "ImmGetCompositionStringW" => ctx.composition(img, b as u32, c, d as u32)?,
                    "ImmNotifyIME" | "ImmSetCompositionStringW" => {
                        let focus = self.focus;
                        let active = self.items.get(&focus).is_some_and(|w| w.imc == a);
                        let mut batch = Vec::new();
                        if op == "ImmSetCompositionStringW" {
                            let started = !ctx.text.is_empty();
                            if ctx.set_text(img, cpu)? == 0 {
                                return Ok(Some(0));
                            }
                            if active {
                                ctx.changed(focus, started, &mut batch);
                            }
                        } else {
                            if b as u32 != NOTIFY_COMPOSITION
                                || !matches!(c as u32, COMPLETE | CANCEL)
                            {
                                return bad(img, 50).map(Some);
                            }
                            ctx.finish(active.then_some(focus), c as u32 == COMPLETE, &mut batch);
                        }
                        self.notify(batch);
                        1
                    }
                    _ => unreachable!(),
                }
            }
            _ => return Ok(None),
        }))
    }
}

// INPUTCONTEXT (x64), CANDIDATEINFO and COMPOSITIONSTRING occupy disjoint
// regions of one reusable guest block. Handles are never interpreted as host pointers.
const CANDIDATE: u64 = 352;
const COMPOSITION: u64 = 512;
const VIEW_SIZE: usize = COMPOSITION as usize + 100 + 2 * MAX_BYTES;

impl System {
    pub(in crate::win) fn lock_ime(
        &mut self,
        op: &str,
        handle: u64,
        img: &mut Image,
    ) -> Result<u64> {
        let unlock = op.starts_with("ImmUnlock");
        let views = &mut self.windows.ime;
        if op.ends_with("IMCC") {
            let Some(ctx) = views.items.values_mut().find(|ctx| {
                ctx.teb == img.teb
                    && ctx.view != 0
                    && matches!(handle.wrapping_sub(ctx.view), CANDIDATE | COMPOSITION)
            }) else {
                return bad(img, 6);
            };
            let slot = if handle == ctx.view + CANDIDATE { 1 } else { 2 };
            let n = &mut ctx.locks[slot];
            if unlock {
                *n = n.saturating_sub(1);
                return Ok((*n != 0) as u64);
            }
            *n = n.saturating_add(1);
            return Ok(handle);
        }
        let Some(ctx) = views.items.get_mut(&handle) else {
            return bad(img, 6);
        };
        if ctx.teb != img.teb {
            return bad(img, 5);
        }
        if unlock {
            ctx.locks[0] = ctx.locks[0].saturating_sub(1);
            return Ok(1);
        }
        if ctx.view == 0 {
            let view = if let Some(addr) = views.spare.pop() {
                let pos = img.writable(addr, VIEW_SIZE)?;
                img.mem[pos..pos + VIEW_SIZE].fill(0);
                addr
            } else {
                self.alloc(img, VIEW_SIZE as u64)?
            };
            self.windows.ime.items.get_mut(&handle).unwrap().view = view;
        }
        let ctx = self.windows.ime.items.get_mut(&handle).unwrap();
        let view = ctx.view;
        if ctx.locks == [0; 3] {
            let at = img.writable(view, VIEW_SIZE)?;
            img.mem[at..at + COMPOSITION as usize + 100].fill(0);
            let hwnd = self
                .windows
                .items
                .iter()
                .find(|(_, w)| w.imc == handle)
                .map_or(0, |(&h, _)| h);
            img.put64(view, hwnd)?;
            if let Some(form) = &ctx.form {
                copy(img, view + 128, form)?;
            }
            for (n, form) in ctx.candidates.iter().enumerate() {
                if let Some(form) = form {
                    copy(img, view + 156 + 32 * n as u64, form)?;
                }
            }
            img.put64(view + 288, view + COMPOSITION)?;
            img.put64(view + 296, view + CANDIDATE)?;
            write32(img, view + CANDIDATE, 144)?;
            let p = view + COMPOSITION;
            let mut offset = 100;
            for (field, data) in [(44, &ctx.text), (84, &ctx.result)] {
                if !data.is_empty() {
                    write32(img, p + field, (data.len() / 2) as u32)?;
                    write32(img, p + field + 4, offset)?;
                    copy(img, p + u64::from(offset), data)?;
                    offset += data.len() as u32;
                }
            }
            write32(img, p, offset)?;
            write32(img, p + 52, (ctx.text.len() / 2) as u32)?;
        }
        ctx.locks[0] = ctx.locks[0].saturating_add(1);
        Ok(view)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contexts_are_local_and_teb_reuse_cannot_revive_them() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let teb = img.teb;
        let id = sys.windows.ime.default_for(&img);
        assert_ne!(id, 0);
        assert_eq!(sys.windows.ime.default_for(&img), id);
        let other = sys.windows.ime.create(teb + 0x1000, false);
        let mut cpu = Cpu::default();
        cpu.gpr[1] = other;
        assert_eq!(
            sys.windows.imm("ImmGetConversionStatus", &cpu, &mut img),
            Ok(Some(0))
        );
        assert_eq!(read32(&img, teb + 0x68), Ok(5));
        sys.exit_tls(teb);
        sys.enter_tls(teb);
        assert_ne!(sys.windows.ime.default_for(&img), id);
        assert!(sys.windows.ime.items.contains_key(&other));
        cpu.gpr[1] = id;
        assert_eq!(sys.windows.imm("ImmNotifyIME", &cpu, &mut img), Ok(Some(0)));
        assert_eq!(read32(&img, teb + 0x68), Ok(6));
        assert_eq!(
            sys.windows.imm("ImmNotImplemented", &cpu, &mut img),
            Ok(None)
        );
    }

    #[test]
    fn buffers_are_bounded_and_failed_updates_preserve_composition() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut windows = Windows::default();
        let id = windows.ime.default_for(&img);
        let src = img.stack - 128;
        let dst = src + 32;
        let mut cpu = Cpu::default();
        cpu.gpr[1] = id;
        cpu.gpr[2] = SET_STRING as u64;
        cpu.gpr[4] = img.stack;
        cpu.gpr[8] = src;
        cpu.gpr[9] = 4;
        img.put64(img.stack + 40, 0).unwrap();
        img.put64(src, 0xde80_d83d).unwrap();
        assert_eq!(
            windows.imm("ImmSetCompositionStringW", &cpu, &mut img),
            Ok(Some(1))
        );
        for (addr, len, err) in [
            (u64::MAX, 4, 998),
            (src, MAX_BYTES as u64 + 2, 87),
            (src, 1, 87),
        ] {
            cpu.gpr[8] = addr;
            cpu.gpr[9] = len;
            assert_eq!(
                windows.imm("ImmSetCompositionStringW", &cpu, &mut img),
                Ok(Some(0))
            );
            assert_eq!(read32(&img, img.teb + 0x68), Ok(err));
        }
        let ctx = &windows.ime.items[&id];
        img.put64(dst, u64::MAX).unwrap();
        assert_eq!(ctx.composition(&mut img, 8, dst, 8), Ok(4));
        assert_eq!(img.read64(dst), Ok(0xffff_ffff_de80_d83d));
        assert_eq!(ctx.composition(&mut img, 16, dst, 8), Ok(2));
        assert_eq!(img.read64(dst), Ok(0xffff_ffff_de80_0000));
        cpu.gpr[2] = dst;
        cpu.gpr[8] = img.base;
        assert_eq!(
            windows.imm("ImmGetConversionStatus", &cpu, &mut img),
            Ok(Some(0))
        );
        assert_eq!(img.read64(dst), Ok(0xffff_ffff_de80_0000));
        assert_eq!(read32(&img, img.teb + 0x68), Ok(998));
    }

    #[test]
    fn context_limit_and_live_handles() {
        let mut pool = Contexts::default();
        for _ in 0..MAX_WINDOWS {
            assert_ne!(pool.create(1, false), 0);
        }
        assert_eq!(pool.create(1, false), 0);
        let (expired, _) = pool.items.pop_first().unwrap();
        let new = pool.create(1, false);
        assert_ne!(new, expired);
        assert_ne!(new, 0);
    }
}
