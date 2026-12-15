use super::*;

impl Image {
    #[inline]
    pub(crate) fn can_alias_code(&self) -> bool {
        if self.windows.is_empty() {
            return false;
        }
        let order = self.windows.order();
        order.overlapping_backing || order.min_offset < self.main_len
    }

    // Project every executable view onto arena offsets, including subranges of mixed DLL views.
    #[cold]
    pub(crate) fn backing_code_end(&self, offset: usize, len: usize) -> usize {
        let limit = offset.saturating_add(len);
        let mut last = 0;
        let mut project = |va: u64, start: usize, len: usize, executable: bool| {
            let lo = offset.max(start);
            let hi = limit.min(start.saturating_add(len));
            if lo >= hi || hi <= last {
                return;
            }
            if executable {
                last = hi;
                return;
            }
            let from = va + (lo - start) as u64;
            let to = va + (hi - start) as u64;
            for r in self.exec.iter() {
                if r.start < to && from < r.end {
                    last = last.max(lo + (r.end.min(to) - from) as usize);
                }
            }
        };
        project(self.base, 0, self.main_len, false);
        for w in self.windows.iter().filter(|w| w.protection != 1) {
            project(w.start, w.offset, w.size as usize, w.protection & 0x60 != 0);
        }
        last.saturating_sub(offset)
    }

    pub(crate) fn main_code_end(&self) -> u64 {
        let size = self.backing_code_end(0, self.main_len);
        if size == 0 {
            0
        } else {
            self.base + size as u64
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::vm;

    #[test]
    fn modifying_a_different_virtual_view_restarts_the_active_block() {
        for split in [false, true] {
            for explicit in [true, false] {
                let mut v = vm(&[0xc3]);
                let p = v.image.mem.len();
                let rx = 0x6000_0000_0000;
                let rw = rx + 0x10000;
                v.image.mem.resize(p + 8192, 0);
                v.image.mem[p + 4096..p + 4105]
                    .copy_from_slice(&[0xc6, 3, 42, 0xb8, 1, 0, 0, 0, 0xc3]);
                v.image.windows.push(Window {
                    start: rx,
                    size: 4096,
                    offset: p + 4096,
                    protection: if explicit { 2 } else { 0x20 },
                });
                if explicit {
                    v.image.exec.push(rx..rx + 9);
                }
                v.image.windows.push(Window {
                    start: rw,
                    size: 8192,
                    offset: p,
                    protection: 4,
                });
                v.cpu.gpr[3] = rw + 4100;
                v.image.entry = rx;
                v.split_stores = split;
                assert_eq!(v.run(), Ok(42), "split {split} explicit {explicit}");
                assert!(v.image.touches_code(rw + 4095, 2, v.cpu.watch_end));
                assert!(!v.image.touches_code(rw + 4095, 1, v.cpu.watch_end));
                if explicit {
                    assert!(!v.image.touches_code(rw + 4105, 1, v.cpu.watch_end));
                    v.image.exec.pop();
                } else {
                    v.image.windows[0].protection = 2;
                }
                assert!(!v.image.touches_code(rw + 4100, 1, v.cpu.watch_end));
            }
        }
    }
}
