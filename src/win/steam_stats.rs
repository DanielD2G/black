//! ISteamUserStats 011, 012 and 013: statistics and achievements of the connected user.
//!
//! Steam gives every answer and sends every callback. The calls that change the account
//! follow BLACK_STEAM_ACHIEVEMENTS, on by default except in a run with a private copy of the
//! saves. A call that did not reach Steam returns the failure that Steamworks documents for
//! it, never a success.

use super::*;
use std::ffi::{CString, c_char, c_void};
use steam_flat::STATS as METHODS;

type Interface = *mut *mut *mut c_void;

// The caller names the method from the table of its interface version.
macro_rules! method {
    ($object:expr,$index:expr,$signature:ty) => {{ std::mem::transmute::<*mut c_void, $signature>((*$object).add($index).read()) }};
}

const VERSION: &str = "STEAMUSERSTATS_INTERFACE_VERSION";
const NAME: usize = 1024;

/// MSVC lays out adjacent overloads in reverse, so Windows callers find the second one first.
const OVERLOADS: [usize; 6] = [1, 3, 17, 39, 41, 43];

/// The methods of a supported version, as a range of `METHODS`.
fn table(version: &str) -> Option<std::ops::Range<usize>> {
    match version.strip_prefix(VERSION)? {
        "011" => Some(0..43),
        "012" => Some(0..45),
        // Steam loads the statistics before the game starts, without RequestCurrentStats.
        "013" => Some(1..45),
        _ => None,
    }
}

pub(super) fn count(version: &str) -> Option<u64> {
    table(version).map(|table| table.len() as u64)
}

/// The method that a Windows caller finds at `slot` of the version's table.
pub(super) fn windows_method(version: &str, slot: usize) -> Option<&'static str> {
    let index = table(version)?.nth(slot)?;
    let index = match index {
        i if OVERLOADS.contains(&i) => i + 1,
        i if OVERLOADS.contains(&i.wrapping_sub(1)) => i - 1,
        i => i,
    };
    Some(METHODS[index])
}

fn native_slot(version: &str, name: &str) -> Option<usize> {
    table(version)?.position(|i| METHODS[i] == name)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Access {
    /// The game reads the account. Changes fail.
    ReadOnly,
    /// The game can also unlock achievements, store statistics and add screenshots.
    Full,
    /// The Steam client ended. Every call fails.
    Closed,
}

impl Access {
    /// Without the switch, a run that does not add to the saves of the player is a test, and
    /// what it achieves is not the player's either.
    #[cfg(any(black_steam, test))]
    pub(super) fn choose(variable: impl Fn(&str) -> Option<std::ffi::OsString>) -> Self {
        let on = match variable("BLACK_STEAM_ACHIEVEMENTS") {
            Some(value) => value == "1",
            None => files::saves::of_the_player(variable),
        };
        if on { Self::Full } else { Self::ReadOnly }
    }

    /// Why this session cannot make the call, or `None` if it can.
    pub(super) fn refusal(self, name: &str) -> Option<&'static str> {
        match name {
            _ if self == Self::Closed => Some("Steam ended"),
            // They erase what the player earned. Games only use them while in development.
            "ClearAchievement" | "ResetAllStats" => Some("Black does not erase progress"),
            // Steam uploads pending changes when the game exits, even without StoreStats.
            "SetStatInt32"
            | "SetStatFloat"
            | "UpdateAvgRateStat"
            | "SetAchievement"
            | "StoreStats"
            | "IndicateAchievementProgress"
                if self == Self::ReadOnly =>
            {
                Some("BLACK_STEAM_ACHIEVEMENTS is off")
            }
            _ => None,
        }
    }
}

#[derive(Debug, PartialEq)]
pub(super) enum Answer {
    Value(u64),
    /// Text with its final NUL, for the caller to keep in guest memory.
    Text(Vec<u8>),
}

