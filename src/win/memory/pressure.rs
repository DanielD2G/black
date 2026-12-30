//! A last resort when private Windows pages and Vulkan images compete for
//! the same RAM. Only the kernel can swap a live page without invalidating
//! guest pointers. Never discard the contents or assume an advice succeeded.
use std::io::BufRead;
use std::ops::Range;

const MIB: usize = 1 << 20;
const STEP: usize = 32 * MIB;

fn mapping(line: &str, guest: &Range<usize>, page: usize) -> Option<Range<usize>> {
    let mut fields = line.split_ascii_whitespace();
    let (lo, hi) = fields.next()?.split_once('-')?;
    // Exclude code, read-only data, mapped files, named arenas, device
    // memory, and all mappings shared with any other user.
    if fields.next()? != "rw-p"
        || usize::from_str_radix(fields.next()?, 16).ok()? != 0
        || fields.next()? != "00:00"
        || fields.next()? != "0"
        || fields.next().is_some()
    {
        return None;
    }
    let start = usize::from_str_radix(lo, 16).ok()?;
    let end = usize::from_str_radix(hi, 16).ok()?;
    (start != 0
        && start >= guest.start
        && end <= guest.end
        && end.checked_sub(start)? >= 64 << 10
        && (start | end).is_multiple_of(page))
    .then_some(start..end)
}

fn kb(s: &str) -> Option<usize> {
    s.trim()
        .strip_suffix("kB")?
        .trim()
        .parse::<usize>()
        .ok()?
        .checked_mul(1024)
}

#[derive(Default)]
struct Scan {
    ranges: Vec<Range<usize>>,
    huge: bool,
}

// Read the current mappings only on a real shortage. A reservation can
// have grown or been replaced since the previous attempt. Prefer mappings
// with fewer recently referenced pages, rotating through the rest.
fn candidates(
    mut input: impl BufRead,
    guest: Range<usize>,
    cursor: usize,
    page: usize,
) -> std::io::Result<Scan> {
    let mut found = Vec::new();
    let mut area = None;
    let mut huge = false;
    let mut large = 0;
    let (mut resident, mut referenced) = (0, None);
    let mut line = Vec::new();
    loop {
        line.clear();
        if input.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        let Ok(text) = std::str::from_utf8(&line) else {
            area = None;
            continue;
        };
        if !text
            .split_ascii_whitespace()
            .next()
            .is_some_and(|s| s.ends_with(':'))
        {
            area = mapping(text, &guest, page);
            resident = 0;
            large = 0;
            referenced = None;
        } else if area.is_some() {
            if let Some(s) = text.strip_prefix("Anonymous:") {
                resident = kb(s).unwrap_or(0);
            } else if let Some(s) = text.strip_prefix("Referenced:") {
                referenced = kb(s);
            } else if let Some(s) = text.strip_prefix("AnonHugePages:") {
                large = kb(s).unwrap_or(0);
            } else if let Some(s) = text.strip_prefix("Locked:")
                && let Some(range) = area.take()
                && kb(s) == Some(0)
                && resident >= 64 << 10
                && let Some(recent) = referenced
            {
                huge |= large != 0;
                let rank = (recent >= resident / 2, resident < range.len() / 2);
                if range.contains(&cursor) && cursor != range.start && cursor.is_multiple_of(page) {
                    found.push((rank, range.start..cursor));
                    found.push((rank, cursor..range.end));
                } else {
                    found.push((rank, range));
                }
            }
        }
    }
    found.sort_unstable_by_key(|(rank, range)| (*rank, range.start < cursor, range.start));
    Ok(Scan {
        ranges: found.into_iter().map(|(_, range)| range).collect(),
        huge,
    })
}

fn budget(before: u64, goal: u64, swap_free: usize) -> usize {
    if before == 0 || before >= goal {
        return 0;
    }
    // Swap can already be in use by other apps. Bound both the scan and
    // the fraction of the remaining swap we can ask for in one attempt.
    let limit = (goal - before).saturating_mul(4).clamp(128 << 20, 2 << 30);
    (limit as usize).min(swap_free / 2) / STEP * STEP
}

