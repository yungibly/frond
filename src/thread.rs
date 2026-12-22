use crate::book::{self, Book};
use crate::days;
use crate::dice::Dice;
use crate::lines::Kept;
use crate::net::{self, Fetched};
use crate::page::esc;
use crate::paths;
use crate::shelf::Volume;
use crate::web;
use serde_json::Value;
use std::thread;

/// How many books on the shelf are looked through, most lately opened
/// first, and how long any one place on the network is waited for.
const BOOKS: usize = 40;
const PATIENCE: u64 = 8;

/// The words nobody would want to follow anywhere.
const DULL: &str = " the and for are but not you all any can had her was one our out has him his how man men new now old see two \
    way who did its let put say she too use got get yet nor own off why ago may few met ran sat saw set six ten via yes sir mrs etc \
    thy per far due lot ten bad big ill led lay lie try ask cut end add aid i’m i’d i’ll it’s he’s don’t can’t won’t didn’t that’s \
    about above after again against almost along already also although always among another anything around \
    away became because become been before began behind being below between beyond both brought came cannot come could does \
    done down during each either else enough even ever every everything from gave getting give given goes going gone have having \
    hence here hers herself himself however indeed instead into itself just kept knew know known last least less like little long \
    look looked made make many might more most much must myself near neither never next none nothing often once only other others \
    ought ours over part perhaps quite rather really said same saying says seem seemed seems seen several shall shalt should \
    since some somebody something sometimes soon still such taken tell than that thee their them themselves then there therefore \
    these they thing things think this thither those thou though thought through thus together told took towards toward tried \
    under unless until unto upon used very want wanted well went were what whatever when whence where whether which while whither \
    whole whom whose will wilt with within without would yesterday your yours yourself ";

/// Whether a word leads anywhere worth going.
pub fn worth(word: &str) -> bool {
    let low = word.to_lowercase();
    low.chars().count() >= 3 && low.chars().any(char::is_alphabetic) && !DULL.contains(&format!(" {low} "))
}

/// Words that end like many and are only one.
const ONE: [&str; 18] = [
    "james", "charles", "thames", "wales", "species", "series", "news", "moses", "hercules", "socrates", "achilles", "ulysses",
    "naples", "athens", "brussels", "always", "besides", "perhaps",
];

/// A word as it would be looked up: one whale, and nobody's.
pub fn root(word: &str) -> String {
    let low = word.to_lowercase().replace('’', "'");
    let low = low.strip_suffix("'s").unwrap_or(&low).trim_matches('\'').to_string();
    let Some(one) = low.strip_suffix('s').filter(|o| o.chars().count() >= 3 && !ONE.contains(&low.as_str())) else { return low };
    if let Some(stem) = one.strip_suffix("ie").filter(|s| s.chars().count() >= 3) {
        return format!("{stem}y");
    }
    if let Some(stem) = one.strip_suffix('e').filter(|s| ["ch", "sh", "x", "ss"].iter().any(|e| s.ends_with(e))) {
        return stem.to_string();
    }
    // Seas are many, and Christmas and Texas are not.
    let many = !one.ends_with(['s', 'u', 'i']) && (!one.ends_with('a') || one.ends_with("ea"));
    if many { one.to_string() } else { low }
}

/// A word as it is spoken of: as it stood on the page, but nobody's.
fn named(word: &str) -> &str {
    word.strip_suffix("’s").or_else(|| word.strip_suffix("'s")).unwrap_or(word)
}

/// Whether some words have a word, or a near relation of it, among them.
fn has(text: &str, root_of: &str) -> bool {
    text.split(|c: char| !c.is_alphanumeric() && c != '’' && c != '\'').any(|w| root(w) == root_of)
}

/// Some words to be gone to, the book they are in, and which block of it
/// when that is known.
#[derive(Clone, PartialEq, Debug)]
pub struct Errand {
    pub book: u32,
    pub block: Option<u32>,
    pub words: String,
}

/// Writes anything at all so that it can stand in an address.
fn coded(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02x}")),
        }
    }
    out
}

/// The address of some words in a book, which leaf alone can follow.
pub fn place(book: u32, block: Option<u32>, words: &str) -> String {
    let block = block.map_or(String::new(), |b| format!("@{b}"));
    format!("leaf:{book}{block}?{}", coded(&words.chars().take(1500).collect::<String>()))
}

