mod context;
#[cfg(test)]
mod context_tests;
pub(super) mod dbghelp;
mod dispatch;
pub(crate) mod frames;
mod plan;
#[cfg(test)]
mod plan_tests;
use super::*;
use context::{CONTEXT_SIZE, Details, write_registers};
pub(crate) use dispatch::Action;
pub(crate) use plan::Plans;

const SEH: &[u8] = include_bytes!("guest/seh.bin");
const INVALID_PARAMETER: u64 = 0xc000000d;
const FUNCTION_SIZE: usize = 12;

struct Table {
    base: u64,
    end: u64,
    records: u64,
    count: u32,
    capacity: u32,
}

fn word(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes[..4].try_into().unwrap())
}

impl Table {
    fn lookup(&self, image: &Image, pc: u64) -> Option<u64> {
        if !(self.base..self.end).contains(&pc) {
            return None;
        }
        let rva = u32::try_from(pc - self.base).ok()?;
        let len = self.count as usize * FUNCTION_SIZE;
        let p = image.offset(self.records, len).ok()?;
        let records = image.mem[p..p + len].as_chunks::<FUNCTION_SIZE>().0;
        let i = records
            .partition_point(|entry| word(entry) <= rva)
            .checked_sub(1)?;
        (rva < word(&records[i][4..])).then(|| self.records + (i * FUNCTION_SIZE) as u64)
    }

    fn from_image(image: &Image, base: u64, len: u64) -> Option<Self> {
        let header = data(image, base, 64)?;
        let pe = u64::from(word(&header[60..]));
        let directory = pe + 24 + 112 + 3 * 8;
        if directory + 8 > len {
            return None;
        }
        let directory = data(image, base + directory, 8)?;
        let start = u64::from(word(directory));
        let size = word(&directory[4..]);
        if start == 0
            || size == 0
            || start + u64::from(size) > len
            || !size.is_multiple_of(FUNCTION_SIZE as u32)
        {
            return None;
        }
        let count = size / FUNCTION_SIZE as u32;
        Some(Self {
            base,
            end: base + len,
            records: base + start,
            count,
            capacity: count,
        })
    }
}

#[derive(Clone, Copy)]
pub(crate) struct FunctionCallback {
    pub base: u64,
    end: u64,
    pub function: u64,
    pub context: u64,
}

#[derive(Default)]
pub(super) struct Tables {
    seh: u64,
    fixed: BTreeMap<u64, Table>,
    callbacks: BTreeMap<u64, FunctionCallback>,
    growable: BTreeMap<u64, Table>,
    next: u64,
    recent: Recent,
    plans: std::sync::Arc<Plans>,
}

// Programs that record a stack for each allocation or task keep asking about
// the same return addresses. A module can hold 100,000 functions.
#[derive(Default)]
struct Recent(Vec<Known>);

#[derive(Clone, Copy, Default)]
struct Known {
    pc: u64,
    records: u64,
    count: u32,
    entry: u64,
}

impl Recent {
    const SLOTS: usize = 1024;

    // The entry is read again: it must still describe this address.
    fn lookup(&mut self, table: &Table, image: &Image, pc: u64) -> Option<u64> {
        if self.0.is_empty() {
            self.0.resize(Self::SLOTS, Known::default());
        }
        let slot = &mut self.0[(pc ^ (pc >> 10)) as usize & (Self::SLOTS - 1)];
        if (slot.pc, slot.records, slot.count) == (pc, table.records, table.count)
            && let Some(entry) = data(image, slot.entry, FUNCTION_SIZE)
            && let rva = pc.wrapping_sub(table.base)
            && (u64::from(word(entry))..u64::from(word(&entry[4..]))).contains(&rva)
        {
            return Some(slot.entry);
        }
        let entry = table.lookup(image, pc)?;
        *slot = Known {
            pc,
            records: table.records,
            count: table.count,
            entry,
        };
        Some(entry)
    }
}

