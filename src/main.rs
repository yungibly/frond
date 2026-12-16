mod book;
mod catalog;
mod catroom;
mod gfx;
mod home;
mod layout;
mod net;
mod paint;
mod paths;
mod prefs;
mod reader;
mod shelf;

use catalog::Catalog;
use catroom::{Busy, CatRoom};
use gfx::Gfx;
use home::Home;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use prefs::Prefs;
use ratatui::{DefaultTerminal, Frame};
use reader::{Act, Reader};
use shelf::{Shelf, Volume};
use std::io::{self, Write};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

#[derive(PartialEq)]
enum Room {
    Home,
    Catalog,
    Reader,
}

enum Done {
    Catalog(Result<(), String>),
    Book(u32, Result<String, String>),
    Pictures(u32, Result<String, String>),
}

struct App {
    room: Room,
    shelf: Shelf,
    home: Home,
    cat: CatRoom,
    catalog: Option<Catalog>,
    reader: Option<Reader>,
    tx: Sender<Done>,
    rx: Receiver<Done>,
    quit: bool,
    t0: Instant,
    voice: Option<(String, Instant)>,
    size: (u16, u16),
    gfx: Gfx,
    prefs: Prefs,
    /// What the pictures on screen were last drawn for.
    shown: Option<(reader::Sig, u16, u16)>,
    /// Work going on in the background.
    jobs: usize,
    /// Books whose pictures were already sent for this sitting.
    asked: Vec<u32>,
}

impl App {
    fn new(gfx: Gfx) -> App {
        let (tx, rx) = mpsc::channel();
        let prefs = Prefs::load();
        paint::set_night(prefs.night);
        App {
            room: Room::Home,
            shelf: Shelf::load(),
            home: Home::new(),
            cat: CatRoom::new(),
            catalog: None,
            reader: None,
            tx,
            rx,
            quit: false,
            t0: Instant::now(),
            voice: None,
            size: (80, 24),
            gfx,
            prefs,
            shown: None,
            jobs: 0,
            asked: Vec::new(),
        }
    }

    fn say(&mut self, s: &str) {
        self.voice = Some((s.to_string(), Instant::now()));
    }

    fn draw(&mut self, f: &mut Frame, t: f32) {
        let area = f.area();
        let buf = f.buffer_mut();
        match self.room {
            Room::Home => {
                let voice = self
                    .voice
                    .as_ref()
                    .filter(|(_, at)| at.elapsed() < Duration::from_secs(7))
                    .map(|(s, _)| s.as_str());
                self.home.draw(buf, area, &self.shelf, voice);
            }
            Room::Catalog => self.cat.draw(buf, area, self.catalog.as_ref(), &self.shelf, t),
            Room::Reader => {
                if let Some(r) = &self.reader {
                    r.draw(buf, area);
                }
            }
        }
    }

    fn sync_place(&mut self) {
        let Some(r) = &self.reader else { return };
        if let Some(i) = self.shelf.find(r.id) {
            let (block, line) = r.anchor();
            let v = &mut self.shelf.volumes[i];
            v.block = block;
            v.line = line;
            v.page = r.page;
            v.pages = r.pages();
            self.shelf.save();
        }
    }

    fn open(&mut self, idx: usize) {
        if idx >= self.shelf.volumes.len() {
            return;
        }
        let v = self.shelf.volumes.remove(idx);
        self.shelf.volumes.insert(0, v);
        self.home.sel = 0;
        match Reader::open(&self.shelf.volumes[0], self.size.0, self.size.1, &self.gfx, &self.prefs) {
            Ok(r) => {
                self.reader = Some(r);
                self.room = Room::Reader;
                self.sync_place();
                self.want_pictures();
            }
            Err(_) => {
                self.room = Room::Home;
                self.say("Couldn't open that book.");
            }
        }
    }

