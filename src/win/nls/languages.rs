//! The languages that Black describes to a game, and which one the player uses.
use std::sync::OnceLock;

macro_rules! table {
    ($($field:ident)*) => {
        /// A row of `languages.tsv`. Its lists separate their elements with `|`.
        pub(in crate::win) struct Language {
            pub(in crate::win) id: u32,
            /// The identifier of the language without its country.
            pub(in crate::win) parent: u32,
            $(pub(in crate::win) $field: &'static str,)*
        }

        impl Language {
            fn parse(row: &'static str) -> Self {
                let mut cells = row.split('\t');
                let mut next = || cells.next().expect("a cell for each column of languages.tsv");
                let mut id = || u32::from_str_radix(next(), 16).expect("identifier of a language");
                Self { id: id(), parent: id(), $($field: next(),)* }
            }
        }
    };
}

table!(
    name neutral abbreviation country_abbreviation calling_code geo currency currency_code
    currency_digits positive negative decimal thousands first_day short_date long_date year_month
    month_day time short_time am pm native_language native_country language country days short_days
    months short_months genitive
);

impl Language {
    /// Element `i` of one of the lists. Days begin on Monday.
    pub(in crate::win) fn item(list: &'static str, i: usize) -> &'static str {
        list.split('|').nth(i).unwrap_or_default()
    }

    /// The name of a month beside its day, which some languages decline.
    pub(in crate::win) fn month_of_day(&self, i: usize) -> &'static str {
        let names = match self.genitive {
            "-" => self.months,
            names => names,
        };
        Self::item(names, i)
    }

    pub(in crate::win) fn iso_country(&self) -> &'static str {
        &self.name[self.name.len() - 2..]
    }
}

pub(in crate::win) fn all() -> &'static [Language] {
    static ALL: OnceLock<Vec<Language>> = OnceLock::new();
    ALL.get_or_init(|| {
        // The file marks a space that does not break with an underscore.
        let text = include_str!("languages.tsv").replace('_', "\u{a0}");
        String::leak(text)
            .lines()
            .skip(1)
            .map(Language::parse)
            .collect()
    })
}

/// The row of a language with or without its country.
pub(in crate::win) fn by_id(id: u32) -> Option<&'static Language> {
    all().iter().find(|l| l.id == id || l.parent == id)
}

/// The same, with the identifier that corresponds to the name.
pub(in crate::win) fn by_name(name: &str) -> Option<(u32, &'static Language)> {
    all().iter().find_map(|l| {
        if name.eq_ignore_ascii_case(l.name) {
            Some((l.id, l))
        } else {
            name.eq_ignore_ascii_case(l.neutral)
                .then_some((l.parent, l))
        }
    })
}

/// The closest language to a tag of Android or POSIX, such as `es-419`, `zh-Hant-HK` or `pt_BR.UTF-8`.
fn choose(tag: &str) -> Option<&'static Language> {
    let tag = tag.split(['.', ',', '@']).next()?.trim();
    let mut parts = tag.split(['-', '_']);
    let language = parts.next()?.to_ascii_lowercase();
    let (mut script, mut region) = ("", "");
    // A single letter opens the extensions.
    for part in parts.take_while(|p| p.len() > 1) {
        match part.len() {
            4 => script = part,
            2 | 3 => region = part,
            _ => (),
        }
    }
    let exact = by_name(&format!("{language}-{region}"));
    let name = match language.as_str() {
        "zh" if script.eq_ignore_ascii_case("hans") => "zh-CN",
        "zh" if script.eq_ignore_ascii_case("hant") => "zh-TW",
        _ if exact.is_some() => return exact.map(|(_, l)| l),
        "zh" if ["HK", "MO"].iter().any(|r| region.eq_ignore_ascii_case(r)) => "zh-TW",
        // The Spanish of America and the Portuguese of Europe stand for the regions without a row.
        "es" if !region.is_empty() => "es-MX",
        "pt" if !region.is_empty() => "pt-PT",
        _ => return all().iter().find(|l| l.name[..2] == language),
    };
    by_name(name).map(|(_, l)| l)
}