struct Stack {
    sp: u64,
    top: u64,
    regs: [u64; 16],
}

fn data(image: &Image, address: u64, len: usize) -> Option<&[u8]> {
    let p = image.offset(address, len).ok()?;
    image.mem.get(p..p + len)
}

fn primary_function(img: &Image, base: u64, mut record: u64, limit: u64) -> Option<(u32, u64)> {
    // Only the main record carries the language handler. Stack unwinding still starts at the fragment.
    for depth in 0..32 {
        if depth != 0 && record.checked_add(FUNCTION_SIZE as u64)? > limit {
            return None;
        }
        let entry = data(img, record, FUNCTION_SIZE)?;
        let function = word(entry);
        let finish = word(&entry[4..]);
        if finish <= function || u64::from(finish) > limit.checked_sub(base)? {
            return None;
        }
        let unwind = word(&entry[8..]);
        let info = base.checked_add(u64::from(unwind & !1))?;
        if unwind & 1 != 0 {
            record = info;
            continue;
        }
        if info.checked_add(4)? > limit {
            return None;
        }
        let header = data(img, info, 4)?;
        if !matches!(header[0] & 7, 1 | 2) || header[0] >> 3 > 4 {
            return None;
        }
        if header[0] >> 3 != 4 {
            return Some((function, info));
        }
        record = info.checked_add(4 + 2 * u64::from(header[2]).next_multiple_of(2))?;
    }
    None
}

impl Stack {
    fn read(&self, image: &Image, addr: u64, low: u64) -> Option<u64> {
        if addr < low || !addr.is_multiple_of(8) || addr.checked_add(8)? > self.top {
            return None;
        }
        image.read64(addr).ok()
    }

    fn pop(&mut self, image: &Image) -> Option<u64> {
        let value = self.read(image, self.sp, self.sp)?;
        self.sp += 8;
        Some(value)
    }

    fn caller(
        &mut self,
        image: &Image,
        pc: u64,
        function: Option<(u64, u64)>,
        xmm: Option<&mut [[u64; 4]; 16]>,
    ) -> Option<u64> {
        self.walk(image, pc, function, xmm, None)
    }

