use super::*;

const SHORT: u64 = 0xc0000023;
const INVALID: u64 = 0xc000000d;
const ACCESS: u64 = 0xc0000005;

fn query(img: &mut Image, level: u32, input: u64, out: u64, len: u32) -> u64 {
    let size = match level {
        4 => 76, // SYSTEM_POWER_CAPABILITIES
        5 => 32, // SYSTEM_BATTERY_STATE
        11 if out == 0 || len == 0 => return INVALID,
        11 => 24 * processor::count(),
        16 if input != 0 => return INVALID,
        16 => 4,
        _ => return 0xc0000002,
    };
    if len < size {
        return SHORT;
    }
    let Ok(p) = img.writable(out, size as usize) else {
        return ACCESS;
    };
    let buf = &mut img.mem[p..p + size as usize];
    buf.fill(0);
    match level {
        4 => {
            // Desktop guest with no exposed battery or throttle controls.
            buf[0] = 1;
            buf[7] = 1;
            buf[15..17].fill(100);
        }
        5 => {
            buf[0] = 1;
            buf[20..24].fill(0xff);
        }
        11 => {
            // Wine's fallback when no guest CPU frequency source is available.
            for (i, info) in buf.as_chunks_mut::<24>().0.iter_mut().enumerate() {
                for (field, value) in info
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip([i as u32, 1000, 1000, 1000])
                {
                    field.copy_from_slice(&value.to_le_bytes());
                }
            }
        }
        16 => buf[0] = 4, // ES_USER_PRESENT
        _ => unreachable!(),
    }
    0
}

pub(super) fn call(img: &mut Image, cpu: &Cpu, op: &str) -> Result<u64> {
    match op {
        "CallNtPowerInformation" => {
            let len = img.read64(cpu.gpr[4] + 40)? as u32;
            Ok(query(img, cpu.gpr[1] as u32, cpu.gpr[2], cpu.gpr[9], len))
        }
        "GetPwrCapabilities" => {
            let status = query(img, 4, 0, cpu.gpr[1], 76);
            set_error(img, if status == 0 { 0 } else { 998 })?;
            Ok(u64::from(status == 0))
        }
        _ => Ok(120),
    }
}
