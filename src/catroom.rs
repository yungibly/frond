use crate::catalog::Catalog;
use crate::leads::Leads;
use crate::paint::*;
use crate::pet;
use crate::shelf::Shelf;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use std::cell::RefCell;
use std::time::{Duration, Instant};

const BG: Rgb = (12, 8, 0);
const AMBER: Rgb = (255, 176, 0);
const DIM: Rgb = (168, 114, 0);
const FAINT: Rgb = (96, 64, 0);

pub enum Busy {
    Catalog,
    Book,
}

/// Looking a book up. Amber on black.
pub struct CatRoom {
    pub query: String,
    pub results: Vec<usize>,
    pub sel: usize,
    pub busy: Option<Busy>,
    /// A newer catalog has been sent for while this one is in use.
    pub renewing: bool,
    pub note: Option<String>,
    /// What there is to go on before anything is typed.
    leads: Leads,
    /// When a key was last pressed here.
    pub glanced: Option<Instant>,
    /// What was drawn where, for the mouse.
    spots: RefCell<Vec<Spot>>,
}

fn commas(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

impl CatRoom {
    pub fn new() -> CatRoom {
        CatRoom {
            query: String::new(),
            results: Vec::new(),
            sel: 0,
            busy: None,
            renewing: false,
            note: None,
            leads: Leads::new(),
            glanced: None,
            spots: RefCell::new(Vec::new()),
        }
    }

    /// What the mouse is over.
    pub fn touch(&self, col: i32, row: i32) -> Option<Touch> {
        touch(&self.spots.borrow(), col, row)
    }

    /// Someone has walked in. There are other things to go on each time.
    pub fn arrive(&mut self) {
        self.note = None;
        self.leads.deal();
        if self.blank() {
            self.sel = 0;
        }
    }

    pub fn research(&mut self, cat: Option<&Catalog>) {
        self.results = cat.map(|c| c.search(&self.query, 300)).unwrap_or_default();
        self.sel = 0;
    }

    /// Goes over to a newer catalog, with the same thing typed and the
    /// same book chosen, though there may be others ahead of it now.
    pub fn renew(&mut self, old: Option<&Catalog>, new: &Catalog) {
        let sel = self.sel;
        let chosen = old.and_then(|c| self.results.get(sel).map(|&i| c.cards[i].id));
        self.research(Some(new));
        self.leads.recount();
        let still = self.results.iter().position(|&i| Some(new.cards[i].id) == chosen);
        self.sel = still.unwrap_or(if self.blank() { sel } else { sel.min(self.results.len().saturating_sub(1)) });
    }

    /// Nothing is typed.
    fn blank(&self) -> bool {
        self.query.trim().is_empty()
    }

    /// How many things there are to choose between, books or leads, on a
    /// screen this tall.
    pub fn choices(&self, h: u16) -> usize {
        if self.blank() { self.leads.hand.len().min(Self::per_page(h)) } else { self.results.len() }
    }

    /// Follows up the lead that is chosen, if leads are what is showing,
    /// by typing it in.
    pub fn follow(&mut self, cat: Option<&Catalog>, h: u16) -> bool {
        let at = self.sel.min(self.choices(h).saturating_sub(1));
        let Some(lead) = self.leads.hand.get(at).filter(|_| self.blank()) else { return false };
        self.query = lead.words.to_string();
        self.research(cat);
        true
    }

    /// Lets a moment pass: another lead or two is looked into, and the
    /// rest left for the next, so that a key never has to wait for them.
    pub fn tick(&mut self, cat: Option<&Catalog>) {
        let began = Instant::now();
        if let Some(c) = cat.filter(|_| self.blank()) {
            while self.leads.count(c) && began.elapsed() < Duration::from_millis(8) {}
        }
    }

    fn top(h: i32) -> i32 {
        (if h >= 30 { 2 } else { 1 }) + 5
    }

    pub fn per_page(h: u16) -> usize {
        let h = h as i32;
        (((h - 6 - Self::top(h)) / 2).max(1)) as usize
    }

    /// Laid out on the same frame as the home screen: a name, a rule, the
    /// list, a rule, the keys.
    pub fn draw(&self, buf: &mut Buffer, area: Rect, cat: Option<&Catalog>, shelf: &Shelf, t: f32) {
        let (w, h) = (area.width as i32, area.height as i32);
        fill(buf, 0, 0, w, h, BG);
        let mut spots = self.spots.borrow_mut();
        spots.clear();
        if w < 20 || h < 10 {
            return;
        }
        let cw = (w - 8).clamp(30, 76).min(w);
        let x0 = (w - cw) / 2;
        let y0 = Self::top(h) - 5;
        let tx = x0 + 1;
        let right = x0 + cw - 1;
        let inner = (cw - 2) as usize;
        let amber = Style::new().fg(col(AMBER)).bg(col(BG));
        let dim = Style::new().fg(col(DIM)).bg(col(BG));
        let faint = Style::new().fg(col(FAINT)).bg(col(BG));
        let rule = "─".repeat(cw as usize);

        put(buf, tx, y0, "Catalog", amber.add_modifier(Modifier::BOLD));
        let mut edge = right;
        if let Some(c) = cat {
            let s = format!("{} books", commas(c.cards.len()));
            edge = right - width(&s) as i32;
            put(buf, edge, y0, &s, dim);
        }
        put(buf, x0, y0 + 1, &rule, faint);
        // The cat has followed you in, and looks over the rule. It
        // watches what you type, and the wire while something is on its
        // way. When nothing turns up its ears go back.
        if cw >= 56 {
            let typing = self.glanced.is_some_and(|at| at.elapsed() < Duration::from_millis(900));
            let side = match self.busy {
                Some(_) => [-1, 0, 1, 0][(t * 3.0) as usize % 4],
                None => -i32::from(typing),
            };
            let lost = self.busy.is_none() && cat.is_some() && self.results.is_empty() && !self.blank();
            pet::head(buf, edge - 16, (y0 - 1) * 2, t, side, lost, (DIM, BG));
        }

        let x = put(buf, tx, y0 + 3, "Find: ", dim);
        let x = put(buf, x, y0 + 3, &self.query, amber);
        if self.busy.is_none() && cat.is_some() {
            if self.query.is_empty() {
                const HINTS: [&str; 3] = [
                    "a title, author, subject or language, or one of these",
                    "a title, author, subject or language",
                    "a title or an author",
                ];
                let hint = HINTS.iter().find(|s| x + 2 + width(s) as i32 <= right).unwrap_or(&"");
                put(buf, x + 2, y0 + 3, hint, faint);
            }
            if (t * 1.8) as i32 % 2 == 0 {
                put(buf, x, y0 + 3, "█", amber);
            }
        }
        if !self.results.is_empty() {
            let s = if self.results.len() >= 300 { "300+ found".to_string() } else { format!("{} found", self.results.len()) };
            put(buf, right - width(&s) as i32, y0 + 3, &s, faint);
        }

        let top = Self::top(h);
        let per = Self::per_page(area.height);
        let inv = Style::new().fg(col(BG)).bg(col(AMBER)).add_modifier(Modifier::BOLD);
        if cat.is_some() && self.blank() {
            let shown = self.choices(area.height);
            let apart = if top + shown as i32 * 3 <= h - 5 { 3 } else { 2 };
            for (i, lead) in self.leads.hand.iter().take(shown).enumerate() {
                let y = top + i as i32 * apart;
                let here = i == self.sel.min(shown - 1);
                if here {
                    fill(buf, x0, y, cw, 1, AMBER);
                }
                put(buf, tx, y, lead.words, if here { inv } else { amber });
                if let Some(n) = lead.found {
                    let s = if n >= 300 { "300+ books".to_string() } else { format!("{n} books") };
                    put(buf, right - width(&s) as i32, y, &s, if here { inv } else { faint });
                }
                put(buf, tx + 3, y + 1, &truncate(&lead.such_as, inner - 3), if here { amber } else { dim });
                spots.push(Spot { x: x0, y, w: cw, h: 2, what: Touch::Row(i) });
            }
        } else if let Some(c) = cat {
            if self.results.is_empty() {
                put(buf, tx, top, "Nothing found.", dim);
            }
            let start = self.sel / per * per;
            for (row, ri) in (start..self.results.len().min(start + per)).enumerate() {
                let card = &c.cards[self.results[ri]];
                let y = top + row as i32 * 2;
                let here = ri == self.sel;
                let num = format!("{:>3}. ", ri + 1);
                let title = truncate(&card.title, inner.saturating_sub(width(&num)));
                if here {
                    fill(buf, x0, y, cw, 1, AMBER);
                    let x = put(buf, tx, y, &num, inv);
                    put(buf, x, y, &title, inv);
                } else {
                    let x = put(buf, tx, y, &num, faint);
                    put(buf, x, y, &title, amber);
                }
                let tag = match (card.foreign(), shelf.find(card.id).is_some()) {
                    (tongue, false) => tongue.to_string(),
                    ("", true) => "on shelf".to_string(),
                    (tongue, true) => format!("{tongue}, on shelf"),
                };
                let who = if card.authors.is_empty() { "(no author listed)" } else { card.authors.as_str() };
                let who = truncate(who, inner.saturating_sub(7 + width(&tag)));
                put(buf, tx + 5, y + 1, &who, if here { amber } else { dim });
                put(buf, right - width(&tag) as i32, y + 1, &tag, faint);
                spots.push(Spot { x: x0, y, w: cw, h: 2, what: Touch::Row(ri) });
            }
        }

        let dots = [".", "..", "...", ""][(t * 3.0) as usize % 4];
        let status = match (&self.busy, &self.note) {
            (Some(Busy::Catalog), _) => format!("Downloading the catalog{dots}"),
            (Some(Busy::Book), _) => format!("Retrieving{dots}"),
            (None, Some(n)) => n.clone(),
            (None, None) => match (cat, self.results.get(self.sel)) {
                (Some(c), Some(&i)) => {
                    let card = &c.cards[i];
                    if !card.subtitle.is_empty() {
                        card.subtitle.clone()
                    } else if !card.subjects.is_empty() {
                        format!("Subjects: {}", card.subjects)
                    } else {
                        String::new()
                    }
                }
                _ => String::new(),
            },
        };
        let loud = self.busy.is_some() || self.note.is_some();
        put(buf, tx, h - 5, &truncate(&status, inner), if loud { amber } else { dim });

        put(buf, x0, h - 3, &rule, faint);
        let enter = ("enter", if self.blank() { "find" } else { "open" }, Some(KeyCode::Enter));
        let back = ("esc", "back", Some(KeyCode::Esc));
        let keys = if cat.is_none() { vec![back] } else { vec![enter, ("↑↓", "browse", None), back] };
        let mut x = tx;
        for (k, d, key) in keys {
            let from = x;
            x = put(buf, x, h - 2, k, amber);
            x = put(buf, x + 1, h - 2, d, dim);
            if let Some(key) = key {
                spots.push(Spot { x: from, y: h - 2, w: x - from, h: 1, what: Touch::Key(key) });
            }
            x += 4;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog(titles: &[(u32, &str)]) -> Catalog {
        let lines: Vec<String> = titles.iter().map(|(id, t)| format!("{id}\t{t}\t\t\t\t\ten")).collect();
        Catalog::read(&lines.join("\n")).unwrap()
    }

    #[test]
    fn a_newer_catalog_changes_nothing_under_your_hand() {
        let old = catalog(&[(1, "Bees"), (2, "Bees and Wasps"), (3, "Bees of the World")]);
        let new = catalog(&[(9, "Bees Too"), (3, "Bees of the World"), (2, "Bees and Wasps"), (1, "Bees")]);
        let mut room = CatRoom::new();
        room.arrive();
        room.query = "bees".into();
        room.research(Some(&old));
        room.sel = 1;
        room.renew(Some(&old), &new);
        assert_eq!(room.query, "bees");
        assert_eq!(room.results.len(), 4);
        assert_eq!(new.cards[room.results[room.sel]].id, 2);
        // The book that was chosen may not be there any more.
        room.renew(Some(&new), &catalog(&[(1, "Bees")]));
        assert_eq!(room.sel, 0);
    }

    #[test]
    fn a_lead_types_itself_in_and_comes_back_when_that_is_cleared() {
        let cat = catalog(&[(1, "Bees")]);
        let mut room = CatRoom::new();
        room.arrive();
        assert_eq!((room.choices(20), room.choices(24), room.choices(50)), (4, 6, 8));
        room.sel = 2;
        let words = room.leads.hand[2].words;
        assert!(room.follow(Some(&cat), 24));
        assert_eq!((room.query.as_str(), room.sel), (words, 0));
        // Now that something is typed, enter opens a book instead.
        assert!(!room.follow(Some(&cat), 24));
        room.query.clear();
        room.research(Some(&cat));
        assert_eq!(room.choices(24), 6);
    }
}
