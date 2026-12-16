use crate::paint::*;
use crate::shelf::Shelf;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

/// The first screen: your books, and where you are in each.
pub struct Home {
    pub sel: usize,
    pub confirm: bool,
}

impl Home {
    pub fn new() -> Home {
        Home { sel: 0, confirm: false }
    }

    pub fn draw(&self, buf: &mut Buffer, area: Rect, shelf: &Shelf, notice: Option<&str>) {
        let (w, h) = (area.width as i32, area.height as i32);
        fill(buf, 0, 0, w, h, PAPER);
        if w < 20 || h < 8 {
            return;
        }
        let cw = (w - 8).clamp(30, 76).min(w);
        let x0 = (w - cw) / 2;
        let y0 = if h >= 30 { 2 } else { 1 };
        let on = |bg: Rgb, fg: Rgb| Style::new().fg(col(fg)).bg(col(bg));
        let rule = "─".repeat(cw as usize);

        let n = shelf.volumes.len();
        put(buf, x0 + 1, y0, "leaf", on(PAPER, RUBRIC).add_modifier(Modifier::BOLD));
        let count = match n {
            0 => String::new(),
            1 => "1 book".to_string(),
            n => format!("{n} books"),
        };
        put(buf, x0 + cw - 1 - width(&count) as i32, y0, &count, on(PAPER, DIM));
        put(buf, x0, y0 + 1, &rule, on(PAPER, FAINT));

        // Three columns, like a timetable: what, who, how far.
        let page_w = 11;
        let author_w = ((cw - page_w) * 2 / 5).min(26);
        let title_w = cw - page_w - author_w - 6;
        let tx = x0 + 1;
        let ax = tx + title_w + 2;
        let right = x0 + cw - 1;
        let top = y0 + 5;
        if n > 0 {
            put(buf, tx, y0 + 3, "Title", on(PAPER, DIM));
            put(buf, ax, y0 + 3, "Author", on(PAPER, DIM));
            put(buf, right - 4, y0 + 3, "Page", on(PAPER, DIM));
        } else {
            put(buf, tx, y0 + 3, "No books yet. Press s to find one.", on(PAPER, DIM));
        }

        let visible = (((h - 5 - top) / 2) + 1).max(1) as usize;
        let start = if n > visible { self.sel.saturating_sub(visible / 2).min(n - visible) } else { 0 };
        let shown = n.min(visible);
        if start > 0 {
            put(buf, tx, top - 1, "· · ·", on(PAPER, FAINT));
        }
        if start + shown < n {
            put(buf, tx, top + shown as i32 * 2 - 1, "· · ·", on(PAPER, FAINT));
        }
        for row in 0..shown {
            let i = start + row;
            let v = &shelf.volumes[i];
            let y = top + row as i32 * 2;
            let here = i == self.sel;
            let bg = if here { BAND } else { PAPER };
            if here {
                fill(buf, x0, y, cw, 1, BAND);
            }
            let mut title = on(bg, INK);
            if here {
                title = title.add_modifier(Modifier::BOLD);
            }
            put(buf, tx, y, &truncate(&v.title, title_w as usize), title);
            put(buf, ax, y, &truncate(&v.author, author_w as usize), on(bg, if here { INK } else { DIM }));
            if v.pages > 0 {
                let p = format!("{} / {}", v.page + 1, v.pages);
                put(buf, right - width(&p) as i32, y, &p, on(bg, if here { INK } else { DIM }));
            }
        }

        // The status line.
        put(buf, x0, h - 3, &rule, on(PAPER, FAINT));
        if self.confirm {
            if let Some(v) = shelf.volumes.get(self.sel) {
                let q = format!("Remove {}? (y/n)", truncate(&v.title, 44));
                put(buf, tx, h - 2, &q, on(PAPER, INK));
            }
            return;
        }
        if let Some(msg) = notice {
            put(buf, tx, h - 2, msg, on(PAPER, INK));
            return;
        }
        let hints: &[(&str, &str)] = if n == 0 {
            &[("s", "find a book"), ("q", "quit")]
        } else {
            &[("enter", "open"), ("s", "find a book"), ("x", "remove"), ("q", "quit")]
        };
        let mut x = tx;
        for (k, d) in hints {
            x = put(buf, x, h - 2, k, on(PAPER, INK));
            x = put(buf, x + 1, h - 2, d, on(PAPER, DIM)) + 4;
        }
    }
}
