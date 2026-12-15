use super::*;
use nls::FormatText;
mod format;
pub(super) use format::{default_pattern, format};

pub(super) const DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
pub(super) const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

pub(super) fn zone(image: &mut Image, out: u64, dynamic: bool) -> Result<u64> {
    let mut t = std::mem::MaybeUninit::<libc::tm>::uninit();
    let offset = unsafe {
        let now = libc::time(std::ptr::null_mut());
        if libc::localtime_r(&now, t.as_mut_ptr()).is_null() {
            set_error(image, 87)?;
            return Ok(u32::MAX as u64);
        }
        (t.assume_init().tm_gmtoff / 60) as i32
    };
    let size = if dynamic { 432 } else { 172 };
    let p = image.writable(out, size)?;
    let data = &mut image.mem[p..p + size];
    data.fill(0);
    data[..4].copy_from_slice(&(-offset).to_le_bytes());
    let name = format!(
        "UTC{}{:02}:{:02}",
        if offset >= 0 { '+' } else { '-' },
        offset.abs() / 60,
        offset.abs() % 60
    );
    for (i, c) in name.bytes().enumerate() {
        data[4 + i * 2] = c;
    }
    if dynamic {
        data[428] = 1;
    }
    Ok(0)
}

pub(super) fn store(image: &mut Image, out: u64, parts: Option<[u16; 8]>) -> Result<u64> {
    let Some(parts) = parts else {
        set_error(image, 87)?;
        return Ok(0);
    };
    let p = image.writable(out, 16)?;
    for (word, v) in image.mem[p..p + 16]
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip(parts)
    {
        *word = v.to_le_bytes();
    }
    Ok(1)
}

pub(super) fn local(sec: libc::time_t, ms: u16) -> Option<[u16; 8]> {
    let mut t = std::mem::MaybeUninit::<libc::tm>::uninit();
    let t = unsafe {
        if libc::localtime_r(&sec, t.as_mut_ptr()).is_null() {
            return None;
        }
        t.assume_init()
    };
    Some([
        (t.tm_year + 1900) as u16,
        (t.tm_mon + 1) as u16,
        t.tm_wday as u16,
        t.tm_mday as u16,
        t.tm_hour as u16,
        t.tm_min as u16,
        t.tm_sec as u16,
        ms,
    ])
}

pub(super) fn system_time(ticks: u64) -> Option<[u16; 8]> {
    if ticks > i64::MAX as u64 {
        return None;
    }
    let ms = ticks / 10000;
    let days = ms / 86400000;
    let mut day = days % 146097;
    let mut year = 1601 + 400 * (days / 146097);
    for (length, years, limit) in [(36524, 100, 3), (1461, 4, 24), (365, 1, 3)] {
        let count = (day / length).min(limit);
        year += count * years;
        day -= count * length;
    }
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let mut month = 1;
    for n in [31, 28 + u64::from(leap), 31, 30, 31, 30, 31, 31, 30, 31, 30] {
        if day < n {
            break;
        }
        month += 1;
        day -= n;
    }
    Some(
        [
            year,
            month,
            (days + 1) % 7,
            day + 1,
            ms / 3600000 % 24,
            ms / 60000 % 60,
            ms / 1000 % 60,
            ms % 1000,
        ]
        .map(|x| x as u16),
    )
}

fn tm_fields(image: &Image, p: usize) -> [i32; 9] {
    let fields = image.mem[p..p + 36].as_chunks::<4>().0;
    std::array::from_fn(|i| i32::from_le_bytes(fields[i]))
}

type FormatResult = std::result::Result<(), u32>;
const EINVAL: u32 = 22;
const ERANGE: u32 = 34;

impl FormatText {
    fn ascii(&mut self, text: &str) -> FormatResult {
        for c in text.bytes() {
            self.unit(c.into())?;
        }
        Ok(())
    }

