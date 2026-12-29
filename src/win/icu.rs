// ICU calendar subset used by the C++ standard library. Wine imports ICU's
// calendar API. Use the platform zoneinfo database, keeping all handles and
// pointers in guest space.
use super::*;
use jiff::{
    Timestamp,
    tz::{self, TimeZone},
};

const ILLEGAL: i32 = 1;
const UNSUPPORTED: i32 = 16;
const OVERFLOW: i32 = 15;

#[derive(Default)]
pub(super) struct Calendars {
    open: BTreeMap<u64, (TimeZone, Timestamp)>,
    enums: BTreeMap<u64, Enumeration>,
    version: u64,
}

struct Enumeration {
    names: Vec<String>,
    position: usize,
    buf: u64,
}

fn set32(img: &mut Image, ptr: u64, value: i32) -> Result<()> {
    let i = img.writable(ptr, 4)?;
    img.mem[i..i + 4].copy_from_slice(&value.to_le_bytes());
    Ok(())
}

fn zone_name(img: &Image, ptr: u64, len: i32) -> Result<String> {
    if len < 0 {
        return string(img, ptr, true);
    }
    if len > 255 {
        return Ok(String::new());
    }
    let size = len as usize * 2;
    let p = img.offset(ptr, size)?;
    let units: Vec<_> = img.mem[p..p + size]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|v| u16::from_le_bytes(*v))
        .collect();
    Ok(String::from_utf16_lossy(&units))
}

fn output(img: &mut Image, ptr: u64, cap: i32, status: u64, text: &str) -> Result<u64> {
    if cap < 0 || ptr == 0 && cap != 0 {
        set32(img, status, ILLEGAL)?;
        return Ok(0);
    }
    let n = paths::units(text, true);
    let cap = cap as usize;
    if cap > n {
        paths::write(img, ptr, text, true, n)?;
    } else {
        if cap > 0 {
            let p = img.writable(ptr, cap * 2)?;
            for (slot, unit) in img.mem[p..p + cap * 2]
                .as_chunks_mut::<2>()
                .0
                .iter_mut()
                .zip(text.encode_utf16())
            {
                slot.copy_from_slice(&unit.to_le_bytes());
            }
        }
        set32(img, status, if cap == n { -124 } else { OVERFLOW })?;
    }
    Ok(n as u64)
}

fn field(zone: &TimeZone, ts: Timestamp, kind: u32) -> Option<i32> {
    let dt = ts.to_zoned(zone.clone());
    Some(match kind {
        0 => i32::from(dt.year() > 0),
        1 => dt.year().into(),
        2 => i32::from(dt.month()) - 1,
        5 => dt.day().into(),
        6 => dt.day_of_year().into(),
        7 => dt.weekday().to_sunday_one_offset().into(),
        9 => i32::from(dt.hour() >= 12),
        10 => i32::from(dt.hour() % 12),
        11 => dt.hour().into(),
        12 => dt.minute().into(),
        13 => dt.second().into(),
        14 => dt.millisecond().into(),
        15 | 16 => {
            let info = zone.to_offset_info(ts);
            let seconds = info.offset().seconds();
            let standard = if info.dst().is_dst() {
                zone.preceding(ts)
                    .take(8)
                    .find(|t| !t.dst().is_dst())
                    .map_or(seconds, |t| t.offset().seconds())
            } else {
                seconds
            };
            1000 * if kind == 15 {
                standard
            } else {
                seconds - standard
            }
        }
        _ => return None,
    })
}