    #[inline(always)]
    fn walk(
        &mut self,
        image: &Image,
        pc: u64,
        function: Option<(u64, u64)>,
        mut xmm: Option<&mut [[u64; 4]; 16]>,
        mut details: Option<&mut Details<'_>>,
    ) -> Option<u64> {
        let Some((base, mut record)) = function else {
            return self.pop(image);
        };
        // Untrusted chained records may be cyclic. Only the first can be a partial prolog.
        let start_sp = self.sp;
        let mut fixed = Some(self.sp);
        let mut chained = false;
        for depth in 0..32 {
            if let Some(out) = details.as_deref()
                && depth != 0
                && record.checked_add(FUNCTION_SIZE as u64)? > out.limit
            {
                return None;
            }
            let entry = data(image, record, FUNCTION_SIZE)?;
            let rva = word(&entry[8..]);
            let info = base.checked_add((rva & !1) as u64)?;
            if rva & 1 != 0 {
                record = info;
                continue;
            }
            if let Some(out) = details.as_deref()
                && info.checked_add(4)? > out.limit
            {
                return None;
            }
            let header = data(image, info, 4)?;
            let version = header[0] & 7;
            let flags = header[0] >> 3;
            if !matches!(version, 1 | 2) || flags > 4 {
                return None;
            }
            let count = header[2] as usize;
            let frame = (header[3] & 15) as usize;
            if frame != 0 {
                fixed = self.regs[frame].checked_sub((header[3] & 0xf0) as u64);
            } else if details.is_none() {
                fixed = Some(self.sp);
            }
            let tail = || info.checked_add(4 + 2 * count.next_multiple_of(2) as u64);
            if let Some(out) = details.as_deref()
                && tail()? > out.limit
            {
                return None;
            }
            let codes = data(image, info.checked_add(4)?, 2 * count)?;
            let offset = pc.wrapping_sub(base).wrapping_sub(word(entry) as u64);
            let in_prolog = !chained && offset < u64::from(header[1]);
            let progress = if chained || details.is_some() && !in_prolog {
                u64::MAX
            } else {
                offset
            };
            if let Some(out) = details.as_deref_mut() {
                let begin = base.checked_add(word(entry) as u64)?;
                let end = base.checked_add(word(&entry[4..]) as u64)?;
                if begin >= end || end > out.limit {
                    return None;
                }
                if !chained {
                    out.entry = record;
                    let range = out.control_range(image, pc, base, record, begin..end)?;
                    if !in_prolog
                        && count != 0
                        && let Some(epilog) = out.epilog(image, pc, base, record, range)?
                    {
                        return epilog.apply(image, self, out, frame != 0);
                    }
                }
                if flags != 4 && !in_prolog && flags & out.kind != 0 {
                    let tail = tail()?;
                    let payload = tail.checked_add(4)?;
                    if payload > out.limit {
                        return None;
                    }
                    let handler = base.checked_add(word(data(image, tail, 4)?) as u64)?;
                    if handler >= out.limit {
                        return None;
                    }
                    image.code(handler).ok()?;
                    out.handler = handler;
                    out.data = Some(payload);
                }
            }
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
                    2 => u16::from_le_bytes(bytes.try_into().ok()?) as u64 * 8,
                    4 => u64::from(word(bytes)),
                    _ => 0,
                };
                let low = if details.is_some() { start_sp } else { self.sp };
                match op {
                    0 if arg != 4 => {
                        if let Some(out) = details.as_deref_mut() {
                            out.saved[16 + arg] = self.sp;
                        }
                        self.regs[arg] = self.pop(image)?;
                    }
                    1 => self.sp = self.sp.checked_add(displacement)?,
                    2 => self.sp = self.sp.checked_add(8 * (arg + 1) as u64)?,
                    3 if frame != 0 && fixed? >= self.sp => {
                        self.sp = fixed?;
                        if let Some(out) = details.as_deref_mut() {
                            out.frame = self.sp;
                        }
                    }
                    4 | 5 if arg != 4 => {
                        let addr = fixed?.checked_add(displacement)?;
                        self.regs[arg] = self.read(image, addr, low)?;
                        if let Some(out) = details.as_deref_mut() {
                            out.saved[16 + arg] = addr;
                        }
                    }
                    6 if version == 2 => (),
                    8 | 9 => {
                        if let Some(xmm) = xmm.as_deref_mut() {
                            let addr = fixed?.checked_add(if op == 8 {
                                displacement * 2
                            } else {
                                displacement
                            })?;
                            xmm[arg][0] = self.read(image, addr, low)?;
                            xmm[arg][1] = self.read(image, addr.checked_add(8)?, low)?;
                            if let Some(out) = details.as_deref_mut() {
                                out.saved[arg] = addr;
                            }
                        }
                    }
                    10 if arg < 2 && flags != 4 && pos == codes.len() => {
                        let machine = self.sp.checked_add(8 * arg as u64)?;
                        let ip = self.read(image, machine, self.sp)?;
                        let sp = self.read(image, machine.checked_add(24)?, self.sp)?;
                        if sp <= self.sp || sp > self.top || !sp.is_multiple_of(8) {
                            return None;
                        }
                        self.sp = sp;
                        return Some(ip);
                    }
                    _ => return None,
                }
            }
            if flags != 4 {
                return self.pop(image);
            }
            record = tail()?;
            chained = true;
        }
        None
    }
}

