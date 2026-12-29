use super::*;
use time::zone::{self, MACHINE as LOCAL};

const CURRENT: &str = r"System\CurrentControlSet\Control\TimeZoneInformation";
const LIST: &str = r"Software\Microsoft\Windows NT\CurrentVersion\Time Zones";

impl Key {
    fn binary(&mut self, name: &str, ty: u32, data: Vec<u8>) {
        self.values.insert(
            name.to_ascii_lowercase(),
            Value {
                ty,
                name: name.to_owned(),
                data,
            },
        );
    }

    fn dword(&mut self, name: &str, value: i32) {
        self.binary(name, 4, value.to_le_bytes().to_vec());
    }
}

impl Tree {
    pub(super) fn zone_keys(&mut self, key: &str) {
        let Some(path) = key.strip_prefix(MACHINE).and_then(|s| s.strip_prefix('\\')) else {
            return;
        };
        let ancestor = |target: &str| {
            target.as_bytes().get(path.len()) == Some(&b'\\')
                && target[..path.len()].eq_ignore_ascii_case(path)
        };
        if !self.current_zone && (path.eq_ignore_ascii_case(CURRENT) || ancestor(CURRENT)) {
            let (rule, id) = LOCAL.current();
            let [std, dst] = LOCAL.names();
            let node = self.machine_key(CURRENT);
            node.set_string("TimeZoneKeyName", LOCAL.key);
            node.set_string("StandardName", &std);
            node.set_string("DaylightName", &dst);
            node.dword("Bias", rule.bias);
            node.dword("StandardBias", 0);
            node.dword("DaylightBias", rule.delta);
            node.dword(
                "ActiveTimeBias",
                rule.bias + if id == 2 { rule.delta } else { 0 },
            );
            node.dword("DynamicDaylightTimeDisabled", 0);
            let data = rule.registry();
            node.binary("StandardStart", 3, data[12..28].to_vec());
            node.binary("DaylightStart", 3, data[28..44].to_vec());
            self.current_zone = true;
        }
        if !self.zone_list && ancestor(LIST) {
            self.machine_key(LIST);
            return;
        }
        if self.zone_list
            || !path
                .get(..LIST.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(LIST))
        {
            return;
        }
        self.zone_list = true;
        for z in zone::zones() {
            let path = format!(r"{LIST}\{}", z.key);
            let [std, dst] = z.names();
            let node = self.machine_key(&path);
            node.set_string("Std", &std);
            node.set_string("Dlt", &dst);
            node.set_string("Display", z.key);
            node.binary("TZI", 3, z.current().0.registry());
            if let Some((first, rules)) = z.history() {
                let dynamic = self.machine_key(&format!(r"{path}\Dynamic DST"));
                dynamic.dword("FirstEntry", first.into());
                dynamic.dword("LastEntry", i32::from(first) + rules.len() as i32 - 1);
                for (y, r) in (first..).zip(rules) {
                    dynamic.binary(&y.to_string(), 3, r.registry());
                }
            }
        }
    }
}

#[test]
fn windows_zone_registry_matches_the_calendar() {
    let mut tree = Tree::default();
    let here = format!(r"{MACHINE}\{CURRENT}").to_lowercase();
    tree.zone_keys(&here);
    let current = &tree.keys[&here];
    assert_eq!(current.values["timezonekeyname"].ty, 1);
    assert_eq!(current.values["standardstart"].data.len(), 16);
    let parent = format!(r"{MACHINE}\Software\Microsoft\Windows NT\CurrentVersion").to_lowercase();
    tree.zone_keys(&parent);
    assert!(tree.keys.contains_key(&parent));
    assert!(!tree.zone_list);
    let path = format!(r"{MACHINE}\{LIST}\Eastern Standard Time").to_lowercase();
    tree.zone_keys(&path);
    let local = format!(r"{MACHINE}\{LIST}\{}", LOCAL.key).to_lowercase();
    assert_eq!(
        tree.keys[&local].values["tzi"].data,
        LOCAL.current().0.registry()
    );
    if let Some((first, rules)) = LOCAL.history() {
        let history = &tree.keys[&format!(r"{local}\dynamic dst")].values;
        for (year, rule) in (first..).zip(rules) {
            assert_eq!(history[&year.to_string()].data, rule.registry());
        }
    }
    let tzi = &tree.keys[&path].values["tzi"];
    assert_eq!(tzi.ty, 3);
    assert_eq!(tzi.data.len(), 44);
    assert_eq!(tzi.data[..4], 300i32.to_le_bytes());
    let history = &tree.keys[&format!(r"{path}\dynamic dst")].values;
    assert_eq!(history["2006"].data[30], 4);
    assert_eq!(history["2007"].data[30], 3);
}
