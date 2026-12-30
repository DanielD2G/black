use super::*;
use std::ops::Bound::{Excluded, Included, Unbounded};

#[derive(Default)]
pub(super) struct Block {
    start: u64,
    used: usize,
    capacity: usize,
    crt: [CrtTable; 2],
}

#[derive(Default)]
struct CrtTable {
    initial: u64,
    current: u64,
}

fn crt_slot(image: &Image, wide: bool) -> u64 {
    image.gs + 0x6030 + u64::from(wide) * 8
}

pub(super) struct Value {
    name: String,
    pub(super) data: String,
    cached: [u64; 2],
    offset: usize,
}

impl Value {
    fn fresh(name: String, data: String) -> Self {
        Self {
            name,
            data,
            cached: [0; 2],
            offset: 0,
        }
    }
}

impl System {
    pub(super) fn child_environment(
        &self,
        image: &Image,
        ptr: u64,
        unicode: bool,
    ) -> Result<BTreeMap<String, Value>> {
        if ptr == 0 {
            return Ok(self
                .environment
                .iter()
                .map(|(k, v)| (k.clone(), Value::fresh(v.name.clone(), v.data.clone())))
                .collect());
        }
        let mut values = BTreeMap::new();
        let mut p = ptr;
        while p - ptr < crate::pe::PARAMS_RESERVE as u64 && values.len() < 4096 {
            let line = string(image, p, unicode)?;
            if line.is_empty() {
                return Ok(values);
            }
            let split = line[usize::from(line.starts_with('='))..]
                .find('=')
                .ok_or("environment entry")?
                + usize::from(line.starts_with('='));
            let key = &line[..split];
            let bytes = (paths::units(&line, unicode) + 1) * (1 + usize::from(unicode));
            p = p.checked_add(bytes as u64).ok_or("environment range")?;
            values
                .entry(key.to_uppercase())
                .or_insert_with(|| Value::fresh(key.to_owned(), line[split + 1..].to_owned()));
        }
        Err("environment limit".into())
    }
}

pub(super) fn initial() -> BTreeMap<String, Value> {
    let entry = |name: &str, data| {
        (
            name.to_owned(),
            Value {
                name: name.to_owned(),
                data,
                cached: [0; 2],
                offset: 0,
            },
        )
    };
    BTreeMap::from([
        entry("NUMBER_OF_PROCESSORS", logical_processors().to_string()),
        entry("PROCESSOR_ARCHITECTURE", "AMD64".to_owned()),
        // SDL2 disables its entire Windows joystick driver when DirectInput COM creation fails.
        entry("SDL_DIRECTINPUT_ENABLED", "0".to_owned()),
        // SDL2 otherwise prefers WM_INPUT to XInput. Only the mouse currently
        // supplies raw messages, so let SDL poll the controller directly.
        entry("SDL_JOYSTICK_RAWINPUT", "0".to_owned()),
    ])
}

#[test]
fn amd64_environment_is_inherited_unless_overridden_or_replaced() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    sys.init_process_params(&mut img).unwrap();
    let (key, data) = (img.stack - 128, img.stack - 256);
    let name = "PROCESSOR_ARCHITECTURE";
    paths::write(&mut img, key, name, true, name.len()).unwrap();
    let initial = sys.crt_variable(&mut img, key, true).unwrap();
    assert_eq!(string(&img, initial, true).unwrap(), "AMD64");
    assert_eq!(
        sys.child_environment(&img, 0, false).unwrap()[name].data,
        "AMD64"
    );
    paths::write(&mut img, data, "other=1\0", true, 8).unwrap();
    let explicit = sys.child_environment(&img, data, true).unwrap();
    assert_eq!(explicit["OTHER"].data, "1");
    assert!(!explicit.contains_key(name));
    paths::write(&mut img, data, "guest", true, 5).unwrap();
    assert_eq!(sys.set_variable(&mut img, key, data, true), Ok(1));
    assert_eq!(
        sys.child_environment(&img, 0, true).unwrap()[name].data,
        "guest"
    );
    assert_eq!(sys.set_variable(&mut img, key, 0, true), Ok(1));
    assert!(
        !sys.child_environment(&img, 0, true)
            .unwrap()
            .contains_key(name)
    );
}

