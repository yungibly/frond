use crate::paint::*;
use crate::pet::{self, Cat, Mood};
use crate::shelf::Shelf;
use crate::sky::Sky;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use std::cell::RefCell;
use std::time::{Duration, Instant};

/// Left alone this long, the cat goes to sleep.
const NAP: Duration = Duration::from_secs(90);
/// How long it looks at the shelf after you do, and at the mouse after it
/// has stopped.
const GLANCE: Duration = Duration::from_millis(1300);
const FOLLOW: Duration = Duration::from_millis(2500);
/// How long after a leaf lands the cat gets up to look at it.
const CURIOUS: Duration = Duration::from_millis(1800);

/// Where things go on a screen of a given size.
struct Frame {
    cw: i32,
    x0: i32,
    y0: i32,
    tx: i32,
    right: i32,
    /// The row the top rule is cut under.
    line: i32,
    /// Room above the rule for the cat, and for weather.
    sky: bool,
}

impl Frame {
    fn of(w: i32, h: i32) -> Option<Frame> {
        if w < 20 || h < 8 {
            return None;
        }
        let cw = (w - 8).clamp(30, 76).min(w);
        let x0 = (w - cw) / 2;
        let y0 = if h >= 30 { 2 } else { 1 };
        let sky = h >= 22 && cw >= 56;
        let line = if sky { y0 + pet::H - 1 } else { y0 + 1 };
        Some(Frame { cw, x0, y0, tx: x0 + 1, right: x0 + cw - 1, line, sky })
    }

    /// The cat's run along the rule: the column it sits at when it is as
    /// far right as it goes, and how many columns it may walk back.
    fn run(&self) -> (i32, i32) {
        let far = self.right - pet::W;
        (far, (far - (self.tx + 22)).max(0))
    }
}

/// The first screen: your books, and where you are in each.
pub struct Home {
    pub sel: usize,
    pub confirm: bool,
    /// How many times leaf has been opened, this time included.
    pub visits: u64,
    /// When a key was last pressed here.
    pub stirred: Instant,
    /// When the shelf was last looked along.
    pub glanced: Option<Instant>,
    /// Where the mouse last was, and when.
    pub pointer: Option<(i32, i32, Instant)>,
    pub cat: Cat,
    sky: Sky,
    /// A leaf the cat means to go and look at: where, and from when.
    errand: Option<(i32, Instant)>,
    /// A page is being looked for.
    pub seeking: bool,
    /// What was drawn where, for the mouse.
    spots: RefCell<Vec<Spot>>,
}

impl Home {
    pub fn new(visits: u64) -> Home {
        Home {
            sel: 0,
            confirm: false,
            visits,
            stirred: Instant::now(),
            glanced: None,
            pointer: None,
            cat: Cat::new(),
            sky: Sky::new(),
            errand: None,
            seeking: false,
            spots: RefCell::new(Vec::new()),
        }
    }

    /// Someone has come back to the door.
    pub fn arrive(&mut self) {
        self.stirred = Instant::now();
        self.pointer = None;
        self.sky.arrive();
    }

    fn asleep(&self) -> bool {
        night() || self.stirred.elapsed() > NAP
    }

    /// What the mouse is over.
    /// True when nothing is being asked or waited for, and the shelf is
    /// there to be chosen from.
    pub fn free(&self) -> bool {
        !self.confirm && !self.seeking
    }

    pub fn touch(&self, col: i32, row: i32) -> Option<Touch> {
        touch(&self.spots.borrow(), col, row)
    }

    /// Lets a moment pass: leaves fall, and the cat goes to see about them.
    pub fn tick(&mut self, w: u16, h: u16) {
        let Some(f) = Frame::of(w as i32, h as i32).filter(|f| f.sky) else { return };
        let (_, run) = f.run();
        self.cat.settle(run);
        if let Some(back) = self.sky.tick(run + pet::W, self.cat.back(), pet::W) {
            // It sits down with the leaf just in front of its feet.
            self.errand = Some(((back - pet::W + 1).clamp(0, run), Instant::now() + CURIOUS));
        }
        if let Some((to, from)) = self.errand {
            if self.asleep() {
                self.errand = None;
            } else if Instant::now() >= from && !self.cat.walking() {
                self.cat.go(to);
                self.errand = None;
            }
        }
    }

