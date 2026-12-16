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
        let p = pal();
        fill(buf, 0, 0, w, h, p.paper);
        if w < 20 || h < 8 {
            return;
        }
        let cw = (w - 8).clamp(30, 76).min(w);
        let x0 = (w - cw) / 2;
        let y0 = if h >= 30 { 2 } else { 1 };
        let on = |bg: Rgb, fg: Rgb| Style::new().fg(col(fg)).bg(col(bg));
        let rule = "─".repeat(cw as usize);

        let n = shelf.volumes.len();
        put(buf, x0 + 1, y0, "leaf", on(p.paper, p.rubric).add_modifier(Modifier::BOLD));
        let count = match n {
            0 => String::new(),
            1 => "1 book".to_string(),
            n => format!("{n} books"),
        };
        put(buf, x0 + cw - 1 - width(&count) as i32, y0, &count, on(p.paper, p.dim));
        put(buf, x0, y0 + 1, &rule, on(p.paper, p.faint));

        // Three columns, like a timetable: what, who, how far.
        let page_w = 11;
        let author_w = ((cw - page_w) * 2 / 5).min(26);
        let title_w = cw - page_w - author_w - 6;
        let tx = x0 + 1;
        let ax = tx + title_w + 2;
        let right = x0 + cw - 1;
        let top = y0 + 5;
        if n > 0 {
            put(buf, tx, y0 + 3, "Title", on(p.paper, p.dim));
            put(buf, ax, y0 + 3, "Author", on(p.paper, p.dim));
            put(buf, right - 4, y0 + 3, "Page", on(p.paper, p.dim));
        } else {
            put(buf, tx, y0 + 3, "No books yet. Press s to find one.", on(p.paper, p.dim));
        }

        let visible = (((h - 5 - top) / 2) + 1).max(1) as usize;
        let start = if n > visible { self.sel.saturating_sub(visible / 2).min(n - visible) } else { 0 };
        let shown = n.min(visible);
        if start > 0 {
            put(buf, tx, top - 1, "· · ·", on(p.paper, p.faint));
        }
        if start + shown < n {
            put(buf, tx, top + shown as i32 * 2 - 1, "· · ·", on(p.paper, p.faint));
        }
        for row in 0..shown {
            let i = start + row;
            let v = &shelf.volumes[i];
            let y = top + row as i32 * 2;
            let here = i == self.sel;
            let bg = if here { p.band } else { p.paper };
            if here {
                fill(buf, x0, y, cw, 1, p.band);
            }
            let mut title = on(bg, p.ink);
            if here {
                title = title.add_modifier(Modifier::BOLD);
            }
            put(buf, tx, y, &truncate(&v.title, title_w as usize), title);
            put(buf, ax, y, &truncate(&v.author, author_w as usize), on(bg, if here { p.ink } else { p.dim }));
            if v.pages > 0 {
                let at = format!("{} / {}", v.page + 1, v.pages);
                put(buf, right - width(&at) as i32, y, &at, on(bg, if here { p.ink } else { p.dim }));
            }
        }

        // The status line.
        put(buf, x0, h - 3, &rule, on(p.paper, p.faint));
        if self.confirm {
            if let Some(v) = shelf.volumes.get(self.sel) {
                let q = format!("Remove {}? (y/n)", truncate(&v.title, 44));
                put(buf, tx, h - 2, &q, on(p.paper, p.ink));
            }
            return;
        }
        if let Some(msg) = notice {
            put(buf, tx, h - 2, msg, on(p.paper, p.ink));
            return;
        }
        let hints: &[(&str, &str)] = if n == 0 {
            &[("s", "find a book"), ("q", "quit")]
        } else {
            &[("enter", "open"), ("s", "find a book"), ("x", "remove"), ("q", "quit")]
        };
        let mut x = tx;
        for (k, d) in hints {
            x = put(buf, x, h - 2, k, on(p.paper, p.ink));
            x = put(buf, x + 1, h - 2, d, on(p.paper, p.dim)) + 4;
        }
    }
}
