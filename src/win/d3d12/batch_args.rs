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

/// The arguments of a resolve, of a whole subresource or of a part.
#[derive(Clone)]
pub(crate) struct ResolveCall {
    pub(super) dst: (u64, u32),
    pub(super) src: (u64, u32),
    pub(super) format: u32,
    pub(super) part: Option<Part>,
}

/// What such a resolve takes from its source, where it lands and how.
#[derive(Clone, Copy)]
pub(super) struct Part {
    pub(super) at: [u32; 2],
    pub(super) rect: Option<[u32; 4]>,
    pub(super) mode: u32,
}

impl ResolveCall {
    pub(super) fn load(mem: &dyn Guest, cpu: &Cpu, region: bool) -> Result<Self> {
        let sp = cpu.gpr[4].checked_add(40).ok_or("D3D12 resolve stack")?;
        let dst = (cpu.gpr[2], cpu.gpr[8] as u32);
        if !region {
            let [from, _, format] = words(mem, sp)?;
            return Ok(Self {
                dst,
                src: (cpu.gpr[9], from),
                format,
                part: None,
            });
        }
        let [y, _, lo, hi, from, _, rlo, rhi, format, _, mode] = words(mem, sp)?;
        let rect = u64::from(rlo) | u64::from(rhi) << 32;
        Ok(Self {
            dst,
            src: (u64::from(lo) | u64::from(hi) << 32, from),
            format,
            part: Some(Part {
                at: [cpu.gpr[9] as u32, y],
                rect: (rect != 0).then(|| words(mem, rect)).transpose()?,
                mode,
            }),
        })
    }
}

/// The arguments of a clear of an unordered view, and what the view was then.
#[derive(Clone)]
pub(crate) struct UavClear {
    pub(super) host: u64,
    pub(super) resource: u64,
    pub(super) view: [u32; 16],
    pub(super) values: [u32; 4],
    pub(super) integer: bool,
    pub(super) rects: Vec<[u32; 4]>,
}

impl UavClear {
    pub(super) fn load(mem: &dyn Guest, cpu: &Cpu, integer: bool) -> Result<Self> {
        let [host, resource] = [cpu.gpr[8], cpu.gpr[9]];
        let sp = cpu.gpr[4].checked_add(40).ok_or("D3D12 clear stack")?;
        let [lo, hi, count, _, rlo, rhi] = words(mem, sp)?;
        if count > 4096 {
            return Err("too many D3D12 UAV clear rectangles".into());
        }
        let rects = u64::from(rlo) | u64::from(rhi) << 32;
        let rect = |i: u32| words(mem, rects.wrapping_add(16 * u64::from(i)));
        Ok(Self {
            host,
            resource,
            // What no heap holds is an error, and the device reports it.
            view: words(mem, host).unwrap_or_default(),
            values: words(mem, u64::from(lo) | u64::from(hi) << 32)?,
            integer,
            rects: (0..count).map(rect).collect::<Result<_>>()?,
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