#[test]
fn guest_can_override_or_remove_sdl_input_default() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    sys.init_process_params(&mut img).unwrap();
    let (key, data) = (img.stack - 128, img.stack - 256);
    for name in ["SDL_DIRECTINPUT_ENABLED", "SDL_JOYSTICK_RAWINPUT"] {
        paths::write(&mut img, key, name, true, name.len()).unwrap();
        let first = sys.crt_variable(&mut img, key, true).unwrap();
        assert_eq!(string(&img, first, true).unwrap(), "0");
        paths::write(&mut img, data, "1", true, 1).unwrap();
        assert_eq!(sys.set_variable(&mut img, key, data, true), Ok(1));
        let changed = sys.crt_variable(&mut img, key, true).unwrap();
        assert_eq!(string(&img, changed, true).unwrap(), "1");
        assert_eq!(sys.set_variable(&mut img, key, 0, true), Ok(1));
        assert_eq!(sys.crt_variable(&mut img, key, true), Ok(0));
    }
}

impl System {
    pub(super) fn init_environment(&mut self, image: &mut Image) -> Result<()> {
        if self.launch.env.start != 0 {
            return Ok(());
        }
        self.launch.env.start = image.process_params() + paths::ENV_OFFSET as u64;
        self.launch.env.capacity = crate::pe::PARAMS_RESERVE - paths::ENV_OFFSET;
        for (key, mut value) in std::mem::take(&mut self.environment) {
            value.offset = self.edit_environment(image, &key, Some(&value))?;
            self.environment.insert(key, value);
        }
        Ok(())
    }

    fn edit_environment(
        &mut self,
        image: &mut Image,
        key: &str,
        value: Option<&Value>,
    ) -> Result<usize> {
        let block = &self.launch.env;
        let start = self
            .environment
            .range::<str, _>((Included(key), Unbounded))
            .next()
            .map_or(block.used, |(_, v)| v.offset);
        let end = self
            .environment
            .range::<str, _>((Excluded(key), Unbounded))
            .next()
            .map_or(block.used, |(_, v)| v.offset);
        let line = value.map(|v| format!("{}={}", v.name, v.data));
        let len = line.as_ref().map_or(0, |s| 2 * (paths::units(s, true) + 1));
        let used = block.used - (end - start) + len;
        let bytes = (used + 2).max(4);
        if bytes > block.capacity {
            let capacity = bytes.next_power_of_two();
            let ptr = self.alloc(image, capacity as u64)?;
            // The PEB owns this storage, unlike copies from GetEnvironmentStringsW.
            self.allocations.remove(&ptr);
            let block = &mut self.launch.env;
            let src = image.offset(block.start, block.used)?;
            let dst = image.writable(ptr, capacity)?;
            image.mem.copy_within(src..src + block.used, dst);
            if block.start != image.process_params() + paths::ENV_OFFSET as u64 {
                self.recycled
                    .entry(block.capacity as u64)
                    .or_default()
                    .push(block.start);
            }
            block.start = ptr;
            block.capacity = capacity;
        }
        let block = &mut self.launch.env;
        let base = image.writable(block.start, bytes.max(block.used))?;
        if start + len != end {
            image
                .mem
                .copy_within(base + end..base + block.used, base + start + len);
            for (_, next) in self
                .environment
                .range_mut::<str, _>((Excluded(key), Unbounded))
            {
                next.offset = next.offset - (end - start) + len;
            }
        }
        if let Some(line) = line {
            paths::write(image, block.start + start as u64, &line, true, len / 2 - 1)?;
        }
        image.mem[base + used..base + bytes].fill(0);
        block.used = used;
        image.put64(image.process_params() + 0x80, block.start)?;
        image.put64(image.process_params() + 0x3f0, bytes as u64)?;
        Ok(start)
    }

    fn refresh_crt_table(&mut self, image: &mut Image, wide: bool) -> Result<()> {
        let entries: Vec<_> = self
            .environment
            .values()
            .filter(|v| !v.name.starts_with('='))
            .map(|v| format!("{}={}", v.name, v.data))
            .collect();
        let list = self.string_list(image, &entries, wide)?;
        image.put_word(crt_slot(image, wide), list)?;
        let table = &mut self.launch.env.crt[wide as usize];
        let previous = std::mem::replace(&mut table.current, list);
        // The initial vector may still be main's envp after a call to _putenv_s.
        if table.initial == 0 {
            table.initial = list;
        } else if previous != table.initial {
            self.free(previous);
        }
        Ok(())
    }

