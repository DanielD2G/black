use super::*;

unsafe extern "C" {
    fn black_heap_immediate12(
        gpu: *mut c_void,
        heap: *mut c_void,
        offset: u64,
        data: *const u8,
        size: u32,
        mode: u32,
    ) -> i32;
}

// Fit adjacent default-mode stores in the space already needed by Operation::Copy.
const WORDS: usize = 6;

#[derive(Clone, Copy)]
pub(in crate::win::d3d12) struct Immediate {
    dst: Reference,
    offset: u64,
    mode: u32,
    count: u32,
    data: [[u8; 4]; WORDS],
}

impl Immediate {
    fn capture(memory: &Memory, params: &[[u8; 16]], modes: &[[u8; 4]]) -> Result<Self> {
        let address = |p: &[u8; 16]| u64::from_le_bytes(p[..8].try_into().unwrap());
        let mode_at = |i: usize| modes.get(i).copied().map(u32::from_le_bytes).unwrap_or(0);
        let addr = address(&params[0]);
        let mode = mode_at(0);
        if mode > 2 || !addr.is_multiple_of(4) {
            return Err("invalid D3D12 WriteBufferImmediate mode or alignment".into());
        }
        let (&base, &handle) = memory
            .addresses
            .range(..=addr)
            .next_back()
            .ok_or("unknown D3D12 WriteBufferImmediate destination")?;
        let region = &memory.regions[&handle];
        let offset = addr - base;
        if memory.blocks[&region.block].desc.props[0] == UPLOAD || !region.range(offset, 4) {
            return Err("invalid D3D12 WriteBufferImmediate buffer or range".into());
        }
        let mut data = [[0; 4]; WORDS];
        let mut count = 0;
        for (i, param) in params.iter().take(WORDS).enumerate() {
            if i != 0
                && (mode != 0
                    || mode_at(i) != 0
                    || address(param) != addr + (4 * i) as u64
                    || !region.range(offset, (4 * i + 4) as u64))
            {
                break;
            }
            data[i].copy_from_slice(&param[8..12]);
            count += 1;
        }
        Ok(Self {
            dst: Reference {
                handle,
                serial: region.serial,
            },
            offset,
            mode,
            count,
            data,
        })
    }

    pub(super) fn execute(&self, raw: *mut c_void, memory: &mut Memory) -> Result<()> {
        let (heap, region) = memory.access(self.dst, COPY_DEST, COPY_DEST, false)?;
        let offset = region.offset + self.offset;
        let data = self.data[..self.count as usize].as_flattened();
        vk(
            unsafe {
                black_heap_immediate12(
                    raw,
                    heap.raw,
                    offset,
                    data.as_ptr(),
                    data.len() as u32,
                    self.mode,
                )
            },
            "WriteBufferImmediate",
        )?;
        if heap.desc.props[0] == READBACK {
            region.mark(self.offset, data.len() as u64);
        } else {
            region.checks.write(offset, data.len() as u64, Some(data));
        }
        Ok(())
    }
}