#[cfg(target_os = "android")]
fn device() -> Option<String> {
    // The second one is the language the device left the factory with, until the player picks another.
    [c"persist.sys.locale", c"ro.product.locale"]
        .into_iter()
        .find_map(|name| {
            let mut value = [0u8; libc::PROP_VALUE_MAX as usize];
            let n =
                unsafe { libc::__system_property_get(name.as_ptr(), value.as_mut_ptr().cast()) };
            let tag = value.get(..usize::try_from(n).ok()?)?;
            (!tag.is_empty()).then(|| String::from_utf8_lossy(tag).into_owned())
        })
}

#[cfg(not(target_os = "android"))]
fn device() -> Option<String> {
    None
}

/// The language of the player: `BLACK_LANGUAGE`, or else the one of the device.
pub(in crate::win) fn user() -> &'static Language {
    #[cfg(test)]
    if let Some(l) = PLAYER.get() {
        return l;
    }
    static USER: OnceLock<&'static Language> = OnceLock::new();
    USER.get_or_init(|| {
        let tag = std::env::var("BLACK_LANGUAGE")
            .ok()
            .filter(|tag| !tag.is_empty())
            .or_else(device);
        let language = tag.as_deref().and_then(choose).unwrap_or(&all()[0]);
        if let Some(tag) = tag {
            eprintln!("compat language {} from {tag:?}", language.name);
        }
        language
    })
}

#[cfg(test)]
thread_local! {
    #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
    static PLAYER: std::cell::Cell<Option<&'static Language>> = const { std::cell::Cell::new(None) };
}

/// Runs a test as a player of another language.
#[cfg(test)]
pub(in crate::win) fn with_user<T>(name: &str, run: impl FnOnce() -> T) -> T {
    PLAYER.set(by_name(name).map(|(_, l)| l));
    let result = run();
    PLAYER.set(None);
    result
}

#[test]
fn device_tags_choose_the_closest_language() {
    for (tag, name) in [
        ("es-419", "es-MX"),
        ("es-US", "es-MX"),
        ("es-ES", "es-ES"),
        ("es", "es-ES"),
        ("es_ar.UTF-8", "es-AR"),
        ("pt-AO", "pt-PT"),
        ("pt", "pt-BR"),
        ("en-AU", "en-US"),
        ("fr-CA-u-mu-celsius", "fr-FR"),
        ("zh-Hans-CN", "zh-CN"),
        ("zh-Hant-HK", "zh-TW"),
        ("zh-Hans-TW", "zh-CN"),
        ("zh-HK", "zh-TW"),
        ("zh", "zh-CN"),
        ("ja-JP,en-US", "ja-JP"),
        ("DE", "de-DE"),
    ] {
        assert_eq!(choose(tag).map(|l| l.name), Some(name), "{tag}");
    }
    for tag in ["", "C", "xx-ES", "-", "ñ"] {
        assert!(choose(tag).is_none(), "{tag}");
    }
}

#[test]
fn every_language_is_complete_and_has_its_own_identifiers() {
    let mut seen = std::collections::BTreeSet::new();
    for l in all() {
        assert!(seen.insert(l.id) && by_id(l.id).unwrap().name == l.name);
        assert_eq!(by_name(l.name).unwrap().0, l.id);
        assert_eq!(by_name(l.neutral).unwrap().0, l.parent);
        // The neutral identifier is that of the same primary language.
        assert_eq!(l.parent & 0x3ff, l.id & 0x3ff, "{}", l.name);
        for (list, n) in [
            (l.days, 7),
            (l.short_days, 7),
            (l.months, 12),
            (l.short_months, 12),
        ] {
            assert_eq!(list.split('|').filter(|s| !s.is_empty()).count(), n);
        }
        assert!(l.genitive == "-" || l.genitive.split('|').count() == 12);
        for number in [
            l.calling_code,
            l.geo,
            l.currency_digits,
            l.positive,
            l.negative,
            l.first_day,
        ] {
            assert!(number.parse::<u32>().is_ok(), "{}", l.name);
        }
        assert_eq!((l.decimal.len(), l.thousands.chars().count()), (1, 1));
        // A separator repeated in both places would make a number ambiguous.
        assert_ne!(l.decimal, l.thousands);
    }
}
