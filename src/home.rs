use crate::days::{Date, Leaf, Sort};
use crate::dice::Dice;
use crate::lines::{self, Kept};
use crate::paint::*;
use crate::pet::{self, Cat, Mood};
use crate::prefs;
use crate::shelf::{Shelf, Volume};
use crate::sky::Sky;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

/// Left alone this long, the cat goes to sleep.
const NAP: Duration = Duration::from_secs(90);
/// How long it looks at the shelf after you do, and at the mouse after it
/// has stopped.
const GLANCE: Duration = Duration::from_millis(1300);
const FOLLOW: Duration = Duration::from_millis(2500);
/// How long after a leaf lands the cat gets up to look at it.
const CURIOUS: Duration = Duration::from_millis(1800);

/// How long the words at the door take to come up, at the most, and how
/// long each of them takes.
const INKING: f32 = 1.3;
const WORD: f32 = 0.35;
/// The longest line they are set in.
const SAID: i32 = 64;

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
    /// The row the words begin on, and how many rows they may take. None
    /// at all in a very low window.
    said: i32,
    most: i32,
    /// The row that says what the words are, when they take all their
    /// room, and the row the list begins on.
    label: i32,
    top: i32,
    /// How many rows of the screen each row of the list has to itself.
    step: i32,
}

impl Frame {
    /// `rows` is how long the list is: a short one leaves more room for
    /// the words.
    fn of(w: i32, h: i32, rows: usize) -> Option<Frame> {
        if w < 20 || h < 8 {
            return None;
        }
        let cw = (w - 8).clamp(30, 76).min(w);
        let x0 = (w - cw) / 2;
        let y0 = if h >= 30 { 2 } else { 1 };
        let sky = h >= 22 && cw >= 56;
        let line = if sky { y0 + pet::H - 1 } else { y0 + 1 };
        // A tall window sets the words and the list with air around them.
        // A lower one sets them close, so that the words can be read to
        // the end and some of the shelf still shows.
        let long = if cw >= 56 { 7 } else { 9 };
        let (said, most, air, step) = match h {
            38.. => (line + 3, long, 1, 2),
            14.. => {
                let said = line + 2;
                let room = h - 5 - said;
                let list = (rows as i32).min(if room >= 14 { 5 } else { 3 });
                (said, (room - 2 - list).clamp(0, long), 0, 1)
            }
            _ => (line + 2, 0, 0, 1),
        };
        let label = said + most + air;
        let top = if most > 0 { label + 2 + air } else { line + if h < 9 { 1 } else { 2 } };
        Some(Frame { cw, x0, y0, tx: x0 + 1, right: x0 + cw - 1, line, sky, said, most, label, top, step })
    }

    /// The cat's run along the rule: the column it sits at when it is as
    /// far right as it goes, and how many columns it may walk back.
    fn run(&self) -> (i32, i32) {
        let far = self.right - pet::W;
        (far, (far - (self.tx + 22)).max(0))
    }
}

/// What a row of the list stands for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Row {
    /// The lines written on this day.
    Today,
    /// A book, by its place on the shelf.
    Book(usize),
    /// The lines kept.
    Kept,
}

/// The first screen: a few words worth reading, today's leaf and your
/// books, each of which speaks for itself when it is chosen.
pub struct Home {
    /// The row chosen, counting from the top.
    pub sel: usize,
    /// What day it is, what was written on it, and which of those is up.
    date: Date,
    leaves: Vec<Leaf>,
    turned: usize,
    /// The books of those that have been found out.
    found: Vec<u32>,
    /// The lines kept, and which of them is up.
    pub kept: Vec<Kept>,
    recalled: usize,
    /// When the words began to come up.
    inked: Instant,
    pub confirm: bool,
    /// How many times frond has been opened, this time included.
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
    /// What is being looked for, while something is.
    pub seeking: Option<&'static str>,
    /// How much of it has come, when it is long in coming.
    pub come: Option<String>,
    /// What was drawn where, for the mouse.
    spots: RefCell<Vec<Spot>>,
    /// The first of the rows that move which is showing.
    first: Cell<usize>,
}

