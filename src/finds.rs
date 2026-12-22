use crate::dice::Dice;
use crate::net::{self, Fetched};
use crate::page::{Doc, esc, hang};
use crate::paint::width;
use crate::{days, shelf, thread, web, webroom};
use serde_json::Value;
use std::sync::{Arc, mpsc};
use std::time::Duration;

/// How long the first choice has to itself before the others are asked
/// too.
const PATIENCE: Duration = Duration::from_secs(5);
/// How many seconds a museum or a library is given to answer.
const SOON: u64 = 7;

/// The kinds of thing that may be handed over when something is asked
/// for and nothing is named.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Suit {
    HandMade,
    Picture,
    Poem,
    Day,
}

/// The suits that frond sets a page for itself. A new one is named above
/// and here, and `deal` says what brings it.
const COMPOSED: [Suit; 3] = [Suit::Picture, Suit::Poem, Suit::Day];

impl Suit {
    fn deal(self, room: &Room) -> Result<Fetched, String> {
        match self {
            Suit::HandMade => hand_made(),
            Suit::Picture => picture(room),
            Suit::Poem => poem(room),
            Suit::Day => Ok(day(room)),
        }
    }
}

/// The columns and rows of page there are to fill, and the shape of a
/// cell, width over height.
struct Room {
    cols: usize,
    rows: usize,
    shape: f32,
}

/// Something unasked for: half the time a page someone made by hand, and
/// otherwise a page set here for a thing worth looking at. `last` is the
/// suit dealt before this one, `size` the window, and `shape` that of its
/// cells where pictures can be shown as themselves.
pub fn surprise(last: Option<Suit>, size: (u16, u16), shape: Option<f32>) -> Result<(Suit, Fetched), String> {
    let (cols, rows) = webroom::page_in(size.0, size.1);
    let room = Room { cols, rows, shape: shape.unwrap_or(0.5) };
    if let Some(suit) = insisted() {
        return suit.deal(&room).map(|found| (suit, found));
    }
    let first = choose(last, &mut Dice::new());
    first_to_come(first, last, PATIENCE, move |suit| suit.deal(&room))
}

/// For looking at one suit over and over: FROND_SUIT=poem frond.
fn insisted() -> Option<Suit> {
    let name = std::env::var("FROND_SUIT").ok()?.to_ascii_lowercase();
    COMPOSED.into_iter().chain([Suit::HandMade]).find(|s| format!("{s:?}").to_ascii_lowercase() == name)
}

/// A page from behind the door. One that only sends its visitor on
/// somewhere else is followed there, since the place may be gone, and it
/// is not too late to deal another suit.
fn hand_made() -> Result<Fetched, String> {
    let mut found = web::stumble()?;
    for _ in 0..3 {
        match Doc::read(&found.url, &found.bytes).ok_or("not a page")?.refresh {
            Some(on) => found = web::open(&on)?,
            None => break,
        }
    }
    Ok(found)
}

/// The toss of a coin for a hand-made page, and otherwise any suit but
/// the one that came last.
fn choose(last: Option<Suit>, dice: &mut Dice) -> Suit {
    let others: Vec<Suit> = COMPOSED.into_iter().filter(|s| Some(*s) != last).collect();
    if others.is_empty() || dice.roll(0, 1) == 0 {
        return Suit::HandMade;
    }
    others[dice.roll(0, others.len() as i32 - 1) as usize]
}

/// Sends for the first choice. If it fails, or keeps the reader waiting,
/// the suits that did not come last time are sent for too, and whichever
/// is first will do. A day needs no sending for, and would always be
/// first, so it is held back for when nothing else is to be had.
fn first_to_come<T: Send + 'static>(
    first: Suit,
    last: Option<Suit>,
    patience: Duration,
    deal: impl Fn(Suit) -> Result<T, String> + Send + Sync + 'static,
) -> Result<(Suit, T), String> {
    let deal = Arc::new(deal);
    let (tx, rx) = mpsc::channel();
    let ask = |suit: Suit| {
        let (tx, deal) = (tx.clone(), deal.clone());
        std::thread::spawn(move || {
            let _ = tx.send((suit, deal(suit)));
        });
    };
    ask(first);
    let mut owed = 1;
    let new = |s: &Suit| ![first, Suit::Day].contains(s) && Some(*s) != last;
    let mut others = Some(COMPOSED.into_iter().filter(new).chain((first != Suit::HandMade).then_some(Suit::HandMade)));
    while owed > 0 {
        match rx.recv_timeout(patience) {
            Ok((suit, Ok(found))) => return Ok((suit, found)),
            Ok((_, Err(_))) => owed -= 1,
            Err(_) if others.is_none() => break,
            Err(_) => {}
        }
        for suit in others.take().into_iter().flatten() {
            ask(suit);
            owed += 1;
        }
    }
    deal(Suit::Day).map(|found| (Suit::Day, found))
}

