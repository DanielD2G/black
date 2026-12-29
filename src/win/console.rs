use super::*;

const WIDTH: usize = 80;
const HEIGHT: usize = 25;
const MAX_CELLS: usize = 262144;
const FIRST: u64 = 0x4c00_0000;
const OEM: u32 = 437;

const HIGH: [u16; 128] = [
    0xc7, 0xfc, 0xe9, 0xe2, 0xe4, 0xe0, 0xe5, 0xe7, 0xea, 0xeb, 0xe8, 0xef, 0xee, 0xec, 0xc4, 0xc5,
    0xc9, 0xe6, 0xc6, 0xf4, 0xf6, 0xf2, 0xfb, 0xf9, 0xff, 0xd6, 0xdc, 0xa2, 0xa3, 0xa5, 0x20a7,
    0x192, 0xe1, 0xed, 0xf3, 0xfa, 0xf1, 0xd1, 0xaa, 0xba, 0xbf, 0x2310, 0xac, 0xbd, 0xbc, 0xa1,
    0xab, 0xbb, 0x2591, 0x2592, 0x2593, 0x2502, 0x2524, 0x2561, 0x2562, 0x2556, 0x2555, 0x2563,
    0x2551, 0x2557, 0x255d, 0x255c, 0x255b, 0x2510, 0x2514, 0x2534, 0x252c, 0x251c, 0x2500, 0x253c,
    0x255e, 0x255f, 0x255a, 0x2554, 0x2569, 0x2566, 0x2560, 0x2550, 0x256c, 0x2567, 0x2568, 0x2564,
    0x2565, 0x2559, 0x2558, 0x2552, 0x2553, 0x256b, 0x256a, 0x2518, 0x250c, 0x2588, 0x2584, 0x258c,
    0x2590, 0x2580, 0x3b1, 0xdf, 0x393, 0x3c0, 0x3a3, 0x3c3, 0xb5, 0x3c4, 0x3a6, 0x398, 0x3a9,
    0x3b4, 0x221e, 0x3c6, 0x3b5, 0x2229, 0x2261, 0xb1, 0x2265, 0x2264, 0x2320, 0x2321, 0xf7,
    0x2248, 0xb0, 0x2219, 0xb7, 0x221a, 0x207f, 0xb2, 0x25a0, 0xa0,
];

pub(super) fn decode(c: u8) -> u16 {
    if c < 128 {
        c.into()
    } else {
        HIGH[c as usize - 128]
    }
}

fn encode(c: u16) -> u8 {
    if c < 128 {
        c as u8
    } else {
        HIGH.iter()
            .position(|&n| n == c)
            .map_or(b'?', |i| 128 + i as u8)
    }
}

fn fail(img: &mut Image, code: u32) -> Result<u64> {
    set_error(img, code)?;
    Ok(0)
}

fn coord(v: u64) -> (usize, usize) {
    (v as u16 as usize, (v >> 16) as u16 as usize)
}

#[derive(Default)]
pub(super) struct Console {
    next: u32,
    screen: Option<Screen>,
}

impl Console {
    pub(super) fn owns(&self, h: u64) -> bool {
        h.wrapping_sub(FIRST) < u64::from(self.next)
    }
}

struct Screen {
    handles: [u64; 3],
    title: Vec<u16>,
    original: Vec<u16>,
    modes: [u32; 2],
    width: usize,
    cells: Vec<[u16; 2]>,
    top: usize,
    cursor: usize,
    attribute: u16,
}

impl Screen {
    fn new(base: u64, executable: &str) -> Self {
        let original: Vec<_> = executable.encode_utf16().collect();
        Self {
            handles: [base + 1, base + 2, base + 3],
            title: original.clone(),
            original,
            modes: [7, 3],
            width: WIDTH,
            cells: vec![[32, 7]; WIDTH * HEIGHT],
            cursor: 0,
            top: 0,
            attribute: 7,
        }
    }

