use super::*;
use std::cell::RefCell;

const V012: &str = "STEAMUSERSTATS_INTERFACE_VERSION012";
const V013: &str = "STEAMUSERSTATS_INTERFACE_VERSION013";

thread_local! { static CALLS: RefCell<Vec<String>> = RefCell::default(); }

fn log(line: String) {
    CALLS.with_borrow_mut(|calls| calls.push(line));
}

fn calls() -> Vec<String> {
    CALLS.take()
}

unsafe fn key(text: *const c_char) -> String {
    unsafe { std::ffi::CStr::from_ptr(text) }
        .to_string_lossy()
        .into_owned()
}

unsafe extern "C" fn other(_: Interface) -> u64 {
    log("wrong slot".into());
    0
}
unsafe extern "C" fn get_int(_: Interface, name: *const c_char, out: *mut i32) -> bool {
    let name = unsafe { key(name) };
    unsafe { out.write(-7) };
    log(format!("GetStat int {name}"));
    name != "missing"
}
unsafe extern "C" fn get_float(_: Interface, name: *const c_char, out: *mut f32) -> bool {
    unsafe { out.write(1.5) };
    log(format!("GetStat float {}", unsafe { key(name) }));
    true
}
unsafe extern "C" fn set_int(_: Interface, name: *const c_char, value: i32) -> bool {
    log(format!("SetStat int {} {value}", unsafe { key(name) }));
    true
}
unsafe extern "C" fn set_float(_: Interface, name: *const c_char, value: f32) -> bool {
    log(format!("SetStat float {} {value}", unsafe { key(name) }));
    true
}
unsafe extern "C" fn average(_: Interface, name: *const c_char, n: f32, seconds: f64) -> bool {
    log(format!("Average {} {n} {seconds}", unsafe { key(name) }));
    true
}
unsafe extern "C" fn unlock(_: Interface, name: *const c_char) -> bool {
    log(format!("SetAchievement {}", unsafe { key(name) }));
    true
}
unsafe extern "C" fn unlocked(
    _: Interface,
    name: *const c_char,
    achieved: *mut bool,
    time: *mut u32,
) -> bool {
    log(format!("GetAchievementAndUnlockTime {}", unsafe {
        key(name)
    }));
    unsafe {
        achieved.write(true);
        time.write(1234);
    }
    true
}
unsafe extern "C" fn save(_: Interface) -> bool {
    log("StoreStats".into());
    false
}
unsafe extern "C" fn name_of(_: Interface, index: u32) -> *const c_char {
    log(format!("GetAchievementName {index}"));
    if index == 0 {
        c"ACH_FIRST".as_ptr()
    } else {
        std::ptr::null()
    }
}
unsafe extern "C" fn user_time(
    _: Interface,
    user: u64,
    name: *const c_char,
    achieved: *mut bool,
    time: *mut u32,
) -> bool {
    log(format!("GetUserAchievement {user:x} {}", unsafe {
        key(name)
    }));
    unsafe {
        achieved.write(true);
        time.write(99);
    }
    true
}

struct Client {
    table: Vec<*mut c_void>,
    version: &'static str,
    img: Image,
    cpu: Cpu,
}

impl Client {
    fn new(version: &'static str) -> Self {
        let mut all = vec![other as *mut c_void; METHODS.len()];
        for (index, function) in [
            (1, get_int as *mut c_void),
            (2, get_float as *mut c_void),
            (3, set_int as *mut c_void),
            (4, set_float as *mut c_void),
            (5, average as *mut c_void),
            (7, unlock as *mut c_void),
            (9, unlocked as *mut c_void),
            (10, save as *mut c_void),
            (15, name_of as *mut c_void),
            (20, user_time as *mut c_void),
        ] {
            all[index] = function;
        }
        let img = crate::tests::vm(&[0xc3]).image;
        let mut cpu = Cpu::default();
        cpu.gpr[4] = img.stack - 1024;
        calls();
        Self {
            table: all[table(version).unwrap()].to_vec(),
            version,
            img,
            cpu,
        }
    }

    fn put(&mut self, offset: u64, text: &str) -> u64 {
        let at = self.img.stack - 512 + offset;
        paths::write(&mut self.img, at, text, false, text.len()).unwrap();
        at
    }

    fn call(&mut self, access: Access, name: &str) -> Answer {
        let mut table = self.table.as_mut_ptr();
        unsafe {
            call(
                &mut table,
                self.version,
                name,
                access,
                &self.cpu,
                &mut self.img,
            )
        }
        .unwrap()
    }

    /// Call the method that a Windows game finds at a slot of the table.
    fn slot(&mut self, access: Access, slot: usize) -> Answer {
        let name = windows_method(self.version, slot).unwrap();
        self.call(access, name)
    }
}

