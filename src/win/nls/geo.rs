use super::*;

// UN M49 number, parent GEOID and English official name for the NLS countries.
fn country(place: &Language) -> (&'static str, &'static str, &'static str) {
    match place.iso_country() {
        "US" => ("840", "23581", "United States of America"),
        "GB" => (
            "826",
            "10039882",
            "United Kingdom of Great Britain and Northern Ireland",
        ),
        "ES" => ("724", "47610", "Kingdom of Spain"),
        "MX" => ("484", "27082", "United Mexican States"),
        "AR" => ("032", "31396", "Argentine Republic"),
        "BR" => ("076", "31396", "Federative Republic of Brazil"),
        "PT" => ("620", "47610", "Portuguese Republic"),
        "FR" => ("250", "10210824", "French Republic"),
        "DE" => ("276", "10210824", "Federal Republic of Germany"),
        "IT" => ("380", "47610", "Italian Republic"),
        "NL" => ("528", "10210824", "Kingdom of the Netherlands"),
        "PL" => ("616", "47609", "Republic of Poland"),
        "CZ" => ("203", "47609", "Czech Republic"),
        "RU" => ("643", "47609", "Russian Federation"),
        "UA" => ("804", "47609", "Ukraine"),
        "TR" => ("792", "47611", "Republic of Türkiye"),
        "JP" => ("392", "47600", "Japan"),
        "KR" => ("410", "47600", "Republic of Korea"),
        "CN" => ("156", "47600", "People's Republic of China"),
        "TW" => ("158", "47600", "Taiwan"),
        _ => ("", "", place.country),
    }
}

pub(in crate::win) fn info(img: &mut Image, cpu: &Cpu, op: &str) -> Result<u64> {
    let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
    let user = languages::user();
    if op == "GetUserGeoID" {
        return Ok(if a as u32 == 16 {
            user.geo.parse().unwrap()
        } else {
            u32::MAX.into()
        });
    }
    let default = op == "GetUserDefaultGeoName";
    let ex = op == "GetGeoInfoEx";
    let place = if default {
        Some(user)
    } else if ex {
        if a == 0 {
            return fail(img, 87);
        }
        let name = string(img, a, true)?;
        languages::all()
            .iter()
            .find(|p| p.iso_country().eq_ignore_ascii_case(&name) || country(p).0 == name)
    } else {
        geo(a as u32)
    };
    let Some(place) = place else {
        return fail(img, 87);
    };
    let (kind, out, cap) = if default {
        (17, a, b as i32)
    } else {
        (b as u32, c, d as i32)
    };
    if cap < 0 {
        return fail(img, 87);
    }
    let lcid;
    let value = match kind {
        1 if !ex => place.geo,
        4 | 17 => place.iso_country(),
        5 => place.country_abbreviation,
        6 if !ex => place.name,
        7 if !ex => {
            lcid = format!("{:04X}", place.id);
            &lcid
        }
        8 => {
            let lang = if ex {
                0
            } else {
                img.read64(cpu.gpr[4] + 40)? as u16
            };
            if language(lang.into()).neutral == place.neutral {
                place.native_country
            } else {
                place.country
            }
        }
        9 => country(place).2,
        12 => country(place).0,
        13 => country(place).1,
        14 => place.calling_code,
        15 => place.currency_code,
        16 => place.currency,
        18 => place.geo,
        _ => return fail(img, 87),
    };
    let mut text = FormatText::windows();
    for unit in value.encode_utf16() {
        text.unit(unit).map_err(|_| "geographic name too long")?;
    }
    if cap > 0 && (out == 0 || cap as usize <= text.len) {
        return fail(img, 122);
    }
    text.write::<false>(img, out, cap as usize, op == "GetGeoInfoA")
}

#[test]
fn windows_geo_names_and_numeric_codes_select_the_same_place() {
    languages::with_user("es-AR", || {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let out = img.stack - 384;
        let name = out + 64;
        assert_eq!(
            invoke(&mut img, "kernel32.dll!GetUserDefaultGeoName", &[name, 3]).0,
            3
        );
        assert_eq!(string(&img, name, true).unwrap(), "AR");
        for input in ["ar", "032"] {
            paths::write(&mut img, name, input, true, input.len()).unwrap();
            assert_eq!(
                invoke(&mut img, "kernel32.dll!GetGeoInfoEx", &[name, 5, out, 4]).0,
                4
            );
            assert_eq!(string(&img, out, true).unwrap(), "ARG");
        }
        assert_eq!(
            invoke(&mut img, "kernel32.dll!GetGeoInfoEx", &[name, 1, out, 4]),
            (0, 87)
        );
    });
}