impl System {
    pub(super) fn install_seh(&mut self, image: &mut Image) -> Result<()> {
        if self.unwind.seh == 0 {
            let size = SEH.len() as u64;
            let base = self.virtual_alloc(image, 0, size, 0x3000, 0x20)?;
            if base == 0 {
                return Err("no memory for exception handlers".into());
            }
            let p = image.offset(base, SEH.len())?;
            image.mem[p..p + SEH.len()].copy_from_slice(SEH);
            let table = Table::from_image(image, base, size).ok_or("invalid SEH module")?;
            self.unwind.fixed.insert(table.records, table);
            self.unwind.seh = base;
        }
        Ok(())
    }

    pub(super) fn capture_stack(&mut self, cpu: &Cpu, image: &mut Image, mut pc: u64) -> u64 {
        let skip = cpu.gpr[1] as u32 as usize;
        let count = cpu.gpr[2] as u32 as usize;
        let hash = cpu.gpr[9];
        if count == 0 || count > u16::MAX as usize {
            return 0;
        }
        let Ok(dst) = image.writable(cpu.gpr[8], count * 8) else {
            return 0;
        };
        let hash_dst = if hash != 0 {
            let Ok(p) = image.writable(hash, 4) else {
                return 0;
            };
            Some(p)
        } else {
            None
        };
        let (Ok(top), Ok(low)) = (image.read64(image.teb + 8), image.read64(image.teb + 16)) else {
            return 0;
        };
        let sp = cpu.gpr[4];
        if !(low..top).contains(&sp) || !sp.is_multiple_of(8) || top - sp < 8 {
            return 0;
        }
        let mut stack = Stack {
            sp: sp + 8,
            top,
            regs: cpu.gpr,
        };
        let mut table = None;
        let mut recent = std::mem::take(&mut self.unwind.recent);
        let mut captured = 0;
        let mut sum = 0u32;
        for depth in 0..(skip + count).min(u16::MAX as usize) {
            if pc == crate::pe::RETURN || pc == 0 || image.code(pc).is_err() {
                break;
            }
            if depth >= skip {
                let p = dst + captured * 8;
                image.mem[p..p + 8].copy_from_slice(&pc.to_le_bytes());
                sum = sum.wrapping_add(pc as u32);
                captured += 1;
            }
            let function = self.lookup_known(image, pc, &mut table, Some(&mut recent));
            self.learn_frame(image, pc, function);
            if captured == count {
                break;
            }
            let Some(next) = stack.caller(image, pc, function, None) else {
                break;
            };
            pc = next;
        }
        self.unwind.recent = recent;
        if let Some(p) = hash_dst {
            image.mem[p..p + 4].copy_from_slice(&sum.to_le_bytes());
        }
        captured as u64
    }

    pub(crate) fn report_catch(&mut self, img: &Image, cpu: &Cpu, pc: u64) -> bool {
        if self.catch_reports == 0 {
            return false;
        }
        self.catch_reports -= 1;
        if let Some(name) = self.diagnostic_exception_type(img, cpu.gpr[9]) {
            eprintln!("compat C++ caught type={name}");
        }
        self.report_exception(img, cpu, pc);
        true
    }

    /// The frames of a program that called an import, from where it returns.
    fn report_exception(&self, img: &Image, cpu: &Cpu, pc: u64) {
        if let Some(sp) = cpu.gpr[4].checked_add(8) {
            self.report_frames(img, cpu, pc, sp, false);
        }
    }