/// Forward one call to Steam's object of the same version.
///
/// # Safety
/// `native` must implement the native table of `version`.
pub(super) unsafe fn call(
    native: Interface,
    version: &str,
    name: &str,
    access: Access,
    cpu: &Cpu,
    image: &mut Image,
) -> Result<Answer> {
    let failure = || match name {
        "GetAchievementDisplayAttribute" | "GetAchievementName" | "GetLeaderboardName" => {
            Answer::Text(vec![0])
        }
        // Zero would name the first entry of the list.
        "GetMostAchievedAchievementInfo" | "GetNextMostAchievedAchievementInfo" => {
            Answer::Value(u64::from(u32::MAX))
        }
        _ => Answer::Value(0),
    };
    if let Some(cause) = access.refusal(name) {
        imports::note(&format!("Steam {name} not sent: {cause}"));
        return Ok(failure());
    }
    let slot = native_slot(version, name).ok_or_else(|| format!("{version} has no {name}"))?;
    let [a, b, c] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
    let argument = |index: u64| {
        let at = cpu.gpr[4].checked_add(40 + index * 8);
        image.read64(at.ok_or("Steam argument overflow")?)
    };
    let int = |value: i32| value as u32 as u64;
    let float = |i: usize| f32::from_bits(cpu.ymm[i][0] as u32);
    let value = unsafe {
        match name {
            "RequestCurrentStats" | "StoreStats" => {
                let ok = method!(native, slot, unsafe extern "C" fn(Interface) -> bool)(native);
                if name == "StoreStats" {
                    // True only says that Steam took the request. Callback 1102 has the result.
                    imports::note(&format!("Steam StoreStats accepted={ok}"));
                }
                u64::from(ok)
            }
            "GetNumAchievements" => u64::from(method!(
                native,
                slot,
                unsafe extern "C" fn(Interface) -> u32
            )(native)),
            "GetNumberOfCurrentPlayers" | "RequestGlobalAchievementPercentages" => {
                method!(native, slot, unsafe extern "C" fn(Interface) -> u64)(native)
            }
            "RequestUserStats" => {
                method!(native, slot, unsafe extern "C" fn(Interface, u64) -> u64)(native, a)
            }
            "GetStatInt32" | "GetStatFloat" | "GetAchievementAchievedPercent" => {
                let Some(key) = text(image, a)? else {
                    return Ok(failure());
                };
                let mut out = 0u32;
                let ok = method!(
                    native,
                    slot,
                    unsafe extern "C" fn(Interface, *const c_char, *mut u32) -> bool
                )(native, key.as_ptr(), &mut out);
                store(image, ok, &[(b, &out.to_le_bytes())])?
            }
            "SetStatInt32" => {
                let Some(key) = text(image, a)? else {
                    return Ok(failure());
                };
                u64::from(method!(
                    native,
                    slot,
                    unsafe extern "C" fn(Interface, *const c_char, i32) -> bool
                )(native, key.as_ptr(), b as i32))
            }
            // Win64 assigns XMM registers by argument position, including the object.
            "SetStatFloat" => {
                let Some(key) = text(image, a)? else {
                    return Ok(failure());
                };
                u64::from(method!(
                    native,
                    slot,
                    unsafe extern "C" fn(Interface, *const c_char, f32) -> bool
                )(native, key.as_ptr(), float(2)))
            }
            "UpdateAvgRateStat" => {
                let Some(key) = text(image, a)? else {
                    return Ok(failure());
                };
                u64::from(method!(
                    native,
                    slot,
                    unsafe extern "C" fn(Interface, *const c_char, f32, f64) -> bool
                )(
                    native,
                    key.as_ptr(),
                    float(2),
                    f64::from_bits(cpu.ymm[3][0]),
                ))
            }
            "GetAchievement" => {
                let Some(key) = text(image, a)? else {
                    return Ok(failure());
                };
                let mut achieved = false;
                let ok = method!(
                    native,
                    slot,
                    unsafe extern "C" fn(Interface, *const c_char, *mut bool) -> bool
                )(native, key.as_ptr(), &mut achieved);
                store(image, ok, &[(b, &[u8::from(achieved)])])?
            }
            "SetAchievement" => {
                let Some(key) = text(image, a)? else {
                    return Ok(failure());
                };
                let ok = method!(
                    native,
                    slot,
                    unsafe extern "C" fn(Interface, *const c_char) -> bool
                )(native, key.as_ptr());
                imports::note(&format!("Steam SetAchievement {key:?} accepted={ok}"));
                u64::from(ok)
            }
            "GetAchievementAndUnlockTime" => {
                let Some(key) = text(image, a)? else {
                    return Ok(failure());
                };
                let (mut achieved, mut time) = (false, 0u32);
                let ok = method!(
                    native,
                    slot,
                    unsafe extern "C" fn(Interface, *const c_char, *mut bool, *mut u32) -> bool
                )(native, key.as_ptr(), &mut achieved, &mut time);
                store(
                    image,
                    ok,
                    &[(b, &[u8::from(achieved)]), (c, &time.to_le_bytes())],
                )?
            }
            "GetAchievementIcon" => {
                let Some(key) = text(image, a)? else {
                    return Ok(failure());
                };
                int(method!(
                    native,
                    slot,
                    unsafe extern "C" fn(Interface, *const c_char) -> i32
                )(native, key.as_ptr()))
            }
            "GetAchievementDisplayAttribute" => {
                let (Some(key), Some(attribute)) = (text(image, a)?, text(image, b)?) else {
                    return Ok(failure());
                };
                return Ok(owned(method!(
                    native,
                    slot,
                    unsafe extern "C" fn(Interface, *const c_char, *const c_char) -> *const c_char
                )(
                    native, key.as_ptr(), attribute.as_ptr()
                )));
            }
            "GetAchievementName" => {
                return Ok(owned(method!(
                    native,
                    slot,
                    unsafe extern "C" fn(Interface, u32) -> *const c_char
                )(native, a as u32)));
            }
            "IndicateAchievementProgress" => {
                let Some(key) = text(image, a)? else {
                    return Ok(failure());
                };
                u64::from(method!(
                    native,
                    slot,
                    unsafe extern "C" fn(Interface, *const c_char, u32, u32) -> bool
                )(native, key.as_ptr(), b as u32, c as u32))
            }
            "GetUserStatInt32" | "GetUserStatFloat" => {
                let Some(key) = text(image, b)? else {
                    return Ok(failure());
                };
                let mut out = 0u32;
                let ok = method!(
                    native,
                    slot,
                    unsafe extern "C" fn(Interface, u64, *const c_char, *mut u32) -> bool
                )(native, a, key.as_ptr(), &mut out);
                store(image, ok, &[(c, &out.to_le_bytes())])?
            }
            "GetUserAchievement" => {
                let Some(key) = text(image, b)? else {
                    return Ok(failure());
                };
                let mut achieved = false;
                let ok = method!(
                    native,
                    slot,
                    unsafe extern "C" fn(Interface, u64, *const c_char, *mut bool) -> bool
                )(native, a, key.as_ptr(), &mut achieved);
                store(image, ok, &[(c, &[u8::from(achieved)])])?
            }
            "GetUserAchievementAndUnlockTime" => {
                let time_address = argument(0)?;
                let Some(key) = text(image, b)? else {
                    return Ok(failure());
                };
                let (mut achieved, mut time) = (false, 0u32);
                let ok = method!(
                    native,
                    slot,
                    unsafe extern "C" fn(
                        Interface,
                        u64,
                        *const c_char,
                        *mut bool,
                        *mut u32,
                    ) -> bool
                )(native, a, key.as_ptr(), &mut achieved, &mut time);
                store(
                    image,
                    ok,
                    &[
                        (c, &[u8::from(achieved)]),
                        (time_address, &time.to_le_bytes()),
                    ],
                )?
            }
            "GetAchievementProgressLimitsInt32" | "GetAchievementProgressLimitsFloat" => {
                let Some(key) = text(image, a)? else {
                    return Ok(failure());
                };
                let (mut low, mut high) = (0u32, 0u32);
                let ok = method!(
                    native,
                    slot,
                    unsafe extern "C" fn(Interface, *const c_char, *mut u32, *mut u32) -> bool
                )(native, key.as_ptr(), &mut low, &mut high);
                store(
                    image,
                    ok,
                    &[(b, &low.to_le_bytes()), (c, &high.to_le_bytes())],
                )?
            }
            "GetMostAchievedAchievementInfo" | "GetNextMostAchievedAchievementInfo" => {
                let next = name == "GetNextMostAchievedAchievementInfo";
                let (buffer, size, percent, state) = if next {
                    (b, c, argument(0)?, argument(1)?)
                } else {
                    (a, b, c, argument(0)?)
                };
                let size = size as u32 as usize;
                if buffer == 0 || !(1..=NAME).contains(&size) {
                    return Ok(failure());
                }
                let mut key = vec![0u8; size];
                let (mut share, mut achieved) = (0u32, false);
                let index = if next {
                    method!(
                        native,
                        slot,
                        unsafe extern "C" fn(
                            Interface,
                            i32,
                            *mut u8,
                            u32,
                            *mut u32,
                            *mut bool,
                        ) -> i32
                    )(
                        native,
                        a as i32,
                        key.as_mut_ptr(),
                        size as u32,
                        &mut share,
                        &mut achieved,
                    )
                } else {
                    method!(
                        native,
                        slot,
                        unsafe extern "C" fn(Interface, *mut u8, u32, *mut u32, *mut bool) -> i32
                    )(
                        native,
                        key.as_mut_ptr(),
                        size as u32,
                        &mut share,
                        &mut achieved,
                    )
                };
                store(
                    image,
                    index >= 0,
                    &[
                        (buffer, &key),
                        (percent, &share.to_le_bytes()),
                        (state, &[u8::from(achieved)]),
                    ],
                )?;
                int(index)
            }
            _ => {
                // Leaderboards and global statistics. Zero is Steam's own failure: an
                // invalid call handle, an empty list or false.
                imports::note(&format!("unsupported Steam {name}, reported as failed"));
                return Ok(failure());
            }
        }
    };
    Ok(Answer::Value(value))
}

