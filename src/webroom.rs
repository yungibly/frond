use crate::page::{Doc, Laid, Look, Row, Tones, legible, mix};
use crate::paint::*;
use crate::web;
use image::RgbaImage;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use std::collections::HashSet;
use std::time::{Duration, Instant};

/// The widest a page is set: a hundred columns, which is the eight
/// hundred dots across that pages of the time were made for.
const WIDEST: i32 = 100;
/// How long the keys stay named along the bottom.
const HINT: Duration = Duration::from_secs(7);
const NOTE: Duration = Duration::from_secs(4);
/// How long a picture may take before anything is said about it.
const SLOW: Duration = Duration::from_millis(1200);

/// The columns and rows of page that a window of some size shows.
pub fn page_in(w: u16, h: u16) -> (usize, usize) {
    (((w as i32).min(WIDEST) - 2).max(10) as usize, (h as i32 - 2).max(1) as usize)
}

/// A picture to be shown as itself, or the part of one that is in the
/// window: which, the cells it covers, how many of its rows are cut off
/// above, its whole size in cells, and whether it is a link being
/// pointed at.
#[derive(Clone, PartialEq)]
pub struct Place {
    pub pic: usize,
    pub x: u16,
    pub y: u16,
    pub cols: u16,
    pub rows: u16,
    pub skip: u16,
    pub of: (u16, u16),
    pub lit: bool,
}

/// What the room asks of the house, which holds the network and the shelf.
pub enum Ask {
    Nothing,
    Close,
    Open(String),
    Another,
    Back,
    Keep,
    Lamp,
    /// Stop waiting for the page that was sent for.
    Stop,
}

/// The room where a page from the web is shown as itself: in its own
/// colours, its tables side by side, its links to be followed.
pub struct WebRoom {
    pub doc: Doc,
    laid: Option<Laid>,
    /// Where each link first shows, top to bottom, for stepping through.
    stops: Vec<(usize, usize, u16)>,
    /// Which links lead somewhere already visited.
    been: Vec<bool>,
    pub top: usize,
    focus: Option<u16>,
    pointer: Option<(i32, i32)>,
    /// The pages come through to get here, and how far down each was left.
    behind: Vec<(Doc, usize)>,
    note: Option<(String, Instant)>,
    /// What is being waited for, said along the bottom.
    pub opening: Option<String>,
    hinted: Instant,
    seen: HashSet<String>,
    /// When the page on show was put up.
    since: Instant,
    /// A place on the page to go to once it is set.
    jump: Option<String>,
    size: (i32, i32),
}

fn under(buf: &Buffer, x: i32, y: i32, or: Rgb) -> Rgb {
    if x < 0 || y < 0 {
        return or;
    }
    match buf.cell((x as u16, y as u16)).map(|c| c.bg) {
        Some(Color::Rgb(r, g, b)) => (r, g, b),
        _ => or,
    }
}

/// Four dots of a picture as one letter: the block that parts them best
/// into two colours, what it is printed in, and what it stands on. Where
/// there is no dot, whatever was there is left to show.
fn quarters(dots: [Option<Rgb>; 4]) -> Option<(&'static str, Rgb, Option<Rgb>)> {
    const BLOCKS: [&str; 16] = [" ", "▘", "▝", "▀", "▖", "▌", "▞", "▛", "▗", "▚", "▐", "▜", "▄", "▙", "▟", "█"];
    let part = |c: Rgb, k: usize| [c.0, c.1, c.2][k] as i32;
    // The colour between those a pattern picks out, and how far off it
    // they are.
    let blend = |picks: usize| {
        let some = || dots.iter().enumerate().filter_map(move |(i, d)| d.filter(|_| picks >> i & 1 == 1));
        let n = some().count().max(1) as i32;
        let [r, g, b] = [0, 1, 2].map(|k| some().map(|c| part(c, k)).sum::<i32>() / n);
        let off: i32 = some().map(|c| (part(c, 0) - r).pow(2) + (part(c, 1) - g).pow(2) + (part(c, 2) - b).pow(2)).sum();
        ((r as u8, g as u8, b as u8), off)
    };
    let there = (0..4).filter(|&i| dots[i].is_some()).map(|i| 1 << i).sum::<usize>();
    if there < 15 {
        return (there > 0).then(|| (BLOCKS[there], blend(there).0, None));
    }
    let picks = (1..8).min_by_key(|&p| blend(p).1 + blend(15 - p).1)?;
    Some((BLOCKS[picks], blend(picks).0, Some(blend(15 - picks).0)))
}

