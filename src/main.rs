mod book;
mod catalog;
mod catroom;
mod days;
mod dice;
mod finds;
mod gfx;
mod home;
mod layout;
mod leads;
mod lines;
mod net;
mod page;
mod paint;
mod paths;
mod pet;
mod prefs;
mod reader;
mod shelf;
mod sky;
mod thread;
mod web;
mod webroom;

use catalog::Catalog;
use catroom::{Busy, CatRoom};
use gfx::Gfx;
use home::{Home, Row};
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
use thread::Errand;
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
    Catalog(Result<Catalog, String>),
    Book(u32, Result<String, String>),
    Pictures(u32, Result<String, String>),
    /// A book sent for to be opened at certain words, and which asking it
    /// answers.
    Leaf(u64, Errand, Result<String, String>),
    /// What a book on the shelf has to say at the first screen.
    Words(u32, String),
    /// A page, which asking it answers, and what suit it is of if it was
    /// left to chance.
    Page(u64, Option<finds::Suit>, Result<net::Fetched, String>),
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

/// A volume for a book that has just come, named as its own file names it
/// when the catalog is not to hand.
fn volume(id: u32, file: String, catalog: Option<&Catalog>) -> Volume {
    let known = catalog.and_then(|c| c.cards.iter().find(|k| k.id == id)).map(|k| (k.title.clone(), k.authors.clone()));
    let (title, author) = known
        .or_else(|| book::card(&std::fs::read_to_string(paths::books().join(&file)).ok()?))
        .unwrap_or_else(|| (format!("No. {id}"), String::new()));
    let (title, author) = (web::tidy(&title), catalog::pretty_author(&author));
    let (from, words) = Default::default();
    Volume { id, title, author, file, block: 0, line: 0, at: None, page: 0, pages: 0, from, words }
}

/// The words at the place where a volume was left, or the ones it begins
/// with, read from its file.
fn words_of(v: &Volume) -> String {
    let path = paths::books().join(&v.file);
    if v.is_page() {
        let doc = std::fs::read(&path).ok().and_then(|b| page::Doc::read(&v.from, &b));
        return doc.map_or(String::new(), |mut d| d.lay_out(78).gist(v.line as usize));
    }
    let Ok(book) = book::Book::open(&path) else { return String::new() };
    if v.page == 0 {
        return book.opening();
    }
    let from = book.blocks.iter().skip(v.block as usize);
    from.map(|b| b.text()).find(|t| t.chars().count() >= 40).map_or(String::new(), |t| book::short(&t))
}

/// A place to come back to: a book lying open, or a page being read.
enum Behind {
    Book(Reader),
    Page(Box<WebRoom>),
}

/// How many places are kept to come back to.
const TRAIL: usize = 12;
/// Someone who came to a book to see a few words has settled down to read
/// it after turning this many pages.
const SETTLED: usize = 5;

