use super::*;
use std::ffi::CStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Interface {
    User,
    Friends,
    Utils,
    Apps,
    Generic,
}

fn interface(name: &CStr) -> Option<Interface> {
    let bytes = name.to_bytes();
    let (prefix, version) = bytes.split_at_checked(bytes.len().checked_sub(3)?)?;
    if !version.iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some(match prefix {
        b"SteamUser" => Interface::User,
        b"SteamFriends" => Interface::Friends,
        b"SteamUtils" => Interface::Utils,
        b"STEAMAPPS_INTERFACE_VERSION" => Interface::Apps,
        b"SteamController"
        | b"SteamInput"
        | b"SteamMatchGameSearch"
        | b"SteamMatchMaking"
        | b"SteamMatchMakingServers"
        | b"SteamNetworking"
        | b"SteamNetworkingMessages"
        | b"SteamNetworkingSockets"
        | b"SteamNetworkingUtils"
        | b"SteamParties"
        | b"STEAMHTMLSURFACE_INTERFACE_VERSION_"
        | b"STEAMHTTP_INTERFACE_VERSION"
        | b"STEAMINVENTORY_INTERFACE_V"
        | b"STEAMMUSIC_INTERFACE_VERSION"
        | b"STEAMMUSICREMOTE_INTERFACE_VERSION"
        | b"STEAMPARENTALSETTINGS_INTERFACE_VERSION"
        | b"STEAMREMOTEPLAY_INTERFACE_VERSION"
        | b"STEAMREMOTESTORAGE_INTERFACE_VERSION"
        | b"STEAMSCREENSHOTS_INTERFACE_VERSION"
        | b"STEAMTIMELINE_INTERFACE_V"
        | b"STEAMUGC_INTERFACE_VERSION"
        | b"STEAMUSERSTATS_INTERFACE_VERSION"
        | b"STEAMVIDEO_INTERFACE_V" => Interface::Generic,
        _ => return None,
    })
}

pub(super) trait Client {
    fn provides(&self, kind: Interface, version: &CStr) -> bool;
    fn initialize(&mut self) -> Result<()>;
}

fn compatible(client: &impl Client, img: &Image, mut versions: u64) -> Result<bool> {
    if versions == 0 {
        return Ok(true);
    }
    // SteamAPI_InitEx passes NUL-separated versions followed by an empty string.
    for index in 0..=64 {
        let p = img.offset(versions, 1)?;
        let Ok(version) = CStr::from_bytes_until_nul(&img.mem[p..img.mem.end(p).min(p + 96)])
        else {
            return Ok(false);
        };
        let size = version.to_bytes_with_nul().len();
        img.offset(versions, size)?;
        if size == 1 {
            return Ok(true);
        }
        let Some(kind) = interface(version) else {
            return Ok(false);
        };
        if index == 64 || !client.provides(kind, version) {
            return Ok(false);
        }
        versions = versions
            .checked_add(size as u64)
            .ok_or("Steam version list overflow")?;
    }
    Ok(false)
}

