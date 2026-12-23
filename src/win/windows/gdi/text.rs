use super::*;
use font::{Font, Mask, Size};
use std::collections::HashMap;

const CENTER: u32 = 1;
const RIGHT: u32 = 2;
const VCENTER: u32 = 4;
const BOTTOM: u32 = 8;
const WORDBREAK: u32 = 16;
const SINGLELINE: u32 = 32;
const NOCLIP: u32 = 256;
const CALCRECT: u32 = 1024;
const NOPREFIX: u32 = 2048;
const END_ELLIPSIS: u32 = 32768;
const HIDEPREFIX: u32 = 0x100000;

#[derive(Default)]
pub(super) struct Cache {
    masks: HashMap<(usize, i32, u16), Mask>,
    bytes: usize,
}

impl Cache {
    fn get(&mut self, key: (usize, i32, u16), size: &Size) -> Option<&Mask> {
        use std::collections::hash_map::Entry;
        if self.bytes > 4 << 20 || self.masks.len() >= 2048 {
            self.masks.clear();
            self.bytes = 0;
        }
        Some(match self.masks.entry(key) {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => {
                let mask = size.render(key.2)?;
                self.bytes += mask.alpha.len();
                e.insert(mask)
            }
        })
    }
}

pub(super) fn default_font() -> [u8; 92] {
    let mut font = [0; 92];
    font[..4].copy_from_slice(&(-16i32).to_le_bytes());
    font[16..20].copy_from_slice(&400i32.to_le_bytes());
    for (out, c) in font[28..]
        .as_chunks_mut::<2>()
        .0
        .iter_mut()
        .zip("System".encode_utf16())
    {
        out.copy_from_slice(&c.to_le_bytes());
    }
    font
}

#[derive(Clone, Copy)]
struct Glyph {
    id: u16,
    advance: i32,
    underline: bool,
    space: bool,
}

#[derive(Default)]
struct Line {
    glyphs: Vec<Glyph>,
    width: i32,
}

impl Line {
    fn push(&mut self, g: Glyph) {
        self.width += g.advance;
        self.glyphs.push(g);
    }

    fn truncate(&mut self, dot: Glyph, width: i32) {
        if self.width <= width {
            return;
        }
        while self.width + 3 * dot.advance > width {
            let Some(g) = self.glyphs.pop() else { break };
            self.width -= g.advance;
        }
        for _ in 0..3 {
            if self.width + dot.advance <= width {
                self.push(dot);
            }
        }
    }
}

fn layout(size: &Size, text: &str, flags: u32, width: i32) -> Vec<Line> {
    let glyph = |ch, underline| {
        let id = size.face.glyph(ch);
        Glyph {
            id,
            advance: size.advance(id),
            underline,
            space: ch == ' ',
        }
    };
    let mut lines = Vec::new();
    let mut line = Line::default();
    let mut chars = text.chars().peekable();
    let mut word_start = 0;
    let wrap = flags & WORDBREAK != 0 && flags & SINGLELINE == 0 && width > 0;
    while let Some(mut ch) = chars.next() {
        let mut underline = false;
        if ch == '&' && flags & NOPREFIX == 0 {
            let Some(next) = chars.next() else {
                break;
            };
            ch = next;
            underline = next != '&' && flags & HIDEPREFIX == 0;
        }
        if ch == '\n' || ch == '\r' {
            if ch == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            if flags & SINGLELINE == 0 {
                lines.push(std::mem::take(&mut line));
                word_start = 0;
                continue;
            }
            ch = ' ';
        }
        let g = glyph(ch, underline);
        if wrap && line.width + g.advance > width && !line.glyphs.is_empty() {
            let following = if word_start > 0 && !g.space {
                line.glyphs.split_off(word_start)
            } else {
                Vec::new()
            };
            line.width -= following.iter().map(|g| g.advance).sum::<i32>();
            while line.glyphs.last().is_some_and(|g| g.space) {
                line.width -= line.glyphs.pop().unwrap().advance;
            }
            lines.push(std::mem::take(&mut line));
            for v in following {
                line.push(v);
            }
            word_start = 0;
            if g.space {
                continue;
            }
        }
        line.push(g);
        if g.space {
            word_start = line.glyphs.len();
        }
    }
    if !line.glyphs.is_empty() || lines.is_empty() {
        lines.push(line);
    }
    if flags & END_ELLIPSIS != 0 && flags & CALCRECT == 0 {
        let dot = glyph('.', false);
        for line in &mut lines {
            line.truncate(dot, width);
        }
    }
    lines
}