fn text(image: &Image, address: u64) -> Result<Option<CString>> {
    if address == 0 {
        return Ok(None);
    }
    let bytes = byte_string(image, address, NAME, None)?;
    Ok(CString::new(bytes).ok())
}

unsafe fn owned(text: *const c_char) -> Answer {
    if text.is_null() {
        return Answer::Text(vec![0]);
    }
    Answer::Text(
        unsafe { std::ffi::CStr::from_ptr(text) }
            .to_bytes_with_nul()
            .to_vec(),
    )
}

/// Write the outputs of a successful call. The game keeps its own values after a failure.
fn store(image: &mut Image, ok: bool, outputs: &[(u64, &[u8])]) -> Result<u64> {
    if ok {
        for &(address, data) in outputs.iter().filter(|(address, _)| *address != 0) {
            let at = image.writable(address, data.len())?;
            image.mem[at..at + data.len()].copy_from_slice(data);
        }
    }
    Ok(u64::from(ok))
}

/// Log what Steam answered about the user's progress, without the user's identity.
pub(super) fn report(kind: i32, data: &[u8]) {
    if let Some(line) = describe(kind, data) {
        imports::note(&line);
    }
}

fn describe(kind: i32, data: &[u8]) -> Option<String> {
    let field = |at: usize| {
        data.get(at..at + 4)
            .map(|bytes| u32::from_le_bytes(bytes.try_into().unwrap()))
    };
    Some(match kind {
        117 => "Steam connection failed (IPCFailure_t)".into(),
        1101 => format!("Steam statistics received result={}", field(8)?),
        1102 => format!("Steam statistics stored result={}", field(8)?),
        1103 => {
            let name = data.get(9..137)?.split(|&b| b == 0).next()?;
            format!(
                "Steam achievement {:?} progress={}/{}",
                String::from_utf8_lossy(name),
                field(140)?,
                field(144)?
            )
        }
        _ => return None,
    })
}

#[cfg(test)]
#[path = "steam_stats_tests.rs"]
mod tests;
