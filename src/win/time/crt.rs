use super::*;
use jiff::{Timestamp, tz::TimeZone};

pub(in crate::win) struct Crt {
    base: u64,
    pub tz: Option<TimeZone>,
    pub names: [String; 2],
}

pub(in crate::win) fn variable(op: &str) -> Option<u64> {
    Some(match op {
        "_timezone" => 0,
        "_daylight" => 4,
        "_dstbias" => 8,
        "_tzname" => 16,
        "_wtzname" => 32,
        _ => return None,
    })
}

fn parse(s: &str) -> Option<TimeZone> {
    // MSVCRT uses US rules for the three-letter summer name in TZ.
    if s.as_bytes()
        .get(3)
        .is_some_and(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-'))
    {
        return TimeZone::posix(s)
            .or_else(|_| TimeZone::posix(&format!("{s},M3.2.0,M11.1.0")))
            .ok();
    }
    TimeZone::get(s).ok()
}

impl Crt {
    fn new(base: u64, value: Option<&str>, img: &mut Image) -> Result<Self> {
        let tz = value.and_then(parse);
        let machine = &*zone::MACHINE;
        let mut names = machine.names();
        let (bias, delta) = if let Some(tz) = &tz {
            let now = Timestamp::now();
            let year = tz.to_datetime(now).year();
            let first = jiff::civil::date(year, 1, 1)
                .at(0, 0, 0, 0)
                .to_zoned(tz.clone())
                .unwrap()
                .timestamp();
            let info = tz.to_offset_info(first);
            let mut offset = [info.offset().seconds(); 2];
            names = [info.abbreviation().to_string(), String::new()];
            names[usize::from(info.dst().is_dst())] = info.abbreviation().to_string();
            for t in tz
                .following(first)
                .take_while(|t| tz.to_datetime(t.timestamp()).year() == year)
            {
                let index = usize::from(t.dst().is_dst());
                offset[index] = t.offset().seconds();
                names[index] = t.abbreviation().to_string();
            }
            (
                -offset[0],
                if names[1].is_empty() {
                    0
                } else {
                    offset[0] - offset[1]
                },
            )
        } else {
            let r = machine.current().0;
            (r.bias * 60, r.delta * 60)
        };
        img.put32(base, bias as u32)?;
        img.put32(base + 4, u32::from(delta != 0))?;
        img.put32(base + 8, delta as u32)?;
        for (i, name) in names.iter_mut().enumerate() {
            name.truncate(63);
            for wide in [false, true] {
                let slot = base + 16 + u64::from(wide) * 16;
                let text = base + 48 + 192 * i as u64 + u64::from(wide) * 64;
                img.put64(slot + 8 * i as u64, text)?;
                paths::write(img, text, name, wide, paths::units(name, wide))?;
            }
        }
        Ok(Self { base, tz, names })
    }
}

impl System {
    pub(in crate::win) fn crt_zone(&mut self, img: &mut Image, refresh: bool) -> Result<&Crt> {
        if refresh || self.crt_zone.is_none() {
            let base = match &self.crt_zone {
                Some(old) => old.base,
                None => self.alloc(img, 48 + 2 * 192)?,
            };
            let value = self.environment.get("TZ").map(|v| v.data.as_str());
            self.crt_zone = Some(Box::new(Crt::new(base, value, img)?));
        }
        Ok(self.crt_zone.as_ref().unwrap())
    }

    pub(in crate::win) fn zone_variable(&mut self, img: &mut Image, offset: u64) -> Result<u64> {
        Ok(self.crt_zone(img, false)?.base + offset)
    }

    pub(in crate::win) fn zone_call(
        &mut self,
        img: &mut Image,
        cpu: &Cpu,
        op: &str,
    ) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let zone = self.crt_zone(img, op == "_tzset")?;
        let fail = |img: &mut Image, code: u32| {
            convert::errno(img, code)?;
            Ok(u64::from(code))
        };
        if op == "_tzset" {
            return Ok(0);
        }
        if op.starts_with("__") {
            return Ok(zone.base + variable(&op[1..]).ok_or("unknown time variable")?);
        }
        if a == 0 {
            return fail(img, EINVAL);
        }
        match op {
            "_get_tzname" | "_get_wtzname" => {
                let wide = op == "_get_wtzname";
                if d as u32 > 1 || (b == 0) != (c == 0) {
                    return fail(img, EINVAL);
                }
                let name = &zone.names[d as u32 as usize];
                let n = paths::units(name, wide);
                img.put64(a, n as u64 + 1)?;
                if b != 0 {
                    if c <= n as u64 {
                        paths::write(img, b, "", wide, 0)?;
                        return fail(img, ERANGE);
                    }
                    paths::write(img, b, name, wide, n)?;
                }
            }
            _ => {
                let offset = match op {
                    "_get_timezone" => 0,
                    "_get_daylight" => 4,
                    _ => 8,
                };
                img.put32(a, img.read32(zone.base + offset)?)?;
            }
        }
        Ok(0)
    }
}

pub(super) fn local(t: &mut libc::tm, sec: i64, tz: &TimeZone) -> Option<i64> {
    let stamp = Timestamp::from_second(sec).ok()?;
    let info = tz.to_offset_info(stamp);
    let offset = info.offset().seconds();
    let wall = sec + i64::from(offset);
    if unsafe { libc::gmtime_r(&wall, t) }.is_null() {
        return None;
    }
    t.tm_isdst = i32::from(info.dst().is_dst());
    t.tm_gmtoff = offset.into();
    Some(sec)
}

pub(super) fn mktime(t: &mut libc::tm, tz: &TimeZone) -> Option<i64> {
    let summer = t.tm_isdst;
    let stamp = Timestamp::from_second(unsafe { libc::timegm(t) }).ok()?;
    let dt = TimeZone::UTC.to_datetime(stamp);
    let amb = tz.to_ambiguous_timestamp(dt);
    let sec = if summer < 0 {
        amb.compatible().ok()?
    } else {
        let earlier = amb.earlier().ok()?;
        if tz.to_offset_info(earlier).dst().is_dst() == (summer > 0) {
            earlier
        } else {
            amb.later().ok()?
        }
    };
    local(t, sec.as_second(), tz)
}
