use super::*;
use std::ops::Bound::{Excluded, Included, Unbounded};

#[derive(Default)]
pub(super) struct Block {
    start: u64,
    used: usize,
    capacity: usize,
}

pub(super) struct Value {
    name: String,
    data: String,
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
    let name = "SDL_DIRECTINPUT_ENABLED";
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
        let k = name.to_uppercase();
        let mut replacement = if value == 0 {
            if !self.environment.contains_key(&k) {
                return Ok(1);
            }
            None
        } else {
            let data = string(image, value, wide)?;
            if self.environment.len() >= 4096 && !self.environment.contains_key(&k) {
                set_error(image, 8)?;
                return Ok(0);
            }
            Some(Value {
                name,
                data,
                cached: [0; 2],
                offset: 0,
            })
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