/// A line of a stranger's words with the spaces put right and anything
/// that is not for reading left out.
fn plain(s: &str) -> String {
    let clean: String = s.chars().map(|c| if c.is_whitespace() { ' ' } else { c }).filter_map(web::plain).collect();
    clean.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Words that came with marks in them, as a page has: the words alone,
/// and the same made ready to be set, where italics are the only marks
/// that are kept.
fn unmark(s: &str) -> (String, String) {
    let whole = curl(&s.replace("&quot;", "\"").replace("&#39;", "'"));
    let (mut words, mut set, mut leaning) = (String::new(), String::new(), false);
    let say = |words: &mut String, set: &mut String, s: &str| {
        let s = s.replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&");
        let s: String = s.chars().filter_map(|c| if c.is_whitespace() { Some(' ') } else { web::plain(c) }).collect();
        words.push_str(&s);
        set.push_str(&esc(&s));
    };
    let mut rest = whole.as_str();
    while let Some(at) = rest.find('<') {
        let mark = rest[at + 1..].starts_with(|c: char| c == '/' || c.is_ascii_alphabetic());
        let Some(end) = rest[at..].find('>').filter(|_| mark) else {
            say(&mut words, &mut set, &rest[..=at]);
            rest = &rest[at + 1..];
            continue;
        };
        say(&mut words, &mut set, &rest[..at]);
        let name = rest[at + 1..at + end].split([' ', '/']).find(|s| !s.is_empty()).unwrap_or("").to_ascii_lowercase();
        let closes = rest[at + 1..].starts_with('/');
        if matches!(name.as_str(), "i" | "em") && leaning == closes {
            set.push_str(if closes { "</i>" } else { "<i>" });
            leaning = !closes;
        } else if matches!(name.as_str(), "br" | "p" | "li") {
            say(&mut words, &mut set, " ");
        }
        rest = &rest[at + end + 1..];
    }
    say(&mut words, &mut set, rest);
    if leaning {
        set.push_str("</i>");
    }
    let tidy = |s: String| s.split_whitespace().collect::<Vec<_>>().join(" ");
    (tidy(words), tidy(set))
}

/// A page to be shown in the middle of the window, for something `by`
/// somebody. `paint` says what colours it is in, if it is not to be on
/// frond's own paper.
fn sheet(title: &str, by: &str, paint: &str, body: &str) -> String {
    format!(
        "<!doctype html>\n<html><head><meta charset=\"utf-8\"><title>{}</title><meta name=\"by\" content=\"{}\"></head>\n\
         <body {paint} style=\"min-height:100vh;align-content:center\">\n{body}\n</body></html>\n",
        esc(title), esc(by)
    )
}

// A picture, from the open collection of the Cleveland Museum of Art.

const MUSEUM: &str = "https://openaccess-api.clevelandart.org/api/artworks/?cc0=1&has_image=1&limit=6\
&fields=title,creators,culture,creation_date,technique,did_you_know,description,url,images,share_license_status";

/// The drawers a picture may come out of, how far into each to reach, and
/// how often it is opened. The museum keeps the works it has the most to
/// say about at the front of every list, and those are the ones that
/// reward looking.
const DRAWERS: [(&str, i32, usize); 7] = [
    ("Painting&currently_on_view=1", 400, 5),
    ("Painting", 1600, 4),
    ("Print", 680, 5),
    ("Drawing", 400, 2),
    ("Photograph", 350, 2),
    ("Textile", 180, 1),
    ("Tapestry", 30, 1),
];

/// Words in a title that give away a scrap, a page of writing, the back
/// of something, or a sketch too faint to be seen across a room.
const DUDS: [&str; 10] = [
    " verso ", " fragment", " folio", " text ", " inscription", " calligraph", " manuscript of ", " mummy bundle ",
    " pianta ", " album of daoist ",
];

/// The paint on the walls: soot, green, oxblood, slate. All dark, so that
/// the picture is the brightest thing in the room.
const WALLS: [&str; 4] = ["#1b1916", "#161c19", "#201615", "#161a20"];

/// Opens a drawer somewhere, and hangs the first thing in it that will do.
fn picture(room: &Room) -> Result<Fetched, String> {
    let mut dice = Dice::new();
    for _ in 0..4 {
        let drawers: Vec<_> = DRAWERS.iter().flat_map(|d| std::iter::repeat_n(d, d.2)).collect();
        let (kind, deep, _) = drawers[dice.roll(0, drawers.len() as i32 - 1) as usize];
        let found = net::fetch(&format!("{MUSEUM}&type={kind}&skip={}", dice.roll(0, *deep)), 1 << 20, SOON)?;
        let Ok(answer) = serde_json::from_slice::<Value>(&found.bytes) else { continue };
        if let Some(work) = answer["data"].as_array().into_iter().flatten().find_map(Work::read) {
            return Ok(Fetched { url: work.url.clone(), bytes: work.page(room).into_bytes() });
        }
    }
    Err("nothing worth hanging".into())
}

/// A work of art, and what its label says.
struct Work {
    title: String,
    /// Who made it, and when and where they lived. Where nobody knows,
    /// the first is where it was made.
    maker: String,
    life: String,
    made: String,
    note: Option<String>,
    url: String,
    image: String,
    dots: (usize, usize),
}

impl Work {
    /// Reads what the museum sent, if it is a thing worth hanging.
    fn read(v: &Value) -> Option<Work> {
        let text = |v: &Value| unmark(v.as_str().unwrap_or(""));
        let open = v["share_license_status"] == "CC0";
        let title = text(&v["title"]).0.replace(" (recto)", "");
        let low = format!(" {} ", title.to_lowercase().split(|c: char| !c.is_alphanumeric()).collect::<Vec<_>>().join(" "));
        if !open || title.is_empty() || title.chars().count() > 110 || DUDS.iter().any(|d| low.contains(d)) {
            return None;
        }
        let web = &v["images"]["web"];
        let number = |v: &Value| v.as_str().and_then(|s| s.parse().ok()).or(v.as_u64().map(|n| n as usize));
        let dots = (number(&web["width"])?, number(&web["height"])?);
        let slim = dots.0 as f32 / dots.1.max(1) as f32;
        let good = |s: &&str| s.starts_with("https://") && web::allowed(MUSEUM, s) && !s.contains(char::is_whitespace);
        let secure = |v: &Value| v.as_str().filter(good).map(str::to_string);
        if !(0.45..=2.4).contains(&slim) || dots.0.min(dots.1) < 300 {
            return None;
        }
        // The best line is most often what the museum's own people like
        // to tell visitors.
        let (known, more) = (text(&v["did_you_know"]).1, text(&v["description"]).1);
        if known.is_empty() && more.is_empty() {
            return None;
        }
        let note = if known.is_empty() || width(&known) > 270 { opening(&more) } else { Some(known) };
        let who = &v["creators"][0];
        let (name, life) = (text(&who["name"]).0, text(&who["origin"]).0);
        let how = text(&who["qualifier"]).0;
        let (maker, life) = if name.is_empty() || life.is_empty() {
            (text(&v["culture"][0]).0, String::new())
        } else {
            let name = if how.is_empty() { name } else { first_up(&format!("{how} {name}")) };
            (name, life.trim_start_matches('(').trim_end_matches(')').to_string())
        };
        // The long account of how a thing was made is for the archive.
        let of = text(&v["technique"]).0;
        let of = if width(&of) > 48 { of.split([';', '(']).next().unwrap_or("").trim() } else { &of };
        let made: Vec<String> = [first_up(of), text(&v["creation_date"]).0].into_iter().filter(|s| !s.is_empty()).collect();
        Some(Work { title, maker, life, made: made.join(", "), note, url: secure(&v["url"])?, image: secure(&web["url"])?, dots })
    }

    /// The label, with a line for each thing it says or with the things
    /// that belong together run together.
    fn label(&self, narrow: bool) -> String {
        // A date that is only about right is kept in one piece.
        let quiet = |s: &str| format!("<font color=\"#988c7a\">{}</font>", esc(&s.replace("c. ", "c.\u{a0}")));
        let mut out = format!("<b><font color=\"#f2e8d5\">{}</font></b>", esc(&self.title));
        let mut line = |s: String| out.push_str(&format!("<br>\n{s}"));
        if narrow {
            line(esc(&self.maker));
            [&self.life, &self.made].into_iter().filter(|s| !s.is_empty()).for_each(|s| line(quiet(s)));
        } else {
            let life = if self.life.is_empty() { String::new() } else { quiet(&format!(" ({})", self.life)) };
            line(format!("{}{life}", esc(&self.maker)));
            line(quiet(&self.made));
        }
        if let Some(note) = &self.note {
            out.push_str(&format!("\n<p>{note}</p>"));
        }
        // The museum's own page for the work is what this one stands in
        // for, and has its address. The link goes there by the other name
        // the museum answers to, so that it is seen to lead somewhere.
        let there = self.url.replacen("https://clevelandart", "https://www.clevelandart", 1);
        out.push_str(&format!("\n<p><a href=\"{}\"><font color=\"#988c7a\">Cleveland Museum of Art</font></a></p>", esc(&there)));
        out
    }

    /// The label beside the picture or beneath it, whichever leaves the
    /// picture the larger.
    fn page(&self, room: &Room) -> String {
        let beside = |w: usize| (w, format!("<td width=\"{}\" valign=\"bottom\">{}</td>", w * 8, self.label(true)));
        let tall = |w: usize, cell: &str| Doc::parse(&self.url, format!("<table><tr>{cell}</tr></table>")).lay_out(w).rows.len();
        let high = room.rows.saturating_sub(2);
        let size = |cols: usize, rows: usize| hang(self.dots, (cols, rows), room.shape);
        let img = |clear: usize| {
            format!(
                "<img src=\"{}\" width=\"{}\" height=\"{}\" alt=\"The picture did not come.\" style=\"max-height:calc(100vh - {clear}em)\">",
                esc(&self.image), self.dots.0, self.dots.1
            )
        };
        // Beneath it, the label is set across the middle, and is drawn in
        // as far as it will go without another line, so that no word is
        // left on a line alone.
        let caption = |w: usize| format!("<td width=\"{}\" align=\"center\">{}</td>", w * 8, self.label(false));
        let widest = room.cols.saturating_sub(6).clamp(20, 70);
        let lines = tall(widest, &caption(widest));
        let under = caption((widest / 2..widest).find(|w| tall(*w, &caption(*w)) == lines).unwrap_or(widest));
        let clear = lines + 3;
        let below = size(room.cols, room.rows.saturating_sub(clear));
        // Beside it, the label is as wide as it can be without taking
        // anything from the picture, and no taller than the window.
        let area = |s: (usize, usize)| s.0 * s.1;
        let side = [28, 32, 36]
            .into_iter()
            .map(beside)
            .filter(|(w, cell)| room.cols > w + 12 && tall(*w, cell) <= high)
            .map(|(w, cell)| (area(size(room.cols - w - 8, high)), cell))
            .max_by_key(|(most, _)| *most)
            .filter(|(most, _)| *most >= area(below));
        let body = match side {
            Some((_, cell)) => {
                // The empty cells keep things a little way off from one
                // another, and from the sides.
                format!("<table align=\"center\"><tr><td></td><td align=\"right\">{}</td><td></td>\n{cell}<td></td></tr></table>", img(2))
            }
            None => format!("<div align=\"center\">{}</div><br>\n<table align=\"center\"><tr>{under}</tr></table>", img(clear)),
        };
        let wall = WALLS[shelf::number(&self.url) as usize % WALLS.len()];
        let by = if self.life.is_empty() { "" } else { &self.maker };
        sheet(&self.title, by, &format!("bgcolor=\"{wall}\" text=\"#cfc4b0\""), &body)
    }
}

/// The same words with a capital to begin them.
fn first_up(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |first| first.to_uppercase().chain(c).collect())
}

