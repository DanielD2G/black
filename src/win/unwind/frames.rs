use super::*;

pub(crate) struct Frame {
    pub control: u64,
    pub base: u64,
    pub entry: u64,
    pub establisher: u64,
    pub handler: u64,
    pub data: u64,
}

pub(crate) struct Walk {
    pub pc: u64,
    regs: [u64; 16],
    xmm: [[u64; 4]; 16],
}

impl Walk {
    pub(crate) fn sp(&self) -> u64 {
        self.regs[4]
    }

    pub(crate) fn at(cpu: &Cpu, pc: u64, sp: u64) -> Self {
        let mut regs = cpu.gpr;
        regs[4] = sp;
        Self {
            pc,
            regs,
            xmm: cpu.ymm,
        }
    }

    pub(crate) fn read(image: &Image, address: u64) -> Result<Self> {
        let p = image.offset(address, CONTEXT_SIZE)?;
        let words = image.mem[p..p + CONTEXT_SIZE].as_chunks::<8>().0;
        let read = |i: usize| u64::from_le_bytes(words[i]);
        Ok(Self {
            pc: read(31),
            regs: std::array::from_fn(|i| read(15 + i)),
            xmm: std::array::from_fn(|i| [read(52 + i * 2), read(53 + i * 2), 0, 0]),
        })
    }

    pub(crate) fn write(&self, image: &mut Image, address: u64) -> Result<()> {
        let p = image.writable(address, CONTEXT_SIZE)?;
        let context = &mut image.mem[p..p + CONTEXT_SIZE];
        write_registers(context, &self.regs, self.pc);
        for (dst, xmm) in context[416..672]
            .as_chunks_mut::<16>()
            .0
            .iter_mut()
            .zip(&self.xmm)
        {
            dst[..8].copy_from_slice(&xmm[0].to_le_bytes());
            dst[8..].copy_from_slice(&xmm[1].to_le_bytes());
        }
        Ok(())
    }
}

impl System {
    pub(crate) fn seh_stub(&self, index: u64) -> u64 {
        self.unwind.seh + 0x1000 + index * 64
    }

    pub(crate) fn frame_function(&mut self, image: &Image, pc: u64) -> Option<(u64, u64)> {
        let mut recent = std::mem::take(&mut self.unwind.recent);
        let function = self.lookup_known(image, pc, &mut None, Some(&mut recent));
        self.unwind.recent = recent;
        function
    }

    // Advance to the caller, keeping the current frame's handler and establisher.
    pub(crate) fn step(
        &self,
        image: &Image,
        walk: &mut Walk,
        kind: u8,
        function: Option<(u64, u64)>,
    ) -> Option<Frame> {
        let sp = walk.regs[4];
        let top = image.read64(image.teb + 8).ok()?;
        let low = image.read64(image.teb + 16).ok()?;
        if !(low..top).contains(&sp) || !sp.is_multiple_of(8) {
            return None;
        }
        let pc = walk.pc;
        let base = function.map_or(0, |(base, _)| base);
        let mut stack = Stack {
            sp,
            top,
            regs: walk.regs,
        };
        let mut out = Details::new(self, image, base, sp, kind);
        walk.pc = stack.walk(image, pc, function, Some(&mut walk.xmm), Some(&mut out))?;
        if stack.sp <= sp
            || stack.sp > top
            || !(low..top).contains(&out.frame)
            || !out.frame.is_multiple_of(8)
        {
            return None;
        }
        walk.regs = stack.regs;
        walk.regs[4] = stack.sp;
        Some(Frame {
            control: pc,
            base,
            entry: out.entry,
            establisher: out.frame,
            handler: out.handler,
            data: out.data.unwrap_or(0),
        })
    }
}
