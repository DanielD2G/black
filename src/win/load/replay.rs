//! A complete XInput state at each timestamp. The first successful Present
//! anchors the clock, so loading the PE and its assets cannot consume inputs.
use super::super::xinput::BlackPad;
use crate::pe::Result;
use std::io::Read;
use std::time::Instant;

const PHASES: [&str; 5] = ["menu", "slot", "erebo", "route", "end"];
const MAX_BYTES: u64 = 4 << 20;
struct Event {
    ms: u64,
    phase: usize,
    pad: BlackPad,
}

pub(crate) struct Replay {
    events: Vec<Event>,
    next: usize,
    first: Option<Instant>,
    pub(crate) pad: BlackPad,
}

impl Replay {
    pub(crate) fn open(path: &std::ffi::OsStr) -> Result<Self> {
        let mut input = String::new();
        std::fs::File::open(path)
            .and_then(|file| file.take(MAX_BYTES + 1).read_to_string(&mut input))
            .map_err(|e| format!("BLACK_BENCH_FILE: {e}"))?;
        Self::parse(&input)
    }

    fn parse(input: &str) -> Result<Self> {
        if input.len() > MAX_BYTES as usize || !input.is_ascii() {
            return Err("invalid bench file size or encoding".into());
        }
        let mut events = Vec::<Event>::new();
        for (line, row) in input.lines().enumerate() {
            let invalid = || format!("invalid bench event at line {}", line + 1);
            let mut fields = row.split_ascii_whitespace();
            let Some(time) = fields.next() else { continue };
            let ms = time.parse::<u64>().map_err(|_| invalid())?;
            let name = fields.next().ok_or_else(invalid)?;
            let phase = PHASES.iter().position(|s| *s == name).ok_or_else(invalid)?;
            let pad = BlackPad {
                buttons: fields
                    .next()
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(invalid)?,
                lx: fields
                    .next()
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(invalid)?,
                ly: fields
                    .next()
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(invalid)?,
                ..BlackPad::default()
            };
            let ordered = match events.last() {
                Some(old) => {
                    old.phase != 4 && ms >= old.ms && (old.phase..=old.phase + 1).contains(&phase)
                }
                None => ms == 0 && phase == 0,
            };
            if !ordered || fields.next().is_some() || events.len() >= 65536 {
                return Err(invalid());
            }
            events.push(Event { ms, phase, pad });
        }
        if events.last().is_none_or(|e| e.phase != 4) {
            return Err("bench recording must end with end".into());
        }
        Ok(Self {
            events,
            next: 0,
            first: None,
            pad: BlackPad::default(),
        })
    }

    pub(crate) fn advance(&mut self, now: Instant, started: Instant, count: u64) -> (bool, bool) {
        let ms = now
            .duration_since(*self.first.get_or_insert(now))
            .as_millis() as u64;
        let mut cut = false;
        while let Some(event) = self.events.get(self.next) {
            if event.ms > ms {
                break;
            }
            if self.next == 0 || self.events[self.next - 1].phase != event.phase {
                eprintln!(
                    "compat bench phase={} ms={ms} count={count} elapsed_us={}",
                    PHASES[event.phase],
                    now.duration_since(started).as_micros()
                );
                cut |= event.phase >= 3;
            }
            self.pad = event.pad;
            eprintln!("compat bench input={} ms={ms}", self.next);
            self.next += 1;
        }
        (cut, self.next == self.events.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    const SAMPLE: &str =
        "0 menu 0 0 0\n50 slot 4096 0 0\n70 erebo 0 0 0\n90 route 0 -32768 4\n45090 end 0 0 0";
    #[test]
    fn first_present_starts_input_and_route_boundaries_cut_windows() {
        let mut replay = Replay::parse(SAMPLE).unwrap();
        let start = Instant::now();
        let frame = start + Duration::from_secs(300);
        assert_eq!(replay.advance(frame, start, 1), (false, false));
        assert_eq!(replay.next, 1);
        assert_eq!(
            replay.advance(frame + Duration::from_millis(58), start, 2),
            (false, false)
        );
        assert_eq!(replay.pad.buttons, 4096);
        assert_eq!(
            replay.advance(frame + Duration::from_millis(90), start, 3),
            (true, false)
        );
        assert_eq!(replay.pad.lx, i16::MIN);
        assert_eq!(
            replay.advance(frame + Duration::from_millis(45090), start, 4),
            (true, true)
        );
    }
    #[test]
    fn incomplete_or_unordered_input_cannot_run() {
        for part in ["", "1 menu 0 0 0", "0 menu 0 0 0\n1 end 0 0 0"] {
            assert!(Replay::parse(part).is_err());
        }
        for bad in [
            "49 erebo 0 0 0",
            "70 slot 0 0 0",
            "70 erebo 0 32768 0",
            "70 erebo 0 0 0 extra",
        ] {
            assert!(Replay::parse(&SAMPLE.replace("70 erebo 0 0 0", bad)).is_err());
        }
    }
}
