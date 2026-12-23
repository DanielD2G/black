use super::*;

#[derive(Default)]
pub(super) struct Events {
    listeners: Vec<(i32, u64)>,
    results: Vec<(u64, u64)>,
    active: bool,
}

/// Steamworks packs callback structures to 4 bytes on Linux and to 8 on
/// Windows. Insert the padding that MSVC adds before a 64-bit field or at the
/// end of a structure that has one. Unknown kinds keep their bytes, and the
/// guest's own size check still rejects a layout that this table misses.
fn windows_layout(kind: i32, mut data: Vec<u8>) -> Vec<u8> {
    let (native, gap) = match kind {
        152 => (16, Some(4)),      // MicroTxnAuthorizationResponse_t
        304 => (12, None),         // PersonaStateChange_t
        504 | 505 => (20, None),   // LobbyEnter_t, LobbyDataUpdate_t
        506 => (28, None),         // LobbyChatUpdate_t
        513 => (12, Some(4)),      // LobbyCreated_t
        1101 => (20, None),        // UserStatsReceived_t
        1102 | 1112 => (12, None), // UserStatsStored_t, GlobalStatsReceived_t
        1103 => (148, None),       // UserAchievementStored_t
        1104 => (12, None),        // LeaderboardFindResult_t
        1105 => (20, None),        // LeaderboardScoresDownloaded_t
        1106 => (28, Some(4)),     // LeaderboardScoreUploaded_t
        1307 => (272, Some(4)),    // RemoteStorageFileShareResult_t
        _ => return data,
    };
    if data.len() == native {
        if let Some(at) = gap {
            data.splice(at..at, [0; 4]);
        }
        data.resize(data.len().next_multiple_of(8), 0);
    }
    data
}

