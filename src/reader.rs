use crate::book::{Book, Fig, St};
use crate::gfx::Gfx;
use crate::layout::{Laid, Role, lay_out};
use crate::paint::*;
use crate::paths;
use crate::pet;
use crate::prefs::Prefs;
use crate::shelf::Volume;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

/// The longest line that reads well, and the tallest page.
const MEASURE: i32 = 64;
const LINES: i32 = 44;
/// Two pages show side by side once each can have a line this long.
const FACING: i32 = 50;
/// How long the keys stay named along the bottom after a book is opened.
const HINT: Duration = Duration::from_secs(5);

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
    place: (u32, u32),
    base: PathBuf,
    /// The keys are named along the bottom until then.
    hint_until: Option<Instant>,
    /// True while this book's pictures are on their way.
    pub fetching: bool,
}

impl Reader {
    pub fn open(vol: &Volume, cols: u16, rows: u16, gfx: &Gfx, prefs: &Prefs) -> Result<Reader, String> {
        let file = paths::books().join(&vol.file);
        let book = Book::open(&file)?;
        let base = file.parent().map(Path::to_path_buf).unwrap_or_else(paths::books);
        let shape = Shape::of(cols, rows, gfx, prefs);
        let laid = lay_out(&book, shape.measure, shape.text_h, shape.loose, &fit_for(&base, shape.aspect));
        let mut r = Reader {
            id: vol.id,
            book,
            laid,
            laid_no: 0,
            page: 0,
            shape,
            mode: Mode::Read,
            place: (vol.block, vol.line),
            base,
            hint_until: Some(Instant::now() + HINT),
            fetching: false,
        };
        r.find_place();
        Ok(r)
    }

    /// Follows the screen, and the reader's wishes, whenever they change.
    pub fn resize(&mut self, cols: u16, rows: u16, gfx: &Gfx, prefs: &Prefs) {
        let shape = Shape::of(cols, rows, gfx, prefs);
        if shape == self.shape {
            return;
        }
        let old = std::mem::replace(&mut self.shape, shape);
        if (old.measure, old.text_h, old.loose, old.aspect) != (shape.measure, shape.text_h, shape.loose, shape.aspect) {
            self.laid = lay_out(&self.book, shape.measure, shape.text_h, shape.loose, &fit_for(&self.base, shape.aspect));
            self.laid_no = self.laid_no.wrapping_add(1);
        }
        self.find_place();
    }

    fn find_place(&mut self) {
        self.page = self.left_of(self.laid.page_of(self.place));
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

    /// Opens without naming the keys.
    pub fn quiet(&mut self) {
        self.hint_until = None;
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

    fn here(&self) -> (u32, u32) {
        let a = self.laid.pages[self.page].first();
        if a.0 == u32::MAX { (0, 0) } else { a }
    }

    pub fn key(&mut self, key: KeyEvent, prefs: &mut Prefs) -> Act {
        self.hint_until = None;
        let before = self.page;
        let act = self.turn(key, prefs);
        if self.page != before {
            self.place = self.here();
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

        let hints: &[(&str, &str)] = match self.mode {
            Mode::Read => {
                for (i, x0) in g.xs.iter().enumerate() {
                    self.draw_page(buf, &g, *x0, self.page + i);
                }
                if self.hint_left().is_none() {
                    &[]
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
