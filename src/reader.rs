use crate::book::{self, Book, Fig, Kind, St};
use crate::gfx::Gfx;
use crate::layout::{Laid, Role, lay_out};
use crate::paint::*;
use crate::paths;
use crate::pet;
use crate::prefs::Prefs;
use crate::shelf::Volume;
use crate::thread;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};
use unicode_width::UnicodeWidthChar;

/// The longest line that reads well, and the tallest page.
const MEASURE: i32 = 64;
const LINES: i32 = 44;
/// Two pages show side by side once each can have a line this long.
const FACING: i32 = 50;
/// How long the keys stay named along the bottom after a book is opened.
const HINT: Duration = Duration::from_secs(5);
/// How long something said along the bottom stays there.
const NOTE: Duration = Duration::from_secs(4);

pub struct Geom {
    /// The left edge of each page showing: one, or two side by side.
    pub xs: Vec<i32>,
    /// The left edge of one column in the middle of the screen, for the
    /// contents and the keys.
    pub mid: i32,
    pub ty: i32,
    pub measure: usize,
    pub text_h: usize,
    pub folio_y: Option<i32>,
}

/// The whole screen is paper, and the page is as large as the screen
/// allows: the size of the type belongs to the terminal, so making the
/// type bigger there makes a bigger page here. A wide screen shows two
/// pages side by side, like a book lying open. Only a very large screen
/// leaves the page smaller than itself.
pub fn geom(cols: u16, rows: u16, single: bool) -> Geom {
    let (cols, rows) = (cols as i32, rows as i32);
    // Above the text, a narrow margin. Below it a clear row, the page
    // number, a clear row, and the row the keys are named on.
    let (mut ty, below) = if rows >= 20 {
        (2, 4)
    } else if rows >= 10 {
        (1, 3)
    } else {
        (0, 1)
    };
    let mut text_h = (rows - ty - below).max(3);
    if text_h > LINES {
        ty += (text_h - LINES) / 2;
        text_h = LINES;
    }
    let folio_y = (below >= 3).then_some(ty + text_h + 1);

    let side = if cols >= 56 {
        4
    } else if cols >= 36 {
        2
    } else {
        1
    };
    // Lines end unevenly on the right, which already looks like margin
    // there, so an odd column left over goes to the left.
    let two = !single && rows >= 10 && cols >= 2 * FACING + 16;
    let (measure, xs) = if two {
        let measure = ((cols - 16) / 2).min(MEASURE);
        let spare = cols - 2 * measure;
        let gutter = (spare / 3).clamp(6, 12);
        let outer = (spare - gutter + 1) / 2;
        (measure, vec![outer, outer + measure + gutter])
    } else {
        let measure = (cols - 2 * side).clamp(16, MEASURE);
        (measure, vec![((cols - measure + 1) / 2).max(0)])
    };
    Geom {
        xs,
        mid: ((cols - measure) / 2).max(0),
        ty,
        measure: measure as usize,
        text_h: text_h as usize,
        folio_y,
    }
}

/// What the pages were last made for. When any of it changes the book is
/// laid out again.
#[derive(Clone, Copy, PartialEq)]
struct Shape {
    measure: usize,
    text_h: usize,
    two: bool,
    single: bool,
    loose: bool,
    aspect: Option<f32>,
}

impl Shape {
    fn of(cols: u16, rows: u16, gfx: &Gfx, prefs: &Prefs) -> Shape {
        let g = geom(cols, rows, prefs.single);
        Shape {
            measure: g.measure,
            text_h: g.text_h,
            two: g.xs.len() == 2,
            single: prefs.single,
            loose: prefs.loose,
            aspect: gfx.aspect(),
        }
    }
}

#[derive(PartialEq)]
enum Mode {
    Read,
    Contents { sel: usize },
    Keys,
    /// Pointing at a word on the page, to follow it or to keep the
    /// sentence it is in.
    Point { at: usize },
}

/// A word on the pages showing that is worth following: the page and row
/// it is on, the columns it takes, and the letters of its block before it.
struct Word {
    page: usize,
    row: usize,
    x: usize,
    w: usize,
    text: String,
    block: u32,
    before: usize,
}

/// A picture and the cells on the screen it should fill.
pub struct Shown {
    pub path: PathBuf,
    pub x: u16,
    pub y: u16,
    pub cols: usize,
    pub rows: usize,
}

/// A picture's file, kept strictly inside the book's own folder.
fn resolve(base: &Path, src: &str) -> Option<PathBuf> {
    let src = src.split(['?', '#']).next()?.replace("%20", " ");
    let rel = Path::new(&src);
    if src.is_empty() || rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        return None;
    }
    Some(base.join(rel))
}

/// How big a picture is on the page. A picture six hundred pixels wide
/// fills the column; smaller ones stay in proportion, as the book meant.
pub fn fit_for<'a>(base: &'a Path, aspect: Option<f32>) -> impl Fn(&Fig, usize, usize) -> Option<(usize, usize)> + 'a {
    move |f, max_cols, max_rows| {
        let aspect = aspect?;
        let path = resolve(base, &f.src)?;
        if !path.is_file() {
            return None;
        }
        // The size the book asks for, with the file filling in what it leaves out.
        let (w, h) = if f.w > 0 && f.h > 0 {
            (f.w, f.h)
        } else {
            let (fw, fh) = image::image_dimensions(&path).ok()?;
            if fw == 0 || fh == 0 {
                return None;
            }
            match (f.w, f.h) {
                (w, 0) if w > 0 => (w, (w as u64 * fh as u64 / fw as u64) as u32),
                (0, h) if h > 0 => ((h as u64 * fw as u64 / fh as u64) as u32, h),
                _ => (fw, fh),
            }
        };
        if w < 48 || h < 48 {
            return None;
        }
        let (w, h) = (w as f32, h as f32);
        let mut cols = (max_cols as f32 * (w / 600.0)).round().clamp(6.0, max_cols as f32);
        let mut rows = (cols * (h / w) * aspect).round().max(2.0);
        if rows > max_rows as f32 {
            rows = max_rows as f32;
            cols = (rows * (w / h) / aspect).round().clamp(4.0, max_cols as f32);
        }
        Some((cols as usize, rows as usize))
    }
}