    /// A book that arrived without its pictures sends for them the first
    /// time it is opened on a terminal that can show them.
    fn want_pictures(&mut self) {
        let Some(r) = self.reader.as_mut() else { return };
        if !self.gfx.ok || self.asked.contains(&r.id) || !r.missing_pictures() {
            return;
        }
        let id = r.id;
        r.fetching = true;
        self.asked.push(id);
        self.jobs += 1;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Done::Pictures(id, catalog::fetch_archive(id)));
        });
    }

    fn got_pictures(&mut self, id: u32, res: Result<String, String>) {
        self.jobs = self.jobs.saturating_sub(1);
        self.shown = None;
        self.sync_place();
        if let (Ok(file), Some(i)) = (res, self.shelf.find(id)) {
            let old = std::mem::replace(&mut self.shelf.volumes[i].file, file);
            self.shelf.save();
            if !old.contains('/') && !old.contains("..") && old != self.shelf.volumes[i].file {
                let _ = std::fs::remove_file(paths::books().join(&old));
            }
            if self.reader.as_ref().is_some_and(|r| r.id == id) {
                if let Ok(mut r) = Reader::open(&self.shelf.volumes[i], self.size.0, self.size.1, &self.gfx, &self.prefs) {
                    r.quiet();
                    self.reader = Some(r);
                    self.sync_place();
                }
            }
        }
        if let Some(r) = self.reader.as_mut() {
            if r.id == id {
                r.fetching = false;
            }
        }
        // Taken off the shelf while its pictures were on their way.
        if self.shelf.find(id).is_none() {
            let _ = std::fs::remove_dir_all(paths::books().join(id.to_string()));
        }
    }

    fn picture_sig(&self) -> Option<(reader::Sig, u16, u16)> {
        if self.room != Room::Reader {
            return None;
        }
        Some((self.reader.as_ref()?.sig(), self.size.0, self.size.1))
    }

    fn enter_catalog(&mut self) {
        self.room = Room::Catalog;
        self.cat.note = None;
        if self.catalog.is_some() || self.cat.busy.is_some() {
            return;
        }
        if Catalog::exists() {
            match Catalog::load() {
                Ok(c) => {
                    self.catalog = Some(c);
                    self.cat.research(self.catalog.as_ref());
                    return;
                }
                Err(_) => {}
            }
        }
        self.cat.busy = Some(Busy::Catalog);
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Done::Catalog(Catalog::fetch()));
        });
    }

    fn request(&mut self) {
        let Some(cat) = &self.catalog else {
            self.enter_catalog();
            return;
        };
        let Some(&ci) = self.cat.results.get(self.cat.sel) else { return };
        let id = cat.cards[ci].id;
        if let Some(i) = self.shelf.find(id) {
            self.open(i);
            return;
        }
        self.cat.busy = Some(Busy::Book);
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Done::Book(id, catalog::fetch_book(id)));
        });
    }

    fn on_done(&mut self, d: Done) {
        match d {
            Done::Pictures(id, res) => self.got_pictures(id, res),
            Done::Catalog(res) => {
                self.cat.busy = None;
                match res.and_then(|_| Catalog::load()) {
                    Ok(c) => {
                        self.catalog = Some(c);
                        self.cat.research(self.catalog.as_ref());
                    }
                    Err(_) => {
                        self.cat.note = Some("Couldn't download the catalog. Press enter to try again.".into());
                    }
                }
            }
            Done::Book(id, res) => {
                self.cat.busy = None;
                match res {
                    Ok(file) => {
                        let (title, author) = self
                            .catalog
                            .as_ref()
                            .and_then(|c| c.cards.iter().find(|k| k.id == id))
                            .map(|k| (k.title.clone(), catalog::pretty_author(&k.authors)))
                            .unwrap_or_else(|| (format!("No. {id}"), String::new()));
                        if self.shelf.find(id).is_none() {
                            self.shelf.volumes.insert(0, Volume { id, title, author, file, block: 0, line: 0, page: 0, pages: 0 });
                            self.shelf.save();
                        }
                        if self.room == Room::Catalog {
                            if let Some(i) = self.shelf.find(id) {
                                self.open(i);
                            }
                        } else {
                            self.say("Book added.");
                        }
                    }
                    Err(e) => {
                        let msg = if e.contains("404") {
                            "That one isn't available in a readable format."
                        } else {
                            "Download failed. Check your connection."
                        };
                        self.cat.note = Some(msg.into());
                        if self.room != Room::Catalog {
                            self.say("Download failed.");
                        }
                    }
                }
            }
        }
    }

    fn key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && k.code == KeyCode::Char('c') {
            self.sync_place();
            self.quit = true;
            return;
        }
        match self.room {
            Room::Home => self.door_key(k),
            Room::Catalog => self.cat_key(k, ctrl),
            Room::Reader => {
                let act = match self.reader.as_mut() {
                    Some(r) => r.key(k, &mut self.prefs),
                    None => Act::Close,
                };
                match act {
                    Act::None => {}
                    Act::Turned => self.sync_place(),
                    Act::Close => {
                        self.sync_place();
                        self.reader = None;
                        self.room = Room::Home;
                    }
                }
            }
        }
    }

    fn door_key(&mut self, k: KeyEvent) {
        let n = self.shelf.volumes.len();
        if self.home.confirm {
            if matches!(k.code, KeyCode::Char('y') | KeyCode::Char('Y')) && self.home.sel < n {
                let v = self.shelf.volumes.remove(self.home.sel);
                let folder = v.id.to_string();
                if v.file.split('/').next() == Some(folder.as_str()) && v.file.contains('/') {
                    let _ = std::fs::remove_dir_all(paths::books().join(&folder));
                } else if !v.file.contains('/') && !v.file.contains("..") {
                    let _ = std::fs::remove_file(paths::books().join(&v.file));
                }
                self.shelf.save();
                self.home.sel = self.home.sel.min(self.shelf.volumes.len().saturating_sub(1));
            }
            self.home.confirm = false;
            return;
        }
        match k.code {
            KeyCode::Up | KeyCode::Char('k') => self.home.sel = self.home.sel.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => {
                if self.home.sel + 1 < n {
                    self.home.sel += 1;
                }
            }
            KeyCode::Enter | KeyCode::Char(' ') | KeyCode::Char('o') => {
                if n > 0 {
                    self.open(self.home.sel);
                }
            }
            KeyCode::Char('s') | KeyCode::Char('/') => self.enter_catalog(),
            KeyCode::Char('x') | KeyCode::Delete => {
                if n > 0 {
                    self.home.confirm = true;
                }
            }
            KeyCode::Char('q') | KeyCode::Esc => self.quit = true,
            _ => {}
        }
    }

    fn cat_key(&mut self, k: KeyEvent, ctrl: bool) {
        if k.code == KeyCode::Esc {
            self.room = Room::Home;
            return;
        }
        if self.cat.busy.is_some() {
            return;
        }
        self.cat.note = None;
        let n = self.cat.results.len();
        let per = CatRoom::per_page(self.size.1);
        match k.code {
            KeyCode::Enter => self.request(),
            KeyCode::Up => self.cat.sel = self.cat.sel.saturating_sub(1),
            KeyCode::Down | KeyCode::Tab => {
                if self.cat.sel + 1 < n {
                    self.cat.sel += 1;
                }
            }
            KeyCode::PageUp => self.cat.sel = self.cat.sel.saturating_sub(per),
            KeyCode::PageDown => self.cat.sel = (self.cat.sel + per).min(n.saturating_sub(1)),
            KeyCode::Backspace => {
                self.cat.query.pop();
                self.cat.research(self.catalog.as_ref());
            }
            KeyCode::Char('u') if ctrl => {
                self.cat.query.clear();
                self.cat.research(self.catalog.as_ref());
            }
            KeyCode::Char('p') if ctrl => self.cat.sel = self.cat.sel.saturating_sub(1),
            KeyCode::Char('n') if ctrl => {
                if self.cat.sel + 1 < n {
                    self.cat.sel += 1;
                }
            }
            KeyCode::Char(c) if !ctrl && self.catalog.is_some() => {
                if self.cat.query.chars().count() < 60 {
                    self.cat.query.push(c);
                    self.cat.research(self.catalog.as_ref());
                }
            }
            _ => {}
        }
    }
}

