use super::*;
use std::fmt::Write;

fn checked_name(image: &Image, ptr: u64, wide: bool) -> std::result::Result<String, u32> {
    if ptr == 0 {
        return Err(87);
    }
    let name = string(image, ptr, wide).map_err(|_| 998u32)?;
    let size = (paths::units(&name, wide) + 1) * (1 + usize::from(wide));
    image.offset(ptr, size).map_err(|_| 998u32)?;
    Ok(name)
}

fn output_values(image: &mut Image, values: [(u64, u64); 3]) -> Result<u64> {
    if values
        .iter()
        .any(|&(p, _)| p != 0 && image.writable(p, 8).is_err())
    {
        return failure(image, 998, 0);
    }
    for (ptr, value) in values {
        if ptr != 0 {
            image.put64(ptr, value)?;
        }
    }
    Ok(1)
}

impl Local {
    pub(super) fn checked_path(
        &self,
        image: &Image,
        ptr: u64,
        wide: bool,
    ) -> std::result::Result<String, u32> {
        let name = checked_name(image, ptr, wide)?;
        let path = self.path(&name).map_err(|_| 123u32)?;
        if name.is_empty() || path.contains(['*', '?', '"', '<', '>', '|']) {
            return Err(123);
        }
        self.note(&name);
        Ok(path)
    }

    pub(in crate::win) fn times(&self, path: &str, modified: u64) -> [u64; 3] {
        let set = self.times.get(path).copied();
        let real = match self.files.get(path) {
            Some(file) => [file.created, file.modified, file.modified],
            None => match self.stored_time(path) {
                Some(time) => [time; 3],
                None => return set.unwrap_or([0, 0, modified]),
            },
        };
        // The times that a program sets last until it writes again.
        let [created, accessed, _] = set.unwrap_or_default();
        [
            if created != 0 { created } else { real[0] },
            if accessed != 0 { accessed } else { real[1] },
            real[2],
        ]
    }

    pub(super) fn file_time(&mut self, image: &mut Image, cpu: &Cpu, set: bool) -> Result<u64> {
        let [id, a, b, c] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let Some(h) = self.handles.get(&id) else {
            return failure(image, 6, 0);
        };
        let mut times = self.times(&h.path, h.data.modified());
        if !set {
            return output_values(image, [(a, times[0]), (b, times[1]), (c, times[2])]);
        }
        if h.access & WRITE_ATTRIBUTES == 0 || !matches!(h.data, Data::Temp(_) | Data::Directory) {
            return failure(image, 5, 0);
        }
        for (time, ptr) in times.iter_mut().zip([a, b, c]) {
            if ptr != 0 {
                match image.read64(ptr) {
                    Ok(0 | u64::MAX) => (),
                    Ok(value) if value <= i64::MAX as u64 => *time = value,
                    Ok(_) => return failure(image, 87, 0),
                    Err(_) => return failure(image, 998, 0),
                }
            }
        }
        if times != [0; 3] {
            let path = h.path.clone();
            if let Some(file) = self.files.get_mut(&path)
                && file.modified != times[2]
            {
                file.modified = times[2];
                self.keep_again(&path);
            }
            self.times.insert(path, times);
        }
        Ok(1)
    }

    pub(super) fn move_temp(&mut self, from: &str, to: String) {
        self.indices.remove(&to);
        if let Some(index) = self.indices.remove(from) {
            self.indices.insert(to.clone(), index);
        }
        self.attributes.remove(&to);
        if let Some(flags) = self.attributes.remove(from) {
            self.attributes.insert(to.clone(), flags);
        }
        self.times.remove(&to);
        if let Some(times) = self.times.remove(from) {
            self.times.insert(to.clone(), times);
        }
        let data = self.files.remove(from).unwrap();
        self.forget(from);
        if let Some(old) = self.files.insert(to.clone(), data) {
            self.bytes -= old.len();
        }
        self.keep_again(&to);
    }
}

impl System {
    pub(super) fn disk_space(&mut self, image: &mut Image, cpu: &Cpu, wide: bool) -> Result<u64> {
        let [dir, avail, total, free] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        if dir != 0 {
            let name = match checked_name(image, dir, wide) {
                Ok(name) => name,
                Err(e) => return failure(image, e, 0),
            };
            let drive = name.strip_prefix(r"\\?\").unwrap_or(&name);
            if drive.as_bytes().get(1) == Some(&b':') && !drive.starts_with(['c', 'C']) {
                return failure(image, 15, 0);
            }
            let Ok(path) = self.files.path(&name) else {
                return failure(image, 123, 0);
            };
            if name.is_empty() {
                return failure(image, 3, 0);
            }
            match self.input(&path) {
                Ok(data) if data.directory() => (),
                Ok(_) => return failure(image, 267, 0),
                Err(e) if e.kind() == io::ErrorKind::NotFound => return failure(image, 3, 0),
                Err(e) => return failure(image, io_error(&e), 0),
            }
        }
        let (size, remaining) = self
            .files
            .storage()
            .unwrap_or((MAX_TEMP as u64, (MAX_TEMP - self.files.bytes) as u64));
        output_values(
            image,
            [(total, size), (free, remaining), (avail, remaining)],
        )
    }

    pub(super) fn temp_file_name(
        &mut self,
        image: &mut Image,
        cpu: &Cpu,
        wide: bool,
    ) -> Result<u64> {
        let [dir, prefix, unique, out] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        if out == 0 {
            return failure(image, 87, 0);
        }
        let mut name = match checked_name(image, dir, wide) {
            Ok(name) => name,
            Err(e) => return failure(image, e, 0),
        };
        if name.is_empty() || !self.files.path(&name).is_ok_and(|p| self.has_directory(&p)) {
            return failure(image, 267, 0);
        }
        if !name.ends_with('\\') {
            name.push('\\');
        }
        if prefix != 0 {
            let prefix = match checked_name(image, prefix, wide) {
                Ok(prefix) => prefix,
                Err(e) => return failure(image, e, 0),
            };
            let mut left = 3;
            for ch in prefix.chars() {
                if ch.len_utf16() > left {
                    break;
                }
                if matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                    return failure(image, 123, 0);
                }
                name.push(ch);
                left -= ch.len_utf16();
            }
        }
        let start = name.len();
        let create = unique as u16 == 0;
        let mut number = if create {
            self.files.last_temp.wrapping_add(1).max(1)
        } else {
            unique as u16
        };
        for _ in 0..u16::MAX {
            name.truncate(start);
            write!(name, "{number:x}.tmp").unwrap();
            let units = paths::units(&name, wide);
            if units >= 260 {
                return failure(image, 206, 0);
            }
            let path = if create {
                let Ok(path) = self.files.path(&name) else {
                    return failure(image, 123, 0);
                };
                match self.look(&path) {
                    Ok(_) => {
                        number = number.wrapping_add(1).max(1);
                        continue;
                    }
                    Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                    Err(e) => return failure(image, io_error(&e), 0),
                }
                if !self.files.room(0) {
                    return failure(image, 4, 0);
                }
                Some(path)
            } else {
                None
            };
            if paths::write(image, out, &name, wide, units).is_err() {
                return failure(image, 998, 0);
            }
            if let Some(path) = path {
                self.files.note(&name);
                self.files.files.insert(path.clone(), Vec::new().into());
                self.files.keep(&path, false);
                self.files.last_temp = number;
            }
            return Ok(number.into());
        }
        failure(image, 80, 0)
    }