pub enum Act {
    None,
    Turned,
    Close,
    /// A word to be followed out of the book, and the sentence it is in.
    Follow(String, String),
    /// A sentence to be kept, and the block it stands in.
    Keep(String, u32),
}

/// Where to begin pointing.
enum From {
    Top,
    End,
    /// The words come here for, or the word last pointed at, when either
    /// is on the page.
    Last,
}

/// Changes whenever the pictures on screen should.
pub type Sig = (u32, usize, usize, bool, u32, bool);

pub struct Reader {
    pub id: u32,
    book: Book,
    laid: Laid,
    /// Counts the times the book has been laid out.
    laid_no: u32,
    /// The page being read: the left-hand one when two are showing.
    pub page: usize,
    shape: Shape,
    mode: Mode,
    /// A block, and how many of its letters come before the place.
    place: (u32, u32),
    base: PathBuf,
    /// The keys are named along the bottom until then.
    hint_until: Option<Instant>,
    /// True while this book's pictures are on their way.
    pub fetching: bool,
    /// Words that were come here for: the block they stand in, which of
    /// its letters they are, and the words.
    sought: Option<(u32, usize, usize, String)>,
    /// Where those fall on the pages: page, row, and columns from and to.
    marks: Vec<(usize, usize, usize, usize)>,
    /// The words that can be pointed at, while one is.
    words: Vec<Word>,
    /// The word last pointed at: its block, and the letters before it.
    pointed: Option<(u32, usize)>,
    /// Whose the words come here for are, said at the head of the page
    /// until it is turned.
    signed: Option<String>,
    /// Come only to see certain words. The place kept in the book is not
    /// moved by that, unless the reader goes on from here.
    pub visiting: bool,
    /// How many times the page has been turned.
    pub turns: usize,
    note: Option<(String, Instant)>,
    /// What is being waited for, said along the bottom.
    pub asking: Option<String>,
}

impl Reader {
    pub fn open(vol: &Volume, cols: u16, rows: u16, gfx: &Gfx, prefs: &Prefs) -> Result<Reader, String> {
        let file = paths::books().join(&vol.file);
        let book = Book::open(&file)?;
        let base = file.parent().map(Path::to_path_buf).unwrap_or_else(paths::books);
        let shape = Shape::of(cols, rows, gfx, prefs);
        let laid = lay_out(&book, shape.measure, shape.text_h, shape.loose, &fit_for(&base, shape.aspect), None);
        let mut r = Reader {
            id: vol.id,
            book,
            laid,
            laid_no: 0,
            page: 0,
            shape,
            mode: Mode::Read,
            place: (vol.block, vol.at.unwrap_or(0)),
            base,
            hint_until: Some(Instant::now() + HINT),
            fetching: false,
            sought: None,
            marks: Vec::new(),
            words: Vec::new(),
            pointed: None,
            signed: None,
            visiting: false,
            turns: 0,
            note: None,
            asking: None,
        };
        if vol.at.is_none() {
            // From before places were kept by their letters.
            let lines = r.lines_of(vol.block);
            r.place.1 = lines.iter().take_while(|l| l.0 <= vol.line).last().map_or(0, |l| l.1);
        }
        r.find_place();
        Ok(r)
    }

    /// Follows the screen, and the reader's wishes, whenever they change.
    pub fn resize(&mut self, cols: u16, rows: u16, gfx: &Gfx, prefs: &Prefs) {
        let shape = Shape::of(cols, rows, gfx, prefs);
        if shape == self.shape {
            return;
        }
        self.stop_pointing();
        let old = std::mem::replace(&mut self.shape, shape);
        if (old.measure, old.text_h, old.loose, old.aspect) != (shape.measure, shape.text_h, shape.loose, shape.aspect) {
            self.lay(None);
        }
        if !self.gather() {
            self.find_place();
        }
    }

    /// Makes the pages, one of them beginning with a certain line if need
    /// be.
    fn lay(&mut self, fresh: Option<(u32, u32)>) {
        let s = self.shape;
        self.laid = lay_out(&self.book, s.measure, s.text_h, s.loose, &fit_for(&self.base, s.aspect), fresh);
        self.laid_no = self.laid_no.wrapping_add(1);
    }

    /// The lines of a block as they are set, each with the letters that
    /// come before it.
    fn lines_of(&self, block: u32) -> Vec<(u32, u32)> {
        let mut before = 0;
        let lines = self.laid.pages.iter().flat_map(|p| p.lines.iter().flatten()).filter(|l| l.block == block);
        lines
            .map(|l| {
                let at = before;
                before += l.segs.iter().map(|(t, _)| book::letters(t) as u32).sum::<u32>();
                (l.idx, at)
            })
            .collect()
    }

    fn find_place(&mut self) {
        let (block, at) = self.place;
        let line = self.lines_of(block).iter().rev().find(|(_, before)| *before <= at).map_or(0, |l| l.0);
        self.page = self.left_of(self.laid.page_of((block, line)));
    }

    /// Turns to the words come here for, and sees that all of them can be
    /// read at once. When they would run on over the page, the page is
    /// made to begin where they do, or where their paragraph does.
    fn gather(&mut self) -> bool {
        self.mark();
        let Some(&(page, row, ..)) = self.marks.first() else { return false };
        self.page = self.left_of(page);
        let shown = self.page..self.page + self.step();
        if self.marks.iter().all(|m| shown.contains(&m.0)) {
            return true;
        }
        let Some((block, line)) = self.laid.pages[page].lines[row].as_ref().map(|l| (l.block, l.idx)) else { return true };
        let whole = line as usize + self.marks.len() < self.shape.text_h.saturating_sub(3);
        let headed = |b: u32| b > 0 && matches!(self.book.blocks[b as usize - 1].kind, Kind::Heading(_));
        self.lay(Some(match whole {
            true if headed(block) => (block - 1, 0),
            true => (block, 0),
            false => (block, line),
        }));
        self.mark();
        let cut = |r: &Reader| {
            let from = r.marks.first().map_or(0, |m| r.left_of(m.0));
            !r.marks.iter().all(|m| (from..from + r.step()).contains(&m.0))
        };
        // The paragraph and its heading took more room than it seemed.
        if whole && cut(self) {
            self.lay(Some((block, line)));
            self.mark();
        }
        // With two pages side by side, a passage longer than one of them
        // has to begin on the left.
        if let Some(m) = self.marks.first() {
            self.page = if cut(self) { m.0 } else { self.left_of(m.0) };
        }
        true
    }

