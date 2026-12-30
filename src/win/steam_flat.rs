use std::collections::BTreeMap;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Export {
    Interface(&'static str),
    Apps(&'static str),
    User(&'static str),
    Friends(&'static str),
    Utils(&'static str),
    Stats(&'static str),
}

/// The methods of ISteamUserStats012, in the order of the native table.
pub(super) const STATS: [&str; 45] = [
    "RequestCurrentStats",
    "GetStatInt32",
    "GetStatFloat",
    "SetStatInt32",
    "SetStatFloat",
    "UpdateAvgRateStat",
    "GetAchievement",
    "SetAchievement",
    "ClearAchievement",
    "GetAchievementAndUnlockTime",
    "StoreStats",
    "GetAchievementIcon",
    "GetAchievementDisplayAttribute",
    "IndicateAchievementProgress",
    "GetNumAchievements",
    "GetAchievementName",
    "RequestUserStats",
    "GetUserStatInt32",
    "GetUserStatFloat",
    "GetUserAchievement",
    "GetUserAchievementAndUnlockTime",
    "ResetAllStats",
    "FindOrCreateLeaderboard",
    "FindLeaderboard",
    "GetLeaderboardName",
    "GetLeaderboardEntryCount",
    "GetLeaderboardSortMethod",
    "GetLeaderboardDisplayType",
    "DownloadLeaderboardEntries",
    "DownloadLeaderboardEntriesForUsers",
    "GetDownloadedLeaderboardEntry",
    "UploadLeaderboardScore",
    "AttachLeaderboardUGC",
    "GetNumberOfCurrentPlayers",
    "RequestGlobalAchievementPercentages",
    "GetMostAchievedAchievementInfo",
    "GetNextMostAchievedAchievementInfo",
    "GetAchievementAchievedPercent",
    "RequestGlobalStats",
    "GetGlobalStatInt64",
    "GetGlobalStatDouble",
    "GetGlobalStatHistoryInt64",
    "GetGlobalStatHistoryDouble",
    "GetAchievementProgressLimitsInt32",
    "GetAchievementProgressLimitsFloat",
];

/// The names that SDK 1.47 and earlier gave to the overloads.
const OLD_STATS: [(&str, &str); 6] = [
    ("GetStat", "GetStatInt32"),
    ("GetStat0", "GetStatFloat"),
    ("SetStat", "SetStatInt32"),
    ("SetStat0", "SetStatFloat"),
    ("GetUserStat", "GetUserStatInt32"),
    ("GetUserStat0", "GetUserStatFloat"),
];

/// The method behind a `SteamAPI_ISteamUserStats_` export.
fn stats(symbol: &str) -> Option<&'static str> {
    let name = symbol.strip_prefix("SteamAPI_ISteamUserStats_")?;
    let name = OLD_STATS
        .iter()
        .find_map(|&(old, new)| (old == name).then_some(new))
        .unwrap_or(name);
    STATS.iter().copied().find(|&method| method == name)
}

pub(super) fn lookup(symbol: &str) -> Option<Export> {
    use Export::*;
    if let Some(method) = stats(symbol) {
        return Some(Stats(method));
    }
    Some(match symbol {
        "SteamAPI_SteamMatchmaking_v009" => Interface("SteamMatchMaking009"),
        "SteamAPI_SteamMatchmakingServers_v002" => Interface("SteamMatchMakingServers002"),
        "SteamAPI_SteamParties_v002" => Interface("SteamParties002"),
        "SteamAPI_SteamUserStats_v011" => Interface("STEAMUSERSTATS_INTERFACE_VERSION011"),
        "SteamAPI_SteamUserStats_v012" => Interface("STEAMUSERSTATS_INTERFACE_VERSION012"),
        "SteamAPI_SteamUserStats_v013" => Interface("STEAMUSERSTATS_INTERFACE_VERSION013"),
        "SteamAPI_SteamNetworking_v006" => Interface("SteamNetworking006"),
        "SteamAPI_SteamNetworkingMessages_SteamAPI_v002" => Interface("SteamNetworkingMessages002"),
        "SteamAPI_SteamNetworkingSockets_SteamAPI_v012" => Interface("SteamNetworkingSockets012"),
        "SteamAPI_SteamNetworkingUtils_SteamAPI_v004" => Interface("SteamNetworkingUtils004"),
        "SteamAPI_SteamGameSearch_v001" => Interface("SteamMatchGameSearch001"),
        "SteamAPI_SteamMusicRemote_v001" => Interface("STEAMMUSICREMOTE_INTERFACE_VERSION001"),
        "SteamAPI_SteamMusic_v001" => Interface("STEAMMUSIC_INTERFACE_VERSION001"),
        "SteamAPI_SteamHTTP_v003" => Interface("STEAMHTTP_INTERFACE_VERSION003"),
        "SteamAPI_SteamUGC_v020" => Interface("STEAMUGC_INTERFACE_VERSION020"),
        "SteamAPI_SteamHTMLSurface_v005" => Interface("STEAMHTMLSURFACE_INTERFACE_VERSION_005"),
        "SteamAPI_SteamInventory_v003" => Interface("STEAMINVENTORY_INTERFACE_V003"),
        "SteamAPI_SteamVideo_v007" => Interface("STEAMVIDEO_INTERFACE_V007"),
        "SteamAPI_SteamParentalSettings_v001" => {
            Interface("STEAMPARENTALSETTINGS_INTERFACE_VERSION001")
        }
        "SteamAPI_SteamRemotePlay_v002" => Interface("STEAMREMOTEPLAY_INTERFACE_VERSION002"),
        "SteamAPI_SteamApps_v008" => Interface("STEAMAPPS_INTERFACE_VERSION008"),
        "SteamAPI_SteamUser_v023" => Interface("SteamUser023"),
        "SteamAPI_SteamFriends_v017" => Interface("SteamFriends017"),
        "SteamAPI_SteamUtils_v010" => Interface("SteamUtils010"),
        "SteamAPI_SteamInput_v006" => Interface("SteamInput006"),
        "SteamAPI_SteamController_v008" => Interface("SteamController008"),
        "SteamAPI_SteamScreenshots_v003" => Interface("STEAMSCREENSHOTS_INTERFACE_VERSION003"),
        "SteamAPI_SteamRemoteStorage_v016" => Interface("STEAMREMOTESTORAGE_INTERFACE_VERSION016"),
        "SteamAPI_SteamTimeline_v004" => Interface("STEAMTIMELINE_INTERFACE_V004"),
        "SteamAPI_ISteamApps_BIsSubscribed" => Apps("ISteamApps008.0"),
        "SteamAPI_ISteamApps_BIsLowViolence" => Apps("ISteamApps008.1"),
        "SteamAPI_ISteamApps_BIsCybercafe" => Apps("ISteamApps008.2"),
        "SteamAPI_ISteamApps_BIsVACBanned" => Apps("ISteamApps008.3"),
        "SteamAPI_ISteamApps_GetCurrentGameLanguage" => Apps("ISteamApps008.4"),
        "SteamAPI_ISteamApps_GetAvailableGameLanguages" => Apps("ISteamApps008.5"),
        "SteamAPI_ISteamApps_BIsSubscribedApp" => Apps("ISteamApps008.6"),
        "SteamAPI_ISteamApps_BIsDlcInstalled" => Apps("ISteamApps008.7"),
        "SteamAPI_ISteamApps_GetEarliestPurchaseUnixTime" => Apps("ISteamApps008.8"),
        "SteamAPI_ISteamApps_BIsSubscribedFromFreeWeekend" => Apps("ISteamApps008.9"),
        "SteamAPI_ISteamApps_GetDLCCount" => Apps("ISteamApps008.10"),
        "SteamAPI_ISteamApps_BGetDLCDataByIndex" => Apps("ISteamApps008.11"),
        "SteamAPI_ISteamApps_GetCurrentBetaName" => Apps("ISteamApps008.15"),
        "SteamAPI_ISteamApps_GetInstalledDepots" => Apps("ISteamApps008.17"),
        "SteamAPI_ISteamApps_BIsAppInstalled" => Apps("ISteamApps008.19"),
        "SteamAPI_ISteamApps_GetAppOwner" => Apps("ISteamApps008.20"),
        "SteamAPI_ISteamApps_GetAppBuildId" => Apps("ISteamApps008.23"),
        "SteamAPI_ISteamApps_BIsSubscribedFromFamilySharing" => Apps("ISteamApps008.27"),
        "SteamAPI_ISteamUser_GetHSteamUser" => User("ISteamUser023.0"),
        "SteamAPI_ISteamUser_BLoggedOn" => User("ISteamUser023.1"),
        "SteamAPI_ISteamUser_GetSteamID" => User("ISteamUser023.2"),
        "SteamAPI_ISteamUser_GetVoiceOptimalSampleRate" => User("ISteamUser023.12"),
        "SteamAPI_ISteamUser_GetAuthTicketForWebApi" => User("ISteamUser023.14"),
        "SteamAPI_ISteamUser_CancelAuthTicket" => User("ISteamUser023.17"),
        "SteamAPI_ISteamUser_BIsBehindNAT" => User("ISteamUser023.19"),
        "SteamAPI_ISteamUser_GetPlayerSteamLevel" => User("ISteamUser023.24"),
        "SteamAPI_ISteamFriends_GetPersonaName" => Friends("ISteamFriends017.0"),
        "SteamAPI_ISteamFriends_SetRichPresence" => Friends("ISteamFriends017.43"),
        "SteamAPI_ISteamFriends_GetPersonaState" => Friends("ISteamFriends017.2"),
        "SteamAPI_ISteamUtils_GetSecondsSinceAppActive" => Utils("ISteamUtils010.0"),
        "SteamAPI_ISteamUtils_GetSecondsSinceComputerActive" => Utils("ISteamUtils010.1"),
        "SteamAPI_ISteamUtils_GetConnectedUniverse" => Utils("ISteamUtils010.2"),
        "SteamAPI_ISteamUtils_GetServerRealTime" => Utils("ISteamUtils010.3"),
        "SteamAPI_ISteamUtils_GetImageSize" => Utils("ISteamUtils010.5"),
        "SteamAPI_ISteamUtils_GetImageRGBA" => Utils("ISteamUtils010.6"),
        "SteamAPI_ISteamUtils_GetCurrentBatteryPower" => Utils("ISteamUtils010.8"),
        "SteamAPI_ISteamUtils_GetAppID" => Utils("ISteamUtils010.9"),
        "SteamAPI_ISteamUtils_IsOverlayEnabled" => Utils("ISteamUtils010.17"),
        "SteamAPI_ISteamUtils_BOverlayNeedsPresent" => Utils("ISteamUtils010.18"),
        "SteamAPI_ISteamUtils_GetEnteredGamepadTextLength" => Utils("ISteamUtils010.21"),
        "SteamAPI_ISteamUtils_IsSteamRunningInVR" => Utils("ISteamUtils010.24"),
        "SteamAPI_ISteamUtils_IsSteamInBigPictureMode" => Utils("ISteamUtils010.26"),
        "SteamAPI_ISteamUtils_IsVRHeadsetStreamingEnabled" => Utils("ISteamUtils010.28"),
        "SteamAPI_ISteamUtils_IsSteamChinaLauncher" => Utils("ISteamUtils010.30"),
        "SteamAPI_ISteamUtils_IsSteamRunningOnSteamDeck" => Utils("ISteamUtils010.34"),
        _ => return None,
    })
}

/// A function of the SDK in a 32-bit program, which can use any version of an interface.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Narrow {
    Interface(&'static str),
    /// The method that it calls. Some versions have it with the second name.
    Method([&'static str; 2]),
}

/// The functions that `tools/wow-steam` found in the headers of every SDK.
pub(super) fn narrow(symbol: &str) -> Option<Narrow> {
    static KNOWN: LazyLock<BTreeMap<&str, Narrow>> = LazyLock::new(|| {
        let lines = crate::wow::STEAM.lines();
        lines
            .filter_map(|line| {
                let (name, types) = line.strip_prefix("F SteamAPI_")?.split_once(' ')?;
                if let Some(version) = types.strip_prefix("cc") {
                    return Some((name, Narrow::Interface(version)));
                }
                let (_, own) = name.strip_prefix("ISteam")?.split_once('_')?;
                let other = types.rsplit_once('@').map_or(own, |(_, other)| other);
                Some((name, Narrow::Method([own, other])))
            })
            .collect()
    });
    KNOWN.get(symbol.strip_prefix("SteamAPI_")?).copied()
}

/// Client accessors have the same interface and handle arguments on both ABIs.
pub(super) fn client_getter(symbol: &str) -> bool {
    symbol.starts_with("SteamAPI_ISteamClient_GetISteam") && narrow(symbol).is_some()
}

/// How SDK 1.36 and earlier give the interfaces, without a version.
const UNVERSIONED: [&str; 21] = [
    "SteamAppList",
    "SteamApps",
    "SteamClient",
    "SteamController",
    "SteamFriends",
    "SteamHTMLSurface",
    "SteamHTTP",
    "SteamInventory",
    "SteamMatchmaking",
    "SteamMatchmakingServers",
    "SteamMusic",
    "SteamMusicRemote",
    "SteamNetworking",
    "SteamRemoteStorage",
    "SteamScreenshots",
    "SteamUGC",
    "SteamUnifiedMessages",
    "SteamUser",
    "SteamUserStats",
    "SteamUtils",
    "SteamVideo",
];

pub(super) fn unversioned(symbol: &str) -> bool {
    UNVERSIONED.contains(&symbol)
}

/// The version that such a function gives. It is a text in the library of the game.
#[cfg(any(black_steam, test))]
pub(super) fn version(library: &[u8], symbol: &str) -> Option<&'static str> {
    // An address or a number can stand right before a text.
    let start = |t: &[u8]| {
        t.iter()
            .rposition(|b| !b.is_ascii_alphanumeric() && *b != b'_')
    };
    let texts: Vec<_> = library
        .split(|&b| b == 0)
        .map(|t| &t[start(t).map_or(0, |at| at + 1)..])
        .filter(|t| t.len() < 64 && t.get(..5).is_some_and(|t| t.eq_ignore_ascii_case(b"steam")))
        .collect();
    let mut known = crate::wow::STEAM.lines().filter_map(|line| {
        let version = line.strip_prefix("I ")?.split(' ').next()?;
        // SteamMatchMaking009, or STEAMAPPS_INTERFACE_VERSION008.
        let name = version.split("_INTERFACE_V").next()?;
        let name = name.trim_end_matches(|c: char| c.is_ascii_digit());
        let found = name.eq_ignore_ascii_case(symbol) && texts.contains(&version.as_bytes());
        found.then_some(version)
    });
    known.next_back()
}

#[test]
fn an_old_library_says_which_versions_the_game_wants() {
    let library = b"MZ\0SteamUser017\0\0SteamMatchMakingServers002\0SteamMatchMaking009\0\
        STEAMUSERSTATS_INTERFACE_VERSION011\0STEAMHTMLSURFACE_INTERFACE_VERSION_002\0\
        SteamClient012\0SteamClient016\0SteamUtils%03d\0SteamFriends999\0no SteamApps\0\
        \x24\x61\x41\x3bSTEAMHTTP_INTERFACE_VERSION002\0";
    for (symbol, known) in [
        ("SteamUser", Some("SteamUser017")),
        (
            "SteamUserStats",
            Some("STEAMUSERSTATS_INTERFACE_VERSION011"),
        ),
        ("SteamMatchmaking", Some("SteamMatchMaking009")),
        (
            "SteamMatchmakingServers",
            Some("SteamMatchMakingServers002"),
        ),
        (
            "SteamHTMLSurface",
            Some("STEAMHTMLSURFACE_INTERFACE_VERSION_002"),
        ),
        ("SteamClient", Some("SteamClient016")),
        ("SteamHTTP", Some("STEAMHTTP_INTERFACE_VERSION002")),
        ("SteamUtils", None),
        ("SteamFriends", None),
        ("SteamApps", None),
    ] {
        assert!(unversioned(symbol));
        assert_eq!(version(library, symbol), known);
    }
    assert!(!unversioned("SteamGameServer"));
}

#[test]
fn a_32_bit_program_can_use_the_functions_of_every_sdk() {
    use Narrow::*;
    for (symbol, known) in [
        ("SteamUser_v020", Interface("SteamUser020")),
        ("SteamUGC_v021", Interface("STEAMUGC_INTERFACE_VERSION021")),
        ("ISteamUser_GetSteamID", Method(["GetSteamID"; 2])),
        ("ISteamUserStats_GetStat", Method(["GetStat"; 2])),
        (
            "ISteamUserStats_GetStat0",
            Method(["GetStat0", "GetStat_2"]),
        ),
        (
            "ISteamUserStats_GetStatInt32",
            Method(["GetStatInt32", "GetStat"]),
        ),
    ] {
        assert_eq!(narrow(&format!("SteamAPI_{symbol}")), Some(known));
    }
    for symbol in ["Init", "SteamUser_v999", "ISteamUser_GetStat", "ISteamUser"] {
        assert_eq!(narrow(&format!("SteamAPI_{symbol}")), None);
    }
}

#[test]
fn exact_steam_version_and_flat_methods_only() {
    use Export::*;
    assert_eq!(
        lookup("SteamAPI_SteamApps_v008"),
        Some(Interface("STEAMAPPS_INTERFACE_VERSION008"))
    );
    assert_eq!(
        lookup("SteamAPI_ISteamApps_GetCurrentGameLanguage"),
        Some(Apps("ISteamApps008.4"))
    );
    assert_eq!(
        lookup("SteamAPI_ISteamUser_GetSteamID"),
        Some(User("ISteamUser023.2"))
    );
    assert_eq!(
        lookup("SteamAPI_SteamInventory_v003"),
        Some(Interface("STEAMINVENTORY_INTERFACE_V003"))
    );
    for (name, version) in [
        (
            "SteamAPI_SteamNetworkingMessages_SteamAPI_v002",
            "SteamNetworkingMessages002",
        ),
        (
            "SteamAPI_SteamNetworkingSockets_SteamAPI_v012",
            "SteamNetworkingSockets012",
        ),
        (
            "SteamAPI_SteamNetworkingUtils_SteamAPI_v004",
            "SteamNetworkingUtils004",
        ),
    ] {
        assert_eq!(lookup(name), Some(Interface(version)));
    }
    for name in [
        "SteamAPI_SteamNetworkingSockets_SteamAPI_v012A",
        "SteamAPI_SteamApps_v009",
        "SteamAPI_SteamUserStats_v010",
        "SteamAPI_ISteamUserStats_GetStat1",
        "SteamAPI_SteamApps_v008A",
        "SteamAPI_ISteamApps_InstallDLC",
        "ISteamApps008.4",
    ] {
        assert_eq!(lookup(name), None);
    }
}

#[test]
fn scalar_queries_do_not_enable_capture_or_setters() {
    for (symbol, method) in [
        ("GetVoiceOptimalSampleRate", "ISteamUser023.12"),
        ("BIsBehindNAT", "ISteamUser023.19"),
        ("GetPlayerSteamLevel", "ISteamUser023.24"),
    ] {
        assert_eq!(
            lookup(&format!("SteamAPI_ISteamUser_{symbol}")),
            Some(Export::User(method))
        );
    }
    for (symbol, method) in [
        ("IsOverlayEnabled", "ISteamUtils010.17"),
        ("BOverlayNeedsPresent", "ISteamUtils010.18"),
        ("GetEnteredGamepadTextLength", "ISteamUtils010.21"),
        ("IsSteamRunningInVR", "ISteamUtils010.24"),
        ("IsSteamInBigPictureMode", "ISteamUtils010.26"),
        ("IsVRHeadsetStreamingEnabled", "ISteamUtils010.28"),
        ("IsSteamChinaLauncher", "ISteamUtils010.30"),
        ("IsSteamRunningOnSteamDeck", "ISteamUtils010.34"),
    ] {
        assert_eq!(
            lookup(&format!("SteamAPI_ISteamUtils_{symbol}")),
            Some(Export::Utils(method))
        );
    }
    for symbol in [
        "SteamAPI_ISteamUser_GetVoiceOptimalSampleRateA",
        "SteamAPI_ISteamUser_StartVoiceRecording",
        "SteamAPI_ISteamUser_StopVoiceRecording",
        "SteamAPI_ISteamUser_GetAvailableVoice",
        "SteamAPI_ISteamUser_GetVoice",
        "SteamAPI_ISteamUser_BSetDurationControlOnlineState",
        "SteamAPI_ISteamUtils_SetVRHeadsetStreamingEnabled",
        "SteamAPI_ISteamUtils_SetGameLauncherMode",
    ] {
        assert_eq!(lookup(symbol), None);
    }
}

#[cfg(any(black_steam, test))]
pub(super) fn return_id(
    image: &mut super::Image,
    flat: bool,
    out: u64,
    id: u64,
) -> super::Result<u64> {
    // The C exports return uint64 directly. Win64 C++ methods return CSteamID via a hidden buffer.
    if flat {
        return Ok(id);
    }
    image.put64(out, id)?;
    Ok(out)
}

#[test]
fn id_abi_preserves_the_high_word_and_ignores_unused_arguments() {
    let mut image = crate::tests::vm(&[0xc3]).image;
    let out = image.stack - 16;
    let id = 0x1234567801234567;
    assert_eq!(return_id(&mut image, true, u64::MAX, id), Ok(id));
    assert_eq!(return_id(&mut image, false, out, id), Ok(out));
    assert_eq!(image.read64(out), Ok(id));
    assert!(return_id(&mut image, false, u64::MAX, id).is_err());
}
