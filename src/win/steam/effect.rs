//! What the methods of Steam do to the account of the player. A run without
//! achievements may only read it, so a method counts as a change until it is
//! listed here. The table has every version of every interface.
use super::steam_stats::Access;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Effect {
    Reads,
    /// Files of the game in the cloud, which are its saves.
    Saves,
    Changes,
    /// What the player earned. Games only use it while in development.
    Erases,
}

/// Interfaces that keep nothing for the player.
const APART: [&str; 12] = [
    "SteamClient",
    "SteamUtils",
    "SteamInput",
    "SteamController",
    "STEAMCONTROLLER_",
    "SteamNetworking",
    "SteamMatchMakingServers",
    "STEAMAPPLIST_",
    "STEAMAPPTICKET_",
    "STEAMHTTP_",
    "STEAMPARENTALSETTINGS_",
    "STEAMVIDEO_",
];

/// The readers of the others whose names do not begin with `Get` or `Is`.
const READERS: [(&str, &str); 15] = [
    (
        "STEAMUSERSTATS_",
        "RequestCurrentStats RequestUserStats RequestGlobalStats RequestGlobalAchievementPercentages \
        FindLeaderboard DownloadLeaderboardEntries DownloadLeaderboardEntriesForUsers",
    ),
    (
        "STEAMREMOTESTORAGE_",
        "FileExists FilePersisted FileRead FileReadAsync FileReadAsyncComplete UGCDownload \
        UGCDownloadToLocation UGCRead EnumeratePublishedFilesByUserAction \
        EnumeratePublishedWorkshopFiles EnumerateUserPublishedFiles \
        EnumerateUserSharedWorkshopFiles EnumerateUserSubscribedFiles",
    ),
    (
        "STEAMUGC_",
        "CreateQueryUserUGCRequest CreateQueryAllUGCRequest CreateQueryUGCDetailsRequest \
        SendQueryUGCRequest ReleaseQueryUGCRequest RequestUGCDetails DownloadItem AddRequiredTag \
        AddRequiredTagGroup AddExcludedTag AddRequiredKeyValueTag SetReturnOnlyIDs \
        SetReturnKeyValueTags SetReturnLongDescription SetReturnMetadata SetReturnChildren \
        SetReturnAdditionalPreviews SetReturnTotalOnly SetReturnPlaytimeStats SetLanguage \
        SetAllowCachedResponse SetAdminQuery SetCloudFileNameFilter SetMatchAnyTag SetSearchText \
        SetRankedByTrendDays SetTimeCreatedDateRange SetTimeUpdatedDateRange",
    ),
    (
        "STEAMINVENTORY_",
        "CheckResultSteamID SerializeResult DeserializeResult DestroyResult InspectItem \
        LoadItemDefinitions RequestEligiblePromoItemDefinitionsIDs RequestPrices",
    ),
    ("STEAMSCREENSHOTS_", "HookScreenshots"),
    (
        "STEAMTIMELINE_",
        "DoesEventRecordingExist DoesGamePhaseRecordingExist",
    ),
    ("STEAMREMOTEPLAY_", "BSessionRemotePlayTogether"),
    ("STEAMUNIFIEDMESSAGES_", "ReleaseMethod"),
    (
        "SteamFriends",
        "HasFriend BHasEquippedProfileItem RequestUserInformation RequestFriendRichPresence \
        RequestEquippedProfileItems RequestClanOfficerList DownloadClanActivityCounts \
        EnumerateFollowingList SetListenForFriendsMessages SetInGameVoiceSpeaking \
        ActivateGameOverlay ActivateGameOverlayToUser ActivateGameOverlayToWebPage \
        ActivateGameOverlayToStore ActivateGameOverlayInviteDialog \
        ActivateGameOverlayInviteDialogConnectString \
        ActivateGameOverlayRemotePlayTogetherInviteDialog",
    ),
    ("SteamGameCoordinator", "RetrieveMessage"),
    ("SteamGameServerStats", "RequestUserStats"),
    (
        "SteamGameServer0",
        "BLoggedOn BSecure WasRestartRequested BeginAuthSession EndAuthSession CancelAuthTicket \
        UserHasLicenseForApp",
    ),
    (
        "SteamMatchMaking0",
        "RequestLobbyList RequestLobbyData RequestFriendsLobbies AddRequestLobbyListFilter \
        AddRequestLobbyListStringFilter AddRequestLobbyListNumericalFilter \
        AddRequestLobbyListNearValueFilter AddRequestLobbyListSlotsAvailableFilter \
        AddRequestLobbyListFilterSlotsAvailable AddRequestLobbyListDistanceFilter \
        AddRequestLobbyListResultCountFilter AddRequestLobbyListCompatibleMembersFilter",
    ),
    ("SteamMatchGameSearch", "RetrieveConnectionDetails"),
    (
        "SteamUser0",
        "BLoggedOn BConnected BeginAuthSession EndAuthSession CancelAuthTicket \
        UserHasLicenseForApp InitiateGameConnection TerminateGameConnection \
        InitiateGameConnection_DEPRECATED TerminateGameConnection_DEPRECATED StartVoiceRecording \
        StopVoiceRecording DecompressVoice RequestEncryptedAppTicket RequestStoreAuthURL",
    ),
];