/// What the words of a book on the shelf are, by how far into it you are.
fn place(v: &Volume) -> &'static str {
    match v.page {
        _ if v.is_page() => "Kept from the web",
        0 => "How it begins",
        p if p + 2 >= v.pages => "The last page",
        _ => "Where you stopped",
    }
}

impl Home {
    pub fn new(visits: u64) -> Home {
        let (date, now) = (Date::today(), Instant::now());
        Home {
            sel: 0,
            date,
            leaves: date.leaves(),
            turned: 0,
            found: prefs::found(&date.stamp()),
            kept: lines::load(),
            recalled: 0,
            inked: now,
            confirm: false,
            visits,
            stirred: now,
            glanced: None,
            pointer: None,
            cat: Cat::new(),
            sky: Sky::new(),
            errand: None,
            seeking: None,
            come: None,
            spots: RefCell::new(Vec::new()),
            first: Cell::new(0),
        }
    }

    /// Someone has come back to the door.
    pub fn arrive(&mut self) {
        self.stirred = Instant::now();
        self.inked = Instant::now();
        self.pointer = None;
        self.sky.arrive();
        self.recall();
        // It may have become another day since.
        let date = Date::today();
        if date != self.date {
            (self.leaves, self.turned, self.date) = (date.leaves(), 0, date);
            self.found.clear();
        }
    }

    pub fn date(&self) -> Date {
        self.date
    }

    /// How many rows come before the books.
    fn lead(&self) -> usize {
        usize::from(!self.leaves.is_empty())
    }

    pub fn rows(&self, shelf: &Shelf) -> usize {
        self.lead() + shelf.volumes.len() + usize::from(!self.kept.is_empty())
    }

    fn row(&self, i: usize, shelf: &Shelf) -> Option<Row> {
        match i.checked_sub(self.lead()) {
            None => Some(Row::Today),
            Some(b) if b < shelf.volumes.len() => Some(Row::Book(b)),
            Some(b) => (b == shelf.volumes.len() && !self.kept.is_empty()).then_some(Row::Kept),
        }
    }

    /// What is chosen.
    pub fn chosen(&self, shelf: &Shelf) -> Option<Row> {
        self.row(self.sel, shelf)
    }

    /// Chooses a book by its place on the shelf.
    pub fn choose(&mut self, book: usize) {
        self.sel = self.lead() + book;
    }

    /// The leaf that is up, of those for today.
    pub fn leaf(&self) -> Option<&Leaf> {
        self.leaves.get(self.turned)
    }

    /// A leaf from this book need not be a riddle for the rest of the day.
    pub fn find(&mut self, book: u32) {
        if self.leaves.iter().any(|l| l.book == book) && !self.found.contains(&book) {
            self.found.push(book);
            prefs::find(&self.date.stamp(), &self.found);
        }
    }

    /// The kept line that is up.
    pub fn line(&self) -> Option<&Kept> {
        self.kept.get(self.recalled)
    }

    /// Brings a kept line to mind, one that was not there just now.
    fn recall(&mut self) {
        if self.kept.len() > 1 {
            let on = Dice::new().roll(1, self.kept.len() as i32 - 1) as usize;
            self.recalled = (self.recalled + on) % self.kept.len();
        }
    }

    /// Strokes the cat. It remembers everything you have kept, and when
    /// it is pleased it brings some of it back.
    pub fn stroke(&mut self, shelf: &Shelf) {
        self.cat.stroke();
        if self.free() && !self.kept.is_empty() {
            self.recall();
            self.sel = self.rows(shelf) - 1;
        }
    }

    /// Lets go of the kept line that is up.
    pub fn let_go(&mut self, shelf: &Shelf) {
        if let Some(gone) = self.kept.get(self.recalled).cloned() {
            self.kept = lines::change(|all| all.retain(|k| *k != gone));
            self.recalled = self.recalled.min(self.kept.len().saturating_sub(1));
            self.sel = self.sel.min(self.rows(shelf).saturating_sub(1));
        }
    }