fn run(term: &mut DefaultTerminal, gfx: Gfx) -> io::Result<()> {
    let mut app = App::new(gfx);
    let mut out = io::stdout();
    loop {
        let sz = term.size()?;
        app.size = (sz.width, sz.height);
        if let Some(r) = app.reader.as_mut() {
            r.resize(sz.width, sz.height, &app.gfx, &app.prefs);
        }
        let t = app.t0.elapsed().as_secs_f32();
        // Pictures sit on top of the text, so they are taken down before the
        // page changes and put up again after it is drawn.
        let sig = app.picture_sig();
        let redo = sig != app.shown;
        if redo {
            app.gfx.clear(&mut out);
            out.flush()?;
        }
        term.draw(|f| app.draw(f, t))?;
        if redo {
            if let (Some(_), Some(r)) = (sig, app.reader.as_ref()) {
                for s in r.images(sz.width, sz.height) {
                    app.gfx.show(&mut out, &s.path, s.x, s.y, s.cols, s.rows);
                }
            }
            out.flush()?;
            app.shown = sig;
        }
        let wait = match app.room {
            Room::Home => Some(Duration::from_millis(500)),
            Room::Catalog => Some(Duration::from_millis(120)),
            // The reader waits on a key and nothing else, except while the
            // keys are still named on the page or pictures are on their way.
            Room::Reader => {
                let hint = app.reader.as_ref().and_then(|r| r.hint_left()).map(|d| d + Duration::from_millis(30));
                let jobs = (app.jobs > 0).then_some(Duration::from_millis(150));
                match (hint, jobs) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                }
            }
        };
        let ready = match wait {
            Some(d) => event::poll(d)?,
            None => true,
        };
        if ready {
            if let Event::Key(k) = event::read()? {
                if k.kind == KeyEventKind::Press {
                    app.key(k);
                }
            }
        }
        while let Ok(d) = app.rx.try_recv() {
            app.on_done(d);
        }
        if app.quit {
            break;
        }
    }
    app.gfx.clear(&mut out);
    out.flush()?;
    app.shelf.save();
    Ok(())
}