    fn number(&mut self, mut n: i32, width: usize, pad: u8) -> FormatResult {
        let mut digits = [b'0'; 5];
        if !(0..=30827).contains(&n) {
            return Err(EINVAL);
        }
        let mut start = digits.len();
        loop {
            start -= 1;
            digits[start] = b'0' + (n % 10) as u8;
            n /= 10;
            if n == 0 {
                break;
            }
        }
        if pad != 0 {
            for _ in digits.len() - start..width {
                self.unit(pad.into())?;
            }
        }
        for &digit in &digits[start..] {
            self.unit(digit.into())?;
        }
        Ok(())
    }

    fn render(&mut self, mut fmt: impl Iterator<Item = u16>, fields: [i32; 9]) -> FormatResult {
        let [sec, min, hour, day, mon, yr, wd, yd, _] = fields;
        let year = yr + 1900;
        while let Some(c) = fmt.next() {
            if c != b'%' as u16 {
                self.unit(c)?;
                continue;
            }
            let mut code = fmt.next().ok_or(EINVAL)?;
            let short = code == b'#' as u16;
            if short {
                code = fmt.next().ok_or(EINVAL)?;
            }
            let pad = if short { 0 } else { b'0' };
            let op = u8::try_from(code).map_err(|_| EINVAL)?;
            let composite = match (op, short) {
                (b'x', true) => "%A, %B %#d, %Y",
                (b'c', true) => "%#x %T",
                (b'c', false) => "%x %T",
                (b'D', true) => "%#m/%#d/%#y",
                (b'x' | b'D', false) => "%m/%d/%y",
                (b'F', true) => "%#Y-%#m-%#d",
                (b'F', false) => "%Y-%m-%d",
                (b'r', true) => "%#I:%#M:%#S %p",
                (b'r', false) => "%I:%M:%S %p",
                (b'R', true) => "%#H:%#M",
                (b'R', false) => "%H:%M",
                (b'T', true) => "%#H:%#M:%#S",
                (b'X', _) | (b'T', false) => "%H:%M:%S",
                _ => "",
            };
            if !composite.is_empty() {
                self.render(composite.bytes().map(u16::from), fields)?;
                continue;
            }
            match op {
                b'%' => self.unit(b'%' as u16)?,
                b't' => self.unit(9)?,
                b'n' => self.unit(10)?,
                b'a' => self.ascii(&DAYS[wd as usize][..3])?,
                b'A' => self.ascii(DAYS[wd as usize])?,
                b'b' | b'h' => self.ascii(&MONTHS[mon as usize][..3])?,
                b'B' => self.ascii(MONTHS[mon as usize])?,
                b'p' => self.ascii(if hour < 12 { "AM" } else { "PM" })?,
                b'C' => self.number(year / 100, 2, pad)?,
                b'd' => self.number(day, 2, pad)?,
                b'e' => self.number(day, 2, if short { 0 } else { b' ' })?,
                b'm' => self.number(mon + 1, 2, pad)?,
                b'j' => self.number(yd + 1, 3, pad)?,
                b'H' => self.number(hour, 2, pad)?,
                b'I' => self.number((hour + 11) % 12 + 1, 2, pad)?,
                b'M' => self.number(min, 2, pad)?,
                b'S' => self.number(sec, 2, pad)?,
                b'y' => self.number(year % 100, 2, pad)?,
                b'Y' => self.number(year, 4, pad)?,
                b'w' => self.number(wd, 1, pad)?,
                b'u' => self.number((wd + 6) % 7 + 1, 1, pad)?,
                b'U' => self.number((yd + 7 - wd) / 7, 2, pad)?,
                b'W' => self.number((yd + 7 - (wd + 6) % 7) / 7, 2, pad)?,
                b'g' | b'G' | b'V' => {
                    let (y, w) = iso_week(year, yd, wd);
                    match op {
                        b'g' => self.number(y % 100, 2, b'0')?,
                        b'G' => self.number(y, 4, b'0')?,
                        _ => self.number(w, 2, pad)?,
                    }
                }
                b'z' | b'Z' => self.timezone(fields, op == b'Z')?,
                _ => return Err(EINVAL),
            }
        }
        Ok(())
    }