const SAVES: &str = "FileWrite FileWriteAsync FileWriteStreamOpen FileWriteStreamWriteChunk \
    FileWriteStreamClose FileWriteStreamCancel BeginFileWriteBatch EndFileWriteBatch FileDelete \
    FileForget FileShare SetSyncPlatforms";

impl Effect {
    pub fn of(version: &str, method: &str) -> Self {
        // The table numbers the forms of a method.
        let name = method.trim_end_matches(|c: char| c.is_ascii_digit());
        let name = name.strip_suffix('_').unwrap_or(method);
        let is_in = |names: &str| names.split_whitespace().any(|n| n == name);
        let gets = ["Get", "BGet", "Is", "BIs"].iter().any(|start| {
            let rest = name.strip_prefix(start);
            rest.is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_uppercase()))
        });
        let listed = |&(family, names): &(&str, &str)| version.starts_with(family) && is_in(names);
        if is_in("ClearAchievement ClearGroupAchievement ClearUserAchievement ResetAllStats") {
            Self::Erases
        } else if version.starts_with("STEAMREMOTESTORAGE_") && is_in(SAVES) {
            Self::Saves
        // This one begins a record of what the player does.
        } else if gets && name != "GetNewSession"
            || APART.iter().any(|family| version.starts_with(family))
            || READERS.iter().any(listed)
        {
            Self::Reads
        } else {
            Self::Changes
        }
    }

    /// Why a call must not reach Steam, if so. `private` says that the saves of
    /// this run are not the ones of the player.
    pub fn refusal(
        self,
        version: &str,
        access: Access,
        private: impl Fn() -> bool,
    ) -> Option<&'static str> {
        match self {
            _ if access == Access::Closed && version.starts_with("STEAMUSERSTATS_") => {
                Some("Steam ended")
            }
            Self::Erases => Some("Black does not erase progress"),
            // This run leaves the cloud of the player alone.
            Self::Saves | Self::Changes
                if version.starts_with("STEAMREMOTESTORAGE_") && private() =>
            {
                Some("the saves of this run are private")
            }
            Self::Changes if access != Access::Full => Some("BLACK_STEAM_ACHIEVEMENTS is off"),
            _ => None,
        }
    }
}