struct App {
    room: Room,
    /// Where the reader has come through to get here, for walking back.
    trail: Vec<Behind>,
    shelf: Shelf,
    /// Books that were only looked into. One goes on the shelf when a page
    /// of it is turned, and the rest are let go when frond closes.
    guests: Vec<Volume>,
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
    /// How many bytes have come of the book being sent for, and which
    /// answer that is part of.
    coming: (u64, Arc<AtomicU64>),
    /// What chance dealt last, so that it deals something else next.
    dealt: Option<finds::Suit>,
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
        let shelf = Shelf::load();
        let mut home = Home::new(prefs::visit());
        // The first time in a day, the door opens on what was written on
        // it. After that it opens on the book you were reading.
        if !prefs::new_day(&home.date().stamp()) && !shelf.volumes.is_empty() {
            home.choose(0);
        }
        let mut app = App {
            room: Room::Home,
            trail: Vec::new(),
            shelf,
            guests: Vec::new(),
            home,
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
            coming: Default::default(),
            dealt: None,
            showing: Arc::new(AtomicU64::new(0)),
            owed: 0,
            sent: Vec::new(),
            sent_for: None,
            hung: Vec::new(),
        };
        app.read_ahead();
        app
    }

    /// Finds out what the books that have not yet said anything would
    /// say, off to one side.
    fn read_ahead(&mut self) {
        let mute: Vec<Volume> = self.shelf.volumes.iter().filter(|v| v.words.is_empty()).cloned().collect();
        if mute.is_empty() {
            return;
        }
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            for v in mute {
                if tx.send(Done::Words(v.id, words_of(&v))).is_err() {
                    break;
                }
            }
        });
    }

    fn say(&mut self, s: &str) {
        self.voice = Some((s.to_string(), Instant::now()));
    }

    /// How much has come of the book somebody is waiting for.
    fn so_far(&self) -> Option<String> {
        let bytes = self.coming.1.load(Ordering::Relaxed);
        let ours = self.waiting.as_ref().is_some_and(|w| w.0 == self.coming.0);
        (ours && bytes > 0).then(|| match bytes / 1000 {
            kb @ ..1000 => format!("{} KB", kb.max(1)),
            kb => format!("{}.{} MB", kb / 1000, kb % 1000 / 100),
        })
    }

    fn draw(&mut self, f: &mut Frame, t: f32) {
        let area = f.area();
        self.home.come = self.so_far();
        if let (Some(come), Some(w)) = (self.so_far(), self.web.as_mut()) {
            w.opening = Some(format!("Finding the page. {come}"));
        }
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

    /// Sends for a page: the one at an address or, with none given,
    /// whatever chance deals.
    fn send_for(&mut self, to: Option<String>, hops: u8) {
        self.seeks += 1;
        let token = self.seeks;
        let mark = to.as_deref().and_then(|u| web::apart(u).1).map(str::to_string);
        self.waiting = Some((token, mark, hops));
        match self.web.as_mut().filter(|_| self.room == Room::Web) {
            Some(w) => {
                w.opening = Some(match &to {
                    Some(u) if u.starts_with("frond:") => "Finding all of it…".into(),
                    Some(u) => format!("Opening {}…", web::apart(u).0),
                    None => "Looking for something…".into(),
                })
            }
            None => {
                self.home.seeking = Some("Looking for something");
                self.voice = None;
            }
        }
        let (tx, last, size, shape) = (self.tx.clone(), self.dealt, self.size, self.gfx.aspect());
        std::thread::spawn(move || {
            let (suit, found) = match to {
                Some(u) => (None, finds::read_whole(&u).unwrap_or_else(|| web::open(&u))),
                None => match finds::surprise(last, size, shape) {
                    Ok((suit, found)) => (Some(suit), Ok(found)),
                    Err(e) => (None, Err(e)),
                },
            };
            let _ = tx.send(Done::Page(token, suit, found));
        });
    }

    fn got_page(&mut self, token: u64, suit: Option<finds::Suit>, found: Result<net::Fetched, String>) {
        let Some((_, mark, hops)) = self.waiting.take_if(|w| w.0 == token) else { return };
        self.arrived();
        self.dealt = suit.or(self.dealt);
        let wandering = self.room == Room::Web;
        match found.map(|f| page::Doc::read(&f.url, &f.bytes)) {
            Ok(Some(doc)) => match doc.refresh.clone().filter(|_| hops < 3) {
                // The page only says to go on somewhere else, so go.
                Some(on) => self.send_for(Some(on), hops + 1),
                None => self.show(doc, mark),
            },
            Ok(None) => self.tell("That one isn't a page."),
            // Following a word says for itself what came of it.
            Err(why) if self.room == Room::Reader => self.tell(&why),
            Err(_) if wandering => self.tell("Couldn't open that page."),
            Err(_) => self.tell("Nothing turned up. Check your connection."),
        }
    }

    /// Nothing is being waited for any more, wherever it was said.
    fn arrived(&mut self) {
        self.home.seeking = None;
        if let Some(w) = self.web.as_mut() {
            w.opening = None;
        }
        if let Some(r) = self.reader.as_mut() {
            r.asking = None;
        }
    }

    /// Says something where it will be seen: in the room with the page,
    /// in the book, or at the door.
    fn tell(&mut self, s: &str) {
        match (&self.room, self.web.as_mut(), self.reader.as_mut()) {
            (Room::Web, Some(w), _) => w.say(s),
            (Room::Reader, _, Some(r)) => r.say(s),
            _ => self.say(s),
        }
    }

    /// Leaves the book or the page here open, to be come back to. From
    /// the door or the catalog there is nothing to come back to.
    fn step_out(&mut self) {
        // Whatever was on its way to the page here is not wanted now.
        self.waiting = None;
        self.owed = 0;
        self.arrived();
        self.showing.fetch_add(1, Ordering::Relaxed);
        match self.room {
            Room::Reader => {
                self.sync_place();
                self.trail.extend(self.reader.take().map(Behind::Book));
            }
            Room::Web => {
                self.sync_web();
                self.trail.extend(self.web.take().map(|w| Behind::Page(Box::new(w))));
            }
            Room::Home | Room::Catalog => self.trail.clear(),
        }
        if self.trail.len() > TRAIL {
            self.trail.remove(0);
        }
    }

    /// Goes back to whatever was left open last, or to the door.
    fn step_back(&mut self) {
        self.waiting = None;
        self.owed = 0;
        self.arrived();
        self.showing.fetch_add(1, Ordering::Relaxed);
        match self.trail.pop() {
            Some(Behind::Book(r)) => {
                self.reader = Some(r);
                self.room = Room::Reader;
            }
            Some(Behind::Page(mut w)) => {
                w.doc.ask_again();
                w.doc.serial = self.showing.fetch_add(1, Ordering::Relaxed) + 1;
                self.web = Some(*w);
                self.room = Room::Web;
                self.fetch_pics();
            }
            None => {
                self.room = Room::Home;
                self.home.arrive();
            }
        }
    }

    /// Puts a page up, and sends for its pictures.
    fn show(&mut self, mut doc: page::Doc, mark: Option<String>) {
        let within = self.room == Room::Web;
        if !within {
            self.step_out();
        }
        doc.serial = self.showing.fetch_add(1, Ordering::Relaxed) + 1;
        doc.sharp = self.gfx.aspect();
        match self.web.as_mut().filter(|_| within) {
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
        // Of a day out of somebody's life, it is the words that are kept.
        if let Some(leaf) = finds::day_on(&w.doc.url) {
            if self.home.kept.iter().any(|k| k.words == leaf.words) {
                return w.say("You have kept that one already.");
            }
            let on = days::Date::today().stamp();
            let line = lines::Kept { words: leaf.words.into(), book: leaf.book, block: None, title: leaf.who.into(), author: String::new(), on };
            self.home.kept = lines::change(|all| all.insert(0, line));
            return w.say("Kept. The cat will remember it.");
        }
        if w.doc.url.starts_with("frond:lines") || w.doc.url.starts_with("frond:word/") {
            return w.say("This page is made fresh each time. Follow a link, and keep where it leads.");
        }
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
        let (author, words) = (w.doc.by.clone().unwrap_or_else(|| web::site_of(&from)), w.words());
        self.shelf.volumes.insert(0, Volume { id, title, author, file, block: 0, line: w.top as u32, at: None, page: 0, pages: 0, from, words });
        self.shelf.save();
        self.home.choose(0);
        w.say("Kept.");
    }

    /// A kept page remembers how far down it was left.
    fn sync_web(&mut self) {
        let Some(w) = &self.web else { return };
        if let Some(i) = self.shelf.find(shelf::number(&w.doc.url)) {
            self.shelf.volumes[i].line = w.top as u32;
            self.shelf.volumes[i].words = w.words();
            self.shelf.save();
        }
    }

    fn close_web(&mut self) {
        self.sync_web();
        self.web = None;
        self.step_back();
    }

    /// Follows a word out of the book being read, to a page of the other
    /// places it leads.
    fn follow(&mut self, word: String, here: String) {
        self.seeks += 1;
        let token = self.seeks;
        self.waiting = Some((token, None, 0));
        if let Some(r) = self.reader.as_mut() {
            r.asking = Some(format!("Following “{word}”…   esc  never mind"));
        }
        let (tx, volumes) = (self.tx.clone(), self.shelf.volumes.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Done::Page(token, None, thread::follow(&word, &volumes, &here)));
        });
    }

    /// Keeps a sentence from the book being read.
    fn keep_line(&mut self, words: String, block: u32) {
        let Some(r) = self.reader.as_mut() else { return };
        if self.home.kept.iter().any(|k| k.words == words) {
            return r.say("You have kept that one already.");
        }
        let mut books = self.shelf.volumes.iter().chain(&self.guests);
        let Some(v) = books.find(|v| v.id == r.id) else { return };
        let on = days::Date::today().stamp();
        let line = lines::Kept { words, book: v.id, block: Some(block), title: v.title.clone(), author: v.author.clone(), on };
        self.home.kept = lines::change(|all| all.insert(0, line));
        r.say("Kept. The cat will remember it.");
    }

    fn lamp(&mut self) {
        self.prefs.night = !self.prefs.night;
        paint::set_night(self.prefs.night);
        self.prefs.save();
    }

    fn answer(&mut self, ask: Ask) {
        // One thing is sent for at a time. Esc calls it off.
        let busy = self.web.as_ref().is_some_and(|w| w.opening.is_some());
        match ask {
            Ask::Nothing => {}
            Ask::Open(_) | Ask::Another if busy => {}
            Ask::Close => self.close_web(),
            Ask::Open(to) => match thread::at(&to) {
                Some(errand) => self.go(errand),
                None => self.send_for(Some(to), 0),
            },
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
        let Some(r) = self.reader.as_ref().filter(|r| !r.visiting) else { return };
        if let Some(i) = self.shelf.find(r.id) {
            let ((block, at), line) = (r.anchor(), r.line());
            let words = r.words();
            let v = &mut self.shelf.volumes[i];
            if !words.is_empty() {
                v.words = words;
            }
            v.block = block;
            v.line = line;
            v.at = Some(at);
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
        self.home.choose(0);
        (self.home.seeking, self.waiting) = (None, None);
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
        let id = v.id;
        if !self.on_disk(id) {
            if self.room == Room::Catalog {
                self.cat.note = Some("Its pages are gone. Sending for them again.".into());
            }
            return self.go(Errand { book: id, block: None, words: String::new() });
        }
        match Reader::open(&self.shelf.volumes[0], self.size.0, self.size.1, &self.gfx, &self.prefs) {
            Ok(r) => {
                self.step_out();
                self.reader = Some(r);
                self.room = Room::Reader;
                self.sync_place();
                self.want_pictures();
            }
            Err(_) => {
                if self.room == Room::Catalog {
                    self.room = Room::Home;
                    self.home.arrive();
                }
                self.tell("Couldn't open that book.");
            }
        }
    }

    /// Opens a book at certain words, sending for it first when it is not
    /// here.
    fn go(&mut self, errand: Errand) {
        if self.on_disk(errand.book) {
            return self.visit(&errand);
        }
        self.seeks += 1;
        let token = self.seeks;
        self.waiting = Some((token, None, 0));
        match self.web.as_mut().filter(|_| self.room == Room::Web) {
            Some(w) => w.opening = Some("Finding the page…".into()),
            None => {
                self.home.seeking = Some("Finding the page");
                self.voice = None;
            }
        }
        // A count of its own, so that a book called off adds nothing to it.
        let coming = Arc::new(AtomicU64::new(0));
        self.coming = (token, coming.clone());
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let found = catalog::fetch_book(errand.book, &coming);
            let _ = tx.send(Done::Leaf(token, errand, found));
        });
    }

    /// The last thing done before leaving. A book that was only looked
    /// into is let go, unless it is on the shelf by now, put there from
    /// this window or another.
    fn shut(&mut self) {
        self.sync_web();
        self.shelf.save();
        let shelf = Shelf::load();
        self.guests.iter().filter(|v| shelf.find(v.id).is_none()).for_each(discard);
    }

    /// Puts a book on the top of the pile, and stays on whatever was
    /// chosen, which may be a row further down now.
    fn shelve(&mut self, v: Volume) {
        let chosen = self.home.chosen(&self.shelf);
        let id = match chosen {
            Some(Row::Book(i)) => Some(self.shelf.volumes[i].id),
            _ => None,
        };
        self.shelf.volumes.retain(|o| o.id != v.id);
        self.shelf.volumes.insert(0, v);
        match (id.and_then(|id| self.shelf.find(id)), chosen) {
            (Some(i), _) => self.home.choose(i),
            (None, Some(Row::Kept)) => self.home.choose(self.shelf.volumes.len()),
            _ => {}
        }
    }

    /// Whether the file of a book is where it should be. In another
    /// window it may have been moved, or taken off the shelf.
    fn on_disk(&mut self, id: u32) -> bool {
        let is = |v: &Volume| paths::books().join(&v.file).exists();
        let Some(v) = self.volume(id) else { return false };
        if is(v) {
            return true;
        }
        let there = Shelf::load().volumes.into_iter().find(|v| v.id == id && is(v));
        let ours = self.shelf.volumes.iter_mut().chain(&mut self.guests).find(|v| v.id == id);
        match (there, ours) {
            (Some(there), Some(ours)) => {
                ours.file = there.file;
                true
            }
            _ => false,
        }
    }

    /// A book on the shelf, or one that is only being looked into.
    fn volume(&self, id: u32) -> Option<&Volume> {
        self.shelf.volumes.iter().chain(&self.guests).find(|v| v.id == id)
    }

    /// Opens a book that is here at certain words, and says whose they
    /// are.
    fn visit(&mut self, errand: &Errand) {
        let (id, words) = (errand.book, errand.words.as_str());
        self.home.find(id);
        let Some(v) = self.volume(id) else { return };
        let who = match days::known(id, words) {
            Some(leaf) => leaf.signed(),
            None if v.author.is_empty() => format!("{}.", v.title),
            None => format!("{}. {}.", v.author, v.title),
        };
        match Reader::open(v, self.size.0, self.size.1, &self.gfx, &self.prefs) {
            Ok(mut r) => {
                r.visiting = true;
                if r.seek(words, errand.block) {
                    r.sign(who);
                } else {
                    r.say("Those words are not where they were.");
                }
                self.step_out();
                self.reader = Some(r);
                self.room = Room::Reader;
            }
            Err(_) => self.tell("Couldn't open that book."),
        }
    }

    /// A page was turned. Someone who only looked into a book they had
    /// begun keeps their old place in it until they have read on a while.
    fn turned(&mut self) {
        let Some(r) = self.reader.as_mut() else { return };
        if r.visiting {
            let begun = self.shelf.volumes.iter().any(|v| v.id == r.id && v.page > 0);
            if begun && r.turns < SETTLED {
                return;
            }
            r.visiting = false;
            let id = r.id;
            let Some(v) = self.volume(id).cloned() else { return };
            self.guests.retain(|v| v.id != id);
            self.shelve(v);
            // The same book may still be open where the way here began.
            // This is the place in it now, and that one is only a visit.
            for behind in &mut self.trail {
                if let Behind::Book(r) = behind
                    && r.id == id
                {
                    (r.visiting, r.turns) = (true, 0);
                }
            }
            self.want_pictures();
        }
        self.sync_place();
    }

    fn got_leaf(&mut self, token: u64, errand: Errand, res: Result<String, String>) {
        let id = errand.book;
        let wanted = self.waiting.take_if(|w| w.0 == token).is_some();
        if wanted {
            self.arrived();
        }
        match res {
            Ok(file) => {
                // One called off while it was on its way is kept by, in
                // case it is asked for again.
                match self.shelf.volumes.iter_mut().chain(&mut self.guests).find(|v| v.id == id) {
                    Some(v) => v.file = file,
                    None => self.guests.push(volume(id, file, self.catalog.as_ref())),
                }
                match self.shelf.find(id).filter(|_| errand.words.is_empty()) {
                    _ if !wanted => {}
                    // No words in particular: the place it was left at.
                    Some(i) => self.open(i),
                    None => self.visit(&errand),
                }
            }
            Err(_) if wanted => match days::known(id, &errand.words) {
                // Who it was is no secret to frond, book or no book.
                Some(leaf) => {
                    self.home.find(id);
                    self.tell(&format!("{}. The book is out of reach just now.", leaf.who));
                }
                None => self.tell("Couldn't get that book. Check your connection."),
            },
            Err(_) => {}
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
            // The book on screen is opened again with its pictures in it,
            // and so is any copy left open on the way here.
            let left = self.trail.iter_mut().filter_map(|b| match b {
                Behind::Book(r) => Some(r),
                Behind::Page(_) => None,
            });
            for old in left.chain(self.reader.as_mut()).filter(|r| r.id == id) {
                if let Ok(mut new) = Reader::open(&self.shelf.volumes[i], self.size.0, self.size.1, &self.gfx, &self.prefs) {
                    new.take_over(old);
                    *old = new;
                }
            }
            self.sync_place();
        }
        let left = self.trail.iter_mut().filter_map(|b| match b {
            Behind::Book(r) => Some(r),
            Behind::Page(_) => None,
        });
        left.chain(self.reader.as_mut()).filter(|r| r.id == id).for_each(|r| r.fetching = false);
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
        (self.home.seeking, self.waiting) = (None, None);
        self.room = Room::Catalog;
        self.cat.arrive();
        if self.cat.busy.is_some() || self.cat.renewing {
            return;
        }
        if self.catalog.is_none() && Catalog::exists() {
            self.catalog = Catalog::load().ok();
            self.cat.research(self.catalog.as_ref());
        }
        // An old copy goes on being used while a newer one is on its way.
        let send_for: fn() -> Result<Catalog, String> = match &self.catalog {
            Some(c) if !c.stale() => return,
            Some(_) => {
                self.cat.renewing = true;
                Catalog::renew
            }
            None => {
                self.cat.busy = Some(Busy::Catalog);
                Catalog::fetch
            }
        };
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Done::Catalog(send_for()));
        });
    }

    fn request(&mut self) {
        let Some(cat) = &self.catalog else {
            self.enter_catalog();
            return;
        };
        if self.cat.follow(Some(cat), self.size.1) {
            return;
        }
        let Some(&ci) = self.cat.results.get(self.cat.sel) else { return };
        let id = cat.cards[ci].id;
        if let Some(i) = self.shelf.find(id) {
            self.open(i);
            return;
        }
        self.cat.busy = Some(Busy::Book);
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Done::Book(id, catalog::fetch_book(id, &AtomicU64::new(0))));
        });
    }

    fn on_done(&mut self, d: Done) {
        match d {
            Done::Pictures(id, res) => self.got_pictures(id, res),
            Done::Leaf(token, errand, res) => self.got_leaf(token, errand, res),
            Done::Words(id, words) => {
                if let Some(i) = self.shelf.find(id).filter(|&i| self.shelf.volumes[i].words.is_empty()) {
                    self.shelf.volumes[i].words = words;
                    self.shelf.save();
                }
            }
            Done::Page(token, suit, found) => self.got_page(token, suit, found),
            Done::Pic(serial, ix, art) => {
                if let Some(w) = self.web.as_mut().filter(|w| w.doc.serial == serial) {
                    w.got_pic(ix, art);
                    self.owed = self.owed.saturating_sub(1);
                }
            }
            Done::Catalog(res) => {
                let renewing = std::mem::take(&mut self.cat.renewing);
                if !renewing {
                    self.cat.busy = None;
                }
                match res {
                    Ok(c) => {
                        self.cat.renew(self.catalog.as_ref(), &c);
                        self.catalog = Some(c);
                    }
                    // Nobody knew it was on its way, so nobody is told.
                    Err(_) if renewing => {}
                    Err(_) => {
                        self.cat.note = Some("Couldn't download the catalog. Press enter to try again.".into());
                    }
                }
            }
            Done::Book(id, res) => {
                self.cat.busy = None;
                match res {
                    Ok(file) => {
                        if self.shelf.find(id).is_none() {
                            self.guests.retain(|v| v.id != id);
                            self.shelve(volume(id, file, self.catalog.as_ref()));
                            self.shelf.save();
                        }
                        if self.room == Room::Catalog {
                            if let Some(i) = self.shelf.find(id) {
                                self.open(i);
                            }
                        } else {
                            self.say("Book added.");
                            self.read_ahead();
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
            Room::Reader if k.code == KeyCode::Esc && self.waiting.is_some() => {
                self.waiting = None;
                self.arrived();
            }
            Room::Reader => {
                let act = match self.reader.as_mut() {
                    Some(r) => r.key(k, &mut self.prefs),
                    None => Act::Close,
                };
                self.act(act);
            }
        }
    }

    /// Does what the reader asks of the house.
    fn act(&mut self, act: Act) {
        match act {
            Act::None => {}
            Act::Turned => self.turned(),
            Act::Close => {
                self.sync_place();
                self.reader = None;
                self.step_back();
            }
            Act::Follow(word, here) => self.follow(word, here),
            Act::Keep(words, block) => self.keep_line(words, block),
        }
    }

    fn door_key(&mut self, k: KeyEvent) {
        let rows = self.home.rows(&self.shelf);
        let chosen = self.home.chosen(&self.shelf);
        // While a page is being looked for, the keys that would go
        // somewhere else wait, and esc calls it off.
        if self.home.seeking.is_some() {
            match k.code {
                KeyCode::Esc => {
                    (self.home.seeking, self.waiting) = (None, None);
                    return;
                }
                KeyCode::Enter | KeyCode::Delete | KeyCode::Char(' ' | 'o' | 's' | '/' | 'x' | 'r') => return,
                _ => {}
            }
        }
        if self.home.confirm {
            match (k.code, chosen) {
                (KeyCode::Char('y' | 'Y'), Some(Row::Book(i))) => {
                    let v = self.shelf.volumes.remove(i);
                    discard(&v);
                    self.shelf.save();
                    self.home.sel = self.home.sel.min(self.home.rows(&self.shelf).saturating_sub(1));
                }
                (KeyCode::Char('y' | 'Y'), Some(Row::Kept)) => self.home.let_go(&self.shelf),
                _ => {}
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
                if self.home.sel + 1 < rows {
                    self.home.sel += 1;
                }
                self.home.glanced = Some(Instant::now());
            }
            KeyCode::Left | KeyCode::Right => {
                if let Some(row) = chosen {
                    self.home.turn(row, k.code == KeyCode::Right);
                    self.home.glanced = Some(Instant::now());
                }
            }
            KeyCode::Enter | KeyCode::Char(' ') | KeyCode::Char('o') => match chosen {
                Some(Row::Book(i)) => self.open(i),
                Some(Row::Today) => {
                    if let Some(l) = self.home.leaf() {
                        self.go(Errand { book: l.book, block: None, words: l.words.to_string() });
                    }
                }
                Some(Row::Kept) => {
                    let all = thread::commonplace(&self.home.kept);
                    if let Some(doc) = page::Doc::read(&all.url, &all.bytes) {
                        self.show(doc, None);
                    }
                }
                None => {}
            },
            KeyCode::Char('s') | KeyCode::Char('/') => self.enter_catalog(),
            KeyCode::Char('r') => self.send_for(None, 0),
            KeyCode::Char('p') => self.home.stroke(&self.shelf),
            KeyCode::Char('?') => self.say("p  stroke the cat   d  day or night   ← →  turn a leaf"),
            // The lamp, which the reader has under the same key.
            KeyCode::Char('d') => self.lamp(),
            KeyCode::Char('x') | KeyCode::Delete => {
                if matches!(chosen, Some(Row::Book(_) | Row::Kept)) {
                    self.home.confirm = true;
                }
            }
            KeyCode::Char('q') | KeyCode::Esc => self.quit = true,
            _ => {}
        }
    }

    /// The mouse, at the door and in the catalog. A title under it is
    /// the one chosen, a click opens it, and the wheel moves along the
    /// list. In a book the mouse is left to the terminal, except to point
    /// at a word.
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
                        Some(Touch::Cat) => self.home.stroke(&self.shelf),
                        Some(Touch::Row(i)) if self.home.free() => {
                            self.home.sel = i;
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
            Room::Reader => {
                let (cols, rows) = self.size;
                let act = self.reader.as_mut().map_or(Act::None, |r| r.mouse(m, cols, rows));
                self.act(act);
            }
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
        let n = self.cat.choices(self.size.1);
        let per = CatRoom::per_page(self.size.1);
        self.cat.sel = self.cat.sel.min(n.saturating_sub(1));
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
    // Given an address to begin with, frond goes straight there.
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
        // can be marked, until a word is being pointed at.
        if mouse != (app.room != Room::Reader || app.reader.as_ref().is_some_and(|r| r.pointing())) {
            mouse = !mouse;
            if mouse { execute!(out, EnableMouseCapture)? } else { execute!(out, DisableMouseCapture)? }
        }
        if app.room == Room::Home {
            app.home.tick(sz.width, sz.height);
        }
        if app.room == Room::Catalog {
            app.cat.tick(app.catalog.as_ref());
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
            // While the words come up, often enough to look like ink, and
            // after that often enough for the cat to blink.
            Room::Home if app.home.inking() => Some(Duration::from_millis(33)),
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
                let hint = app.reader.as_ref().and_then(|r| r.stir()).map(|d| d + Duration::from_millis(30));
                let jobs = (app.jobs > 0 || app.waiting.is_some()).then_some(Duration::from_millis(150));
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
    app.shut();
    Ok(())
}

/// For looking at how a book falls into pages without opening the door.
fn dump(args: &[String]) -> io::Result<()> {
    let Some(path) = args.first() else {
        eprintln!("usage: frond --dump FILE [measure] [lines] [first-page] [last-page] [--loose]");
        return Ok(());
    };
    let num = |i: usize, d: usize| args.get(i).and_then(|s| s.parse().ok()).unwrap_or(d);
    let file = std::path::Path::new(path);
    let book = book::Book::open(file).map_err(io::Error::other)?;
    let base = file.parent().unwrap_or(std::path::Path::new(".")).to_path_buf();
    let aspect = args.iter().any(|a| a == "--images").then_some(0.5);
    let loose = args.iter().any(|a| a == "--loose");
    let laid = layout::lay_out(&book, num(1, 60), num(2, 30), loose, &reader::fit_for(&base, aspect), None);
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
            println!("{:?}", catalog::fetch_archive(id).or_else(|_| catalog::fetch_book(id, &AtomicU64::new(0))));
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
        // What was written on this day, for the top of a new terminal.
        Some("today") => {
            let date = days::Date::today();
            let leaves = date.leaves();
            if !leaves.is_empty() {
                // Another of them each time, and whose it is only once
                // that has been found out.
                let leaf = &leaves[dice::Dice::new().roll(0, leaves.len() as i32 - 1) as usize];
                let known = prefs::found(&date.stamp()).contains(&leaf.book);
                println!();
                paint::set(leaf.words, 64, 12).iter().for_each(|l| println!("  {l}"));
                println!("\n  {}\n", if known { leaf.told() } else { leaf.riddle(64) });
            }
            return Ok(());
        }
        Some("--help") | Some("-h") => {
            println!("frond          opens the door");
            println!("frond today    prints a few lines written on this day, for the top of a new terminal");
            println!("frond ADDRESS  opens a page from the web");
            println!("\nEverything else is inside. The keys are named along the bottom, and ? names the rest.");
            return Ok(());
        }
        Some("--version") | Some("-V") => {
            println!("frond {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        _ => {}
    }
    let gfx = Gfx::start();
    let mut term = ratatui::init();
    // If frond falls over, the terminal gets its mouse back. Something that
    // goes wrong off to one side is no reason to shut the door.
    let fallen = std::panic::take_hook();
    let main = std::thread::current().id();
    std::panic::set_hook(Box::new(move |info| {
        if std::thread::current().id() == main {
            let _ = execute!(io::stdout(), DisableMouseCapture);
            fallen(info);
        }
    }));
    let first = args.get(1).filter(|a| a.starts_with("http://") || a.starts_with("https://")).cloned();
    let res = run(&mut term, gfx, first);
    let _ = execute!(io::stdout(), DisableMouseCapture);
    ratatui::restore();
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A shelf with books on it, each of forty chapters, and a door to
    /// come in by.
    fn house(name: &str, books: &[u32]) -> (App, std::path::PathBuf) {
        let dir = paths::tests::move_in(name);
        books.iter().for_each(|&id| print(id));
        let volumes: Vec<Volume> = books.iter().map(|&id| volume(id, format!("{id}.html"), None)).collect();
        std::fs::write(paths::shelf(), serde_json::json!({ "volumes": volumes }).to_string()).unwrap();
        (App::new(Gfx::none()), dir)
    }

    fn print(id: u32) {
        let chapter = |i: i32| format!("<h2>CHAPTER {i}</h2><p>In chapter {i} of book {id} there is a lantern.</p>");
        std::fs::write(paths::books().join(format!("{id}.html")), (1..=40).map(chapter).collect::<String>()).unwrap();
    }

    fn press(app: &mut App, keys: &str) {
        for c in keys.chars() {
            let code = if c == '\n' { KeyCode::Enter } else { KeyCode::Char(c) };
            app.key(KeyEvent::new(code, KeyModifiers::NONE));
        }
    }

    fn lantern(id: u32, chapter: i32) -> Errand {
        Errand { book: id, block: None, words: format!("In chapter {chapter} of book {id} there is a lantern.") }
    }

    fn page(app: &App, id: u32) -> usize {
        app.shelf.volumes[app.shelf.find(id).unwrap()].page
    }

    #[test]
    fn a_visit_moves_nothing_until_you_read_on() {
        let (mut app, dir) = house("visit", &[1, 2]);
        app.open(1);
        press(&mut app, "          ");
        let place = page(&app, 2);
        assert!(place >= 10);
        // Out of the book, to another place in the same one, and a look
        // over the page.
        app.go(lantern(2, 30));
        press(&mut app, "  ");
        assert_eq!(page(&app, 2), place);
        press(&mut app, "      ");
        let there = page(&app, 2);
        assert!(there > 30, "{there}");
        // The first copy is still open on the way home, and changes nothing.
        press(&mut app, "qq");
        assert!(app.room == Room::Home);
        assert_eq!(page(&app, 2), there);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_book_only_looked_into_goes_when_leaf_closes() {
        let (mut app, dir) = house("guest", &[1]);
        let mut other = App::new(Gfx::none());
        for app in [&mut app, &mut other] {
            for id in [7, 8] {
                print(id);
                app.waiting = Some((1, None, 0));
                app.got_leaf(1, lantern(id, 5), Ok(format!("{id}.html")));
                assert!(app.room == Room::Reader && app.shelf.find(id).is_none());
            }
        }
        // The second was read on in here, and only looked at there.
        press(&mut app, " ");
        assert_eq!(app.shelf.find(8), Some(0));
        other.shut();
        app.shut();
        let on_disk = |id: u32| dir.join(format!("books/{id}.html")).exists();
        assert!(on_disk(1) && on_disk(8) && !on_disk(7));
        assert_eq!(Shelf::load().volumes.iter().map(|v| v.id).collect::<Vec<_>>(), [8, 1]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_book_arriving_does_not_change_what_is_being_removed() {
        let (mut app, dir) = house("remove", &[1, 2, 3]);
        app.home.choose(1);
        press(&mut app, "x");
        print(9);
        app.on_done(Done::Book(9, Ok("9.html".into())));
        press(&mut app, "y");
        assert_eq!(app.shelf.volumes.iter().map(|v| v.id).collect::<Vec<_>>(), [9, 1, 3]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn asking_twice_sends_for_one_thing() {
        let (mut app, dir) = house("twice", &[1]);
        let page = |url: &str| page::Doc::read(url, b"<html><body><a href=\"frond:1?in%20chapter%203\">On</a></body></html>").unwrap();
        app.show(page("frond:day/1"), None);
        app.web.as_mut().unwrap().opening = Some("Looking for something…".into());
        (app.seeks, app.waiting) = (5, Some((5, None, 0)));
        app.answer(Ask::Another);
        app.answer(Ask::Open("http://example.org/".into()));
        assert_eq!((app.seeks, app.waiting.is_some()), (5, true));
        app.answer(Ask::Stop);
        assert!(app.waiting.is_none());
        app.answer(Ask::Open("frond:1?in%20chapter%203".into()));
        assert!(app.room == Room::Reader);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_book_whose_pages_are_gone_is_known_to_be() {
        let (mut app, dir) = house("gone", &[1, 2]);
        std::fs::remove_file(dir.join("books/1.html")).unwrap();
        std::fs::create_dir_all(dir.join("books/2")).unwrap();
        std::fs::rename(dir.join("books/2.html"), dir.join("books/2/2.html")).unwrap();
        assert!(!app.on_disk(1) && !app.on_disk(2));
        // Another window has said where the second went.
        let mut there = Shelf::load();
        there.volumes[1].file = "2/2.html".into();
        there.save();
        assert!(!app.on_disk(1) && app.on_disk(2));
        app.open(1);
        assert!(app.room == Room::Reader);
        let _ = std::fs::remove_dir_all(dir);
    }
}