#[test]
fn windows_slots_reverse_the_overloads_and_versions_differ_by_one_method() {
    for (slot, name) in [
        (0, "RequestCurrentStats"),
        (1, "GetStatFloat"),
        (2, "GetStatInt32"),
        (3, "SetStatFloat"),
        (4, "SetStatInt32"),
        (5, "UpdateAvgRateStat"),
        (7, "SetAchievement"),
        (10, "StoreStats"),
        (17, "GetUserStatFloat"),
        (18, "GetUserStatInt32"),
        (21, "ResetAllStats"),
        (43, "GetAchievementProgressLimitsFloat"),
        (44, "GetAchievementProgressLimitsInt32"),
    ] {
        assert_eq!(windows_method(V012, slot), Some(name));
        if slot != 0 {
            assert_eq!(windows_method(V013, slot - 1), Some(name));
        }
    }
    let count = |version: &str| count(&format!("{VERSION}{version}"));
    assert_eq!(["011", "012", "013"].map(count), [43, 45, 44].map(Some));
    assert_eq!(["010", "014", "0120"].map(count), [None; 3]);
    assert_eq!(windows_method(V013, 44), None);
}

#[test]
fn flat_exports_accept_both_spellings_of_the_overloads() {
    let flat = |name: &str| match steam_flat::lookup(&format!("SteamAPI_ISteamUserStats_{name}")) {
        Some(steam_flat::Export::Stats(method)) => Some(method),
        _ => None,
    };
    assert_eq!(flat("SetStat"), Some("SetStatInt32"));
    assert_eq!(flat("SetStat0"), Some("SetStatFloat"));
    assert_eq!(flat("SetStatFloat"), Some("SetStatFloat"));
    assert_eq!(flat("StoreStats"), Some("StoreStats"));
    assert_eq!(flat("StoreStatsA"), None);
}

#[test]
fn an_unlock_reaches_steam_in_order_with_steams_own_answers() {
    for version in [V012, V013] {
        let shift = usize::from(version == V013);
        let mut steam = Client::new(version);
        steam.cpu.gpr[2] = steam.put(0, "kills");
        steam.cpu.gpr[8] = 5;
        assert_eq!(steam.slot(Access::Full, 4 - shift), Answer::Value(1));
        steam.cpu.ymm[2][0] = 0.25f32.to_bits().into();
        steam.cpu.ymm[3][0] = 60.5f64.to_bits();
        assert_eq!(steam.slot(Access::Full, 3 - shift), Answer::Value(1));
        assert_eq!(steam.slot(Access::Full, 5 - shift), Answer::Value(1));
        steam.cpu.gpr[2] = steam.put(0, "ACH_FIRST");
        assert_eq!(steam.slot(Access::Full, 7 - shift), Answer::Value(1));
        // Steam refuses to store. The game must hear it.
        assert_eq!(steam.slot(Access::Full, 10 - shift), Answer::Value(0));
        assert_eq!(
            calls(),
            [
                "SetStat int kills 5",
                "SetStat float kills 0.25",
                "Average kills 0.25 60.5",
                "SetAchievement ACH_FIRST",
                "StoreStats",
            ]
        );
    }
}

#[test]
fn only_a_run_on_the_saves_of_the_player_changes_the_account_by_default() {
    const SAVES: [(&str, &str); 2] = [("BLACK_SAVE_DIR", "/saves"), ("BLACK_USER_FILES", "/user")];
    let choose = |saves: &[(&str, &str)], more: &[(&str, &str)]| {
        Access::choose(|name| {
            let mut all = saves.iter().chain(more);
            all.find(|v| v.0 == name).map(|v| v.1.into())
        })
    };
    let switch = |value| ("BLACK_STEAM_ACHIEVEMENTS", value);
    let private = ("BLACK_SAVE_SHARED", "0");
    assert_eq!(choose(&SAVES, &[]), Access::Full);
    assert_eq!(choose(&SAVES, &[("BLACK_SAVE_SHARED", "1")]), Access::Full);
    assert_eq!(choose(&SAVES, &[switch("1")]), Access::Full);
    for value in ["0", "", "yes"] {
        assert_eq!(choose(&SAVES, &[switch(value)]), Access::ReadOnly);
    }
    assert_eq!(choose(&SAVES, &[private]), Access::ReadOnly);
    assert_eq!(choose(&SAVES, &[private, switch("1")]), Access::Full);
    // Without the folder of the player the copy is private, and without the other nothing stays.
    assert_eq!(choose(&SAVES[..1], &[]), Access::ReadOnly);
    assert_eq!(choose(&SAVES[1..], &[]), Access::ReadOnly);
    assert_eq!(choose(&[], &[]), Access::ReadOnly);
}