    fn timezone(&mut self, fields: [i32; 9], name: bool) -> FormatResult {
        let mut t: libc::tm = unsafe { std::mem::zeroed() };
        [
            t.tm_sec, t.tm_min, t.tm_hour, t.tm_mday, t.tm_mon, t.tm_year, t.tm_wday, t.tm_yday,
            t.tm_isdst,
        ] = fields;
        if unsafe { libc::mktime(&mut t) } == -1 {
            return Ok(());
        }
        if name {
            if !t.tm_zone.is_null() {
                let zone = unsafe { std::ffi::CStr::from_ptr(t.tm_zone) }.to_bytes();
                if zone.is_ascii() {
                    self.ascii(std::str::from_utf8(zone).map_err(|_| EINVAL)?)?;
                }
            }
        } else {
            let minutes = (t.tm_gmtoff / 60) as i32;
            self.ascii(if minutes < 0 { "-" } else { "+" })?;
            self.number(minutes.abs() / 60, 2, b'0')?;
            self.number(minutes.abs() % 60, 2, b'0')?;
        }
        Ok(())
    }
}

fn iso_week(year: i32, yd: i32, wd: i32) -> (i32, i32) {
    let days = |y: i32| 365 + i32::from(y % 4 == 0 && (y % 100 != 0 || y % 400 == 0));
    let thursday = yd + 3 - (wd + 6) % 7;
    if thursday < 0 {
        (year - 1, (thursday + days(year - 1)) / 7 + 1)
    } else if thursday >= days(year) {
        (year + 1, 1)
    } else {
        (year, thursday / 7 + 1)
    }
}

pub(super) fn strftime(image: &mut Image, cpu: &Cpu, wide: bool) -> Result<u64> {
    let (dst, cap, fmt, tm) = (cpu.gpr[1], cpu.gpr[2] as usize, cpu.gpr[8], cpu.gpr[9]);
    let step = if wide { 2 } else { 1 };
    let fail = |img: &mut Image, code: u32| -> Result<u64> {
        if dst != 0 && cap != 0 {
            let p = img.writable(dst, step)?;
            img.mem[p..p + step].fill(0);
        }
        convert::errno(img, code)?;
        Ok(0)
    };
    if dst == 0 || cap == 0 || fmt == 0 || tm == 0 {
        return fail(image, EINVAL);
    }
    let fields = tm_fields(image, image.offset(tm, 36)?);
    let [sec, min, hour, day, mon, yr, wd, yd, _] = fields;
    if !(0..=59).contains(&sec)
        || !(0..=59).contains(&min)
        || !(0..=23).contains(&hour)
        || !(1..=31).contains(&day)
        || !(0..=11).contains(&mon)
        || !(-1900..=8099).contains(&yr)
        || !(0..=6).contains(&wd)
        || !(0..=365).contains(&yd)
    {
        return fail(image, EINVAL);
    }
    let p = image.offset(fmt, step)?;
    let Some(n) = image.mem[p..]
        .chunks_exact(step)
        .take(1 << 16)
        .position(|bytes| bytes.iter().all(|&x| x == 0))
    else {
        return fail(image, EINVAL);
    };
    image.offset(fmt, (n + 1) * step)?;
    let units = image.mem[p..p + n * step].chunks_exact(step).map(|s| {
        if wide {
            u16::from_le_bytes([s[0], s[1]])
        } else {
            s[0].into()
        }
    });
    let mut text = FormatText::new(cap - 1, ERANGE);
    if let Err(code) = text.render(units, fields) {
        return fail(image, code);
    }
    let size = (text.len + 1) * step;
    let p = image.writable(dst, size)?;
    let result = text.units().chain([0]);
    for (out, c) in image.mem[p..p + size].chunks_exact_mut(step).zip(result) {
        out.copy_from_slice(&c.to_le_bytes()[..step]);
    }
    Ok(text.len as u64)
}

