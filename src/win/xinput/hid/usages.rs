use super::{
    BAD_DESCRIPTOR, BAD_REPORT_TYPE, Cpu, Image, Layout, Result, SHORT_BUFFER, SUCCESS, get32,
    put32,
};

const BAD_LENGTH: u64 = 0xc0110003;
const NO_USAGE: u64 = 0xc0110004;
const WRONG_ID: u64 = 0xc011000a;
const NOT_PRESSED: u64 = 0xc011000f;
const NO_REPORT: u64 = 0xc0110010;

pub(super) fn parse(op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
    let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
    let ty = a as u32;
    let stack = |offset| img.read64(cpu.gpr[4].wrapping_add(offset));
    let (desc, report, len) = match op {
        "HidP_MaxUsageListLength" => {
            return Ok(if ty == 0 && matches!(b as u16, 0 | 9) {
                Layout::read(img, c).map_or(0, |l| u64::from(l.buttons()))
            } else {
                0
            });
        }
        "HidP_InitializeReportForID" => (c, d, stack(40)?),
        "HidP_GetUsagesEx" => (stack(40)?, stack(48)?, stack(56)?),
        "HidP_SetUsages" | "HidP_UnsetUsages" | "HidP_GetUsages" | "HidP_SetUsageValue"
        | "HidP_GetUsageValue" => (stack(48)?, stack(56)?, stack(64)?),
        _ => return Err(format!("unsupported HID parser operation {op}")),
    };
    if len as u32 == 0 {
        return Ok(BAD_LENGTH);
    }
    let Some(layout) = Layout::read(img, desc) else {
        return Ok(BAD_DESCRIPTOR);
    };
    if ty > 2 {
        return Ok(BAD_REPORT_TYPE);
    }
    if ty != 0 || len as u32 != layout.len() as u32 {
        return Ok(BAD_LENGTH);
    }
    if op == "HidP_InitializeReportForID" {
        if b as u8 != layout.id() {
            return Ok(NO_REPORT);
        }
        let p = img.writable(report, layout.len())?;
        img.mem[p..p + layout.len()].fill(0);
        img.mem[p] = layout.id();
        if layout != Layout::Black {
            img.mem[p + layout.hat()] = 15;
        }
        return Ok(SUCCESS);
    }
    let p = img.offset(report, layout.len())?;
    let id = img.mem[p];
    let (page, collection, list, arg) = if op == "HidP_GetUsagesEx" {
        (9, b as u16, c, d)
    } else {
        (b as u16, c as u16, d, stack(40)?)
    };
    if matches!(op, "HidP_SetUsageValue" | "HidP_GetUsageValue") {
        let Some(axis) = layout
            .axes()
            .iter()
            .position(|&usage| u16::from(usage) == d as u16)
        else {
            return Ok(NO_USAGE);
        };
        if page != 1 || collection != 0 {
            return Ok(NO_USAGE);
        }
        if id != layout.id() {
            return Ok(WRONG_ID);
        }
        if op == "HidP_SetUsageValue" {
            layout.set_axis(img, report, axis, arg)?;
        } else {
            let value = layout.axis(&img.mem[p..p + layout.len()], axis);
            put32(img, arg, u32::from(value))?;
        }
        return Ok(SUCCESS);
    }
    let count = get32(img, arg)? as usize;
    let mut bits = layout.bits(&img.mem[p..p + layout.len()]);
    if matches!(op, "HidP_GetUsages" | "HidP_GetUsagesEx") {
        if page != 9 || collection != 0 || id != layout.id() {
            put32(img, arg, 0)?;
            return Ok(if page != 9 || collection != 0 {
                NO_USAGE
            } else {
                WRONG_ID
            });
        }
        let required = bits.count_ones() as usize;
        let stride = if op == "HidP_GetUsagesEx" { 4 } else { 2 };
        let bytes = count.min(required) * stride;
        if bytes != 0 {
            let dst = img.writable(list, bytes)?;
            for entry in img.mem[dst..dst + bytes].chunks_exact_mut(stride) {
                let usage = bits.trailing_zeros() as u8 + 1;
                entry.copy_from_slice(&[usage, 0, 9, 0][..stride]);
                bits &= bits - 1;
            }
        }
        put32(img, arg, required as u32)?;
        return Ok(if count < required {
            SHORT_BUFFER
        } else {
            SUCCESS
        });
    }
    let unset = op == "HidP_UnsetUsages";
    if count == 0 {
        return Ok(if unset { NOT_PRESSED } else { SUCCESS });
    }
    if page != 9 || collection != 0 {
        return Ok(NO_USAGE);
    }
    let src = img.offset(list, 2 * count)?;
    let mut mask = 0;
    let mut status = SUCCESS;
    for &pair in img.mem[src..src + 2 * count].as_chunks::<2>().0 {
        let usage = u16::from_le_bytes(pair);
        if !(1..=layout.buttons()).contains(&usage) {
            status = NO_USAGE;
            break;
        }
        if id != layout.id() {
            return Ok(WRONG_ID);
        }
        mask |= 1 << (usage - 1);
    }
    if unset && bits & mask == 0 && status == SUCCESS {
        return Ok(NOT_PRESSED);
    }
    // HidP applies the valid prefix even when a later usage fails.
    if mask != 0 {
        let updated = if unset { bits & !mask } else { bits | mask };
        layout.set_bits(img, report, updated)?;
    }
    Ok(status)
}
