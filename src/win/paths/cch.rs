use super::{Cpu, Image, Result, string, units, write};

const BAD: u64 = 0x80070057;
const SMALL: u64 = 0x8007007a;
const LONG: u64 = 0x800700ce;

fn drive(s: &str) -> bool {
    matches!(s.as_bytes(), [a, b':' | b'|', ..] if a.is_ascii_alphabetic())
}

fn prefix(s: &str, p: &str) -> bool {
    s.get(..p.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(p))
}

fn volume(s: &str) -> bool {
    prefix(s, r"\\?\Volume{")
        && s.as_bytes().get(47) == Some(&b'}')
        && s.as_bytes()[11..47].iter().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                *b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

fn unc(s: &str) -> usize {
    if prefix(s, r"\\?\UNC\") {
        8
    } else if s.starts_with(r"\\") && !s.starts_with(r"\\?") {
        2
    } else {
        0
    }
}

fn root(s: &str, include_share: bool) -> usize {
    let start = unc(s);
    if start != 0 {
        if !include_share {
            return start;
        }
        let mut end = start;
        for _ in 0..2 {
            let Some(n) = s[end..].find('\\') else {
                return s.len();
            };
            end += n + 1;
            if start == 2 && s[end..].starts_with('\\') {
                break;
            }
        }
        return end;
    }
    let n = if drive(s) {
        2
    } else if s.strip_prefix(r"\\?\").is_some_and(drive) {
        6
    } else if volume(s) {
        48
    } else if s.starts_with(r"\\?") {
        return 0;
    } else {
        0
    };
    n + usize::from(s.as_bytes().get(n) == Some(&b'\\'))
}

fn parent(s: &str) -> usize {
    let mut base = root(s, true);
    let start = unc(s);
    if start != 0 && base > start && s[..base].ends_with('\\') {
        base -= 1;
    }
    let mut end = s[base..].rfind('\\').map_or(base, |n| base + n);
    if end > base && s[..end].ends_with('\\') && s.as_bytes().get(end + 1) != Some(&b'?') {
        end -= 1;
    }
    end
}

fn combine(dir: &str, name: &str, append: bool) -> std::result::Result<String, u64> {
    let mut base = dir;
    let mut leaf = name;
    if drive(name) || name.starts_with(r"\\") {
        base = name;
        leaf = "";
    } else if let Some(s) = name.strip_prefix('\\') {
        if !append {
            base = &dir[..root(dir, true)];
        }
        leaf = s;
    }
    let mut path = String::with_capacity(base.len() + leaf.len() + 2);
    if unc(base) == 8 {
        path.push_str(r"\\");
        base = &base[8..];
    } else if let Some(disk) = base.strip_prefix(r"\\?\").filter(|p| drive(p)) {
        base = disk;
    }
    path.push_str(base);
    if !path.is_empty()
        && !path.ends_with('\\')
        && (!leaf.is_empty() || (path.len() == 2 && drive(&path)))
    {
        path.push('\\');
    }
    path.push_str(leaf);
    if units(&path, true) >= 260 {
        return Err(LONG);
    }
    if path.contains('.') {
        let floor = root(&path, false);
        let mut result = String::from(&path[..floor]);
        for part in path[floor..].split('\\') {
            match part {
                "." => continue,
                ".." => {
                    result.truncate(result.rfind('\\').unwrap_or(0).max(floor));
                    continue;
                }
                _ => {}
            }
            if result.len() > floor {
                result.push('\\');
            }
            result.push_str(part);
        }
        while result.ends_with('.') && !result.ends_with("*.") {
            result.pop();
        }
        path = result;
    }
    if path.is_empty() {
        path.push('\\');
    }
    Ok(path)
}

pub(in crate::win) fn call(image: &mut Image, cpu: &Cpu, op: &str) -> Result<u64> {
    let (out, size) = (cpu.gpr[1], cpu.gpr[2]);
    if out == 0 || size == 0 {
        return Ok(BAD);
    }
    if op == "PathCchSkipRoot" {
        let text = string(image, out, true)?;
        let n = root(&text, true);
        if n == 0 {
            return Ok(BAD);
        }
        image.put64(size, out + 2 * units(&text[..n], true) as u64)?;
        return Ok(0);
    }
    if size > 32768 {
        return Ok(BAD);
    }
    let cap = size as usize;
    let append = op == "PathCchAppend";
    if append || op == "PathCchCombine" {
        let (a, b) = if append {
            (out, cpu.gpr[8])
        } else {
            (cpu.gpr[8], cpu.gpr[9])
        };
        let read = |p| {
            if p == 0 {
                Ok(String::new())
            } else {
                string(image, p, true)
            }
        };
        let result = if a == 0 && b == 0 {
            Err(BAD)
        } else {
            combine(&read(a)?, &read(b)?, append)
        };
        let error = match result {
            Ok(text) => {
                let n = units(&text, true);
                if n < cap {
                    write(image, out, &text, true, n)?;
                    return Ok(0);
                }
                SMALL
            }
            Err(hr) => hr,
        };
        if !append {
            write(image, out, "", true, 0)?;
        }
        return Ok(error);
    }
    let path = string(image, out, true)?;
    if op == "PathCchAddBackslash" {
        let n = units(&path, true);
        let add = !path.is_empty() && !path.ends_with('\\');
        if n + usize::from(add) >= cap {
            return Ok(SMALL);
        }
        if !add {
            return Ok(1);
        }
        write(image, out + 2 * n as u64, "\\", true, 1)?;
        return Ok(0);
    }
    let end = if op == "PathCchRemoveFileSpec" {
        parent(&path)
    } else {
        if units(&path, true) >= cap {
            return Ok(BAD);
        }
        if !path.ends_with('\\') || path.len() <= root(&path, false) {
            return Ok(1);
        }
        path.len() - 1
    };
    let n = units(&path[..end], true);
    if n >= cap {
        return Ok(BAD);
    }
    if end == path.len() {
        return Ok(1);
    }
    write(image, out + 2 * n as u64, "", true, 0)?;
    Ok(0)
}
