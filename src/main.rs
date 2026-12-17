mod book;
mod catalog;
mod catroom;
mod dice;
mod gfx;
mod home;
mod layout;
mod net;
mod page;
mod paint;
mod paths;
mod pet;
mod prefs;
mod reader;
mod shelf;
mod sky;
mod web;
mod webroom;

use catalog::Catalog;
use catroom::{Busy, CatRoom};
use gfx::Gfx;
use home::Home;
use paint::Touch;
use ratatui::crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton,
    MouseEvent, MouseEventKind,
};
use ratatui::crossterm::execute;
use prefs::Prefs;
use ratatui::{DefaultTerminal, Frame};
use reader::{Act, Reader};
use shelf::{Shelf, Volume};
use std::io::{self, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use webroom::{Ask, WebRoom};

#[derive(PartialEq)]
enum Room {
    Home,
    Catalog,
    Reader,
    Web,
}

enum Done {
    Catalog(Result<(), String>),
    Book(u32, Result<String, String>),
    Pictures(u32, Result<String, String>),
    /// A page from the web, and which asking it answers.
    Page(u64, Result<net::Fetched, String>),
    /// One of the pictures on a page: which showing of the page, and
    /// which of its pictures.
    Pic(u64, usize, Option<(u32, u32, image::RgbaImage)>),
}

/// Takes a book's file off the disk, or its folder if it came with
/// pictures.
fn discard(v: &Volume) {
    let folder = v.id.to_string();
    if v.file.split('/').next() == Some(folder.as_str()) && v.file.contains('/') {
        let _ = std::fs::remove_dir_all(paths::books().join(&folder));
    } else if !v.file.contains('/') && !v.file.contains("..") {
        let _ = std::fs::remove_file(paths::books().join(&v.file));
    }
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
    /// The page from the web that is showing, while one is.
    web: Option<WebRoom>,
    /// How many pages have been sent for. An answer to any asking but
    /// the last is one nobody is waiting for.
    seeks: u64,
    /// The page being waited for: which asking, the place on it to go
    /// to, and how many times it has sent its visitor on already.
    waiting: Option<(u64, Option<String>, u8)>,
    /// Which showing of a page is on screen, so that pictures on their
    /// way can tell whether they are still wanted.
    showing: Arc<AtomicU64>,
    /// Pictures still on their way for the page on screen.
    owed: usize,
    /// The pictures the terminal has been handed to keep, each with the
    /// size it was sent at, and the page and window they were sent for.
    sent: Vec<(u32, u32, u32)>,
    sent_for: Option<(u64, (u16, u16))>,
    /// The pictures up on the screen as it stands.
    hung: Vec<webroom::Place>,
}

impl App {
    fn new(gfx: Gfx) -> App {
        let (tx, rx) = mpsc::channel();
        let prefs = Prefs::load();
        paint::set_night(prefs.night);
        App {
            room: Room::Home,
            shelf: Shelf::load(),
            home: Home::new(prefs::visit()),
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
            web: None,
            seeks: 0,
            waiting: None,
            showing: Arc::new(AtomicU64::new(0)),
            owed: 0,
            sent: Vec::new(),
            sent_for: None,
            hung: Vec::new(),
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
                self.home.draw(buf, area, &self.shelf, voice, t);
            }
            Room::Catalog => self.cat.draw(buf, area, self.catalog.as_ref(), &self.shelf, t),
            Room::Reader => {
                if let Some(r) = &self.reader {
                    r.draw(buf, area);
                }
            }
            Room::Web => {
                if let Some(w) = &self.web {
                    w.draw(buf, area, t);
                }
            }
        }
    }

    /// Sends for a page: the one at an address or, with none given, one
    /// from behind the door.
    fn send_for(&mut self, to: Option<String>, hops: u8) {
        self.seeks += 1;
        let token = self.seeks;
        let mark = to.as_deref().and_then(|u| web::apart(u).1).map(str::to_string);
        self.waiting = Some((token, mark, hops));
        match self.web.as_mut().filter(|_| self.room == Room::Web) {
            Some(w) => {
                w.opening = Some(match &to {
                    Some(u) => format!("Opening {}…", web::apart(u).0),
                    None => "Looking for something…".into(),
                })
            }
            None => {
                self.home.seeking = true;
                self.voice = None;
            }
        }
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let found = match to {
                Some(u) => web::open(&u),
                None => web::stumble(),
            };
            let _ = tx.send(Done::Page(token, found));
        });
    }

    fn got_page(&mut self, token: u64, found: Result<net::Fetched, String>) {
        let Some((_, mark, hops)) = self.waiting.take_if(|w| w.0 == token) else { return };
        self.home.seeking = false;
        if let Some(w) = self.web.as_mut() {
            w.opening = None;
        }
        let wandering = self.room == Room::Web;
        match found.map(|f| page::Doc::read(&f.url, &f.bytes)) {
            Ok(Some(doc)) => match doc.refresh.clone().filter(|_| hops < 3) {
                // The page only says to go on somewhere else, so go.
                Some(on) => self.send_for(Some(on), hops + 1),
                None => self.show(doc, mark),
            },
            Ok(None) => self.tell("That one isn't a page."),
            Err(_) if wandering => self.tell("Couldn't open that page."),
            Err(_) => self.tell("Nothing turned up. Check your connection."),
        }
    }

    /// Says something where it will be seen: in the room with the page,
    /// or at the door.
    fn tell(&mut self, s: &str) {
        match self.web.as_mut().filter(|_| self.room == Room::Web) {
            Some(w) => w.say(s),
            None => self.say(s),
        }
    }

    /// Puts a page up, and sends for its pictures.
    fn show(&mut self, mut doc: page::Doc, mark: Option<String>) {
        doc.serial = self.showing.fetch_add(1, Ordering::Relaxed) + 1;
        doc.sharp = self.gfx.aspect();
        match self.web.as_mut().filter(|_| self.room == Room::Web) {
            Some(w) => w.show(doc, mark),
            None => {
                self.web = Some(WebRoom::new(doc, mark));
                self.room = Room::Web;
            }
        }
        self.fetch_pics();
    }

    /// A few at a time, and only for as long as their page is the one
    /// on screen.
    fn fetch_pics(&mut self) {
        let Some(w) = self.web.as_mut() else { return };
        let serial = w.doc.serial;
        let mut list = w.doc.wanted();
        self.owed = list.len();
        list.reverse();
        let queue = Arc::new(Mutex::new(list));
        for _ in 0..4.min(self.owed) {
            let (queue, tx, showing) = (queue.clone(), self.tx.clone(), self.showing.clone());
            std::thread::spawn(move || {
                loop {
                    let next = queue.lock().ok().and_then(|mut q| q.pop());
                    let Some((ix, src)) = next else { break };
                    if showing.load(Ordering::Relaxed) != serial || tx.send(Done::Pic(serial, ix, web::picture(&src))).is_err() {
                        break;
                    }
                }
            });
        }
    }

    /// Puts up the pictures of the page on screen, in a terminal that can
    /// show them. Each is handed over once, when it first comes into the
    /// window, and after that only told where to stand.
    fn hang(&mut self, out: &mut impl Write) {
        if !self.gfx.ok {
            return;
        }
        let room = self.web.as_ref().filter(|_| self.room == Room::Web);
        // On another page, or in a window of another size, the terminal
        // is keeping pictures for nothing.
        let now = room.map(|w| (w.doc.serial, self.size));
        if now != self.sent_for {
            for (id, _, _) in self.sent.drain(..) {
                self.gfx.forget(out, id);
            }
            self.hung.clear();
            self.sent_for = now;
        }
        let Some(w) = room else { return };
        let places = w.pictures();
        if places == self.hung {
            return;
        }
        self.gfx.lift(out);
        let (cw, ch) = self.gfx.cell();
        // A picture that is a link is underlined while it is pointed at,
        // with a rule in the link's own colour laid along its foot.
        const RULE: u32 = 999;
        let marked = places.iter().filter(|p| p.lit && p.skip + p.rows == p.of.1);
        if marked.clone().next().is_some() && !self.sent.iter().any(|s| s.0 == RULE) {
            let ink = w.doc.tones().link;
            let thick = (ch / 8).max(2).min(ch);
            let rule = image::RgbaImage::from_fn(1, ch, |_, y| image::Rgba([ink.0, ink.1, ink.2, if y + thick >= ch { 255 } else { 0 }]));
            self.gfx.send(out, RULE, &rule);
            self.sent.push((RULE, 1, ch));
        }
        for p in &places {
            let Some((_, _, art)) = w.doc.pics.get(p.pic).and_then(|pic| pic.real.as_ref()) else { continue };
            let id = 1000 + p.pic as u32;
            let known = self.sent.iter().find(|s| s.0 == id).map(|s| (s.1, s.2));
            let (iw, ih) = known.unwrap_or_else(|| {
                // No more of it is sent than its box of cells can show,
                // and as much again, for a screen finer than the
                // terminal lets on.
                let (bw, bh) = ((p.of.0 as u32 * cw * 2).max(1), (p.of.1 as u32 * ch * 2).max(1));
                let (aw, ah) = art.dimensions();
                if aw > bw || ah > bh {
                    let less = image::imageops::resize(art, aw.min(bw), ah.min(bh), image::imageops::FilterType::Triangle);
                    self.gfx.send(out, id, &less);
                } else {
                    self.gfx.send(out, id, art);
                }
                let size = (aw.min(bw), ah.min(bh));
                self.sent.push((id, size.0, size.1));
                size
            });
            let (of_w, of_h) = (p.of.0.max(1) as u32, p.of.1.max(1) as u32);
            let top = ih * p.skip as u32 / of_h;
            let tall = (ih * (p.skip + p.rows) as u32 / of_h).saturating_sub(top).max(1);
            let wide = (iw * p.cols as u32 / of_w).clamp(1, iw);
            self.gfx.place(out, id, (p.x, p.y), (p.cols, p.rows), (0, top, wide, tall), false);
        }
        for p in marked {
            self.gfx.place(out, RULE, (p.x, p.y + p.rows - 1), (p.cols, 1), (0, 0, 1, ch), true);
        }
        self.hung = places;
    }

    /// Puts the page on screen on the shelf, as it is now.
    fn keep(&mut self) {
        let Some(w) = self.web.as_mut() else { return };
        let id = shelf::number(&w.doc.url);
        if self.shelf.find(id).is_some() {
            return w.say("Already on the shelf.");
        }
        let file = format!("w{id}.html");
        let _ = std::fs::create_dir_all(paths::books());
        if paths::write_atomic(&paths::books().join(&file), w.doc.source.as_bytes()).is_err() {
            return w.say("Couldn't keep it.");
        }
        let (title, from) = (w.doc.title.clone(), w.doc.url.clone());
        let author = web::site_of(&from);
        self.shelf.volumes.insert(0, Volume { id, title, author, file, block: 0, line: w.top as u32, page: 0, pages: 0, from });
        self.shelf.save();
        self.home.sel = 0;
        w.say("Kept.");
    }

    /// A kept page remembers how far down it was left.
    fn sync_web(&mut self) {
        let Some(w) = &self.web else { return };
        if let Some(i) = self.shelf.find(shelf::number(&w.doc.url)) {
            self.shelf.volumes[i].line = w.top as u32;
            self.shelf.save();
        }
    }

    fn close_web(&mut self) {
        self.sync_web();
        self.web = None;
        self.waiting = None;
        self.owed = 0;
        self.showing.fetch_add(1, Ordering::Relaxed);
        self.room = Room::Home;
        self.home.arrive();
    }

    fn lamp(&mut self) {
        self.prefs.night = !self.prefs.night;
        paint::set_night(self.prefs.night);
        self.prefs.save();
    }

    fn answer(&mut self, ask: Ask) {
        match ask {
            Ask::Nothing => {}
            Ask::Close => self.close_web(),
            Ask::Open(to) => self.send_for(Some(to), 0),
            Ask::Another => self.send_for(None, 0),
            Ask::Keep => self.keep(),
            Ask::Lamp => self.lamp(),
            Ask::Stop => {
                self.waiting = None;
                if let Some(w) = self.web.as_mut() {
                    w.opening = None;
                }
            }
            Ask::Back => {
                let Some(w) = self.web.as_mut().filter(|w| w.opening.is_none()) else { return };
                if w.back() {
                    w.doc.serial = self.showing.fetch_add(1, Ordering::Relaxed) + 1;
                    self.fetch_pics();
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
        (self.home.seeking, self.waiting) = (false, None);
        // A page kept from the web opens as a page, from the copy kept.
        let v = &self.shelf.volumes[0];
        if v.is_page() {
            let (from, top) = (v.from.clone(), v.line as usize);
            match std::fs::read(paths::books().join(&v.file)).ok().and_then(|b| page::Doc::read(&from, &b)) {
                Some(doc) => {
                    self.show(doc, None);
                    if let Some(w) = self.web.as_mut() {
                        w.top = top;
                    }
                }
                None => self.say("Couldn't open that page."),
            }
            return;
        }
        match Reader::open(&self.shelf.volumes[0], self.size.0, self.size.1, &self.gfx, &self.prefs) {
            Ok(r) => {
                self.reader = Some(r);
                self.room = Room::Reader;
                self.sync_place();
                self.want_pictures();
            }
            Err(_) => {
                self.room = Room::Home;
                self.home.arrive();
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
        (self.home.seeking, self.waiting) = (false, None);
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
            Done::Page(token, found) => self.got_page(token, found),
            Done::Pic(serial, ix, art) => {
                if let Some(w) = self.web.as_mut().filter(|w| w.doc.serial == serial) {
                    w.got_pic(ix, art);
                    self.owed = self.owed.saturating_sub(1);
                }
            }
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
                            let from = String::new();
                            self.shelf.volumes.insert(0, Volume { id, title, author, file, block: 0, line: 0, page: 0, pages: 0, from });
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
            self.sync_web();
            self.quit = true;
            return;
        }
        // The cat hears any key pressed at the door, and the keys take
        // over from the mouse.
        if self.room == Room::Home {
            self.home.stirred = Instant::now();
            self.home.pointer = None;
        }
        match self.room {
            Room::Home => self.door_key(k),
            Room::Catalog => self.cat_key(k, ctrl),
            Room::Web => {
                let ask = self.web.as_mut().map_or(Ask::Close, |w| w.key(k));
                self.answer(ask);
            }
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
                        self.home.arrive();
                    }
                }
            }
        }
    }

    fn door_key(&mut self, k: KeyEvent) {
        let n = self.shelf.volumes.len();
        // While a page is being looked for, the keys that would go
        // somewhere else wait, and esc calls it off.
        if self.home.seeking {
            match k.code {
                KeyCode::Esc => {
                    (self.home.seeking, self.waiting) = (false, None);
                    return;
                }
                KeyCode::Enter | KeyCode::Delete | KeyCode::Char(' ' | 'o' | 's' | '/' | 'x' | 'r') => return,
                _ => {}
            }
        }
        if self.home.confirm {
            if matches!(k.code, KeyCode::Char('y') | KeyCode::Char('Y')) && self.home.sel < n {
                let v = self.shelf.volumes.remove(self.home.sel);
                discard(&v);
                self.shelf.save();
                self.home.sel = self.home.sel.min(self.shelf.volumes.len().saturating_sub(1));
            }
            self.home.confirm = false;
            return;
        }
        match k.code {
            KeyCode::Up | KeyCode::Char('k') => {
                self.home.sel = self.home.sel.saturating_sub(1);
                self.home.glanced = Some(Instant::now());
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if self.home.sel + 1 < n {
                    self.home.sel += 1;
                }
                self.home.glanced = Some(Instant::now());
            }
            KeyCode::Enter | KeyCode::Char(' ') | KeyCode::Char('o') => {
                if n > 0 {
                    self.open(self.home.sel);
                }
            }
            KeyCode::Char('s') | KeyCode::Char('/') => self.enter_catalog(),
            KeyCode::Char('r') => self.send_for(None, 0),
            KeyCode::Char('p') => self.home.cat.stroke(),
            // The lamp, which the reader has under the same key.
            KeyCode::Char('d') => self.lamp(),
            KeyCode::Char('x') | KeyCode::Delete => {
                if n > 0 {
                    self.home.confirm = true;
                }
            }
            KeyCode::Char('q') | KeyCode::Esc => self.quit = true,
            _ => {}
        }
    }

    /// The mouse, at the door and in the catalog. A title under it is
    /// the one chosen, a click opens it, and the wheel moves along the
    /// list. In a book the mouse is left to the terminal.
    fn mouse(&mut self, m: MouseEvent) {
        let (col, row) = (m.column as i32, m.row as i32);
        let press = |code| KeyEvent::new(code, KeyModifiers::NONE);
        match self.room {
            Room::Home => {
                self.home.stirred = Instant::now();
                let under = self.home.touch(col, row);
                match m.kind {
                    MouseEventKind::Moved | MouseEventKind::Drag(_) => {
                        self.home.pointer = Some((col, row, Instant::now()));
                        if let (Some(Touch::Row(i)), true) = (under, self.home.free()) {
                            self.home.sel = i;
                        }
                    }
                    MouseEventKind::Down(MouseButton::Left) => match under {
                        Some(Touch::Cat) => self.home.cat.stroke(),
                        Some(Touch::Row(i)) if self.home.free() => {
                            self.home.sel = i;
                            self.open(i);
                        }
                        Some(Touch::Key(code)) => self.key(press(code)),
                        _ => {}
                    },
                    MouseEventKind::ScrollUp => self.key(press(KeyCode::Up)),
                    MouseEventKind::ScrollDown => self.key(press(KeyCode::Down)),
                    _ => {}
                }
            }
            Room::Catalog => {
                let under = self.cat.touch(col, row);
                match m.kind {
                    MouseEventKind::Moved | MouseEventKind::Drag(_) => {
                        if let (Some(Touch::Row(i)), None) = (under, &self.cat.busy) {
                            self.cat.sel = i;
                        }
                    }
                    MouseEventKind::Down(MouseButton::Left) => match under {
                        Some(Touch::Row(i)) if self.cat.busy.is_none() => {
                            self.cat.sel = i;
                            self.key(press(KeyCode::Enter));
                        }
                        Some(Touch::Key(code)) => self.key(press(code)),
                        _ => {}
                    },
                    MouseEventKind::ScrollUp => self.key(press(KeyCode::Up)),
                    MouseEventKind::ScrollDown => self.key(press(KeyCode::Down)),
                    _ => {}
                }
            }
            Room::Web => {
                let ask = self.web.as_mut().map_or(Ask::Nothing, |w| w.mouse(m));
                self.answer(ask);
            }
            Room::Reader => {}
        }
    }

    fn cat_key(&mut self, k: KeyEvent, ctrl: bool) {
        if k.code == KeyCode::Esc {
            self.room = Room::Home;
            self.home.arrive();
            return;
        }
        if self.cat.busy.is_some() {
            return;
        }
        self.cat.note = None;
        self.cat.glanced = Some(Instant::now());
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

fn run(term: &mut DefaultTerminal, gfx: Gfx, first: Option<String>) -> io::Result<()> {
    let mut app = App::new(gfx);
    // Given an address to begin with, leaf goes straight there.
    if first.is_some() {
        app.send_for(first, 0);
    }
    let mut out = io::stdout();
    let mut mouse = false;
    loop {
        let sz = term.size()?;
        app.size = (sz.width, sz.height);
        // The mouse works at the door, in the catalog and on a page from
        // the web. In a book it belongs to the terminal, so that a passage
        // can be marked.
        if mouse != (app.room != Room::Reader) {
            mouse = !mouse;
            if mouse { execute!(out, EnableMouseCapture)? } else { execute!(out, DisableMouseCapture)? }
        }
        if app.room == Room::Home {
            app.home.tick(sz.width, sz.height);
        }
        if let Some(r) = app.reader.as_mut() {
            r.resize(sz.width, sz.height, &app.gfx, &app.prefs);
        }
        if let Some(w) = app.web.as_mut() {
            w.settle(sz.width, sz.height);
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
        // A page from the web and its pictures go up as one, so that
        // scrolling does not show the one without the other.
        let together = app.gfx.ok && (app.room == Room::Web || !app.sent.is_empty());
        if together {
            out.write_all(b"\x1b[?2026h")?;
        }
        term.draw(|f| app.draw(f, t))?;
        if together {
            app.hang(&mut out);
            out.write_all(b"\x1b[?2026l")?;
            out.flush()?;
        }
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
            // Often enough for the cat to blink.
            Room::Home => Some(Duration::from_millis(100)),
            Room::Catalog => Some(Duration::from_millis(120)),
            // A page waits on a key too, unless something on it moves or
            // is still on its way.
            Room::Web => {
                let lively = app.waiting.is_some() || app.owed > 0 || app.web.as_ref().is_some_and(|w| w.lively());
                lively.then_some(Duration::from_millis(80))
            }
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
            match event::read()? {
                Event::Key(k) if k.kind == KeyEventKind::Press => app.key(k),
                Event::Mouse(m) => app.mouse(m),
                _ => {}
            }
        }
        while let Ok(d) = app.rx.try_recv() {
            app.on_done(d);
        }
        if app.quit {
            break;
        }
    }
    for (id, _, _) in app.sent.drain(..) {
        app.gfx.forget(&mut out, id);
    }
    app.gfx.clear(&mut out);
    if mouse {
        execute!(out, DisableMouseCapture)?;
    }
    out.flush()?;
    app.sync_web();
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
        // For looking at how a page from the web is set, without opening
        // the door: a saved page or an address, and how many columns.
        Some("--page") => {
            let at = args.get(2).map(String::as_str).unwrap_or("");
            let cols = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(78);
            let found = if at.contains("://") {
                web::open(at).map_err(io::Error::other)?
            } else {
                net::Fetched { url: args.get(4).cloned().unwrap_or_else(|| "http://example.org/".into()), bytes: std::fs::read(at)? }
            };
            match page::Doc::read(&found.url, &found.bytes) {
                Some(mut doc) => {
                    doc.lay_out(cols).text().iter().for_each(|line| println!("{line}"));
                    eprintln!("{} · {} · {} pictures", doc.title, doc.url, doc.pics.len());
                }
                None => eprintln!("not a page"),
            }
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
    // If leaf falls over, the terminal gets its mouse back.
    let fallen = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = execute!(io::stdout(), DisableMouseCapture);
        fallen(info);
    }));
    let first = args.get(1).filter(|a| a.starts_with("http://") || a.starts_with("https://")).cloned();
    let res = run(&mut term, gfx, first);
    let _ = execute!(io::stdout(), DisableMouseCapture);
    ratatui::restore();
    res
}