/// As many whole sentences from the front of something as make a label:
/// two at the most, and none if even the first goes on too long.
fn opening(s: &str) -> Option<String> {
    let mut best = None;
    let mut seen = 0;
    for (at, _) in s.match_indices(['.', '?', '!']) {
        let (so_far, rest) = s.split_at(at + 1);
        // A stop after a short word is as likely to mark a name cut
        // short, or a date that is only about right.
        let word = so_far.trim_end_matches('.').rsplit([' ', '(', '.']).next().unwrap_or("");
        let ends = rest.is_empty() || rest.starts_with(' ') && rest.trim_start().starts_with(|c: char| c.is_uppercase() || "“\"<".contains(c));
        if !ends || word.chars().count() < 4 && !word.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if width(so_far) > 240 || seen == 2 {
            break;
        }
        // Italics opened in one sentence and closed in the next.
        if so_far.matches("<i>").count() == so_far.matches("</i>").count() {
            best = Some(so_far.to_string());
            seen += 1;
        }
    }
    best
}

// A poem, from the ones PoetryDB keeps.

/// Turns up a few poems, and sets the first that will do.
fn poem(room: &Room) -> Result<Fetched, String> {
    for _ in 0..4 {
        // A few at a time, since most will do. Any one of them may turn
        // out to be a whole book of Paradise Lost.
        let found = net::fetch("https://poetrydb.org/random/3", 2 << 20, SOON)?;
        let Ok(Value::Array(some)) = serde_json::from_slice::<Value>(&found.bytes) else { continue };
        if let Some(poem) = some.iter().find_map(|v| Poem::read(v).filter(|p| p.suits(room))) {
            return Ok(Fetched { url: poem.url.clone(), bytes: poem.page().into_bytes() });
        }
    }
    Err("no poem would fit".into())
}