    pub(super) fn crt_environment(&mut self, image: &mut Image, op: &str) -> Result<u64> {
        let wide = op.contains("_wide_") || op == "__p__wenviron";
        if self.launch.env.crt[wide as usize].initial == 0 {
            self.refresh_crt_table(image, wide)?;
        }
        Ok(if op.starts_with("_initialize_") {
            0
        } else if op.starts_with("_get_initial_") {
            self.launch.env.crt[wide as usize].initial
        } else {
            crt_slot(image, wide)
        })
    }

    pub(super) fn set_variable(
        &mut self,
        image: &mut Image,
        key: u64,
        value: u64,
        wide: bool,
    ) -> Result<u64> {
        let name = if key == 0 {
            String::new()
        } else {
            string(image, key, wide)?
        };
        if name.is_empty() || name.contains('=') {
            set_error(image, 87)?;
            return Ok(0);
        }
        let data = if value == 0 {
            None
        } else {
            Some(string(image, value, wide)?)
        };
        self.replace_variable(image, name, data)
    }

    pub(super) fn put_environment(
        &mut self,
        image: &mut Image,
        ptr: u64,
        wide: bool,
    ) -> Result<u64> {
        let line = if ptr == 0 {
            String::new()
        } else {
            string(image, ptr, wide)?
        };
        let Some((name, value)) = line.split_once('=').filter(|(name, _)| !name.is_empty()) else {
            convert::errno(image, 22)?;
            return Ok(u32::MAX.into());
        };
        let data = (!value.is_empty()).then(|| value.to_owned());
        match self.replace_variable(image, name.to_owned(), data) {
            Ok(1) => return Ok(0),
            Ok(_) => (),
            Err(e) if matches!(e.as_str(), "guest heap exhausted" | "heap extension failed") => (),
            Err(e) => return Err(e),
        }
        convert::errno(image, 12)?;
        Ok(u32::MAX.into())
    }

    fn replace_variable(
        &mut self,
        image: &mut Image,
        name: String,
        data: Option<String>,
    ) -> Result<u64> {
        let k = name.to_uppercase();
        let mut replacement = if let Some(data) = data {
            if self.environment.len() >= 4096 && !self.environment.contains_key(&k) {
                set_error(image, 8)?;
                return Ok(0);
            }
            Some(Value::fresh(name, data))
        } else {
            if !self.environment.contains_key(&k) {
                return Ok(1);
            }
            None
        };
        if self.launch.env.start != 0 {
            let offset = self.edit_environment(image, &k, replacement.as_ref())?;
            if let Some(var) = &mut replacement {
                var.offset = offset;
            }
        }
        let old = match replacement {
            Some(var) => self.environment.insert(k, var),
            None => self.environment.remove(&k),
        };
        if let Some(old) = old {
            for ptr in old.cached {
                if ptr != 0 {
                    self.free(ptr);
                }
            }
        }
        for wide in [false, true] {
            if self.launch.env.crt[wide as usize].current != 0 {
                self.refresh_crt_table(image, wide)?;
            }
        }
        Ok(1)
    }

