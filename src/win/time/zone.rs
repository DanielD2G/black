use super::*;
use jiff::{Timestamp, civil::DateTime, tz::TimeZone};
use std::sync::LazyLock;

type Date = [u16; 8];

pub(in crate::win) struct Zone {
    pub key: &'static str,
    pub tz: TimeZone,
}

fn rows() -> impl Iterator<Item = (&'static str, &'static str)> {
    include_str!("zones.tsv")
        .lines()
        .filter_map(|line| line.split_once('\t'))
}

fn representative(names: &str) -> Option<TimeZone> {
    names
        .split_ascii_whitespace()
        .find_map(|s| TimeZone::get(s).ok())
}

fn by_key(key: &str) -> Option<Zone> {
    let (key, names) = rows().find(|(k, _)| k.eq_ignore_ascii_case(key))?;
    Some(Zone {
        key,
        tz: representative(names)?,
    })
}

fn representatives() -> std::slice::Iter<'static, Zone> {
    static ALL: LazyLock<Vec<Zone>> = LazyLock::new(|| {
        rows()
            .filter_map(|(key, names)| {
                Some(Zone {
                    key,
                    tz: representative(names)?,
                })
            })
            .collect()
    });
    ALL.iter()
}

// Cities sharing a Windows key need not share every year of their history.
pub(in crate::win) fn zones() -> impl Iterator<Item = &'static Zone> {
    representatives().map(|z| if z.key == MACHINE.key { &*MACHINE } else { z })
}

pub(super) fn identify(tz: TimeZone) -> Zone {
    if let Some(name) = tz.iana_name()
        && let Some((key, _)) = rows().find(|(_, list)| {
            list.split_ascii_whitespace()
                .any(|s| s.eq_ignore_ascii_case(name))
        })
    {
        return Zone { key, tz };
    }
    // A local TZif file or an IANA zone newer than CLDR may have no Windows key.
    let now = Timestamp::now().as_second();
    let samples: [_; 12] = std::array::from_fn(|i| {
        let t = Timestamp::from_second(now + i as i64 * 30 * 86400).unwrap();
        (t, tz.to_offset(t).seconds())
    });
    let key = representatives()
        .min_by_key(|z| {
            samples
                .iter()
                .map(|&(t, offset)| (offset - z.tz.to_offset(t).seconds()).abs())
                .sum::<i32>()
        })
        .map_or("UTC", |z| z.key);
    Zone { key, tz }
}

pub(in crate::win) static MACHINE: LazyLock<Zone> = LazyLock::new(|| identify(TimeZone::system()));

/// Between UTC and local file times, always with the difference of now.
pub(in crate::win) fn shift(image: &mut Image, from: u64, to: u64, local: bool) -> Result<u64> {
    let seconds = MACHINE.tz.to_offset(Timestamp::now()).seconds();
    let distance = i64::from(if local { seconds } else { -seconds }) * 10_000_000;
    let ticks = image.read64(from)?;
    image.put64(to, ticks.wrapping_add_signed(distance))?;
    Ok(1)
}

#[derive(Default, Clone, PartialEq)]
pub(in crate::win) struct Rule {
    pub bias: i32,
    pub standard: Date,
    pub daylight: Date,
    pub delta: i32,
}

fn transition(dt: DateTime) -> Date {
    let week = if dt.day() + 7 > dt.days_in_month() {
        5
    } else {
        (dt.day() - 1) / 7 + 1
    };
    [
        0,
        dt.month() as u16,
        dt.weekday().to_sunday_zero_offset() as u16,
        week as u16,
        dt.hour() as u16,
        dt.minute() as u16,
        dt.second() as u16,
        0,
    ]
}

pub(super) fn rule(tz: &TimeZone, year: i16) -> Rule {
    let start = jiff::civil::date(year, 1, 1)
        .at(0, 0, 0, 0)
        .to_zoned(tz.clone())
        .unwrap()
        .timestamp();
    let mut before = tz.to_offset(start);
    let mut changes = 0;
    let mut rule = Rule {
        bias: -before.seconds() / 60,
        ..Default::default()
    };
    // Windows records local wall time immediately before each clock change.
    for change in tz.following(start) {
        let dt = before.to_datetime(change.timestamp());
        if dt.year() > year {
            break;
        }
        let after = change.offset();
        if after != before {
            changes += 1;
            if change.dst().is_dst() {
                rule.daylight = transition(dt);
                rule.bias = -before.seconds() / 60;
                rule.delta = (before.seconds() - after.seconds()) / 60;
            } else {
                rule.standard = transition(dt);
                rule.bias = -after.seconds() / 60;
            }
        }
        before = after;
    }
    if changes != 2 || rule.standard[1] == 0 || rule.daylight[1] == 0 {
        // A TZI can represent only a pair. Keep the active offset for an
        // exceptional year. Named conversions still use every transition.
        if changes != 0 {
            let now = Timestamp::now();
            let offset = if tz.to_datetime(now).year() == year {
                tz.to_offset(now)
            } else {
                before
            };
            rule.bias = -offset.seconds() / 60;
        }
        rule.standard = [0; 8];
        rule.daylight = [0; 8];
        rule.delta = 0;
    }
    rule
}