    pub(super) fn remove_directory(
        &mut self,
        image: &mut Image,
        dir: u64,
        wide: bool,
    ) -> Result<u64> {
        let path = match self.files.checked_path(image, dir, wide) {
            Ok(path) => path,
            Err(e) => return failure(image, e, 0),
        };
        if !self.directories.contains(&path) {
            let code = match self.look(&path) {
                Ok(data) if data.directory() => 5,
                Ok(_) => 267,
                Err(e)
                    if e.kind() == io::ErrorKind::NotFound
                        && path
                            .rsplit_once('\\')
                            .is_some_and(|(dir, _)| !self.has_directory(dir)) =>
                {
                    3
                }
                Err(e) => io_error(&e),
            };
            return failure(image, code, 0);
        }
        if path == "c:"
            || self.files.read_only(&path)
            || path == r"c:\programdata"
                && self
                    .files
                    .mount
                    .as_mut()
                    .is_some_and(|m| m.open(&path).is_ok())
        {
            return failure(image, 5, 0);
        }
        if self.files.directory().eq_ignore_ascii_case(&path) {
            return failure(image, 16, 0);
        }
        if self.files.handles.values().any(|h| h.path == path) {
            return failure(image, 32, 0);
        }
        let prefix = format!("{path}\\");
        if self
            .directories
            .range(prefix.clone()..)
            .next()
            .is_some_and(|p| p.starts_with(&prefix))
            || self
                .files
                .files
                .range(prefix.clone()..)
                .next()
                .is_some_and(|(p, _)| p.starts_with(&prefix))
            || self.files.unopened().any(|(p, ..)| p.starts_with(&prefix))
        {
            return failure(image, 145, 0);
        }
        std::sync::Arc::make_mut(&mut self.directories).remove(&path);
        self.files.keep_folder(&path, false);
        self.files.attributes.remove(&path);
        self.files.indices.remove(&path);
        self.files.times.remove(&path);
        Ok(1)
    }

    fn replace_path(
        &mut self,
        image: &Image,
        ptr: u64,
        wide: bool,
        backup: bool,
    ) -> std::result::Result<String, u32> {
        let path = self.files.checked_path(image, ptr, wide)?;
        match self.claim(&path) {
            Ok(Data::Temp(_)) => {
                if self.files.read_only(&path) {
                    return Err(5);
                }
                if self.files.in_use(&path) {
                    return Err(32);
                }
            }
            Ok(_) => return Err(5),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if !path
                    .rsplit_once('\\')
                    .is_some_and(|(dir, _)| self.has_directory(dir))
                {
                    return Err(3);
                }
                if !backup {
                    return Err(2);
                }
            }
            Err(e) => return Err(io_error(&e)),
        }
        Ok(path)
    }

    pub(super) fn replace_file(&mut self, image: &mut Image, cpu: &Cpu, wide: bool) -> Result<u64> {
        let [old, new, backup, flags] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        if old == 0 || new == 0 || flags as u32 & !6 != 0 {
            return failure(image, 87, 0);
        }
        for offset in [40, 48] {
            match image.read64(cpu.gpr[4].wrapping_add(offset)) {
                Ok(0) => (),
                Ok(_) => return failure(image, 87, 0),
                Err(_) => return failure(image, 998, 0),
            }
        }
        let old = match self.replace_path(image, old, wide, false) {
            Ok(path) => path,
            Err(e) => return failure(image, e, 0),
        };
        let new = match self.replace_path(image, new, wide, false) {
            Ok(path) => path,
            Err(e) => return failure(image, e, 0),
        };
        if new == old {
            return failure(image, 87, 0);
        }
        if backup != 0 {
            let backup = match self.replace_path(image, backup, wide, true) {
                Ok(path) => path,
                Err(e) => return failure(image, e, 0),
            };
            if backup == old || backup == new {
                return failure(image, 87, 0);
            }
            self.files.move_temp(&old, backup);
        }
        self.files.move_temp(&new, old);
        Ok(1)
    }
}
