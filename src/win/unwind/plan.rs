//! Stack captures without the dispatcher. The first walk through a return
//! address compiles its unwind records into a few offsets. Later walks need
//! only guest memory, so any thread can make them while the others run.
use super::*;
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicUsize, Ordering::Relaxed},
};

const FRAMES: usize = 128;
const SAVES: usize = 8;
// Every offset is a multiple of 8 below this limit.
const LIMIT: u64 = 1 << 28;

/// What the unwind records of one address do to a frame. Offsets start at
/// the stack pointer, or at the frame base for a function that has one.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Plan {
    pc: u64,
    // The bytes that must be on the stack above each origin.
    span: [u32; 2],
    // The frame base cannot be below this offset from the stack pointer.
    lift: u32,
    ret: u32,
    saves: [u32; SAVES],
    count: u8,
    frame: u8,
    back: u8,
    // Without it the address is code, but only the dispatcher can go on.
    walk: bool,
}

/// A position in the frame. The second origin is the frame base.
#[derive(Clone, Copy, PartialEq)]
struct Place {
    framed: bool,
    offset: u64,
}

impl Place {
    fn add(self, bytes: u64) -> Option<Self> {
        let offset = self.offset.checked_add(bytes).filter(|&n| n < LIMIT)?;
        Some(Self { offset, ..self })
    }
}

impl Plan {
    fn load(&mut self, from: Place) -> Option<u32> {
        if !from.offset.is_multiple_of(8) {
            return None;
        }
        let span = &mut self.span[usize::from(from.framed)];
        *span = (*span).max(from.offset as u32 + 8);
        Some((from.offset as u32 / 8) << 5 | u32::from(from.framed) << 4)
    }

    fn save(&mut self, register: usize, from: Place) -> Option<()> {
        let from = self.load(from)?;
        *self.saves.get_mut(usize::from(self.count))? = from | register as u32;
        self.count += 1;
        Some(())
    }

    fn saved(&self, register: usize) -> bool {
        self.saves[..usize::from(self.count)]
            .iter()
            .any(|s| (s & 15) as usize == register)
    }

    /// The same steps as `Stack::walk` without its details. Any record that
    /// walk rejects, or whose result depends on more than the frame, fails.
    fn compile(module: &Module<'_>, pc: u64, mut record: u64) -> Option<Self> {
        let mut plan = Self {
            pc,
            walk: true,
            ..Self::default()
        };
        let mut sp = Place {
            framed: false,
            offset: 0,
        };
        let mut chained = false;
        for _ in 0..32 {
            let entry = module.constant(record, FUNCTION_SIZE)?;
            let rva = word(&entry[8..]);
            let info = module.base.checked_add(u64::from(rva & !1))?;
            if rva & 1 != 0 {
                record = info;
                continue;
            }
            let header = module.constant(info, 4)?;
            let (version, flags) = (header[0] & 7, header[0] >> 3);
            if !matches!(version, 1 | 2) || flags > 4 {
                return None;
            }
            let count = header[2] as usize;
            let frame = header[3] & 15;
            let fixed = if frame == 0 {
                sp
            } else {
                // Walk reads the register again here.
                let back = header[3] & 0xf0;
                if frame == 4
                    || plan.saved(frame.into())
                    || plan.frame != 0 && (plan.frame, plan.back) != (frame, back)
                {
                    return None;
                }
                (plan.frame, plan.back) = (frame, back);
                Place {
                    framed: true,
                    offset: 0,
                }
            };
            let codes = module.constant(info + 4, 2 * count)?;
            let progress = if chained {
                u64::MAX
            } else {
                pc.wrapping_sub(module.base)
                    .wrapping_sub(u64::from(word(entry)))
            };
            let mut pos = 0;
            while pos < codes.len() {
                let end = codes[pos];
                let op = codes[pos + 1] & 15;
                let arg = (codes[pos + 1] >> 4) as usize;
                pos += 2;
                let extra = match (op, arg) {
                    (1, 0) | (4 | 8, _) => 2,
                    (1, 1) | (5 | 9, _) => 4,
                    (6, _) if version == 2 => 2,
                    (1, _) => return None,
                    _ => 0,
                };
                let bytes = codes.get(pos..pos + extra)?;
                pos += extra;
                if u64::from(end) > progress {
                    continue;
                }
                let displacement = match extra {
                    2 => u64::from(u16::from_le_bytes(bytes.try_into().ok()?)) * 8,
                    4 => u64::from(word(bytes)),
                    _ => 0,
                };
                match op {
                    0 if arg != 4 => {
                        plan.save(arg, sp)?;
                        sp = sp.add(8)?;
                    }
                    1 => sp = sp.add(displacement)?,
                    2 => sp = sp.add(8 * (arg + 1) as u64)?,
                    3 if frame != 0 => {
                        if !sp.framed {
                            plan.lift = sp.offset as u32;
                        } else if sp.offset != 0 {
                            return None;
                        }
                        sp = fixed;
                    }
                    4 | 5 if arg != 4 => {
                        let from = fixed.add(displacement)?;
                        // A load from the frame base before it becomes the
                        // stack pointer is covered by the final `lift`.
                        if from.framed == sp.framed && from.offset < sp.offset
                            || sp.framed && !from.framed
                        {
                            return None;
                        }
                        plan.save(arg, from)?;
                    }
                    6 if version == 2 => (),
                    8 | 9 => (),
                    _ => return None,
                }
            }
            if flags != 4 {
                if plan.frame != 0 && !sp.framed {
                    if plan.span[1] != 0 {
                        return None;
                    }
                    plan.frame = 0;
                }
                plan.ret = plan.load(sp)?;
                return Some(plan);
            }
            record = info + 4 + 2 * count.next_multiple_of(2) as u64;
            chained = true;
        }
        None
    }
}

