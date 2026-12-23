// The caller may overwrite the stack and CPU descriptors immediately after
// recording. Read each range through the flight's page permissions before
// taking ownership of the arguments.
use super::*;
use crate::vm::fast::Context;

pub(super) fn read<const N: usize>(mem: &Context, addr: u64) -> Option<[u32; N]> {
    let p = mem.read(addr, N * 4)?;
    Some(unsafe { p.cast::<[u32; N]>().read_unaligned() })
}

fn qword(mem: &Context, addr: u64) -> Option<u64> {
    let p = mem.read(addr, 8)?;
    Some(unsafe { p.cast::<u64>().read_unaligned() })
}

#[derive(Clone, Copy)]
pub(crate) struct View {
    pub(super) handle: u64,
    pub(super) resource: u64,
    pub(super) serial: u64,
    pub(super) fields: [u32; 4],
}

impl View {
    pub(super) fn capture(mem: &Context, handle: u64) -> Option<Self> {
        let [a, b, c, d, e, f, g, h] = read(mem, handle)?;
        Some(Self {
            handle,
            resource: u64::from(a) | u64::from(b) << 32,
            serial: u64::from(c) | u64::from(d) << 32,
            fields: [e, f, g, h],
        })
    }

    pub(super) fn load(img: &Image, handle: u64) -> Result<Self> {
        Ok(Self {
            handle,
            resource: img.read64(handle)?,
            serial: img.read64(handle + 8)?,
            fields: words(img, handle + 16)?,
        })
    }
}

#[derive(Clone)]
pub(crate) struct Outputs {
    pub(super) colors: Vec<View>,
    pub(super) depth: Option<View>,
    pub(super) contiguous: bool,
}

impl Outputs {
    pub(crate) fn capture(cpu: &Cpu) -> Option<Self> {
        let mem = &cpu.fast;
        let count = cpu.gpr[2] as u32;
        if count > 8 {
            return None;
        }
        let ptr = cpu.gpr[8];
        let contiguous = cpu.gpr[9] as u32 != 0;
        let mut colors = Vec::with_capacity(count as usize);
        for i in 0..u64::from(count) {
            let handle = if contiguous && i != 0 {
                let first: &View = &colors[0];
                first
                    .handle
                    .checked_add(i * crate::win::DESCRIPTOR_BYTES12)?
            } else {
                qword(mem, ptr.checked_add(i * 8)?)?
            };
            colors.push(View::capture(mem, handle)?);
        }
        let dsv = qword(mem, cpu.gpr[4].checked_add(40)?)?;
        let depth = if dsv == 0 {
            None
        } else {
            Some(View::capture(mem, qword(mem, dsv)?)?)
        };
        Some(Self {
            colors,
            depth,
            contiguous,
        })
    }
}

#[derive(Clone, Copy)]
pub(super) struct Location {
    pub(super) handle: u64,
    pub(super) kind: u32,
    pub(super) data: [u32; 7],
}

impl Location {
    fn capture(mem: &Context, ptr: u64) -> Option<Self> {
        let [a, b, kind, _, index] = read(mem, ptr)?;
        let mut data = [0; 7];
        data[0] = index;
        if kind == 1 {
            data = read(mem, ptr.checked_add(16)?)?;
        }
        Some(Self {
            handle: u64::from(a) | u64::from(b) << 32,
            kind,
            data,
        })
    }
    pub(super) fn load(img: &Image, ptr: u64) -> Result<Self> {
        let [a, b, kind, _, index] = words(img, ptr).map_err(|_| "invalid D3D12 copy location")?;
        let mut data = [0; 7];
        data[0] = index;
        if kind == 1 {
            data = words(img, ptr + 16)?;
        }
        Ok(Self {
            handle: u64::from(a) | u64::from(b) << 32,
            kind,
            data,
        })
    }
}

#[derive(Clone)]
pub(crate) struct TextureCopy {
    pub(super) src: Location,
    pub(super) dst: Location,
    pub(super) region: CopyRegion,
}

impl TextureCopy {
    pub(crate) fn capture(cpu: &Cpu) -> Option<Self> {
        let mem = &cpu.fast;
        let sp = cpu.gpr[4].checked_add(40)?;
        let [z, _, lo, hi, a, b] = read(mem, sp)?;
        let src = u64::from(lo) | u64::from(hi) << 32;
        let bounds = u64::from(a) | u64::from(b) << 32;
        Some(Self {
            src: Location::capture(mem, src)?,
            dst: Location::capture(mem, cpu.gpr[2])?,
            region: CopyRegion {
                dst: [cpu.gpr[8] as u32, cpu.gpr[9] as u32, z],
                bounds: if bounds == 0 {
                    None
                } else {
                    Some(read(mem, bounds)?)
                },
            },
        })
    }
}