fn mix(old: u32, new: u32, alpha: u8) -> u32 {
    if alpha == 255 {
        return new;
    }
    let w = u32::from(alpha);
    let rb = ((old & 0xff00ff) * (256 - w) + (new & 0xff00ff) * w) >> 8 & 0xff00ff;
    let g = ((old & 0xff00) * (256 - w) + (new & 0xff00) * w) >> 8 & 0xff00;
    rb | g
}

struct Painter<'a> {
    target: &'a mut Bitmap,
    clip: [i32; 4],
    dc: Dc,
}

impl Painter<'_> {
    fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32) {
        let [left, top, right, bottom] = self.clip;
        let x0 = x.max(left);
        let x1 = x.saturating_add(w).min(right);
        if x0 >= x1 {
            return;
        }
        for line in y.max(top)..y.saturating_add(h).min(bottom) {
            let p = line as usize * self.target.w;
            self.target.pixels[p + x0 as usize..p + x1 as usize].fill(color);
        }
    }

    fn draw(&mut self, x: i32, y: i32, mask: &Mask) {
        let x = x.saturating_add(mask.x);
        let y = y.saturating_add(mask.y);
        let [left, top, right, bottom] = self.clip;
        let a = left.saturating_sub(x).max(0) as usize;
        let b = right.saturating_sub(x).clamp(0, mask.width as i32) as usize;
        if a >= b {
            return;
        }
        for (j, row) in mask.alpha.chunks_exact(mask.width).enumerate() {
            let line = y.saturating_add(j as i32);
            if line < top || line >= bottom {
                continue;
            }
            let p = line as usize * self.target.w + (x + a as i32) as usize;
            let values = &mut self.target.pixels[p..p + b - a];
            for (dst, &alpha) in values.iter_mut().zip(&row[a..b]) {
                if alpha != 0 {
                    *dst = if self.target.mono {
                        if alpha >= 128 {
                            if self.dc.foreground == WHITE {
                                WHITE
                            } else {
                                0
                            }
                        } else {
                            *dst
                        }
                    } else {
                        mix(*dst, self.dc.foreground, alpha)
                    };
                }
            }
        }
    }
}