/// Where a poem can be had whole. Only the pages frond makes for itself can
/// ask for this.
pub fn whole(poem: &Value) -> Option<String> {
    Poem::read(poem).map(|p| format!("frond:poem?{}", web::coded(&p.url)))
}

/// The poem that such an address stands for, however long it is.
pub fn read_whole(to: &str) -> Option<Result<Fetched, String>> {
    let url = web::decoded(to.strip_prefix("frond:poem?")?)?;
    let read = || {
        let url = Some(&url).filter(|u| u.starts_with("https://poetrydb.org/")).ok_or("no such poem")?;
        let found = net::fetch(url, 2 << 20, 2 * SOON)?;
        let some = serde_json::from_slice::<Value>(&found.bytes).map_err(|e| e.to_string())?;
        let poem = some.as_array().into_iter().flatten().find_map(Poem::read).ok_or("the poem was not there")?;
        Ok(Fetched { url: poem.url.clone(), bytes: poem.page().into_bytes() })
    };
    Some(read())
}

/// A poem, made ready to be set.
struct Poem {
    /// What it goes by, and what is to be set at its head, which is
    /// nothing if it only goes by its own first line.
    title: String,
    head: Option<String>,
    poet: String,
    lines: Vec<String>,
    url: String,
}

/// How wide a line of verse is, the marks for italics not counted.
fn breadth(line: &str) -> usize {
    width(line) - line.matches('_').count()
}

impl Poem {
    /// Reads a poem, if it came through in one piece.
    fn read(v: &Value) -> Option<Poem> {
        let filed = v["title"].as_str()?;
        let title = plain(filed).trim_end_matches([',', ';', ':', ' ']).to_string();
        let poet = plain(v["author"].as_str()?);
        let raw: Vec<&str> = v["lines"].as_array()?.iter().filter_map(Value::as_str).collect();
        let lines = clean(&raw)?;
        if title.is_empty() {
            return None;
        }
        // Two poems may share a poet and a title, but hardly ever a
        // length as well. The library can only be asked for the lengths
        // it has written down as words, and its own addresses are parted
        // by semicolons, so a title is given only as far as the first.
        let kept = v["linecount"].as_str().map_or(String::new(), |n| format!(";{}", web::coded(n)));
        let by = if kept.is_empty() { "title,author" } else { "title,author,linecount" };
        let named = filed.split_once(';').map_or(format!("{}:abs", web::coded(filed)), |(front, _)| web::coded(front));
        let url = format!("https://poetrydb.org/{by}/{named};{}:abs{kept}", web::coded(&poet));
        let head = heading(&title, &lines[0]).map(|h| curl(&h));
        // Two that the library has down a little oddly.
        let poet = match poet.as_str() {
            "Robinson" => "Mary Robinson".into(),
            "Lord Alfred Tennyson" => "Alfred, Lord Tennyson".into(),
            _ => poet,
        };
        Some(Poem { title: curl(&title), head, poet, lines, url })
    }

    /// True of a poem that is whole and will sit well on a page.
    fn suits(&self, room: &Room) -> bool {
        let count = self.lines.iter().filter(|l| !l.is_empty()).count();
        let most = (room.rows * 2).clamp(16, 60);
        let across = room.cols.saturating_sub(6).min(72);
        let low = self.title.to_lowercase();
        let part = ["excerpt", "canto ", "fragment", "book ", "part "].iter().any(|p| low.contains(p));
        !part && (4..=most).contains(&count) && self.lines.iter().all(|l| breadth(l) <= across)
    }

