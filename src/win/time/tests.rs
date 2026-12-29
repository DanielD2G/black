use super::*;

#[test]
fn windows_zone_and_crt_names_are_readable() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let out = img.stack - 1024;
    let (id, _) = nls::invoke(
        &mut img,
        "kernel32.dll!GetDynamicTimeZoneInformation",
        &[out],
    );
    assert!(id <= 2);
    let key = string(&img, out + 172, true).unwrap();
    assert!(!key.is_empty(), "empty TimeZoneKeyName");
    let (names, _) = nls::invoke(&mut img, "api-ms-win-crt-time-l1-1-0.dll!__tzname", &[]);
    for (slot, offset) in [(0, 4), (8, 88)] {
        let ptr = img.read64(names + slot).unwrap();
        assert_eq!(
            string(&img, ptr, false).unwrap(),
            string(&img, out + offset, true).unwrap()
        );
    }
    let (bias, _) = nls::invoke(&mut img, "ucrtbase.dll!__timezone", &[]);
    assert_eq!(
        img.read32(bias).unwrap() as i32,
        img.read32(out).unwrap() as i32 * 60
    );
}

#[test]
fn windows_zone_crt_has_stable_storage() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    let mut cpu = Cpu::default();
    cpu.gpr[4] = img.stack - 128;
    for name in ["__timezone", "__tzname", "__daylight", "__dstbias"] {
        let mut call = |name: &str| {
            sys.call(
                &format!("msvcrt.dll!{name}"),
                &mut cpu,
                &mut img,
                false,
                &[],
            )
            .unwrap();
            cpu.gpr[0]
        };
        let p = call(name);
        assert_ne!(p, 0, "{name}");
        call("_tzset");
        assert_eq!(p, call(name));
    }
}

#[test]
fn windows_zone_rules_use_wall_time_and_the_requested_year() {
    use jiff::tz::TimeZone;
    for (name, key, bias, delta, start, end) in [
        (
            "America/New_York",
            "Eastern Standard Time",
            300,
            -60,
            [3, 0, 2, 2],
            [11, 0, 1, 2],
        ),
        (
            "Australia/Sydney",
            "AUS Eastern Standard Time",
            -600,
            -60,
            [10, 0, 1, 2],
            [4, 0, 1, 3],
        ),
        (
            "Australia/Lord_Howe",
            "Lord Howe Standard Time",
            -630,
            -30,
            [10, 0, 1, 2],
            [4, 0, 1, 2],
        ),
        (
            "Asia/Kolkata",
            "India Standard Time",
            -330,
            0,
            [0; 4],
            [0; 4],
        ),
        (
            "America/Argentina/Buenos_Aires",
            "Argentina Standard Time",
            180,
            0,
            [0; 4],
            [0; 4],
        ),
        ("Etc/UTC", "UTC", 0, 0, [0; 4], [0; 4]),
    ] {
        let z = zone::identify(TimeZone::get(name).unwrap());
        assert_eq!(z.key, key);
        let r = zone::rule(&z.tz, 2024);
        assert_eq!((r.bias, r.delta), (bias, delta), "{name}");
        assert_eq!(r.daylight[1..5], start, "{name}");
        assert_eq!(r.standard[1..5], end, "{name}");
    }
    let tz = TimeZone::get("America/New_York").unwrap();
    assert_eq!(zone::rule(&tz, 2006).daylight[1], 4);
    let unnamed = zone::identify(TimeZone::fixed(jiff::tz::offset(0)));
    assert!(!unnamed.key.is_empty());
}