    /// Takes the place of a copy of the same book, opened before its
    /// pictures came.
    pub fn take_over(&mut self, old: &mut Reader) {
        old.stop_pointing();
        (self.visiting, self.turns, self.pointed) = (old.visiting, old.turns, old.pointed);
        (self.signed, self.note, self.asking, self.hint_until) = (old.signed.take(), old.note.take(), old.asking.take(), None);
        let sought = old.sought.take();
        let found = sought.is_some_and(|(block, .., words)| self.seek(&words, Some(block)));
        self.place = old.place;
        if !found {
            self.find_place();
        }
    }

    /// Says at the head of the page whose the words come here for are.
    pub fn sign(&mut self, who: String) {
        self.signed = Some(who);
    }

    /// Goes to the page where certain words stand, and marks them there
    /// until it is turned. Editions differ in their commas, so only the
    /// letters have to agree. Words that are said more than once are
    /// looked for first in the block they are known to stand in.
    pub fn seek(&mut self, words: &str, near: Option<u32>) -> bool {
        let want: Vec<char> = book::bare(words).chars().collect();
        if want.is_empty() {
            return false;
        }
        let blocks: Vec<String> = self.book.blocks.iter().map(|b| book::bare(&b.text())).collect();
        // All of it, or failing that however much of the beginning is
        // enough to be sure.
        let found = [want.len(), 80, 40].into_iter().filter(|n| *n <= want.len()).find_map(|n| {
            let part: String = want[..n].iter().collect();
            let known = near.map(|i| i as usize).and_then(|i| blocks.get(i).map(|b| (i, b)));
            known
                .into_iter()
                .chain(blocks.iter().enumerate())
                .find_map(|(i, b)| b.find(&part).map(|at| (i, b[..at].chars().count(), n)))
        });
        let Some((i, from, n)) = found else { return false };
        self.sought = Some((i as u32, from, from + n, words.to_string()));
        if !self.gather() {
            self.sought = None;
            return false;
        }
        self.place = self.here();
        true
    }

    /// Finds the words sought among the lines as they are set now.
    fn mark(&mut self) {
        self.marks.clear();
        let Some((block, from, to, _)) = self.sought else { return };
        let mut at = 0;
        for (n, page) in self.laid.pages.iter().enumerate() {
            for (row, line) in page.lines.iter().enumerate() {
                let Some(line) = line.as_ref().filter(|l| l.block == block) else { continue };
                let mut x = line.x;
                let mut span: Option<(usize, usize)> = None;
                for ch in line.segs.iter().flat_map(|(t, _)| t.chars()) {
                    let mut b = [0u8; 4];
                    let s: &str = ch.encode_utf8(&mut b);
                    let (wide, letters) = (width(s), book::letters(s));
                    // A stop or a closing quote goes with the words before
                    // it, and an opening one with the words after.
                    let inside = match ch {
                        _ if letters > 0 => at >= from && at < to,
                        '“' | '‘' | '(' => at >= from && at < to,
                        c if c.is_whitespace() => at > from && at < to,
                        _ => at > from && at <= to && span.is_some(),
                    };
                    if inside {
                        span = Some((span.map_or(x, |s| s.0), x + wide));
                    }
                    at += letters;
                    x += wide;
                }
                if let Some((a, b)) = span {
                    self.marks.push((n, row, a, b));
                }
            }
        }
    }

    /// The words at the top of the page being read, from the first
    /// sentence to begin on it, or the ones come here for. Verse keeps
    /// its lines. A page of pictures or a title page has none.
    pub fn words(&self) -> String {
        if let Some((.., words)) = &self.sought {
            return book::short(words);
        }
        if self.page == 0 {
            return self.book.opening();
        }
        let mut said = String::new();
        let mut last: Option<u32> = None;
        let mut broken = false;
        let pages = self.laid.pages.iter().skip(self.page).take(self.step() + 1);
        for line in pages.flat_map(|p| p.lines.iter().flatten()) {
            if !matches!(line.role, Role::Body | Role::Mono) || line.segs.is_empty() {
                continue;
            }
            let block = &self.book.blocks[line.block as usize];
            let verse = matches!(block.kind, Kind::Lines | Kind::Pre);
            if last.is_none() {
                broken = line.idx > 0 && !verse;
            } else if verse {
                said.push('\n');
            } else if !said.ends_with(['-', '—', '–', '/']) || last != Some(line.block) {
                said.push(' ');
            }
            said.extend(line.segs.iter().map(|(t, _)| t.as_str()));
            last = Some(line.block);
            if said.chars().count() > 900 {
                break;
            }
        }
        if broken {
            // The page began in the middle of a sentence, so begin at the
            // next one, unless that is a long way off.
            let ends = |i: usize, c: char| {
                let rest = said[i + c.len_utf8()..].trim_start_matches(['”', '’', '"', ')']);
                matches!(c, '.' | '!' | '?') && rest.starts_with(' ') && rest.trim_start().starts_with(|c: char| !c.is_lowercase())
            };
            let cut = said.char_indices().take(320).find(|&(i, c)| ends(i, c)).map(|(i, c)| i + c.len_utf8());
            said = match cut {
                Some(i) => said[i..].trim_start_matches(['”', '’', '"', ')']).trim_start().to_string(),
                None => format!("…{said}"),
            };
        }
        book::short(&said)
    }

    /// With two pages showing, the left-hand page of the pair a page is in.
    fn left_of(&self, page: usize) -> usize {
        if self.shape.two { page & !1 } else { page }
    }

    /// How many pages turn at once.
    fn step(&self) -> usize {
        if self.shape.two { 2 } else { 1 }
    }

    /// How much longer the keys are named along the bottom, if they are.
    pub fn hint_left(&self) -> Option<Duration> {
        self.hint_until
            .and_then(|t| t.checked_duration_since(Instant::now()))
            .filter(|d| !d.is_zero())
    }