    /// Everything hangs from one edge, that of the verse, but for the
    /// poet's name, which is put to the far side at the foot.
    fn page(&self) -> String {
        let head = self.head.as_deref().unwrap_or("");
        let verse = self.lines.iter().map(|l| breadth(l)).max().unwrap_or(0);
        let across = verse.max(width(head).min(46)).max(width(&self.poet) + 4);
        let mut body = String::new();
        if !head.is_empty() {
            body.push_str(&format!("<b><font color=\"rubric\">{}</font></b>\n", esc(head)));
        }
        let mut leaning = false;
        for stanza in self.lines.split(|l| l.is_empty()) {
            let set: Vec<String> = stanza.iter().map(|l| slope(l, &mut leaning)).collect();
            body.push_str(&format!("<p>{}</p>\n", set.join("<br>\n")));
        }
        let more = format!("{}/title,author,lines.text", self.url);
        let page = format!(
            "<table align=\"center\"><tr><td width=\"{}\">\n{body}<p align=\"right\"><i>{}</i></p>\n</td></tr></table>\n\
             <br>\n<p align=\"center\"><a href=\"{}\"><font color=\"dim\">PoetryDB</font></a></p>",
            across * 8, esc(&self.poet), esc(&more)
        );
        sheet(&self.title, &self.poet, "", &page)
    }
}

/// What to set at the head of a poem. One without a title of its own is
/// filed under its first line, which need not be said twice.
fn heading(title: &str, first: &str) -> Option<String> {
    let bare = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<String>();
    let line = bare(first);
    let begins = |s: &str| !bare(s).is_empty() && line.starts_with(&bare(s)) && (s.split(' ').count() > 3 || bare(s) == line);
    if begins(title) {
        return None;
    }
    let own = [": ", " - ", " — "].iter().find_map(|cut| title.split_once(cut).filter(|(_, tail)| begins(tail)));
    Some(own.map_or(title, |(head, _)| head).to_string())
}

/// A line made ready to set: its indent kept, and what stands between two
/// low strokes put in italics, which may run on into the next line.
fn slope(line: &str, leaning: &mut bool) -> String {
    let words = line.trim_start();
    let mut out = "\u{a0}".repeat(line.len() - words.len());
    out.push_str(if *leaning { "<i>" } else { "" });
    for (i, part) in words.split('_').enumerate() {
        if i > 0 {
            *leaning = !*leaning;
            out.push_str(if *leaning { "<i>" } else { "</i>" });
        }
        out.push_str(&esc(part));
    }
    out.push_str(if *leaning { "</i>" } else { "" });
    out
}

/// The verse as a printer would want it: spaces and dashes put right,
/// quotation marks turned the way they face, the poet's own indents kept
/// and not a word changed. A poem that came with an editor's marks still
/// in it, or got tangled on its way, is passed over.
fn clean(raw: &[&str]) -> Option<Vec<String>> {
    let mut lines: Vec<String> = Vec::new();
    for line in raw {
        let words = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if tangled(&words) {
            return None;
        }
        let indent = line.chars().take_while(|c| *c == ' ' || *c == '\u{a0}').count();
        if !words.is_empty() {
            lines.push(format!("{}{}", " ".repeat(indent), dash(&unspace(&words))));
        } else if lines.last().is_some_and(|l| !l.is_empty()) {
            lines.push(String::new());
        }
    }
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    let edge = lines.iter().filter(|l| !l.is_empty()).map(|l| l.len() - l.trim_start().len()).min()?;
    let whole = lines.iter().map(|l| l.get(edge..).unwrap_or("")).collect::<Vec<_>>().join("\n");
    upright(&whole).then(|| curl(&whole).split('\n').map(str::to_string).collect())
}

/// Signs of an editor, or of an accident.
fn tangled(line: &str) -> bool {
    let odd = |c: char| "[]{}<>|=@*~§#^\\+\u{ad}\u{fffd}".contains(c) || c.is_control();
    let numeral = line.chars().all(|c| "0123456789IVXLC. ".contains(c));
    let adrift = line.split(' ').any(|w| matches!(w, "\"" | "'"));
    line.contains(odd) || adrift || !numeral && line.contains(|c: char| c.is_ascii_digit()) || line.contains('&') && line.contains(';')
}

/// True if the low strokes that mark italics come in pairs, each on the
/// outside of a word.
fn upright(text: &str) -> bool {
    let c: Vec<char> = text.chars().collect();
    let at: Vec<usize> = (0..c.len()).filter(|&i| c[i] == '_').collect();
    let near = |i: Option<usize>| i.and_then(|i| c.get(i)).copied().unwrap_or(' ');
    let well = |(n, &i): (usize, &usize)| {
        let (before, after) = (near(i.checked_sub(1)), near(Some(i + 1)));
        let (out, inside) = if n % 2 == 0 { (before, after) } else { (after, before) };
        !out.is_alphanumeric() && !inside.is_whitespace() && inside != '_'
    };
    at.len() % 2 == 0 && at.iter().enumerate().all(well)
}

/// Takes out the space an old printer would put before a stop.
fn unspace(line: &str) -> String {
    let mut out = String::new();
    let c: Vec<char> = line.chars().collect();
    for (i, &here) in c.iter().enumerate() {
        let stop = c.get(i + 1).is_some_and(|n| "!?;:".contains(*n));
        if !(here == ' ' && stop && out.ends_with(char::is_alphanumeric)) {
            out.push(here);
        }
    }
    out
}