fn reclaim(
    scan: Scan,
    mut cursor: usize,
    limit: usize,
    goal: u64,
    mut available: impl FnMut() -> u64,
    mut advise: impl FnMut(usize, usize) -> bool,
) -> (usize, usize) {
    let mut submitted = 0;
    let mut since = STEP;
    let mut initial = 0;
    // Free memory can move in larger bursts with transparent huge pages.
    // Widen the observation window without raising the time or swap limits.
    let sample = if scan.huge { 12 } else { 4 } * STEP;
    for range in scan.ranges {
        let mut at = range.start;
        while at < range.end && submitted < limit {
            if since >= STEP {
                let free = available();
                if free == 0 || free >= goal {
                    return (cursor, submitted);
                }
                // Incompressible data can fill zram without making room.
                // Measure the whole attempt because reclamation is uneven
                // across mappings and MemAvailable can lag individual batches.
                if submitted == 0 {
                    initial = free;
                } else if submitted >= sample
                    && free.saturating_sub(initial) < submitted as u64 / 16
                {
                    return (cursor, submitted);
                }
                since = 0;
            }
            let n = (range.end - at).min(STEP - since).min(limit - submitted);
            if !advise(at, n) {
                return (cursor, submitted);
            }
            since += n;
            submitted += n;
            at += n;
            cursor = at;
        }
    }
    (cursor, submitted)
}