const MAX: i64 = 32_535_215_999;
pub(super) fn call(image: &mut Image, op: &str, a: u64, b: u64) -> Result<u64> {
    if op == "_time64" {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_secs();
        if a != 0 {
            image.put64(a, now)?;
        }
        return Ok(now);
    }
    // Both non-secure conversions return the same guest tm buffer within a thread.
    let shared = matches!(op, "_gmtime64" | "_localtime64");
    let (a, b) = if shared {
        (image.teb + 0x6080, a)
    } else {
        (a, b)
    };
    if a == 0 {
        convert::errno(image, EINVAL)?;
        return Ok(if op.ends_with("_s") {
            EINVAL.into()
        } else {
            u64::MAX
        });
    }
    let p = image.writable(a, 36)?;
    let mut t: libc::tm = unsafe { std::mem::zeroed() };
    let result = match op {
        "_mkgmtime64" | "_mktime64" => {
            let parts = tm_fields(image, p);
            [
                t.tm_sec, t.tm_min, t.tm_hour, t.tm_mday, t.tm_mon, t.tm_year, t.tm_wday,
                t.tm_yday, t.tm_isdst,
            ] = parts;
            let sec = unsafe {
                if op == "_mkgmtime64" {
                    libc::timegm(&mut t)
                } else {
                    libc::mktime(&mut t)
                }
            };
            if !(0..=MAX).contains(&sec) {
                return Ok(u64::MAX);
            }
            sec as u64
        }
        _ => {
            let sec = if b == 0 {
                -1
            } else {
                image.read64(b)? as libc::time_t
            };
            if !(0..=MAX).contains(&sec)
                || unsafe {
                    if matches!(op, "_gmtime64" | "_gmtime64_s") {
                        libc::gmtime_r(&sec, &mut t)
                    } else {
                        libc::localtime_r(&sec, &mut t)
                    }
                }
                .is_null()
            {
                image.mem[p..p + 36].fill(0xff);
                convert::errno(image, EINVAL)?;
                return Ok(if shared { 0 } else { EINVAL.into() });
            }
            if shared { a } else { 0 }
        }
    };
    let fields = [
        t.tm_sec, t.tm_min, t.tm_hour, t.tm_mday, t.tm_mon, t.tm_year, t.tm_wday, t.tm_yday,
        t.tm_isdst,
    ];
    for (dst, n) in image.mem[p..p + 36]
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(fields)
    {
        *dst = n.to_le_bytes();
    }
    Ok(result)
}

#[test]
fn utc_fields_round_trip_and_invalid_input_is_cleared() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let out = img.stack - 128;
    let input = out + 48;
    for sec in [0, 951782400, 2147483648, MAX as u64] {
        img.put64(input, sec).unwrap();
        assert_eq!(call(&mut img, "_gmtime64_s", out, input), Ok(0));
        if sec == 951782400 {
            assert_eq!(img.read64(out + 12).unwrap(), (1 << 32) | 29);
            assert_eq!(img.read64(out + 20).unwrap() as u32, 100);
        }
        assert_eq!(call(&mut img, "_mkgmtime64", out, 0), Ok(sec));
    }
    img.put64(input, u64::MAX).unwrap();
    assert_eq!(call(&mut img, "_gmtime64_s", out, input), Ok(22));
    assert_eq!(img.read64(out).unwrap(), u64::MAX);
}

#[test]
fn crt_calendar_formats_iso_boundaries_and_escaped_literals() {
    for (epoch, format, expected) in [
        (
            0,
            "%a %b %e %#I:%M %p %C %j %w %u %U %W %%",
            "Thu Jan  1 12:00 AM 19 001 4 4 00 00 %",
        ),
        (
            951782400,
            "%d %h %Y %#x",
            "29 Feb 2000 Tuesday, February 29, 2000",
        ),
        (1609459200, "%G-W%V-%u %g %F", "2020-W53-5 20 2021-01-01"),
        (1546214400, "%G-W%V-%u %#T", "2019-W01-1 0:0:0"),
        (
            1609791909,
            "%A %#D %r %R %U %W",
            "Monday 1/4/21 08:25:09 PM 20:25 01 01",
        ),
    ] {
        let mut v = crate::tests::vm(&[0xc3]);
        let tm = v.image.stack - 128;
        let fmt = tm - 160;
        let dst = fmt - 192;
        v.image.put64(tm + 48, epoch).unwrap();
        call(&mut v.image, "_gmtime64_s", tm, tm + 48).unwrap();
        let i = v.image.writable(fmt, format.len() + 1).unwrap();
        v.image.mem[i..i + format.len()].copy_from_slice(format.as_bytes());
        v.image.mem[i + format.len()] = 0;
        [v.cpu.gpr[1], v.cpu.gpr[2], v.cpu.gpr[8], v.cpu.gpr[9]] =
            [dst, expected.len() as u64 + 1, fmt, tm];
        assert_eq!(
            strftime(&mut v.image, &v.cpu, false),
            Ok(expected.len() as u64),
            "{format}"
        );
        assert_eq!(
            byte_string(&v.image, dst, 160, None).unwrap(),
            expected.as_bytes(),
            "{format}"
        );
    }
}