    pub fn draw(&self, buf: &mut Buffer, area: Rect, shelf: &Shelf, notice: Option<&str>, t: f32) {
        let (w, h) = (area.width as i32, area.height as i32);
        let p = pal();
        fill(buf, 0, 0, w, h, p.paper);
        let mut spots = self.spots.borrow_mut();
        spots.clear();
        let Some(f) = Frame::of(w, h) else { return };
        let Frame { cw, x0, y0, tx, right, line, .. } = f;
        let on = |bg: Rgb, fg: Rgb| Style::new().fg(col(fg)).bg(col(bg));

        let n = shelf.volumes.len();
        let count = match n {
            0 => String::new(),
            1 => "1 book".to_string(),
            n => format!("{n} books"),
        };

        // Above the rule, when there is room: the cat, and the weather.
        // The name stands on the rule either way.
        rule(buf, x0, line, cw);
        let name = on(p.paper, p.rubric).add_modifier(Modifier::BOLD);
        if f.sky {
            let (far, _) = f.run();
            let x = put(buf, tx, line - 1, "leaf", name);
            put(buf, x + 3, line - 1, &count, on(p.paper, p.dim));
            let asleep = self.asleep();
            let at = self.cat.column(far);
            // While something is being looked for the cat looks about
            // for it too. Otherwise it looks at the mouse while it moves,
            // then at a leaf coming down, then along the shelf after you.
            let about = (at + 5 + [-12, 0, 12, 0][(t * 2.5) as usize % 4], y0 + 3);
            let look = (self.seeking && !asleep)
                .then_some(about)
                .or_else(|| self.pointer.filter(|(_, _, at)| at.elapsed() < FOLLOW).map(|(col, row, _)| (col, row)))
                .or_else(|| self.sky.watch(right, y0).filter(|_| !asleep))
                .or_else(|| self.glanced.filter(|at| at.elapsed() < GLANCE).map(|_| (tx, h)));
            let mood = Mood { asleep, uneasy: self.confirm, look };
            // The stars keep clear of the cat, and it sits in front of
            // whatever is coming down. The sun and the moon are the
            // switch for the lamp.
            self.sky.draw(buf, tx + 22, right, y0, t, (at, at + pet::W));
            let (lx, lw, lh) = Sky::lamp(tx + 22, right);
            spots.push(Spot { x: lx, y: y0, w: lw, h: lh, what: Touch::Key(KeyCode::Char('d')) });
            self.cat.draw(buf, far, y0, t, &mood);
            spots.push(Spot { x: at, y: y0, w: pet::W, h: pet::H, what: Touch::Cat });
        } else {
            put(buf, tx, y0, "leaf", name);
            put(buf, right - width(&count) as i32, y0, &count, on(p.paper, p.dim));
        }

        // Three columns, like a timetable: what, who, how far.
        let page_w = 11;
        let author_w = ((cw - page_w) * 2 / 5).min(26);
        let title_w = cw - page_w - author_w - 6;
        let ax = tx + title_w + 2;
        let top = line + 4;
        if n > 0 {
            put(buf, tx, line + 2, "Title", on(p.paper, p.dim));
            put(buf, ax, line + 2, "Author", on(p.paper, p.dim));
            put(buf, right - 4, line + 2, "Page", on(p.paper, p.dim));
        } else {
            put(buf, tx, line + 2, "No books yet. Press s to find one, or r to be surprised.", on(p.paper, p.dim));
        }

        let visible = (((h - 6 - top) / 2) + 1).max(1) as usize;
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
            // A title is a link: one colour before you have read into the
            // book and another after, and underlined with the cursor on it.
            let mut title = on(bg, if v.page > 0 { p.seen } else { p.link });
            if here {
                title = title.add_modifier(Modifier::UNDERLINED);
            }
            put(buf, tx, y, &truncate(&v.title, title_w as usize), title);
            put(buf, ax, y, &truncate(&v.author, author_w as usize), on(bg, if here { p.ink } else { p.dim }));
            if v.pages > 0 {
                let at = format!("{} / {}", v.page + 1, v.pages);
                put(buf, right - width(&at) as i32, y, &at, on(bg, if here { p.ink } else { p.dim }));
            }
            spots.push(Spot { x: x0, y, w: cw, h: 1, what: Touch::Row(i) });
        }