impl Graphics {
    pub(in crate::win::d3d12) fn write_immediate(&mut self, img: &Image, cpu: &Cpu) -> Result<()> {
        let count = cpu.gpr[2] as u32 as usize;
        if count == 0 {
            return Ok(());
        }
        if count > 65536 {
            return Err("too many D3D12 WriteBufferImmediate parameters".into());
        }
        let p = img.offset(cpu.gpr[8], count * 16)?;
        let params = img.mem[p..p + count * 16].as_chunks::<16>().0;
        let modes = if cpu.gpr[9] == 0 {
            &[][..]
        } else {
            let p = img.offset(cpu.gpr[9], count * 4)?;
            img.mem[p..p + count * 4].as_chunks::<4>().0
        };
        let start = self.commands.len();
        let mut i = 0;
        while i < count {
            let batch = Immediate::capture(
                &self.memory,
                &params[i..],
                modes.get(i..).unwrap_or_default(),
            );
            if let Err(err) = batch.and_then(|write| {
                i += write.count as usize;
                self.record(Command::Memory(Operation::Immediate(write)))
            }) {
                self.commands.truncate(start);
                return Err(err);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: u64 = 1 << 36;
    const ID: u64 = 7;

    fn graphics(kind: u32) -> Graphics {
        let mut g = Graphics::default();
        g.memory.addresses.insert(BASE, ID);
        g.memory.blocks.insert(
            ID,
            Block {
                desc: Description::committed(32, [kind, 0, 0, 0, 0], 0).unwrap(),
                raw: std::ptr::null_mut(),
                gpu: BASE,
                guest: 0,
                refs: 1,
                children: 1,
            },
        );
        g.memory.regions.insert(
            ID,
            Region {
                block: ID,
                offset: 0,
                len: 32,
                desc: [0; 13],
                refs: 1,
                maps: 0,
                serial: 1,
                state: COPY_DEST,
                promoted: false,
                touched: false,
                checks: input::Checks::default(),
                dirty: None,
            },
        );
        g.recording = true;
        g
    }

    #[test]
    fn captures_default_writes_inline_and_preserves_marker_boundaries() {
        let mut g = graphics(DEFAULT);
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut cpu = Cpu::default();
        let params = image.stack - 512;
        let modes = params + 160;
        cpu.gpr[8] = params;
        cpu.gpr[9] = modes;
        cpu.gpr[2] = 8;
        for (i, mode) in [0, 0, 1, 0, 0, 0, 2, 0].into_iter().enumerate() {
            let i = i as u64;
            image.put64(params + i * 16, BASE + 4 * i).unwrap();
            image
                .put64(params + i * 16 + 8, 0xaaaa_bbbb_0000_0020 + i)
                .unwrap();
            put32(&mut image, modes + i * 4, mode).unwrap();
        }
        g.write_immediate(&image, &cpu).unwrap();
        image.put64(params + 8, 0).unwrap();
        let writes = g
            .commands
            .iter()
            .map(|cmd| {
                let Command::Memory(Operation::Immediate(w)) = cmd else {
                    panic!()
                };
                (w.offset, w.count, w.mode, u32::from_le_bytes(w.data[0]))
            })
            .collect::<Vec<_>>();
        assert_eq!(
            writes,
            [
                (0, 2, 0, 32),
                (8, 1, 1, 34),
                (12, 3, 0, 35),
                (24, 1, 2, 38),
                (28, 1, 0, 39)
            ]
        );
        g.commands.clear();
        cpu.gpr[9] = 0;
        g.write_immediate(&image, &cpu).unwrap();
        assert_eq!(g.commands.len(), 2);
        assert_eq!(g.recorded_target, 0);
    }

    #[test]
    fn rejects_invalid_input_without_recording_partial_writes() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let mut g = graphics(DEFAULT);
        let mut cpu = Cpu::default();
        g.write_immediate(&image, &cpu).unwrap();
        let params = image.stack - 256;
        cpu.gpr[8] = params;
        cpu.gpr[2] = 2;
        image.put64(params, BASE).unwrap();
        for bad in [0, BASE - 4, BASE + 2, BASE + 32, u64::MAX] {
            image.put64(params + 16, bad).unwrap();
            assert!(g.write_immediate(&image, &cpu).is_err());
            assert!(g.commands.is_empty());
        }
        image.put64(params + 16, BASE + 4).unwrap();
        assert!(graphics(UPLOAD).write_immediate(&image, &cpu).is_err());
        cpu.gpr[9] = params + 32;
        image.put64(params + 32, 3 << 32).unwrap();
        assert!(g.write_immediate(&image, &cpu).is_err());
        cpu.gpr[9] = image.base + image.main_len as u64 - 4;
        assert!(g.write_immediate(&image, &cpu).is_err());
        cpu.gpr[9] = 0;
        cpu.gpr[8] = image.base + image.main_len as u64 - 16;
        assert!(g.write_immediate(&image, &cpu).is_err());
        assert!(g.commands.is_empty());
    }

    #[test]
    fn rechecks_buffer_state_serial_and_mapping_when_executing() {
        let mut g = graphics(DEFAULT);
        let mut params = [0; 16];
        params[..8].copy_from_slice(&BASE.to_le_bytes());
        let write = Immediate::capture(&g.memory, &[params], &[]).unwrap();
        g.memory.regions.get_mut(&ID).unwrap().state = COPY_SOURCE;
        assert!(
            write
                .execute(g.raw, &mut g.memory)
                .unwrap_err()
                .contains("state")
        );
        let r = g.memory.regions.get_mut(&ID).unwrap();
        r.state = COPY_DEST;
        r.serial += 1;
        assert!(
            write
                .execute(g.raw, &mut g.memory)
                .unwrap_err()
                .contains("released")
        );
        let mut read = graphics(READBACK);
        read.memory.regions.get_mut(&ID).unwrap().maps = 1;
        assert!(
            write
                .execute(read.raw, &mut read.memory)
                .unwrap_err()
                .contains("mapped")
        );
    }
}
