#[cfg(black_mac_vulkan)]
use super::super::state;
#[cfg(not(black_mac_vulkan))]
#[allow(dead_code)]
#[path = "../src/win/d3d12/pipeline/state.rs"]
mod state;
use state::{Fixed, State};
use std::collections::BTreeMap;
use std::io::{self, BufRead};

#[derive(Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Record {
    pub fixed: State,
    pub colors: Vec<(u32, [u32; 10])>,
}

pub fn parse(text: &str) -> Result<Option<Record>, String> {
    let text = text.trim();
    let (raw, len, mrt) = if let Some(raw) = text.strip_prefix("compat pso12-v4 ") {
        (raw, 45, true)
    } else if let Some(raw) = text.strip_prefix("compat pso12-v3 ") {
        (raw, 45, false)
    } else if let Some(raw) = text.strip_prefix("compat pso12-v2 ") {
        (raw, 43, false)
    } else if let Some(raw) = text.strip_prefix("compat pso12-v1 ") {
        (raw, 41, false)
    } else {
        return Ok(None);
    };
    let mut words = raw.split_ascii_whitespace();
    let mut field = || -> Result<u32, String> {
        let token = words.next().ok_or("incomplete record")?;
        if token.len() > 8 {
            return Err("oversize field".into());
        }
        u32::from_str_radix(token, 16).map_err(|_| "malformed field".into())
    };
    let mut data = [0u32; 45];
    for v in &mut data[..len] {
        *v = field()?;
    }
    let mut colors = Vec::new();
    if mrt {
        if !(2..=8).contains(&data[34]) {
            return Err("invalid MRT count".into());
        }
        let shared: [u32; 10] = data[8..18].try_into().unwrap();
        colors.push((data[35], shared));
        for _ in 1..data[34] {
            let format = field()?;
            let mut blend = shared;
            if data[7] == 1 {
                for v in &mut blend {
                    *v = field()?;
                }
            }
            colors.push((format, blend));
        }
    }
    if words.next().is_some() {
        return Err("extra fields".into());
    }
    if len == 41 && data[30] != 0 {
        data[41..43].fill(u32::MAX);
    }
    Ok(Some(Record {
        fixed: State(data),
        colors,
    }))
}

impl Record {
    pub fn missing(&self) -> Option<&'static str> {
        if self.fixed.0[41..43] == [u32::MAX; 2] {
            Some("depth state (write mask and comparison unavailable)")
        } else if self.fixed.0[31] != 0 && self.fixed.0[43] == 0 {
            Some("stencil state (operations and masks unavailable)")
        } else if (2..=8).contains(&self.fixed.0[34]) && self.colors.is_empty() {
            Some("MRT state (secondary formats and blend unavailable)")
        } else {
            None
        }
    }

    pub fn corroborates(&self, older: &Record) -> bool {
        let len = if older.fixed.0[41..43] == [u32::MAX; 2] {
            41
        } else if older.fixed.0[31] != 0 && older.fixed.0[43] == 0 {
            43
        } else {
            45
        };
        self.missing().is_none() && self.fixed.0[..len] == older.fixed.0[..len]
    }
}

fn main() -> Result<std::process::ExitCode, String> {
    let mut unique = BTreeMap::<Record, Vec<usize>>::new();
    for (n, line) in io::stdin().lock().lines().enumerate() {
        let line = line.map_err(|e| e.to_string())?;
        if let Some(value) = parse(&line).map_err(|e| format!("line {}: {e}", n + 1))? {
            unique.entry(value).or_default().push(n + 1);
        }
    }
    if unique.is_empty() {
        return Err("no D3D12 fixed state records".into());
    }
    let mut failures = 0;
    let machine = std::env::var_os("BLACK_PSO_RECORDS").is_some();
    for (index, (record, lines)) in unique.iter().enumerate() {
        let repeats = lines.len();
        if machine {
            print!("lines={lines:?} ");
        }
        let state = record.fixed;
        print!("state={} repeats={repeats} ", index + 1);
        if let Some(reason) = record.missing() {
            // Old traces cannot identify one particular completion. Only report
            // coverage when every matching full capture passed independently.
            let mut matching = unique
                .keys()
                .filter(|other| other.corroborates(record))
                .peekable();
            if matching.peek().is_some()
                && matching.all(|r| r.fixed.validate_colors(&r.colors, true).is_ok())
            {
                println!("accepted captured variants of incomplete {reason}");
            } else {
                println!("incomplete {reason}");
                failures += 1;
            }
            continue;
        }
        match state
            .validate_colors(&record.colors, true)
            .map(|(fixed, _)| fixed)
        {
            Ok(Fixed {
                bias,
                samples,
                format,
                cull,
                lines,
                depth_clamp,
                ccw,
                color,
                depth,
                stencil,
                ..
            }) => {
                let patches = state.0[33] == 4;
                println!(
                    "accepted targets={} format={format} cull={cull} ccw={ccw} color={color} depth={depth} samples={samples} stencil={:#x} masks={:#x} lines={lines} patches={patches} depth_clamp={depth_clamp} bias={} slope={}",
                    state.0[34],
                    stencil.ops,
                    stencil.masks,
                    bias.constant,
                    f32::from_bits(bias.slope)
                )
            }
            Err(fields) => {
                failures += 1;
                print!("rejected");
                for (name, v) in fields {
                    print!(" {name}={v:#x}");
                }
                if !record.colors.is_empty() {
                    print!(" independent={}", state.0[7]);
                    for (i, (format, blend)) in record.colors.iter().enumerate() {
                        print!(" rtv{i}={format} mask{i}={:#x}", blend[9]);
                        if blend[0] != 0 {
                            print!(" blend{i}={}:{:?}", blend[0], &blend[2..8]);
                        }
                        if blend[1] != 0 {
                            print!(" logic{i}={}:{}", blend[1], blend[8]);
                        }
                    }
                }
                println!();
            }
        }
    }
    println!(
        "records={} distinct={} rejected={failures}",
        unique.values().map(Vec::len).sum::<usize>(),
        unique.len()
    );
    Ok(std::process::ExitCode::from(u8::from(failures > 0)))
}