        // The status line. `end` is where its words stop.
        rule(buf, x0, h - 4, cw);
        let mut end = tx;
        // How much of a title a question has room to name.
        let long = (cw - 28).clamp(10, 44) as usize;
        if self.confirm {
            if let Some(v) = shelf.volumes.get(self.sel) {
                let q = format!("Remove {}? (y/n)", truncate(&v.title, long));
                end = put(buf, tx, h - 2, &q, on(p.paper, p.ink));
            }
        } else if self.seeking {
            let dots = [".", "..", "...", ""][(t * 3.0) as usize % 4];
            put(buf, tx, h - 2, &format!("Looking for something{dots}"), on(p.paper, p.ink));
            let x = put(buf, tx + 28, h - 2, "esc", on(p.paper, p.ink));
            end = put(buf, x + 1, h - 2, "never mind", on(p.paper, p.dim));
            spots.push(Spot { x: tx + 28, y: h - 2, w: end - tx - 28, h: 1, what: Touch::Key(KeyCode::Esc) });
        } else if let Some(msg) = notice {
            end = put(buf, tx, h - 2, msg, on(p.paper, p.ink));
        } else {
            let mut hints: Vec<(&str, &str, KeyCode)> = vec![
                ("enter", "open", KeyCode::Enter),
                ("s", "find a book", KeyCode::Char('s')),
                ("r", "surprise me", KeyCode::Char('r')),
                ("x", "remove", KeyCode::Char('x')),
                ("q", "quit", KeyCode::Char('q')),
            ];
            if n == 0 {
                hints.retain(|(k, _, _)| !matches!(*k, "enter" | "x"));
            }
            // Set as loosely as will still leave the counter its corner,
            // with a word less when that is too much, and in a narrow
            // window as closely as it takes to fit at all.
            let span = |hints: &[(&str, &str, KeyCode)], gap: i32| {
                hints.iter().map(|(k, d, _)| (width(k) + width(d)) as i32 + 1 + gap).sum::<i32>() - gap
            };
            let mut gap = 4;
            for (room, plain, find, tight) in [(cw - 13, "surprise", "find a book", 3), (cw - 2, "surprise", "find", 2)] {
                if span(&hints, gap) <= room {
                    break;
                }
                gap = tight + 1;
                for (k, d, _) in hints.iter_mut() {
                    match *k {
                        "r" => *d = plain,
                        "s" => *d = find,
                        _ => {}
                    }
                }
                if span(&hints, gap) > room {
                    gap = tight;
                }
            }
            let mut x = tx;
            for (k, d, key) in hints {
                let from = x;
                x = put(buf, x, h - 2, k, on(p.paper, p.ink));
                end = put(buf, x + 1, h - 2, d, on(p.paper, p.dim));
                spots.push(Spot { x: from, y: h - 2, w: end - from, h: 1, what: Touch::Key(key) });
                x = end + gap;
            }
        }

        // The counter in the corner, when the words leave it room. It
        // turns over a moment after the door opens.
        let cx = right - 8;
        if end + 3 <= cx {
            let figure = if t < 0.9 { self.visits.saturating_sub(1) } else { self.visits };
            fill(buf, cx, h - 2, 8, 1, p.well);
            put(buf, cx + 1, h - 2, &format!("{:06}", figure % 1_000_000), on(p.well, p.glow));
        }

        // Along the very bottom, while the mouse rests on a title, the
        // link says where it leads.
        let over = self.pointer.and_then(|(col, row, _)| touch(&spots, col, row));
        if let Some(v) = over.and_then(|t| if let Touch::Row(i) = t { shelf.volumes.get(i) } else { None }) {
            let to = if v.is_page() { v.from.clone() } else { format!("https://www.gutenberg.org/ebooks/{}", v.id) };
            if width(&to) as i32 <= cw - 2 {
                put(buf, tx, h - 1, &to, on(p.paper, p.faint));
            }
        }
    }
}