fn date_bytes(date: Date) -> [u8; 16] {
    let mut out = [0; 16];
    for (slot, n) in out.as_chunks_mut::<2>().0.iter_mut().zip(date) {
        *slot = n.to_le_bytes();
    }
    out
}

impl Rule {
    pub fn registry(&self) -> Vec<u8> {
        let mut data = vec![0; 44];
        data[..4].copy_from_slice(&self.bias.to_le_bytes());
        data[8..12].copy_from_slice(&self.delta.to_le_bytes());
        data[12..28].copy_from_slice(&date_bytes(self.standard));
        data[28..44].copy_from_slice(&date_bytes(self.daylight));
        data
    }

    fn write(
        &self,
        image: &mut Image,
        out: u64,
        names: &[String; 2],
        key: Option<&str>,
    ) -> Result<()> {
        let size = if key.is_some() { 432 } else { 172 };
        let p = image.writable(out, size)?;
        let data = &mut image.mem[p..p + size];
        data.fill(0);
        data[..4].copy_from_slice(&self.bias.to_le_bytes());
        data[68..84].copy_from_slice(&date_bytes(self.standard));
        data[152..168].copy_from_slice(&date_bytes(self.daylight));
        data[168..172].copy_from_slice(&self.delta.to_le_bytes());
        paths::write(image, out + 4, &names[0], true, names[0].len())?;
        paths::write(image, out + 88, &names[1], true, names[1].len())?;
        if let Some(key) = key {
            paths::write(image, out + 172, key, true, key.len())?;
        }
        Ok(())
    }
}

impl Zone {
    pub fn names(&self) -> [String; 2] {
        let standard = match self.key {
            "UTC" => "Coordinated Universal Time",
            key => key,
        };
        [
            standard.to_owned(),
            standard.replace("Standard", "Daylight"),
        ]
    }

    pub fn current(&self) -> (Rule, u64) {
        let t = Timestamp::now();
        let r = rule(&self.tz, self.tz.to_datetime(t).year());
        let id = if r.delta == 0 {
            0
        } else if self.tz.to_offset_info(t).dst().is_dst() {
            2
        } else {
            1
        };
        (r, id)
    }

    // The guest registry exposes the history from the Unix epoch through next year.
    pub fn history(&self) -> Option<(i16, Vec<Rule>)> {
        let end = self.tz.to_datetime(Timestamp::now()).year() + 1;
        let rules: Vec<_> = (1970..=end).map(|y| rule(&self.tz, y)).collect();
        rules
            .windows(2)
            .any(|r| r[0] != r[1])
            .then_some((1970, rules))
    }
}

fn dynamic(image: &Image, ptr: u64) -> Result<Option<Zone>> {
    let p = image.offset(ptr, 432)?;
    if image.mem[p + 428] != 0 {
        return Ok(None);
    }
    let text: Vec<_> = image.mem[p + 172..p + 428]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|u| u16::from_le_bytes(*u))
        .take_while(|&c| c != 0)
        .collect();
    let key = String::from_utf16_lossy(&text);
    if key.eq_ignore_ascii_case(MACHINE.key) {
        return Ok(Some(Zone {
            key: MACHINE.key,
            tz: MACHINE.tz.clone(),
        }));
    }
    Ok(by_key(&key))
}

fn invalid(image: &mut Image) -> Result<u64> {
    set_error(image, 87)?;
    Ok(0)
}