/// A loaded image. Its read-only pages change only with a new layout.
struct Module<'a> {
    image: &'a Image,
    base: u64,
    end: u64,
}

impl Module<'_> {
    fn constant(&self, address: u64, len: usize) -> Option<&[u8]> {
        if address < self.base || address.checked_add(len as u64)? > self.end {
            return None;
        }
        let pages = self.image.mem.page_span(address as usize, len);
        if !pages.iter().all(|&p| matches!(p, 2 | 0x20)) {
            return None;
        }
        data(self.image, address, len)
    }
}

/// Plans are only added. Readers never wait, and a change of layout or size
/// starts another table that each thread takes before it runs again.
#[derive(Default)]
pub(crate) struct Plans {
    layout: u64,
    len: AtomicUsize,
    slots: Box<[OnceLock<Plan>]>,
}

impl Plans {
    const FIRST: usize = 1024;
    const LAST: usize = 32768;
    const PROBES: usize = 8;

    fn new(layout: u64, slots: usize) -> Self {
        Self {
            layout,
            len: AtomicUsize::new(0),
            slots: (0..slots).map(|_| OnceLock::new()).collect(),
        }
    }

    #[inline]
    fn probe(&self, pc: u64) -> impl Iterator<Item = &OnceLock<Plan>> {
        let mask = self.slots.len().wrapping_sub(1);
        let first = (pc.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 40) as usize;
        let probes = Self::PROBES.min(self.slots.len());
        (0..probes).map(move |i| &self.slots[(first + i) & mask])
    }

