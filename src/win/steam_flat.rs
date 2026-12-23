#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Export {
    Interface(&'static str),
    Apps(&'static str),
    User(&'static str),
    Friends(&'static str),
    Utils(&'static str),
}

pub(super) fn lookup(symbol: &str) -> Option<Export> {
    use Export::*;
    Some(match symbol {
        "SteamAPI_SteamMatchmaking_v009" => Interface("SteamMatchMaking009"),
        "SteamAPI_SteamMatchmakingServers_v002" => Interface("SteamMatchMakingServers002"),
        "SteamAPI_SteamParties_v002" => Interface("SteamParties002"),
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
        "SteamAPI_ISteamFriends_GetPersonaState" => Friends("ISteamFriends017.2"),
        "SteamAPI_ISteamUtils_GetSecondsSinceAppActive" => Utils("ISteamUtils010.0"),
        "SteamAPI_ISteamUtils_GetSecondsSinceComputerActive" => Utils("ISteamUtils010.1"),
        "SteamAPI_ISteamUtils_GetConnectedUniverse" => Utils("ISteamUtils010.2"),
        "SteamAPI_ISteamUtils_GetServerRealTime" => Utils("ISteamUtils010.3"),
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

#[cfg(any(target_os = "android", test))]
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
