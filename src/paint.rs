use ratatui::buffer::Buffer;
use ratatui::style::{Color, Style};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub type Rgb = (u8, u8, u8);

pub fn col(c: Rgb) -> Color {
    Color::Rgb(c.0, c.1, c.2)
}

// Paper and ink: the home screen and the reader share them.
pub const PAPER: Rgb = (242, 223, 179);
pub const BAND: Rgb = (229, 208, 160);
pub const INK: Rgb = (46, 37, 28);
pub const DIM: Rgb = (150, 128, 92);
pub const FAINT: Rgb = (198, 178, 136);
pub const RUBRIC: Rgb = (143, 45, 26);

pub fn width(s: &str) -> usize {
    UnicodeWidthStr::width(s)
}

pub fn fill(buf: &mut Buffer, x: i32, y: i32, w: i32, h: i32, bg: Rgb) {
    let a = buf.area;
    for yy in y.max(a.y as i32)..(y + h).min(a.bottom() as i32) {
        for xx in x.max(a.x as i32)..(x + w).min(a.right() as i32) {
            let c = &mut buf[(xx as u16, yy as u16)];
            c.reset();
            c.set_bg(col(bg));
        }
    }
}

/// Writes a string, clipped to the screen. Returns the x just past it.
pub fn put(buf: &mut Buffer, x: i32, y: i32, s: &str, style: Style) -> i32 {
    let a = buf.area;
    let end = x + width(s) as i32;
    if y < a.y as i32 || y >= a.bottom() as i32 || x >= a.right() as i32 || x < a.x as i32 {
        return end;
    }
    buf.set_stringn(x as u16, y as u16, s, (a.right() as i32 - x) as usize, style);
    end
}

pub fn put_centered(buf: &mut Buffer, x0: i32, w: i32, y: i32, s: &str, style: Style) {
    put(buf, x0 + (w - width(s) as i32) / 2, y, s, style);
}

pub fn truncate(s: &str, max: usize) -> String {
    if width(s) <= max {
        return s.to_string();
    }
    let mut out = String::new();
    let mut w = 0;
    for ch in s.chars() {
        let cw = ch.width().unwrap_or(0);
        if w + cw + 1 > max {
            break;
        }
        out.push(ch);
        w += cw;
    }
    let trimmed = out.trim_end().to_string();
    format!("{trimmed}…")
}