#[test]
fn windows_zone_converts_explicit_and_dynamic_dates_in_both_directions() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let zone = img.stack - 1024;
    let rule = zone + 448;
    let input = rule + 192;
    let output = input + 16;
    let key = "Eastern Standard Time";
    paths::write(&mut img, zone + 172, key, true, key.len()).unwrap();
    let year = |img: &mut Image, y| {
        nls::invoke(
            img,
            "kernel32.dll!GetTimeZoneInformationForYear",
            &[y, zone, rule],
        )
        .0
    };
    assert_eq!(year(&mut img, 2006), 1);
    assert_eq!(img.read32(rule + 152), Ok(4 << 16));
    assert_eq!(year(&mut img, 2024), 1);
    assert_eq!(img.read32(rule + 152), Ok(3 << 16));
    let check = |img: &mut Image, op: &str, p, month, day, hour, want: u32| {
        for (i, unit) in [2024u16, month, 0, day, hour, 30, 0, 123]
            .iter()
            .enumerate()
        {
            let at = img.writable(input + 2 * i as u64, 2).unwrap();
            img.mem[at..at + 2].copy_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(
            nls::invoke(img, &format!("kernel32.dll!{op}"), &[p, input, output]).0,
            1
        );
        assert_eq!(img.read32(output + 8), Ok(want | (30 << 16)), "{op}");
        assert_eq!(img.read32(output + 12), Ok(123 << 16));
    };
    for (suffix, p) in [("", rule), ("Ex", zone)] {
        let to = &format!("SystemTimeToTzSpecificLocalTime{suffix}");
        let back = &format!("TzSpecificLocalTimeToSystemTime{suffix}");
        check(&mut img, to, p, 3, 10, 6, 1);
        check(&mut img, to, p, 3, 10, 7, 3);
        check(&mut img, back, p, 3, 10, 2, 7);
        check(&mut img, back, p, 11, 3, 1, 5);
        check(&mut img, back, p, 11, 3, 2, 7);
    }
    img.put32(zone, 300).unwrap();
    img.put32(zone + 428, 1).unwrap();
    check(
        &mut img,
        "SystemTimeToTzSpecificLocalTimeEx",
        zone,
        7,
        1,
        12,
        7,
    );
}

#[test]
fn windows_zone_tzset_is_private_and_updates_localtime() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    let mut cpu = Cpu::default();
    cpu.gpr[4] = img.stack - 128;
    let p = img.stack - 512;
    let mut call = |img: &mut Image, op: &str, args: [u64; 4]| {
        cpu.gpr[4] = img.stack - 128;
        [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]] = args;
        sys.call(op, &mut cpu, img, false, &[]).unwrap();
        cpu.gpr[0]
    };
    paths::write(&mut img, p, "TZ", false, 2).unwrap();
    for (text, seconds, name, hour, min, dst) in [
        ("PST8PDT", 28800i32, "PST", 17, 0, 1),
        ("IST-5:30", -19800, "IST", 5, 30, 0),
        ("UTC0", 0, "UTC", 0, 0, 0),
    ] {
        paths::write(&mut img, p + 16, text, false, text.len()).unwrap();
        assert_eq!(
            call(
                &mut img,
                "kernel32.dll!SetEnvironmentVariableA",
                [p, p + 16, 0, 0]
            ),
            1
        );
        call(&mut img, "ucrtbase.dll!_tzset", [0; 4]);
        for (op, expected) in [
            ("_get_timezone", seconds),
            ("_get_daylight", dst),
            ("_get_dstbias", -3600 * dst),
        ] {
            assert_eq!(
                call(&mut img, &format!("ucrtbase.dll!{op}"), [p + 40, 0, 0, 0]),
                0
            );
            assert_eq!(img.read32(p + 40).unwrap() as i32, expected);
        }
        assert_eq!(
            call(&mut img, "ucrtbase.dll!_get_tzname", [p + 40, p + 48, 2, 0]),
            34
        );
        assert_eq!(img.read64(p + 40), Ok(4));
        assert_eq!(
            call(
                &mut img,
                "ucrtbase.dll!_get_wtzname",
                [p + 40, p + 48, 4, 0]
            ),
            0
        );
        assert_eq!(string(&img, p + 48, true).unwrap(), name);
        img.put64(p + 80, 1719792000).unwrap();
        let tm = call(&mut img, "ucrtbase.dll!_localtime64", [p + 80, 0, 0, 0]);
        assert_eq!(img.read32(tm + 8), Ok(hour));
        assert_eq!(img.read32(tm + 4), Ok(min));
        assert_eq!(img.read32(tm + 32), Ok(dst as u32));
        assert_eq!(
            call(&mut img, "ucrtbase.dll!_mktime64", [tm, 0, 0, 0]),
            1719792000
        );
    }
}

#[test]
fn windows_zone_static_and_dynamic_data_share_the_same_addresses() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    let module = sys.module("msvcrt.dll").unwrap();
    let names = ["_tzname", "_timezone", "_daylight", "_dstbias"];
    let slots = img.stack - 256;
    for (i, name) in names.iter().enumerate() {
        img.imports.insert(
            crate::pe::IMPORTS + i as u64 * 16,
            format!("msvcrt.dll!{name}").into(),
        );
        img.iat.push(img.offset(slots + i as u64 * 8, 8).unwrap());
    }
    sys.bind_guest_code(&mut img, 0).unwrap();
    for (i, name) in names.iter().enumerate() {
        let slot = img.read64(slots + i as u64 * 8).unwrap();
        assert_ne!(slot, 0);
        assert_eq!(sys.public_proc(&mut img, module, (*name).into()), Ok(slot));
    }
}
