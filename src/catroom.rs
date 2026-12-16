use crate::catalog::Catalog;
use crate::paint::*;
use crate::shelf::Shelf;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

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
    pub note: Option<String>,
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
        CatRoom { query: String::new(), results: Vec::new(), sel: 0, busy: None, note: None }
    }

    pub fn research(&mut self, cat: Option<&Catalog>) {
        self.results = cat.map(|c| c.search(&self.query, 300)).unwrap_or_default();
        self.sel = 0;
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
        if let Some(c) = cat {
            let s = format!("{} books", commas(c.cards.len()));
            put(buf, right - width(&s) as i32, y0, &s, dim);
        }
        put(buf, x0, y0 + 1, &rule, faint);

        let x = put(buf, tx, y0 + 3, "Find: ", dim);
        let x = put(buf, x, y0 + 3, &self.query, amber);
        if self.busy.is_none() && cat.is_some() && (t * 1.8) as i32 % 2 == 0 {
            put(buf, x, y0 + 3, "█", amber);
        }
        if !self.results.is_empty() {
            let s = if self.results.len() >= 300 { "300+ found".to_string() } else { format!("{} found", self.results.len()) };
            put(buf, right - width(&s) as i32, y0 + 3, &s, faint);
        }

        let top = Self::top(h);
        let per = Self::per_page(area.height);
        if let Some(c) = cat {
            if self.results.is_empty() {
                let msg = if self.query.trim().is_empty() {
                    "Type a title, author, or subject."
                } else {
                    "Nothing found."
                };
                put(buf, tx, top, msg, dim);
            }
            let start = self.sel / per * per;
            for (row, ri) in (start..self.results.len().min(start + per)).enumerate() {
                let card = &c.cards[self.results[ri]];
                let y = top + row as i32 * 2;
                let here = ri == self.sel;
                let num = format!("{:>3}. ", ri + 1);
                let title = truncate(&card.title, inner.saturating_sub(width(&num)));
                if here {
                    let inv = Style::new().fg(col(BG)).bg(col(AMBER)).add_modifier(Modifier::BOLD);
                    fill(buf, x0, y, cw, 1, AMBER);
                    let x = put(buf, tx, y, &num, inv);
                    put(buf, x, y, &title, inv);
                } else {
                    let x = put(buf, tx, y, &num, faint);
                    put(buf, x, y, &title, amber);
                }
                let on_shelf = shelf.find(card.id).is_some();
                let tag = if on_shelf { "on shelf" } else { "" };
                let who = if card.authors.is_empty() { "(no author listed)" } else { card.authors.as_str() };
                let who = truncate(who, inner.saturating_sub(7 + width(tag)));
                put(buf, tx + 5, y + 1, &who, if here { amber } else { dim });
                if on_shelf {
                    put(buf, right - width(tag) as i32, y + 1, tag, faint);
                }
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
        let keys: &[(&str, &str)] = if cat.is_none() {
            &[("esc", "back")]
        } else {
            &[("enter", "open"), ("↑↓", "browse"), ("esc", "back")]
        };
        let mut x = tx;
        for (k, d) in keys {
            x = put(buf, x, h - 2, k, amber);
            x = put(buf, x + 1, h - 2, d, dim) + 4;
        }
    }
}
