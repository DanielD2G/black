// Resolve without running guest code (including TLS callbacks and DllMain).
use super::*;

#[allow(unreachable_patterns, clippy::match_like_matches_macro)]
fn optional_sdk(dll: &str, op: &str) -> bool {
    include!(concat!(env!("OUT_DIR"), "/sdk.rs"))
}

pub struct Inspector {
    sys: System,
    image: Image,
    loads: Vec<Load>,
}

impl Inspector {
    pub fn new(image: Image) -> Result<Self> {
        let mut sys = System::new(&image);
        sys.mount_game()?;
        Ok(Self {
            sys,
            image,
            loads: Vec::new(),
        })
    }

    // Default LoadLibrary search. A synthetic handle does not guarantee
    // that any particular symbol will resolve.
    pub fn library(&mut self, request: &str) -> Result<&'static str> {
        if self
            .sys
            .forward_library(&self.image, &mut self.loads, request)?
            .is_some()
        {
            Ok("guest")
        } else if self.sys.module(request).is_some() {
            Ok("handle")
        } else {
            Ok("missing")
        }
    }

    pub fn lookup(&mut self, name: &str, dynamic: bool) -> Result<(&'static str, String)> {
        // Public lookup starts with the requested module. Only public_proc
        // should apply dispatch aliases (e.g. kernel32 registry exports).
        let (dll, symbol) = if dynamic {
            name.split_once('!')
        } else {
            byte_import(name)
        }
        .ok_or("malformed import")?;
        let dll = api_set_host(dll);
        let host = dll.to_owned();
        let builtin = imports::builtin(dll, symbol);
        let fallback = dll == "baselib.dll" || optional_sdk(dll, symbol);
        if dynamic || !builtin || dll == VULKAN || fallback {
            match self
                .sys
                .guest_target(&mut self.image, dll, symbol, &mut self.loads)?
            {
                Guest::Target { forwarded, .. } => {
                    return Ok((if forwarded { "forward" } else { "guest" }, host));
                }
                Guest::NoExport if dynamic || !fallback => return Ok(("missing", host)),
                Guest::NoLibrary | Guest::NoExport => (),
            }
        }
        if imports::stopping_stub(dll, symbol) {
            return Ok(("stub", host));
        }
        let resolved = if dynamic {
            if let Some(module) = self.sys.module(dll) {
                self.sys
                    .public_proc(&mut self.image, module, symbol.to_string())?
                    != 0
            } else if dll == "steamclient64.dll" {
                let module = self.sys.module_base - 65536;
                self.sys.modules.insert(dll.to_owned(), module);
                let address = self
                    .sys
                    .public_proc(&mut self.image, module, symbol.to_owned());
                self.sys.modules.remove(dll);
                return Ok((if address? != 0 { "session" } else { "missing" }, host));
            } else if steam_export(symbol)
                && let Some(module) = self.sys.steam_api_for_load(dll)
            {
                // This handle is only available in a connected session.
                // Check the export without leaving the session module installed.
                let address = self
                    .sys
                    .public_proc(&mut self.image, module, symbol.to_string());
                self.sys.modules.remove("steam_api64.dll");
                return Ok((if address? != 0 { "session" } else { "missing" }, host));
            } else {
                false
            }
        } else {
            builtin
        };
        let status = if !resolved {
            "missing"
        } else if optional_sdk(dll, symbol) {
            "sdk-fallback"
        } else if crate::vm::fast::resolve(name).is_some() {
            // A fast handler may decline a call. It cannot supply a missing
            // public export or replace the ordinary dispatch check.
            "builtin-fast"
        } else {
            "builtin"
        };
        Ok((status, host))
    }
}

#[test]
fn replay_requires_a_public_export_and_keeps_session_handles_conditional() {
    let image = crate::tests::vm(&[0xc3]).image;
    let mut inspector = Inspector {
        sys: System::new(&image),
        image,
        loads: Vec::new(),
    };
    let mut lookup = |name| inspector.lookup(name, true).unwrap().0;
    assert_eq!(lookup("msvcrt.dll!vsprintf"), "builtin");
    assert_eq!(lookup("msvcrt.dll!NoSuchExport"), "missing");
    assert_eq!(lookup("steam_api64.dll!SteamAPI_RunCallbacks"), "session");
    assert_eq!(lookup("steam_api64.dll!SteamAPI_RunCallbacks"), "session");
    assert_eq!(lookup("steam_api64.dll!NoSuchExport"), "missing");
    assert_eq!(lookup("steamclient64.dll!CreateInterface"), "session");
    assert_eq!(lookup("steamclient64.dll!ISteamClient.0"), "missing");
    assert_eq!(inspector.library("steamclient64.dll").unwrap(), "missing");
    assert_eq!(inspector.library("steam_api64.dll").unwrap(), "missing");
}