#[cfg(any(target_os = "android", target_os = "linux"))]
pub(in crate::win) extern "C" fn pageout(
    base: usize,
    len: usize,
    cursor: usize,
    goal: u64,
) -> usize {
    use std::io::{BufReader, Read};
    use std::time::{Duration, Instant};
    // D3D11 and D3D12 have independent queues but share the host's RAM.
    static ACTIVE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let Ok(_guard) = ACTIVE.try_lock() else {
        return cursor;
    };
    let started = Instant::now();
    let Some(end) = base.checked_add(len) else {
        return cursor;
    };
    let before = super::host_memory().1;
    let mut info = [0; 2048];
    let Some(swap) = std::fs::File::open("/proc/meminfo")
        .and_then(|mut file| file.read(&mut info))
        .ok()
        .and_then(|n| std::str::from_utf8(&info[..n]).ok())
        .and_then(|s| s.lines().find_map(|l| l.strip_prefix("SwapFree:")))
        .and_then(kb)
    else {
        return cursor;
    };
    let limit = budget(before, goal, swap);
    if limit == 0 {
        return cursor;
    }
    let page = crate::pe::arena::page_size();
    let Ok(scan) = std::fs::File::open("/proc/self/smaps").and_then(|file| {
        candidates(
            BufReader::with_capacity(65536, file),
            base..end,
            cursor,
            page,
        )
    }) else {
        return cursor;
    };
    let (next, sent) = reclaim(
        scan,
        cursor,
        limit,
        goal,
        || super::host_memory().1,
        |at, n| {
            if started.elapsed() >= Duration::from_secs(2) {
                return false;
            }
            // The address space can change while the driver thread runs. The
            // kernel validates the range. PAGEOUT preserves data even on a race.
            unsafe {
                libc::madvise(std::ptr::without_provenance_mut(at), n, libc::MADV_PAGEOUT) == 0
            }
        },
    );
    eprintln!(
        "compat guest pageout before={before} goal={goal} advised={sent} after={} ms={}",
        super::host_memory().1,
        started.elapsed().as_millis()
    );
    next
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ordinary(ranges: Vec<Range<usize>>) -> Scan {
        Scan {
            ranges,
            huge: false,
        }
    }

    fn record(head: &str, anon: u32, used: u32, locked: u32) -> String {
        format!(
            "{head}\nSize:       512 kB\nReferenced: {used} kB\nAnonymous:  {anon} kB\nLocked:     {locked} kB\nVmFlags: rd wr mr mw ac\n"
        )
    }

    #[test]
    fn only_private_resident_windows_pages() {
        for page in [4096, 16384] {
            let mut input = String::new();
            for head in [
                "00010000-00050000 rw-p 00000000 00:00 0", // crosses the low boundary
                "00400000-00500000 rw-p 00000000 00:00 0", // beyond the high one
                "00030000-00090000 rw-s 00000000 00:00 0",
                "00030000-00090000 r--p 00000000 00:00 0",
                "00030000-00090000 rwxp 00000000 00:00 0",
                "00030000-00090000 rw-p 00000000 00:00 0 [anon:scudo:primary]",
                "00030000-00090000 rw-p 00000000 00:00 0 /dev/kgsl-3d0",
                "00030000-00090000 rw-p 00000000 00:10 13 /data/app/a",
                "00030000-00090000 rw-p 00000000 00:00 9",
                "00030000-00090000 rw-p 00004000 00:00 0",
                "00030001-00090000 rw-p 00000000 00:00 0",
                "00090000-00030000 rw-p 00000000 00:00 0",
                "zzz-00090000 rw-p 00000000 00:00 0",
            ] {
                input += &record(head, 512, 0, 0);
            }
            let anon = "rw-p 00000000 00:00 0";
            input += &record(&format!("00030000-00050000 {anon}"), 0, 0, 0);
            input += &record(&format!("00050000-00090000 {anon}"), 128, 0, 4);
            input += &record(&format!("00090000-000d0000 {anon}"), 256, 220, 0);
            input += &record(&format!("000d0000-00110000 {anon}"), 256, 0, 0);
            input += &record(&format!("00110000-00150000 {anon}"), 256, 12, 0);
            let got = candidates(input.as_bytes(), 0x20000..0x400000, 0xf0000, page).unwrap();
            assert_eq!(
                got.ranges,
                [
                    0xf0000..0x110000,
                    0x110000..0x150000,
                    0xd0000..0xf0000,
                    0x90000..0xd0000
                ]
            );
        }
    }

    #[test]
    fn no_swap_or_no_measurement_means_no_request() {
        assert_eq!(budget(0, 1 << 30, 8 << 30), 0);
        assert_eq!(budget(1 << 30, 1 << 30, 8 << 30), 0);
        assert_eq!(budget(1, 1 << 30, 0), 0);
        assert_eq!(budget(1, 1 << 30, 512 << 20), 256 << 20);
        assert_eq!(budget(1, 1 << 30, 12 << 30), 2 << 30);
        assert_eq!(budget(1023, 1024, 12 << 30), 128 << 20);
        assert_eq!(kb(" 18446744073709551614 kB"), None);
        assert_eq!(kb(" 512 bytes"), None);
        assert_eq!(kb(" 512\tkB\n"), Some(512 << 10));
    }

    #[test]
    fn incompressible_memory_does_not_consume_the_entire_limit() {
        let ranges = vec![STEP..2 * STEP, 2 * STEP..40 * STEP];
        for observed in [400, 512, 515, 519] {
            let mut calls = 0;
            let got = reclaim(
                ordinary(ranges.clone()),
                0,
                16 * STEP,
                1024 << 20,
                || {
                    calls += 1;
                    if calls == 1 {
                        512 << 20
                    } else {
                        observed << 20
                    }
                },
                |_, _| true,
            );
            assert_eq!(got, (5 * STEP, 4 * STEP));
        }
    }

    #[test]
    fn a_slow_mapping_does_not_cancel_measured_progress() {
        let mut samples = [512, 540, 575, 600, 640, 639, 639, 640, 640, 683].into_iter();
        let result = reclaim(
            ordinary(vec![STEP..5 * STEP, 5 * STEP..12 * STEP]),
            0,
            10 * STEP,
            680 << 20,
            || samples.next().unwrap() << 20,
            |_, _| true,
        );
        assert_eq!(result, (10 * STEP, 9 * STEP));
    }

    #[test]
    fn large_pages_get_a_longer_but_bounded_observation() {
        let text = record("02000000-22000000 rw-p 00000000 00:00 0", 524288, 0, 0)
            .replace("Locked:", "AnonHugePages: 4096 kB\nLocked:");
        let scan = candidates(text.as_bytes(), 0..0x40000000, 0, 4096).unwrap();
        assert!(scan.huge);
        let result = reclaim(scan, 0, 16 * STEP, 1024 << 20, || 512 << 20, |_, _| true);
        assert_eq!(result, (13 * STEP, 12 * STEP));
    }

    #[test]
    fn stop_on_observed_recovery_or_failure() {
        let start = 3 * MIB;
        let mid = start + STEP / 2;
        let areas = vec![start..mid, 2 * STEP..8 * STEP];
        let mut calls = vec![];
        let mut samples = [100, 105, 512].into_iter();
        let result = reclaim(
            ordinary(areas.clone()),
            0,
            4 * STEP,
            512,
            || samples.next().unwrap(),
            |at, n| {
                calls.push((at, n));
                true
            },
        );
        assert_eq!(result, (3 * STEP + STEP / 2, 2 * STEP));
        assert_eq!(
            calls,
            [
                (start, STEP / 2),
                (2 * STEP, STEP / 2),
                (2 * STEP + STEP / 2, STEP)
            ]
        );
        assert_eq!(
            reclaim(
                ordinary(areas.clone()),
                47,
                STEP,
                512,
                || 0,
                |_, _| unreachable!()
            ),
            (47, 0)
        );
        assert_eq!(
            reclaim(ordinary(areas.clone()), 37, STEP, 512, || 10, |_, _| false),
            (37, 0)
        );
        assert_eq!(
            reclaim(ordinary(areas), 37, STEP, 512, || 10, |_, _| true),
            (2 * STEP + STEP / 2, STEP)
        );
    }
}