/// Two hyphens, or three, are a typist's dash. More of them stand for
/// something left unsaid, and one by itself is a short dash.
fn dash(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(at) = rest.find('-') {
        let run = rest[at..].chars().take_while(|c| *c == '-').count();
        out.push_str(&rest[..at]);
        rest = &rest[at + run..];
        let alone = (out.is_empty() || out.ends_with(' ')) && (rest.is_empty() || rest.starts_with(' '));
        out.push_str(match run {
            1 if alone => "–",
            1 => "-",
            2 | 3 => "—",
            _ => "——",
        });
    }
    out + rest
}

/// Words that have lost their beginning, and wear a mark in its place
/// that is not a quotation mark however much it looks like one.
const CUT_SHORT: &str = " t tis til till em im un er d m s st ll ve re u ud fore gainst gan neath mid midst mong mongst bout cause \
cept scape way ithin ithout nough larum prentice sdeath tother busmen ";

/// Turns a typist's quotation marks to face the way they should.
fn curl(text: &str) -> String {
    let text = text.replace("``", "“").replace(['`', '‘'], "'");
    let c: Vec<char> = text.chars().collect();
    let next = |i: usize| c[i + 1..].iter().copied().find(|c| *c != '_').unwrap_or(' ');
    let mut out: Vec<char> = Vec::with_capacity(c.len());
    for (i, &here) in c.iter().enumerate() {
        let before = out.iter().rev().copied().find(|c| *c != '_').unwrap_or(' ');
        let starts = (before.is_whitespace() || "([-–—‘“".contains(before)) && !next(i).is_whitespace();
        out.push(match here {
            '"' if starts && !".,;:!?)".contains(next(i)) => '“',
            '"' => '”',
            '\'' if starts && !lost(&c[i + 1..]) => '‘',
            '\'' => '’',
            c => c,
        });
    }
    out.into_iter().collect::<String>().replace("’’", "”")
}

/// Whether a mark at the front of a word stands for something missing.
/// `after` is all that follows it: a quotation is closed somewhere.
fn lost(after: &[char]) -> bool {
    let word: String = after.iter().take_while(|c| c.is_alphabetic()).flat_map(|c| c.to_lowercase()).collect();
    let short = word.starts_with("tw") || CUT_SHORT.contains(&format!(" {word} "));
    let near = |i: usize| after.get(i).copied().unwrap_or(' ');
    let closed = (1..after.len()).any(|i| "'’".contains(after[i]) && !near(i - 1).is_whitespace() && !near(i + 1).is_alphabetic());
    !word.is_empty() && (short || !closed)
}

// A day out of somebody's life, from the leaves that frond carries. It is
// the one thing here that nothing has to be sent for.

/// The leaf that a page of a day shows.
pub fn day_on(url: &str) -> Option<&'static days::Leaf> {
    days::all().get(url.strip_prefix("frond:day/")?.parse::<usize>().ok()?)
}

/// Any day of the year but this one, which has the door to itself.
fn day(room: &Room) -> Fetched {
    let (all, today, mut dice) = (days::all(), days::Date::today(), Dice::new());
    let mut any = || dice.roll(0, all.len() as i32 - 1) as usize;
    let mut n = any();
    while (all[n].month, all[n].day) == (today.month, today.day) {
        n = any();
    }
    day_page(n, room)
}