    pub(crate) fn report_frames(
        &self,
        img: &Image,
        cpu: &Cpu,
        mut pc: u64,
        sp: u64,
        callback: bool,
    ) {
        let (Ok(top), Ok(low)) = (img.read64(img.teb + 8), img.read64(img.teb + 16)) else {
            return;
        };
        if !(low..=top).contains(&sp) || !sp.is_multiple_of(8) {
            return;
        }
        let mut stack = Stack {
            sp,
            top,
            regs: cpu.gpr,
        };
        let mut table = None;
        for index in 0..32 {
            if pc >= crate::pe::RETURN {
                // A thread and a fiber begin like this too.
                if callback || !matches!(pc, crate::pe::RETURN | FIBER_RETURN) {
                    eprintln!("compat unwind frame={index} inside a callback of Black");
                }
                break;
            }
            // A call to a bad address has left on the stack where it came from.
            if index != 0 && img.code(pc).is_err() {
                break;
            }
            let site = self
                .fault_site(img, pc)
                .unwrap_or_else(|| format!("{pc:#x}"));
            let entry = self.lookup_cached(img, pc, &mut table);
            let handler = entry.and_then(|(base, record)| {
                let rva = word(data(img, record.checked_add(8)?, 4)?);
                if rva & 1 != 0 {
                    return None;
                }
                let info = base.checked_add(u64::from(rva))?;
                let header = data(img, info, 4)?;
                if !matches!(header[0] >> 3, 1..=3) {
                    return None;
                }
                let end = info.checked_add(4 + 2 * u64::from(header[2]).next_multiple_of(2))?;
                Some(word(data(img, end, 4)?))
            });
            if let Some(handler) = handler {
                eprintln!("compat unwind frame={index} site={site} handler={handler:#x}");
            } else {
                eprintln!("compat unwind frame={index} site={site}");
            }
            let Some(next) = stack.caller(img, pc, entry, None) else {
                break;
            };
            pc = next;
        }
    }

    pub(crate) fn module_site(&self, image: &Image, pc: u64) -> Option<(String, u64)> {
        let (name, base) = if pc.wrapping_sub(image.base) < image.main_len as u64 {
            ("exe", image.base)
        } else if self.unwind.seh != 0 && pc.wrapping_sub(self.unwind.seh) < SEH.len() as u64 {
            ("black-seh", self.unwind.seh)
        } else {
            let lib = self.libraries.at(pc)?;
            (lib.name.as_str(), lib.module.base)
        };
        let name: String = name
            .chars()
            .take(80)
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        Some((format!("{name}+{:#x}", pc - base), base))
    }

    pub(crate) fn fault_site(&self, image: &Image, pc: u64) -> Option<String> {
        let (mut site, base) = self.module_site(image, pc)?;
        // 32-bit modules have no table of functions.
        if !crate::wow::enabled()
            && let Some((b, entry)) = self.lookup_function(image, pc)
            && b == base
            && let Ok(data) = image.read64(entry)
        {
            site.push_str(&format!(" function={:#x}", data as u32));
        }
        Some(site)
    }

    pub(crate) fn lookup_function(&self, image: &Image, pc: u64) -> Option<(u64, u64)> {
        self.lookup_cached(image, pc, &mut None)
    }