/// What a method that did not reach Steam answers instead of a number.
pub(super) fn failure(method: &str) -> u64 {
    match method {
        // Zero would name the first entry of the list.
        _ if method.ends_with("MostAchievedAchievementInfo") => u32::MAX.into(),
        // The handles of these are never all ones.
        "FileWriteStreamOpen"
        | "CreatePublishedFileUpdateRequest"
        | "StartItemUpdate"
        | "StartUpdateProperties" => u64::MAX,
        // Zero says that the message is on its way, and this that nobody is connected.
        "SendMessage" => 3,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::super::table::methods;
    use super::*;

    fn versions() -> impl Iterator<Item = &'static str> {
        let lines = crate::wow::STEAM.lines();
        lines.filter_map(|line| line.strip_prefix("I ")?.split(' ').next())
    }

    fn sent(version: &str, access: Access, private: bool) -> Vec<&'static str> {
        let all = methods(version).unwrap().into_iter();
        all.filter(|m| m.effect.refusal(version, access, || private).is_none())
            .map(|m| m.name)
            .collect()
    }

    #[test]
    fn a_run_without_achievements_only_reads() {
        // How the names of the changes begin, and the ones that only sound so.
        let changes = [
            "Accept",
            "Add",
            "Ack",
            "Advertise",
            "Associate",
            "Attach",
            "BSet",
            "Cancel",
            "Change",
            "Clear",
            "Commit",
            "Complete",
            "Consume",
            "Create",
            "Delete",
            "Destroy",
            "Enable",
            "End",
            "Exchange",
            "File",
            "Find",
            "Generate",
            "Grant",
            "Host",
            "Indicate",
            "Init",
            "Install",
            "Invite",
            "Join",
            "Leave",
            "LogO",
            "Mark",
            "Open",
            "Play",
            "Publish",
            "Purchase",
            "Register",
            "Remove",
            "Reply",
            "Reset",
            "Send",
            "Set",
            "Start",
            "Stop",
            "Store",
            "Submit",
            "Subscribe",
            "Tag",
            "Track",
            "Trade",
            "Transfer",
            "Trigger",
            "Uninstall",
            "Unsubscribe",
            "Update",
            "Upload",
            "Write",
        ];
        let harmless = "AddExcludedTag AddRequestLobbyList AddRequired CancelAuthTicket \
            CreateQuery DestroyResult EndAuthSession FileExists FilePersisted FileRead \
            FindLeaderboard InitiateGameConnection SendQueryUGCRequest SetAdminQuery \
            SetAllowCachedResponse SetCloudFileNameFilter SetInGameVoiceSpeaking SetLanguage \
            SetListenForFriendsMessages SetMatchAnyTag SetRankedByTrendDays SetReturn \
            SetSearchText SetTimeCreatedDateRange SetTimeUpdatedDateRange StartVoiceRecording \
            StopVoiceRecording";
        let mut seen = 0;
        for version in versions().filter(|v| !APART.iter().any(|a| v.starts_with(a))) {
            for name in sent(version, Access::ReadOnly, true) {
                let writes = changes.iter().any(|start| name.starts_with(start));
                let known = harmless.split(' ').any(|start| name.starts_with(start));
                assert!(!writes || known, "{version} {name}");
                seen += 1;
            }
        }
        assert!(seen > 1500, "{seen}");
        for (version, refused) in [
            ("STEAMUGC_INTERFACE_VERSION020", "SubscribeItem"),
            ("STEAMUGC_INTERFACE_VERSION002", "SubmitItemUpdate"),
            ("STEAMINVENTORY_INTERFACE_V002", "TriggerItemDrop"),
            ("SteamFriends017", "SetPersonaName"),
            ("STEAMSCREENSHOTS_INTERFACE_VERSION002", "WriteScreenshot"),
            (
                "STEAMREMOTESTORAGE_INTERFACE_VERSION014",
                "PublishWorkshopFile",
            ),
            ("SteamGameServerStats001", "SetUserAchievement"),
            ("SteamGameStats001", "GetNewSession"),
            ("SteamMatchMaking009", "CreateLobby"),
        ] {
            assert!(!sent(version, Access::ReadOnly, false).contains(&refused));
            assert!(sent(version, Access::Full, false).contains(&refused));
        }
    }

    #[test]
    fn every_version_keeps_the_statistics_of_the_player() {
        for version in versions().filter(|v| v.starts_with("STEAMUSERSTATS_")) {
            let names = methods(version).unwrap();
            let names: Vec<_> = names.iter().map(|m| m.name).collect();
            let is = |name: &str, starts: &[&str]| starts.iter().any(|s| name.starts_with(s));
            let erases = |name: &str| is(name, &["Clear", "ResetAllStats"]);
            let changes = |name: &str| {
                let starts = [
                    "Set",
                    "UpdateAvg",
                    "Indicate",
                    "Store",
                    "FindOrCreate",
                    "Upload",
                    "Attach",
                ];
                is(name, &starts)
            };
            let kept = |keep: &dyn Fn(&str) -> bool| {
                let names = names.iter().copied().filter(|name| keep(name));
                names.collect::<Vec<_>>()
            };
            assert_eq!(sent(version, Access::Full, true), kept(&|n| !erases(n)));
            let reads = kept(&|n| !erases(n) && !changes(n));
            assert_eq!(sent(version, Access::ReadOnly, false), reads);
            assert!(reads.contains(&"GetStat_2") && !reads.contains(&"SetAchievement"));
            assert!(sent(version, Access::Closed, false).is_empty());
        }
    }

    #[test]
    fn the_saves_of_the_player_go_on_without_achievements() {
        for version in versions().filter(|v| v.starts_with("STEAMREMOTESTORAGE_")) {
            for access in [Access::Full, Access::ReadOnly] {
                assert!(sent(version, access, false).contains(&"FileWrite"));
                let private = sent(version, access, true);
                assert!(private.contains(&"FileRead"));
                let writes = ["FileWrite", "FileDelete", "Publish", "SetCloud"];
                let writes = |n: &&str| writes.iter().any(|start| n.starts_with(start));
                assert!(!private.iter().any(writes), "{version}");
            }
            // This is a setting of the account, and not a file.
            assert!(!sent(version, Access::ReadOnly, false).contains(&"SetCloudEnabledForApp"));
        }
    }

    #[test]
    fn every_name_in_the_lists_is_in_the_table() {
        let all: Vec<_> = versions()
            .flat_map(|version| {
                methods(version)
                    .unwrap()
                    .into_iter()
                    .map(move |m| (version, m.name))
            })
            .collect();
        for (family, names) in READERS.into_iter().chain([("STEAMREMOTESTORAGE_", SAVES)]) {
            for name in names.split_whitespace() {
                let found = |(v, n): &(&str, &str)| v.starts_with(family) && n.starts_with(name);
                assert!(all.iter().any(found), "{family} {name}");
            }
        }
        for family in APART {
            assert!(versions().any(|v| v.starts_with(family)), "{family}");
        }
    }
}