impl System {
    pub(super) fn calendar(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let stack = |n: u64| img.read64(cpu.gpr[4] + n);
        let status = match op {
            "ucal_close" => {
                if self.calendars.open.remove(&a).is_some() {
                    self.free(a);
                }
                return Ok(0);
            }
            "uenum_close" => {
                if let Some(Enumeration { buf, .. }) = self.calendars.enums.remove(&a) {
                    self.free(buf);
                    self.free(a);
                }
                return Ok(0);
            }
            "ucal_open" => stack(40)?,
            "ucal_getCanonicalTimeZoneID" | "ucal_getTimeZoneDisplayName" => stack(48)?,
            "ucal_getTimeZoneTransitionDate" | "ucal_openTimeZoneIDEnumeration" => d,
            "ucal_getTZDataVersion" => a,
            "uenum_count" => b,
            _ => c,
        };
        if status == 0 {
            return Ok(0);
        }
        let p = img.offset(status, 4)?;
        if i32::from_le_bytes(img.mem[p..p + 4].try_into().unwrap()) > 0 {
            return Ok(0);
        }
        let invalid = |img: &mut Image| {
            set32(img, status, ILLEGAL)?;
            Ok(0)
        };
        match op {
            "ucal_getTZDataVersion" => {
                if self.calendars.version == 0 {
                    let version = std::fs::read_to_string("/usr/share/zoneinfo/tzdata.zi")
                        .ok()
                        .and_then(|s| {
                            s.lines()
                                .next()?
                                .strip_prefix("# version ")
                                .map(str::to_owned)
                        })
                        .filter(|s| s.len() <= 16 && s.is_ascii())
                        .unwrap_or_else(|| "system".to_owned());
                    let ptr = self.alloc(img, version.len() as u64 + 1)?;
                    paths::write(img, ptr, &version, false, version.len())?;
                    self.calendars.version = ptr;
                }
                Ok(self.calendars.version)
            }
            "ucal_getDefaultTimeZone" => output(
                img,
                a,
                b as i32,
                status,
                TimeZone::system().iana_name().unwrap_or("Etc/UTC"),
            ),
            "ucal_getCanonicalTimeZoneID" => {
                let sys = stack(40)?;
                if a == 0 {
                    return invalid(img);
                }
                let name = zone_name(img, a, b as i32)?;
                let Ok(zone) = TimeZone::get(&name) else {
                    return invalid(img);
                };
                if sys != 0 {
                    let p = img.writable(sys, 1)?;
                    img.mem[p] = 1;
                }
                let id = match name.as_str() {
                    "UTC" | "Etc/UTC" | "Etc/UCT" => "Etc/UTC",
                    "GMT" => "Etc/GMT",
                    _ => zone.iana_name().unwrap_or(&name),
                };
                output(img, c, d as i32, status, id)
            }
            "ucal_open" => {
                let tz = if a == 0 {
                    TimeZone::system()
                } else {
                    let name = zone_name(img, a, b as i32)?;
                    TimeZone::get(&name).unwrap_or(TimeZone::UTC)
                };
                let h = self.alloc(img, 8)?;
                self.calendars.open.insert(h, (tz, Timestamp::now()));
                Ok(h)
            }
            "ucal_openTimeZoneIDEnumeration" => {
                if a as u32 > 2 {
                    return invalid(img);
                }
                if b != 0 || c != 0 {
                    set32(img, status, UNSUPPORTED)?;
                    return Ok(0);
                }
                let mut names: Vec<_> = tz::db().available().map(|n| n.to_string()).collect();
                names.sort_unstable();
                let buf = self.alloc(img, 512)?;
                let h = self.alloc(img, 8)?;
                self.calendars.enums.insert(
                    h,
                    Enumeration {
                        names,
                        position: 0,
                        buf,
                    },
                );
                Ok(h)
            }
            "uenum_count" | "uenum_unext" => {
                let Some(Enumeration {
                    names,
                    position,
                    buf,
                }) = self.calendars.enums.get_mut(&a)
                else {
                    return invalid(img);
                };
                if op == "uenum_count" {
                    return Ok(names.len() as u64);
                }
                let Some(name) = names.get(*position) else {
                    return Ok(0);
                };
                if b != 0 {
                    set32(img, b, name.len() as i32)?;
                }
                *position += 1;
                output(img, *buf, 256, status, name)?;
                Ok(*buf)
            }
            _ => {
                let cap = if op == "ucal_getTimeZoneDisplayName" {
                    stack(40)? as i32
                } else {
                    0
                };
                let Some((zone, ts)) = self.calendars.open.get_mut(&a) else {
                    return invalid(img);
                };
                match op {
                    "ucal_setMillis" => {
                        let ms = f64::from_bits(cpu.ymm[1][0]);
                        if !ms.is_finite() {
                            return invalid(img);
                        }
                        let Ok(next) = Timestamp::from_millisecond(ms as i64) else {
                            return invalid(img);
                        };
                        *ts = next;
                        Ok(0)
                    }
                    "ucal_get" => match field(zone, *ts, b as u32) {
                        Some(v) => Ok(v as u32 as u64),
                        None => invalid(img),
                    },
                    "ucal_getTimeZoneDisplayName" => {
                        if b as u32 > 3 {
                            return invalid(img);
                        }
                        let info = zone.to_offset_info(*ts);
                        let transition = if info.dst().is_dst() == (b as u32 >= 2) {
                            None
                        } else {
                            zone.following(*ts)
                                .take(4)
                                .find(|t| t.dst().is_dst() == (b as u32 >= 2))
                        };
                        output(
                            img,
                            d,
                            cap,
                            status,
                            transition
                                .as_ref()
                                .map_or(info.abbreviation(), |t| t.abbreviation()),
                        )
                    }
                    "ucal_getTimeZoneTransitionDate" => {
                        if b as u32 > 3 || c == 0 {
                            return invalid(img);
                        }
                        let shift = match b as u32 {
                            1 => -1,
                            3 => 1,
                            _ => 0,
                        };
                        let pivot =
                            Timestamp::from_millisecond(ts.as_millisecond() + shift).unwrap_or(*ts);
                        let next = if (b as u32) < 2 {
                            zone.following(pivot).next()
                        } else {
                            zone.preceding(pivot).next()
                        };
                        if let Some(t) = next {
                            img.put64(c, (t.timestamp().as_millisecond() as f64).to_bits())?;
                            Ok(1)
                        } else {
                            Ok(0)
                        }
                    }
                    _ => unreachable!(),
                }
            }
        }
    }
}