/// The errand that an address of leaf's own stands for.
pub fn at(url: &str) -> Option<Errand> {
    let (book, words) = url.strip_prefix("leaf:")?.split_once('?')?;
    let (book, block) = match book.split_once('@') {
        Some((book, block)) => (book, Some(block.parse().ok()?)),
        None => (book, None),
    };
    let mut bytes = Vec::new();
    let mut rest = words.bytes();
    while let Some(b) = rest.next() {
        if b == b'%' {
            let hex = [rest.next()?, rest.next()?];
            bytes.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
        } else {
            bytes.push(b);
        }
    }
    Some(Errand { book: book.parse().ok()?, block, words: String::from_utf8_lossy(&bytes).into_owned() })
}

/// Words made fit to stand in a page, with the one being followed made
/// plain among them.
fn marked(text: &str, root_of: &str) -> String {
    let mut out = String::new();
    let mut word = String::new();
    let close = |word: &mut String, out: &mut String| {
        let w = std::mem::take(word);
        if !w.is_empty() && root(&w) == root_of {
            out.push_str(&format!("<b>{}</b>", esc(&w)));
        } else {
            out.push_str(&esc(&w));
        }
    };
    for c in text.chars() {
        if c.is_alphanumeric() || c == '’' || c == '\'' {
            word.push(c);
            continue;
        }
        close(&mut word, &mut out);
        match c {
            '\n' => out.push_str("<br>"),
            c => out.push_str(&esc(&c.to_string())),
        }
    }
    close(&mut word, &mut out);
    out
}

fn quote(words: &str, root_of: &str, link: &str, name: &str, after: &str) -> String {
    let after = if after.is_empty() { String::new() } else { format!(", {}", esc(after)) };
    format!("<blockquote>{}<br><a href=\"{}\">{}</a>{after}</blockquote>\n", marked(words, root_of), esc(link), esc(name))
}

/// The other places on the shelf where the word is used. Not every place,
/// only a couple from each book, and different ones another time.
fn shelf(root_of: &str, volumes: &[Volume], here: &str) -> String {
    let here = book::bare(here);
    let books: Vec<&Volume> = volumes.iter().filter(|v| !v.is_page()).take(BOOKS).collect();
    let look = |v: &Volume| {
        let book = Book::open(&paths::books().join(&v.file)).ok()?;
        let mut found: Vec<(u32, String)> = Vec::new();
        for (n, b) in book.blocks.iter().enumerate() {
            let text = b.said();
            if !has(&text, root_of) {
                continue;
            }
            for r in book::sentences(&text) {
                let s = &text[r];
                let whole = s.matches('“').count() == s.matches('”').count();
                if (40..=320).contains(&s.chars().count()) && whole && has(s, root_of) && book::bare(s) != here {
                    found.push((n as u32, book::short(s)));
                }
            }
        }
        let mut dice = Dice::new();
        let mut any = || {
            let (n, s) = (!found.is_empty()).then(|| found.swap_remove(dice.roll(0, found.len() as i32 - 1) as usize))?;
            Some(quote(&s, root_of, &place(v.id, Some(n), &s), &v.title, &v.author))
        };
        Some((any()?, any()))
    };
    let look = &look;
    // Four at a time, and shown in the order they stand: one place from
    // each book, and a second only when few books have the word.
    let mut hits: Vec<(String, Option<String>)> = Vec::new();
    for four in books.chunks(4) {
        thread::scope(|s| {
            let hands: Vec<_> = four.iter().map(|&v| s.spawn(move || look(v))).collect();
            hits.extend(hands.into_iter().filter_map(|h| h.join().ok().flatten()));
        });
        if hits.len() >= 6 {
            break;
        }
    }
    let few = hits.len() < 4;
    hits.into_iter().take(6).map(|(a, b)| a + &b.filter(|_| few).unwrap_or_default()).collect()
}

/// People who used the word on some other day.
fn others(root_of: &str) -> String {
    let mut found: Vec<&days::Leaf> = days::all().iter().filter(|l| has(l.words, root_of)).collect();
    let mut dice = Dice::new();
    let mut out = String::new();
    for _ in 0..3.min(found.len()) {
        let l = found.swap_remove(dice.roll(0, found.len() as i32 - 1) as usize);
        let date = days::Date { year: l.year as i32, month: l.month, day: l.day };
        let when = if l.sort == days::Sort::Novel { date.name() } else { format!("{} {}", date.name(), l.year) };
        out.push_str(&quote(l.words, root_of, &place(l.book, None, l.words), l.who, &when));
    }
    out
}

fn ask(url: &str, limit: u64) -> Option<Value> {
    serde_json::from_slice(&net::fetch(url, limit, PATIENCE).ok()?.bytes).ok()
}

fn text(v: &Value) -> String {
    web::tidy(v.as_str().unwrap_or(""))
}

