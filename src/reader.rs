use crate::book::{Book, Fig, St};
use crate::gfx::Gfx;
use crate::layout::{Laid, Role, lay_out};
use crate::paint::*;
use crate::paths;
use crate::shelf::Volume;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use std::path::{Component, Path, PathBuf};

pub struct Geom {
    pub tx: i32,
    pub ty: i32,
    pub measure: usize,
    pub text_h: usize,
    pub head_y: i32,
    pub folio_y: i32,
}

/// The whole screen is paper. The text is a column sixty characters wide
/// and thirty lines tall in the middle of it, so a page number always means
/// the same page. Only a small terminal makes the column smaller.
pub fn geom(cols: u16, rows: u16) -> Geom {
    let cols = cols as i32;
    let avail = (rows as i32 - 1).max(5);
    let measure = 60.min(cols - 4).max(16);
    let (text_h, ty, head_y, folio_y) = if avail >= 36 {
        let ty = (avail - 30) / 2;
        (30, ty, ty - 2, ty + 31)
    } else if avail >= 30 {
        (avail - 6, 3, 1, avail - 2)
    } else {
        (avail - 4, 2, 0, avail - 1)
    };
    Geom {
        tx: (cols - measure) / 2,
        ty,
        measure: measure as usize,
        text_h: text_h.max(3) as usize,
        head_y,
        folio_y,
    }
}

#[derive(PartialEq)]
enum Mode {
    Read,
    Contents { sel: usize },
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

pub struct Reader {
    pub id: u32,
    title: String,
    book: Book,
    laid: Laid,
    pub page: usize,
    measure: usize,
    text_h: usize,
    mode: Mode,
    place: (u32, u32),
    base: PathBuf,
    aspect: Option<f32>,
    /// True while this book's pictures are on their way.
    pub fetching: bool,
}

impl Reader {
    pub fn open(vol: &Volume, cols: u16, rows: u16, gfx: &Gfx) -> Result<Reader, String> {
        let file = paths::books().join(&vol.file);
        let book = Book::open(&file)?;
        let base = file.parent().map(Path::to_path_buf).unwrap_or_else(paths::books);
        let g = geom(cols, rows);
        let aspect = gfx.aspect();
        let laid = lay_out(&book, g.measure, g.text_h, &fit_for(&base, aspect));
        let place = (vol.block, vol.line);
        let page = laid.page_of(place);
        Ok(Reader {
            place,
            id: vol.id,
            title: vol.title.clone(),
            book,
            laid,
            page,
            measure: g.measure,
            text_h: g.text_h,
            mode: Mode::Read,
            base,
            aspect,
            fetching: false,
        })
    }