    pub(super) fn expand_variables(
        &self,
        image: &mut Image,
        src: u64,
        dst: u64,
        capacity: usize,
        wide: bool,
    ) -> Result<u64> {
        let input = if src == 0 {
            String::new()
        } else {
            string(image, src, wide)?
        };
        let limit = if dst == 0 {
            0
        } else if wide {
            capacity.min(32767)
        } else {
            capacity
        };
        let mut output = Vec::with_capacity(input.len().min(limit) * (wide as usize + 1));
        let mut rest = input.as_str();
        let mut required = 0;
        let mut terminate = false;
        while !rest.is_empty() {
            let mut variable = None;
            let end = if let Some(tail) = rest.strip_prefix('%') {
                if let Some(n) = tail.find('%') {
                    let name = &tail[..n];
                    variable = if name
                        .bytes()
                        .all(|b| b.is_ascii() && !b.is_ascii_lowercase())
                    {
                        self.environment.get(name)
                    } else {
                        self.environment.get(&name.to_uppercase())
                    };
                    n + 2
                } else {
                    rest.len()
                }
            } else {
                rest.find('%').unwrap_or(rest.len())
            };
            let text = variable.map_or(&rest[..end], |v| v.data.as_str());
            rest = &rest[end..];
            let n = paths::units(text, wide);
            let space = limit.saturating_sub(required);
            required += n;
            if space == 0 {
                continue;
            }
            if wide {
                // Windows can truncate literal text, but a substitution must fit in full.
                if variable.is_some() {
                    terminate = true;
                    if n >= space {
                        continue;
                    }
                } else if space > 1 {
                    terminate = false;
                }
                output.extend(
                    text.encode_utf16()
                        .take(space - 1)
                        .flat_map(u16::to_le_bytes),
                );
            } else if required + 1 < limit {
                if text.is_ascii() {
                    output.extend_from_slice(text.as_bytes());
                } else {
                    output.extend(text.chars().map(|c| {
                        let c = c as u32;
                        if c <= 255 {
                            c as u8
                        } else {
                            u16::try_from(c)
                                .ok()
                                .and_then(cp1252_encode)
                                .unwrap_or(b'?')
                        }
                    }));
                }
            }
        }
        required += 1;
        if wide {
            if terminate || required <= limit {
                output.extend([0, 0]);
            }
        } else {
            // The ANSI entry point requests one extra byte even for an exact fit.
            if required >= capacity {
                required += 1;
                output.clear();
            }
            if dst != 0 {
                output.push(0);
            }
        }
        if !output.is_empty() {
            let at = image.writable(dst, output.len())?;
            image.mem[at..at + output.len()].copy_from_slice(&output);
        }
        Ok(required as u64)
    }

    pub(super) fn get_variable(
        &self,
        image: &mut Image,
        key: u64,
        out: u64,
        capacity: usize,
        wide: bool,
    ) -> Result<u64> {
        if key == 0 {
            set_error(image, 87)?;
            return Ok(0);
        }
        let k = string(image, key, wide)?.to_uppercase();
        let Some(var) = self.environment.get(&k) else {
            set_error(image, 203)?;
            return Ok(0);
        };
        let n = paths::units(&var.data, wide);
        if capacity <= n {
            return Ok(n as u64 + 1);
        }
        if out == 0 {
            set_error(image, 87)?;
            return Ok(0);
        }
        paths::write(image, out, &var.data, wide, n)?;
        if n == 0 {
            set_error(image, 0)?
        }
        Ok(n as u64)
    }

    pub(super) fn crt_variable(&mut self, image: &mut Image, key: u64, wide: bool) -> Result<u64> {
        if key == 0 {
            return Ok(0);
        }
        let k = string(image, key, wide)?.to_uppercase();
        let Some(var) = self.environment.get(&k) else {
            return Ok(0);
        };
        let p = var.cached[wide as usize];
        if p != 0 {
            return Ok(p);
        }
        let n = paths::units(&var.data, wide);
        let p = self.alloc(image, (n as u64 + 1) << wide as u32)?;
        let var = self.environment.get_mut(&k).unwrap();
        paths::write(image, p, &var.data, wide, n)?;
        var.cached[wide as usize] = p;
        Ok(p)
    }

    pub(super) fn environment_block(&mut self, image: &mut Image, wide: bool) -> Result<u64> {
        let mut block = String::new();
        for var in self.environment.values() {
            block.push_str(&var.name);
            block.push('=');
            block.push_str(&var.data);
            block.push('\0');
        }
        if block.is_empty() {
            block.push('\0')
        }
        let n = paths::units(&block, wide);
        let p = self.alloc(image, (n as u64 + 1) << wide as u32)?;
        paths::write(image, p, &block, wide, n)?;
        Ok(p)
    }
}

#[test]
fn windows_secure_environment_counts_the_terminator() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let out = img.stack - 256;
    let key = out - 128;
    paths::write(&mut img, key, "PROCESSOR_ARCHITECTURE", false, 22).unwrap();
    img.put64(out, u64::MAX).unwrap();
    assert_eq!(
        nls::invoke(
            &mut img,
            "api-ms-win-crt-environment-l1-1-0.dll!getenv_s",
            &[out, 0, 0, key]
        )
        .0,
        0
    );
    assert_eq!(img.read64(out), Ok(6));
}