/// Old pictures the word has to do with, side by side.
fn pictures(asked: &str, root_of: &str) -> Option<String> {
    let v = ask(
        &format!(
            "https://openaccess-api.clevelandart.org/api/artworks/?q={asked}&cc0=1&has_image=1&limit=30\
             &fields=title,creation_date,type,url,images,creators"
        ),
        2 << 20,
    )?;
    let mut works: Vec<&Value> = v["data"].as_array()?.iter().filter(|w| w["images"]["web"]["url"].is_string()).collect();
    // One named for the word comes before one that only mentions it, and
    // a picture before a pot.
    works.sort_by_key(|w| {
        let flat = ["Painting", "Print", "Drawing", "Photograph"].iter().any(|k| w["type"] == *k);
        (!has(&text(&w["title"]), root_of), !flat)
    });
    let side = |v: &Value| v.as_str().and_then(|s| s.parse::<u32>().ok()).or_else(|| v.as_u64().map(|n| n as u32)).unwrap_or(1).max(1);
    let cells: String = works
        .iter()
        .take(2)
        .map(|w| {
            let img = &w["images"]["web"];
            let (iw, ih) = (side(&img["width"]), side(&img["height"]));
            // As wide as half a page, and no taller than a window.
            let k = (368.0 / iw as f32).min(320.0 / ih as f32);
            let (pw, ph) = ((iw as f32 * k) as u32, (ih as f32 * k) as u32);
            let to = esc(&text(&w["url"]));
            let who = text(&w["creators"][0]["description"]);
            let who = who.split(" (").next().unwrap_or("").to_string();
            let under = [who, text(&w["creation_date"])].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ");
            format!(
                "<td align=center valign=top width=\"50%\"><img src=\"{}\" width={pw} height={ph} alt=\"\"><br><a href=\"{to}\">{}</a><br><small>{}</small></td>",
                esc(&text(&img["url"])),
                esc(&crate::paint::truncate(&text(&w["title"]), 60)),
                esc(&crate::paint::truncate(&under, 50)),
            )
        })
        .collect();
    (!cells.is_empty()).then(|| format!("<table width=\"100%\" cellpadding=4><tr>{cells}</tr></table>\n"))
}

/// A few lines from poems with the word in them.
fn poems(asked: &str, root_of: &str) -> Option<String> {
    let v = ask(&format!("https://poetrydb.org/lines,random/{asked};4"), 2 << 20)?;
    let mut out = String::new();
    for p in v.as_array()? {
        let lines: Vec<String> = p["lines"].as_array()?.iter().map(|l| l.as_str().unwrap_or("").to_string()).collect();
        let Some(i) = lines.iter().position(|l| has(l, root_of)) else { continue };
        // The line it is in and its neighbours, as far as the verse goes.
        let from = (0..=i).rev().take(3).take_while(|&k| !lines[k].trim().is_empty()).last().unwrap_or(i);
        let some: Vec<String> =
            lines[from..].iter().take(4).take_while(|l| !l.trim().is_empty()).map(|l| marked(&verse(l), root_of)).collect();
        out.push_str(&format!(
            "<blockquote><i>{}</i><br>{}, “{}”</blockquote>\n",
            some.join("<br>"),
            esc(&text(&p["author"])),
            esc(&text(&p["title"]))
        ));
        if out.matches("<blockquote>").count() == 3 {
            break;
        }
    }
    (!out.is_empty()).then_some(out)
}

/// A line of verse without the marks its typist used.
fn verse(line: &str) -> String {
    web::tidy(&line.replace("--", "—").replace(['_', '*'], ""))
}

/// Pages people made themselves that have to do with the word.
fn pages(asked: &str, root_of: &str) -> Option<String> {
    let v = ask(&format!("https://wiby.me/json/?q={asked}"), 1 << 20)?;
    let plain = |v: &Value| {
        let s = v.as_str().unwrap_or("");
        web::tidy(&scraper::Html::parse_fragment(s).root_element().text().collect::<String>())
    };
    let mut seen: Vec<String> = Vec::new();
    let mut out = String::new();
    for p in v.as_array()? {
        let url = p["URL"].as_str().unwrap_or("");
        let (title, about, site) = (plain(&p["Title"]), plain(&p["Description"]), web::site_of(url));
        let to_do = has(&title, root_of) || has(&about, root_of);
        if !to_do || !(url.starts_with("http://") || url.starts_with("https://")) || seen.contains(&site) {
            continue;
        }
        let name = if title.is_empty() { site.clone() } else { title };
        let about = if about.is_empty() || about == name { String::new() } else { format!("{} ", esc(&about)) };
        out.push_str(&format!("<li><a href=\"{}\">{}</a><br>{about}<small>{}</small></li>\n", esc(url), esc(&name), esc(&site)));
        seen.push(site);
        if seen.len() == 6 {
            break;
        }
    }
    (!out.is_empty()).then(|| format!("<ul>{out}</ul>\n"))
}