#[test]
fn rejects_truncated_and_extra_data() {
    let r = format!("compat {}", State([0; 45]).record(&[0; 656]));
    assert_eq!(parse(&r).unwrap().unwrap().fixed, State([0; 45]));
    assert!(parse(&r[..r.len() - 2]).is_err());
    assert!(parse(&(r + " 42")).is_err());
    assert_eq!(parse("compat something else").unwrap(), None);
}

#[test]
fn mrt_replay_distinguishes_the_last_slot_and_missing_legacy_fields() {
    let mut desc = [0; 656];
    desc[576] = 8;
    desc[164] = 15;
    for i in 0..8 {
        desc[580 + 4 * i] = 28;
    }
    let line = |b: &[u8]| format!("compat {}", State::read(b).record(b));
    let shared = parse(&line(&desc)).unwrap().unwrap();
    assert_eq!(shared.colors.len(), 8);
    assert!(shared.colors.iter().all(|(f, b)| *f == 28 && b[9] == 15));
    desc[124] = 1;
    desc[608] = 49;
    for (i, field) in [1, 0, 5, 6, 1, 1, 2, 1, 0, 3].into_iter().enumerate() {
        desc[408 + 4 * i] = field;
    }
    let text = line(&desc);
    let full = parse(&text).unwrap().unwrap();
    assert_eq!(full.colors[7], (49, [1, 0, 5, 6, 1, 1, 2, 1, 0, 3]));
    assert!(parse(&text[..text.len() - 2]).is_err());
    assert!(parse(&format!("{text} 0")).is_err());
    let legacy = text
        .split_whitespace()
        .take(47)
        .collect::<Vec<_>>()
        .join(" ");
    assert!(parse(&legacy).is_err());
    let old = parse(&legacy.replace("v4", "v3")).unwrap().unwrap();
    assert_eq!(old.fixed, full.fixed);
    assert!(old.colors.is_empty());
    assert!(old.missing().is_some());
    assert!(full.corroborates(&old));
    assert!(!old.corroborates(&full));
    let mut different = parse(&text).unwrap().unwrap();
    different.fixed.0[34] -= 1;
    assert!(!different.corroborates(&old));
    let mut unique = std::collections::BTreeSet::from([old, full]);
    for p in [444, 416, 608] {
        desc[p] += 1;
        assert!(unique.insert(parse(&line(&desc)).unwrap().unwrap()));
    }
    desc[445] = 0xff;
    assert!(!unique.insert(parse(&line(&desc)).unwrap().unwrap()));
}

#[test]
fn old_depth_records_remain_incomplete() {
    let mut legacy = [0u32; 41];
    let line = |data: [u32; 41]| {
        format!(
            "compat pso12-v1 {}",
            data.map(|v| format!("{v:x}")).join(" ")
        )
    };
    assert_eq!(
        parse(&line(legacy)).unwrap().unwrap().fixed.0[41..43],
        [0, 0]
    );
    legacy[30] = 1;
    legacy[36] = 40;
    assert_eq!(
        parse(&line(legacy)).unwrap().unwrap().fixed.0[41..43],
        [u32::MAX; 2]
    );
    let mut current = [0u32; 45];
    current[..41].copy_from_slice(&legacy);
    current[41..43].copy_from_slice(&[1, 2]);
    let record = State(current);
    assert_eq!(
        parse(&format!("compat {}", record.record(&[0; 656])))
            .unwrap()
            .unwrap()
            .fixed,
        record
    );
}