    pub fn resize(&mut self, cols: u16, rows: u16, gfx: &Gfx) {
        let g = geom(cols, rows);
        let aspect = gfx.aspect();
        if g.measure != self.measure || g.text_h != self.text_h || aspect != self.aspect {
            self.laid = lay_out(&self.book, g.measure, g.text_h, &fit_for(&self.base, aspect));
            self.page = self.laid.page_of(self.place);
            self.measure = g.measure;
            self.text_h = g.text_h;
            self.aspect = aspect;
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

    /// The pictures on the page being read, and where on the screen they go.
    pub fn images(&self, cols: u16, rows: u16) -> Vec<Shown> {
        if self.mode != Mode::Read {
            return Vec::new();
        }
        let g = geom(cols, rows);
        self.laid.pages[self.page]
            .images
            .iter()
            .filter_map(|p| {
                Some(Shown {
                    path: resolve(&self.base, &p.src)?,
                    x: (g.tx + p.x as i32).max(0) as u16,
                    y: (g.ty + p.y as i32).max(0) as u16,
                    cols: p.cols,
                    rows: p.rows,
                })
            })
            .collect()
    }

    /// Changes whenever the pictures on screen should.
    pub fn sig(&self) -> (u32, usize, usize, bool) {
        (self.id, self.page, self.pages(), self.mode == Mode::Read)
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

    pub fn key(&mut self, key: KeyEvent) -> Act {
        let before = self.page;
        let act = self.turn(key);
        if self.page != before {
            self.place = self.here();
        }
        act
    }

    pub fn pages(&self) -> usize {
        self.laid.pages.len()
    }

    fn chapter_here(&self) -> usize {
        self.laid.toc.iter().rposition(|t| t.page <= self.page).unwrap_or(0)
    }

    fn turn(&mut self, key: KeyEvent) -> Act {
        let last = self.pages().saturating_sub(1);
        match self.mode {
            Mode::Read => match key.code {
                KeyCode::Char(' ') | KeyCode::Right | KeyCode::Down | KeyCode::PageDown | KeyCode::Enter
                | KeyCode::Char('l') | KeyCode::Char('j') | KeyCode::Char('n') => {
                    if self.page < last {
                        self.page += 1;
                        return Act::Turned;
                    }
                }
                KeyCode::Char('b') | KeyCode::Left | KeyCode::Up | KeyCode::PageUp | KeyCode::Backspace
                | KeyCode::Char('h') | KeyCode::Char('k') | KeyCode::Char('p') => {
                    if self.page > 0 {
                        self.page -= 1;
                        return Act::Turned;
                    }
                }
                KeyCode::Home | KeyCode::Char('g') => {
                    self.page = 0;
                    return Act::Turned;
                }
                KeyCode::End | KeyCode::Char('G') => {
                    self.page = last;
                    return Act::Turned;
                }
                KeyCode::Char('c') | KeyCode::Char('t') => {
                    self.mode = Mode::Contents { sel: self.chapter_here() };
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
                            self.page = t.page.min(last);
                        }
                        self.mode = Mode::Read;
                        return Act::Turned;
                    }
                    _ => self.mode = Mode::Read,
                }
            }
        }
        Act::None
    }

    fn style(role: Role, st: St) -> Style {
        let fg = match role {
            Role::Chapter | Role::Ornament => RUBRIC,
            Role::Caption => DIM,
            _ => INK,
        };
        let mut s = Style::new().fg(col(fg)).bg(col(PAPER));
        if st.italic || role == Role::Section {
            s = s.add_modifier(Modifier::ITALIC);
        }
        if st.bold || matches!(role, Role::Title | Role::Chapter) {
            s = s.add_modifier(Modifier::BOLD);
        }
        s
    }

    pub fn draw(&self, buf: &mut Buffer, area: Rect) {
        let (w, h) = (area.width as i32, area.height as i32);
        let g = geom(area.width, area.height);
        fill(buf, 0, 0, w, h, PAPER);

        let dim = Style::new().fg(col(DIM)).bg(col(PAPER));
        let hints: &[(&str, &str)] = match self.mode {
            Mode::Read => {
                self.draw_page(buf, &g, dim);
                &[("space", "next"), ("b", "back"), ("c", "contents"), ("q", "close")]
            }
            Mode::Contents { sel } => {
                self.draw_contents(buf, &g, sel, dim);
                &[("↑↓", "move"), ("enter", "open"), ("esc", "cancel")]
            }
        };
        if self.fetching {
            let note = "Fetching pictures…";
            put(buf, w - width(note) as i32 - 2, h - 1, note, Style::new().fg(col(FAINT)).bg(col(PAPER)));
        }
        let total_w: i32 = hints.iter().map(|(k, d)| (width(k) + width(d) + 1) as i32).sum::<i32>()
            + 5 * (hints.len() as i32 - 1);
        let mut x = ((w - total_w) / 2).max(0);
        for (i, (k, d)) in hints.iter().enumerate() {
            if i > 0 {
                x += 5;
            }
            x = put(buf, x, h - 1, k, Style::new().fg(col(DIM)).bg(col(PAPER)));
            x = put(buf, x + 1, h - 1, d, Style::new().fg(col(FAINT)).bg(col(PAPER)));
        }
    }

    fn draw_page(&self, buf: &mut Buffer, g: &Geom, dim: Style) {
        let page = &self.laid.pages[self.page];
        if !page.opener && g.head_y < g.ty - 1 {
            let t = truncate(&self.title, g.measure);
            put_centered(buf, g.tx, g.measure as i32, g.head_y, &t, dim.add_modifier(Modifier::ITALIC));
        }
        for (i, line) in page.lines.iter().enumerate() {
            let Some(line) = line else { continue };
            let mut x = g.tx + line.x as i32;
            let y = g.ty + i as i32;
            for (t, st) in &line.segs {
                x = put(buf, x, y, t, Self::style(line.role, *st));
            }
        }
        if g.folio_y >= g.ty + g.text_h as i32 {
            put_centered(buf, g.tx, g.measure as i32, g.folio_y, &format!("{}", self.page + 1), dim);
        }
    }

    fn draw_contents(&self, buf: &mut Buffer, g: &Geom, sel: usize, dim: Style) {
        let toc = &self.laid.toc;
        let m = g.measure as i32;
        let ink = Style::new().fg(col(INK)).bg(col(PAPER));
        let rubric = Style::new().fg(col(RUBRIC)).bg(col(PAPER)).add_modifier(Modifier::BOLD);
        put_centered(buf, g.tx, m, g.ty, "C O N T E N T S", rubric);
        if toc.is_empty() {
            put_centered(buf, g.tx, m, g.ty + 3, "No chapters found.", dim.add_modifier(Modifier::ITALIC));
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
                put(buf, g.tx - 2, y, "›", rubric);
            }
            let x = put(buf, g.tx + indent as i32, y, &t, st);
            let end = g.tx + m - width(&num) as i32;
            let mut dx = x + 2;
            while dx < end - 1 {
                if (dx - g.tx) % 2 == 0 {
                    put(buf, dx, y, ".", dim);
                }
                dx += 1;
            }
            put(buf, end, y, &num, if here { st } else { dim });
        }
    }
}
