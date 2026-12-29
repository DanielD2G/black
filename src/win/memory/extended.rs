use super::*;

impl System {
    // Resolve MEM_ADDRESS_REQUIREMENTS before reserving. Skip whole reservations
    // instead of probing every possible alignment in a large guest address range.
    pub(in crate::win) fn extended_address(
        &self,
        img: &Image,
        hint: u64,
        len: u64,
        params: u64,
        count: u32,
        top: bool,
    ) -> std::result::Result<u64, u32> {
        if count == 0 {
            return Ok(hint);
        }
        if params == 0 || count > 6 {
            return Err(87);
        }
        img.offset(params, count as usize * 16)
            .map_err(|_| 998u32)?;
        // An entry has 16 bytes in every program, and a pointer in it is a word.
        let word = u64::from(crate::wow::word());
        let read = |ptr| img.read_word(ptr).map_err(|_| 998u32);
        let limit = self.memory_end();
        let mut seen = 0u32;
        let mut range = None;
        for i in 0..u64::from(count) {
            let p = params + 16 * i;
            let kind = read(p)? as u8;
            if kind > 6 || seen & (1 << kind) != 0 {
                return Err(87);
            }
            seen |= 1 << kind;
            let value = read(p + 8)?;
            match kind {
                1 => {
                    let (low, high, align) =
                        (read(value)?, read(value + word)?, read(value + 2 * word)?);
                    if low >= limit
                        || low % GRANULARITY != 0
                        || (high != 0 && (high <= low || high % PAGE != PAGE - 1))
                        || (align != 0
                            && (align < GRANULARITY || !align.is_power_of_two() || align > limit))
                        || (hint != 0 && (low | high | align) != 0)
                    {
                        return Err(87);
                    }
                    if (low | high | align) != 0 {
                        range = Some((low, high, align.max(GRANULARITY)));
                    }
                }
                2 | 5 if value == 0 => {}
                4 => return Err(1314),
                _ => return Err(87),
            }
        }
        let Some((low, high, align)) = range else {
            return Ok(hint);
        };
        if len == 0 {
            return Err(87);
        }
        if len > limit {
            return Err(8);
        }
        let size = len.next_multiple_of(PAGE);
        let mut end = limit;
        if high != 0 {
            end = end.min(high.saturating_add(1));
        }
        if top {
            return self
                .find_top(img, low.max(GRANULARITY), end, size, align)
                .ok_or(8);
        }
        let mut p = low.max(GRANULARITY).next_multiple_of(align);
        while p + size <= end {
            if p < img.base + img.main_len as u64 && p + size > img.base {
                p = (img.base + img.main_len as u64).next_multiple_of(align);
            } else if let Some((&base, &n)) = self.reservations.range(..p + size).next_back()
                && base + n > p
            {
                p = (base + n).next_multiple_of(align);
            } else {
                return Ok(p);
            }
        }
        Err(8)
    }

    pub(in crate::win) fn alloc_extended(
        &mut self,
        img: &mut Image,
        cpu: &Cpu,
        op: &str,
    ) -> Result<u64> {
        let (process, addr, size, flags) = (cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9] as u32);
        let sp = cpu.gpr[4];
        let nt = op == "NtAllocateVirtualMemoryEx";
        if self
            .startup
            .process_handles
            .get(&process)
            .is_some_and(|access| access & 8 == 0)
        {
            return if nt { Ok(0xc0000022) } else { invalid(img, 5) };
        }
        if self.startup.process_handle(process) != u64::MAX && (nt || process != 0) {
            return if nt { Ok(0xc0000008) } else { invalid(img, 6) };
        }
        let (hint, len) = if nt {
            if img.writable(addr, 8).is_err() || img.writable(size, 8).is_err() {
                return Ok(0xc0000005);
            }
            (img.read64(addr)?, img.read64(size)?)
        } else {
            (addr, size)
        };
        let protect = img.read64(sp + 40)? as u32;
        if op == "VirtualAlloc2FromApp" && protect & 0xf0 != 0 {
            self.refused(op, hint, len, flags, protect, 87);
            return invalid(img, 87);
        }
        let (params, count) = if matches!(op, "VirtualAllocEx" | "VirtualAllocExNuma") {
            (0, 0)
        } else {
            (img.read64(sp + 48)?, img.read64(sp + 56)? as u32)
        };
        let old = img.read64(img.teb + 0x68)? as u32;
        let result =
            match self.extended_address(img, hint, len, params, count, flags & TOP_DOWN != 0) {
                Ok(p) => self.allocate(op, img, p, len, flags, protect)?,
                Err(e) => {
                    self.refused(op, hint, len, flags, protect, e);
                    invalid(img, e)?
                }
            };
        if !nt {
            return Ok(result);
        }
        if result == 0 {
            let error = img.read64(img.teb + 0x68)? as u32;
            set_error(img, old)?;
            return Ok(match error {
                8 => 0xc0000017,
                487 => 0xc0000018,
                998 => 0xc0000005,
                1314 => 0xc0000061,
                1455 => 0xc000012d,
                _ => 0xc000000d,
            });
        }
        img.put64(addr, result)?;
        img.put64(
            size,
            (len + hint.saturating_sub(result)).next_multiple_of(PAGE),
        )?;
        Ok(0)
    }

    pub(in crate::win) fn prefetch(&self, img: &mut Image, cpu: &Cpu) -> Result<u64> {
        let (process, n, ptr, flags) = (cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9] as u32);
        if self.startup.process_handle(process) != u64::MAX {
            return invalid(img, 6);
        }
        if flags != 0 || n == 0 || n > 65536 {
            return invalid(img, 87);
        }
        if img.offset(ptr, 16 * n as usize).is_err() {
            return invalid(img, 998);
        }
        // Advisory only. Never dereference guest ranges as host pointers.
        let limit = self.memory_end();
        for i in 0..n {
            let p = img.read64(ptr + i * 16)?;
            let size = img.read64(ptr + i * 16 + 8)?;
            if size == 0 || p >= limit || size > limit - p {
                return invalid(img, 87);
            }
        }
        Ok(1)
    }
}