    fn title(&mut self, op: &str, img: &mut Image, p: u64, cap: u32) -> Result<u64> {
        let wide = op.ends_with('W');
        let step = if wide { 2 } else { 1 };
        if op.starts_with("Set") {
            let mut title = Vec::new();
            for i in 0..32768 {
                let Some(addr) = p.checked_add(i * step as u64) else {
                    return fail(img, 998);
                };
                let Ok(off) = img.offset(addr, step) else {
                    return fail(img, 998);
                };
                let c = if wide {
                    u16::from_le_bytes([img.mem[off], img.mem[off + 1]])
                } else {
                    decode(img.mem[off])
                };
                if c == 0 {
                    self.title = title;
                    return Ok(1);
                }
                title.push(c);
            }
            return fail(img, 87);
        }
        if cap == 0 {
            return Ok(0);
        }
        let title = if op.starts_with("GetConsoleOriginal") {
            &self.original
        } else {
            &self.title
        };
        let len = title.len().min(cap as usize - 1);
        let Ok(off) = img.writable(p, (len + 1) * step) else {
            return fail(img, 998);
        };
        for (i, c) in title[..len].iter().copied().chain([0]).enumerate() {
            if wide {
                img.mem[off + i * 2..off + i * 2 + 2].copy_from_slice(&c.to_le_bytes());
            } else {
                img.mem[off + i] = encode(c);
            }
        }
        Ok(title.len() as u64)
    }

    fn resize(&mut self, w: usize, h: usize) -> bool {
        if w < WIDTH || h < HEIGHT || w > 32767 || h > 32767 || w * h > MAX_CELLS {
            return false;
        }
        let mut cells = vec![[32, self.attribute]; w * h];
        self.cells.rotate_left(self.top);
        self.top = 0;
        let n = self.width.min(w);
        for (src, dst) in self
            .cells
            .chunks_exact(self.width)
            .zip(cells.chunks_exact_mut(w))
        {
            dst[..n].copy_from_slice(&src[..n]);
        }
        self.cursor =
            (self.cursor / self.width).min(h - 1) * w + (self.cursor % self.width).min(w - 1);
        self.cells = cells;
        self.width = w;
        true
    }

    fn put(&mut self, c: u16) {
        let x = self.cursor % self.width;
        match c {
            7 if self.modes[1] & 1 != 0 => (),
            8 if self.modes[1] & 1 != 0 => self.cursor = self.cursor.saturating_sub(1),
            9 if self.modes[1] & 1 != 0 => {
                for _ in 0..8 - x % 8 {
                    self.put(32);
                }
            }
            10 if self.modes[1] & 1 != 0 => self.cursor += self.width - x,
            13 if self.modes[1] & 1 != 0 => self.cursor -= x,
            _ => {
                let cell = (self.top + self.cursor) % self.cells.len();
                self.cells[cell] = [c, self.attribute];
                if x + 1 < self.width || self.modes[1] & 2 != 0 {
                    self.cursor += 1;
                }
            }
        }
        if self.cursor >= self.cells.len() {
            self.cells[self.top..self.top + self.width].fill([32, self.attribute]);
            self.top = (self.top + self.width) % self.cells.len();
            self.cursor -= self.width;
        }
    }

    fn transfer(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let (p, n, d) = (cpu.gpr[2], cpu.gpr[8] as u32 as usize, cpu.gpr[9]);
        let arg = img.read64(cpu.gpr[4].checked_add(40).ok_or("console stack overflow")?)?;
        let read = op.starts_with("Read");
        let attribute = op == "ReadConsoleOutputAttribute";
        let wide = attribute || op.ends_with('W');
        let step = if wide { 2 } else { 1 };
        if !read && arg != 0 {
            return fail(img, 50);
        }
        let out = if read { arg } else { d };
        if out == 0 && (read || op == "WriteFile") {
            return fail(img, 87);
        }
        let count = if out == 0 {
            None
        } else {
            let Ok(off) = img.writable(out, 4) else {
                return fail(img, 998);
            };
            Some(off)
        };
        let used = if read {
            let (x, y) = coord(d);
            if x >= self.width || y >= self.cells.len() / self.width {
                return fail(img, 87);
            }
            let from = y * self.width + x;
            let used = n.min(self.cells.len() - from);
            if used > 0 {
                let Ok(off) = img.writable(p, used * step) else {
                    return fail(img, 998);
                };
                for i in 0..used {
                    let c = self.cells[(self.top + from + i) % self.cells.len()]
                        [usize::from(attribute)];
                    if wide {
                        img.mem[off + 2 * i..off + 2 * i + 2].copy_from_slice(&c.to_le_bytes());
                    } else {
                        img.mem[off + i] = encode(c);
                    }
                }
            }
            used
        } else {
            if n > 0 {
                let Ok(off) = img.offset(p, n * step) else {
                    return fail(img, 998);
                };
                for bytes in img.mem[off..off + n * step].chunks_exact(step) {
                    self.put(if wide {
                        u16::from_le_bytes([bytes[0], bytes[1]])
                    } else {
                        decode(bytes[0])
                    });
                }
            }
            n
        };
        if let Some(off) = count {
            img.mem[off..off + 4].copy_from_slice(&(used as u32).to_le_bytes());
        }
        Ok(1)
    }
}