pub(in crate::win) fn call(image: &mut Image, cpu: &Cpu, op: &str) -> Result<u64> {
    let [a, b, c] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
    match op {
        "GetTimeZoneInformation" | "GetDynamicTimeZoneInformation" => {
            if a == 0 {
                invalid(image)?;
                return Ok(u32::MAX.into());
            }
            let (r, id) = MACHINE.current();
            r.write(
                image,
                a,
                &MACHINE.names(),
                op.starts_with("GetDynamic").then_some(MACHINE.key),
            )?;
            Ok(id)
        }
        "EnumDynamicTimeZoneInformation" => {
            if b == 0 {
                return Ok(87);
            }
            let Some(z) = zones().nth(a as u32 as usize) else {
                return Ok(259);
            };
            z.current().0.write(image, b, &z.names(), Some(z.key))?;
            Ok(0)
        }
        "GetDynamicTimeZoneInformationEffectiveYears" => {
            if a == 0 || b == 0 || c == 0 {
                return Ok(87);
            }
            let Some((first, rules)) = dynamic(image, a)?.and_then(|z| z.history()) else {
                return Ok(2);
            };
            image.put32(b, first as u32)?;
            image.put32(c, first as u32 + rules.len() as u32 - 1)?;
            Ok(0)
        }
        "GetTimeZoneInformationForYear" => {
            let year = a as u16;
            if c == 0 || !(1601..=9998).contains(&year) {
                return invalid(image);
            }
            let zone = if b == 0 { None } else { dynamic(image, b)? };
            if b != 0 && zone.is_none() {
                let p = image.offset(b, 432)?;
                let q = image.writable(c, 172)?;
                let disabled = image.mem[p + 428] != 0;
                image.mem.copy_within(p..p + 172, q);
                if disabled {
                    image.mem[q + 68..q + 84].fill(0);
                    image.mem[q + 152..q + 172].fill(0);
                }
            } else {
                let z = zone.as_ref().unwrap_or(&MACHINE);
                rule(&z.tz, year as i16).write(image, c, &z.names(), None)?;
            }
            Ok(1)
        }
        _ => {
            if b == 0 || c == 0 {
                return invalid(image);
            }
            let p = image.offset(b, 16)?;
            let Some(ticks) = file_time(image.mem[p..p + 16].try_into().unwrap()) else {
                return invalid(image);
            };
            let local = op.starts_with("System");
            let zone = if a != 0 && op.ends_with("Ex") {
                dynamic(image, a)?
            } else {
                None
            };
            if a == 0 && local {
                return store(
                    image,
                    c,
                    super::local(
                        (ticks / 10000000) as i64 - 11644473600,
                        (ticks / 10000 % 1000) as u16,
                    ),
                );
            }
            let result = if a == 0 || zone.is_some() {
                let z = zone.as_ref().unwrap_or(&MACHINE);
                convert(&z.tz, ticks, local)
            } else {
                let p = image.offset(a, if op.ends_with("Ex") { 432 } else { 172 })?;
                custom(
                    &image.mem[p..],
                    ticks,
                    local,
                    op.ends_with("Ex") && image.mem[p + 428] != 0,
                )
            };
            store(image, c, result.and_then(system_time))
        }
    }
}

fn convert(tz: &TimeZone, ticks: u64, local: bool) -> Option<u64> {
    let t = Timestamp::from_millisecond((ticks / 10000) as i64 - 11644473600000).ok()?;
    let output = if local {
        TimeZone::UTC.to_timestamp(tz.to_datetime(t)).ok()?
    } else {
        tz.to_timestamp(TimeZone::UTC.to_datetime(t)).ok()?
    };
    u64::try_from(output.as_millisecond() + 11644473600000)
        .ok()?
        .checked_mul(10000)
}

fn boundary(year: u16, bytes: &[u8]) -> Option<u64> {
    let mut fields: Date =
        std::array::from_fn(|i| u16::from_le_bytes([bytes[2 * i], bytes[2 * i + 1]]));
    if fields[0] == 0 {
        let [_, _, weekday, week, ..] = fields;
        if weekday > 6 || !(1..=5).contains(&week) {
            return None;
        }
        fields[0] = year;
        fields[3] = 1;
        let first = system_time(file_time(&date_bytes(fields))?)?[2];
        fields[3] = 1 + (weekday + 7 - first) % 7 + (week - 1) * 7;
        if week == 5 && file_time(&date_bytes(fields)).is_none() {
            fields[3] -= 7;
        }
    }
    file_time(&date_bytes(fields))
}

fn custom(data: &[u8], ticks: u64, local: bool, disabled: bool) -> Option<u64> {
    let minutes = |p: usize| i32::from_le_bytes(data[p..p + 4].try_into().unwrap()) as i64;
    let bias = |p| (minutes(0) + minutes(p)).checked_mul(600_000_000);
    let standard = bias(84)?;
    let shift = if disabled || (data[70..72] == [0, 0] && data[154..156] == [0, 0]) {
        standard
    } else {
        let daylight = bias(168)?;
        let year = system_time(if local {
            ticks.checked_add_signed(-standard)?
        } else {
            ticks
        })?[0];
        let start = boundary(year, &data[152..168])?.checked_add_signed(if local {
            standard
        } else {
            standard - daylight
        })?;
        let end =
            boundary(year, &data[68..84])?.checked_add_signed(if local { daylight } else { 0 })?;
        // At a skipped or repeated wall time Windows uses the pre-transition offset.
        let summer = if start < end {
            ticks >= start && ticks < end
        } else {
            ticks >= start || ticks < end
        };
        if summer { daylight } else { standard }
    };
    ticks.checked_add_signed(if local { -shift } else { shift })
}
