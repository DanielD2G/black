//! What a method of Steam that Black lacks answers with BLACK_STEAM_GAPS=1. Zero stands for
//! "Steam cannot", except where the game reads through the result without a check: a string,
//! or a structure, which Windows returns through a buffer of the caller.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Blank {
    Zero,
    Text,
    Struct(usize),
}

/// The slot of ISteamFriends017 behind one of 018, which dropped SetPersonaName and
/// GetUserRestrictions.
pub(super) fn friends17(slot: usize) -> usize {
    match slot {
        0 => 0,
        1..=40 => slot + 1,
        _ => slot + 2,
    }
}

/// The answer to `method`, an interface and a slot, such as `Valve.SteamInput006.21`. The
/// table of 32-bit programs has the name in place of the slot.
pub(super) fn blank(method: &str) -> Blank {
    let method = method.strip_prefix("Valve.").unwrap_or(method);
    let Some((interface, slot)) = method.split_once('.') else {
        return Blank::Zero;
    };
    let Ok(slot) = slot.parse() else {
        return match slot {
            "GetDigitalActionData" => Blank::Struct(2),
            "GetAnalogActionData" => Blank::Struct(13),
            "GetMotionData" => Blank::Struct(40),
            "GetPublicIP" => Blank::Struct(20),
            _ => Blank::Zero,
        };
    };
    let (interface, slot) = match interface {
        "SteamFriends018" => ("ISteamFriends017", friends17(slot)),
        _ => (interface, slot),
    };
    match (interface, slot) {
        // A CSteamID.
        ("ISteamFriends017", 4 | 19 | 25 | 39 | 41 | 51 | 57)
        | ("ISteamApps008" | "STEAMAPPS_INTERFACE_VERSION009", 20)
        | ("SteamMatchMaking009", 12 | 18 | 35)
        | ("STEAMREMOTEPLAY_INTERFACE_VERSION001" | "STEAMREMOTEPLAY_INTERFACE_VERSION002", 2) => {
            Blank::Struct(8)
        }
        // The state of a button, of a stick and of the motion sensors.
        ("SteamInput006" | "SteamInput007", 17) | ("SteamController008", 12) => Blank::Struct(2),
        ("SteamInput006" | "SteamInput007", 21) | ("SteamController008", 15) => Blank::Struct(13),
        ("SteamInput006" | "SteamInput007", 29) | ("SteamController008", 20) => Blank::Struct(40),
        ("ISteamFriends017", 7 | 9 | 11 | 14 | 20 | 21 | 45 | 47 | 78)
        | ("ISteamApps008" | "STEAMAPPS_INTERFACE_VERSION009", 21)
        | ("SteamMatchMaking009", 19 | 24)
        | ("STEAMREMOTEPLAY_INTERFACE_VERSION001" | "STEAMREMOTEPLAY_INTERFACE_VERSION002", 3)
        | ("STEAMREMOTESTORAGE_INTERFACE_VERSION016", 19 | 56)
        | ("SteamInput006" | "SteamInput007", 19 | 23..=27 | 40 | 41)
        | ("SteamController008", 17 | 18 | 29 | 30) => Blank::Text,
        _ => Blank::Zero,
    }
}

/// Clear the structure that the caller reserved and return its address, as the method would.
pub(super) fn clear(image: &mut Image, address: u64, size: usize) -> u64 {
    let Ok(at) = image.writable(address, size) else {
        return 0;
    };
    image.mem[at..at + size].fill(0);
    address
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn methods_that_the_game_reads_through_are_not_null() {
        for (method, answer) in [
            ("Valve.SteamFriends018.0", Blank::Zero),
            ("Valve.SteamFriends018.3", Blank::Struct(8)),
            ("Valve.SteamFriends018.6", Blank::Text),
            ("Valve.SteamFriends018.41", Blank::Zero),
            ("Valve.SteamFriends018.43", Blank::Text),
            ("ISteamFriends017.4", Blank::Struct(8)),
            ("ISteamFriends017.7", Blank::Text),
            ("ISteamFriends017.43", Blank::Zero),
            ("Valve.STEAMAPPS_INTERFACE_VERSION009.20", Blank::Struct(8)),
            ("Valve.SteamInput006.17", Blank::Struct(2)),
            ("Valve.SteamController008.15", Blank::Struct(13)),
            ("Valve.SteamController008.4", Blank::Zero),
            ("SteamInput006.GetDigitalActionData", Blank::Struct(2)),
            ("SteamController003.GetAnalogActionData", Blank::Struct(13)),
            ("SteamInput001.GetMotionData", Blank::Struct(40)),
            ("SteamGameServer015.GetPublicIP", Blank::Struct(20)),
            ("SteamInput006.EnableActionEventCallbacks", Blank::Zero),
            ("no slot", Blank::Zero),
        ] {
            assert_eq!(blank(method), answer, "{method}");
        }
    }

    #[test]
    fn a_structure_is_cleared_in_the_buffer_of_the_caller() {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let buffer = image.stack - 64;
        for at in [0, 8, 16] {
            image.put64(buffer + at, u64::MAX).unwrap();
        }
        assert_eq!(clear(&mut image, buffer, 13), buffer);
        assert_eq!(image.read64(buffer), Ok(0));
        assert_eq!(image.read64(buffer + 8), Ok(0xffff_ff00_0000_0000));
        assert_eq!(image.read64(buffer + 16), Ok(u64::MAX));
        assert_eq!(clear(&mut image, u64::MAX, 8), 0);
    }
}