#[test]
fn crt_calendar_checks_capacity_and_invalid_fields_before_writing() {
    let mut v = crate::tests::vm(&[0xc3]);
    let tm = v.image.stack - 128;
    let fmt = tm - 512;
    let dst = fmt - 512;
    v.image.put64(tm + 48, 0).unwrap();
    call(&mut v.image, "_gmtime64_s", tm, tm + 48).unwrap();
    let i = v.image.writable(fmt, 262).unwrap();
    let j = v.image.writable(dst, 264).unwrap();
    v.image.mem[j..j + 264].fill(0xda);
    for c in v.image.mem[i..i + 260].as_chunks_mut::<2>().0 {
        *c = 0x03bbu16.to_le_bytes();
    }
    v.image.mem[i + 260..i + 262].fill(0);
    [v.cpu.gpr[1], v.cpu.gpr[2], v.cpu.gpr[8], v.cpu.gpr[9]] = [dst, 130, fmt, tm];
    assert_eq!(strftime(&mut v.image, &v.cpu, true), Ok(0));
    assert_eq!(v.image.read64(v.image.teb + 0x6050).unwrap() as u32, ERANGE);
    assert_eq!(&v.image.mem[j..j + 3], &[0, 0, 0xda]);
    v.cpu.gpr[2] = u64::MAX;
    assert_eq!(strftime(&mut v.image, &v.cpu, true), Ok(130));
    assert_eq!(&v.image.mem[j..j + 262], &v.image.mem[i..i + 262]);
    assert_eq!(v.image.mem[j + 262], 0xda);
    v.cpu.gpr[2] = 0;
    assert_eq!(strftime(&mut v.image, &v.cpu, true), Ok(0));
    assert_eq!(v.image.mem[j], 0xbb);
    v.cpu.gpr[2] = 128;
    v.image.put64(tm + 16, u64::MAX).unwrap();
    assert_eq!(strftime(&mut v.image, &v.cpu, true), Ok(0));
    assert_eq!(v.image.read64(v.image.teb + 0x6050).unwrap() as u32, EINVAL);
    v.cpu.gpr[9] = 0;
    assert_eq!(strftime(&mut v.image, &v.cpu, false), Ok(0));
    v.cpu.gpr[9] = u64::MAX;
    assert!(strftime(&mut v.image, &v.cpu, false).is_err());
}

#[cfg(test)]
mod crt_imports {
    use super::*;

    fn invoke(
        sys: &mut System,
        img: &mut Image,
        dll: &str,
        symbol: &str,
        a: u64,
        b: u64,
    ) -> Result<u64> {
        let mut cpu = Cpu::default();
        cpu.gpr[4] = img.stack;
        cpu.gpr[1] = a;
        cpu.gpr[2] = b;
        sys.call(&format!("{dll}!{symbol}"), &mut cpu, img, false, &[])?;
        Ok(cpu.gpr[0])
    }

