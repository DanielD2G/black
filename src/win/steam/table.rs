//! The methods of any version of a Steam interface, for programs that take
//! their own arguments off the stack. `tools/wow-steam` makes the table.
use super::*;
use crate::wow::STEAM;
use crate::wow::layouts::{self, Layout};
use effect::Effect;

pub(super) struct Method {
    pub name: &'static str,
    /// The number of the method in the native client.
    slot: Option<usize>,
    result: u8,
    parameters: &'static [u8],
    pub effect: Effect,
}

impl Method {
    /// Which of the first two parameters is a text. The oldest versions of the
    /// statistics take the game before the name.
    fn text(&self) -> usize {
        usize::from(self.parameters.starts_with(b"ls"))
    }
}

/// The methods in the order of the Windows table.
pub(super) fn methods(version: &str) -> Option<Vec<Method>> {
    let mut lines = STEAM.lines();
    lines.find(|line| {
        line.strip_prefix("I ")
            .is_some_and(|l| l.split(' ').next() == Some(version))
    })?;
    lines
        .take_while(|line| line.starts_with("M "))
        .map(|line| {
            let (name, _) = line[2..].split_once(' ')?;
            let native = line.rsplit_once('@')?.1;
            let digits = native.len()
                - native
                    .trim_start_matches(|c: char| c.is_ascii_digit())
                    .len();
            let kinds = native[digits..].trim_start_matches('?').as_bytes();
            let (&result, parameters) = kinds.split_first()?;
            Some(Method {
                name,
                slot: native[..digits].parse().ok(),
                result,
                parameters,
                effect: Effect::of(version, name),
            })
        })
        .collect()
}

/// A parameter that the native client reads or fills in its own layout.
enum Copied {
    Structure {
        data: Vec<u8>,
        layout: &'static Layout,
        address: u64,
    },
    /// The pointers to the texts of a list, which only have to stay alive,
    /// then the list itself.
    Texts(#[allow(dead_code)] Vec<u64>, Box<[u64; 2]>),
}

impl Copied {
    /// A structure that the method can also read. The guest gets it back after the call.
    fn structure(image: &Image, letter: u8, address: u64) -> Result<Self> {
        let layout = layouts::structure(letter).ok_or("Steam structure")?;
        let mut data = vec![0; layout.native];
        let at = image.offset(address, layout.windows)?;
        layout.to_native(&image.mem[at..at + layout.windows], &mut data);
        Ok(Self::Structure {
            data,
            layout,
            address,
        })
    }

    fn texts(image: &Image, address: u64) -> Result<Self> {
        let word = u64::from(crate::wow::word());
        let list = image.read_word(address)?;
        let count = image.read32(address + word)?;
        if count > 1 << 16 {
            return Err("Steam list of texts".into());
        }
        let mut texts = Vec::with_capacity(count as usize);
        for i in 0..u64::from(count) {
            let text = image.read_word(list + word * i)?;
            let at = image.offset(text, 1)?;
            texts.push(image.mem[at..at + 1].as_ptr() as u64);
        }
        let list = Box::new([texts.as_ptr() as u64, count.into()]);
        Ok(Self::Texts(texts, list))
    }

    fn pointer(&mut self) -> u64 {
        match self {
            Self::Structure { data, .. } => data.as_mut_ptr() as u64,
            Self::Texts(_, list) => list.as_ptr() as u64,
        }
    }