    #[inline]
    fn get(&self, pc: u64) -> Option<&Plan> {
        for slot in self.probe(pc) {
            let plan = slot.get()?;
            if plan.pc == pc {
                return Some(plan);
            }
        }
        None
    }

    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.len.load(Relaxed) == 0
    }

    #[cfg(test)]
    pub(super) fn knows(&self, pc: u64) -> bool {
        self.get(pc).is_some()
    }

    fn add(&self, plan: Plan) -> bool {
        if self.len.load(Relaxed) >= self.slots.len() / 2 {
            return false;
        }
        let added = self.probe(plan.pc).any(|slot| slot.set(plan).is_ok());
        self.len.fetch_add(usize::from(added), Relaxed);
        added
    }

    fn grown(&self) -> Self {
        let mut slots = self.slots.len() * 2;
        while (Self::FIRST..=Self::LAST).contains(&slots) {
            let next = Self::new(self.layout, slots);
            if self
                .slots
                .iter()
                .filter_map(OnceLock::get)
                .all(|p| next.add(*p))
            {
                return next;
            }
            slots *= 2;
        }
        Self::new(self.layout, Self::FIRST)
    }

    /// `RtlCaptureStackBackTrace` for the running thread, or nothing if the
    /// dispatcher has to do it. Nothing is written in that case.
    pub(crate) fn capture(&self, cpu: &Cpu, teb: u64) -> Option<u64> {
        let skip = cpu.gpr[1] as u32 as usize;
        let count = cpu.gpr[2] as u32 as usize;
        if count == 0 || count > FRAMES || skip > FRAMES {
            return None;
        }
        let out = cpu.fast.write(cpu.gpr[8], count * 8)?;
        let hash = match cpu.gpr[9] {
            0 => None,
            address => Some(cpu.fast.write(address, 4)?),
        };
        let bounds = cpu.fast.read(teb.checked_add(8)?, 16)?;
        let [top, low] = unsafe { bounds.cast::<[u64; 2]>().read_unaligned() };
        let start = cpu.gpr[4];
        if !(low..top).contains(&start) || !start.is_multiple_of(8) {
            return None;
        }
        let mut stack = View {
            cpu,
            start,
            top,
            checked: start,
            data: cpu.fast.read(start, 8)?,
        };
        stack.reach(start.checked_add(8)?)?;
        let mut pc = unsafe { stack.word(start) };
        let mut sp = start + 8;
        let mut regs = cpu.gpr;
        let mut found = [std::mem::MaybeUninit::<u64>::uninit(); FRAMES];
        let mut captured = 0;
        let mut sum = 0u32;
        for depth in 0..skip + count {
            if pc == crate::pe::RETURN || pc == 0 {
                break;
            }
            let plan = self.get(pc)?;
            if depth >= skip {
                found[captured].write(pc);
                sum = sum.wrapping_add(pc as u32);
                captured += 1;
                if captured == count {
                    break;
                }
            }
            if !plan.walk {
                return None;
            }
            let mut origins = [sp, 0];
            stack.reach(sp.checked_add(plan.span[0].into())?)?;
            if plan.frame != 0 {
                let base = regs[usize::from(plan.frame)].checked_sub(plan.back.into())?;
                if !base.is_multiple_of(8) || base < sp + u64::from(plan.lift) {
                    return None;
                }
                stack.reach(base.checked_add(plan.span[1].into())?)?;
                origins[1] = base;
            }
            // The spans cover every place of this plan.
            let place = |at: u32| origins[(at >> 4 & 1) as usize] + u64::from(at >> 5) * 8;
            for &save in &plan.saves[..usize::from(plan.count)] {
                regs[(save & 15) as usize] = unsafe { stack.word(place(save)) };
            }
            let ret = place(plan.ret);
            pc = unsafe { stack.word(ret) };
            sp = ret + 8;
        }
        unsafe {
            out.copy_from_nonoverlapping(found.as_ptr().cast(), captured * 8);
            if let Some(hash) = hash {
                hash.cast::<u32>().write_unaligned(sum);
            }
        }
        Some(captured as u64)
    }
}

/// The readable part of this thread's stack, checked page by page.
struct View<'a> {
    cpu: &'a Cpu,
    start: u64,
    top: u64,
    checked: u64,
    data: *const u8,
}

impl View<'_> {
    #[inline]
    fn reach(&mut self, end: u64) -> Option<()> {
        if end > self.checked {
            if end > self.top {
                return None;
            }
            let end = end.next_multiple_of(4096).min(self.top);
            self.cpu
                .fast
                .read(self.checked, (end - self.checked) as usize)?;
            self.checked = end;
        }
        Some(())
    }

    /// The eight bytes at `address` must be between `start` and `checked`.
    #[inline]
    unsafe fn word(&self, address: u64) -> u64 {
        unsafe {
            self.data
                .add((address - self.start) as usize)
                .cast::<u64>()
                .read_unaligned()
        }
    }
}

impl System {
    pub(crate) fn unwind_plans(&mut self, image: &Image) -> &Arc<Plans> {
        let plans = &mut self.unwind.plans;
        if plans.layout != image.layout() || plans.slots.is_empty() {
            *plans = Arc::new(Plans::new(image.layout(), Plans::FIRST));
        }
        plans
    }

    /// Remember an address whose code was just checked.
    pub(super) fn learn_frame(&mut self, image: &Image, pc: u64, function: Option<(u64, u64)>) {
        if self.unwind_plans(image).get(pc).is_some() {
            return;
        }
        let (base, end) = if (image.base..image.gs).contains(&pc) {
            (image.base, image.gs)
        } else if let Some(lib) = self.libraries.at(pc) {
            (lib.module.base, lib.module.base + lib.module.size as u64)
        } else {
            return;
        };
        let module = Module { image, base, end };
        // A registered table may be replaced while other threads run. Only
        // the table of the image itself, read before those, is constant.
        let plan = function
            .filter(|f| f.0 == base)
            .and_then(|(_, record)| {
                module.constant(base, 4096.min((end - base) as usize))?;
                let table = Table::from_image(image, base, end - base)?;
                let len = table.count as usize * FUNCTION_SIZE;
                module.constant(table.records, len)?;
                let inside = (table.records..table.records + len as u64).contains(&record);
                inside.then(|| Plan::compile(&module, pc, record))?
            })
            .unwrap_or(Plan {
                pc,
                ..Plan::default()
            });
        let plans = &mut self.unwind.plans;
        if !plans.add(plan) {
            *plans = Arc::new(plans.grown());
            plans.add(plan);
        }
    }
}