/// The date at the head, as it stands in a diary, then the words, then
/// whose they are. The way into the book is at the foot.
fn day_page(n: usize, room: &Room) -> Fetched {
    let leaf = &days::all()[n];
    let across = room.cols.saturating_sub(6).clamp(20, 60);
    let page = format!(
        "<table align=\"center\"><tr><td width=\"{}\">\n<b><font color=\"rubric\">{}</font></b>\n<p>{}</p>\n\
         <p align=\"right\"><i>{}</i></p>\n</td></tr></table>\n<br>\n<p align=\"center\"><a href=\"{}\">Read on</a></p>",
        across * 8, esc(&leaf.dated()), esc(leaf.words), esc(leaf.who), esc(&thread::place(leaf.book, None, leaf.words))
    );
    Fetched { url: format!("frond:day/{n}"), bytes: sheet(&leaf.dated(), leaf.who, "", &page).into_bytes() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn verse(raw: &[&str]) -> Vec<String> {
        clean(raw).expect("a clean poem")
    }

    fn work(w: usize, h: usize) -> Value {
        json!({
            "title": "Twilight in the <Wilderness> & \"After\"",
            "share_license_status": "CC0",
            "creators": [{"name": "Frederic Edwin Church", "origin": "(American, 1826–1900)", "qualifier": null}],
            "culture": ["America, 19th century"],
            "technique": "oil on canvas",
            "creation_date": "1860",
            "did_you_know": "Church called his house <em>Olana</em>, and is <a href=\"x\">said</a> to have painted this \
                             from sketches made one evening in Maine & finished it indoors, that winter, in New York.",
            "description": null,
            "url": "https://clevelandart.org/art/1965.233",
            "images": {"web": {"url": "https://example.org/a.jpg?a=1&b=2", "width": w.to_string(), "height": h.to_string()}}
        })
    }

    fn poem(title: &str, lines: &[&str]) -> Value {
        json!({"title": title, "author": "A. Poet", "lines": lines, "linecount": lines.len().to_string()})
    }

    const WINDOWS: [(u16, u16); 4] = [(80, 24), (120, 40), (100, 30), (200, 60)];

    fn room(size: (u16, u16), shape: f32) -> Room {
        let (cols, rows) = webroom::page_in(size.0, size.1);
        Room { cols, rows, shape }
    }

    #[test]
    fn never_deals_a_composed_suit_twice_running() {
        let mut dice = Dice::new();
        let (mut last, mut by_hand, mut seen) = (None, 0, Vec::new());
        for _ in 0..4000 {
            let suit = choose(last, &mut dice);
            assert!(suit == Suit::HandMade || Some(suit) != last);
            by_hand += usize::from(suit == Suit::HandMade);
            if !seen.contains(&suit) {
                seen.push(suit);
            }
            last = Some(suit);
        }
        assert_eq!(seen.len(), COMPOSED.len() + 1);
        assert!((1700..2300).contains(&by_hand), "{by_hand} of 4000 were made by hand");
    }

    #[test]
    fn deals_another_suit_when_the_first_fails_or_dawdles() {
        let soon = Duration::from_millis(40);
        let only = |up: Suit| move |s: Suit| if s == up { Ok(s) } else { Err("down".to_string()) };
        assert_eq!(first_to_come(Suit::HandMade, None, soon, only(Suit::Poem)), Ok((Suit::Poem, Suit::Poem)));
        assert_eq!(first_to_come(Suit::Picture, Some(Suit::Poem), soon, only(Suit::HandMade)), Ok((Suit::HandMade, Suit::HandMade)));
        let one_slow = |s: Suit| {
            std::thread::sleep(if s == Suit::HandMade { Duration::from_secs(5) } else { Duration::ZERO });
            Ok(s)
        };
        assert_eq!(first_to_come(Suit::HandMade, Some(Suit::Poem), soon, one_slow), Ok((Suit::Picture, Suit::Picture)));
        assert_eq!(first_to_come(Suit::HandMade, None, soon, |_| Err::<(), _>("shut".into())), Err("shut".into()));
    }

    #[test]
    fn a_day_is_dealt_when_there_is_nothing_else() {
        let soon = Duration::from_millis(40);
        let cut_off = |s: Suit| if s == Suit::Day { Ok(s) } else { Err("down".to_string()) };
        let asleep = |s: Suit| {
            std::thread::sleep(if s == Suit::Day { Duration::ZERO } else { Duration::from_secs(5) });
            Ok(s)
        };
        for last in [None, Some(Suit::Picture), Some(Suit::Day)] {
            for first in [Suit::HandMade, Suit::Poem] {
                assert_eq!(first_to_come(first, last, soon, cut_off), Ok((Suit::Day, Suit::Day)));
                assert_eq!(first_to_come(first, last, soon, asleep), Ok((Suit::Day, Suit::Day)));
            }
        }
    }

    #[test]
    fn cleans_a_poem_and_keeps_its_shape() {
        let raw = ["", "    I'm nobody!  Who are you ?", "      'T is \"I,\" -- the frog--he said---", "", "", "    'Tis two----that's all ", " "];
        assert_eq!(verse(&raw), ["I’m nobody! Who are you?", "  ’T is “I,” — the frog—he said—", "", "’Tis two——that’s all"]);
    }

    #[test]
    fn turns_quotation_marks_the_way_they_face() {
        assert_eq!(curl("`Dead' clamor'd the good woman `hear him talk!'"), "‘Dead’ clamor’d the good woman ‘hear him talk!’");
        assert_eq!(curl("``Come back!'' he cried"), "“Come back!” he cried");
        assert_eq!(curl("And nothing 'gainst Time's scythe"), "And nothing ’gainst Time’s scythe");
        assert_eq!(curl("me--\"Yes,\" she--").replace("--", "—"), "me—“Yes,” she—");
        assert_eq!(curl("Her 'Lizabuth Ann"), "Her ’Lizabuth Ann");
    }

    #[test]
    fn sets_italics_across_lines_and_escapes_the_rest() {
        let mut leaning = false;
        assert_eq!(slope("  I _know_ <b> & _all", &mut leaning), "\u{a0}\u{a0}I <i>know</i> &lt;b&gt; &amp; <i>all</i>");
        assert_eq!(slope("of it_ now", &mut leaning), "<i>of it</i> now");
        assert!(!leaning);
    }

    #[test]
    fn passes_over_tangled_poems() {
        for line in ["The first [Image] line", "Mauchline. 6", "Now_ is past", "a <b> tag", "sighs\u{ad}THOU", "* * *", "say \" Winter"] {
            assert_eq!(clean(&["A line", line]), None, "{line}");
        }
    }

    #[test]
    fn does_not_say_a_first_line_twice() {
        let first = "Shall I compare thee to a summer's day?";
        assert_eq!(heading("Sonnet 18: Shall I compare thee to a summer's day?", first), Some("Sonnet 18".into()));
        assert_eq!(heading("Shall I compare thee", first), None);
        assert_eq!(heading("Shall", first), Some("Shall".into()));
        assert_eq!(heading("To Helen", first), Some("To Helen".into()));
    }

    #[test]
    fn chooses_whole_poems_that_fit() {
        let room = room((80, 24), 0.5);
        let line = "A line of verse";
        let suits = |title: &str, lines: &[&str]| Poem::read(&poem(title, lines)).unwrap().suits(&room);
        assert!(suits("Song", &[line; 14]));
        assert!(!suits("Song", &[line; 3]));
        assert!(!suits("Song", &[line; 61]));
        assert!(!suits("Song", &["long ".repeat(20).as_str(); 14]));
        assert!(!suits("The Task (excerpts)", &[line; 14]));
        let found = Poem::read(&poem("Be wise; do not press", &[line; 14])).unwrap();
        let to = whole(&poem("Be wise; do not press", &[line; 14])).unwrap();
        assert_eq!(web::decoded(to.strip_prefix("frond:poem?").unwrap()), Some(found.url.clone()));
        assert!(read_whole("https://poetrydb.org/random").is_none());
        assert!(read_whole("frond:poem?https%3A%2F%2Fexample.org%2F").unwrap().is_err());
        assert_eq!(found.url, "https://poetrydb.org/title,author,linecount/Be%20wise;A.%20Poet:abs;14");
    }

    #[test]
    fn a_poem_stays_on_paper_and_keeps_its_indents() {
        let room = room((80, 24), 0.5);
        let found = Poem::read(&poem("Song", &["One & all", "  went home", "", "to bed", "at last"])).unwrap();
        let mut doc = Doc::read(&found.url, found.page().as_bytes()).unwrap();
        assert_eq!(doc.tones().bg, crate::paint::pal().paper);
        assert_eq!((doc.title.as_str(), doc.by.as_deref()), ("Song", Some("A. Poet")));
        let text: Vec<String> = doc.lay_out(room.cols).text();
        let at = |s: &str| text.iter().find_map(|l| l.find(s)).unwrap_or_else(|| panic!("no {s} in {text:#?}"));
        assert_eq!(at("went home"), at("One & all") + 2);
        assert_eq!(at("Song"), at("One & all"));
    }

    #[test]
    fn unmarks_words_and_escapes_them() {
        let (words, set) = unmark("He wrote the <em>Daodejing</em>,<br>5 < 6 &amp; <script>x</script> <i>so");
        assert_eq!(words, "He wrote the Daodejing, 5 < 6 & x so");
        assert_eq!(set, "He wrote the <i>Daodejing</i>, 5 &lt; 6 &amp; x <i>so</i>");
    }

    #[test]
    fn opens_with_whole_sentences() {
        let s = "J. M. W. Turner made it c. 1840. It rained. The rest goes on. And on.";
        assert_eq!(opening(s).as_deref(), Some("J. M. W. Turner made it c. 1840. It rained."));
        assert_eq!(opening(&"on and ".repeat(60)), None);
    }

    #[test]
    fn hangs_only_what_is_worth_it() {
        assert!(Work::read(&work(900, 700)).is_some());
        assert!(Work::read(&work(1200, 90)).is_none());
        let but = |key: &str, v: Value| {
            let mut w = work(900, 700);
            w[key] = v;
            Work::read(&w).is_some()
        };
        assert!(but("title", json!("Mandaya Textile")));
        assert!(!but("title", json!("Bifolio: Text (verso)")));
        assert!(!but("title", json!("Tunic Fragments")));
        assert!(!but("share_license_status", json!("Copyrighted")));
        assert!(!but("did_you_know", Value::Null));
        // Nothing the museum says can send frond into the reader's own house.
        assert!(!but("url", json!("https://192.168.1.1/")));
        assert!(!but("images", json!({"web": {"url": "https://localhost/a.jpg", "width": "900", "height": "700"}})));
    }

    #[test]
    fn every_day_has_a_page_that_leads_into_its_book() {
        let room = room((80, 24), 0.5);
        for (n, leaf) in days::all().iter().enumerate().step_by(7) {
            let page = day_page(n, &room);
            assert_eq!(day_on(&page.url), Some(leaf));
            let mut doc = Doc::read(&page.url, &page.bytes).unwrap();
            assert_eq!(doc.tones().bg, crate::paint::pal().paper);
            let laid = doc.lay_out(room.cols);
            let [link] = &laid.links[..] else { panic!("{} links", laid.links.len()) };
            let errand = thread::at(link.to.as_deref().unwrap()).unwrap();
            assert_eq!((errand.book, errand.words.as_str()), (leaf.book, leaf.words));
            assert!(laid.rows.len() <= room.rows, "{} rows for {:?}", laid.rows.len(), leaf.dated());
        }
    }

    #[test]
    fn a_picture_and_its_label_fit_the_window() {
        for size in WINDOWS {
            for shape in [0.5, 0.42, 0.55] {
                for (w, h) in [(450, 900), (700, 900), (900, 900), (1200, 900), (1260, 700), (1263, 540)] {
                    let room = room(size, shape);
                    let work = Work::read(&work(w, h)).unwrap();
                    let mut doc = Doc::read(&work.url, work.page(&room).as_bytes()).unwrap();
                    (doc.view, doc.sharp) = (room.rows, Some(shape));
                    let laid = doc.lay_out(room.cols);
                    let what = format!("{w}x{h} in {size:?} at {shape}");
                    assert!(laid.rows.len() <= room.rows, "{what} is {} rows", laid.rows.len());
                    let tile = laid.rows.iter().flat_map(|r| &r.tiles).next().expect("a picture");
                    let seen = tile.size.0 as f32 * shape / tile.size.1 as f32;
                    let off = seen / (w as f32 / h as f32);
                    assert!((0.95..1.05).contains(&off), "{what} is {:?}", tile.size);
                    let full = (tile.size.0 as f32 / room.cols as f32).max(tile.size.1 as f32 / room.rows as f32);
                    assert!(full >= 0.5, "{what} is only {:?}", tile.size);
                    assert!(laid.text().iter().any(|l| l.contains("Twilight in the")), "{what} has no label");
                }
            }
        }
    }
}