impl System {
    pub(super) fn secure_environment(
        &mut self,
        img: &mut Image,
        cpu: &Cpu,
        op: &str,
    ) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let wide = op.starts_with("_w");
        let fail = |img: &mut Image, err: u32| {
            convert::errno(img, err)?;
            Ok(u64::from(err))
        };
        if a == 0 {
            return fail(img, 22);
        }
        if matches!(op, "_putenv_s" | "_wputenv_s") {
            if b == 0 {
                return fail(img, 22);
            }
            let name = string(img, a, wide)?;
            if name.is_empty() || name.contains('=') {
                return fail(img, 22);
            }
            let value = if string(img, b, wide)?.is_empty() {
                0
            } else {
                b
            };
            return match self.set_variable(img, a, value, wide) {
                Ok(1) => Ok(0),
                Ok(_) => fail(img, 12),
                Err(e)
                    if matches!(e.as_str(), "guest heap exhausted" | "heap extension failed") =>
                {
                    fail(img, 12)
                }
                Err(e) => Err(e),
            };
        }
        let dup = matches!(op, "_dupenv_s" | "_wdupenv_s");
        img.put64(a, 0)?;
        if dup && b != 0 {
            img.put64(b, 0)?;
        }
        if !dup {
            if (b == 0) != (c == 0) {
                return fail(img, 22);
            }
            if c != 0 {
                paths::write(img, b, "", wide, 0)?;
            }
        }
        let key = if dup { c } else { d };
        if key == 0 {
            return fail(img, 22);
        }
        let name = string(img, key, wide)?.to_uppercase();
        let Some(var) = self.environment.get(&name) else {
            return Ok(0);
        };
        let n = paths::units(&var.data, wide);
        let needed = n as u64 + 1;
        if dup {
            let ptr = match self.alloc(img, needed << u32::from(wide)) {
                Ok(ptr) => ptr,
                Err(e)
                    if matches!(e.as_str(), "guest heap exhausted" | "heap extension failed") =>
                {
                    return fail(img, 12);
                }
                Err(e) => return Err(e),
            };
            paths::write(img, ptr, &self.environment[&name].data, wide, n)?;
            img.put64(a, ptr)?;
            if b != 0 {
                img.put64(b, needed)?;
            }
        } else {
            img.put64(a, needed)?;
            if b != 0 {
                if c < needed {
                    return fail(img, 34);
                }
                paths::write(img, b, &var.data, wide, n)?;
            }
        }
        Ok(0)
    }
}

#[test]
fn windows_secure_environment_copies_wide_values_and_checks_parameters() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    sys.init_process_params(&mut img).unwrap();
    let mut cpu = Cpu::default();
    cpu.gpr[4] = img.stack - 128;
    let p = img.stack - 512;
    let [name, data, out, size, copy] = [p, p + 32, p + 80, p + 120, p + 128];
    let mut call = |img: &mut Image, op: &str, args: [u64; 4]| {
        cpu.gpr[4] = img.stack - 128;
        [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]] = args;
        sys.call(&format!("ucrtbase.dll!{op}"), &mut cpu, img, false, &[])
            .unwrap();
        cpu.gpr[0]
    };
    paths::write(&mut img, name, "probe", true, 5).unwrap();
    paths::write(&mut img, data, "λ🌎", true, 3).unwrap();
    assert_eq!(call(&mut img, "_wputenv_s", [name, data, 0, 0]), 0);
    assert_eq!(call(&mut img, "_wgetenv_s", [size, out, 3, name]), 34);
    assert_eq!(img.read64(size), Ok(4));
    assert_eq!(string(&img, out, true).unwrap(), "");
    assert_eq!(call(&mut img, "_wdupenv_s", [copy, size, name, 0]), 0);
    let saved = img.read64(copy).unwrap();
    assert_eq!(img.read64(size), Ok(4));
    assert_eq!(call(&mut img, "_wputenv_s", [name, data + 6, 0, 0]), 0);
    assert_eq!(call(&mut img, "_wdupenv_s", [copy, size, name, 0]), 0);
    assert_eq!(img.read64(copy), Ok(0));
    assert_eq!(img.read64(size), Ok(0));
    assert_eq!(string(&img, saved, true).unwrap(), "λ🌎");
    for (op, args) in [
        ("getenv_s", [size, 0, 1, name]),
        ("_dupenv_s", [copy, size, 0, 0]),
        ("_putenv_s", [name, 0, 0, 0]),
    ] {
        assert_eq!(call(&mut img, op, args), 22);
        assert_eq!(img.read32(img.teb + 0x6050), Ok(22));
    }
    assert!(sys.free(saved).is_some());
}