    /// Turns to another leaf written on the same day, or another of the
    /// lines kept.
    pub fn turn(&mut self, row: Row, forward: bool) {
        let (at, n) = match row {
            Row::Today => (&mut self.turned, self.leaves.len()),
            Row::Kept => (&mut self.recalled, self.kept.len()),
            Row::Book(_) => return,
        };
        if n > 1 {
            *at = (*at + if forward { 1 } else { n - 1 }) % n;
        }
    }

    /// True while the words are still coming up. A key brings up the
    /// rest of them at once.
    pub fn inking(&self) -> bool {
        self.stirred <= self.inked && self.inked.elapsed().as_secs_f32() < INKING + WORD
    }

    fn asleep(&self) -> bool {
        night() || self.stirred.elapsed() > NAP
    }

    /// True when nothing is being asked or waited for, and the shelf is
    /// there to be chosen from.
    pub fn free(&self) -> bool {
        !self.confirm && self.seeking.is_none()
    }

    /// What the mouse is over.
    pub fn touch(&self, col: i32, row: i32) -> Option<Touch> {
        touch(&self.spots.borrow(), col, row)
    }

    /// Lets a moment pass: leaves fall, and the cat goes to see about them.
    pub fn tick(&mut self, w: u16, h: u16) {
        let Some(f) = Frame::of(w as i32, h as i32, 0).filter(|f| f.sky) else { return };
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

    /// What a row has to say for itself, and what the words are.
    fn speaks(&self, row: Option<Row>, shelf: &Shelf, room: usize) -> (String, String) {
        match row {
            Some(Row::Today) => {
                let Some(leaf) = self.leaf() else { return Default::default() };
                let known = self.found.contains(&leaf.book);
                (leaf.words.to_string(), if known { leaf.told() } else { leaf.riddle(room) })
            }
            Some(Row::Book(i)) => {
                let v = &shelf.volumes[i];
                (v.words.clone(), if v.words.is_empty() { String::new() } else { place(v).to_string() })
            }
            Some(Row::Kept) => self.line().map_or(Default::default(), |k| (k.words.clone(), k.told(room.saturating_sub(16)))),
            None => Default::default(),
        }
    }

    /// Sets the words of whatever is chosen under the rule, and says
    /// below them what they are. When the door has just opened they come
    /// up one after another, as if the ink were still going on.
    fn say(&self, buf: &mut Buffer, f: &Frame, row: Option<Row>, shelf: &Shelf, spots: &mut Vec<Spot>) {
        let p = pal();
        let on = |fg: Rgb| Style::new().fg(col(fg)).bg(col(p.paper));
        let edge = if f.cw >= 56 { 4 } else { 0 };
        let measure = (f.cw - 2 - 2 * edge).min(SAID);
        let (words, label) = self.speaks(row, shelf, measure as usize);
        let lines = set(&words, measure as usize, f.most as usize);
        let x0 = f.tx + edge;
        let n: usize = lines.iter().map(|l| l.split(' ').count()).sum();
        let since = self.inked.elapsed().as_secs_f32();
        let wet = self.inking();
        let mut k = 0;
        for (i, l) in lines.iter().enumerate() {
            // An opening quote hangs outside the edge of the words.
            let hung = i32::from(i == 0 && edge > 0 && l.starts_with(['“', '‘', '"', '…']));
            let mut x = x0 - hung;
            for w in l.split(' ') {
                let due = INKING * k as f32 / n.max(1) as f32;
                let ink = if wet { blend(p.paper, p.ink, (since - due) / WORD) } else { p.ink };
                x = put(buf, x, f.said + i as i32, w, on(ink)) + 1;
                k += 1;
            }
        }
        if words.is_empty() {
            return;
        }
        // Words that leave room below them are signed a row further down.
        let short = i32::from(f.label == f.said + f.most && (lines.len() as i32) < f.most);
        let y = f.label - f.most + lines.len() as i32 + short;
        let end = put(buf, x0, y, &truncate(&label, measure as usize), on(p.rubric));
        let (at, of) = match row {
            Some(Row::Today) => (self.turned, self.leaves.len()),
            Some(Row::Kept) => (self.recalled, self.kept.len()),
            _ => return,
        };
        let last = f.tx + f.cw - 2 - edge;
        let count = format!("{} of {of}", at + 1);
        let turn = width(&count) as i32 + 6;
        if of > 1 && end + 2 + turn <= last {
            let x = last - turn;
            put(buf, x, y, "←", on(p.dim));
            put(buf, x + 3, y, &count, on(p.faint));
            put(buf, last - 1, y, "→", on(p.dim));
            spots.push(Spot { x: x - 1, y, w: 3, h: 1, what: Touch::Key(KeyCode::Left) });
            spots.push(Spot { x: last - 2, y, w: 3, h: 1, what: Touch::Key(KeyCode::Right) });
        }
    }

    pub fn draw(&self, buf: &mut Buffer, area: Rect, shelf: &Shelf, notice: Option<&str>, t: f32) {
        let (w, h) = (area.width as i32, area.height as i32);
        let p = pal();
        fill(buf, 0, 0, w, h, p.paper);
        let mut spots = self.spots.borrow_mut();
        spots.clear();
        let Some(f) = Frame::of(w, h, self.rows(shelf)) else { return };
        let Frame { cw, x0, y0, tx, right, line, top, step, .. } = f;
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
            let x = put(buf, tx, line - 1, "frond", name);
            put(buf, x + 3, line - 1, &count, on(p.paper, p.dim));
            let asleep = self.asleep();
            let at = self.cat.column(far);
            // While something is being looked for the cat looks about
            // for it too. Otherwise it looks at the mouse while it moves,
            // then at a leaf coming down, then along the shelf after you.
            let about = (at + 5 + [-12, 0, 12, 0][(t * 2.5) as usize % 4], y0 + 3);
            let look = (self.seeking.is_some() && !asleep)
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
            put(buf, tx, y0, "frond", name);
            put(buf, right - width(&count) as i32, y0, &count, on(p.paper, p.dim));
        }

        // Under the rule, the words of whatever is chosen.
        let chosen = self.chosen(shelf);
        if f.most > 0 {
            self.say(buf, &f, chosen, shelf, &mut spots);
        }

        // Then the list, in three columns, like a timetable: what, who,
        // how far.
        let page_w = 11;
        let author_w = ((cw - page_w) * 2 / 5).min(26);
        let title_w = cw - page_w - author_w - 6;
        let ax = tx + title_w + 2;
        let rows = self.rows(shelf);
        let visible = (((h - 6 - top) / step) + 1).max(1) as usize;
        let shown = rows.min(visible);
        // Today's leaf stays where it is, and the shelf moves under it.
        let still = if shown > 1 { self.lead() } else { 0 };
        let window = (shown - still).max(1);
        // They move no further than it takes to show the one chosen, so
        // that nothing slips out from under the mouse.
        let first = match self.sel.checked_sub(still) {
            Some(at) => self.first.get().clamp((at + 1).saturating_sub(window), at),
            None => self.first.get(),
        };
        let first = first.min(rows.saturating_sub(still + window));
        self.first.set(first);
        let start = still + first;
        let more = on(p.paper, p.faint);
        if start + window < rows {
            put(buf, tx, top + shown as i32 * step - i32::from(step > 1), "· · ·", more);
        }
        if start > still {
            // Beside the first title that is showing, where there is no
            // row to spare above it.
            put(buf, x0 - 2, top + still as i32 * step, "↑", more);
        }
        for (k, i) in (0..still).chain(start..start + window).enumerate().filter(|&(_, i)| i < rows) {
            let y = top + k as i32 * step;
            let here = i == self.sel;
            let bg = if here { p.band } else { p.paper };
            if here {
                fill(buf, x0, y, cw, 1, p.band);
            }
            // A title is a link: one colour before you have read into the
            // book and another after, and underlined with the cursor on it.
            let (title, who, far, tone) = match self.row(i, shelf) {
                Some(Row::Book(b)) => {
                    let v = &shelf.volumes[b];
                    let far = if v.pages > 0 { format!("{} / {}", v.page + 1, v.pages) } else { String::new() };
                    (v.title.clone(), v.author.clone(), far, if v.page > 0 { p.seen } else { p.link })
                }
                Some(Row::Kept) => {
                    let n = self.kept.len();
                    let far = if n == 1 { "1 line".to_string() } else { format!("{n} lines") };
                    ("Lines you kept".to_string(), String::new(), far, p.rubric)
                }
                _ => {
                    let year = self.leaf().map_or(String::new(), |l| l.year.to_string());
                    ("Today’s leaf".to_string(), self.date.name(), year, p.rubric)
                }
            };
            let mut link = on(bg, tone);
            if here {
                link = link.add_modifier(Modifier::UNDERLINED);
            }
            let quiet = on(bg, if here { p.ink } else { p.dim });
            // In a window too narrow for all three, today's leaf goes
            // without its date.
            let roomy = matches!(self.row(i, shelf), Some(Row::Book(_))) || width(&title) as i32 <= title_w;
            put(buf, tx, y, &truncate(&title, if roomy { title_w } else { cw - page_w } as usize), link);
            if roomy {
                put(buf, ax, y, &truncate(&who, author_w as usize), quiet);
            }
            put(buf, right - width(&far) as i32, y, &far, quiet);
            spots.push(Spot { x: x0, y, w: cw, h: 1, what: Touch::Row(i) });
        }

        // The status line. `end` is where its words stop.
        rule(buf, x0, h - 4, cw);
        let mut end = tx;
        // How much of a title a question has room to name.
        let long = (cw - 28).clamp(10, 44) as usize;
        if self.confirm {
            if let Some(Row::Book(i)) = chosen {
                let v = &shelf.volumes[i];
                let q = format!("Remove {}? (y/n)", truncate(&v.title, long));
                end = put(buf, tx, h - 2, &q, on(p.paper, p.ink));
            } else if chosen == Some(Row::Kept) {
                end = put(buf, tx, h - 2, "Let go of this line? (y/n)", on(p.paper, p.ink));
            }
        } else if let Some(what) = self.seeking {
            let dots = [".", "..", "...", ""][(t * 3.0) as usize % 4];
            let what = match &self.come {
                Some(come) => format!("{what}. {come}"),
                None => format!("{what}{dots}"),
            };
            put(buf, tx, h - 2, &what, on(p.paper, p.ink));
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
            match chosen {
                Some(Row::Book(_)) => {}
                // Whose words they are is not said until you ask.
                Some(Row::Today) => {
                    hints.retain(|(k, _, _)| *k != "x");
                    let leaf = self.leaf().filter(|l| !self.found.contains(&l.book));
                    hints[0].1 = match leaf.map(|l| l.sort) {
                        Some(Sort::Novel) => "find out which",
                        Some(_) => "find out who",
                        None => "read on",
                    };
                }
                Some(Row::Kept) => {
                    hints[0].1 = "all of them";
                    hints[3].1 = "let go";
                }
                None => hints.retain(|(k, _, _)| !matches!(*k, "enter" | "x")),
            }
            // Set as loosely as will still leave the counter its corner,
            // with a word less when that is too much, and in a narrow
            // window as closely as it takes to fit at all.
            let span = |hints: &[(&str, &str, KeyCode)], gap: i32| {
                hints.iter().map(|(k, d, _)| (width(k) + width(d)) as i32 + 1 + gap).sum::<i32>() - gap
            };
            let mut gap = 4;
            for (room, open, plain, find, tight) in [
                (cw - 13, "", "surprise", "find a book", 3),
                (cw - 2, "", "surprise", "find", 2),
                (cw - 2, "open", "surprise", "find", 2),
            ] {
                if span(&hints, gap) <= room {
                    break;
                }
                gap = tight + 1;
                for (k, d, _) in hints.iter_mut() {
                    match *k {
                        "enter" if !open.is_empty() => *d = open,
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
        if let Some(v) = over.and_then(|t| match t {
            Touch::Row(i) => match self.row(i, shelf) {
                Some(Row::Book(b)) => shelf.volumes.get(b),
                _ => None,
            },
            _ => None,
        }) {
            let to = if v.is_page() { v.from.clone() } else { format!("https://www.gutenberg.org/ebooks/{}", v.id) };
            if width(&to) as i32 <= cw - 2 {
                put(buf, tx, h - 1, &to, on(p.paper, p.faint));
            }
        }
    }
}