/// A colour a very little nearer to another.
fn nearer(a: Rgb, b: Rgb) -> Rgb {
    let m = |x: u8, y: u8| ((x as u32 * 24 + y as u32) / 25) as u8;
    (m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

fn styled(look: Look, fg: Rgb) -> Style {
    let mut style = Style::new().fg(col(fg));
    for (on, how) in [
        (look.bold, Modifier::BOLD),
        (look.italic, Modifier::ITALIC),
        (look.under, Modifier::UNDERLINED),
        (look.strike, Modifier::CROSSED_OUT),
    ] {
        if on {
            style = style.add_modifier(how);
        }
    }
    style
}

impl WebRoom {
    pub fn new(doc: Doc, mark: Option<String>) -> WebRoom {
        let mut seen = HashSet::new();
        seen.insert(web::apart(&doc.url).0.to_string());
        WebRoom {
            doc,
            laid: None,
            stops: Vec::new(),
            been: Vec::new(),
            top: 0,
            focus: None,
            pointer: None,
            behind: Vec::new(),
            note: None,
            opening: None,
            hinted: Instant::now(),
            seen,
            since: Instant::now(),
            jump: mark,
            size: (80, 24),
        }
    }

    /// Puts a new page up, and the one that was showing behind it.
    pub fn show(&mut self, doc: Doc, mark: Option<String>) {
        let old = std::mem::replace(&mut self.doc, doc);
        self.behind.push((old, self.top));
        if self.behind.len() > 24 {
            self.behind.remove(0);
        }
        // Only the last few pages keep their pictures in hand.
        if let Some(far) = self.behind.len().checked_sub(3) {
            self.behind[far].0.shed();
        }
        self.seen.insert(web::apart(&self.doc.url).0.to_string());
        (self.top, self.focus, self.laid, self.note, self.jump) = (0, None, None, None, mark);
        self.since = Instant::now();
    }

    /// Goes back to the page before, if there was one.
    pub fn back(&mut self) -> bool {
        let Some((doc, top)) = self.behind.pop() else { return false };
        self.doc = doc;
        self.doc.ask_again();
        (self.top, self.focus, self.laid, self.jump) = (top, None, None, None);
        true
    }

    pub fn say(&mut self, s: &str) {
        self.note = Some((s.to_string(), Instant::now()));
    }

    /// The words at the top of the window, for the shelf to remember the
    /// place by.
    pub fn words(&self) -> String {
        self.laid.as_ref().map_or(String::new(), |l| l.gist(self.top))
    }

    /// A picture has come, or has not. Either way the page is set again.
    pub fn got_pic(&mut self, ix: usize, art: Option<(u32, u32, RgbaImage)>) {
        self.doc.arrived(ix, art);
        self.laid = None;
    }

    /// True while something on screen moves or is about to change, and
    /// the room wants drawing without waiting for a key.
    pub fn lively(&self) -> bool {
        self.opening.is_some()
            || self.laid.as_ref().is_some_and(|l| l.lively)
            || self.hinted.elapsed() < HINT + Duration::from_millis(200)
            || self.note.as_ref().is_some_and(|(_, at)| at.elapsed() < NOTE + Duration::from_millis(200))
    }

    /// Sets the page for the window, if it is not set for it already.
    pub fn settle(&mut self, w: u16, h: u16) {
        self.size = (w as i32, h as i32);
        let (cols, view) = page_in(w, h);
        if self.laid.as_ref().is_none_or(|l| l.width != cols) || self.doc.view != view {
            self.doc.view = view;
            let laid = self.doc.lay_out(cols);
            let mut met = HashSet::new();
            self.stops.clear();
            for (y, row) in laid.rows.iter().enumerate() {
                let mut here: Vec<(usize, u16)> = row.links().filter(|(_, link)| met.insert(*link)).collect();
                here.sort();
                self.stops.extend(here.into_iter().map(|(x, link)| (y, x, link)));
            }
            // A link to somewhere else on this same page is not one to a
            // page already seen.
            let here = web::apart(&self.doc.url).0;
            let been = |to: &String| web::apart(to).0 != here && self.seen.contains(web::apart(to).0);
            self.been = laid.links.iter().map(|l| l.to.as_ref().is_some_and(been)).collect();
            if let Some((_, at)) = self.jump.take().and_then(|mark| laid.anchors.iter().find(|(name, _)| *name == mark)) {
                self.top = *at;
            }
            self.laid = Some(laid);
        }
        self.top = self.top.min(self.most());
    }

    /// The pictures in the window, for a terminal that shows them as
    /// themselves. A picture half out of the window is shown by the half
    /// that is in it.
    pub fn pictures(&self) -> Vec<Place> {
        let mut out: Vec<Place> = Vec::new();
        let (Some(laid), Some(_)) = (&self.laid, self.doc.sharp) else { return out };
        let x0 = (self.size.0 - laid.width as i32) / 2;
        let lit = self.hover().or(self.focus);
        for (vy, row) in laid.rows.iter().skip(self.top).take(self.view()).enumerate() {
            let y = 1 + vy as u16;
            for tile in &row.tiles {
                let x = x0 + tile.x as i32;
                let fits = self.size.0 - x;
                if x < 0 || fits <= 0 || self.doc.pics.get(tile.pic).is_none_or(|p| p.real.is_none()) {
                    continue;
                }
                let (x, row_of) = (x as u16, tile.row as u16);
                let above = out.iter_mut().find(|p| p.pic == tile.pic && p.x == x && p.y + p.rows == y && p.skip + p.rows == row_of);
                match above {
                    Some(p) => p.rows += 1,
                    None => {
                        let cols = tile.w.min(fits as usize) as u16;
                        let lit = tile.link.is_some() && tile.link == lit;
                        out.push(Place { pic: tile.pic, x, y, cols, rows: 1, skip: row_of, of: (tile.size.0 as u16, tile.size.1 as u16), lit });
                    }
                }
            }
        }
        out
    }

    /// How many rows of the page the window shows.
    fn view(&self) -> usize {
        page_in(self.size.0 as u16, self.size.1 as u16).1
    }

    /// The furthest down the page can be moved.
    fn most(&self) -> usize {
        self.laid.as_ref().map_or(0, |l| l.rows.len().saturating_sub(self.view()))
    }

    fn scroll(&mut self, by: isize) {
        self.top = self.top.saturating_add_signed(by).min(self.most());
    }

    fn link_at(&self, col: i32, row: i32) -> Option<u16> {
        let laid = self.laid.as_ref()?;
        if row < 1 || row >= self.size.1 - 1 {
            return None;
        }
        let x0 = (self.size.0 - laid.width as i32) / 2;
        laid.rows.get(self.top + (row - 1) as usize)?.link_at(usize::try_from(col - x0).ok()?)
    }

    fn hover(&self) -> Option<u16> {
        self.pointer.and_then(|(col, row)| self.link_at(col, row))
    }

    /// Steps to the next link, or the one before, and brings it into
    /// the window.
    fn step(&mut self, forward: bool) {
        let n = self.stops.len();
        if n == 0 {
            return;
        }
        let shown = self.top..self.top + self.view();
        let at = self.focus.and_then(|f| self.stops.iter().position(|s| s.2 == f)).filter(|&i| shown.contains(&self.stops[i].0));
        let next = match (at, forward) {
            (Some(i), true) => (i + 1) % n,
            (Some(i), false) => (i + n - 1) % n,
            (None, true) => self.stops.iter().position(|s| s.0 >= shown.start).unwrap_or(0),
            (None, false) => self.stops.iter().rposition(|s| s.0 < shown.end).unwrap_or(n - 1),
        };
        let (row, _, link) = self.stops[next];
        self.focus = Some(link);
        if !shown.contains(&row) {
            self.top = row.saturating_sub(self.view() / 3).min(self.most());
        }
    }

    fn follow(&mut self, ix: u16) -> Ask {
        let to = self.laid.as_ref().and_then(|l| l.links.get(ix as usize)).map(|l| l.to.clone());
        let Some(to) = to else { return Ask::Nothing };
        let Some(to) = to else {
            self.say("That one leads off the web.");
            return Ask::Nothing;
        };
        let (page, mark) = web::apart(&to);
        if page != web::apart(&self.doc.url).0 {
            return Ask::Open(to);
        }
        // A link to another place on the same page only moves the page.
        let at = mark.and_then(|m| self.laid.as_ref()?.anchors.iter().find(|(name, _)| name == m)).map_or(0, |(_, at)| *at);
        self.top = at.min(self.most());
        Ask::Nothing
    }

    pub fn key(&mut self, k: KeyEvent) -> Ask {
        self.pointer = None;
        let page = self.view().saturating_sub(2).max(1) as isize;
        match k.code {
            KeyCode::Esc if self.opening.is_some() => return Ask::Stop,
            KeyCode::Char('q') | KeyCode::Esc => return Ask::Close,
            KeyCode::Down => self.scroll(1),
            KeyCode::Up => self.scroll(-1),
            KeyCode::Char(' ') | KeyCode::PageDown => self.scroll(page),
            KeyCode::Char('b') | KeyCode::PageUp => self.scroll(-page),
            KeyCode::Char('g') | KeyCode::Home => self.top = 0,
            KeyCode::Char('G') | KeyCode::End => self.top = self.most(),
            KeyCode::Tab | KeyCode::Right => self.step(true),
            KeyCode::BackTab => self.step(false),
            KeyCode::Enter => {
                // With only one way on, there is no need to point at it.
                let only = || self.stops.first().filter(|s| self.stops.iter().all(|o| o.2 == s.2)).map(|s| s.2);
                if let Some(ix) = self.focus.or_else(only) {
                    return self.follow(ix);
                }
            }
            KeyCode::Backspace | KeyCode::Left => return Ask::Back,
            KeyCode::Char('r') => return Ask::Another,
            KeyCode::Char('k') => return Ask::Keep,
            KeyCode::Char('d') => {
                // The page may be set in inks that change with the lamp.
                self.laid = None;
                return Ask::Lamp;
            }
            KeyCode::Char('?') => self.hinted = Instant::now(),
            _ => {}
        }
        Ask::Nothing
    }

    pub fn mouse(&mut self, m: MouseEvent) -> Ask {
        let at = (m.column as i32, m.row as i32);
        match m.kind {
            MouseEventKind::Moved | MouseEventKind::Drag(_) => self.pointer = Some(at),
            MouseEventKind::ScrollDown => self.scroll(3),
            MouseEventKind::ScrollUp => self.scroll(-3),
            MouseEventKind::Down(MouseButton::Left) => {
                self.pointer = Some(at);
                if let Some(ix) = self.link_at(at.0, at.1) {
                    self.focus = Some(ix);
                    return self.follow(ix);
                }
            }
            _ => {}
        }
        Ask::Nothing
    }

    fn row(&self, buf: &mut Buffer, row: &Row, at: (i32, i32), tones: &Tones, t: f32, lit: Option<u16>) {
        let (x0, y) = at;
        for &(x, w, c) in &row.fills {
            fill(buf, x0 + x as i32, y, w as i32, 1, c);
        }
        for tile in &row.tiles {
            let Some(pic) = self.doc.pics.get(tile.pic) else { continue };
            let x = x0 + tile.x as i32;
            // Shown as itself, the picture is the terminal's to draw.
            if self.doc.sharp.is_some() && pic.real.is_some() {
                continue;
            }
            let Some(art) = pic.fitted(tile.size.0, tile.size.1) else {
                // It never came: the words that stand for it.
                // One that is to have the wall to itself has its place
                // kept until it comes, and a word there if it is slow.
                if pic.clear.is_some() {
                    fill(buf, x, y, tile.w as i32, 1, nearer(tones.bg, tones.ink));
                    if !pic.gone && tile.row == tile.size.1 / 2 && self.since.elapsed() > SLOW {
                        put_centered(buf, x, tile.w as i32, y, &truncate("Bringing it out…", tile.w), Style::new().fg(col(tones.dim)));
                    }
                }
                if tile.row == 0 && pic.gone {
                    put(buf, x, y, &truncate(&pic.alt, tile.w), Style::new().fg(col(legible(tones.dim, under(buf, x, y, tones.bg)))));
                }
                continue;
            };
            // A picture that is a link takes on the link's colour while
            // it is pointed at.
            let held = tile.link.is_some() && tile.link == lit;
            for i in 0..tile.w {
                let dot = |down: usize, over: usize| {
                    let at = (2 * tile.row + down) * 2 * tile.size.0 + 2 * i + over;
                    art.get(at).copied().flatten().map(|c| if held { mix(c, tones.link, 2) } else { c })
                };
                let xi = x + i as i32;
                let Some((block, fg, bg)) = quarters([dot(0, 0), dot(0, 1), dot(1, 0), dot(1, 1)]) else { continue };
                if xi < 0 || y < 0 {
                    continue;
                }
                let Some(cell) = buf.cell_mut((xi as u16, y as u16)) else { continue };
                cell.set_symbol(block).set_fg(col(fg));
                if let Some(bg) = bg {
                    cell.set_bg(col(bg));
                }
            }
        }
        if let Some(s) = &row.slide {
            let x = x0 + s.x as i32;
            let letters: Vec<char> = s.text.chars().collect();
            let at = (t * 9.0) as usize % (letters.len() + s.w).max(1);
            let shown: String = (at..at + s.w).map(|k| k.checked_sub(s.w).and_then(|k| letters.get(k)).copied().unwrap_or(' ')).collect();
            let fg = legible(s.look.fg.unwrap_or(tones.ink), under(buf, x, y, tones.bg));
            put(buf, x, y, &shown, styled(s.look, fg));
        }
        for run in &row.runs {
            let look = run.look;
            if look.blink && (t * 1.5) as u32 % 2 == 1 {
                continue;
            }
            let x = x0 + run.x as i32;
            let mut fg = look.fg.unwrap_or(if look.dim { tones.dim } else { tones.ink });
            if let (Some(ix), None) = (look.link, look.fg) {
                fg = if self.been.get(ix as usize).copied().unwrap_or(false) { tones.seen } else { tones.link };
            }
            let on = under(buf, x, y, tones.bg);
            let fg = legible(fg, on);
            let mut style = styled(look, fg);
            // The link pointed at stands out as a bar of its own colour.
            if look.link.is_some() && look.link == lit {
                style = style.fg(col(on)).bg(col(fg));
            }
            put(buf, x, y, &run.text, style);
        }
    }

    pub fn draw(&self, buf: &mut Buffer, area: Rect, t: f32) {
        let p = pal();
        let tones = self.doc.tones();
        let (w, h) = (area.width as i32, area.height as i32);
        fill(buf, 0, 0, w, h, tones.bg);
        let Some(laid) = &self.laid else { return };
        let x0 = (w - laid.width as i32) / 2;
        let lit = self.hover().or(self.focus);
        for (vy, row) in laid.rows.iter().skip(self.top).take(self.view()).enumerate() {
            self.row(buf, row, (x0, 1 + vy as i32), &tones, t, lit);
        }

        // Along the top, what the page calls itself and where it lives.
        let (ink, dim) = (Style::new().fg(col(p.ink)).bg(col(p.band)), Style::new().fg(col(p.dim)).bg(col(p.band)));
        fill(buf, 0, 0, w, 1, p.band);
        let site = web::site_of(&self.doc.url);
        let sx = w - 2 - width(&site) as i32;
        put(buf, 2, 0, &truncate(&self.doc.title, (sx - 5).max(4) as usize), ink.add_modifier(Modifier::BOLD));
        if sx > 24 {
            put(buf, sx, 0, &site, dim);
        }

        // Along the bottom, where a link leads while it is pointed at,
        // and otherwise where this page is.
        fill(buf, 0, h - 1, w, 1, p.band);
        let mut right = w - 2;
        if let Some(far) = (self.top * 100).checked_div(self.most()) {
            let far = format!("{far}%");
            right -= width(&far) as i32;
            put(buf, right, h - 1, &far, dim);
            right -= 3;
        }
        let room = (right - 2).max(4) as usize;
        // A page frond made has no address worth saying, so its keys stay.
        let ours = self.doc.url.starts_with("frond:");
        if let Some(what) = &self.opening {
            let x = put(buf, 2, h - 1, &truncate(what, room), ink);
            if x + 18 <= right {
                let x = put(buf, x + 3, h - 1, "esc", ink);
                put(buf, x + 1, h - 1, "never mind", dim);
            }
        } else if let Some((said, _)) = self.note.as_ref().filter(|(_, at)| at.elapsed() < NOTE) {
            put(buf, 2, h - 1, &truncate(said, room), ink);
        } else if let Some(link) = lit.and_then(|ix| laid.links.get(ix as usize)) {
            put(buf, 2, h - 1, &truncate(&link.shown, room), dim);
        } else if ours || self.hinted.elapsed() < HINT {
            let mut x = 2;
            let mut keys = vec![("space", "down"), ("tab", "links"), ("enter", "follow"), ("bksp", "back"), ("r", "another"), ("k", "keep"), ("q", "close")];
            if self.behind.is_empty() {
                keys.retain(|k| k.0 != "bksp");
            }
            if ours && !self.doc.url.starts_with("frond:day/") {
                keys.retain(|k| k.0 != "k");
                keys.iter_mut().filter(|k| k.0 == "r").for_each(|k| k.1 = "somewhere else");
            }
            // A page that is all on show with one way on has no use for
            // the keys that move about on it.
            if self.most() == 0 {
                keys.retain(|k| k.0 != "space");
            }
            // The way out is the last to be left off.
            let long = |keys: &[(&str, &str)]| keys.iter().map(|(k, d)| (width(k) + width(d)) as i32 + 4).sum::<i32>() - 3;
            while keys.len() > 1 && 2 + long(&keys) > right {
                keys.remove(keys.len() - 2);
            }
            for (key, does) in keys {
                x = put(buf, x, h - 1, key, ink);
                x = put(buf, x + 1, h - 1, does, dim) + 3;
            }
        } else {
            put(buf, 2, h - 1, &truncate(&self.doc.url, room), dim);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_four_dots_into_two_colours() {
        let (dark, pale) = (Some((10, 10, 10)), Some((200, 200, 200)));
        assert_eq!(quarters([dark, pale, pale, pale]), Some(("▘", (10, 10, 10), Some((200, 200, 200)))));
        assert_eq!(quarters([dark, dark, pale, pale]), Some(("▀", (10, 10, 10), Some((200, 200, 200)))));
        assert_eq!(quarters([None, pale, None, pale]), Some(("▐", (200, 200, 200), None)));
        assert_eq!(quarters([None; 4]), None);
    }
}