impl Vm<'_> {
    fn register(&mut self, addr: u64, kind: i32, call: Option<u64>) -> Result<()> {
        let p = self.image.writable(addr, 16)?;
        if self.image.mem[p + 8] & 2 != 0 {
            return Err("unsupported Steam game server callback".into());
        }
        if self.events.listeners.len() + self.events.results.len() >= 4096 {
            return Err("Steam callback limit".into());
        }
        if let Some(handle) = call {
            if !self.events.results.contains(&(handle, addr)) {
                self.events.results.push((handle, addr))
            }
        } else {
            self.events.listeners.retain(|&(_, a)| a != addr);
            self.events.listeners.push((kind, addr));
            self.image.mem[p + 12..p + 16].copy_from_slice(&kind.to_le_bytes());
        }
        self.image.mem[p + 8] |= 1;
        Ok(())
    }

    fn unregister(&mut self, addr: u64, call: Option<u64>) -> Result<()> {
        let p = self.image.writable(addr, 16)?;
        if let Some(handle) = call {
            self.events.results.retain(|&pair| pair != (handle, addr))
        } else {
            self.events.listeners.retain(|&(_, a)| a != addr);
        }
        if !self.events.listeners.iter().any(|&(_, a)| a == addr)
            && !self.events.results.iter().any(|&(_, a)| a == addr)
        {
            self.image.mem[p + 8] &= !1
        }
        Ok(())
    }

    fn guest_method(&mut self, object: u64, slot: u64, args: [u64; 3]) -> Result<u64> {
        if self.depth >= 16 {
            return Err("guest callback depth".into());
        }
        let sp = self.cpu.gpr[4];
        let ip = self.ip;
        let frame = sp.checked_sub(48).ok_or("callback stack underflow")?;
        let table = self.image.read64(object)?;
        self.ip = self.image.read64(
            table
                .checked_add(slot * 8)
                .ok_or("callback method overflow")?,
        )?;
        self.image.put64(frame, RETURN)?;
        self.cpu.gpr[4] = frame;
        self.cpu.gpr[1] = object;
        self.cpu.gpr[2] = args[0];
        self.cpu.gpr[8] = args[1];
        self.cpu.gpr[9] = args[2];
        self.depth += 1;
        let value = self.dispatch();
        self.depth -= 1;
        if value.is_ok() {
            self.ip = ip;
            self.cpu.gpr[4] = sp
        }
        value
    }

    fn deliver(&mut self, kind: i32, bytes: &[u8], result: Option<(u64, bool)>) -> Result<()> {
        let listeners: Vec<_> = if let Some((handle, _)) = result {
            self.events
                .results
                .iter()
                .filter_map(|&(h, addr)| (h == handle).then_some(addr))
                .collect()
        } else {
            self.events
                .listeners
                .iter()
                .filter_map(|&(k, addr)| (k == kind).then_some(addr))
                .collect()
        };
        if listeners.is_empty() {
            return Ok(());
        }
        let sp = self.cpu.gpr[4];
        // A run that goes on past failures leaves zeros after the event for a longer layout.
        let survey = crate::win::System::surveying();
        let room = bytes.len() + if survey { 256 } else { 0 };
        let addr = sp
            .checked_sub(room.max(1).next_multiple_of(16) as u64)
            .ok_or("event stack underflow")?;
        let p = self.image.writable(addr, room)?;
        self.image.mem[p..p + bytes.len()].copy_from_slice(bytes);
        self.image.mem[p + bytes.len()..p + room].fill(0);
        self.cpu.gpr[4] = addr;
        for object in listeners {
            if let Some((handle, _)) = result {
                if !self.events.results.contains(&(handle, object)) {
                    continue;
                }
                self.unregister(object, Some(handle))?;
            } else if !self.events.listeners.contains(&(kind, object)) {
                continue;
            }
            let expected = self.guest_method(object, 2, [0; 3])? as u32 as usize;
            // The overlay event has only grown at its end, so an older game reads a prefix.
            let grown = kind == 331 && expected < bytes.len();
            if expected != bytes.len() && !grown {
                let cause = format!(
                    "Steam event {kind} needs {expected} Windows bytes, got {}",
                    bytes.len()
                );
                crate::win::System::skip_steam(cause)?;
                if expected > room {
                    continue;
                }
            }
            // MSVC places the overload with the call result before the one-argument overload.
            if let Some((handle, failed)) = result {
                self.guest_method(object, 0, [addr, failed as u64, handle])?;
            } else {
                self.guest_method(object, 1, [addr, 0, 0])?;
            }
        }
        self.cpu.gpr[4] = sp;
        Ok(())
    }

    fn poll_steam(&mut self) -> Result<()> {
        if self.events.active {
            return Err("recursive Steam callback dispatch".into());
        }
        self.events.active = true;
        for _ in 0..256 {
            let Some((kind, data)) = self.sys.next_event()? else {
                break;
            };
            if kind == 703 && data.len() >= 16 {
                let handle = u64::from_le_bytes(data[..8].try_into().unwrap());
                if self.events.results.iter().any(|&(h, _)| h == handle) {
                    let k = i32::from_le_bytes(data[8..12].try_into().unwrap());
                    let len = u32::from_le_bytes(data[12..16].try_into().unwrap());
                    let (buf, failed) = match self.sys.steam_result(handle, k, len) {
                        Ok(result) => result,
                        // The game sees a call that failed, as when Steam loses the connection.
                        Err(cause) => {
                            crate::win::System::skip_steam(cause)?;
                            (vec![0; len.min(1 << 20) as usize], true)
                        }
                    };
                    self.deliver(k, &windows_layout(k, buf), Some((handle, failed)))?;
                }
            }
            self.deliver(kind, &windows_layout(kind, data), None)?;
        }
        self.events.active = false;
        Ok(())
    }

    pub(super) fn steam_event_api(&mut self, op: &str) -> Result<()> {
        let addr = self.cpu.gpr[1];
        let arg = self.cpu.gpr[2];
        let sp = self.cpu.gpr[4];
        match op {
            "steam_api64.dll!SteamAPI_RegisterCallback" => self.register(addr, arg as i32, None)?,
            "steam_api64.dll!SteamAPI_RegisterCallResult" => self.register(addr, 0, Some(arg))?,
            "steam_api64.dll!SteamAPI_UnregisterCallback" => self.unregister(addr, None)?,
            "steam_api64.dll!SteamAPI_UnregisterCallResult" => self.unregister(addr, Some(arg))?,
            "steam_api64.dll!SteamAPI_RunCallbacks" => self.poll_steam()?,
            _ => return Err(format!("unknown callback operation {op}")),
        }
        self.cpu.gpr[4] = sp + 8;
        self.cpu.gpr[0] = 0;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn packed_steam_structures_gain_the_windows_padding() {
        let bytes = |n: u8| (1..=n).collect::<Vec<u8>>();
        let stats = super::windows_layout(1101, bytes(20));
        assert_eq!(
            (stats.len(), &stats[..20], &stats[20..]),
            (24, &bytes(20)[..], &[0; 4][..])
        );
        let lobby = super::windows_layout(513, bytes(12));
        assert_eq!(lobby, [1, 2, 3, 4, 0, 0, 0, 0, 5, 6, 7, 8, 9, 10, 11, 12]);
        assert_eq!(super::windows_layout(1106, bytes(28)).len(), 32);
        assert_eq!(super::windows_layout(152, bytes(16)).len(), 24);
        assert_eq!(super::windows_layout(1307, vec![0; 272]).len(), 280);
        assert_eq!(super::windows_layout(1103, vec![0; 148]).len(), 152);
        // A size that Steam did not document, or an unlisted kind, stays as is.
        assert_eq!(super::windows_layout(1101, bytes(24)), bytes(24));
        assert_eq!(super::windows_layout(331, bytes(12)), bytes(12));
    }

    #[test]
    fn dispatches_to_guest_methods_and_releases_one_shot_results() {
        let mut vm = crate::tests::vm(&[
            0x8b, 0x02, 0x89, 0x41, 0x10, 0xc3, 0x4c, 0x89, 0x49, 0x18, 0xc3, 0xb8, 4, 0, 0, 0,
            0xc3,
        ]);
        let obj = vm.image.gs + 0x9000;
        let vt = obj + 64;
        let entry = vm.image.entry;
        vm.image.put64(obj, vt).unwrap();
        vm.image.put64(vt, entry + 6).unwrap();
        vm.image.put64(vt + 8, entry).unwrap();
        vm.image.put64(vt + 16, entry + 11).unwrap();
        vm.cpu.gpr[4] = vm.image.stack;
        vm.register(obj, 123, None).unwrap();
        vm.register(obj, 123, None).unwrap();
        assert_eq!(vm.events.listeners.len(), 1);
        assert_eq!(vm.image.read64(obj + 8), Ok(1 | (123 << 32)));
        vm.deliver(122, &7u32.to_le_bytes(), None).unwrap();
        assert_eq!(vm.image.read64(obj + 16), Ok(0));
        vm.deliver(123, &7u32.to_le_bytes(), None).unwrap();
        assert_eq!(vm.image.read64(obj + 16), Ok(7));
        vm.register(obj, 0, Some(321)).unwrap();
        vm.deliver(123, &[0; 4], Some((321, false))).unwrap();
        assert_eq!(vm.image.read64(obj + 24), Ok(321));
        assert!(vm.events.results.is_empty());
        assert_eq!(vm.cpu.gpr[4], vm.image.stack);
        assert!(vm.deliver(123, &[0; 8], None).is_err());
        vm.cpu.gpr[4] = vm.image.stack;
        vm.register(obj, 331, None).unwrap();
        vm.deliver(331, &[1, 0, 0, 0, 8, 0, 0, 0], None).unwrap();
        assert_eq!(vm.image.read64(obj + 16), Ok(1));
        vm.register(obj, 123, None).unwrap();
        vm.deliver(123, &7u32.to_le_bytes(), None).unwrap();
        vm.unregister(obj, None).unwrap();
        assert_eq!(vm.image.read64(obj + 8), Ok(123 << 32));
        vm.deliver(123, &9u32.to_le_bytes(), None).unwrap();
        assert_eq!(vm.image.read64(obj + 16), Ok(7));
    }
}