    fn finish(&self, image: &mut Image) -> Result<()> {
        if let Self::Structure {
            data,
            layout,
            address,
        } = self
        {
            let at = image.writable(*address, layout.windows)?;
            layout.to_windows(data, &mut image.mem[at..at + layout.windows]);
        }
        Ok(())
    }
}

/// Register values for a native call: integers, floats and what goes on the stack.
#[derive(Default)]
struct Registers {
    integers: [u64; 7],
    floats: [f64; 4],
    stack: [u64; 4],
    /// Where to leave an identifier that the native client returns in a register.
    identifier: u64,
    copied: Vec<Copied>,
}

fn registers(method: &Method, cpu: &Cpu, image: &mut Image) -> Result<Registers> {
    let mut out = Registers::default();
    let (mut integers, mut floats) = (0, 0);
    for (index, kind) in method.parameters.iter().enumerate() {
        let position = index + 1;
        let stack = cpu.gpr[4] + 8 + 8 * position as u64;
        let value = match position {
            1..4 if matches!(kind, b'f' | b'd') => cpu.ymm[position][0],
            1..4 => cpu.gpr[[1, 2, 8, 9][position]],
            _ => image.read64(stack)?,
        };
        let value = match kind {
            b'f' | b'd' => {
                *out.floats.get_mut(floats).ok_or("Steam arguments")? = f64::from_bits(value);
                floats += 1;
                continue;
            }
            b'h' => {
                out.identifier = value;
                continue;
            }
            b's' | b'p' if value != 0 => {
                let at = match kind {
                    // Whoever writes here must see the page as the program would.
                    b'p' => image
                        .writable(value, 1)
                        .or_else(|_| image.offset(value, 1))?,
                    _ => image.offset(value, 1)?,
                };
                image.mem[at..at + 1].as_mut_ptr() as u64
            }
            b'i' => value & 0xffff_ffff,
            b'a' | b'A'..=b'Z' if value != 0 => {
                let mut copied = match kind {
                    b'a' => Copied::texts(image, value)?,
                    _ => Copied::structure(image, *kind, value)?,
                };
                let pointer = copied.pointer();
                out.copied.push(copied);
                pointer
            }
            _ => value,
        };
        if integers < 7 {
            out.integers[integers] = value;
        } else {
            *out.stack.get_mut(integers - 7).ok_or("Steam arguments")? = value;
        }
        integers += 1;
    }
    Ok(out)
}

/// `ISteamUtils::GetAPICallResult`. The kind of the result says how its data changes, and the
/// program asks with the size of its own.
fn ask_result(native: Interface, slot: usize, cpu: &Cpu, image: &mut Image) -> Result<u64> {
    type Call = unsafe extern "C" fn(Interface, u64, *mut u8, i32, i32, *mut bool) -> bool;
    let call = unsafe { method!(native, slot, Call) };
    steam_manual::call_result(image, cpu, |handle, data, size, kind, failed| unsafe {
        call(native, handle, data, size, kind, failed)
    })
}

impl System {
    /// A function in C of the SDK, which calls a method of the object that it takes. The
    /// method can have either name.
    pub(in crate::win) fn steam_flat_call(
        &mut self,
        image: &mut Image,
        cpu: &mut Cpu,
        names: [&str; 2],
    ) -> Result<u64> {
        let session = self.steam.as_mut().ok_or("no Steam session")?;
        let version = |object| {
            let mut known = session.extra.iter();
            let (version, _) = known.find(|(_, known)| known.1 == object)?;
            Some(version.clone())
        };
        let mut found = version(cpu.gpr[1]);
        if found.is_none() && crate::wow::enabled() {
            // The place for a structure comes before the object.
            cpu.gpr.swap(1, 2);
            found = version(cpu.gpr[1]);
        }
        let version = found.ok_or("invalid Steam interface")?;
        if !crate::wow::enabled() && !version.starts_with("SteamClient") {
            return Ok(0);
        }
        let table = session.tables.entry(version.clone());
        let table = table.or_insert_with(|| methods(&version).unwrap_or_default());
        let Some(index) = names
            .iter()
            .find_map(|name| table.iter().position(|m| m.name == *name))
        else {
            return Err(format!("unsupported {version}.{}", names[0]));
        };
        // A method leaves an identifier or a structure where the caller says. A function
        // returns what fits in its registers.
        let method = &table[index];
        let returned =
            method.parameters.first() == Some(&b'h') || method.name == "GetDigitalActionData";
        let place = cpu.gpr[4] + 8;
        if returned {
            image.put64(place, 0)?;
            cpu.gpr[9] = cpu.gpr[8];
            cpu.gpr[8] = cpu.gpr[2];
            cpu.gpr[2] = place;
        }
        let result = self.extra_steam_call(image, cpu, &format!("Valve.{version}.{index}"));
        let result = self.allow_gap(image, cpu.gpr[2], result)?;
        match returned {
            true => image.read64(place),
            false => Ok(result),
        }
    }