pub(super) fn init(
    client: Option<&mut impl Client>,
    img: &mut Image,
    versions: u64,
    error: u64,
) -> Result<u64> {
    let output = if error != 0 {
        Some(img.writable(error, 1024)?)
    } else {
        None
    };
    let (result, message) = match client {
        None => (2, "No connected Steam client"),
        Some(client) if !compatible(client, img, versions)? => {
            (3, "Steam interface version unavailable")
        }
        Some(client) => match client.initialize() {
            Ok(()) => (0, ""),
            Err(_) => (1, "Steam initialization failed"),
        },
    };
    if let Some(p) = output {
        img.mem[p..p + message.len()].copy_from_slice(message.as_bytes());
        img.mem[p + message.len()] = 0;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Probe {
        checks: RefCell<Vec<Interface>>,
        connected: bool,
        calls: usize,
    }

    impl Client for Probe {
        fn provides(&self, kind: Interface, version: &CStr) -> bool {
            self.checks.borrow_mut().push(kind);
            !version.to_bytes().ends_with(b"999")
        }
        fn initialize(&mut self) -> Result<()> {
            self.calls += 1;
            if !self.connected {
                return Err("subscription not confirmed".to_string());
            }
            Ok(())
        }
    }

    fn list(image: &mut Image, versions: &[u8]) -> u64 {
        let ptr = image.stack - 4096;
        let p = image.writable(ptr, versions.len()).unwrap();
        image.mem[p..p + versions.len()].copy_from_slice(versions);
        ptr
    }

    #[test]
    fn checks_each_requested_interface_and_current_subscription() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut session = Probe::default();
        let out = img.stack - 2048;
        let versions = list(&mut img, b"SteamUser023\0SteamUtils010\0SteamFriends017\0STEAMAPPS_INTERFACE_VERSION008\0SteamInput006\0\0");
        assert_eq!(init(Some(&mut session), &mut img, versions, out), Ok(1));
        assert_eq!(session.calls, 1);
        assert_eq!(
            *session.checks.borrow(),
            [
                Interface::User,
                Interface::Utils,
                Interface::Friends,
                Interface::Apps,
                Interface::Generic
            ]
        );
        assert!(!byte_string(&img, out, 1024, None).unwrap().is_empty());
        session.connected = true;
        img.put64(out + 1024, u64::MAX).unwrap();
        assert_eq!(init(Some(&mut session), &mut img, versions, out), Ok(0));
        assert_eq!(session.calls, 2);
        assert_eq!(session.checks.borrow().len(), 10);
        assert_eq!(img.read64(out + 1024), Ok(u64::MAX));
        assert!(byte_string(&img, out, 1024, None).unwrap().is_empty());
        assert_eq!(init(Some(&mut session), &mut img, 0, 0), Ok(0));
        assert_eq!(session.calls, 3);
    }

    #[test]
    fn game_search_and_music_remote_require_native_support() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut client = Probe {
            connected: true,
            ..Default::default()
        };
        let mut names = Vec::new();
        for export in [
            "SteamAPI_SteamGameSearch_v001",
            "SteamAPI_SteamMusicRemote_v001",
        ] {
            let Some(steam_flat::Export::Interface(version)) = steam_flat::lookup(export) else {
                panic!("missing interface for {export}");
            };
            names.extend_from_slice(version.as_bytes());
            names.push(0);
        }
        names.push(0);
        let ptr = list(&mut img, &names);
        assert_eq!(init(Some(&mut client), &mut img, ptr, 0), Ok(0));
        assert_eq!(*client.checks.borrow(), [Interface::Generic; 2]);
        for unavailable in [
            &b"SteamMatchGameSearch999\0\0"[..],
            b"STEAMMUSICREMOTE_INTERFACE_VERSION999\0\0",
        ] {
            let ptr = list(&mut img, unavailable);
            assert_eq!(init(Some(&mut client), &mut img, ptr, 0), Ok(3));
        }
        assert_eq!(client.checks.borrow().len(), 4);
        assert_eq!(client.calls, 1);
    }

    #[test]
    fn missing_session_version_failure_and_malformed_lists_do_not_initialize() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut client = Probe {
            connected: true,
            ..Default::default()
        };
        let out = img.stack - 2048;
        assert_eq!(init(None::<&mut Probe>, &mut img, 0, out), Ok(2));
        let incompatible = list(&mut img, b"SteamUser023\0SteamUtils999\0\0");
        assert_eq!(init(Some(&mut client), &mut img, incompatible, out), Ok(3));
        assert_eq!(*client.checks.borrow(), [Interface::User, Interface::Utils]);
        for invalid in [&b"Unexpected001\0\0"[..], b"SteamUser02X\0\0", &[b'x'; 96]] {
            let ptr = list(&mut img, invalid);
            assert_eq!(init(Some(&mut client), &mut img, ptr, 0), Ok(3));
        }
        assert_eq!(client.checks.borrow().len(), 2);
        let long = list(&mut img, &b"SteamUtils010\0".repeat(65));
        assert_eq!(init(Some(&mut client), &mut img, long, 0), Ok(3));
        assert!(init(Some(&mut client), &mut img, u64::MAX, 0).is_err());
        assert!(init(Some(&mut client), &mut img, 0, u64::MAX).is_err());
        assert_eq!(client.calls, 0);
    }
}