impl Windows {
    pub(super) fn text(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [id, ptr, count, dst] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let Some(dc) = self.gdi.dc.get(&id).copied() else {
            return bad(img, 6);
        };
        if op == "GetTextMetricsW" {
            let font = self
                .gdi
                .fonts
                .get(&dc.font)
                .copied()
                .unwrap_or_else(default_font);
            let weight = i32::from_le_bytes(font[16..20].try_into().unwrap());
            let style = usize::from(weight >= 600) + 2 * usize::from(font[20] != 0);
            let Some(sz) = Font::size(style, i32::from_le_bytes(font[..4].try_into().unwrap()))
            else {
                return bad(img, 50);
            };
            let Ok(i) = img.writable(ptr, 60) else {
                return bad(img, 998);
            };
            let buf = &mut img.mem[i..i + 60];
            buf.fill(0);
            let avg = sz.advance(sz.face.glyph('x'));
            let max = sz.advance(sz.face.glyph('W'));
            for (dst, n) in buf.as_chunks_mut::<4>().0.iter_mut().zip([
                sz.height,
                sz.ascent,
                sz.height - sz.ascent,
                0,
                0,
                avg,
                max,
                weight,
                0,
                96,
                96,
            ]) {
                *dst = n.to_le_bytes()
            }
            buf[44..52].copy_from_slice(&[32, 0, 255, 255, 63, 0, 32, 0]);
            buf[52..55].copy_from_slice(&font[20..23]);
            buf[55] = 7;
            buf[56] = font[23];
            return Ok(1);
        }
        let measure = matches!(
            op,
            "GetTextExtentPoint32W" | "GetTextExtentPoint32A" | "GetTextExtentPointW"
        );
        let flags = if measure {
            SINGLELINE | NOPREFIX
        } else {
            stack(img, cpu, 5)? as u32
        };
        let allowed = CENTER
            | RIGHT
            | VCENTER
            | BOTTOM
            | WORDBREAK
            | SINGLELINE
            | NOCLIP
            | CALCRECT
            | NOPREFIX
            | END_ELLIPSIS
            | HIDEPREFIX;
        if flags & !allowed != 0 || ptr == 0 || dst == 0 {
            return bad(img, 87);
        }
        let text = match count as i32 {
            n @ -1..=8192 if op.ends_with('A') && (!measure || n >= 0) => {
                let bytes = if n == -1 {
                    byte_string(img, ptr, 8192, None)
                } else {
                    img.offset(ptr, n as usize)
                        .map(|p| &img.mem[p..p + n as usize])
                };
                let Ok(bytes) = bytes else {
                    return bad(img, 87);
                };
                bytes
                    .iter()
                    .map(|&c| char::from_u32(cp1252_decode(c) as u32).unwrap())
                    .collect()
            }
            -1 if !measure => string(img, ptr, true)?,
            n @ 0..=8192 => {
                let p = img.offset(ptr, n as usize * 2)?;
                String::from_utf16_lossy(
                    &img.mem[p..p + n as usize * 2]
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .copied()
                        .map(u16::from_le_bytes)
                        .collect::<Vec<_>>(),
                )
            }
            _ => return bad(img, 87),
        };
        let font = self
            .gdi
            .fonts
            .get(&dc.font)
            .copied()
            .unwrap_or_else(default_font);
        let height = i32::from_le_bytes(font[..4].try_into().unwrap());
        let weight = i32::from_le_bytes(font[16..20].try_into().unwrap());
        let style = usize::from(weight >= 600) + 2 * usize::from(font[20] != 0);
        if font[4..16].iter().any(|&v| v != 0) {
            return bad(img, 50);
        }
        let Some(size) = Font::size(style, height) else {
            return bad(img, 50);
        };
        if measure {
            let width = text
                .chars()
                .map(|ch| size.advance(size.face.glyph(ch)))
                .sum::<i32>();
            img.put64(dst, display::pack([width, size.height]))?;
            return Ok(1);
        }
        if text.is_empty() {
            return Ok(0);
        }
        let rect = display::read_rect(img, dst)?;
        let [w, h] = dims(rect);
        let lines = layout(&size, &text, flags, w);
        let total = size.height * lines.len() as i32;
        if flags & CALCRECT != 0 {
            let width = lines.iter().map(|l| l.width).max().unwrap_or(0);
            display::write_rect(img, dst, area(rect[0], rect[1], width, total))?;
            return Ok(total as u64);
        }
        if self.surface_dc(id).is_none() {
            return bad(img, 6);
        }
        let target = self.gdi.bitmaps.get_mut(dc.key()).unwrap();
        let bounds = [0, 0, target.w as i32, target.h as i32];
        let clip = if flags & NOCLIP != 0 {
            bounds
        } else {
            display::intersection(bounds, rect).unwrap_or([0; 4])
        };
        let mut painter = Painter { target, clip, dc };
        let mut y = rect[1];
        if flags & SINGLELINE != 0 {
            if flags & VCENTER != 0 {
                y = y.saturating_add(h.saturating_sub(total) / 2);
            } else if flags & BOTTOM != 0 {
                y = rect[3].saturating_sub(total);
            }
        }
        for line in lines {
            let mut x = if flags & RIGHT != 0 {
                rect[2].saturating_sub(line.width)
            } else if flags & CENTER != 0 {
                rect[0].saturating_add(w.saturating_sub(line.width) / 2)
            } else {
                rect[0]
            };
            let baseline = y.saturating_add(size.ascent);
            if dc.mode == 2 {
                painter.fill(x, y, line.width, size.height, dc.background);
            }
            for glyph in line.glyphs {
                let Some(mask) = self.gdi.text.get((style, height, glyph.id), &size) else {
                    return bad(img, 50);
                };
                painter.draw(x, baseline, mask);
                if font[21] != 0 || glyph.underline {
                    painter.fill(
                        x,
                        baseline.saturating_add(1),
                        glyph.advance,
                        1,
                        dc.foreground,
                    );
                }
                if font[22] != 0 {
                    painter.fill(
                        x,
                        y.saturating_add(size.height / 2),
                        glyph.advance,
                        1,
                        dc.foreground,
                    );
                }
                x = x.saturating_add(glyph.advance);
            }
            y = y.saturating_add(size.height);
        }
        Ok(y.saturating_sub(rect[1]) as u32 as u64)
    }
}
