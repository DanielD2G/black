use super::*;

const MEDIA_TIME: Guid = guid(0x7b785574_8c82_11cf_bc0c_00aa00ac74f6);
const FRAME: Guid = guid(0x7b785570_8c82_11cf_bc0c_00aa00ac74f6);
const CAPS: u32 = 0x3f;
const RETURN_TIME: u32 = 8;
const TICKS: f64 = 10_000_000.0;

fn position(
    img: &Image,
    p: u64,
    flags: u32,
    previous: u64,
    start: Option<u64>,
    duration: u64,
) -> Hr {
    if flags & !0xf != 0 {
        return Err(NOT_IMPL);
    }
    if flags & RETURN_TIME != 0 {
        img.writable(p, 8).map_err(|_| POINTER)?;
    }
    let base = match flags & 3 {
        0 => return Ok(previous),
        1 => 0,
        2 => previous,
        3 => start.ok_or(INVALID)?,
        _ => unreachable!(),
    };
    let delta = img.read64(p).map_err(|_| POINTER)? as i64;
    Ok(base.saturating_add_signed(delta).min(duration))
}

fn positions(img: &mut Image, a: u64, b: u64, start: u64, end: u64) -> Hr {
    if a == 0 && b == 0 {
        return Err(POINTER);
    }
    if a != 0 {
        put64(img, a, start)?;
    }
    if b != 0 {
        put64(img, b, end)?;
    }
    Ok(0)
}

impl Graph {
    pub(super) fn seeking(&mut self, img: &mut Image, cpu: &Cpu, op: &str) -> Hr {
        let [b, c, d] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let rate = f64::from_bits(cpu.ymm[1][0]);
        match op {
            "IsFormatSupported" | "IsUsingTimeFormat" => {
                return Ok(u64::from(guid_at(img, b)? != MEDIA_TIME));
            }
            "GetTimeFormat" | "QueryPreferredFormat" => {
                out(img, b, 16)?.copy_from_slice(&MEDIA_TIME);
                return Ok(0);
            }
            "SetTimeFormat" => {
                return if guid_at(img, b)? == MEDIA_TIME {
                    Ok(0)
                } else {
                    Err(INVALID)
                };
            }
            _ => {}
        }
        let duration = self.duration()?;
        match op {
            "GetCapabilities" => put32(img, b, CAPS),
            "CheckCapabilities" => {
                let requested = u32::from_le_bytes(read(img, b, 4)?.try_into().unwrap());
                let available = requested & CAPS;
                put32(img, b, available)?;
                if available == 0 {
                    return Err(0x80004005);
                }
                Ok(u64::from(requested != available))
            }
            "GetDuration" => put64(img, b, duration),
            "GetStopPosition" => put64(img, b, self.stop),
            "GetCurrentPosition" => put64(img, b, self.position),
            "GetPositions" => positions(img, b, c, self.position, self.stop),
            "GetAvailable" => positions(img, b, c, 0, duration),
            "ConvertTimeFormat" => {
                let format = |ptr| {
                    if ptr == 0 {
                        Ok(MEDIA_TIME)
                    } else {
                        guid_at(img, ptr)
                    }
                };
                let src = format(arg(img, cpu, 5)?)?;
                let dest = format(c)?;
                if (d as i64) < 0 {
                    return Err(INVALID);
                }
                let video = self.media()?;
                let value = match (src, dest) {
                    (MEDIA_TIME, MEDIA_TIME) | (FRAME, FRAME) => d,
                    (MEDIA_TIME, FRAME) => video.seek(d),
                    (FRAME, MEDIA_TIME) if d <= video.frames() => video.time(d),
                    _ => return Err(INVALID),
                };
                put64(img, b, value)
            }
            "SetPositions" => {
                let current_flags = c as u32;
                let stop_flags = arg(img, cpu, 5)? as u32;
                let mut current = position(img, b, current_flags, self.position, None, duration)?;
                if current_flags & 4 != 0 {
                    current = self.media()?.time(self.media()?.seek(current));
                }
                let stop = position(img, d, stop_flags, self.stop, Some(current), duration)?;
                if stop < current {
                    return Err(INVALID);
                }
                self.seek(current, stop)?;
                if current_flags & RETURN_TIME != 0 {
                    put64(img, b, current)?;
                }
                if stop_flags & RETURN_TIME != 0 {
                    put64(img, d, stop)?;
                }
                Ok(0)
            }
            "SetRate" | "put_Rate" if rate == 1.0 => Ok(0),
            "GetRate" | "get_Rate" => put64(img, b, 1f64.to_bits()),
            "GetPreroll" | "get_PrerollTime" => put64(img, b, 0),
            "get_Duration" => put64(img, b, (duration as f64 / TICKS).to_bits()),
            "get_CurrentPosition" => put64(img, b, (self.position as f64 / TICKS).to_bits()),
            "get_StopTime" => put64(img, b, (self.stop as f64 / TICKS).to_bits()),
            "put_CurrentPosition" | "put_StopTime" => {
                if !rate.is_finite() {
                    return Err(INVALID);
                }
                let ticks = ((rate * TICKS).round() as u64).min(duration);
                let (start, end) = if op == "put_CurrentPosition" {
                    (ticks, self.stop)
                } else {
                    (self.position, ticks)
                };
                if end < start {
                    return Err(INVALID);
                }
                self.seek(start, end)
            }
            "CanSeekForward" | "CanSeekBackward" => put32(img, b, u32::MAX),
            _ => Err(NOT_IMPL),
        }
    }
}