#[test]
fn crt_vectors_keep_initial_entries_and_update_both_pointer_slots() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    sys.environment.clear();
    sys.environment
        .insert("=C:".into(), Value::fresh("=C:".into(), "C:\\Temp".into()));
    sys.init_process_params(&mut img).unwrap();
    let mut cpu = Cpu::default();
    let mut call = |img: &mut Image, name: &str, a: u64, b: u64| {
        cpu.gpr[4] = img.stack - 64;
        cpu.gpr[1] = a;
        cpu.gpr[2] = b;
        sys.call(name, &mut cpu, img, false, &[]).unwrap();
        cpu.gpr[0]
    };
    let init = "api-ms-win-crt-runtime-l1-1-0.dll!_initialize_wide_environment";
    let current = "api-ms-win-crt-environment-l1-1-0.dll!__p__wenviron";
    let initial = "ucrtbase.dll!_get_initial_wide_environment";
    assert_eq!(call(&mut img, init, 0, 0), 0);
    let wide = call(&mut img, current, 0, 0);
    let narrow = call(&mut img, "msvcrt.dll!__p__environ", 0, 0);
    let original = call(&mut img, initial, 0, 0);
    assert_eq!(img.read_word(wide), Ok(original));
    assert_eq!(img.read_word(original), Ok(0));
    let key = img.stack - 256;
    let value = img.stack - 512;
    paths::write(&mut img, key, "Test", true, 4).unwrap();
    for data in ["first", "a=b", ""] {
        paths::write(&mut img, value, data, true, data.len()).unwrap();
        assert_eq!(call(&mut img, "ucrtbase.dll!_wputenv_s", key, value), 0);
        assert_eq!(call(&mut img, init, 0, 0), 0);
        assert_eq!(call(&mut img, current, 0, 0), wide);
        assert_eq!(call(&mut img, initial, 0, 0), original);
        assert_eq!(img.read_word(original), Ok(0));
        for (slot, unicode) in [(narrow, false), (wide, true)] {
            let table = img.read_word(slot).unwrap();
            let first = img.read_word(table).unwrap();
            if data.is_empty() {
                assert_eq!(first, 0);
            } else {
                assert_eq!(
                    string(&img, first, unicode).unwrap(),
                    format!("Test={data}")
                );
                assert_eq!(img.read_word(table + 8), Ok(0));
            }
        }
    }
}

#[test]
fn putenv_splits_only_the_first_separator_and_removes_empty_values() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    sys.init_process_params(&mut img).unwrap();
    let p = img.stack - 512;
    let mut cpu = Cpu::default();
    cpu.gpr[4] = img.stack - 128;
    cpu.gpr[1] = p;
    for (wide, line, expected) in [
        (false, "probe=x=y", Some("x=y")),
        (true, "Probe=λ", Some("λ")),
        (false, "PROBE=", None),
    ] {
        let op = if wide { "_wputenv" } else { "_putenv" };
        paths::write(&mut img, p, line, wide, paths::units(line, wide)).unwrap();
        sys.call(
            &format!("api-ms-win-crt-environment-l1-1-0.dll!{op}"),
            &mut cpu,
            &mut img,
            false,
            &[],
        )
        .unwrap();
        assert_eq!(cpu.gpr[0], 0);
        assert_eq!(string(&img, p, wide).unwrap(), line);
        assert_eq!(
            sys.environment.get("PROBE").map(|v| v.data.as_str()),
            expected
        );
    }
    for line in ["", "key", "=value"] {
        paths::write(&mut img, p, line, false, line.len()).unwrap();
        assert_eq!(sys.put_environment(&mut img, p, false).unwrap() as i32, -1);
        assert_eq!(img.read32(img.teb + 0x6050), Ok(22));
    }
}