    /// How long until what is said along the bottom changes by itself.
    pub fn stir(&self) -> Option<Duration> {
        let note = self.note.as_ref().and_then(|(_, at)| NOTE.checked_sub(at.elapsed()));
        match (self.hint_left(), note) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    pub fn say(&mut self, s: &str) {
        self.note = Some((s.to_string(), Instant::now()));
    }

    /// Starts pointing at a word on the pages showing.
    fn point(&mut self, from: From) {
        self.words.clear();
        let shown = self.page..self.page + self.step();
        let blocks: HashSet<u32> = self.laid.pages[self.page..].iter().take(self.step()).flat_map(|p| p.lines.iter().flatten().map(|l| l.block)).collect();
        let mut before: HashMap<u32, usize> = HashMap::new();
        // The small figure of a footnote is no part of the word it hangs on.
        let raised = |c: char| matches!(c, '⁰'..='⁹' | '¹' | '²' | '³');
        for (n, page) in self.laid.pages.iter().enumerate().take(shown.end) {
            for (row, line) in page.lines.iter().enumerate() {
                let Some(line) = line.as_ref().filter(|l| blocks.contains(&l.block)) else { continue };
                let count = before.entry(line.block).or_default();
                let speaks = shown.contains(&n) && matches!(line.role, Role::Body | Role::Mono);
                let mut x = line.x;
                let mut word: Option<Word> = None;
                let text: String = line.segs.iter().map(|(t, _)| t.as_str()).collect();
                for ch in text.chars().chain([' ']) {
                    if ch.is_alphanumeric() && !raised(ch) || (matches!(ch, '’' | '\'') && word.is_some()) {
                        let w = word.get_or_insert_with(|| Word {
                            page: n,
                            row,
                            x,
                            w: 0,
                            text: String::new(),
                            block: line.block,
                            before: *count,
                        });
                        w.text.push(ch);
                        w.w = x + ch.width().unwrap_or(0) - w.x;
                    } else if let Some(mut w) = word.take() {
                        let bare = w.text.trim_end_matches(['’', '\'']).chars().count();
                        w.w -= w.text.chars().count() - bare;
                        w.text = w.text.chars().take(bare).collect();
                        if speaks && thread::worth(&w.text) {
                            self.words.push(w);
                        }
                    }
                    x += ch.width().unwrap_or(0);
                    *count += book::letters(ch.encode_utf8(&mut [0; 4]));
                }
            }
        }
        if self.words.is_empty() {
            self.stop_pointing();
            return self.say("There is no word to follow on this page.");
        }
        let long = |w: &&Word| w.text.chars().count() >= 6;
        let first = |words: &[Word]| words.iter().position(|w| long(&w)).unwrap_or(0);
        let at = match from {
            From::Top => 0,
            From::End => self.words.len() - 1,
            From::Last => {
                let sought = self.sought.as_ref().and_then(|(block, from, to, _)| {
                    let inside = |w: &Word| w.block == *block && (*from..*to).contains(&w.before);
                    let a = self.words.iter().position(inside)?;
                    let n = self.words[a..].iter().take_while(|w| inside(w)).count();
                    Some(a + first(&self.words[a..a + n]))
                });
                let last = || self.pointed.and_then(|p| self.words.iter().position(|w| (w.block, w.before) == p));
                sought.or_else(last).unwrap_or_else(|| first(&self.words))
            }
        };
        self.mode = Mode::Point { at };
        self.hold();
    }

    /// True while a word is being pointed at, and the mouse may point too.
    pub fn pointing(&self) -> bool {
        matches!(self.mode, Mode::Point { .. })
    }

    /// The mouse, while a word is being pointed at: it points at the one
    /// under it, and a click follows that.
    pub fn mouse(&mut self, m: MouseEvent, cols: u16, rows: u16) -> Act {
        if !self.pointing() || !matches!(m.kind, MouseEventKind::Moved | MouseEventKind::Down(MouseButton::Left)) {
            return Act::None;
        }
        let g = geom(cols, rows, self.shape.single);
        let (col, row) = (m.column as i32, m.row as i32 - g.ty);
        let under = self.words.iter().position(|w| {
            let x = g.xs.get(w.page - self.page).map_or(i32::MAX, |x0| x0 + w.x as i32);
            w.row as i32 == row && col >= x && col - x < w.w as i32
        });
        let Some(at) = under else { return Act::None };
        self.mode = Mode::Point { at };
        self.hold();
        if m.kind == MouseEventKind::Moved { Act::None } else { self.take(at) }
    }

    /// The word pointed at, to be followed.
    fn take(&mut self, at: usize) -> Act {
        let word = self.words[at].text.clone();
        let here = self.sought.as_ref().map_or(String::new(), |s| s.3.clone());
        self.stop_pointing();
        Act::Follow(word, here)
    }

    fn stop_pointing(&mut self) {
        if matches!(self.mode, Mode::Point { .. }) {
            self.mode = Mode::Read;
            self.sought = None;
            self.marks.clear();
        }
        self.words.clear();
    }

    /// Marks the sentence that the word pointed at is in.
    fn hold(&mut self) {
        let Mode::Point { at } = self.mode else { return };
        let Some((block, before)) = self.words.get(at).map(|w| (w.block, w.before)) else { return };
        self.pointed = Some((block, before));
        let text = self.book.blocks[block as usize].said();
        let mut from = 0;
        for r in book::sentences(&text) {
            let to = from + book::letters(&text[r.clone()]);
            if before < to {
                self.sought = Some((block, from, to, text[r].trim().to_string()));
                break;
            }
            from = to;
        }
        self.mark();
    }

    /// Points at the next word that way, turning the page when there is
    /// none left on this one.
    fn next_word(&mut self, forward: bool) {
        let Mode::Point { at } = self.mode else { return };
        let to = if forward { Some(at + 1).filter(|&i| i < self.words.len()) } else { at.checked_sub(1) };
        if let Some(i) = to {
            self.mode = Mode::Point { at: i };
            return self.hold();
        }
        let step = self.step();
        let page = if forward { self.page + step } else { self.page.saturating_sub(step) };
        if page != self.page && page < self.pages() {
            self.page = page;
            self.point(if forward { From::Top } else { From::End });
        }
    }

    /// Points at the word nearest above or below, on the same page.
    fn near_word(&mut self, down: bool) {
        let Mode::Point { at } = self.mode else { return };
        let here = &self.words[at];
        let same = self.words.iter().enumerate().filter(|(_, w)| w.page == here.page);
        let that_way = same.filter(|(_, w)| if down { w.row > here.row } else { w.row < here.row });
        let middle = |w: &Word| 2 * w.x + w.w;
        let best = that_way.min_by_key(|(_, w)| (w.row.abs_diff(here.row), middle(w).abs_diff(middle(here))));
        if let Some((i, _)) = best {
            self.mode = Mode::Point { at: i };
            self.hold();
        }
    }

    /// The book has pictures, and they are not here.
    pub fn missing_pictures(&self) -> bool {
        self.book
            .blocks
            .iter()
            .filter_map(|b| b.fig.as_ref())
            .next()
            .is_some_and(|f| resolve(&self.base, &f.src).is_none_or(|p| !p.is_file()))
    }

    /// The pictures on the pages being read, and where on the screen they go.
    pub fn images(&self, cols: u16, rows: u16) -> Vec<Shown> {
        let mut out = Vec::new();
        if self.mode != Mode::Read {
            return out;
        }
        let g = geom(cols, rows, self.shape.single);
        for (i, x0) in g.xs.iter().enumerate() {
            let Some(page) = self.laid.pages.get(self.page + i) else { continue };
            for p in &page.images {
                let Some(path) = resolve(&self.base, &p.src) else { continue };
                out.push(Shown {
                    path,
                    x: (x0 + p.x as i32).max(0) as u16,
                    y: (g.ty + p.y as i32).max(0) as u16,
                    cols: p.cols,
                    rows: p.rows,
                });
            }
        }
        out
    }

    pub fn sig(&self) -> Sig {
        (self.id, self.page, self.pages(), self.mode == Mode::Read, self.laid_no, night())
    }

    /// Where the reader is in the book. It moves when a page is turned and
    /// at no other time, so laying the book out again never loses the place.
    pub fn anchor(&self) -> (u32, u32) {
        self.place
    }

    /// The same, by the line, as it falls in this window.
    pub fn line(&self) -> u32 {
        self.laid.pages[self.page].first().1
    }

    fn here(&self) -> (u32, u32) {
        let (block, line) = self.laid.pages[self.page].first();
        if block == u32::MAX {
            return (0, 0);
        }
        (block, self.lines_of(block).iter().find(|l| l.0 == line).map_or(0, |l| l.1))
    }

    pub fn key(&mut self, key: KeyEvent, prefs: &mut Prefs) -> Act {
        (self.hint_until, self.note) = (None, None);
        let before = self.page;
        let act = self.turn(key, prefs);
        if self.page != before {
            self.place = self.here();
            self.turns += 1;
            self.signed = None;
            // The words come here for are left behind with their page,
            // unless it is the pointing that turned it.
            if !matches!(self.mode, Mode::Point { .. }) {
                self.sought = None;
                self.marks.clear();
            }
        }
        act
    }

    pub fn pages(&self) -> usize {
        self.laid.pages.len()
    }

    fn chapter_here(&self) -> usize {
        let at = self.page + self.step() - 1;
        self.laid.toc.iter().rposition(|t| t.page <= at).unwrap_or(0)
    }

    fn turn(&mut self, key: KeyEvent, prefs: &mut Prefs) -> Act {
        let last = self.pages().saturating_sub(1);
        let step = self.step();
        match self.mode {
            Mode::Read => match key.code {
                KeyCode::Char(' ') | KeyCode::Right | KeyCode::Down | KeyCode::PageDown | KeyCode::Enter
                | KeyCode::Char('l') | KeyCode::Char('j') | KeyCode::Char('n') => {
                    if self.page + step <= last {
                        self.page += step;
                        return Act::Turned;
                    }
                }
                KeyCode::Char('b') | KeyCode::Left | KeyCode::Up | KeyCode::PageUp | KeyCode::Backspace
                | KeyCode::Char('h') | KeyCode::Char('k') | KeyCode::Char('p') => {
                    if self.page > 0 {
                        self.page = self.page.saturating_sub(step);
                        return Act::Turned;
                    }
                }
                KeyCode::Home | KeyCode::Char('g') => {
                    self.page = 0;
                    return Act::Turned;
                }
                KeyCode::End | KeyCode::Char('G') => {
                    self.page = self.left_of(last);
                    return Act::Turned;
                }
                KeyCode::Char('c') | KeyCode::Char('t') => {
                    self.mode = Mode::Contents { sel: self.chapter_here() };
                }
                KeyCode::Char('f') | KeyCode::Tab => self.point(From::Last),
                KeyCode::Char('?') => self.mode = Mode::Keys,
                // The three ways a reader may have the page. Each is kept
                // for next time, and the page is made again before it is
                // next drawn.
                KeyCode::Char('d') => {
                    prefs.night = !prefs.night;
                    set_night(prefs.night);
                    prefs.save();
                }
                KeyCode::Char('s') => {
                    prefs.loose = !prefs.loose;
                    prefs.save();
                }
                KeyCode::Char('v') => {
                    prefs.single = !prefs.single;
                    prefs.save();
                }
                KeyCode::Char('q') | KeyCode::Esc => return Act::Close,
                _ => {}
            },
            Mode::Contents { sel } => {
                let n = self.laid.toc.len();
                match key.code {
                    KeyCode::Down | KeyCode::Char('j') => {
                        if sel + 1 < n {
                            self.mode = Mode::Contents { sel: sel + 1 };
                        }
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        self.mode = Mode::Contents { sel: sel.saturating_sub(1) };
                    }
                    KeyCode::PageDown | KeyCode::Char(' ') => {
                        self.mode = Mode::Contents { sel: (sel + 10).min(n.saturating_sub(1)) };
                    }
                    KeyCode::PageUp => {
                        self.mode = Mode::Contents { sel: sel.saturating_sub(10) };
                    }
                    KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => {
                        if let Some(t) = self.laid.toc.get(sel) {
                            self.page = self.left_of(t.page.min(last));
                        }
                        self.mode = Mode::Read;
                        return Act::Turned;
                    }
                    _ => self.mode = Mode::Read,
                }
            }
            Mode::Keys => self.mode = Mode::Read,
            Mode::Point { at } => match key.code {
                KeyCode::Right | KeyCode::Tab => {
                    let before = self.page;
                    self.next_word(true);
                    return if self.page != before { Act::Turned } else { Act::None };
                }
                KeyCode::Left | KeyCode::BackTab => {
                    let before = self.page;
                    self.next_word(false);
                    return if self.page != before { Act::Turned } else { Act::None };
                }
                KeyCode::Down => self.near_word(true),
                KeyCode::Up => self.near_word(false),
                KeyCode::Enter => return self.take(at),
                KeyCode::Char('k') => {
                    if let Some((block, .., said)) = self.sought.clone() {
                        return Act::Keep(said, block);
                    }
                }
                _ => self.stop_pointing(),
            },
        }
        Act::None
    }

    fn style(role: Role, st: St) -> Style {
        let p = pal();
        let fg = match role {
            Role::Chapter | Role::Ornament => p.rubric,
            Role::Caption => p.dim,
            _ => p.ink,
        };
        let mut s = Style::new().fg(col(fg)).bg(col(p.paper));
        if st.italic || role == Role::Section {
            s = s.add_modifier(Modifier::ITALIC);
        }
        if st.bold || matches!(role, Role::Title | Role::Chapter) {
            s = s.add_modifier(Modifier::BOLD);
        }
        s
    }

    /// Nothing is on the screen but the book. The keys are named along the
    /// bottom for a moment when it opens, and then leave.
    pub fn draw(&self, buf: &mut Buffer, area: Rect) {
        let (w, h) = (area.width as i32, area.height as i32);
        let g = geom(area.width, area.height, self.shape.single);
        let p = pal();
        fill(buf, 0, 0, w, h, p.paper);

        let mut follow = String::new();
        if matches!(self.mode, Mode::Read | Mode::Point { .. }) {
            for (i, x0) in g.xs.iter().enumerate() {
                self.draw_page(buf, &g, *x0, self.page + i);
            }
        }
        if let Mode::Point { at } = self.mode
            && let Some(word) = self.words.get(at)
            && let Some(x0) = g.xs.get(word.page - self.page)
        {
            let on = Style::new().fg(col(p.paper)).bg(col(p.rubric)).add_modifier(Modifier::BOLD);
            put(buf, x0 + word.x as i32, g.ty + word.row as i32, &word.text, on);
            follow = format!("follow “{}”", word.text);
        }
        if let (Some(who), Mode::Read | Mode::Point { .. }, 1..) = (&self.signed, &self.mode, g.ty) {
            let on = self.marks.first().map_or(0, |m| m.0.saturating_sub(self.page));
            let x0 = g.xs.get(on).copied().unwrap_or(g.mid);
            let who = truncate(who, g.measure);
            put_centered(buf, x0, g.measure as i32, (g.ty - 2).max(0), &who, Style::new().fg(col(p.rubric)).bg(col(p.paper)));
        }
        let pointing = match w {
            74.. => [("enter", follow.as_str()), ("k", "keep the sentence"), ("esc", "done")],
            _ => [("enter", "follow"), ("k", "keep"), ("esc", "done")],
        };
        let hints: &[(&str, &str)] = match self.mode {
            Mode::Point { .. } => &pointing,
            Mode::Read => {
                if self.hint_left().is_none() {
                    &[]
                } else if w >= 80 {
                    &[("space", "next"), ("b", "back"), ("c", "contents"), ("f", "follow a word"), ("?", "keys"), ("q", "close")]
                } else if w >= 62 {
                    &[("space", "next"), ("b", "back"), ("c", "contents"), ("?", "keys"), ("q", "close")]
                } else {
                    &[("space", "next"), ("?", "keys")]
                }
            }
            Mode::Contents { sel } => {
                self.draw_contents(buf, &g, sel);
                &[("↑↓", "move"), ("enter", "open"), ("esc", "cancel")]
            }
            Mode::Keys => {
                self.draw_keys(buf, &g);
                &[]
            }
        };
        // Something said, or waited for, takes the place of the keys.
        let note = self.note.as_ref().filter(|(_, at)| at.elapsed() < NOTE).map(|(s, _)| s);
        if let Some(said) = self.asking.as_ref().or(note) {
            let said = truncate(said, (w - 2).max(1) as usize);
            put_centered(buf, 0, w, h - 1, &said, Style::new().fg(col(p.dim)).bg(col(p.paper)));
            return;
        }
        if self.fetching {
            let note = "Fetching pictures…";
            put(buf, w - width(note) as i32 - 2, h - 1, note, Style::new().fg(col(p.faint)).bg(col(p.paper)));
        }
        let total_w: i32 = hints.iter().map(|(k, d)| (width(k) + width(d) + 1) as i32).sum::<i32>()
            + 5 * (hints.len() as i32 - 1);
        let mut x = ((w - total_w) / 2).max(0);
        for (i, (k, d)) in hints.iter().enumerate() {
            if i > 0 {
                x += 5;
            }
            x = put(buf, x, h - 1, k, Style::new().fg(col(p.dim)).bg(col(p.paper)));
            x = put(buf, x + 1, h - 1, d, Style::new().fg(col(p.faint)).bg(col(p.paper)));
        }
    }

    fn draw_page(&self, buf: &mut Buffer, g: &Geom, x0: i32, n: usize) {
        let Some(page) = self.laid.pages.get(n) else { return };
        for (i, line) in page.lines.iter().enumerate() {
            let Some(line) = line else { continue };
            let mut x = x0 + line.x as i32;
            let y = g.ty + i as i32;
            for (t, st) in &line.segs {
                x = put(buf, x, y, t, Self::style(line.role, *st));
            }
        }
        let p = pal();
        for &(_, row, from, to) in self.marks.iter().filter(|m| m.0 == n) {
            let y = g.ty + row as i32;
            for x in x0 + from as i32..x0 + to as i32 {
                if let Some(cell) = u16::try_from(x).ok().and_then(|x| buf.cell_mut((x, y as u16))) {
                    cell.set_bg(col(p.band));
                }
            }
        }
        // Under the last words of the book, where a printer would set a
        // tailpiece, the shop cat is asleep.
        if n + 1 == self.laid.pages.len() && n > 0 {
            let used = page.lines.iter().rposition(Option::is_some).map_or(0, |i| i + 1);
            if g.text_h >= used + 8 && g.measure as i32 >= pet::W {
                let x = x0 + (g.measure as i32 - pet::W) / 2;
                pet::asleep(buf, x, g.ty + used as i32 + 3, p.faint, p.paper, p.paper);
            }
        }
        if let Some(y) = g.folio_y {
            let folio = Style::new().fg(col(p.dim)).bg(col(p.paper));
            put_centered(buf, x0, g.measure as i32, y, &format!("{}", n + 1), folio);
        }
    }

    fn draw_contents(&self, buf: &mut Buffer, g: &Geom, sel: usize) {
        let toc = &self.laid.toc;
        let p = pal();
        let m = g.measure as i32;
        let tx = g.mid;
        let dim = Style::new().fg(col(p.dim)).bg(col(p.paper));
        let ink = Style::new().fg(col(p.ink)).bg(col(p.paper));
        let rubric = Style::new().fg(col(p.rubric)).bg(col(p.paper)).add_modifier(Modifier::BOLD);
        put_centered(buf, tx, m, g.ty, "C O N T E N T S", rubric);
        if toc.is_empty() {
            put_centered(buf, tx, m, g.ty + 3, "No chapters found.", dim.add_modifier(Modifier::ITALIC));
            return;
        }
        let top = g.ty + 3;
        let rows = (g.text_h as i32 - 3).max(1) as usize;
        let start = sel.saturating_sub(rows / 2).min(toc.len().saturating_sub(rows));
        for (row, i) in (start..toc.len().min(start + rows)).enumerate() {
            let e = &toc[i];
            let y = top + row as i32;
            let indent = if e.level >= 3 { 3 } else { 0 };
            let num = format!("{}", e.page + 1);
            let room = g.measure.saturating_sub(indent + width(&num) + 5);
            let t = truncate(&e.title, room);
            let here = i == sel;
            let st = if here { ink.add_modifier(Modifier::BOLD) } else { ink };
            if here {
                put(buf, tx - 2, y, "›", rubric);
            }
            let x = put(buf, tx + indent as i32, y, &t, st);
            let end = tx + m - width(&num) as i32;
            let mut dx = x + 2;
            while dx < end - 1 {
                if (dx - tx) % 2 == 0 {
                    put(buf, dx, y, ".", dim);
                }
                dx += 1;
            }
            put(buf, end, y, &num, if here { st } else { dim });
        }
    }

    /// Everything the reader can be asked to do, on a page of its own.
    fn draw_keys(&self, buf: &mut Buffer, g: &Geom) {
        let p = pal();
        let m = g.measure as i32;
        let dim = Style::new().fg(col(p.dim)).bg(col(p.paper));
        let ink = Style::new().fg(col(p.ink)).bg(col(p.paper));
        let rubric = Style::new().fg(col(p.rubric)).bg(col(p.paper)).add_modifier(Modifier::BOLD);
        let keys: &[(&str, &str)] = &[
            ("space  →  ↓", "the next page"),
            ("b  ←  ↑", "the page before"),
            ("g  G", "the first page, the last"),
            ("c", "contents"),
            ("f  tab", "follow a word, or keep a line"),
            ("d", "day or night"),
            ("s", "paragraphs close or apart"),
            ("v", "one page or two"),
            ("q", "close the book"),
        ];
        let note = ["To make the type larger or smaller, zoom", "your terminal. The page follows."];
        let across = 16 + keys.iter().map(|(_, d)| width(d)).max().unwrap_or(0) as i32;
        let left = g.mid + ((m - across) / 2).max(0);
        let bottom = g.ty + g.text_h as i32;
        let mut y = g.ty;
        if g.text_h >= keys.len() + 3 {
            put_centered(buf, g.mid, m, y, "K E Y S", rubric);
            y += 3;
        }
        for (k, d) in keys {
            if y >= bottom {
                return;
            }
            put(buf, left, y, k, ink.add_modifier(Modifier::BOLD));
            put(buf, left + 16, y, d, ink);
            y += 1;
        }
        if y + 1 + note.len() as i32 <= bottom {
            for (i, line) in note.iter().enumerate() {
                put(buf, left, y + 2 + i as i32, line, dim.add_modifier(Modifier::ITALIC));
            }
        }
        if let Some(fy) = g.folio_y {
            let at = format!("page {} of {}", self.page + 1, self.pages());
            put_centered(buf, g.mid, m, fy, &at, dim);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::crossterm::event::KeyModifiers;

    /// A book of forty numbered paragraphs, open at its first page.
    fn book(name: &str) -> (Reader, Prefs) {
        let mut html = String::from("<h2>CHAPTER I</h2>");
        for i in 1..=40 {
            html += &format!("<p>Paragraph {i} tells of a lighthouse. “The lamp of number{i} burned,” said the keeper, and slept.</p>");
        }
        html += "<p>The last whale<sup>1</sup> of all.</p>";
        let path = std::env::temp_dir().join(format!("frond-{}-{name}.html", std::process::id()));
        std::fs::write(&path, html).unwrap();
        let file = path.to_string_lossy().into_owned();
        let vol: Volume = serde_json::from_value(serde_json::json!({"id": 1, "title": "", "author": "", "file": file})).unwrap();
        let prefs = Prefs { single: true, ..Prefs::default() };
        let r = Reader::open(&vol, 70, 24, &Gfx::none(), &prefs).unwrap();
        let _ = std::fs::remove_file(path);
        (r, prefs)
    }

    fn press(r: &mut Reader, prefs: &mut Prefs, code: KeyCode) -> Act {
        r.key(KeyEvent::new(code, KeyModifiers::NONE), prefs)
    }

    #[test]
    fn words_are_found_and_marked_and_then_left_behind() {
        let (mut r, mut prefs) = book("seek");
        assert!(r.seek("the lamp of NUMBER30 burned", None));
        assert!(r.page > 0);
        assert!(!r.marks.is_empty() && r.marks.iter().all(|m| m.0 == r.page));
        assert_eq!(r.words(), "the lamp of NUMBER30 burned");
        press(&mut r, &mut prefs, KeyCode::Char(' '));
        assert!(r.marks.is_empty());
        assert!(!r.seek("words that are nowhere in it at all", None));
    }

    #[test]
    fn a_place_is_the_same_place_in_any_window() {
        let (mut r, mut prefs) = book("place");
        for _ in 0..3 {
            press(&mut r, &mut prefs, KeyCode::Char(' '));
        }
        let (at, page) = (r.anchor(), r.page);
        for (cols, rows) in [(40, 12), (200, 60), (56, 20), (70, 24)] {
            r.resize(cols, rows, &Gfx::none(), &prefs);
            assert_eq!(r.anchor(), at);
        }
        assert_eq!(r.page, page);
    }

    #[test]
    fn a_place_kept_by_its_line_is_kept_as_it_was() {
        let prefs = Prefs { single: true, ..Prefs::default() };
        let path = std::env::temp_dir().join(format!("frond-{}-old2.html", std::process::id()));
        std::fs::write(&path, format!("<p>{}</p>", "The keeper lit the lamp and read. ".repeat(200))).unwrap();
        let file = path.to_string_lossy();
        let mut vol: Volume = serde_json::from_value(serde_json::json!({"id": 1, "title": "", "author": "", "file": file})).unwrap();
        (vol.block, vol.line) = (0, 47);
        let mut r = Reader::open(&vol, 80, 24, &Gfx::none(), &prefs).unwrap();
        let page = r.page;
        for (cols, rows) in [(100, 40), (120, 50), (80, 24)] {
            r.resize(cols, rows, &Gfx::none(), &prefs);
        }
        assert_eq!(r.page, page);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn what_was_come_for_is_never_cut_by_the_foot_of_the_page() {
        let (mut r, prefs) = book("cut");
        for i in 1..=40 {
            let words = format!("Paragraph {i} tells of a lighthouse. “The lamp of number{i} burned,” said the keeper, and slept.");
            for rows in 12..24 {
                r.resize(44, rows, &Gfx::none(), &prefs);
                assert!(r.seek(&words, None));
                assert!(r.marks.iter().all(|m| m.0 == r.page), "{i} in {rows} rows");
            }
        }
    }

    #[test]
    fn a_passage_longer_than_a_page_has_two_when_they_are_side_by_side() {
        let two = Prefs::default();
        let words = "The keeper lit the lamp and sat down to read by it. ".repeat(12);
        for ahead in 0..12 {
            let html = format!("{}<p>{words}</p><p>After.</p>", "<p>A line before.</p>".repeat(ahead));
            let path = std::env::temp_dir().join(format!("frond-{}-long{ahead}.html", std::process::id()));
            std::fs::write(&path, html).unwrap();
            let file = path.to_string_lossy();
            let vol: Volume = serde_json::from_value(serde_json::json!({"id": 1, "title": "", "author": "", "file": file})).unwrap();
            let mut r = Reader::open(&vol, 130, 14, &Gfx::none(), &two).unwrap();
            let _ = std::fs::remove_file(path);
            assert!(r.seek(&words, None));
            assert!(r.marks.len() > r.shape.text_h && r.marks.len() < 2 * r.shape.text_h, "{} rows", r.marks.len());
            assert!(r.marks.iter().all(|m| (r.page..r.page + 2).contains(&m.0)), "after {ahead} lines");
        }
    }

    #[test]
    fn a_few_words_are_found_where_they_were_kept() {
        let (mut r, _) = book("near");
        // Every paragraph says this, and only one of them is meant.
        assert!(r.seek("said the keeper", Some(20)));
        assert_eq!(r.sought.as_ref().map(|s| s.0), Some(20));
        assert!(r.seek("said the keeper", None));
        assert_eq!(r.sought.as_ref().map(|s| s.0), Some(1));
        assert!(r.seek("The lamp of number7 burned", Some(9000)));
    }

    #[test]
    fn a_page_speaks_from_its_first_whole_sentence() {
        let (mut r, mut prefs) = book("words");
        assert!(r.words().starts_with("Paragraph 1 tells"));
        for _ in 0..4 {
            press(&mut r, &mut prefs, KeyCode::Char(' '));
            assert!(r.words().starts_with(['P', '“']), "{}", r.words());
        }
    }

    #[test]
    fn a_word_can_be_followed_and_its_sentence_kept() {
        let (mut r, mut prefs) = book("point");
        press(&mut r, &mut prefs, KeyCode::Char('f'));
        press(&mut r, &mut prefs, KeyCode::Right);
        match press(&mut r, &mut prefs, KeyCode::Enter) {
            Act::Follow(word, here) => {
                assert!(thread::worth(&word));
                assert_eq!(here, "Paragraph 1 tells of a lighthouse.");
            }
            _ => panic!("nothing was followed"),
        }
        press(&mut r, &mut prefs, KeyCode::Char('f'));
        press(&mut r, &mut prefs, KeyCode::Down);
        match press(&mut r, &mut prefs, KeyCode::Char('k')) {
            Act::Keep(said, _) => assert!(said.ends_with('.') || said.ends_with('”'), "{said}"),
            _ => panic!("nothing was kept"),
        }
        // Keeping one does not stop the pointing, and leaving off does.
        assert!(r.pointing());
        press(&mut r, &mut prefs, KeyCode::Esc);
        assert!(!r.pointing() && r.marks.is_empty());
    }

    #[test]
    fn the_figure_of_a_footnote_is_not_part_of_the_word() {
        let (mut r, mut prefs) = book("raised");
        assert!(r.seek("The last whale", None));
        press(&mut r, &mut prefs, KeyCode::Char('f'));
        assert!(r.words.iter().any(|w| w.text == "whale"), "{:?}", r.words.iter().map(|w| &w.text).collect::<Vec<_>>());
    }

    #[test]
    fn pointing_past_the_last_word_turns_the_page() {
        let (mut r, mut prefs) = book("turn");
        press(&mut r, &mut prefs, KeyCode::Tab);
        for _ in 0..200 {
            press(&mut r, &mut prefs, KeyCode::Right);
        }
        let far = r.page;
        assert!(far > 1);
        for _ in 0..400 {
            press(&mut r, &mut prefs, KeyCode::Left);
        }
        assert_eq!(r.page, 0);
        press(&mut r, &mut prefs, KeyCode::Esc);
        assert!(matches!(r.mode, Mode::Read) && r.words.is_empty());
    }
}