/// For looking at how a book falls into pages without opening the door.
fn dump(args: &[String]) -> io::Result<()> {
    let Some(path) = args.first() else {
        eprintln!("usage: leaf --dump FILE [measure] [lines] [first-page] [last-page] [--loose]");
        return Ok(());
    };
    let num = |i: usize, d: usize| args.get(i).and_then(|s| s.parse().ok()).unwrap_or(d);
    let file = std::path::Path::new(path);
    let book = book::Book::open(file).map_err(io::Error::other)?;
    let base = file.parent().unwrap_or(std::path::Path::new(".")).to_path_buf();
    let aspect = args.iter().any(|a| a == "--images").then_some(0.5);
    let loose = args.iter().any(|a| a == "--loose");
    let laid = layout::lay_out(&book, num(1, 60), num(2, 30), loose, &reader::fit_for(&base, aspect));
    let (from, to) = (num(3, 1), num(4, usize::MAX));
    let marks = args.iter().any(|a| a == "--anchors");
    for (i, p) in laid.pages.iter().enumerate() {
        if i + 1 < from || i + 1 > to {
            continue;
        }
        let at = p.first();
        println!("──────────── {}  @{}:{}{}", i + 1, at.0, at.1, if p.opener { "  (opens a chapter)" } else { "" });
        for im in &p.images {
            println!("[image {} x={} y={} cols={} rows={}]", im.src, im.x, im.y, im.cols, im.rows);
        }
        for (y, l) in p.lines.iter().enumerate() {
            if let Some(im) = p.images.iter().find(|im| y >= im.y && y < im.y + im.rows) {
                println!("{}{}", " ".repeat(im.x), "▒".repeat(im.cols));
                continue;
            }
            match l {
                Some(l) => {
                    if marks {
                        print!("{}:{}|", l.block, l.idx);
                    }
                    println!("{}{}", " ".repeat(l.x), l.segs.iter().map(|s| s.0.as_str()).collect::<String>())
                }
                None => println!(),
            }
        }
    }
    eprintln!("{} blocks, {} pages, {} contents entries", book.blocks.len(), laid.pages.len(), laid.toc.len());
    if args.iter().any(|a| a == "--toc") {
        for t in &laid.toc {
            eprintln!("  h{} p{:<4} {}", t.level, t.page + 1, t.title);
        }
    }
    Ok(())
}

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("--dump") => return dump(&args[2..]),
        Some("--fetch") => {
            let id = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
            println!("{:?}", catalog::fetch_archive(id).or_else(|_| catalog::fetch_book(id)));
            return Ok(());
        }
        Some("--render-image") => {
            let n = |i: usize, d: u32| args.get(i).and_then(|s| s.parse().ok()).unwrap_or(d);
            paint::set_night(args.iter().any(|a| a == "--night"));
            let src = std::path::Path::new(args.get(2).map(String::as_str).unwrap_or(""));
            let cell = (n(5, 8), n(6, 16));
            match Gfx::compose(src, n(3, 60) as usize, n(4, 22) as usize, cell) {
                Some((w, h, px)) => {
                    let img = image::RgbImage::from_raw(w, h, px).ok_or_else(|| io::Error::other("bad size"))?;
                    img.save(args.get(7).map(String::as_str).unwrap_or("out.png")).map_err(io::Error::other)?;
                    println!("{w}x{h}");
                }
                None => println!("could not read the picture"),
            }
            return Ok(());
        }
        Some("--probe-image") => {
            let path = args.get(2).map(String::as_str).unwrap_or("");
            let report = Gfx::probe(std::path::Path::new(path));
            println!("{report}");
            if let Some(save) = args.get(3) {
                let _ = std::fs::write(save, &report);
            }
            return Ok(());
        }
        Some("--version") | Some("-V") => {
            println!("leaf {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        _ => {}
    }
    let gfx = Gfx::start();
    let mut term = ratatui::init();
    let res = run(&mut term, gfx);
    ratatui::restore();
    res
}
