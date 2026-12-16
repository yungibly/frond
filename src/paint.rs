use ratatui::buffer::Buffer;
use ratatui::style::{Color, Style};
use std::sync::atomic::{AtomicBool, Ordering};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub type Rgb = (u8, u8, u8);

pub fn col(c: Rgb) -> Color {
    Color::Rgb(c.0, c.1, c.2)
}

/// Paper and ink: the home screen and the reader share them.
pub struct Palette {
    pub paper: Rgb,
    pub band: Rgb,
    pub ink: Rgb,
    pub dim: Rgb,
    pub faint: Rgb,
    pub rubric: Rgb,
    /// What the black and the white of a picture are printed as.
    pub shade: Rgb,
    pub light: Rgb,
}

/// A soft paper for the day.
const DAY: Palette = Palette {
    paper: (234, 224, 205),
    band: (221, 210, 188),
    ink: (51, 43, 35),
    dim: (140, 125, 102),
    faint: (190, 178, 155),
    rubric: (140, 50, 32),
    shade: (51, 43, 35),
    light: (234, 224, 205),
};

/// The same page with the lamp off. Pictures keep their own light and
/// dark, only dimmer, so a photograph never turns into its negative.
const NIGHT: Palette = Palette {
    paper: (26, 23, 20),
    band: (40, 36, 31),
    ink: (200, 189, 168),
    dim: (125, 115, 99),
    faint: (72, 65, 56),
    rubric: (196, 110, 84),
    shade: (26, 23, 20),
    light: (170, 160, 141),
};

static NIGHT_ON: AtomicBool = AtomicBool::new(false);

pub fn set_night(on: bool) {
    NIGHT_ON.store(on, Ordering::Relaxed);
}

pub fn night() -> bool {
    NIGHT_ON.load(Ordering::Relaxed)
}

pub fn pal() -> &'static Palette {
    if night() { &NIGHT } else { &DAY }
}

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