#[test]
fn reads_fill_the_outputs_only_when_steam_answers() {
    let mut steam = Client::new(V012);
    let out = steam.img.stack - 256;
    steam.cpu.gpr[2] = steam.put(0, "kills");
    steam.cpu.gpr[8] = out;
    assert_eq!(steam.slot(Access::ReadOnly, 2), Answer::Value(1));
    assert_eq!(steam.img.read64(out).unwrap() as i32, -7);
    assert_eq!(steam.slot(Access::ReadOnly, 1), Answer::Value(1));
    assert_eq!(steam.img.read64(out).unwrap() as u32, 1.5f32.to_bits());

    steam.img.put64(out, u64::MAX).unwrap();
    steam.cpu.gpr[2] = steam.put(0, "missing");
    assert_eq!(
        steam.call(Access::ReadOnly, "GetStatInt32"),
        Answer::Value(0)
    );
    assert_eq!(steam.img.read64(out), Ok(u64::MAX));

    steam.cpu.gpr[9] = out + 8;
    assert_eq!(steam.slot(Access::ReadOnly, 9), Answer::Value(1));
    // The flag is one byte. The game's next field keeps its value.
    assert_eq!(steam.img.read64(out), Ok(u64::MAX - 254));
    assert_eq!(steam.img.read64(out + 8).unwrap() as u32, 1234);

    // The fifth argument is on the stack.
    steam.cpu.gpr[2] = 0x0110_0001_0000_0001;
    steam.cpu.gpr[8] = steam.put(0, "ACH_FIRST");
    steam.cpu.gpr[9] = out;
    let stack = steam.cpu.gpr[4] + 40;
    steam.img.put64(stack, out + 16).unwrap();
    assert_eq!(steam.slot(Access::ReadOnly, 20), Answer::Value(1));
    assert_eq!(steam.img.read64(out + 16).unwrap() as u32, 99);

    steam.cpu.gpr[2] = 0;
    let first = Answer::Text(b"ACH_FIRST\0".to_vec());
    assert_eq!(steam.slot(Access::ReadOnly, 15), first);
    steam.cpu.gpr[2] = 1;
    assert_eq!(steam.slot(Access::ReadOnly, 15), Answer::Text(vec![0]));
    assert!(!calls().contains(&"wrong slot".to_owned()));
}

#[test]
fn the_switch_keeps_every_change_away_from_steam() {
    let mut steam = Client::new(V012);
    steam.cpu.gpr[2] = steam.put(0, "ACH_FIRST");
    for name in [
        "SetStatInt32",
        "SetStatFloat",
        "UpdateAvgRateStat",
        "SetAchievement",
        "IndicateAchievementProgress",
        "StoreStats",
        "FindOrCreateLeaderboard",
        "UploadLeaderboardScore",
        "AttachLeaderboardUGC",
    ] {
        assert_eq!(steam.call(Access::ReadOnly, name), Answer::Value(0));
    }
    for access in [Access::ReadOnly, Access::Full, Access::Closed] {
        for name in ["ClearAchievement", "ResetAllStats"] {
            assert_eq!(steam.call(access, name), Answer::Value(0));
        }
    }
    assert!(calls().is_empty());
}

#[test]
fn a_closed_client_gets_no_calls_and_no_success() {
    let mut steam = Client::new(V012);
    steam.cpu.gpr[2] = steam.put(0, "ACH_FIRST");
    for (index, name) in METHODS.iter().enumerate() {
        let expected = match index {
            12 | 15 | 24 => Answer::Text(vec![0]),
            35 | 36 => Answer::Value(u32::MAX.into()),
            _ => Answer::Value(0),
        };
        assert_eq!(steam.call(Access::Closed, name), expected, "{name}");
    }
    assert!(calls().is_empty());
}

#[test]
fn reports_name_the_achievement_and_never_the_user() {
    let mut stored = vec![0; 152];
    stored[9..18].copy_from_slice(b"ACH_FIRST");
    stored[140] = 3;
    stored[144] = 10;
    assert_eq!(
        describe(1103, &stored).unwrap(),
        "Steam achievement \"ACH_FIRST\" progress=3/10"
    );
    let mut received = vec![0; 24];
    received[8] = 1;
    received[12..20].fill(0x77);
    assert_eq!(
        describe(1101, &received).unwrap(),
        "Steam statistics received result=1"
    );
    assert_eq!(describe(1102, &[0; 4]), None);
    assert_eq!(describe(304, &[0; 16]), None);
}