    #[test]
    fn calendar_storage_is_shared_per_thread_and_secure_variants_are_independent() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let input = img.stack - 128;
        let output = input + 16;
        let main = img.teb;
        let fields = |img: &Image, p| tm_fields(img, img.offset(p, 36).unwrap());
        for dll in [
            "api-ms-win-crt-time-l1-1-0.dll",
            "ucrtbase.dll",
            "msvcrt.dll",
        ] {
            img.put64(input, MAX as u64).unwrap();
            let first = invoke(&mut sys, &mut img, dll, "_gmtime64", input, 0).unwrap();
            assert_eq!(&fields(&img, first)[..6], &[59, 59, 23, 31, 11, 1100]);
            img.put64(input, 951782400).unwrap();
            assert_eq!(
                invoke(&mut sys, &mut img, dll, "_localtime64_s", output, input),
                Ok(0)
            );
            assert_eq!(fields(&img, first)[5], 1100);
            assert_eq!(
                invoke(&mut sys, &mut img, dll, "_localtime64", input, 0),
                Ok(first)
            );
            assert_eq!(fields(&img, first), fields(&img, output));
            img.teb = img.stack - 0x8000;
            img.put64(input, 0).unwrap();
            let second = invoke(&mut sys, &mut img, dll, "_gmtime64", input, 0).unwrap();
            assert_ne!(first, second);
            assert_eq!(fields(&img, second), [0, 0, 0, 1, 0, 70, 4, 0, 0]);
            assert_eq!(fields(&img, first), fields(&img, output));
            img.teb = main;
        }
    }

    #[test]
    fn calendar_rejects_null_and_out_of_range_without_wrapping() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let input = img.stack - 128;
        let out = input + 16;
        for (op, secure) in [
            ("_gmtime64", "_gmtime64_s"),
            ("_localtime64", "_localtime64_s"),
        ] {
            assert_eq!(call(&mut img, op, 0, 0), Ok(0));
            assert_eq!(call(&mut img, secure, 0, input), Ok(22));
            assert!(call(&mut img, op, u64::MAX, 0).is_err());
            for bad in [u64::MAX, MAX as u64 + 1, i64::MAX as u64] {
                img.put64(input, bad).unwrap();
                convert::errno(&mut img, 0).unwrap();
                assert_eq!(call(&mut img, op, input, 0), Ok(0));
                assert_eq!(img.read64(img.teb + 0x6050).unwrap() as u32, EINVAL);
                assert_eq!(call(&mut img, secure, out, input), Ok(22));
                assert_eq!(tm_fields(&img, img.offset(out, 36).unwrap()), [-1; 9]);
            }
        }
    }

    #[test]
    fn runtime_imports_preserve_last_error_and_copy_only_thread_errno() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let main = img.teb;
        let out = img.stack - 128;
        let pid = invoke(
            &mut sys,
            &mut img,
            "kernel32.dll",
            "GetCurrentProcessId",
            0,
            0,
        )
        .unwrap();
        for dll in [
            "api-ms-win-crt-runtime-l1-1-0.dll",
            "ucrtbase.dll",
            "msvcrt.dll",
        ] {
            let mut api = |img: &mut Image, op: &str, a| invoke(&mut sys, img, dll, op, a, 0);
            set_error(&mut img, 87).unwrap();
            assert_eq!(api(&mut img, "_getpid", 0), Ok(pid));
            assert_eq!(api(&mut img, "_set_errno", u64::MAX - 1), Ok(0));
            let first = api(&mut img, "_errno", 0).unwrap();
            img.put64(out, u64::MAX).unwrap();
            assert_eq!(api(&mut img, "_get_errno", out), Ok(0));
            assert_eq!(img.read64(out), Ok(u64::MAX - 1));
            img.teb = img.stack - 0x8000;
            assert_eq!(api(&mut img, "_get_errno", 0), Ok(22));
            assert_eq!(api(&mut img, "_get_errno", out), Ok(0));
            assert_eq!(img.read64(out), Ok(0xffff_ffff_0000_0016));
            assert_ne!(api(&mut img, "_errno", 0), Ok(first));
            assert_eq!(api(&mut img, "_getpid", 0), Ok(pid));
            img.teb = main;
            assert_eq!(img.read64(first).unwrap() as u32, u32::MAX - 1);
            assert_eq!(img.read64(main + 0x68).unwrap() as u32, 87);
            assert!(api(&mut img, "_get_errno", u64::MAX).is_err());
        }
    }
}