impl System {
    fn console_handles(&mut self, img: &mut Image, base: u64, handles: [u64; 3]) -> Result<u64> {
        let Ok(off) = img.writable(img.process_params() + 0x10, 40) else {
            return fail(img, 998);
        };
        img.mem[off..off + 8].copy_from_slice(&base.to_le_bytes());
        for (slot, h) in img.mem[off + 16..off + 40]
            .as_chunks_mut::<8>()
            .0
            .iter_mut()
            .zip(handles)
        {
            slot.copy_from_slice(&h.to_le_bytes());
        }
        self.standard_handles = handles;
        Ok(1)
    }

    pub(super) fn console_api(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let (a, b) = (cpu.gpr[1], cpu.gpr[2]);
        match op {
            "FreeConsole" => {
                if self.console.screen.is_none() {
                    return Ok(1);
                }
                let handles = self
                    .standard_handles
                    .map(|h| if self.console.owns(h) { 0 } else { h });
                if self.console_handles(img, 0, handles)? == 0 {
                    return Ok(0);
                }
                self.console.screen = None;
                return Ok(1);
            }
            "AttachConsole" | "AllocConsole" => {
                if self.console.screen.is_some() {
                    return fail(img, 5);
                }
                if op == "AttachConsole" {
                    return fail(
                        img,
                        if [u32::MAX, std::process::id()].contains(&(a as u32)) {
                            6
                        } else {
                            87
                        },
                    );
                }
                if self.console.next >= 0x0100_0000 {
                    return fail(img, 8);
                }
                let base = FIRST + u64::from(self.console.next);
                let s = Screen::new(base, self.files.executable());
                if self.console_handles(img, base, s.handles)? == 0 {
                    return Ok(0);
                }
                self.console.next += 4;
                self.console.screen = Some(s);
                return Ok(1);
            }
            "SetConsoleCtrlHandler" => return fail(img, 50),
            _ => (),
        }
        let Some(s) = self.console.screen.as_mut() else {
            return fail(img, 6);
        };
        match op {
            "GetConsoleCP" | "GetConsoleOutputCP" => return Ok(OEM.into()),
            "GetConsoleWindow" => return Ok(0),
            _ if op.contains("Title") => return s.title(op, img, a, b as u32),
            _ => (),
        }
        let Some(index) = s.handles.iter().position(|&h| h != 0 && h == a) else {
            return fail(img, 6);
        };
        let mode = usize::from(index != 0);
        match op {
            "CloseHandle" => s.handles[index] = 0,
            "GetFileType" => return Ok(2),
            "GetConsoleMode" | "GetNumberOfConsoleInputEvents" => {
                if op == "GetNumberOfConsoleInputEvents" && index != 0 {
                    return fail(img, 6);
                }
                let Ok(p) = img.writable(b, 4) else {
                    return fail(img, 998);
                };
                let n = if op == "GetConsoleMode" {
                    s.modes[mode]
                } else {
                    0
                };
                img.mem[p..p + 4].copy_from_slice(&n.to_le_bytes());
            }
            "SetConsoleMode" => {
                let flags = b as u32;
                if (index == 0 && flags != s.modes[0]) || (index != 0 && flags & !3 != 0) {
                    return fail(img, 50);
                }
                s.modes[mode] = flags;
            }
            "ReadConsoleA" | "ReadConsoleW" | "ReadConsoleInputA" | "ReadConsoleInputW"
            | "ReadFile" => {
                return fail(img, if index == 0 { 50 } else { 6 });
            }
            _ if index == 0 => return fail(img, 6),
            "SetConsoleTextAttribute" => s.attribute = b as u16,
            "GetConsoleScreenBufferInfo" => {
                let Ok(p) = img.writable(b, 22) else {
                    return fail(img, 998);
                };
                let (w, h) = (s.width, s.cells.len() / s.width);
                let left = (s.cursor % w + 1).saturating_sub(WIDTH);
                let top = (s.cursor / w + 1).saturating_sub(HEIGHT);
                let fields = [
                    w,
                    h,
                    s.cursor % w,
                    s.cursor / w,
                    s.attribute as usize,
                    left,
                    top,
                    left + WIDTH - 1,
                    top + HEIGHT - 1,
                    WIDTH,
                    HEIGHT,
                ];
                for (out, n) in img.mem[p..p + 22]
                    .as_chunks_mut::<2>()
                    .0
                    .iter_mut()
                    .zip(fields)
                {
                    out.copy_from_slice(&(n as u16).to_le_bytes());
                }
            }
            "SetConsoleScreenBufferSize" => {
                let (w, h) = coord(b);
                if !s.resize(w, h) {
                    return fail(img, 87);
                }
            }
            "SetConsoleCursorPosition" => {
                let (x, y) = coord(b);
                if x >= s.width || y >= s.cells.len() / s.width {
                    return fail(img, 87);
                }
                s.cursor = y * s.width + x;
            }
            _ => return s.transfer(op, cpu, img),
        }
        Ok(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_scroll_resize_and_preserve_attributes() {
        let mut screen = Screen::new(FIRST, "app");
        for row in 0..HEIGHT + 2 {
            screen.attribute = row as u16;
            screen.put(65 + row as u16);
            screen.put(10);
        }
        assert_eq!(screen.cursor, (HEIGHT - 1) * WIDTH);
        assert_eq!(screen.cells[screen.top], [68, 3]);
        assert!(!screen.resize(WIDTH - 1, HEIGHT));
        assert!(!screen.resize(32767, 32767));
        assert!(screen.resize(120, 40));
        assert_eq!(screen.cells[0], [68, 3]);
        assert_eq!(screen.cells[120], [69, 4]);
        screen.cursor = 119;
        screen.put(72);
        assert_eq!(screen.cursor, 120);
        screen.modes[1] = 1;
        screen.cursor = 119;
        screen.put(80);
        assert_eq!(screen.cursor, 119);
        assert_eq!(screen.cells[119][0], 80);
    }

    #[test]
    fn title_and_counter_failures_leave_existing_data() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut screen = Screen::new(FIRST, "app");
        let dst = img.stack - 256;
        let base = img.base;
        for byte in 0..=255 {
            assert_eq!(encode(decode(byte)), byte);
        }
        assert_eq!(
            screen.title("SetConsoleTitleW", &mut img, u64::MAX, 0),
            Ok(0)
        );
        assert_eq!(screen.title("GetConsoleTitleW", &mut img, base, 9), Ok(0));
        img.put64(dst, u64::MAX).unwrap();
        assert_eq!(screen.title("GetConsoleTitleW", &mut img, dst, 2), Ok(3));
        assert_eq!(img.read64(dst), Ok(0xffff_ffff_0000_0061));
        let mut cpu = Cpu::default();
        cpu.gpr[4] = img.stack;
        img.put64(img.stack + 40, 0).unwrap();
        cpu.gpr[2] = dst;
        cpu.gpr[8] = 2;
        cpu.gpr[9] = base;
        assert_eq!(screen.transfer("WriteConsoleW", &cpu, &mut img), Ok(0));
        assert_eq!(screen.cursor, 0);
        assert_eq!(img.read64(img.teb + 0x68).unwrap() as u32, 998);
    }

    #[test]
    fn standard_handles_and_parameters_change_together() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let mut sys = System::new(&img);
        let cpu = Cpu::default();
        let params = img.process_params();
        assert_eq!(sys.console_api("AllocConsole", &cpu, &mut img), Ok(1));
        assert_eq!(img.read64(params + 16), Ok(FIRST));
        for i in 0..3 {
            assert_eq!(
                img.read64(params + 0x20 + i * 8),
                Ok(sys.standard_handles[i as usize])
            );
        }
        sys.standard_handles[2] = 12345;
        assert_eq!(sys.console_api("FreeConsole", &cpu, &mut img), Ok(1));
        assert_eq!(sys.standard_handles, [0, 0, 12345]);
        assert_eq!(img.read64(params + 16), Ok(0));
        assert_eq!(img.read64(params + 0x30), Ok(12345));
        assert_eq!(sys.console_api("AllocConsole", &cpu, &mut img), Ok(1));
        assert_ne!(img.read64(params + 16), Ok(FIRST));
    }
}