    pub(super) fn steam_table_call(
        &mut self,
        image: &mut Image,
        cpu: &mut Cpu,
        version: &str,
        index: usize,
    ) -> Result<u64> {
        let access = self.steam_access();
        let session = self.steam.as_mut().ok_or("no Steam session")?;
        let &(native, object) = session.extra.get(version).ok_or("Steam object missing")?;
        if cpu.gpr[1] != object {
            return Err("invalid Steam interface".into());
        }
        let table = match session.tables.entry(version.to_owned()) {
            std::collections::btree_map::Entry::Occupied(known) => known.into_mut(),
            std::collections::btree_map::Entry::Vacant(empty) => {
                empty.insert(methods(version).ok_or("Steam table")?)
            }
        };
        let method = table.get(index).ok_or("Steam method")?;
        let private = || !files::saves::of_the_player(|name| std::env::var_os(name));
        if let Some(cause) = method.effect.refusal(version, access, private) {
            let key = match method.name {
                "SetAchievement" => {
                    let name = cpu.gpr[[2, 8][method.text()]];
                    byte_string(image, name, 1024, None).unwrap_or_default()
                }
                _ => &[],
            };
            let key = String::from_utf8_lossy(key);
            imports::note(&format!("Steam {} not sent: {cause} {key}", method.name));
            return match method.result {
                b's' => self.steam_text(image, b"\0"),
                // The program reads the identifier through the answer. Zero is nobody.
                _ if method.parameters.first() == Some(&b'h') => {
                    Ok(steam_gaps::clear(image, cpu.gpr[2], 8))
                }
                _ => Ok(effect::failure(method.name)),
            };
        }
        hold_cloud(version);
        match method.name {
            // Steam only has warnings for a game that starts with `-debug_steamapi`.
            "SetWarningMessageHook" => return Ok(0),
            // The client gives the interfaces. The version comes last, behind the pipe.
            name if version.starts_with("SteamClient") && name.contains("GetISteam") => {
                let (user, wanted) = match method.parameters.len() {
                    2 => (session.user, cpu.gpr[8]),
                    _ => (cpu.gpr[2] as i32, cpu.gpr[9]),
                };
                let pipe = if method.parameters.len() == 2 {
                    cpu.gpr[2]
                } else {
                    cpu.gpr[8]
                };
                if pipe as i32 != session.pipe || user != session.user {
                    return Ok(0);
                }
                let wanted = string(image, wanted, false)?;
                return self.steam_interface(image, user, &wanted);
            }
            // The 64-bit SDK borrows the existing connection from SteamAPI_Init.
            // Only interface queries are routed through this table for it.
            _ if !crate::wow::enabled() => {
                return Err(format!("unsupported {version}.{}", method.name));
            }
            _ => {}
        }
        let Some(slot) = method
            .slot
            .filter(|_| method.result != b'x' && !method.parameters.contains(&b'x'))
        else {
            return Err(format!("unsupported {version}.{}", method.name));
        };
        if method.name == "GetAPICallResult" {
            return ask_result(native, slot, cpu, image);
        }
        let r = registers(method, cpu, image)?;
        let ([a, b, c, d, e, f, g], [s, t, u, v], [w, x, y, z]) = (r.integers, r.floats, r.stack);
        // Unused registers do not matter to the method.
        type Call<T> = unsafe extern "C" fn(
            Interface,
            u64,
            u64,
            u64,
            u64,
            u64,
            u64,
            u64,
            f64,
            f64,
            f64,
            f64,
            u64,
            u64,
            u64,
            u64,
        ) -> T;
        if matches!(method.result, b'f' | b'd') {
            let value = unsafe {
                method!(native, slot, Call<f64>)(
                    native, a, b, c, d, e, f, g, s, t, u, v, w, x, y, z,
                )
            };
            cpu.ymm[0][0] = value.to_bits();
            return Ok(cpu.gpr[0]);
        }
        let value = unsafe {
            method!(native, slot, Call<u64>)(native, a, b, c, d, e, f, g, s, t, u, v, w, x, y, z)
        };
        for copied in &r.copied {
            copied.finish(image)?;
        }
        match method.name {
            // The same lines as in `steam_stats`, with the name but not the player.
            "SetAchievement" if [a, b][method.text()] != 0 => {
                let key = [a, b][method.text()] as *const c_char;
                let key = unsafe { std::ffi::CStr::from_ptr(key) };
                let ok = value as u8 != 0;
                imports::note(&format!("Steam SetAchievement {key:?} accepted={ok}"));
            }
            "StoreStats" => {
                imports::note(&format!("Steam StoreStats accepted={}", value as u8 != 0));
            }
            _ => {}
        }
        Ok(match method.result {
            _ if r.identifier != 0 => {
                image.put64(r.identifier, value)?;
                r.identifier
            }
            b'v' => 0,
            b'b' => value & 0xff,
            b'i' => value & 0xffff_ffff,
            b's' if value != 0 => {
                let text = unsafe { std::ffi::CStr::from_ptr(value as *const c_char) };
                self.steam_text(image, text.to_bytes_with_nul())?
            }
            _ => value,
        })
    }
}

#[cfg(test)]
#[test]
fn the_table_keeps_the_native_order_and_the_registers() {
    let stats = methods("STEAMUSERSTATS_INTERFACE_VERSION011").unwrap();
    // The float form comes first on Windows and second in the client.
    assert_eq!((stats[1].name, stats[1].slot), ("GetStat_2", Some(2)));
    assert_eq!((stats[2].name, stats[2].slot), ("GetStat", Some(1)));
    assert!(methods("SteamUser999").is_none());
    let name = |version| {
        let methods = methods(version).unwrap();
        let unlock = methods.iter().find(|m| m.name == "SetAchievement");
        unlock.unwrap().text()
    };
    assert_eq!(name("STEAMUSERSTATS_INTERFACE_VERSION002"), 1);
    assert_eq!(name("STEAMUSERSTATS_INTERFACE_VERSION011"), 0);
    let average = stats
        .iter()
        .find(|m| m.name == "UpdateAvgRateStat")
        .unwrap();
    assert_eq!(average.parameters, b"sfd");
    let mut image = crate::tests::vm(&[0xc3]).image;
    let mut cpu = Cpu::default();
    let text = image.stack - 64;
    cpu.gpr[2] = text;
    cpu.ymm[2][0] = 7;
    cpu.ymm[3][0] = 9;
    let r = registers(average, &cpu, &mut image).unwrap();
    assert_eq!(r.floats[..2], [f64::from_bits(7), f64::from_bits(9)]);
    let at = image.offset(text, 1).unwrap();
    assert_eq!(r.integers[0], image.mem[at..at + 1].as_ptr() as u64);
}

#[cfg(test)]
#[test]
fn structures_change_their_layout_around_the_call() {
    let ugc = methods("STEAMUGC_INTERFACE_VERSION014").unwrap();
    let result = ugc.iter().find(|m| m.name == "GetQueryUGCResult").unwrap();
    assert_eq!(result.parameters, b"liE");
    let mut image = crate::tests::vm(&[0xc3]).image;
    let details = image.gs + 0x9000;
    image.put64(details + 8160, 0x1122_3344_5566_7788).unwrap();
    let mut cpu = Cpu::default();
    cpu.gpr[4] = image.stack - 1024;
    cpu.gpr[2] = 7;
    cpu.gpr[8] = 1;
    cpu.gpr[9] = details;
    let mut r = registers(result, &cpu, &mut image).unwrap();
    assert_eq!(r.integers[..2], [7, 1]);
    let owner = (r.integers[2] + 8156) as *mut u64;
    assert_eq!(unsafe { owner.read_unaligned() }, 0x1122_3344_5566_7788);
    unsafe { owner.write_unaligned(9) };
    r.copied.pop().unwrap().finish(&mut image).unwrap();
    assert_eq!(image.read64(details + 8160), Ok(9));

    let tags = ugc.iter().find(|m| m.name == "SetItemTags").unwrap();
    assert_eq!(tags.parameters, b"la");
    let (list, text) = (details, image.stack - 64);
    image.put64(list, list + 64).unwrap();
    image.put64(list + 8, 1).unwrap();
    image.put64(list + 64, text).unwrap();
    cpu.gpr[8] = list;
    let r = registers(tags, &cpu, &mut image).unwrap();
    let [texts, count] = unsafe { (r.integers[1] as *const [u64; 2]).read() };
    let at = image.offset(text, 1).unwrap();
    assert_eq!(count, 1);
    assert_eq!(
        unsafe { (texts as *const u64).read() },
        image.mem[at..at + 1].as_ptr() as u64
    );
}

#[cfg(test)]
#[test]
fn a_program_that_asks_for_a_result_gets_the_windows_layout() {
    unsafe extern "C" fn result(
        _: Interface,
        handle: u64,
        data: *mut u8,
        size: i32,
        kind: i32,
        failed: *mut bool,
    ) -> bool {
        // LeaderboardUGCSet_t as Linux packs it.
        assert_eq!((handle, size, kind), (7, 12, 1111));
        let packed = [1u32, 2, 3];
        unsafe {
            data.copy_from_nonoverlapping(packed.as_ptr().cast(), 12);
            failed.write(false);
        }
        true
    }
    let table = [result as *mut c_void];
    let mut object = table.as_ptr().cast_mut();
    let mut image = crate::tests::vm(&[0xc3]).image;
    let sp = image.stack - 1024;
    let mut cpu = Cpu::default();
    (cpu.gpr[2], cpu.gpr[4], cpu.gpr[8], cpu.gpr[9]) = (7, sp, sp + 112, 16);
    image.put64(sp + 40, 1111).unwrap();
    image.put64(sp + 48, sp + 80).unwrap();
    image.put64(sp + 80, 0xff).unwrap();
    assert_eq!(ask_result(&mut object, 0, &cpu, &mut image), Ok(1));
    assert_eq!(image.read64(sp + 80), Ok(0));
    assert_eq!(image.read64(sp + 112), Ok(1));
    assert_eq!(image.read64(sp + 120), Ok(3 << 32 | 2));
}