    // Samples are sorted by PC within each thread. Keep one module's table
    // for this report only, so a later unload or registration is visible.
    pub(crate) fn sampled_functions<'a>(
        &'a self,
        image: &'a Image,
    ) -> impl FnMut(u64) -> Option<u64> + 'a {
        let cache = std::env::var("BLACK_PROFILE_PDATA").as_deref() != Ok("0");
        let mut table = None;
        move |pc| {
            let (base, entry) = if cache {
                self.lookup_cached(image, pc, &mut table)
            } else {
                self.lookup_function(image, pc)
            }?;
            base.checked_add(u64::from(word(data(image, entry, 8)?)))
        }
    }

    fn lookup_cached(
        &self,
        image: &Image,
        pc: u64,
        table: &mut Option<Table>,
    ) -> Option<(u64, u64)> {
        self.lookup_known(image, pc, table, None)
    }

    fn lookup_known(
        &self,
        image: &Image,
        pc: u64,
        table: &mut Option<Table>,
        recent: Option<&mut Recent>,
    ) -> Option<(u64, u64)> {
        if table
            .as_ref()
            .is_none_or(|t| !(t.base..t.end).contains(&pc))
        {
            let module = if pc.wrapping_sub(image.base) < image.gs - image.base {
                Some((image.base, image.gs - image.base))
            } else {
                self.libraries
                    .at(pc)
                    .map(|lib| (lib.module.base, lib.module.size as u64))
            };
            *table = module.and_then(|(base, len)| Table::from_image(image, base, len));
        }
        if let Some(t) = table
            && let Some(entry) = match recent {
                Some(recent) => recent.lookup(t, image, pc),
                None => t.lookup(image, pc),
            }
        {
            return Some((t.base, entry));
        }
        self.unwind
            .growable
            .values()
            .chain(self.unwind.fixed.values())
            .find_map(|t| t.lookup(image, pc).map(|entry| (t.base, entry)))
    }

    pub(crate) fn function_callback(&self, pc: u64) -> Option<FunctionCallback> {
        self.unwind
            .callbacks
            .values()
            .find(|t| (t.base..t.end).contains(&pc))
            .copied()
    }

    pub(crate) fn publish_function(
        &self,
        image: &mut Image,
        out: u64,
        function: Option<(u64, u64)>,
    ) -> Result<u64> {
        let Some((base, entry)) = function else {
            return Ok(0);
        };
        let entry = self
            .resolve_record(image, base, entry)
            .ok_or("invalid RtlLookupFunctionEntry indirection")?;
        image.put64(out, base)?;
        Ok(entry)
    }

    pub(super) fn function_table(&mut self, op: &str, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let tables = &mut self.unwind;
        let full = tables.fixed.len() + tables.growable.len() + tables.callbacks.len() >= 65536;
        match op {
            "RtlLookupFunctionEntry" => {
                self.publish_function(image, b, self.lookup_function(image, a))
            }
            "RtlInstallFunctionTableCallback" => {
                let Some(end) = b.checked_add(u64::from(c as u32)) else {
                    return Ok(0);
                };
                if full
                    || a & 3 != 3
                    || end == b
                    || d == 0
                    || tables.callbacks.contains_key(&a)
                    || tables.fixed.contains_key(&a)
                {
                    return Ok(0);
                }
                let context = image.read64(cpu.gpr[4] + 40)?;
                tables.callbacks.insert(
                    a,
                    FunctionCallback {
                        base: b,
                        end,
                        function: d,
                        context,
                    },
                );
                Ok(1)
            }
            "RtlGrowFunctionTable" => {
                if let Some(t) = tables.growable.get_mut(&a) {
                    let count = b as u32;
                    if count > t.count && count <= t.capacity {
                        t.count = count;
                    }
                }
                Ok(0)
            }
            "RtlDeleteGrowableFunctionTable" => {
                tables.growable.remove(&a);
                Ok(0)
            }
            "RtlDeleteFunctionTable" => Ok(u64::from(
                tables.fixed.remove(&a).is_some() || tables.callbacks.remove(&a).is_some(),
            )),
            "RtlAddFunctionTable" | "RtlAddGrowableFunctionTable" => {
                let grow = op == "RtlAddGrowableFunctionTable";
                let (records, count, capacity, base, end) = if grow {
                    (
                        b,
                        c as u32,
                        d as u32,
                        image.read64(cpu.gpr[4] + 40)?,
                        image.read64(cpu.gpr[4] + 48)?,
                    )
                } else {
                    (a, b as u32, b as u32, c, c.saturating_add(1 << 32))
                };
                if base >= end
                    || count > capacity
                    || capacity == 0
                    || records == 0
                    || full
                    || (!grow && tables.callbacks.contains_key(&records))
                    || (count > 0
                        && image
                            .offset(records, count as usize * FUNCTION_SIZE)
                            .is_err())
                {
                    return Ok(if grow { INVALID_PARAMETER } else { 0 });
                }
                let table = Table {
                    base,
                    end,
                    records,
                    count,
                    capacity,
                };
                if grow {
                    if a == 0 {
                        return Ok(INVALID_PARAMETER);
                    }
                    tables.next += 1;
                    image.put64(a, tables.next)?;
                    tables.growable.insert(tables.next, table);
                    Ok(0)
                } else {
                    tables.fixed.insert(records, table);
                    Ok(1)
                }
            }
            _ => unreachable!(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn record(bytes: &mut [u8], start: u32, end: u32, info: u32) {
        for (field, value) in bytes
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip([start, end, info])
        {
            *field = value.to_le_bytes();
        }
    }

    fn module(base: u64, unwind: &[u8]) -> Vec<u8> {
        let mut pe = crate::tests::pe(&[0xc3]);
        pe[0x98 + 24..0x98 + 32].copy_from_slice(&base.to_le_bytes());
        let dir = 0x98 + 112 + 3 * 8;
        pe[dir..dir + 4].copy_from_slice(&0x1100u32.to_le_bytes());
        pe[dir + 4..dir + 8].copy_from_slice(&12u32.to_le_bytes());
        record(&mut pe[0x300..], 0x1000, 0x1080, 0x1140);
        pe[0x340..0x340 + unwind.len()].copy_from_slice(unwind);
        pe
    }

    #[test]
    fn sampled_tables_are_validated_again_after_each_report() {
        let mut img = Image::parse(&module(0x140000000, &[1, 0, 0, 0])).unwrap();
        let sys = System::new(&img);
        let pc = img.entry + 0x40;
        assert_eq!(sys.sampled_functions(&img)(pc), Some(img.entry));
        let dir = 0x98 + 112 + 3 * 8;
        img.mem[dir + 4..dir + 8].copy_from_slice(&11u32.to_le_bytes());
        assert_eq!(sys.sampled_functions(&img)(pc), None);
        img.mem[dir..dir + 4].copy_from_slice(&0x1120u32.to_le_bytes());
        img.mem[dir + 4..dir + 8].copy_from_slice(&12u32.to_le_bytes());
        record(&mut img.mem[0x1120..], 0x1030, 0x1060, 0x1140);
        assert_eq!(sys.sampled_functions(&img)(pc), Some(img.entry + 0x30));
    }

    #[test]
    fn dll_push_restores_exe_frame_register_before_leaf_returns_and_skip() {
        use std::fs;
        let exe = module(0x140000000, &[1, 8, 2, 0x15, 8, 3, 4, 0x32]);
        let mut dll = module(0x180000000, &[1, 5, 2, 0, 5, 0x42, 1, 0x50]);
        dll[0x96..0x98].copy_from_slice(&0x2000u16.to_le_bytes());
        let mut img = Image::parse(&exe).unwrap();
        let mut sys = System::new(&img);
        let dir = std::env::temp_dir().join(format!("black-unwind-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("test.exe"), &exe).unwrap();
        fs::write(dir.join("frames.dll"), dll).unwrap();
        sys.files.mount = Some(content::Mount::new(&dir, "test.exe").unwrap());
        let module = sys.load_library(&mut img, "frames.dll", 0, false);
        fs::remove_dir_all(dir).unwrap();
        assert_eq!(module, Ok(0x180000000));

        {
            let mut resolve = sys.sampled_functions(&img);
            for base in [img.base, 0x180000000, img.base] {
                assert_eq!(resolve(base + 0x1000), Some(base + 0x1000));
                assert_eq!(resolve(base + 0x107f), Some(base + 0x1000));
                assert_eq!(resolve(base + 0x1080), None);
            }
        }
        let sp = img.stack - 1024;
        let out = sp - 256;
        let hash = out + 128;
        let pcs = [0x180001020, 0x140001010, 0x140001088, 0x14000108c];
        for (off, value) in [
            (0, pcs[0]),
            (8, img.entry + 90), // executable decoy in the DLL's home area
            (48, sp + 112),
            (56, pcs[1]),
            (128, pcs[2]),
            (136, pcs[3]),
            (144, crate::pe::RETURN),
        ] {
            img.put64(sp + off, value).unwrap();
        }
        for (dll, skip, count) in [("kernel32", 0, 8), ("kernelbase", 1, 2), ("ntdll", 3, 8)] {
            let mut cpu = Cpu::default();
            cpu.gpr[1] = skip;
            cpu.gpr[2] = count;
            cpu.gpr[4] = sp;
            cpu.gpr[8] = out;
            cpu.gpr[9] = hash;
            let expected = &pcs[skip as usize..pcs.len().min((skip + count) as usize)];
            let guard = out + expected.len() as u64 * 8;
            img.put64(guard, u64::MAX).unwrap();
            img.put64(hash, u64::MAX).unwrap();
            sys.call(
                &format!("{dll}.dll!RtlCaptureStackBackTrace"),
                &mut cpu,
                &mut img,
                false,
                &[],
            )
            .unwrap();
            assert_eq!(cpu.gpr[0], expected.len() as u64);
            assert_eq!(cpu.gpr[4], sp + 8);
            assert_eq!(cpu.gpr[5], 0);
            let mut sum = 0u32;
            for (i, &pc) in expected.iter().enumerate() {
                assert_eq!(img.read64(out + 8 * i as u64), Ok(pc));
                sum = sum.wrapping_add(pc as u32);
            }
            assert_eq!(img.read64(hash), Ok(0xffff_ffff_0000_0000 | sum as u64));
            assert_eq!(img.read64(guard), Ok(u64::MAX));
        }
    }

    #[test]
    fn registered_partial_prolog_chain_and_bad_records_stop_at_verified_frames() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        record(&mut img.mem[0x1100..], 0x1000, 0x1080, 0x1140);
        let mut cpu = Cpu::default();
        cpu.gpr[1] = img.base + 0x1100;
        cpu.gpr[2] = 1;
        cpu.gpr[8] = img.base;
        assert_eq!(
            sys.function_table("RtlAddFunctionTable", &cpu, &mut img),
            Ok(1)
        );
        assert_eq!(sys.sampled_functions(&img)(img.entry + 2), Some(img.entry));
        img.mem[0x1140..0x1148].copy_from_slice(&[0x21, 8, 2, 0, 8, 0x72, 1, 0x30]);
        record(&mut img.mem[0x1148..], 0x1000, 0x1080, 0x1160);
        img.mem[0x1160..0x116a].copy_from_slice(&[1, 5, 3, 0, 5, 0x11, 48, 0, 0, 0]);
        let sp = img.stack - 512;
        let out = sp - 128;
        let pc = img.entry + 2;
        let caller = img.entry + 0x90;
        img.put64(sp + 64, caller).unwrap();
        img.put64(sp + 72, 0).unwrap();
        img.put64(sp + 80, caller).unwrap();
        cpu.gpr[1] = 0;
        cpu.gpr[2] = 8;
        cpu.gpr[4] = sp;
        cpu.gpr[8] = out;
        assert_eq!(sys.capture_stack(&cpu, &mut img, pc), 2);
        assert_eq!(img.read64(out + 8), Ok(caller));

        img.put64(out + 8, 99).unwrap();
        img.mem[0x1142] = 0;
        record(&mut img.mem[0x1144..], 0x1000, 0x1080, 0x1140);
        assert_eq!(sys.capture_stack(&cpu, &mut img, pc), 1);
        img.mem[0x1140..0x1146].copy_from_slice(&[1, 1, 1, 0, 1, 0x11]);
        assert_eq!(sys.capture_stack(&cpu, &mut img, pc), 1);
        assert_eq!(img.read64(out + 8), Ok(99));
        cpu.gpr[9] = u64::MAX;
        img.put64(out, 77).unwrap();
        assert_eq!(sys.capture_stack(&cpu, &mut img, pc), 0);
        assert_eq!(img.read64(out), Ok(77));
        cpu.gpr[9] = 0;
        cpu.gpr[4] = img.read64(img.teb + 8).unwrap();
        assert_eq!(sys.capture_stack(&cpu, &mut img, pc), 0);
    }
}