/// Follows a word out of the book it was found in, and makes a page of
/// everywhere it leads. Wherever cannot be reached is left out.
pub fn follow(word: &str, volumes: &[Volume], here: &str) -> Result<Fetched, String> {
    let r = root(word);
    let said = named(word).to_lowercase();
    // What is sent out is plain letters and figures and nothing else.
    let fit = |s: &str| s.chars().all(|c| c.is_ascii_alphanumeric());
    // Asked for by its root, and then as it was printed, in case leaf is
    // wrong about the root.
    let ask = |of: fn(&str, &str) -> Option<String>| {
        let first = fit(&r).then(|| of(&r, &r)).flatten();
        first.or_else(|| (said != r && fit(&said)).then(|| of(&said, &r)).flatten()).unwrap_or_default()
    };
    let (books, others, art, verse, web) = thread::scope(|s| {
        let books = s.spawn(|| shelf(&r, volumes, here));
        let (art, verse, web) = (s.spawn(|| ask(pictures)), s.spawn(|| ask(poems)), s.spawn(|| ask(pages)));
        let got = |h: thread::ScopedJoinHandle<'_, String>| h.join().unwrap_or_default();
        (books.join().unwrap_or_default(), others(&r), got(art), got(verse), got(web))
    });
    let parts = [
        ("In your books", books),
        ("On other days", others),
        ("In pictures", art),
        ("In poems", verse),
        ("On the hand-made web", web),
    ];
    let body: String =
        parts.iter().filter(|(_, p)| !p.is_empty()).map(|(name, p)| format!("<h3>{name}</h3>\n{p}")).collect();
    if body.is_empty() {
        return Err(format!("“{word}” leads nowhere just now."));
    }
    let page = format!("<html><head><title>{0}</title></head><body><br><h1 align=center>Where “{0}” leads</h1>\n{body}</body></html>", esc(named(word)));
    Ok(Fetched { url: format!("leaf:word/{}", coded(&r)), bytes: page.into_bytes() })
}

/// All the lines kept, on a page of their own.
pub fn commonplace(lines: &[Kept]) -> Fetched {
    let body: String = lines
        .iter()
        .map(|k| {
            let words = esc(&k.words).replace('\n', "<br>");
            let by = if k.author.is_empty() { String::new() } else { format!(", {}", esc(&k.author)) };
            let on = days::Date::read(&k.on).map_or(String::new(), |d| format!("<br><small>{} {}</small>", d.name(), d.year));
            format!("<blockquote>{words}<br><a href=\"{}\">{}</a>{by}{on}</blockquote>\n", esc(&place(k.book, k.block, &k.words)), esc(&k.title))
        })
        .collect();
    let page = format!("<html><head><title>Lines you kept</title></head><body><br><h1 align=center>Lines you kept</h1>\n{body}</body></html>");
    Fetched { url: "leaf:lines".into(), bytes: page.into_bytes() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_whale_is_kin_to_many() {
        assert_eq!(root("Whales"), "whale");
        assert_eq!(root("whale’s"), "whale");
        assert_eq!(root("stories"), "story");
        assert_eq!(root("glass"), "glass");
        assert_eq!(root("this"), "this");
        assert_eq!(root("churches"), "church");
        assert_eq!(root("horses"), "horse");
        assert_eq!(root("seas"), "sea");
        for one in ["christmas", "texas", "james", "species"] {
            assert_eq!(root(one), one);
        }
        assert!(has("Thar she blows, the Whales!", "whale"));
        assert!(!has("a narwhale", "whale"));
    }

    #[test]
    fn a_place_can_be_found_again() {
        let words = "“Up, and to the Office—” 100% & more?";
        for block in [None, Some(12)] {
            assert_eq!(at(&place(4171, block, words)), Some(Errand { book: 4171, block, words: words.to_string() }));
        }
        assert_eq!(at("https://example.org/"), None);
        assert_eq!(at("leaf:lines"), None);
        assert_eq!(at("leaf:12?%zz"), None);
        assert_eq!(at("leaf:12?%e"), None);
    }

    #[test]
    fn a_stranger_cannot_write_on_the_page() {
        assert_eq!(marked("<i>whales</i> & men", "whale"), "&lt;i&gt;<b>whales</b>&lt;/i&gt; &amp; men");
    }

    #[test]
    fn dull_words_lead_nowhere() {
        assert!(worth("whale") && worth("Lighthouse") && worth("sea"));
        assert!(!worth("which") && !worth("the") && !worth("1812"));
    }
}
