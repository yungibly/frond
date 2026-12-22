use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyCode;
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
    /// A title not yet read into, and one that has been.
    pub link: Rgb,
    pub seen: Rgb,
    /// The two sides of a rule cut into the page.
    pub groove: Rgb,
    pub gleam: Rgb,
    /// The counter: its window, and the figures in it.
    pub well: Rgb,
    pub glow: Rgb,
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
    link: (38, 66, 146),
    seen: (104, 54, 122),
    groove: (192, 180, 157),
    gleam: (248, 242, 230),
    well: (51, 43, 35),
    glow: (234, 224, 205),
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
    link: (134, 160, 212),
    seen: (172, 138, 190),
    groove: (9, 8, 7),
    gleam: (54, 49, 43),
    well: (12, 10, 9),
    glow: (150, 140, 121),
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

/// A small picture made of dots, two rows of them to a row of type. Each
/// character of the drawing is one dot, and `ink` says what it is printed
/// in. Where it says nothing, whatever was there shows through. `py` counts
/// rows of dots from the top of the screen, so a picture can sit half a
/// row of type up or down.
pub fn dots(buf: &mut Buffer, x: i32, py: i32, art: &[&str], bg: Rgb, ink: impl Fn(u8) -> Option<Rgb>) {
    let low = py.rem_euclid(2) as usize;
    for r in 0..(art.len() + low).div_ceil(2) {
        let top = (2 * r).checked_sub(low).and_then(|i| art.get(i)).map_or(&[][..], |s| s.as_bytes());
        let bottom = art.get(2 * r + 1 - low).map_or(&[][..], |s| s.as_bytes());
        for i in 0..top.len().max(bottom.len()) {
            let a = top.get(i).and_then(|&c| ink(c));
            let b = bottom.get(i).and_then(|&c| ink(c));
            let (ch, fg, under) = match (a, b) {
                (None, None) => continue,
                (Some(a), None) => ("▀", a, bg),
                (None, Some(b)) => ("▄", b, bg),
                (Some(a), Some(b)) if a == b => ("█", a, a),
                (Some(a), Some(b)) => ("▀", a, b),
            };
            put(buf, x + i as i32, py.div_euclid(2) + r as i32, ch, Style::new().fg(col(fg)).bg(col(under)));
        }
    }
}

/// What a place on the screen stands for, when the mouse finds it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Touch {
    Row(usize),
    Cat,
    Key(KeyCode),
}

pub struct Spot {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub what: Touch,
}

/// What lies under the mouse. Whatever was drawn last is on top.
pub fn touch(spots: &[Spot], col: i32, row: i32) -> Option<Touch> {
    spots.iter().rev().find(|s| col >= s.x && col < s.x + s.w && row >= s.y && row < s.y + s.h).map(|s| s.what)
}

/// A rule cut into the page: a dark line with a light one under it. It
/// lies on the boundary between row y and the row below.
pub fn rule(buf: &mut Buffer, x: i32, y: i32, w: i32) {
    let p = pal();
    let n = w.max(0) as usize;
    put(buf, x, y, &"▁".repeat(n), Style::new().fg(col(p.groove)).bg(col(p.paper)));
    put(buf, x, y + 1, &"▔".repeat(n), Style::new().fg(col(p.gleam)).bg(col(p.paper)));
}

/// A colour part of the way from one to another.
pub fn blend(a: Rgb, b: Rgb, part: f32) -> Rgb {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * part.clamp(0.0, 1.0)).round() as u8;
    (m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

/// Sets a few lines of words, no wider than `measure` and no more than
/// `most`. A line break in the words is kept. When there are more words
/// than room they trail off.
pub fn set(words: &str, measure: usize, most: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in words.lines() {
        let mut cur = String::new();
        for w in line.split_whitespace() {
            if !cur.is_empty() && width(&cur) + 1 + width(w) > measure {
                out.push(std::mem::take(&mut cur));
            }
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(w);
        }
        if !cur.is_empty() {
            out.push(cur);
        }
    }
    if out.len() > most {
        out.truncate(most);
        if let Some(last) = out.last_mut() {
            while width(last) + 1 > measure || !last.ends_with(char::is_alphanumeric) {
                if last.pop().is_none() {
                    break;
                }
            }
            last.push('…');
        }
    }
    out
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_set_within_their_room() {
        assert_eq!(set("one two three four", 9, 5), ["one two", "three", "four"]);
        assert_eq!(set("a line\nand another", 20, 5), ["a line", "and another"]);
        let short = set("one two, three four five six", 9, 2);
        assert_eq!(short, ["one two,", "three…"]);
        assert!(set("", 9, 3).is_empty());
    }

    #[test]
    fn colours_meet_in_the_middle() {
        assert_eq!(blend((0, 0, 0), (100, 200, 50), 0.5), (50, 100, 25));
        assert_eq!(blend((0, 0, 0), (100, 200, 50), -3.0), (0, 0, 0));
    }
}
