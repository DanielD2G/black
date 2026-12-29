use super::*;

pub(super) fn stack(img: &Image, cpu: &Cpu, offset: u64) -> Vk<u64> {
    let p = cpu.gpr[4].checked_add(offset).ok_or(INVALID)?;
    Ok(quad(read(img, p, 8)?, 0))
}

pub(super) fn range(offset: u64, size: u64, limit: u64) -> Vk<std::ops::Range<usize>> {
    let end = offset.checked_add(size).ok_or(INVALID)?;
    if size == 0 || end > limit {
        return Err(INVALID);
    }
    Ok(offset as usize..end as usize)
}

#[derive(Clone, Copy)]
pub(super) struct CopyRegion {
    pub src: u64,
    pub dst: u64,
    pub region: [u64; 3],
}

#[derive(Default, PartialEq, Eq)]
enum Stage {
    #[default]
    Initial,
    Recording,
    Executable,
    Invalid,
}

#[derive(Default)]
pub(super) struct Command {
    pub pool: u64,
    stage: Stage,
    once: bool,
    copies: Vec<CopyRegion>,
}

impl Command {
    pub fn new(pool: u64) -> Self {
        Self {
            pool,
            ..Self::default()
        }
    }

    pub fn reset(&mut self) {
        self.stage = Stage::Initial;
        self.copies.clear();
    }

    pub fn begin(&mut self, img: &Image, ptr: u64, can_reset: bool) -> Vk {
        if self.stage == Stage::Recording || (self.stage != Stage::Initial && !can_reset) {
            return Err(INVALID);
        }
        let data = info(img, ptr, 32, 42)?;
        let flags = word(data, 16);
        if flags & !1 != 0 || quad(data, 24) != 0 {
            return Err(FEATURE);
        }
        self.once = flags == 1;
        self.copies.clear();
        self.stage = Stage::Recording;
        Ok(())
    }

    pub fn record(&mut self, img: &Image, cpu: &Cpu, limits: Vk<(u64, u64)>) -> Vk {
        if self.stage != Stage::Recording {
            return Err(INVALID);
        }
        // vkCmdCopyBuffer is void. Propagate malformed input at vkEndCommandBuffer.
        self.stage = Stage::Invalid;
        let (src_size, dst_size) = limits?;
        let n = cpu.gpr[9] as u32 as usize;
        if n == 0 || n + self.copies.len() > 256 {
            return Err(INVALID);
        }
        let input = read(img, stack(img, cpu, 40)?, n * 24)?;
        for data in input.as_chunks::<24>().0 {
            let region = [quad(data, 0), quad(data, 8), quad(data, 16)];
            range(region[0], region[2], src_size)?;
            range(region[1], region[2], dst_size)?;
            self.copies.push(CopyRegion {
                src: cpu.gpr[2],
                dst: cpu.gpr[8],
                region,
            });
        }
        self.stage = Stage::Recording;
        Ok(())
    }

    #[cfg(any(target_os = "android", black_mac_vulkan))]
    pub fn reject(&mut self) {
        self.stage = Stage::Invalid;
    }

    pub fn end(&mut self) -> Vk {
        if self.stage != Stage::Recording {
            return Err(INVALID);
        }
        self.stage = Stage::Executable;
        Ok(())
    }

    pub fn executable(&self) -> Vk<&[CopyRegion]> {
        if self.stage != Stage::Executable {
            return Err(INVALID);
        }
        Ok(&self.copies)
    }

    pub fn submitted(&mut self) {
        if self.once {
            self.stage = Stage::Invalid;
        }
    }
}

pub(super) fn submit_command(img: &Image, count: u32, info_addr: u64, fence: u64) -> Vk<u64> {
    if count != 1 || fence != 0 {
        return Err(FEATURE);
    }
    let data = info(img, info_addr, 72, 4)?;
    if word(data, 16) != 0 || word(data, 40) != 1 || word(data, 56) != 0 {
        return Err(FEATURE);
    }
    Ok(quad(read(img, quad(data, 48), 8)?, 0))
}
